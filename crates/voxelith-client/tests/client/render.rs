use super::harness::Harness;
use bevy::{math::DVec3, prelude::*};
use voxelith_client::{Motion, WorldCamera};
use voxelith_core::{BlockId, ChunkPos, ChunkStorage};

/// A grid arriving between submission and the first poll must also win.
#[test]
fn climate_arriving_during_first_mesh_replaces_neutral_result() {
    let mut mirror = Harness::new();
    let pos = ChunkPos(IVec3::ZERO);
    mirror.block(pos, BlockId(2));
    mirror.0.update();
    mirror.send_climate(pos.column());
    // Wait for the published cutout to carry the corrected green value.
    mirror.wait_for_terrain(|mesh| {
        // The last word of a vertex holds its tint below the shade.
        mesh.attributes().any(|(_, values)| {
            matches!(
                values,
                bevy::mesh::VertexAttributeValues::Uint32x4(vertices)
                    if vertices[0][3] & 0x00ff_ffff == 255 << 8
            )
        })
    });
}

/// A later worker completion must spawn directly in the already shifted frame.
#[test]
fn chunk_spawned_after_recentre_is_relative() {
    let mut mirror = Harness::new();
    // The gameplay plugin follows the camera before a single mesh is available.
    mirror.0.world_mut().resource_mut::<Motion>().pose.position =
        DVec3::new(29_000_001.5, f64::from(voxelith_core::SEA_LEVEL), -0.5);
    mirror.0.update();
    let world = mirror.0.world_mut();
    // Only the world camera shares the chunk origin.
    let camera = world
        .query_filtered::<&Transform, With<WorldCamera>>()
        .single(world)
        .unwrap();
    assert!(
        camera
            .translation
            .abs_diff_eq(Vec3::new(0.5, 0.62, 0.5), 1e-6)
    );
    let pos = ChunkPos(IVec3::new(906_250, 5, -1));
    mirror.fill_air_except(pos);
    mirror.send_layer(pos, ChunkStorage::Uniform(BlockId(1)));
    let entity = mirror.wait_for_terrain(|_| true);
    let world = mirror.0.world();
    assert_eq!(
        world.get::<Transform>(entity).unwrap().translation,
        Vec3::new(-1., -1., -31.)
    );
}
