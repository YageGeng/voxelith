use std::collections::VecDeque;

use bevy::{
    ecs::entity::EntityHashMap, platform::collections::HashSet, prelude::*,
};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockPos, ChunkPos, ChunkStorage, WorldBorder};
use voxelith_protocol::{
    ChunkData, ColumnUnload, PlayerPose, TerrainEvent, ViewDistance,
    ViewDistanceConfirmed,
};

use crate::{
    ChunkMap, ColumnLoader, ServerConfig, WorldRules,
    loader::ColumnRequests,
    session::{Refusals, Session},
    world::Registry,
};

/// Whole columns wait for delivery, and delivered ones survive one extra ring.
#[derive(Component, TypedBuilder)]
pub(crate) struct Interest {
    // Keep the negotiated radius with the queue so eviction agrees with planning.
    radius: u32,
    #[builder(default)]
    center: Option<IVec2>,
    #[builder(default)]
    pending: VecDeque<IVec2>,
    #[builder(default)]
    sent: HashSet<IVec2>,
}

impl Interest {
    /// Bound the layers with real contents per client and tick. A layer of a
    /// single block takes a few bytes and is free.
    const BUDGET: usize = 128;
    /// A text key, since the client translates the reasons it knows.
    const DAMAGED: &str = "failed.damaged_chunk";

    /// Apply only the last ordered request per admitted peer, even during pause.
    pub(crate) fn resize(
        config: Res<'_, ServerConfig>,
        mut clients: Query<'_, '_, &mut Self, With<Session>>,
        mut requests: MessageReader<'_, '_, FromClient<ViewDistance>>,
        mut replies: MessageWriter<'_, ToClients<ViewDistanceConfirmed>>,
        mut latest: Local<'_, EntityHashMap<u32>>,
    ) {
        for request in requests.read() {
            if let ClientId::Client(client) = request.client_id {
                latest.insert(client, request.message.0);
            }
        }
        for (client, requested) in latest.drain() {
            let Ok(mut interest) = clients.get_mut(client) else {
                continue;
            };
            let radius = config.clamp_radius(requested);
            if radius != interest.radius {
                // Force a fresh plan at the same position but retain all sent snapshots.
                interest.radius = radius;
                interest.center = None;
            }
            replies.write(ToClients {
                targets: SendTargets::Single(client.into()),
                message: ViewDistanceConfirmed(radius),
            });
        }
    }

    /// Deliver edits and seasonal deltas only to peers with the base snapshot.
    pub(crate) fn broadcast(
        clients: &Query<'_, '_, (Entity, &Self)>,
        events: &mut MessageWriter<'_, ToClients<TerrainEvent>>,
        pos: ChunkPos,
        event: TerrainEvent,
    ) {
        // Reserve the original allocation for one subscriber. A local game
        // therefore delivers a large seasonal batch without a deep copy.
        let mut targets = clients
            .iter()
            .filter(|(_, interest)| interest.sent.contains(&pos.0.xz()))
            .map(|(peer, _)| SendTargets::Single(peer.into()));
        let Some(first) = targets.next() else {
            return;
        };
        for target in targets {
            events.write(ToClients {
                targets: target,
                message: event.clone(),
            });
        }
        events.write(ToClients {
            targets: first,
            message: event,
        });
    }

    /// Include pending demand and the extra ring retained by this subscriber.
    pub(crate) fn covers(&self, column: IVec2) -> bool {
        self.sent.contains(&column) || self.wants(column)
    }

    /// Only active demand can keep a job alive after recentering.
    pub(crate) fn wants(&self, column: IVec2) -> bool {
        self.center.is_some_and(|center| {
            center.chebyshev_distance(column) <= self.radius
        })
    }

    /// Queue the missing columns of the view around a new center, nearest first.
    fn recenter(&mut self, center: IVec2, border: i32) {
        self.center = Some(center);
        self.pending = WorldBorder(border)
            .columns(center, self.radius)
            .filter(|column| !self.sent.contains(column))
            .collect();
        // Widen before squaring.
        self.pending
            .make_contiguous()
            .sort_unstable_by_key(|column| {
                column.as_i64vec2().distance_squared(center.as_i64vec2())
            });
    }

    /// Withdraw columns outside the buffer and load what the views still miss.
    pub(crate) fn plan(
        mut clients: Query<'_, '_, (Entity, &Session, &mut Self)>,
        players: Query<'_, '_, &PlayerPose>,
        rules: Res<'_, WorldRules>,
        mut requests: ColumnRequests<'_>,
        mut next: Local<'_, usize>,
        (mut events, mut refusals): (
            MessageWriter<'_, ToClients<TerrainEvent>>,
            Refusals<'_>,
        ),
    ) -> bool {
        // Sending a snapshot changes Interest but never removes a subscription.
        let mut resubscribed = false;
        let mut queues = Vec::new();
        for (client, session, mut interest) in &mut clients {
            let Ok(pose) = players.get(session.player) else {
                continue;
            };
            let chunk = BlockPos(pose.position.floor().as_ivec3()).chunk();
            // Movement needs both layers, so a damaged one would trap the player.
            if [chunk, ChunkPos(chunk.0 - IVec3::Y)]
                .into_iter()
                .any(|pos| requests.is_failed(pos))
            {
                tracing::error!(
                    "disconnecting {client}: damaged chunk at {chunk:?}"
                );
                refusals.refuse(client, Self::DAMAGED);
                continue;
            }
            let center = chunk.0.xz();
            if interest.center != Some(center) {
                resubscribed = true;
                // Keep a travel buffer only for movement. An explicit shrink should
                // release the outer ring even for a one-column change.
                let ring = u32::from(interest.center.is_some());
                let buffer = interest.radius.saturating_add(ring);
                interest.sent.retain(|&column| {
                    let kept = center.chebyshev_distance(column) <= buffer;
                    if !kept {
                        events.write(ToClients {
                            targets: SendTargets::Single(client.into()),
                            message: TerrainEvent::Unload(ColumnUnload(column)),
                        });
                    }
                    kept
                });
                // Clip demand to the same border advertised at admission.
                interest.recenter(center, rules.border);
            }
            // Borrow pending work directly while visiting this client.
            if !interest.pending.is_empty() {
                let pending = &interest.into_inner().pending;
                queues.push((queues.len(), pending.iter()));
            }
        }
        // Take at most one new column per client per round. Resume after the
        // last successful request even when only one slot opens per tick.
        if !queues.is_empty() {
            let start = *next % queues.len();
            queues.rotate_left(start);
            while !queues.is_empty() && !requests.full() {
                queues.retain_mut(|(index, pending)| {
                    if requests.full()
                        || !pending.any(|&column| requests.request(column))
                    {
                        return false;
                    }
                    *next = *index + 1;
                    true
                });
            }
        }
        resubscribed
    }

    /// Stop at the first unfinished column so faster jobs cannot jump the queue.
    pub(crate) fn send(
        mut clients: Query<'_, '_, (Entity, &mut Self)>,
        chunks: Res<'_, ChunkMap>,
        jobs: Res<'_, ColumnLoader>,
        registry: Res<'_, Registry>,
        mut events: MessageWriter<'_, ToClients<TerrainEvent>>,
    ) {
        let blocks = &registry.0.blocks;
        for (client, mut interest) in &mut clients {
            let targets = SendTargets::Single(client.into());
            let mut budget = Self::BUDGET;
            while budget > 0
                && let Some(&column) = interest.pending.front()
                && let Some(climate) = jobs.climate(column)
            {
                interest.pending.pop_front();
                interest.sent.insert(column);
                events.write(ToClients {
                    targets,
                    message: TerrainEvent::Climate(climate.clone()),
                });
                for pos in ChunkPos::column_layers(column) {
                    // A damaged layer stays a gap in its column.
                    let Some(chunk) = chunks.0.get(&pos) else {
                        continue;
                    };
                    if !matches!(*chunk.cells.storage, ChunkStorage::Uniform(_))
                    {
                        budget = budget.saturating_sub(1);
                    }
                    events.write(ToClients {
                        targets,
                        message: TerrainEvent::Data(ChunkData {
                            pos,
                            // Share one immutable snapshot across subscribers until the next edit.
                            cells: chunk.cells.clone(),
                            blanks: chunk.blanks.clone(),
                            signs: chunk.signs.clone(),
                            tended: chunk
                                .tended
                                .iter()
                                .map(|(&index, &hour)| (index, hour))
                                .filter(|&(index, _)| {
                                    let cell = chunk.cell(index);
                                    blocks.is_cutting(cell.occupant())
                                })
                                .collect(),
                            farms: chunk
                                .farms
                                .iter()
                                .map(|(&index, farm)| (index, farm.into()))
                                .collect(),
                        }),
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deliver the original allocation once, cloning only for additional subscribers.
    #[test]
    fn batch_broadcast_moves_one_copy_and_skips_unsubscribed_peers() {
        use bevy::ecs::system::SystemState;
        use voxelith_core::{BlockId, LocalIndex};
        use voxelith_protocol::BlockBatch;

        let mut world = World::new();
        world.init_resource::<Messages<ToClients<TerrainEvent>>>();
        let chunk = ChunkPos(IVec3::Y);
        let mut state = SystemState::<(
            Query<'_, '_, (Entity, &Interest)>,
            MessageWriter<'_, ToClients<TerrainEvent>>,
        )>::new(&mut world);
        world.spawn(Interest::builder().radius(1).build());
        for count in 1..=2 {
            let mut interested = Interest::builder().radius(1).build();
            interested.sent.insert(chunk.0.xz());
            world.spawn(interested);
            let changes = vec![(LocalIndex(0), BlockId::AIR.into())];
            let original = changes.as_ptr();
            let (clients, mut events) = state.get_mut(&mut world).unwrap();
            Interest::broadcast(
                &clients,
                &mut events,
                chunk,
                TerrainEvent::Batch(BlockBatch { chunk, changes }),
            );
            let deliveries: Vec<_> = world
                .resource_mut::<Messages<ToClients<TerrainEvent>>>()
                .drain()
                .collect();
            assert_eq!(deliveries.len(), count);
            let mut owners = 0;
            let mut peers = HashSet::new();
            for event in &deliveries {
                let SendTargets::Single(ClientId::Client(peer)) = event.targets
                else {
                    unreachable!()
                };
                let sent = &world.get::<Interest>(peer).unwrap().sent;
                assert!(sent.contains(&chunk.0.xz()));
                assert!(peers.insert(peer));
                let TerrainEvent::Batch(batch) = &event.message else {
                    unreachable!()
                };
                owners += usize::from(batch.changes.as_ptr() == original);
            }
            assert_eq!(owners, 1);
        }
    }

    /// Only missing columns are queued, the own one first, even at the far walls.
    #[test]
    fn missing_columns_wait_nearest_first() {
        let far = WorldBorder(i32::MAX).chunk_range();
        for center in [IVec2::new(3, -1), IVec2::splat(*far.end())] {
            let mut interest = Interest::builder().radius(2).build();
            interest.sent.insert(center - IVec2::X);
            interest.recenter(center, i32::MAX);
            let distances: Vec<_> = interest
                .pending
                .iter()
                .map(|column| column.distance_squared(center))
                .collect();
            assert_eq!(distances.first(), Some(&0));
            assert!(distances.is_sorted());
            // Two rows and columns lie beyond a corner of the world.
            let view = if center.x == 3 { 25 } else { 9 };
            assert_eq!(distances.len(), view - 1);
            assert!(!interest.pending.contains(&(center - IVec2::X)));
        }
    }
}
