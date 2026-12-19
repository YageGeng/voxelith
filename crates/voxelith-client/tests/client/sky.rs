use super::harness::Harness;
use bevy::prelude::*;
use std::time::Duration;
use voxelith_client::{FluidMaterial, TerrainMaterial};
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
        (
            world
                .resource_ref::<Assets<TerrainMaterial>>()
                .last_changed(),
            world.resource_ref::<Assets<FluidMaterial>>().last_changed(),
        )
    };
    let initial = changes(mirror.0.world());
    mirror.0.update();
    mirror.0.update();
    assert_eq!(changes(mirror.0.world()), initial);
    mirror.0.world_mut().write_message(TimeSync {
        time: GameTime { total_hours: 24. },
        paused: true,
    });
    mirror.0.update();
    let night = changes(mirror.0.world());
    assert_ne!(night.0, initial.0);
    assert_ne!(night.1, initial.1);
}
