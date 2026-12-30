use std::collections::VecDeque;

use bevy::{
    diagnostic::FrameCount, ecs::entity::EntityHashMap,
    platform::collections::HashSet, prelude::*,
};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockPos, ChunkPos, ColumnPos, WorldBorder};
use voxelith_protocol::{
    Backlog, ChunkData, ColumnUnload, PlayerPose, TerrainEvent, ViewDistance,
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
    center: Option<ColumnPos>,
    #[builder(default)]
    pending: VecDeque<ColumnPos>,
    /// Whether somebody still has to look beyond the view once all of it is sent.
    #[builder(default)]
    curious: bool,
    #[builder(default)]
    sent: HashSet<ColumnPos>,
    /// The last update that has sent any columns, and their bytes. The transport counts them
    /// only after all ticks of the update.
    #[builder(default)]
    spent: (u32, usize),
}

/// Send a message to one client, the most common way that the server answers.
pub(crate) trait Tell<T> {
    /// Queue `message` for this client alone.
    fn tell(&mut self, client: impl Into<ClientId>, message: T);
}

impl<T: Send + Sync + 'static> Tell<T> for MessageWriter<'_, ToClients<T>> {
    /// Queue `message` for this client alone.
    fn tell(&mut self, client: impl Into<ClientId>, message: T) {
        self.write(ToClients {
            targets: SendTargets::Single(client.into()),
            message,
        });
    }
}

impl Interest {
    /// The bytes that a client may have to work off. Each tick fills up what is missing with
    /// new columns, worth about 128 layers with real contents, and the last one may exceed
    /// it. Edits of what a client already has go on, as nothing could take their place.
    const BUDGET: usize = 2 << 20;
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
            replies.tell(client, ViewDistanceConfirmed(radius));
        }
    }

    /// Tell something about a chunk to everybody who has its base snapshot: an edit, the
    /// changes of a season, or what a trader there still has.
    pub(crate) fn broadcast<T: Clone + Send + Sync + 'static>(
        clients: &Query<'_, '_, (Entity, &Self)>,
        events: &mut MessageWriter<'_, ToClients<T>>,
        pos: ChunkPos,
        event: T,
    ) {
        // Reserve the original allocation for one subscriber. A local game
        // therefore gets even a large event without a deep copy.
        let mut targets = clients
            .iter()
            .filter(|(_, interest)| interest.sent.contains(&pos.column()))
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
    pub(crate) fn covers(&self, column: ColumnPos) -> bool {
        self.sent.contains(&column) || self.wants(column)
    }

    /// Tell how many columns the view reaches on each side.
    pub(crate) fn radius(&self) -> u32 {
        self.radius
    }

    /// Only active demand can keep a job alive after recentering.
    pub(crate) fn wants(&self, column: ColumnPos) -> bool {
        self.center.is_some_and(|center| {
            center.chebyshev_distance(column) <= self.radius
        })
    }

    /// Tell how far a column lies from the player, squared, once anybody knows where that is.
    pub(crate) fn distance(&self, column: ColumnPos) -> Option<i64> {
        // Widen before squaring.
        let center = self.center?.as_i64vec2();
        Some(column.as_i64vec2().distance_squared(center))
    }

    /// Queue the missing columns of the view around a new center, nearest first.
    fn recenter(&mut self, center: ColumnPos, border: i32) {
        self.center = Some(center);
        let mut missing: Vec<_> = WorldBorder(border)
            .columns(center, self.radius)
            .filter(|column| !self.sent.contains(column))
            .collect();
        missing.sort_unstable_by_key(|&column| self.distance(column));
        self.pending = missing.into();
        self.curious = true;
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
            let chunk = BlockPos::from(pose.position).chunk();
            // Both sides wall off a gap, so only a body that is in there already is stuck.
            // Nobody gets into one, and so nobody is saved where the next session would refuse.
            if requests.traps(&pose.bounds()) {
                tracing::error!(
                    "disconnecting {client}: a damaged chunk around {}",
                    pose.position
                );
                refusals.refuse(client, Self::DAMAGED);
                continue;
            }
            let center = chunk.column();
            if interest.center != Some(center) {
                resubscribed = true;
                // Keep a travel buffer only for movement. An explicit shrink should
                // release the outer ring even for a one-column change.
                let ring = u32::from(interest.center.is_some());
                let buffer = interest.radius.saturating_add(ring);
                interest.sent.retain(|&column| {
                    let kept = center.chebyshev_distance(column) <= buffer;
                    if !kept {
                        events.tell(
                            client,
                            TerrainEvent::Unload(ColumnUnload(column)),
                        );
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
            } else if std::mem::take(&mut interest.curious) {
                requests.look_ahead(center, interest.radius);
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
        mut clients: Query<'_, '_, (Entity, Option<&Backlog>, &mut Self)>,
        chunks: Res<'_, ChunkMap>,
        jobs: Res<'_, ColumnLoader>,
        (registry, frames): (Res<'_, Registry>, Res<'_, FrameCount>),
        mut events: MessageWriter<'_, ToClients<TerrainEvent>>,
    ) {
        let blocks = &registry.0.blocks;
        for (client, backlog, mut interest) in &mut clients {
            let targets = SendTargets::Single(client.into());
            let behind = backlog.map_or(0, Backlog::bytes);
            // A server that was late runs many ticks at once, and they share one budget.
            let (update, spent) = interest.spent;
            let mut spent = if update == frames.0 { spent } else { 0 };
            while behind + spent < Self::BUDGET
                && let Some(&column) = interest.pending.front()
                && let Some(climate) = jobs.climate(column)
            {
                interest.pending.pop_front();
                interest.sent.insert(column);
                let layers = ChunkPos::column_layers(column).map(|pos| {
                    // Without the layer the client could not finish the column.
                    let Some(chunk) = chunks.0.get(&pos) else {
                        return TerrainEvent::Damaged(pos);
                    };
                    let tended = chunk.tended.iter();
                    let tended = tended.map(|(&index, &hour)| (index, hour));
                    let tended = tended.filter(|&(index, _)| {
                        blocks.is_timed(chunk.cell(index).occupant())
                    });
                    let farms = chunk.farms.iter();
                    TerrainEvent::Data(
                        ChunkData::builder()
                            .pos(pos)
                            // Share one immutable snapshot across subscribers until the next edit.
                            .cells(chunk.cells.clone())
                            .notes(chunk.client_notes())
                            .tended(tended.collect())
                            .farms(
                                farms
                                    .map(|(&index, farm)| (index, farm.into()))
                                    .collect(),
                            )
                            .build(),
                    )
                });
                let climate = TerrainEvent::Climate(climate.clone());
                for message in std::iter::once(climate).chain(layers) {
                    spent += message.size();
                    events.write(ToClients { targets, message });
                }
                interest.spent = (frames.0, spent);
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
            interested.sent.insert(chunk.column());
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
                assert!(sent.contains(&chunk.column()));
                assert!(peers.insert(peer));
                let TerrainEvent::Batch(batch) = &event.message else {
                    unreachable!()
                };
                owners += usize::from(batch.changes.as_ptr() == original);
            }
            assert_eq!(owners, 1);
        }
    }

    /// A client gets its whole view first. Then somebody looks beyond it, once for each place.
    #[test]
    fn whole_views_look_ahead_once() {
        use bevy::ecs::system::RunSystemOnce;

        let mut h = crate::tests::Harness::new("curious");
        let world = h.app.world_mut();
        let pose = PlayerPose::builder().position(default());
        let player = world.spawn(pose.yaw(0.).pitch(0.).build()).id();
        let session = Session {
            player,
            allowance: default(),
        };
        let interest = Interest::builder().radius(1).build();
        let client = world.spawn((session, interest)).id();
        let mut curious = |done: bool| {
            let mut interest = world.get_mut::<Interest>(client).unwrap();
            if done {
                interest.pending.clear();
            }
            world.run_system_once(Interest::plan).unwrap();
            world.get::<Interest>(client).unwrap().curious
        };
        assert_eq!(
            [false, false, true, false].map(&mut curious),
            [true, true, false, false]
        );
    }

    /// Only missing columns are queued, the own one first, even at the far walls.
    #[test]
    fn missing_columns_wait_nearest_first() {
        let far = WorldBorder(i32::MAX).chunk_range();
        for center in [IVec2::new(3, -1), IVec2::splat(*far.end())] {
            let mut interest = Interest::builder().radius(2).build();
            interest.sent.insert(ColumnPos(center - IVec2::X));
            interest.recenter(ColumnPos(center), i32::MAX);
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
            assert!(!interest.pending.contains(&ColumnPos(center - IVec2::X)));
        }
    }
}
