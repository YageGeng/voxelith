use bevy::prelude::*;
use bevy_replicon::prelude::*;
use voxelith_protocol::*;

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
            .block_codes(h.registry.codes())
            .spawn(h.spawn)
            .view_radius(1)
            .border(h.save.0.border)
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
    // Version 1 encoded positions as f32 and cannot join a v2 session.
    h.hello(0, 1);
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
