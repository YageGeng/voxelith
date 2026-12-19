use std::collections::{HashSet, VecDeque};

use bevy::prelude::*;
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockPos, ChunkPos, WorldBorder};
use voxelith_protocol::{ChunkData, ChunkUnload, ColumnClimate, PlayerPose};

use crate::{ChunkMap, save::SaveQueue, session::Session, world::ColumnLoader};

/// The queue tracks unsent demand; sent chunks survive one extra ring.
#[derive(Component, TypedBuilder)]
pub struct Interest {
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
    pub const BUDGET: usize = 128;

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

    /// Rebuild full-height demand only on a horizontal crossing or first join.
    fn recenter(&mut self, center: ChunkPos, border: i32) {
        self.pending.clear();
        // Ignore columns that only touch a wall, matching the client's load count.
        let (first, last) = WorldBorder(border).chunk_range().into_inner();
        let extent = |axis: i32| {
            axis.saturating_sub_unsigned(self.radius).max(first)
                ..=axis.saturating_add_unsigned(self.radius).min(last)
        };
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

    /// Send unloads outside the buffer and prefetch the next two batches.
    pub(crate) fn plan(
        mut clients: Query<'_, '_, (Entity, &Session, &mut Self)>,
        players: Query<'_, '_, &PlayerPose>,
        chunks: Res<'_, ChunkMap>,
        queue: Res<'_, SaveQueue>,
        mut jobs: ResMut<'_, ColumnLoader>,
        mut unloads: MessageWriter<'_, ToClients<ChunkUnload>>,
    ) -> bool {
        // Sending a snapshot changes Interest but never removes a subscription.
        let mut resubscribed = false;
        for (client, session, mut interest) in &mut clients {
            let Ok(pose) = players.get(session.player) else {
                continue;
            };
            let center = BlockPos(pose.position.floor().as_ivec3()).chunk();
            if interest.center.map(|old| old.0.xz()) != Some(center.0.xz()) {
                resubscribed = true;
                interest.recenter(center, jobs.border());
                let buffer = interest.radius.saturating_add(1);
                // Horizontal eviction drops every sent layer in a column together.
                interest
                    .climate_sent
                    .retain(|&column| Self::distance(center, column) <= buffer);
                interest.sent.retain(|&pos| {
                    if Self::distance(center, pos.0.xz()) <= buffer {
                        return true;
                    }
                    unloads.write(ToClients {
                        targets: SendTargets::Single(client.into()),
                        message: ChunkUnload { pos },
                    });
                    false
                });
            }
            if interest.center != Some(center) {
                // Vertical crossings change priority but never drop a layer.
                interest.center = Some(center);
                // Widen before squaring so high altitude cannot overflow the key.
                interest.pending.make_contiguous().sort_unstable_by_key(
                    |pos| {
                        (pos.0.as_i64vec3() - center.0.as_i64vec3())
                            .length_squared()
                    },
                );
            }
            for &pos in interest.pending.iter().take(2 * Self::BUDGET) {
                jobs.request(pos, &chunks, &queue);
            }
        }
        resubscribed
    }

    /// Stop at the first unfinished task so faster jobs cannot jump the queue.
    pub(crate) fn send(
        mut clients: Query<'_, '_, (Entity, &mut Self)>,
        chunks: Res<'_, ChunkMap>,
        jobs: Res<'_, ColumnLoader>,
        mut climates: MessageWriter<'_, ToClients<ColumnClimate>>,
        mut data: MessageWriter<'_, ToClients<ChunkData>>,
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
                    climates.write(ToClients {
                        targets,
                        message: jobs.climate(column).clone(),
                    });
                }
                data.write(ToClients {
                    targets,
                    message: ChunkData {
                        pos,
                        storage: chunk.storage.clone(),
                    },
                });
                interest.pending.pop_front();
                interest.sent.insert(pos);
            }
        }
    }
}
