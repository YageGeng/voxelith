use bevy::prelude::*;
use voxelith_protocol::{Correction, PlayerMove, PlayerPose};

use super::harness::Harness;

/// Neither excessive speed nor ground penetration can displace the last valid pose.
#[test]
fn teleport_move_corrected() {
    let mut h = Harness::playing(1);
    let good = Harness::SPAWN - Vec3::X;
    for position in [
        good,
        good + Vec3::X * 50.,
        good + Vec3::Y * 3.,
        good - Vec3::Y,
    ] {
        h.send(
            0,
            PlayerMove {
                position,
                yaw: 0.,
                pitch: 0.,
            },
        );
        h.pump(1);
    }
    h.pump(1);
    assert_eq!(
        h.received::<Correction>(0),
        [Correction { position: good }; 3]
    );
    // A longer pause permits a larger step; rejected moves reset the clock too.
    h.pump(2);
    let next = good + Vec3::X * 4.;
    h.move_to(next);
    assert_eq!(h.received::<Correction>(0).len(), 3);
    // The client ticks faster than the server. Both packets get at least 50 ms.
    for offset in [2., 4.] {
        h.send(
            0,
            PlayerMove {
                position: next + Vec3::Z * offset,
                yaw: 0.,
                pitch: 0.,
            },
        );
    }
    h.pump(2);
    assert_eq!(h.received::<Correction>(0).len(), 3);
    let world = h.server.world_mut();
    assert_eq!(
        world
            .query::<&PlayerPose>()
            .single(world)
            .expect("player")
            .position,
        next + Vec3::Z * 4.
    );
}

/// Descend thirty blocks in one tick after climbing through open air.
#[test]
fn fall_not_corrected() {
    let mut h = Harness::playing(1);
    for step in (1..=16).chain([1]) {
        let position = Harness::SPAWN + Vec3::Y * (2 * step) as f32;
        h.send(
            0,
            PlayerMove {
                position,
                yaw: 0.25,
                pitch: -0.5,
            },
        );
        h.pump(1);
    }
    h.pump(1);
    assert!(h.received::<Correction>(0).is_empty());
    let world = h.server.world_mut();
    assert_eq!(
        *world.query::<&PlayerPose>().single(world).expect("player"),
        PlayerPose {
            position: Harness::SPAWN + Vec3::Y * 2.,
            yaw: 0.25,
            pitch: -0.5
        }
    );
}

/// Unloaded ground may have been excavated, so it cannot reject a move.
#[test]
fn absent_chunk_not_solid_for_movement() {
    use voxelith_core::ChunkPos;
    use voxelith_server::ChunkMap;

    let mut h = Harness::playing(1);
    let target = Harness::SPAWN - Vec3::Y;
    h.send(
        0,
        PlayerMove {
            position: target,
            yaw: 0.,
            pitch: 0.,
        },
    );
    h.pump(1);
    // Remove the ground just before validation, before streaming can refill it.
    h.server
        .world_mut()
        .resource_mut::<ChunkMap>()
        .0
        .remove(&ChunkPos(IVec3::Y))
        .expect("loaded ground");
    h.pump(1);
    assert!(h.received::<Correction>(0).is_empty());
    let world = h.server.world_mut();
    assert_eq!(
        world
            .query::<&PlayerPose>()
            .single(world)
            .expect("player")
            .position,
        target
    );
}
