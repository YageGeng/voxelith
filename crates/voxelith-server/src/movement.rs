use std::time::Duration;

use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{
    Aabb, BlockPos, CellState, Content, GameMode, WorldBorder,
};
use voxelith_protocol::{Correction, PlayerMove, PlayerPose};

use crate::{
    ChunkMap, PlayerInventory, PlayerVitals, WorldClock, WorldRules,
    session::Session, world::Registry,
};

#[derive(SystemParam)]
pub(crate) struct Movement<'w> {
    rules: Res<'w, WorldRules>,
    chunks: Res<'w, ChunkMap>,
    registry: Res<'w, Registry>,
}

/// Keep movement traffic together with the simulation inputs it produces.
#[derive(SystemParam)]
pub(crate) struct MovementMessages<'w, 's> {
    moves: MessageReader<'w, 's, FromClient<PlayerMove>>,
    corrections: MessageWriter<'w, ToClients<Correction>>,
}

impl Movement<'_> {
    /// Share immutable definitions without exposing ECS resources to item systems.
    pub(crate) fn content(&self) -> &Content {
        &self.registry.0
    }

    /// Share the rules of the world with whatever moves in it.
    pub(crate) fn rules(&self) -> &WorldRules {
        &self.rules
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
    pub(crate) fn cell(&self, pos: BlockPos) -> Option<CellState> {
        self.chunks.cell(pos)
    }

    /// Apply the fluid fall limit only inside known fluid cells.
    pub(crate) fn is_fluid(&self, pos: BlockPos) -> bool {
        self.chunks
            .block(pos)
            .is_some_and(|id| self.content().blocks.is_fluid(id))
    }

    /// Look for something to climb. Unknown terrain offers nothing.
    fn is_climbable(&self, pos: BlockPos) -> bool {
        self.chunks
            .block(pos)
            .is_some_and(|id| self.content().blocks.is_climbable(id))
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
        // Apply the session border to the full body even outside loaded terrain.
        let bounds = PlayerPose::bounds_at(movement.position);
        if !WorldBorder(self.rules.border).contains_body(&bounds) {
            return false;
        }
        // Players and drops must agree on partial-cell collision geometry.
        !bounds.intersects(|pos, out| self.collision_boxes(pos, out))
    }

    /// Use only resident terrain because generation could undo a saved excavation.
    pub(crate) fn collision_boxes(&self, pos: BlockPos, out: &mut Vec<Aabb>) {
        if let Some(cell) = self.cell(pos) {
            self.content().blocks.collision_boxes(cell, pos, out);
        }
    }

    /// Find what a player aims at in a loaded cell, by the rule of the crosshair.
    pub(crate) fn selection_boxes(
        &self,
        pos: BlockPos,
        out: &mut Vec<Aabb>,
    ) -> BlockPos {
        let blank = self.chunks.blank(pos);
        let cell = |at| self.cell(at);
        self.content().selection_boxes(pos, blank, cell, out)
    }

    /// Shorten the motion of a body that would leave the world.
    pub(crate) fn confine(&self, body: &Aabb, motion: DVec3) -> DVec3 {
        WorldBorder(self.rules.border).confine(body, motion)
    }

    /// Tell whether the terrain of a cell inside the world is not there yet.
    pub(crate) fn is_missing(&self, pos: BlockPos) -> bool {
        pos.in_world()
            && WorldBorder(self.rules.border).contains_block(pos)
            && self.cell(pos).is_none()
    }

    /// Reset elapsed time even on rejection. Each sample gets at least one tick.
    pub fn receive(
        world: Movement<'_>,
        (time, clock): (Res<'_, Time<Fixed>>, Res<'_, WorldClock>),
        mut sessions: Query<'_, '_, &mut Session>,
        mut players: Query<
            '_,
            '_,
            (&mut PlayerPose, &PlayerInventory, &mut PlayerVitals),
        >,
        mut messages: MovementMessages<'_, '_>,
    ) {
        // Pausing must not accumulate a movement allowance or age fall damage.
        let now = clock.elapsed;
        for movement in messages.moves.read() {
            let ClientId::Client(client) = movement.client_id else {
                continue;
            };
            let Ok(mut session) = sessions.get_mut(client) else {
                continue;
            };
            let Ok((mut pose, inventory, mut state)) =
                players.get_mut(session.player)
            else {
                continue;
            };
            // Ignore stale movement outright while waiting for a respawn.
            if state.vitals.dead.is_some() {
                continue;
            }
            let last = session.last_move.replace(now).unwrap_or(now);
            let elapsed = now.saturating_sub(last).max(time.timestep());
            let next = movement.message.0;
            if !world.valid(pose.position, &next, elapsed) {
                messages.corrections.write(ToClients {
                    targets: SendTargets::Single(movement.client_id),
                    message: Correction {
                        position: pose.position,
                    },
                });
                continue;
            }
            let previous = pose.position;
            *pose = next;
            if inventory.mode != GameMode::Survival {
                continue;
            }
            // Preserve the measured interval and count only validated samples in bursts.
            let (distance, _, samples) =
                session.horizontal_motion.get_or_insert((0., elapsed, 0));
            *distance += previous.xz().distance(next.position.xz());
            *samples += 1;
            // Probe the same partial collision boxes used to validate the move. Grabbing
            // a scaffold ends a fall like the ground, so it saves nobody from the damage.
            let grounded = PlayerPose::is_held(next.position, |pos| {
                world.is_climbable(pos)
            }) || PlayerPose::bounds_at(next.position)
                .sweep(DVec3::NEG_Y * PlayerPose::GROUND_PROBE, |cell, out| {
                    world.collision_boxes(cell, out)
                })
                .1
                .y;
            let wet =
                world.is_fluid(BlockPos(next.position.floor().as_ivec3()));
            // Update death immediately so later samples cannot move a dead player.
            state.track_fall(next.position.y, grounded, wet, now.as_secs_f64());
        }
    }
}
