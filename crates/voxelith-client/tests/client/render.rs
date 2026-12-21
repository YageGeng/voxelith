use super::harness::Harness;
use bevy::{math::DVec3, prelude::*};
use voxelith_client::{Motion, TerrainMaterial};
use voxelith_core::{BlockId, ChunkPos, ChunkStorage};
use voxelith_protocol::{ChunkData, TerrainEvent};

/// A grid arriving between submission and the first poll must also win.
#[test]
fn climate_arriving_during_first_mesh_replaces_neutral_result() {
    let mut mirror = Harness::new();
    let pos = ChunkPos(IVec3::ZERO);
    mirror.block(pos, BlockId(2));
    mirror.0.update();
    mirror.send_climate(pos.0.xz());
    // Wait for the published cutout to carry the corrected RGB10 value.
    mirror.wait_for_terrain(|mesh| {
        let Some(bevy::mesh::VertexAttributeValues::Uint32(colors)) =
            mesh.attribute(Mesh::ATTRIBUTE_COLOR)
        else {
            return false;
        };
        colors
            .first()
            .is_some_and(|color| color & 0x3fff_ffff == 1023 << 10)
    });
}

impl Harness {
    /// Observe the actual terrain asset without depending on the worker queue layout.
    pub(super) fn wait_for_terrain(
        &mut self,
        ready: impl Fn(&Mesh) -> bool,
    ) -> Entity {
        use std::time::{Duration, Instant};
        type TerrainLayer = With<MeshMaterial3d<TerrainMaterial>>;

        let start = Instant::now();
        loop {
            self.0.update();
            let world = self.0.world_mut();
            let mut terrain =
                world.query_filtered::<(Entity, &Mesh3d), TerrainLayer>();
            if let Ok((entity, handle)) = terrain.single(world)
                && let Some(mesh) =
                    world.resource::<Assets<Mesh>>().get(&handle.0)
                && ready(mesh)
            {
                return entity;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "terrain did not reach expected state"
            );
            std::thread::yield_now();
        }
    }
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
    let camera = world
        .query_filtered::<&Transform, With<Camera3d>>()
        .single(world)
        .unwrap();
    assert!(
        camera
            .translation
            .abs_diff_eq(Vec3::new(0.5, 0.62, 0.5), 1e-6)
    );
    let pos = ChunkPos(IVec3::new(906_250, 5, -1));
    mirror.fill_air_except(pos);
    mirror
        .0
        .world_mut()
        .write_message(TerrainEvent::Data(ChunkData {
            pos,
            storage: ChunkStorage::Uniform(BlockId(1)).into(),
        }));
    let entity = mirror.wait_for_terrain(|_| true);
    let world = mirror.0.world();
    assert_eq!(
        world.get::<Transform>(entity).unwrap().translation,
        Vec3::new(-1., -1., -31.)
    );
}
