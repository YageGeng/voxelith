//! Exercise the client through its session plugins and protocol messages.
mod boot;
mod chunks;
mod climate;
mod harness;
mod items;
mod keys;
mod light;
mod render;
mod session;
mod settings;
mod sky;
mod stalls;

use bevy::prelude::*;
use harness::Harness;
use voxelith_client::TerrainMaterial;

impl Harness {
    /// Observe the actual terrain asset without depending on the worker queue layout.
    fn wait_for_terrain(&mut self, ready: impl Fn(&Mesh) -> bool) -> Entity {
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
