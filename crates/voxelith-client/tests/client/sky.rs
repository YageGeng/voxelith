use super::harness::Harness;
use bevy::{prelude::*, render::storage::ShaderBuffer};
use std::time::Duration;
use voxelith_client::TerrainMaterial;
use voxelith_climate::GameTime;
use voxelith_protocol::TimeSync;

/// Crossing real-time water frame boundaries must not dirty any CPU material.
#[test]
fn stable_sky_keeps_materials_unchanged() {
    let mut mirror = Harness::new();
    mirror
        .0
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            Duration::from_millis(150),
        ));
    mirror.0.world_mut().write_message(TimeSync {
        time: GameTime { total_hours: 12. },
        paused: true,
    });
    mirror.0.update();
    let changes = |world: &World| {
        // The shared store includes the material bound to water.
        world
            .resource_ref::<Assets<TerrainMaterial>>()
            .last_changed()
    };
    let initial = changes(mirror.0.world());
    let buffers = |world: &World| {
        world.resource_ref::<Assets<ShaderBuffer>>().last_changed()
    };
    let day = buffers(mirror.0.world());
    mirror.0.update();
    mirror.0.update();
    assert_eq!(changes(mirror.0.world()), initial);
    assert_eq!(buffers(mirror.0.world()), day);
    mirror.0.world_mut().write_message(TimeSync {
        time: GameTime { total_hours: 24. },
        paused: true,
    });
    mirror.0.update();
    // Even a complete day-to-night change only invalidates the lightmap.
    assert_ne!(buffers(mirror.0.world()), day);
    assert_eq!(changes(mirror.0.world()), initial);
}
