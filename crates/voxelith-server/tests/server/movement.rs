use std::fs;

use bevy::math::{DVec3, IVec3};
use voxelith_core::{BlockId, BlockPos, Chunk};
use voxelith_protocol::{
    ChunkData, Correction, PROTOCOL_VERSION, PlayerMove, PlayerPose, Welcome,
};
use voxelith_server::ChunkMap;

use super::harness::{Harness, TestWorld};

impl TestWorld {
    /// Add two solid partial shapes without requiring bundled slabs or snow.
    fn with_steps() -> Self {
        let mut save = Self::new();
        let root = save.0.world_dir.join("content");
        // Keep world generation intact and all fixture writes in the private save.
        let mut dirs =
            vec![(save.0.content_root.join("base"), root.join("base"))];
        while let Some((source, target)) = dirs.pop() {
            fs::create_dir_all(&target).expect("fixture directory");
            for entry in fs::read_dir(source).expect("base pack") {
                let entry = entry.expect("pack entry");
                let dest = target.join(entry.file_name());
                if entry.path().is_dir() {
                    dirs.push((entry.path(), dest));
                } else {
                    fs::copy(entry.path(), dest).expect("copy pack file");
                }
            }
        }
        for (code, height) in [("test-slab", 8), ("test-snow-3", 6)] {
            let block = serde_json::json!({
                "code": code, "solid": true, "textures": {"all": "block/granite"},
                "shape": {"boxes": [[0, 0, 0, 16, height, 16]]}
            });
            fs::write(
                root.join(format!("base/blocks/{code}.json")),
                block.to_string(),
            )
            .expect("fixture block");
        }
        save.0.content_root = root;
        save
    }
}

impl Harness {
    /// Isolate motion from terrain and place solid ground directly beneath the feet.
    pub(super) fn movement_fixture(&mut self) {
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
        self.stamp(
            ground,
            self.content.blocks.id("base:granite").expect("granite"),
        );
    }
}

/// Walk from level ground onto each partial surface over the local transport.
#[test]
fn server_accepts_step_up_moves() {
    let mut h = Harness::open(TestWorld::with_steps(), 1);
    h.hello(0, PROTOCOL_VERSION);
    let expected = Harness::chunks_for(h.save.0.view_radius);
    h.pump_until(|h| h.received::<ChunkData>(0).len() == expected, 300);
    h.movement_fixture();

    for (code, axis, rise) in [
        ("base:test-slab", IVec3::X, 0.5),
        ("base:test-snow-3", IVec3::Z, 0.375),
    ] {
        let cell = h.spawn.floor().as_ivec3() + axis;
        h.stamp(
            BlockPos(cell - IVec3::Y),
            h.content.blocks.id("base:granite").expect("ground"),
        );
        h.stamp(BlockPos(cell), h.content.blocks.id(code).expect("step"));
        // The leading edge crosses first, while the centre is still over ground.
        for distance in [0.25, 0.5, 0.75, 1., 0.75, 0.5, 0.25, 0.] {
            let y = if distance > 0. { rise } else { 0. };
            let feet = h.spawn + axis.as_dvec3() * distance + DVec3::Y * y;
            h.move_to(feet);
            assert!(h.received::<Correction>(0).is_empty(), "{code} at {feet}");
            let world = h.server.world_mut();
            let pose =
                world.query::<&PlayerPose>().single(world).expect("player");
            assert_eq!(pose.position, feet);
        }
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
            PlayerMove(PlayerPose {
                position,
                yaw: 0.,
                pitch: 0.,
            }),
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
            PlayerMove(PlayerPose {
                position: next + DVec3::Z * offset,
                yaw: 0.,
                pitch: 0.,
            }),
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
            PlayerMove(PlayerPose {
                position,
                yaw: 0.25,
                pitch: -0.5,
            }),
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
        PlayerMove(PlayerPose {
            position: target,
            yaw: 0.,
            pitch: 0.,
        }),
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
    position.x =
        f64::from(h.received::<Welcome>(0)[0].border) - PlayerPose::HALF_WIDTH;
    h.move_to(position);
    assert!(h.received::<Correction>(0).is_empty());
    h.move_to(position + DVec3::X * 0.1);
    assert_eq!(h.received::<Correction>(0), [Correction { position }]);
}
