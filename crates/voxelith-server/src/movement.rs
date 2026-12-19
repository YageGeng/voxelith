use std::time::Duration;

use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{Aabb, BlockId, BlockPos, Content};
use voxelith_protocol::{Correction, PlayerMove, PlayerPose};

use crate::{ChunkMap, WorldSave, session::Session, world::Registry};

#[derive(SystemParam)]
pub(crate) struct Movement<'w> {
    save: Res<'w, WorldSave>,
    chunks: Res<'w, ChunkMap>,
    registry: Res<'w, Registry>,
}

impl Movement<'_> {
    /// Share immutable definitions without exposing ECS resources to item systems.
    pub(crate) fn content(&self) -> &Content {
        &self.registry.0
    }

    /// Freeze drops over unknown terrain, including at vertical layer boundaries.
    pub(crate) fn resident(&self, pos: DVec3) -> bool {
        let cell = pos.floor().as_ivec3();
        let here = BlockPos(cell).chunk();
        let below = BlockPos(cell.saturating_sub(IVec3::Y)).chunk();
        self.chunks.0.contains_key(&here)
            && (here == below || self.chunks.0.contains_key(&below))
    }

    /// Resolve one live cell so sleeping drops can detect a removed support.
    pub(crate) fn block(&self, cell: BlockPos) -> Option<BlockId> {
        self.chunks
            .0
            .get(&cell.chunk())
            .map(|chunk| chunk.get(cell.local()))
    }

    /// Apply the fluid fall limit only inside known fluid cells.
    pub(crate) fn is_fluid(&self, cell: BlockPos) -> bool {
        self.block(cell)
            .and_then(|id| self.content().blocks.def(id))
            .is_some_and(|def| def.fluid)
    }

    /// Check the endpoint against the authoritative world and the elapsed budget.
    fn valid(
        &self,
        previous: DVec3,
        movement: &PlayerPose,
        elapsed: Duration,
    ) -> bool {
        let delta = movement.position - previous;
        // Match the precision of the displacement at the acceptance threshold.
        let limit = PlayerPose::MAX_SPEED * elapsed.as_secs_f64()
            + PlayerPose::MOVEMENT_SLACK;
        // Reject non-finite input before converting any coordinates to cells.
        if !movement.position.is_finite()
            || !movement.yaw.is_finite()
            || !movement.pitch.is_finite()
            || delta.xz().length() > limit
            || delta.y > limit
        {
            return false;
        }
        // The wall constrains the full body even where terrain has yet to load.
        let bounds = PlayerPose::bounds_at(movement.position);
        if !voxelith_core::WorldBorder(self.save.border())
            .contains_body(&bounds)
        {
            return false;
        }
        // Players and drops must agree on partial-cell collision geometry.
        !bounds.intersects(|pos, out| self.collision_boxes(pos, out))
    }

    /// Use only resident terrain because generation could undo a saved excavation.
    pub(crate) fn collision_boxes(&self, pos: BlockPos, out: &mut Vec<Aabb>) {
        if let Some(chunk) = self.chunks.0.get(&pos.chunk()) {
            self.registry.0.blocks.collision_boxes(
                chunk.get(pos.local()),
                pos,
                out,
            );
        }
    }

    /// Reset elapsed time even on rejection. Each sample gets at least one tick.
    pub fn receive(
        world: Movement<'_>,
        time: Res<'_, Time<Fixed>>,
        mut sessions: Query<'_, '_, &mut Session>,
        mut players: Query<'_, '_, &mut PlayerPose>,
        mut moves: MessageReader<'_, '_, FromClient<PlayerMove>>,
        mut corrections: MessageWriter<'_, ToClients<Correction>>,
    ) {
        let now = time.elapsed();
        for movement in moves.read() {
            let ClientId::Client(client) = movement.client_id else {
                continue;
            };
            let Ok(mut session) = sessions.get_mut(client) else {
                continue;
            };
            let Ok(mut pose) = players.get_mut(session.player) else {
                continue;
            };
            let last = session.last_move.replace(now).unwrap_or(now);
            let elapsed = now.saturating_sub(last).max(time.timestep());
            if world.valid(pose.position, &movement.message.0, elapsed) {
                *pose = movement.message.0;
            } else {
                corrections.write(ToClients {
                    targets: SendTargets::Single(movement.client_id),
                    message: Correction {
                        position: pose.position,
                    },
                });
            }
        }
    }
}
