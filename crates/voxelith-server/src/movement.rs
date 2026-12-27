use std::time::{Duration, Instant};

use bevy::{
    ecs::system::SystemParam,
    math::{DVec2, DVec3},
    prelude::*,
};
use bevy_replicon::prelude::*;
use voxelith_core::{
    Aabb, BlockPos, CellState, Content, GameMode, WorldBorder,
};
use voxelith_protocol::{Carrying, Correction, PlayerMove, PlayerPose};

use crate::{
    ChunkMap, PlayerInventory, PlayerVitals, WorldClock, WorldRules,
    session::Session, world::Registry,
};

/// How far a player may still go. Every moment adds to it up to a limit, however many
/// moves arrive in the meantime.
#[derive(Clone, Copy, Default)]
pub(crate) struct Allowance {
    /// The time of the last move, and the blocks that were left after it, on the level and
    /// upwards. A new player and one who was moved by the server may use all of the limit.
    last: Option<(Duration, DVec2)>,
    /// When the log last told about a refused move. Real time counts here, because a night
    /// that is slept through takes many hours of the game at once.
    warned: Option<Instant>,
}

impl Allowance {
    /// The seconds that a connection may stall before a runner loses the way behind it.
    const STALL: f64 = 1.;
    /// Forgive clocks that do not agree and steps that are cut in another place.
    const MARGIN: f64 = 1.25;
    /// The least time between two log lines about refused moves, which come in bursts.
    const QUIET: Duration = Duration::from_secs(5);

    /// Tell the speed that nobody passes on the level and upwards, in blocks per second.
    /// Stairs lead a runner up while the way on the level stays the same, so the two are
    /// apart. Falls have no limit here.
    fn speed(mode: GameMode, pace: f64) -> DVec2 {
        match mode {
            GameMode::Survival => {
                DVec2::new(PlayerPose::SPRINT_SPEED, PlayerPose::FLY_SPEED)
                    * pace
                    * Self::MARGIN
            },
            GameMode::Creative => DVec2::splat(PlayerPose::MAX_SPEED),
        }
    }

    /// Give back all of the limit to a player who was moved by the server.
    pub(crate) fn reset(&mut self) {
        self.last = None;
    }

    /// Add the time since the last move, which is returned with the blocks now left.
    fn refill(&mut self, now: Duration, speed: DVec2) -> (Duration, DVec2) {
        let most = speed * Self::STALL + PlayerPose::MOVEMENT_SLACK;
        let (last, left) = self.last.unwrap_or((now, most));
        let elapsed = now.saturating_sub(last);
        let blocks = (left + speed * elapsed.as_secs_f64()).min(most);
        self.last = Some((now, blocks));
        (elapsed, blocks)
    }

    /// Tell whether a refused move is worth another line in the log.
    fn warns(&mut self) -> bool {
        let due = self.warned.is_none_or(|last| last.elapsed() >= Self::QUIET);
        if due {
            self.warned = Some(Instant::now());
        }
        due
    }

    /// Charge an accepted move.
    fn spend(&mut self, way: DVec2) {
        if let Some((_, blocks)) = &mut self.last {
            *blocks -= way;
        }
    }
}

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

    /// Lend the terrain to whoever looks at many cells of it.
    pub(crate) fn chunks(&self) -> &ChunkMap {
        &self.chunks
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

    /// Check the endpoint against the authoritative world, the elapsed time and the blocks
    /// that are left.
    fn valid(
        &self,
        previous: DVec3,
        movement: &PlayerPose,
        (elapsed, blocks): (Duration, DVec2),
    ) -> bool {
        let delta = movement.position - previous;
        // Match the precision of the displacement at the acceptance threshold.
        let limit = PlayerPose::MAX_SPEED * elapsed.as_secs_f64()
            + PlayerPose::MOVEMENT_SLACK;
        // Reject non-finite input before converting any coordinates to cells.
        if !movement.is_finite()
            || delta.xz().length() > limit.min(blocks.x)
            || delta.y > limit.min(blocks.y)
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

    /// Count elapsed time even on rejection. For a single step each sample gets at least one
    /// tick, but only the allowance decides how far many of them lead.
    pub fn receive(
        world: Movement<'_>,
        (time, clock): (Res<'_, Time<Fixed>>, Res<'_, WorldClock>),
        mut sessions: Query<'_, '_, &mut Session>,
        mut players: Query<
            '_,
            '_,
            (
                &mut PlayerPose,
                &PlayerInventory,
                &mut PlayerVitals,
                Has<Carrying>,
            ),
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
            let Ok((mut pose, inventory, mut state, carries)) =
                players.get_mut(session.player)
            else {
                continue;
            };
            // Ignore stale movement outright while waiting for a respawn.
            if state.vitals.dead.is_some() {
                continue;
            }
            // A body in the cold is slower, and nobody can make up for it with many moves.
            // Nobody sprints with an animal in both arms.
            let load = if carries { PlayerPose::LADEN } else { 1. };
            let pace = state.vitals.pace() * load;
            let speed = Allowance::speed(inventory.mode, pace);
            let (elapsed, blocks) = session.allowance.refill(now, speed);
            let elapsed = elapsed.max(time.timestep());
            let next = movement.message.0;
            if !world.valid(pose.position, &next, (elapsed, blocks)) {
                if session.allowance.warns() {
                    tracing::warn!(
                        "refused a move of {client} from {} to {} with {blocks:.2} \
                         blocks left at {speed:.2} per second, on the level and up",
                        pose.position,
                        next.position
                    );
                }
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
            let distance = previous.xz().distance(next.position.xz());
            let rise = (next.position.y - previous.y).max(0.);
            session.allowance.spend(DVec2::new(distance, rise));
            if inventory.mode != GameMode::Survival {
                continue;
            }
            // Preserve the measured interval and count only validated samples in bursts.
            let (total, _, samples) =
                session.horizontal_motion.get_or_insert((0., elapsed, 0));
            *total += distance;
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
