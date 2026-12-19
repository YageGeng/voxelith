use std::collections::{HashSet, VecDeque};

use bevy::prelude::*;
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockPos, CHUNK_LAYERS, ChunkPos};
use voxelith_protocol::{ChunkData, ChunkUnload, PlayerPose};

use crate::{ChunkMap, save::SaveQueue, session::Session, world::Generation};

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
}

impl Interest {
    /// Bound per-client traffic while filling the default view in 28 ticks.
    pub const BUDGET: usize = 128;

    /// Include pending demand and the extra ring retained by this subscriber.
    pub(crate) fn covers(&self, pos: ChunkPos) -> bool {
        self.sent.contains(&pos)
            || self.center.is_some_and(|center| {
                Self::distance(center, pos) <= self.radius
            })
    }

    /// Measure column separation without subtracting signed coordinates.
    fn distance(center: ChunkPos, pos: ChunkPos) -> u32 {
        let dx = center.0.x.abs_diff(pos.0.x);
        let dz = center.0.z.abs_diff(pos.0.z);
        dx.max(dz)
    }

    /// Rebuild nearest-first demand only on a chunk crossing or first join.
    fn recenter(&mut self, center: ChunkPos) {
        self.center = Some(center);
        self.pending.clear();
        let extent = |axis: i32| {
            axis.saturating_sub_unsigned(self.radius)
                ..=axis.saturating_add_unsigned(self.radius)
        };
        for z in extent(center.0.z) {
            for x in extent(center.0.x) {
                for y in 0..CHUNK_LAYERS {
                    let pos = ChunkPos(IVec3::new(x, y, z));
                    if !self.sent.contains(&pos) {
                        self.pending.push_back(pos);
                    }
                }
            }
        }
        // Widen before squaring so high altitude cannot overflow the key.
        self.pending.make_contiguous().sort_unstable_by_key(|pos| {
            (pos.0.as_i64vec3() - center.0.as_i64vec3()).length_squared()
        });
    }

    /// Send unloads outside the buffer and prefetch the next two batches.
    pub(crate) fn plan(
        mut clients: Query<'_, '_, (Entity, &Session, &mut Self)>,
        players: Query<'_, '_, &PlayerPose>,
        mut chunks: ResMut<'_, ChunkMap>,
        queue: Res<'_, SaveQueue>,
        mut jobs: ResMut<'_, Generation>,
        mut unloads: MessageWriter<'_, ToClients<ChunkUnload>>,
    ) {
        for (client, session, mut interest) in &mut clients {
            let Ok(pose) = players.get(session.player) else {
                continue;
            };
            let center = BlockPos(pose.position.floor().as_ivec3()).chunk();
            if interest.center != Some(center) {
                interest.recenter(center);
                let buffer = interest.radius.saturating_add(1);
                interest.sent.retain(|&pos| {
                    if Self::distance(center, pos) <= buffer {
                        return true;
                    }
                    unloads.write(ToClients {
                        targets: SendTargets::Single(client.into()),
                        message: ChunkUnload { pos },
                    });
                    false
                });
            }
            for &pos in interest.pending.iter().take(2 * Self::BUDGET) {
                if !chunks.0.contains_key(&pos) {
                    jobs.request(pos, &queue, &mut chunks);
                }
            }
        }
    }

    /// Stop at the first unfinished task so faster jobs cannot jump the queue.
    pub(crate) fn send(
        mut clients: Query<'_, '_, (Entity, &mut Self)>,
        chunks: Res<'_, ChunkMap>,
        jobs: Res<'_, Generation>,
        mut data: MessageWriter<'_, ToClients<ChunkData>>,
    ) {
        for (client, mut interest) in &mut clients {
            for _ in 0..Self::BUDGET {
                let Some(&pos) = interest.pending.front() else {
                    break;
                };
                // Skip known failures so one bad file cannot stall all later snapshots.
                if jobs.failed.contains(&pos) {
                    interest.pending.pop_front();
                    continue;
                }
                let Some(chunk) = chunks.0.get(&pos) else {
                    break;
                };
                data.write(ToClients {
                    targets: SendTargets::Single(client.into()),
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
