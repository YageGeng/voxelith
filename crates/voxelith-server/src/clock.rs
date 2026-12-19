use std::time::Duration;

use bevy::prelude::*;
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_climate::{CalendarConfig, GameTime};
use voxelith_protocol::TimeSync;

use crate::session::Session;

/// Authoritative world time and the interval since the last correction.
#[derive(Resource, TypedBuilder)]
#[builder(builder_method(vis = "pub(crate)"), builder_type(vis = "pub(crate)"))]
pub struct WorldClock {
    time: GameTime,
    calendar: CalendarConfig,
    #[builder(default = true)]
    paused: bool,
    #[builder(default)]
    since_sync: Duration,
}

impl WorldClock {
    pub const SYNC: Duration = Duration::from_secs(60);

    /// Read the calendar shared by admission and the simulation.
    pub fn calendar(&self) -> CalendarConfig {
        self.calendar
    }

    /// Report whether the absence of admitted sessions has stopped the clock.
    pub(crate) fn paused(&self) -> bool {
        self.paused
    }

    /// Read the current game time without exposing clock mutation to callers.
    pub fn time(&self) -> GameTime {
        self.time
    }

    /// Run one fixed step and immediately broadcast pause transitions or periodic corrections.
    pub(crate) fn advance(
        mut clock: ResMut<'_, Self>,
        fixed: Res<'_, Time<Fixed>>,
        sessions: Query<'_, '_, (), With<Session>>,
        mut syncs: MessageWriter<'_, ToClients<TimeSync>>,
    ) {
        let paused = sessions.is_empty();
        // A stable empty world has neither elapsed game time nor sync recipients.
        if paused && clock.paused() {
            return;
        }
        if !paused {
            clock.time =
                clock.time.advanced(fixed.delta_secs_f64(), &clock.calendar);
            // Accumulate exact fixed durations to preserve the minute boundary.
            clock.since_sync += fixed.delta();
        }
        if clock.paused != paused {
            clock.paused = paused;
            let action = if paused { "paused" } else { "resumed" };
            tracing::info!(
                "world clock {action} at {} hours",
                clock.time.total_hours
            );
        } else if clock.since_sync < Self::SYNC {
            return;
        }
        clock.since_sync = Duration::ZERO;
        syncs.write(ToClients {
            targets: SendTargets::CLIENTS_ONLY,
            message: TimeSync {
                time: clock.time,
                paused,
            },
        });
    }
}
