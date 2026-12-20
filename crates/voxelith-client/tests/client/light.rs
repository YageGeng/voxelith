use super::harness::Harness;
use bevy::prelude::*;
use voxelith_client::{ClientChunks, ClientLight};
use voxelith_core::{BlockId, ChunkPos, ChunkStorage, LocalIndex};
use voxelith_protocol::ChunkData;

/// Already published terrain must relight ahead of a full frame of arrivals.
#[test]
fn replacement_precedes_new_columns() {
    let mut mirror = Harness::new();
    let center = ChunkPos(IVec3::ZERO);
    mirror.block(center, BlockId(1));
    mirror.wait_for_terrain(|_| true);
    for x in 4..8 {
        mirror.block(ChunkPos(IVec3::X * x), BlockId(1));
    }
    mirror.block(center, BlockId(2));
    mirror.0.update();
    let levels = mirror.0.world().resource::<ClientLight>().levels();
    assert!(levels.is_lit(IVec2::ZERO));
    assert!(!levels.is_lit(IVec2::X * 7));
}

/// Replacing a solid roof must leave the same field as a fresh open column.
#[test]
fn resent_chunk_relights_column() {
    let mut mirror = Harness::new();
    let roof = ChunkPos(IVec3::Y * 5);
    mirror.fill_air_except(roof);
    mirror.0.world_mut().write_message(ChunkData {
        pos: roof,
        storage: ChunkStorage::Uniform(BlockId(1)).into(),
    });
    mirror.wait_for_terrain(|_| true);
    let bottom = ChunkPos(IVec3::ZERO);
    assert_eq!(
        mirror
            .0
            .world()
            .resource::<ClientLight>()
            .levels()
            .chunk(bottom)
            .unwrap()
            .sky(LocalIndex(0)),
        0
    );
    mirror.0.world_mut().write_message(ChunkData {
        pos: roof,
        storage: ChunkStorage::Uniform(BlockId::AIR).into(),
    });
    mirror.0.update();
    let world = mirror.0.world();
    let mut fresh =
        voxelith_light::WorldLight::new((&Harness::layers()).into());
    fresh.light_column(IVec2::ZERO, world.resource::<ClientChunks>());
    let levels = world.resource::<ClientLight>().levels();
    for pos in ChunkPos::column_layers(IVec2::ZERO) {
        assert_eq!(levels.chunk(pos).unwrap(), fresh.chunk(pos).unwrap());
    }
}
