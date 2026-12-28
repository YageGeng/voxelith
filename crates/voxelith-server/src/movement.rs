use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use bevy::{
    ecs::system::SystemParam,
    math::{DVec2, DVec3},
    prelude::*,
};
use bevy_replicon::prelude::*;
use voxelith_core::{
    Aabb, BlockPos, CellState, Content, GameMode, Ray, ShapeBox, WorldBorder,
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

/// How a player moves, as the server measures it for everybody who asks: animals, shields,
/// bows and the hunger.
#[derive(Component, Default)]
pub(crate) struct Gait {
    /// Blocks per second on the level, over the last whole stretch.
    speed: f64,
    /// Whether the player crouched at the end of it, and was no faster than that.
    low: bool,
    stretch: Stretch,
    /// The blocks of the accepted moves since the hunger last asked, the time that they had
    /// and their number, because a burst can span more than one tick.
    moves: Option<(f64, Duration, u32)>,
}

/// The time over which a speed is measured.
#[derive(Default)]
struct Stretch {
    since: Duration,
    /// Where the player was a tick ago.
    at: Option<DVec3>,
    /// The blocks since the beginning.
    path: f64,
}

impl Gait {
    /// Speeds are measured over this time, since moves come in bursts.
    const STRETCH: Duration = Duration::from_millis(250);
    /// Slower than this counts as standing, in blocks per second.
    const REST: f64 = 0.3;
    /// Nobody this fast sneaks any more.
    const SNEAK: f64 =
        f64::midpoint(PlayerPose::SNEAK_SPEED, PlayerPose::WALK_SPEED);
    /// Everybody faster than this runs.
    const RUN: f64 =
        f64::midpoint(PlayerPose::WALK_SPEED, PlayerPose::SPRINT_SPEED);

    /// Follow a player for one tick. A frame that comes late gives nobody away, and nobody
    /// hides a run by going in circles, because every step counts.
    fn follow(&mut self, pose: &PlayerPose, now: Duration) {
        let at = pose.position;
        let before = self.stretch.at.replace(at).unwrap_or(at);
        self.stretch.path += before.xz().distance(at.xz());
        let passed = now.saturating_sub(self.stretch.since);
        if passed < Self::STRETCH {
            return;
        }
        self.speed = self.stretch.path / passed.as_secs_f64();
        self.low = pose.sneaking && self.speed < Self::SNEAK;
        self.stretch.since = now;
        self.stretch.path = 0.;
    }

    /// Count one accepted move that this much time had passed before.
    fn count(&mut self, blocks: f64, elapsed: Duration) {
        let (path, _, samples) = self.moves.get_or_insert((0., elapsed, 0));
        *path += blocks;
        *samples += 1;
    }

    /// Tell whether the moves since the last call were a sprint, for somebody who gets this
    /// part of the usual speed out of the legs.
    pub(crate) fn sprinted(&mut self, pace: f64) -> bool {
        self.moves.take().is_some_and(|(path, elapsed, samples)| {
            // Six walking samples cover 100 ms even if delivered in a single 50 ms tick.
            let sampled = f64::from(samples) / PlayerPose::MOVEMENT_HZ;
            path > Self::RUN * pace * elapsed.as_secs_f64().max(sampled)
        })
    }

    /// Tell whether somebody crouches, and not only says so.
    pub(crate) fn is_low(&self) -> bool {
        self.low
    }

    /// Tell whether the feet move at all, in any posture.
    pub(crate) fn is_moving(&self) -> bool {
        self.speed > Self::REST
    }

    /// Tell whether somebody is faster than any walk.
    pub(crate) fn is_running(&self) -> bool {
        self.speed > Self::RUN
    }
}

impl ChunkMap {
    /// Find the first thing that a player aims at along a line, by the rule of the
    /// crosshair. Nobody can tell what is in terrain that is not there, so that stops every
    /// line, also at its very beginning.
    pub(crate) fn aim(
        &self,
        content: &Content,
        line: &Ray,
    ) -> Option<BlockPos> {
        let cell = |at| self.cell(at);
        self.first(line, |pos, out| {
            content.selection_boxes(pos, self.blank(pos), cell, out)
        })
    }

    /// Find the first thing along a line that stops a body, by the same rule.
    pub(crate) fn wall(
        &self,
        content: &Content,
        line: &Ray,
    ) -> Option<BlockPos> {
        self.first(line, |pos, out| {
            if let Some(cell) = self.cell(pos) {
                content.blocks.collision_boxes(cell, pos, out);
            }
            pos
        })
    }

    /// Follow a line through these boxes, up to the end of the known terrain.
    fn first(
        &self,
        line: &Ray,
        boxes: impl Fn(BlockPos, &mut Vec<Aabb>) -> BlockPos,
    ) -> Option<BlockPos> {
        // A line skips whatever is around its own beginning.
        let start = BlockPos::from(line.origin);
        if start.in_world() && self.cell(start).is_none() {
            return Some(start);
        }
        let hit = line.cast(|pos, out| {
            if self.cell(pos).is_some() {
                return boxes(pos, out);
            }
            out.push(ShapeBox::FULL.to_aabb(pos));
            pos
        });
        hit.map(|hit| hit.pos)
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

    /// Lend the same definitions to whoever changes something else at the same time.
    pub(crate) fn shared(&self) -> &Arc<Content> {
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

    /// Find what a player aims at, see [`ChunkMap::aim`].
    pub(crate) fn aim(&self, line: &Ray) -> Option<BlockPos> {
        self.chunks.aim(self.content(), line)
    }

    /// Find what stops a hand or a look, see [`ChunkMap::wall`].
    pub(crate) fn wall(&self, line: &Ray) -> Option<BlockPos> {
        self.chunks.wall(self.content(), line)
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
                &mut Gait,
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
            let Ok((mut pose, inventory, mut state, mut gait, carries)) =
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
            gait.count(distance, elapsed);
            // Probe the same partial collision boxes used to validate the move. Grabbing
            // a scaffold ends a fall like the ground, so it saves nobody from the damage.
            let grounded = PlayerPose::is_held(next.position, |pos| {
                world.is_climbable(pos)
            }) || PlayerPose::hull_at(next.position)
                .sweep(DVec3::NEG_Y * PlayerPose::GROUND_PROBE, |cell, out| {
                    world.collision_boxes(cell, out)
                })
                .1
                .y;
            let wet = world.is_fluid(BlockPos::from(next.position));
            // Update death immediately so later samples cannot move a dead player.
            state.track_fall(next.position.y, grounded, wet, now.as_secs_f64());
        }
        for (pose, _, _, mut gait, _) in &mut players {
            gait.follow(&pose, now);
        }
    }
}
