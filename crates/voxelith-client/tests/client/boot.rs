use super::harness::Harness;
use bevy::prelude::*;
use bevy_replicon::prelude::ClientState as ConnectionState;
use voxelith_client::{ClientState, Motion};

/// Dropping the endpoint must fail both a pending greeting and active play.
#[test]
fn client_fails_when_server_stops() {
    for phase in [ClientState::Connecting, ClientState::Playing] {
        let Harness(mut app, server) = if phase == ClientState::Connecting {
            Harness::connect(Harness::layer_content())
        } else {
            let mut session = Harness::new();
            session.0.update();
            session
        };
        assert_eq!(*app.world().resource::<State<ClientState>>().get(), phase);
        assert_eq!(
            *app.world().resource::<State<ConnectionState>>().get(),
            ConnectionState::Connected
        );
        assert!(server.is_some());
        drop(server);
        // Drain the endpoint, transition Replicon, then display the failure.
        for _ in 0..3 {
            app.update();
        }
        let world = app.world_mut();
        assert_eq!(
            *world.resource::<State<ClientState>>().get(),
            ClientState::Failed
        );
        assert!(
            world
                .query::<&Text>()
                .single(world)
                .unwrap()
                .0
                .contains("Server stopped")
        );
    }
}

/// The very first rendered transform must already use both saved angles.
#[test]
fn orientation_restored_from_welcome() {
    let Harness(mut app, _peer) =
        Harness::bundled(Some(vec!["core:air".into()]));
    app.update();
    let world = app.world_mut();
    assert_eq!(world.resource::<Motion>().pose, Harness::POSE);
    let camera = world
        .query_filtered::<&Transform, With<Camera3d>>()
        .single(world)
        .unwrap();
    let expected = Quat::from_rotation_y(Harness::POSE.yaw)
        * Quat::from_rotation_x(Harness::POSE.pitch);
    assert!(camera.rotation.abs_diff_eq(expected, 1e-6));
}

/// Reject the entire table and report every unresolved item before publishing gameplay state.
#[test]
fn unknown_item_code_rejected_at_handshake() {
    let local = Harness::layer_content();
    let mut welcome = Harness::welcome(&Harness::layers());
    welcome
        .item_codes
        .extend(["missing:pick".into(), "missing:axe".into()]);
    let Harness(mut app, _peer) = Harness::connect(local);
    app.world_mut().write_message(welcome);
    app.update();
    app.update();
    let world = app.world_mut();
    assert_eq!(
        *world.resource::<State<ClientState>>().get(),
        ClientState::Failed
    );
    let reason = &world.query::<&Text>().single(world).unwrap().0;
    assert!(reason.contains("missing:pick") && reason.contains("missing:axe"));
    assert!(!world.contains_resource::<voxelith_client::ClientInventory>());
}

/// A missing ignition input must stop admission before any gameplay state is installed.
#[test]
fn missing_stick_rejected_at_handshake() {
    let mut welcome = Harness::welcome(&Harness::layers());
    welcome.item_codes.retain(|code| code != "base:stick");
    let Harness(mut app, _peer) = Harness::connect(Harness::layer_content());
    app.world_mut().write_message(welcome);
    app.update();
    app.update();
    let world = app.world_mut();
    assert_eq!(
        *world.resource::<State<ClientState>>().get(),
        ClientState::Failed
    );
    assert!(
        world
            .query::<&Text>()
            .single(world)
            .unwrap()
            .0
            .contains("base:stick")
    );
    assert!(!world.contains_resource::<voxelith_client::ClientInventory>());
}
