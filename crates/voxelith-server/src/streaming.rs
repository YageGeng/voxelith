use std::collections::VecDeque;

use bevy::{
    ecs::entity::EntityHashMap, platform::collections::HashSet, prelude::*,
};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockPos, ChunkPos, WorldBorder};
use voxelith_protocol::{
    ChunkData, ChunkUnload, PlayerPose, TerrainEvent, ViewDistance,
    ViewDistanceConfirmed,
};

use crate::{
    ChunkMap, ServerConfig, WorldRules,
    session::{Refusals, Session},
    world::{ColumnLoader, ColumnRequests},
};

/// The queue tracks unsent demand; sent chunks survive one extra ring.
#[derive(Component, TypedBuilder)]
pub(crate) struct Interest {
    // Keep the negotiated radius with the queue so eviction agrees with planning.
    radius: u32,
    #[builder(default)]
    center: Option<ChunkPos>,
    #[builder(default)]
    pending: VecDeque<ChunkPos>,
    #[builder(default)]
    pub(crate) sent: HashSet<ChunkPos>,
    // Track delivery per client even when several clients share the same grid.
    #[builder(default)]
    climate_sent: HashSet<IVec2>,
}

impl Interest {
    /// Bound per-client traffic while filling the default view in 28 ticks.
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
            .filter(|(_, interest)| interest.sent.contains(&pos))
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
    pub(crate) fn covers(&self, pos: ChunkPos) -> bool {
        self.sent.contains(&pos) || self.wants_column(pos.0.xz())
    }

    /// Only active demand can keep a full column job alive after recentering.
    pub(crate) fn wants_column(&self, column: IVec2) -> bool {
        self.center
            .is_some_and(|center| Self::distance(center, column) <= self.radius)
    }

    /// Measure column separation without subtracting signed coordinates.
    fn distance(center: ChunkPos, column: IVec2) -> u32 {
        let dx = center.0.x.abs_diff(column.x);
        let dz = center.0.z.abs_diff(column.y);
        dx.max(dz)
    }

    /// Rebuild full-height demand on a horizontal crossing, a resize or first join.
    fn recenter(&mut self, center: ChunkPos, border: i32) {
        self.pending.clear();
        // Ignore columns that only touch a wall, matching the client's load count.
        let border = WorldBorder(border);
        let extent = |axis| border.interest_extent(axis, self.radius);
        for z in extent(center.0.z) {
            for x in extent(center.0.x) {
                for pos in ChunkPos::column_layers(IVec2::new(x, z)) {
                    if !self.sent.contains(&pos) {
                        self.pending.push_back(pos);
                    }
                }
            }
        }
    }

    /// Finish nearby columns first so the client can light their entire height.
    fn prioritize(&mut self, center: ChunkPos) {
        // Vertical crossings only reprioritize existing demand. Widen before squaring.
        self.center = Some(center);
        self.pending.make_contiguous().sort_unstable_by_key(|pos| {
            let delta = pos.0.as_i64vec3() - center.0.as_i64vec3();
            (delta.xz().length_squared(), delta.y.abs())
        });
    }

    /// Send unloads outside the buffer and prefetch the next two batches.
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
            let center = BlockPos(pose.position.floor().as_ivec3()).chunk();
            // Movement needs both layers, so a damaged one would trap the player.
            if [center, ChunkPos(center.0 - IVec3::Y)]
                .into_iter()
                .any(|pos| requests.is_failed(pos))
            {
                tracing::error!(
                    "disconnecting {client}: damaged chunk at {center:?}"
                );
                refusals.refuse(client, Self::DAMAGED);
                continue;
            }
            if interest.center.map(|old| old.0.xz()) != Some(center.0.xz()) {
                resubscribed = true;
                // Clip demand to the same border advertised at admission.
                interest.recenter(center, rules.border);
                // Keep a travel buffer only for movement. An explicit shrink should
                // release the outer ring even for a one-column change.
                let buffer = if interest.center.is_some() {
                    interest.radius.saturating_add(1)
                } else {
                    interest.radius
                };
                // Horizontal eviction drops every sent layer in a column together.
                interest
                    .climate_sent
                    .retain(|&column| Self::distance(center, column) <= buffer);
                interest.sent.retain(|&pos| {
                    if Self::distance(center, pos.0.xz()) <= buffer {
                        return true;
                    }
                    events.write(ToClients {
                        targets: SendTargets::Single(client.into()),
                        message: TerrainEvent::Unload(ChunkUnload { pos }),
                    });
                    false
                });
            }
            if interest.center != Some(center) {
                interest.prioritize(center);
            }
            // Borrow pending work directly while visiting this client.
            if !interest.pending.is_empty() {
                let pending = &interest.into_inner().pending;
                queues.push((
                    queues.len(),
                    pending.iter().take(2 * Self::BUDGET),
                ));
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
                        || !pending.any(|&pos| requests.request(pos))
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

    /// Stop at the first unfinished task so faster jobs cannot jump the queue.
    pub(crate) fn send(
        mut clients: Query<'_, '_, (Entity, &mut Self)>,
        chunks: Res<'_, ChunkMap>,
        jobs: Res<'_, ColumnLoader>,
        mut events: MessageWriter<'_, ToClients<TerrainEvent>>,
    ) {
        for (client, mut interest) in &mut clients {
            for _ in 0..Self::BUDGET {
                let Some(&pos) = interest.pending.front() else {
                    break;
                };
                // Skip known failures so one bad file cannot stall all later snapshots.
                if jobs.is_failed(pos) {
                    interest.pending.pop_front();
                    continue;
                }
                let Some(chunk) = chunks.0.get(&pos) else {
                    break;
                };
                // Only a ready layer starts a subscription, never a skipped failure.
                let targets = SendTargets::Single(client.into());
                let column = pos.0.xz();
                if interest.climate_sent.insert(column) {
                    events.write(ToClients {
                        targets,
                        message: TerrainEvent::Climate(
                            jobs.climate(column).clone(),
                        ),
                    });
                }
                events.write(ToClients {
                    targets,
                    message: TerrainEvent::Data(ChunkData {
                        pos,
                        // Share one immutable snapshot across subscribers until the next edit.
                        storage: std::sync::Arc::clone(&chunk.storage),
                        // Keep buried plants consistent with this version of the snow.
                        buried: std::sync::Arc::clone(&chunk.buried),
                    }),
                });
                interest.pending.pop_front();
                interest.sent.insert(pos);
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
            interested.sent.insert(chunk);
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
                assert!(
                    world.get::<Interest>(peer).unwrap().sent.contains(&chunk)
                );
                assert!(peers.insert(peer));
                let TerrainEvent::Batch(batch) = &event.message else {
                    unreachable!()
                };
                owners += usize::from(batch.changes.as_ptr() == original);
            }
            assert_eq!(owners, 1);
        }
    }

    /// Even the most distant spawn layer must beat the nearest adjacent layer.
    #[test]
    fn pending_sorted_horizontal_first() {
        let center = ChunkPos(IVec3::new(3, 5, -1));
        let mut interest = Interest::builder().radius(1).build();
        interest.recenter(center, WorldBorder::DEFAULT_RADIUS);
        interest.prioritize(center);
        let mut pending = interest.pending.into_iter();
        let mut own: Vec<_> = ChunkPos::column_layers(center.0.xz()).collect();
        own.sort_by_key(|p| p.0.y.abs_diff(center.0.y));
        for expected in own {
            let next = pending.next().unwrap().0;
            assert_eq!(next.xz(), center.0.xz());
            assert_eq!(next.y.abs_diff(5), expected.0.y.abs_diff(5));
        }
        assert_eq!((pending.next().unwrap().0 - center.0).length_squared(), 1);
    }
}
