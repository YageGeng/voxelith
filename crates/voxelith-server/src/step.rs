//! Pass one step of time, and many of them in a row while everybody sleeps.
use std::time::{Duration, Instant};

use bevy::{ecs::schedule::ScheduleLabel, prelude::*, time::TimeSystems};

use crate::{
    ItemBody, PlayerInventory, PlayerVitals, WorldClock, channels::Channels,
    charcoal::Kilns, ducts::Ducts, fire::Fires, hoppers::Hoppers,
    items::ItemSimulation, power::Machinery, session::Session, sleep::Asleep,
    spoilage::Spoilage,
};

/// Everything that goes on by itself while the players only wait, in the order of one tick.
///
/// Every tick runs each part once, with the input of the players in between. A skipped
/// night then repeats these same schedules, so no second simulation can disagree with the
/// first about food, fuel or hunger.
///
/// This is the home of every new system. Only a system that would do nothing, or something
/// wrong, in the repeated steps runs in [`FixedUpdate`] around them:
///
/// - It answers a request. Whoever asks for something is awake, which ends the night.
/// - It counts what the hands of an awake player do in real time.
/// - It works out a state from the calendar alone, and so catches up with any jump.
/// - It sends or stores the outcome of the whole tick, however many steps that had.
///
/// A test holds the list of these systems with the reason for each one, and fails for a
/// system that is neither here nor there.
#[derive(ScheduleLabel, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Step {
    /// The clock, the fires and the food.
    World,
    /// The bodies of the players.
    Bodies,
    /// New items appear, even while the world is paused.
    Drops,
    /// Items move, age and get collected.
    Items,
}

/// When the present server tick has to stop repeating steps.
#[derive(Resource)]
struct Deadline {
    end: Instant,
    /// The time that the present step has taken so far, from its first part on.
    step: Duration,
    /// The longest step of this update.
    longest: Duration,
}

impl Deadline {
    /// How far into a tick of 50 ms a night may go on. The last 20 ms are for the rest of the
    /// tick: publishing, streaming, sending and at times an autosave of all that the night
    /// has changed.
    const AFTER: Duration = Duration::from_millis(30);

    /// Start the budget with the update, so that whatever runs before the night counts.
    ///
    /// An update that has to catch up runs several fixed ticks, which share this one budget.
    fn set(mut deadline: ResMut<'_, Self>) {
        *deadline = Self::new(Self::AFTER);
    }

    /// End after this time, without any step to judge by yet.
    fn new(left: Duration) -> Self {
        Self {
            end: Instant::now() + left,
            step: Duration::ZERO,
            longest: Duration::ZERO,
        }
    }

    /// Tell whether another step ends in time if it takes as long as the longest so far,
    /// for example when all food ages at the turn of an hour.
    fn allows_step(&self) -> bool {
        Instant::now() + self.longest < self.end
    }
}

/// Install the systems that a night repeats.
///
/// See [`Step`] for what belongs here, which is everything by default.
pub(crate) struct StepPlugin;

impl Plugin for StepPlugin {
    /// Leave input, streaming and saves to the tick around the steps.
    fn build(&self, app: &mut App) {
        // Until the first update there is no time for anything extra.
        app.insert_resource(Deadline::new(Duration::ZERO))
            .add_systems(First, Deadline::set.before(TimeSystems));
        app.add_systems(
            Step::World,
            (
                WorldClock::advance,
                Fires::tick,
                Fires::rain,
                Kilns::smoulder,
                Fires::weather_walls,
                Fires::settle_domes,
                Machinery::run,
                // Pumps come and go, and none of the next steps may pile up their channels.
                Channels::rush,
                Ducts::run,
                Hoppers::run,
                PlayerInventory::cool,
                // The food settles the hour for both.
                PlayerInventory::wear_hourly,
                Spoilage::hourly,
            )
                .chain(),
        )
        .add_systems(
            Step::Bodies,
            (PlayerVitals::tick, PlayerVitals::settle).chain(),
        )
        .add_systems(Step::Drops, ItemBody::spawn)
        .add_systems(
            Step::Items,
            // Flush spawns, expired items and merged donors before pickup.
            (
                ItemSimulation::simulate,
                PlayerVitals::settle,
                ItemBody::pickup,
            )
                .chain(),
        );
    }
}

impl Step {
    const ALL: [Self; 4] =
        [Self::World, Self::Bodies, Self::Drops, Self::Items];

    /// Run this part of the step that belongs to every tick, and count its time, which
    /// tells how long the steps of the night will take.
    pub(crate) fn run(self) -> impl Fn(&mut World) {
        move |world| {
            let start = Instant::now();
            world.run_schedule(self);
            let mut deadline = world.resource_mut::<Deadline>();
            // The tick also adds drops after its night, which belong to no step.
            if self == Self::World {
                deadline.step = Duration::ZERO;
            }
            deadline.step += start.elapsed();
        }
    }

    /// Add a part of the night to this tick once everybody is asleep.
    ///
    /// A tick that is late already adds nothing. Its own step still brings the morning nearer.
    pub(crate) fn skip_night(world: &mut World) {
        let start = world.resource::<WorldClock>().time();
        let step = world.resource::<Time<Fixed>>().delta();
        let mut steps = 0u32;
        loop {
            let check = Instant::now();
            let asleep = world
                .run_system_cached(Asleep::settle)
                .unwrap_or_else(|err| {
                    tracing::error!("cannot check who is asleep: {err}");
                    false
                });
            let mut deadline = world.resource_mut::<Deadline>();
            deadline.step += check.elapsed();
            deadline.longest = deadline.longest.max(deadline.step);
            let clock = world.resource::<WorldClock>();
            // The notes on the old day are taken at the end of its last tick.
            if !asleep || clock.pausing() || clock.ends_day(step) {
                break;
            }
            if !world.resource::<Deadline>().allows_step() {
                if steps == 0 {
                    tracing::debug!("this tick has no time left for the night");
                }
                break;
            }
            for part in Self::ALL {
                part.run()(world);
            }
            steps += 1;
        }
        if steps == 0 {
            return;
        }
        // The hours that passed are no budget for the next move of anybody.
        for mut session in world.query::<&mut Session>().iter_mut(world) {
            session.allowance.reset();
        }
        world.resource_mut::<Channels>().rest();
        let mut clock = world.resource_mut::<WorldClock>();
        clock.resync();
        tracing::debug!(
            "the night passed from {} to {} hours in {steps} steps",
            start.total_hours,
            clock.time().total_hours
        );
    }
}

#[cfg(test)]
mod tests {
    use std::{
        any::{TypeId, type_name},
        thread,
    };

    use bevy::{
        ecs::schedule::ApplyDeferred, math::DVec3, time::TimeUpdateStrategy,
    };
    use voxelith_climate::CalendarConfig;
    use voxelith_core::{BlockPos, GameMode, Inventory, Vitals};
    use voxelith_protocol::{PlayerPose, ReplicatedVitals};

    use super::*;
    use crate::{
        Cartographer, ChunkMap, ColumnLoader, Edits, HeldUse, Interest, Marks,
        Mining, Movement, PlayerInventory, Playlog, Prospector, ServerPlugin,
        budget::Budget,
        channels::Channels,
        combat::Combat,
        deeds::Record,
        environment::Environment,
        interact::Interactions,
        save::SaveQueue,
        sleep::Sleep,
        tests::Harness,
        trading::{Hints, Market},
        views::Locale,
        wildlife::{
            Arms, Beasts, Fishery, Herds, Hives, Minds, Shoals, Swarm, Traps,
            Wildlife,
        },
    };

    /// A system that runs once per tick, and why no step of a skipped night needs it.
    struct Outside {
        id: TypeId,
        name: &'static str,
        reason: &'static str,
    }

    impl Outside {
        /// Name a system by its function, which keeps the list honest when one is renamed.
        fn new<M, S>(system: S, reason: &'static str) -> Self
        where
            S: IntoSystem<(), (), M>,
        {
            Self {
                id: system.system_type_id(),
                name: type_name::<S>(),
                reason,
            }
        }

        /// List every system of the server that is no part of a step, once and in no
        /// particular order. Only [`ServerPlugin`] knows that one.
        fn all() -> Vec<Self> {
            const REQUEST: &str =
                "answers requests, which only somebody awake sends";
            const HANDS: &str = "counts how long an awake player holds a \
                                 button. Lying down lets go of everything";
            const NEWS: &str =
                "sends the state after the last step, once for the whole tick";
            vec![
                Self::new(
                    Session::hello,
                    "admits a player, who is awake and so ends the night",
                ),
                Self::new(Interest::resize, REQUEST),
                Self::new(
                    WorldClock::control,
                    "answers the pause menu. The night stops at a pause",
                ),
                Self::new(Step::World.run(), "runs the first step itself"),
                Self::new(Movement::receive, REQUEST),
                Self::new(HeldUse::receive, REQUEST),
                Self::new(Step::Bodies.run(), "runs the first step itself"),
                Self::new(
                    ColumnLoader::poll,
                    "takes columns from the workers, and lets each one catch \
                     up with the clock",
                ),
                Self::new(
                    Kilns::settle,
                    "looks only at kilns around which something has changed",
                ),
                Self::new(
                    Interest::plan.pipe(ChunkMap::unload),
                    "follows the players from chunk to chunk, and sleepers \
                     stay where they are",
                ),
                Self::new(
                    Environment::hourly,
                    "works out snow, ice and plants from the calendar, for \
                     the present hour only",
                ),
                Self::new(
                    PlayerInventory::close_lost,
                    "closes screens that a request has left without their \
                     block",
                ),
                Self::new(PlayerInventory::receive, REQUEST),
                Self::new(Market::trade, REQUEST),
                Self::new(HeldUse::eat, HANDS),
                Self::new(HeldUse::ignite, HANDS),
                Self::new(HeldUse::throw, HANDS),
                Self::new(HeldUse::process, HANDS),
                Self::new(HeldUse::pour, HANDS),
                Self::new(HeldUse::mend, HANDS),
                Self::new(HeldUse::shoot, HANDS),
                Self::new(HeldUse::handle, HANDS),
                Self::new(HeldUse::pan, HANDS),
                Self::new(
                    Fishery::fish,
                    "answers requests. Nobody lies down with a line out",
                ),
                Self::new(Edits::receive, REQUEST),
                Self::new(Interactions::receive, REQUEST),
                Self::new(
                    Traps::release,
                    "frees the animals of traps that awake players or the \
                     animals of this tick have opened",
                ),
                Self::new(Arms::receive, REQUEST),
                Self::new(Beasts::receive, REQUEST),
                Self::new(Herds::watch, "measures how fast awake players move"),
                Self::new(
                    Herds::follow,
                    "lets herds catch up with any span of hours at once",
                ),
                Self::new(
                    Hives::tend,
                    "lets hives catch up with any span of hours at once",
                ),
                Self::new(
                    Minds::live,
                    "moves animals at the pace of awake players. Nobody sees \
                     them during a skipped night",
                ),
                Self::new(
                    Shoals::swim,
                    "moves the fish that awake players see",
                ),
                Self::new(
                    Traps::settle,
                    "follows the animals and the hands of this tick",
                ),
                Self::new(
                    Channels::settle,
                    "follows the edits of awake players and new columns. \
                     The steps rush after their pumps on their own",
                ),
                Self::new(Combat::receive, REQUEST),
                Self::new(
                    PlayerVitals::settle,
                    "follows the stabs of awake players here. The steps \
                     have their own runs of it",
                ),
                Self::new(Asleep::disturb, "wakes whoever has sent a request"),
                Self::new(Edits::craft, REQUEST),
                Self::new(Edits::write_sign, REQUEST),
                Self::new(Mining::receive, REQUEST),
                Self::new(Mining::tick, HANDS),
                Self::new(
                    Prospector::read,
                    "answers what hands did in this tick",
                ),
                Self::new(Swarm::attack, "answers what hands did in this tick"),
                Self::new(
                    Wildlife::notice_hives,
                    "answers what hands did in this tick",
                ),
                Self::new(Step::Drops.run(), "runs the first step itself"),
                Self::new(Step::Items.run(), "runs the first step itself"),
                Self::new(Step::skip_night, "repeats the steps"),
                Self::new(WorldClock::publish, NEWS),
                Self::new(
                    PlayerVitals::note,
                    "reports a sum that the steps add up",
                ),
                Self::new(
                    Arms::struggle,
                    "counts how long arms hold an animal, and nobody lies \
                     down with one",
                ),
                Self::new(PlayerVitals::respawn, REQUEST),
                Self::new(PlayerVitals::publish, NEWS),
                Self::new(
                    Record::follow,
                    "takes down what the steps have reported or put into \
                     the bags",
                ),
                Self::new(
                    Playlog::join,
                    "opens the file of a player who has just arrived",
                ),
                Self::new(
                    Playlog::turn_day,
                    "closes the old day. A night stops before midnight and \
                     goes on a tick later",
                ),
                Self::new(
                    Playlog::listen,
                    "takes down what the steps have reported",
                ),
                Self::new(
                    Playlog::watch,
                    "counts the real time that somebody has played",
                ),
                Self::new(Record::publish, NEWS),
                Self::new(Budget::settle, "answers requests, once per tick"),
                Self::new(PlayerInventory::flush, NEWS),
                Self::new(Market::warn, NEWS),
                Self::new(Hints::tell, NEWS),
                Self::new(Fires::publish, NEWS),
                Self::new(Machinery::publish, NEWS),
                Self::new(Ducts::publish, NEWS),
                Self::new(Locale::follow, NEWS),
                Self::new(
                    Interest::send,
                    "sends new columns as they are after the last step",
                ),
                Self::new(Cartographer::survey, REQUEST),
                Self::new(Cartographer::look_up, REQUEST),
                Self::new(Marks::edit, REQUEST),
                Self::new(Cartographer::deliver, "waits for the disk"),
                Self::new(Marks::publish, NEWS),
                Self::new(Prospector::publish, NEWS),
                Self::new(
                    SaveQueue::autosave,
                    "saves the whole state once per minute of real time",
                ),
                Self::new(Playlog::save, "goes along with the autosave"),
                Self::new(SaveQueue::update, "waits for the disk"),
                Self::new(
                    HeldUse::rest,
                    "lets go before a pause, which skips nothing",
                ),
                Self::new(
                    WorldClock::suspend,
                    "ends the last tick before a pause, which skips nothing",
                ),
            ]
        }
    }

    /// All parts of a step are the same kind of system, so only a run tells their order.
    #[test]
    fn a_tick_runs_its_steps_in_order() {
        #[derive(Resource, Default)]
        struct Ran(Vec<Step>);
        let mut h = Harness::new("steps");
        h.app.init_resource::<Ran>();
        for step in Step::ALL {
            let note = move |mut ran: ResMut<'_, Ran>| ran.0.push(step);
            h.app.add_systems(step, note);
        }
        h.app.world_mut().run_schedule(FixedUpdate);
        let ran = &h.app.world().resource::<Ran>().0;
        let [world, bodies, drops, items] = Step::ALL;
        assert_eq!(*ran, [world, bodies, drops, items, drops]);
    }

    impl Harness {
        /// List the systems of a tick in their order, without the sync points.
        fn tick_order(&mut self) -> Vec<TypeId> {
            let world = self.app.world_mut();
            world.schedule_scope(FixedUpdate, |world, it| {
                it.initialize(world).expect("valid schedule");
                let systems = it.systems().expect("initialized");
                systems
                    .map(|(_, system)| system.system_type())
                    .filter(|&id| id != TypeId::of::<ApplyDeferred>())
                    .collect()
            })
        }
    }

    /// Whoever adds a system has to decide whether a skipped night needs it.
    #[test]
    fn every_system_outside_the_steps_has_a_reason() {
        let known = Outside::all();
        assert!(known.iter().all(|system| !system.reason.is_empty()));
        let found = Harness::new("outside").tick_order();
        // Bevy does not keep the names, so a stranger is told by its neighbour.
        let mut before = "the start of the tick";
        for id in &found {
            let Some(system) = known.iter().find(|it| it.id == *id) else {
                panic!(
                    "FixedUpdate has an unknown system right after {before}. A \
                     skipped night would leave it out, so move it into a \
                     `Step`. If it has to run outside, add it to \
                     `Outside::all` with the reason."
                );
            };
            before = system.name;
        }
        let gone = known.iter().filter(|it| !found.contains(&it.id));
        let gone: Vec<_> = gone.map(|it| it.name).collect();
        assert!(gone.is_empty(), "not in FixedUpdate any more: {gone:?}");
    }

    /// These systems rely on each other. What runs twice counts with its last run.
    #[test]
    fn whatever_depends_on_order_runs_in_order() {
        let mut h = Harness::new("order");
        let order = h.tick_order();
        let runs = |system: Outside| {
            let places = order.iter().enumerate();
            let places = places.filter(move |&(_, &id)| id == system.id);
            places.map(|(place, _)| place).collect::<Vec<_>>()
        };
        // All parts of a step are the same kind of system, see the test above for them: the
        // world, the bodies, the drops, the items, and the drops after the night.
        let steps = runs(Outside::new(Step::Drops.run(), ""));
        let [_, _, drops, _, late] = steps[..] else {
            panic!("{steps:?}");
        };
        // What a trap lets go would come out twice.
        assert_eq!(runs(Outside::new(Traps::release, "")).len(), 1);
        // Whatever the requests leave without a place must not wait for the next tick.
        for twice in [
            Outside::new(PlayerInventory::close_lost, ""),
            Outside::new(Traps::settle, ""),
        ] {
            assert_eq!(runs(twice).len(), 2);
        }
        // Every system has a type of its own, so no closure can do this.
        macro_rules! at {
            ($system:expr) => {
                *runs(Outside::new($system, "")).last().expect("scheduled")
            };
        }
        let pairs = [
            (
                "a pause is known before anybody moves",
                at!(WorldClock::control),
                at!(Movement::receive),
            ),
            (
                "edits follow the season",
                at!(Environment::hourly),
                at!(Edits::receive),
            ),
            (
                "new columns know the hour",
                at!(ColumnLoader::poll),
                at!(Environment::hourly),
            ),
            (
                "hands settle before they act",
                at!(PlayerInventory::receive),
                at!(HeldUse::eat),
            ),
            (
                "goods change hands before they are used",
                at!(Market::trade),
                at!(HeldUse::eat),
            ),
            (
                "the bait is settled",
                at!(HeldUse::handle),
                at!(Fishery::fish),
            ),
            (
                "clicks decide who lies in bed",
                at!(Interactions::receive),
                at!(Asleep::disturb),
            ),
            (
                "the dead close their screens",
                at!(Combat::receive),
                at!(PlayerInventory::close_lost),
            ),
            (
                "overflow becomes items",
                at!(PlayerInventory::close_lost),
                drops,
            ),
            ("traps give up their prey", at!(Traps::settle), drops),
            ("mined blocks become items", at!(Mining::tick), drops),
            (
                "victims of the last step drop everything",
                at!(Step::skip_night),
                late,
            ),
            (
                "bodies are counted where they died",
                at!(PlayerVitals::note),
                at!(PlayerVitals::respawn),
            ),
            (
                "animals stay where their holder died",
                at!(Arms::struggle),
                at!(PlayerVitals::respawn),
            ),
            (
                "clients hear of the new life",
                at!(PlayerVitals::respawn),
                at!(PlayerVitals::publish),
            ),
            (
                "the first times are known",
                at!(Record::follow),
                at!(Record::publish),
            ),
            (
                "refused requests get an answer",
                at!(Budget::settle),
                at!(PlayerInventory::flush),
            ),
            (
                "new fires can be seen",
                at!(Fires::publish),
                at!(Locale::follow),
            ),
            ("all drops are saved", late, at!(SaveQueue::autosave)),
            (
                "a save knows what is around the kilns",
                at!(Kilns::settle),
                at!(SaveQueue::autosave),
            ),
            (
                "a pause writes what it has saved",
                at!(SaveQueue::autosave),
                at!(SaveQueue::update),
            ),
            (
                "a pause saves before the clock stops",
                at!(SaveQueue::autosave),
                at!(WorldClock::suspend),
            ),
        ];
        for (reason, before, after) in pairs {
            assert!(before < after, "{reason}: {before} is after {after}");
        }
    }

    impl Harness {
        /// Put a hungry player to bed at eight in the evening, long enough ago to be asleep.
        fn asleep(name: &str) -> Self {
            let mut h = Self::new(name);
            let calendar = CalendarConfig {
                minutes_per_day: 10.,
                ..default()
            };
            let mut time = calendar.new_world_in(Default::default());
            time.total_hours += 14.;
            let elapsed = Duration::from_secs(60);
            let clock = WorldClock::builder()
                .time(time)
                .calendar(calendar)
                .elapsed(elapsed);
            let world = h.app.world_mut();
            world.insert_resource(clock.build());
            world
                .resource_mut::<Time<Fixed>>()
                .advance_by(ServerPlugin::TICK);
            let vitals = Vitals::builder()
                .health(6.)
                .satiety(1000.)
                .air(Vitals::MAX_AIR)
                .build();
            // Nobody can tell yet whether there is a bed in a chunk that is not loaded.
            let place = PlayerPose::builder()
                .position(DVec3::Y * 100.)
                .yaw(0.)
                .pitch(0.)
                .build();
            let asleep = Asleep::builder()
                .bed(BlockPos(IVec3::Y * 100))
                .since(Duration::ZERO)
                .place(place.position);
            let player = world.spawn((
                place,
                PlayerInventory::builder()
                    .inventory(Inventory::default())
                    .mode(GameMode::Survival)
                    .build(),
                ReplicatedVitals::from(&vitals),
                PlayerVitals::from(vitals),
                Sleep(Some(asleep.build())),
            ));
            let player = player.id();
            world.spawn(Session {
                player,
                allowance: default(),
            });
            h
        }

        /// Run one tick that has this much time left for the night.
        fn tick(&mut self, left: Duration) {
            let world = self.app.world_mut();
            world.insert_resource(Deadline::new(left));
            world.run_schedule(FixedUpdate);
        }

        /// Read the simulated time and the meters of the sleeper.
        fn state(&mut self) -> (Duration, f64, Vitals) {
            let world = self.app.world_mut();
            let vitals = world
                .query::<&PlayerVitals>()
                .single(world)
                .expect("only player")
                .vitals
                .clone();
            let clock = world.resource::<WorldClock>();
            (clock.elapsed, clock.time().total_hours, vitals)
        }
    }

    /// Late ticks pass one step each, and end up exactly where a skipped night does.
    #[test]
    fn a_late_tick_adds_no_steps() {
        let plenty = Duration::from_secs(3600);
        let mut skipped = Harness::asleep("skipped-night");
        let (start, evening, _) = skipped.state();
        // The first tick stops before midnight, and the second one gets up.
        skipped.tick(plenty);
        let midnight = skipped.state();
        assert!((midnight.1 - evening - 4.).abs() < 0.01, "{midnight:?}");
        skipped.tick(plenty);
        let morning = skipped.state();
        assert!((morning.1 - evening - 10.).abs() < 0.01, "{morning:?}");

        let mut late = Harness::asleep("late-night");
        let mut elapsed = start;
        while elapsed < morning.0 {
            late.tick(Duration::ZERO);
            elapsed += ServerPlugin::TICK;
            assert_eq!(late.state().0, elapsed);
        }
        assert_eq!(late.state(), morning);
    }

    /// A step that would end too late does not start, although there is still time left.
    /// The step of the tick itself already tells how long one takes.
    #[test]
    fn the_longest_step_has_to_fit() {
        let mut h = Harness::asleep("long-steps");
        h.app.add_systems(Step::World, || {
            thread::sleep(Duration::from_millis(300));
        });
        for (left, steps) in [(500, 1), (800, 2)] {
            let start = h.state().0;
            h.tick(Duration::from_millis(left));
            assert_eq!(h.state().0, start + ServerPlugin::TICK * steps);
        }
    }

    /// A second tick of the same update still goes by a slow step of the first one.
    #[test]
    fn the_longest_step_outlasts_its_tick() {
        let mut h = Harness::asleep("two-ticks");
        h.app.add_systems(Step::World, |mut runs: Local<'_, u32>| {
            *runs += 1;
            if *runs == 1 {
                thread::sleep(Duration::from_millis(300));
            }
        });
        h.tick(Duration::ZERO);
        let start = h.state().0;
        let world = h.app.world_mut();
        world.resource_mut::<Deadline>().end =
            Instant::now() + Duration::from_millis(200);
        world.run_schedule(FixedUpdate);
        assert_eq!(h.state().0, start + ServerPlugin::TICK);
    }

    /// The drops after the night count for no step, although the next tick of the same update
    /// still goes by the steps before them.
    #[test]
    fn late_drops_are_no_part_of_the_next_step() {
        let mut h = Harness::asleep("drops-after-the-night");
        h.app.add_systems(Step::Drops, |mut runs: Local<'_, u32>| {
            *runs += 1;
            // Without time for the night, the second run is the one after it.
            if *runs == 2 {
                thread::sleep(Duration::from_millis(300));
            }
        });
        h.tick(Duration::ZERO);
        let start = h.state().0;
        let world = h.app.world_mut();
        world.resource_mut::<Deadline>().end =
            Instant::now() + Duration::from_millis(200);
        world.run_schedule(FixedUpdate);
        assert!(h.state().0 > start + ServerPlugin::TICK);
    }

    /// Everything before the night counts, because the budget starts with the update.
    #[test]
    fn the_budget_starts_with_the_update() {
        let mut h = Harness::asleep("slow-front");
        h.app
            .insert_resource(TimeUpdateStrategy::ManualDuration(
                ServerPlugin::TICK,
            ))
            .add_systems(PreUpdate, || thread::sleep(Deadline::AFTER));
        h.app.finish();
        h.app.cleanup();
        let start = h.state().0;
        for _ in 0..3 {
            h.app.update();
        }
        let passed = h.state().0.saturating_sub(start);
        assert!(passed <= ServerPlugin::TICK * 3, "{passed:?} passed");
        assert!(passed > Duration::ZERO, "the night hangs");
    }
}
