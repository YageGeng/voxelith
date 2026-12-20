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
        clock.suspension == Suspension::Pending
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
        clock.sync(true, &mut syncs);
    }

    /// Run one active fixed step and report departures, resumes and periodic corrections.
    pub(crate) fn advance(
        mut clock: ResMut<'_, Self>,
        fixed: Res<'_, Time<Fixed>>,
        sessions: Query<'_, '_, (), With<Session>>,
        mut syncs: MessageWriter<'_, ToClients<TimeSync>>,
    ) {
        clock.elapsed += fixed.delta();
        let paused = sessions.is_empty();
        if !paused {
            clock.time =
                clock.time.advanced(fixed.delta_secs_f64(), &clock.calendar);
            // Accumulate exact fixed durations to preserve the minute boundary.
            clock.since_sync += fixed.delta();
        }
        if clock.paused != paused || clock.since_sync >= Self::SYNC {
            clock.sync(paused, &mut syncs);
        }
    }

    /// Broadcast the authoritative instant at a state transition or correction boundary.
    fn sync(
        &mut self,
        paused: bool,
        syncs: &mut MessageWriter<'_, ToClients<TimeSync>>,
    ) {
        if self.paused != paused {
            self.paused = paused;
            let action = if paused { "paused" } else { "resumed" };
            tracing::info!(
                "world clock {action} at {} hours",
                self.time.total_hours
            );
        }
        self.since_sync = Duration::ZERO;
        syncs.write(ToClients {
            targets: SendTargets::CLIENTS_ONLY,
            message: TimeSync {
                time: self.time,
                paused,
            },
        });
    }
}
