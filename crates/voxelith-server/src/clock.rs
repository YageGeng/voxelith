use std::time::Duration;

use bevy::prelude::*;
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_climate::{CalendarConfig, GameTime};
use voxelith_protocol::{Pause, TimeSync};

use crate::{ServerConfig, session::Session};

/// A pause takes effect only after the final active tick has consumed its inputs.
#[derive(Default, PartialEq, Eq)]
enum Suspension {
    #[default]
    Running,
    Pending,
    Suspended,
}

/// The last game minute that a job which runs once per minute has seen.
#[derive(Default)]
pub(crate) struct MinuteTurn(i64);

impl MinuteTurn {
    /// Tell whether another minute has begun since the last call, and remember this one.
    pub(crate) fn turned(&mut self, now: &GameTime) -> bool {
        let minute = now.whole_minutes();
        std::mem::replace(&mut self.0, minute) != minute
    }
}

/// Authoritative world time and the interval since the last correction.
#[derive(Resource, TypedBuilder)]
#[builder(builder_method(vis = "pub(crate)"), builder_type(vis = "pub(crate)"))]
pub struct WorldClock {
    time: GameTime,
    calendar: CalendarConfig,
    #[builder(default = true)]
    paused: bool,
    // Empty worlds stop time independently of the menu gate.
    #[builder(default, setter(skip))]
    suspension: Suspension,
    /// Fixed time excluding suspended ticks for movement budgets and damage cooldowns.
    #[builder(default)]
    pub(crate) elapsed: Duration,
    #[builder(default)]
    since_sync: Duration,
}

impl WorldClock {
    pub const SYNC: Duration = Duration::from_secs(60);

    /// Read the calendar shared by admission and the simulation.
    pub fn calendar(&self) -> CalendarConfig {
        self.calendar
    }

    /// Keep the fixed schedule alive for network traffic while suspending gameplay.
    pub(crate) fn running(clock: Res<'_, Self>) -> bool {
        clock.suspension != Suspension::Suspended
    }

    /// Select the one tick that needs a pause snapshot and final time correction.
    pub(crate) fn suspending(clock: Res<'_, Self>) -> bool {
        clock.pausing()
    }

    /// Tell whether this tick is the last one before a pause.
    pub(crate) fn pausing(&self) -> bool {
        self.suspension == Suspension::Pending
    }

    /// Report whether the menu or the absence of players has stopped the clock.
    pub(crate) fn paused(&self) -> bool {
        self.paused
    }

    /// Read the current game time without exposing clock mutation to callers.
    pub fn time(&self) -> GameTime {
        self.time
    }

    /// Resolve ordered menu requests before evaluating the gameplay run condition.
    pub(crate) fn control(
        mut clock: ResMut<'_, Self>,
        sessions: Query<'_, '_, (), With<Session>>,
        config: Res<'_, ServerConfig>,
        mut requests: MessageReader<'_, '_, FromClient<Pause>>,
    ) {
        // Ignore unadmitted transports and release the gate when the host leaves.
        let mut suspended = clock.suspension == Suspension::Suspended
            && config.pausable
            && !sessions.is_empty();
        for request in requests.read() {
            if config.pausable
                && let ClientId::Client(client) = request.client_id
                && sessions.contains(client)
            {
                suspended = request.message.0;
            }
        }
        // Resume before gameplay, but leave one-shot requests readable on the pause tick.
        if !suspended {
            clock.suspension = Suspension::Running;
        } else if clock.suspension == Suspension::Running {
            clock.suspension = Suspension::Pending;
        }
    }

    /// Freeze and acknowledge the instant captured after all same-tick mutations.
    pub(crate) fn suspend(
        mut clock: ResMut<'_, Self>,
        mut syncs: MessageWriter<'_, ToClients<TimeSync>>,
    ) {
        clock.suspension = Suspension::Suspended;
        clock.pause(true);
        clock.sync(&mut syncs);
    }

    /// Run one active fixed step, which nobody hears about before the end of the tick.
    pub(crate) fn advance(
        mut clock: ResMut<'_, Self>,
        fixed: Res<'_, Time<Fixed>>,
        sessions: Query<'_, '_, (), With<Session>>,
    ) {
        clock.elapsed += fixed.delta();
        let paused = sessions.is_empty();
        if !paused {
            clock.time =
                clock.time.advanced(fixed.delta_secs_f64(), &clock.calendar);
            // Accumulate exact fixed durations to preserve the minute boundary.
            clock.since_sync += fixed.delta();
        }
        clock.pause(paused);
    }

    /// Tell whether the next step belongs to another day.
    pub(crate) fn ends_day(&self, step: Duration) -> bool {
        let next = self.time.advanced(step.as_secs_f64(), &self.calendar);
        next.total_days().floor() > self.time.total_days().floor()
    }

    /// Report departures, resumes, skipped hours and periodic corrections once per tick.
    pub(crate) fn publish(
        mut clock: ResMut<'_, Self>,
        mut syncs: MessageWriter<'_, ToClients<TimeSync>>,
    ) {
        if clock.since_sync >= Self::SYNC {
            clock.sync(&mut syncs);
        }
    }

    /// Correct the clients at the end of this tick, after more than one step.
    pub(crate) fn resync(&mut self) {
        self.since_sync = Self::SYNC;
    }

    /// Stop or resume the time, which the clients have to hear in the same tick.
    fn pause(&mut self, paused: bool) {
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        self.resync();
        let action = if paused { "paused" } else { "resumed" };
        tracing::info!(
            "world clock {action} at {} hours",
            self.time.total_hours
        );
    }

    /// Broadcast the authoritative instant at a state transition or correction boundary.
    fn sync(&mut self, syncs: &mut MessageWriter<'_, ToClients<TimeSync>>) {
        self.since_sync = Duration::ZERO;
        syncs.write(ToClients {
            targets: SendTargets::CLIENTS_ONLY,
            message: TimeSync {
                time: self.time,
                paused: self.paused,
            },
        });
    }
}
