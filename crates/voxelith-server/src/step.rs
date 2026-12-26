//! Pass one step of time, and many of them in a row while everybody sleeps.
use std::time::{Duration, Instant};

use bevy::{ecs::schedule::ScheduleLabel, prelude::*};

use crate::{
    ItemBody, PlayerVitals, WorldClock, fire::Fires, items::ItemSimulation,
    session::Session, sleep::Asleep, spoilage::Spoilage,
};

/// Everything that goes on by itself while the players only wait, in the order of one tick.
///
/// Every tick runs each part once, with the input of the players in between. A skipped
/// night then repeats these same schedules, so no second simulation can disagree with the
/// first about food, fuel or hunger.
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

/// Install the systems that a night repeats.
pub(crate) struct StepPlugin;

impl Plugin for StepPlugin {
    /// Leave input, streaming and saves to the tick around the steps.
    fn build(&self, app: &mut App) {
        app.add_systems(
            Step::World,
            (
                WorldClock::advance,
                Fires::tick,
                Fires::rain,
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
    /// How much of a server tick a night may take up, so that the server keeps answering.
    const BUDGET: Duration = Duration::from_millis(25);

    /// Run this part of the step that belongs to every tick.
    pub(crate) fn run(self) -> impl Fn(&mut World) {
        move |world| world.run_schedule(self)
    }

    /// Add a part of the night to this tick once everybody is asleep.
    pub(crate) fn skip_night(world: &mut World) {
        let started = Instant::now();
        let start = world.resource::<WorldClock>().time();
        let step = world.resource::<Time<Fixed>>().delta();
        let mut steps = 0u32;
        loop {
            let asleep = world
                .run_system_cached(Asleep::settle)
                .unwrap_or_else(|err| {
                    tracing::error!("cannot check who is asleep: {err}");
                    false
                });
            let clock = world.resource::<WorldClock>();
            // The notes on the old day are taken at the end of its last tick.
            if !asleep
                || clock.pausing()
                || clock.ends_day(step)
                || started.elapsed() >= Self::BUDGET
            {
                break;
            }
            for part in Self::ALL {
                world.run_schedule(part);
            }
            steps += 1;
        }
        if steps == 0 {
            return;
        }
        // The hours that passed are no budget for the next move of anybody.
        for mut session in world.query::<&mut Session>().iter_mut(world) {
            session.last_move = None;
        }
        let mut clock = world.resource_mut::<WorldClock>();
        clock.resync();
        tracing::debug!(
            "the night passed from {} to {} hours in {steps} steps",
            start.total_hours,
            clock.time().total_hours
        );
    }
}
