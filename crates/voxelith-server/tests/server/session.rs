use std::time::Duration;

use bevy::prelude::*;
use bevy_replicon::prelude::*;
use voxelith_protocol::*;
use voxelith_server::WorldClock;

use super::harness::Harness;

/// Configured visibility, ordered IDs and the replicated spawn must agree.
#[test]
fn hello_gets_welcome() {
    let mut h = Harness::connected(1);
    // Two greetings in one frame must not spawn a second player.
    h.hello(0, PROTOCOL_VERSION);
    h.hello(0, PROTOCOL_VERSION);
    h.pump(3);
    // Admission and replication must agree with the server's startup choice.
    assert_eq!(
        h.received::<Welcome>(0),
        [Welcome::builder()
            .block_codes(h.content.blocks.codes())
            // Item IDs start at one and skip air.
            .item_codes(h.content.items.codes())
            .fingerprint(h.content.fingerprint)
            .game_mode(default())
            // A first join receives the initial calendar before the first active tick.
            .pose(
                PlayerPose::builder()
                    .position(h.spawn)
                    .yaw(0.)
                    .pitch(0.)
                    .build()
            )
            .calendar(default())
            .time(
                voxelith_climate::CalendarConfig::default()
                    .new_world_in(Default::default())
            )
            .climate_seed(h.generator().climate_seed())
            // Terrain and weather share a fixed latitude scale.
            .view_radius(1)
            .border(voxelith_core::WorldBorder::DEFAULT_RADIUS)
            .build()]
    );
    let world = h.clients[0].world_mut();
    let (name, pose) = world
        .query_filtered::<(&PlayerName, &PlayerPose), With<Remote>>()
        .single(world)
        .expect("replicated player");
    assert_eq!(name.0, "Player0");
    assert_eq!(pose.position, h.spawn);
}

/// A rejected peer receives its reason before the connection disappears.
#[test]
fn wrong_protocol_rejected() {
    let mut h = Harness::connected(2);
    // The previous protocol still encodes a bare hotbar index for placement.
    h.hello(0, 11);
    h.hello(1, PROTOCOL_VERSION);
    h.pump(3);
    assert!(
        matches!(h.received::<Rejected>(0), [reason] if !reason.reason.is_empty())
    );
    assert!(h.received::<Welcome>(0).is_empty());
    assert_eq!(
        *h.clients[0].world().resource::<State<ClientState>>().get(),
        ClientState::Disconnected
    );
    let world = h.server.world_mut();
    assert_eq!(
        world
            .query::<&PlayerName>()
            .single(world)
            .expect("other player")
            .0,
        "Player1"
    );
    assert!(h.received::<Rejected>(1).is_empty());
    assert_eq!(h.received::<Welcome>(1).len(), 1);
}

/// A connected transport without an admitted player must not run the calendar.
#[test]
fn clock_advances_only_with_sessions() {
    use voxelith_climate::CalendarConfig;

    let mut h = Harness::connected(2);
    let now = |h: &Harness| h.server.world().resource::<WorldClock>().time();
    assert_eq!(
        now(&h),
        CalendarConfig::default().new_world_in(Default::default())
    );
    h.hello(1, PROTOCOL_VERSION);
    h.pump(2);
    let initial = now(&h);
    let interval = Duration::from_secs(1);
    h.pump(Harness::ticks(interval));
    let expected = initial.advanced(interval.as_secs_f64(), &default());
    let active = now(&h);
    Harness::assert_hours(active.total_hours, expected.total_hours);
    drop(h.clients.pop());
    h.pump(3);
    assert_eq!(now(&h), active);
}

/// Check corrections on an admitted client and pause directly on the server.
#[test]
fn time_sync_every_sixty_seconds_and_on_pause_change() {
    let mut h = Harness::connected(2);
    h.hello(1, PROTOCOL_VERSION);
    h.pump(2);
    let first = h.received::<TimeSync>(1);
    assert!(matches!(first, [sync] if !sync.paused));
    let start = first[0].time;
    let ticks = Harness::ticks(WorldClock::SYNC);
    h.pump(ticks - 1);
    assert_eq!(h.received::<TimeSync>(1).len(), 1);
    h.pump(1);
    let syncs = h.received::<TimeSync>(1);
    assert_eq!(syncs.len(), 2);
    let expected = start.advanced(WorldClock::SYNC.as_secs_f64(), &default());
    assert!(!syncs[1].paused);
    Harness::assert_hours(syncs[1].time.total_hours, expected.total_hours);
    let stopped = syncs[1].time;
    drop(h.clients.pop());
    h.pump(1);
    // An unauthenticated game session cannot be relied on to receive pause events.
    let clock = h.server.world().resource::<WorldClock>();
    // Verify pause and resume via elapsed game time and the wire correction.
    assert_eq!(clock.time(), stopped);
    let before = h.received::<TimeSync>(0).len();
    h.hello(0, PROTOCOL_VERSION);
    h.pump(2);
    assert!(
        h.server.world().resource::<WorldClock>().time().total_hours
            > stopped.total_hours
    );
    assert!(
        matches!(&h.received::<TimeSync>(0)[before..], [sync] if !sync.paused)
    );
}
