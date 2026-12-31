//! How players move, how far they may go, and how fast they really are.
use std::time::{Duration, Instant};

use bevy::{
    ecs::system::SystemParam,
    math::{DVec2, DVec3},
    prelude::*,
};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockPos, Climb, GameMode, WorldBorder};
use voxelith_protocol::{
    Carrying, Correction, PlayerMove, PlayerPose, Posture,
};

use crate::streaming::Tell;
use crate::{
    PlayerInventory, PlayerVitals, WorldClock, held_use::HeldUse,
    session::Session, world::Terrain,
};

/// How far a player may still go. Every moment adds to it up to a limit, however many
/// moves arrive in the meantime.
#[derive(Clone, Copy, Default)]
pub(crate) struct Allowance {
    /// The time of the last move, and the seconds that were left after it, on the level and
    /// upwards. A new player and one who was moved by the server may use all of the limit.
    ///
    /// Seconds count the same on land and in water, so a burst of moves that crosses the
    /// shore is charged for each part at the speed of that part.
    last: Option<(Duration, DVec2)>,
    /// When the log last told about a refused move. Real time counts here, because a night
    /// that is slept through takes many hours of the game at once.
    warned: Option<Instant>,
    /// The tick of the last move, and how many moves there have been in it.
    burst: (Duration, u32),
}

impl Allowance {
    /// The seconds that a connection may stall before a runner loses the way behind it.
    const STALL: f64 = 1.;
    /// Forgive clocks that do not agree and steps that are cut in another place.
    const MARGIN: f64 = 1.25;
    /// The least time between two log lines about refused moves, which come in bursts.
    const QUIET: Duration = Duration::from_secs(5);

    /// So many moves are looked at in one tick, which is more than a client sends in four
    /// seconds. Each of them has to be compared with the terrain.
    const BURST: u32 = 256;

    /// Tell the speed that nobody passes on the level and upwards, in blocks per second.
    /// Stairs lead a runner up while the way on the level stays the same, so the two are
    /// apart. Falls have no limit here.
    ///
    /// The body is in water only if it was there before and after the move.
    fn speed(
        mode: GameMode,
        pace: f64,
        carries: bool,
        (posture, in_water): (Posture, bool),
    ) -> DVec2 {
        let load = if carries { PlayerPose::LADEN } else { 1. };
        // Nobody sprints or swims with an animal in both arms.
        let level = match (posture, in_water) {
            (Posture::Flying, _) => PlayerPose::FLY_SPEED * load,
            (Posture::Swimming, true) if !carries => PlayerPose::SWIM_SPEED,
            (_, true) => PlayerPose::WADE_SPEED,
            (_, false) if carries => PlayerPose::WALK_SPEED,
            (_, false) => PlayerPose::SPRINT_SPEED,
        };
        match mode {
            GameMode::Survival => {
                DVec2::new(level, PlayerPose::FLY_SPEED * load)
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

    /// Add the time since the last move, which is returned with the blocks now left at this
    /// speed.
    fn refill(&mut self, now: Duration, speed: DVec2) -> (Duration, DVec2) {
        let most = Self::STALL + PlayerPose::MOVEMENT_SLACK / speed;
        let (last, left) = self.last.unwrap_or((now, most));
        let elapsed = now.saturating_sub(last);
        let seconds = (left + elapsed.as_secs_f64()).min(most);
        self.last = Some((now, seconds));
        (elapsed, seconds * speed)
    }

    /// Count one more move in this tick, and tell how many there are beyond the limit.
    fn excess(&mut self, now: Duration) -> u32 {
        let (tick, count) = &mut self.burst;
        if std::mem::replace(tick, now) != now {
            *count = 0;
        }
        *count = count.saturating_add(1);
        count.saturating_sub(Self::BURST)
    }

    /// Tell whether a refused move is worth another line in the log.
    fn warns(&mut self) -> bool {
        let due = self.warned.is_none_or(|last| last.elapsed() >= Self::QUIET);
        if due {
            self.warned = Some(Instant::now());
        }
        due
    }

    /// Charge an accepted move at the speed that it was allowed.
    fn spend(&mut self, way: DVec2, speed: DVec2) {
        if let Some((_, seconds)) = &mut self.last {
            *seconds -= way / speed;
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
    legs: Legs,
}

/// What the legs have done, for the hunger. Everything is measured in the even steps into which
/// clients cut their way.
#[derive(Default)]
struct Legs {
    /// What has come in since the last tick.
    batch: Batch,
    /// The time that no step has told about yet. It is less than nothing while steps come in
    /// faster than they were done.
    spare: f64,
    /// The steps of a sprint that hunger has not charged yet, because they came in at once, or
    /// a little less than none, because it goes by whole ticks.
    owed: f64,
}

/// The accepted moves of one tick.
#[derive(TypedBuilder)]
#[builder(field_defaults(default))]
struct Batch {
    /// The time since the moves before them.
    elapsed: f64,
    /// The way, in steps of a walk.
    way: f64,
    /// What it is if every move is one step: its part of a sprint, and the time that a walk
    /// would need for the slow ones among them, because the others may have taken the rest.
    sprint: f64,
    busy: f64,
    /// One of them is longer than any step.
    leaps: bool,
}

impl Default for Batch {
    /// Start a tick without any move.
    fn default() -> Self {
        Self::builder().build()
    }
}

impl Legs {
    /// How many times as long a step of a sprint is as one of a walk.
    const SPRINT: f64 = PlayerPose::SPRINT_SPEED / PlayerPose::WALK_SPEED;
    /// Places far away from the origin are a little rounded.
    const ROUNDING: f64 = 1.01;
    /// Steps can come in this much faster than they were done, once the way of the messages
    /// has become shorter.
    const EARLY: f64 = 0.25 * PlayerPose::MOVEMENT_HZ;
    /// No move stands for more steps than this.
    const MOST: f64 = Allowance::STALL * PlayerPose::MOVEMENT_HZ;

    /// Tell which part of a sprint so many steps are, if they are as long as this way.
    fn share(way: f64, steps: f64) -> f64 {
        ((way - steps) / (Self::SPRINT - 1.)).clamp(0., steps)
    }

    /// Take note of one move of so many blocks, as if all of them were on land, for somebody
    /// who gets this part of the usual speed out of the legs.
    fn add(&mut self, blocks: f64, elapsed: Duration, pace: f64) {
        let way =
            blocks * PlayerPose::MOVEMENT_HZ / (PlayerPose::WALK_SPEED * pace);
        let batch = &mut self.batch;
        batch.elapsed += elapsed.as_secs_f64() * PlayerPose::MOVEMENT_HZ;
        batch.way += way;
        batch.sprint += Self::share(way, 1.);
        batch.busy += way.min(1.);
        batch.leaps |= way > Self::SPRINT * Self::ROUNDING;
    }

    /// Tell whether this tick is one of a sprint. A burst of moves pays for all the ticks that
    /// it covers.
    ///
    /// Every step of a real client tells its own speed, however late it comes. If a client cuts
    /// its way otherwise, only the whole way and the real time count.
    // shortcut: this only estimates lost steps, and the transport within one process loses
    // none. A remote one should number the steps.
    fn sprints(&mut self, tick: Duration) -> bool {
        let batch = std::mem::take(&mut self.batch);
        self.spare = (self.spare + batch.elapsed).min(Self::MOST);
        if batch.leaps || batch.busy > self.spare + Self::EARLY {
            let steps = batch.way.min(self.spare.max(batch.elapsed));
            self.owed += Self::share(batch.way, steps);
            self.spare -= steps;
        } else {
            self.owed += batch.sprint;
            self.spare -= batch.busy;
        }
        self.spare = self.spare.max(-Self::EARLY);
        self.owed = self.owed.min(Self::MOST);
        let tick = tick.as_secs_f64() * PlayerPose::MOVEMENT_HZ;
        let sprints = self.owed > tick / 2.;
        if sprints {
            self.owed -= tick;
        }
        sprints
    }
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

    /// Every block of a swim counts as so many blocks of a sprint.
    const STROKE: f64 = PlayerPose::SPRINT_SPEED / PlayerPose::SWIM_SPEED;
    const WING: f64 = PlayerPose::SPRINT_SPEED / PlayerPose::FLY_SPEED;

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
        self.low =
            pose.posture == Posture::Sneaking && self.speed < Self::SNEAK;
        self.stretch.since = now;
        self.stretch.path = 0.;
    }

    /// Tell whether this tick is one of a sprint, which hunger asks once in each.
    pub(crate) fn sprints(&mut self, tick: Duration) -> bool {
        self.legs.sprints(tick)
    }

    /// Translate one move into blocks of a run on land that are as hard.
    ///
    /// A swim is as hard as a sprint in any direction, and so is flight at its speed. Strokes up
    /// or down come on top of the speed of a swim, but cost nothing more.
    ///
    /// The length of the way on the level is known already.
    fn effort(
        (way, level): (DVec3, f64),
        posture: Posture,
        in_water: bool,
        pace: f64,
    ) -> f64 {
        match posture {
            Posture::Swimming if in_water => {
                let step =
                    PlayerPose::SWIM_SPEED * pace / PlayerPose::MOVEMENT_HZ;
                let axis = level.max(way.y.abs());
                way.length().min(step).max(axis) * Self::STROKE
            },
            Posture::Flying => way.length() * Self::WING,
            _ => level,
        }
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

impl Terrain<'_> {
    /// Tell whether any part of a body is in water, which slows it down and catches it.
    fn soaks(&self, pose: &PlayerPose) -> bool {
        pose.bounds().enters(|pos| self.is_fluid(pos))
    }

    /// Tell whether anything solid is where a body would be.
    fn blocks(&self, pose: &PlayerPose) -> bool {
        pose.bounds()
            .intersects(|pos, out| self.collision_boxes(pos, out))
    }

    /// Decide how a client that claims this posture really holds its body, and tell whether
    /// any part of it is in water.
    ///
    /// Nobody sneaks through water, where the same key leads down.
    /// Only water makes a body flat. It stays so on land for as long as there is no room to
    /// stand, and whoever comes back into the world at such a place gets flat again. Nobody
    /// else gets into a low hole from dry land. A client that has not heard yet that the water
    /// is gone just stands, without a correction.
    fn posture(
        &self,
        previous: &PlayerPose,
        next: &PlayerPose,
        carries: bool,
    ) -> (Posture, bool) {
        let wet = self.soaks(next);
        match next.posture {
            Posture::Swimming if carries || !wet => {},
            Posture::Sneaking if wet => return (Posture::Standing, wet),
            told => return (told, wet),
        }
        let upright = PlayerPose {
            posture: Posture::Standing,
            ..*next
        };
        let stuck =
            previous.posture == Posture::Swimming || self.blocks(previous);
        // Nobody stands up into a layer that is not there either.
        let gap = || upright.bounds().enters(|pos| self.is_missing(pos));
        if stuck && (self.blocks(&upright) || gap()) {
            return (Posture::Swimming, wet);
        }
        // Whoever gets up may reach into water that a flat body does not touch.
        (Posture::Standing, wet || self.soaks(&upright))
    }

    /// Check the endpoint against the authoritative world, the elapsed time and the blocks
    /// that are left.
    ///
    /// Nobody checks the way in between, on purpose. Moves can get lost, and then a player who
    /// has walked around a corner seems to have come straight through it. A sweep would send
    /// that one back time and again. The price is that a forged client gets through a thin
    /// wall, though never farther than its allowance.
    fn admits(
        &self,
        previous: &PlayerPose,
        movement: &PlayerPose,
        (elapsed, blocks): (Duration, DVec2),
    ) -> bool {
        let delta = movement.position - previous.position;
        // Match the precision of the displacement at the acceptance threshold.
        let limit = PlayerPose::MAX_SPEED * elapsed.as_secs_f64()
            + PlayerPose::MOVEMENT_SLACK;
        if delta.xz().length() > limit.min(blocks.x)
            || delta.y > limit.min(blocks.y)
        {
            return false;
        }
        // Apply the session border to the full body even outside loaded terrain.
        let bounds = movement.bounds();
        if !WorldBorder(self.rules().border).contains_body(&bounds) {
            return false;
        }
        // Nobody gets into a layer that is not there, because its file may be damaged, and
        // then nobody could enter the world from here again. Clients do not try, as they have
        // not received it either. Whoever is in there already waits for it.
        let before = previous.bounds();
        let unknown = |pos: BlockPos| {
            let chunk = pos.chunk();
            self.is_missing(pos) && !before.enters(|at| at.chunk() == chunk)
        };
        // Players and drops must agree on partial-cell collision geometry.
        !bounds.enters(unknown) && !self.blocks(movement)
    }
}

/// The moves of all clients, and the way to take some of them back.
#[derive(SystemParam)]
pub(crate) struct Movement<'w, 's> {
    moves: MessageReader<'w, 's, FromClient<PlayerMove>>,
    corrections: MessageWriter<'w, ToClients<Correction>>,
}

/// Everything of a player that a step changes or asks for.
type Walker<'a> = (
    &'a mut PlayerPose,
    &'a PlayerInventory,
    &'a mut PlayerVitals,
    &'a mut Gait,
    Has<Carrying>,
    Option<&'a mut HeldUse>,
);

impl Movement<'_, '_> {
    /// Count elapsed time even on rejection. For a single step each sample gets at least one
    /// tick, but only the allowance decides how far many of them lead.
    pub fn receive(
        Movement {
            mut moves,
            mut corrections,
        }: Movement<'_, '_>,
        world: Terrain<'_>,
        (time, clock): (Res<'_, Time<Fixed>>, Res<'_, WorldClock>),
        mut sessions: Query<'_, '_, &mut Session>,
        mut players: Query<'_, '_, Walker<'_>>,
    ) {
        // Pausing must not accumulate a movement allowance or age fall damage.
        let now = clock.elapsed;
        let mut correct = |client: Entity, pose: &PlayerPose| {
            corrections.tell(
                client,
                Correction {
                    position: pose.position,
                },
            );
        };
        for movement in moves.read() {
            let ClientId::Client(client) = movement.client_id else {
                continue;
            };
            let Ok(mut session) = sessions.get_mut(client) else {
                continue;
            };
            let Ok((mut pose, inventory, mut state, mut gait, carries, hold)) =
                players.get_mut(session.player)
            else {
                continue;
            };
            // Ignore stale movement outright while waiting for a respawn.
            if state.vitals.dead.is_some() {
                continue;
            }
            let excess = session.allowance.excess(now);
            if excess > 0 {
                // One answer is enough for all of them.
                if excess == 1 {
                    tracing::warn!("{client} sent too many moves in one tick");
                    correct(client, &pose);
                }
                continue;
            }
            let mut next = movement.message.0;
            // Reject non-finite input before converting any coordinates to cells.
            let finite = next.is_finite();
            let mut wet = false;
            if finite {
                (next.posture, wet) = world.posture(&pose, &next, carries);
            }
            let in_water = wet && world.soaks(&pose);
            // A body in the cold is slower, and nobody can make up for it with many moves.
            // So is one in heavy armor.
            let load =
                state.vitals.pace() * inventory.inventory.pace(world.content());
            // Nobody swims or flies faster over a road. Whoever only begins or ends that with
            // this step may still have walked.
            let flies = [&pose, &next].map(|it| it.posture == Posture::Flying)
                == [true; 2];
            let ground = if in_water || flies {
                1.
            } else {
                world.footing([&pose, &next])
            };
            let pace = load * ground;
            let speed = Allowance::speed(
                inventory.mode,
                pace,
                carries,
                (next.posture, in_water),
            );
            let (elapsed, blocks) = session.allowance.refill(now, speed);
            let since = elapsed;
            let elapsed = elapsed.max(time.timestep());
            if !finite || !world.admits(&pose, &next, (elapsed, blocks)) {
                if session.allowance.warns() {
                    tracing::warn!(
                        "refused a move of {client} from {} to {} with {blocks:.2} \
                         blocks left at {speed:.2} per second, on the level and up",
                        pose.position,
                        next.position
                    );
                }
                correct(client, &pose);
                continue;
            }
            let previous = pose.position;
            *pose = next;
            let way = next.position - previous;
            if way != DVec3::ZERO
                && let Some(mut hold) = hold
            {
                hold.step();
            }
            let distance = way.xz().length();
            let rise = (next.position.y - previous.y).max(0.);
            session.allowance.spend(DVec2::new(distance, rise), speed);
            if inventory.mode != GameMode::Survival {
                continue;
            }
            let way = (way, distance);
            let effort = Gait::effort(way, next.posture, in_water, pace);
            gait.legs.add(effort, since, pace);
            // Probe the same partial collision boxes used to validate the move. Grabbing
            // a scaffold ends a fall like the ground, so it saves nobody from the damage.
            let held = next.is_held(|pos| world.climb(pos));
            let grounded = held
                || next.is_grounded(|at, out| world.collision_boxes(at, out));
            // A rope or a ladder gives way like water.
            let caught = held
                && next.is_held(|pos| {
                    world.climb(pos).filter(|it| *it == Climb::Line)
                });
            // Update death immediately so later samples cannot move a dead player.
            state.track_fall(
                next.position.y,
                grounded,
                wet || caught,
                now.as_secs_f64(),
            );
        }
        for (pose, _, _, mut gait, ..) in &mut players {
            gait.follow(&pose, now);
        }
    }
}
