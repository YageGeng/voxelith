use bevy::math::{DVec3, IVec3};
use voxelith_core::{BlockId, BlockPos, Chunk};
use voxelith_protocol::{Correction, PlayerMove, PlayerPose};
use voxelith_server::ChunkMap;

use super::harness::Harness;

impl Harness {
    /// Isolate motion from terrain and place solid ground directly beneath the feet.
    fn movement_fixture(&mut self) {
        for chunk in self
            .server
            .world_mut()
            .resource_mut::<ChunkMap>()
            .0
            .values_mut()
        {
            *chunk = Chunk::uniform(BlockId::AIR);
        }
        let ground = BlockPos(self.spawn.floor().as_ivec3() - IVec3::Y);
        self.stamp(ground, self.registry.id("base:granite").expect("granite"));
    }
}

/// Neither excessive speed nor ground penetration can displace the last valid pose.
#[test]
fn teleport_move_corrected() {
    let mut h = Harness::playing(1);
    h.movement_fixture();
    // Keep the accepted sample over known ground, even on a slope.
    let good = h.spawn + DVec3::Y;
    for position in [
        good,
        good + DVec3::X * 50.,
        good + DVec3::Y * 3.,
        good - 2. * DVec3::Y,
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
    let next = good + DVec3::Y * 4.;
    h.move_to(next);
    assert_eq!(h.received::<Correction>(0).len(), 3);
    // The client ticks faster than the server. Both packets get at least 50 ms.
    for offset in [2., 4.] {
        h.send(
            0,
            PlayerMove {
                position: next + DVec3::Z * offset,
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
        next + DVec3::Z * 4.
    );
}

/// Descend thirty blocks in one tick after climbing through open air.
#[test]
fn fall_not_corrected() {
    let mut h = Harness::playing(1);
    h.movement_fixture();
    for step in (1..=16).chain([1]) {
        let position = h.spawn + DVec3::Y * f64::from(2 * step);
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
            position: h.spawn + DVec3::Y * 2.,
            yaw: 0.25,
            pitch: -0.5
        }
    );
}

/// Unloaded ground may have been excavated, so it cannot reject a move.
#[test]
fn absent_chunk_not_solid_for_movement() {
    let mut h = Harness::playing(1);
    h.movement_fixture();
    let target = h.spawn - DVec3::Y;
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
        .remove(&BlockPos(target.floor().as_ivec3()).chunk())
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

/// Reject a short step whose centre stays inside while the body crosses the wall.
#[test]
fn border_move_rejected() {
    let mut h = Harness::bounded(2);
    h.movement_fixture();
    let mut position = h.spawn + DVec3::Y;
    position.x = f64::from(h.save.0.border) - PlayerPose::HALF_WIDTH;
    h.move_to(position);
    assert!(h.received::<Correction>(0).is_empty());
    h.move_to(position + DVec3::X * 0.1);
    assert_eq!(h.received::<Correction>(0), [Correction { position }]);
}
