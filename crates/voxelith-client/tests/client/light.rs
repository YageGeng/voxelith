use super::harness::Harness;
use bevy::prelude::*;
use voxelith_client::{ClientChunks, ClientLight};
use voxelith_core::{BlockId, ChunkPos, ChunkStorage, ColumnPos, LocalIndex};

/// Already published terrain must relight ahead of a full batch of arrivals.
#[test]
fn replacement_precedes_new_columns() {
    let mut mirror = Harness::new();
    let center = ChunkPos(IVec3::ZERO);
    mirror.block(center, BlockId(1));
    mirror.wait_for_terrain(|_| true);
    for x in 4..13 {
        mirror.block(ChunkPos(IVec3::X * x), BlockId(1));
    }
    mirror.block(center, BlockId(2));
    mirror.light(ColumnPos::default());
    let levels = mirror.0.world().resource::<ClientLight>().levels();
    assert!(!levels.is_lit(ColumnPos(IVec2::X * 12)));
}

/// Replacing a solid roof must leave the same field as a fresh open column.
#[test]
fn resent_chunk_relights_column() {
    let mut mirror = Harness::new();
    let roof = ChunkPos(IVec3::Y * 5);
    mirror.fill_air_except(roof);
    mirror.send_layer(roof, ChunkStorage::Uniform(BlockId(1)));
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
    mirror.send_layer(roof, ChunkStorage::Uniform(BlockId::AIR));
    mirror.light(ColumnPos::default());
    let world = mirror.0.world();
    let mut fresh =
        voxelith_light::WorldLight::new((&Harness::layers()).into());
    fresh.light_column(ColumnPos::default(), world.resource::<ClientChunks>());
    let levels = world.resource::<ClientLight>().levels();
    for pos in ChunkPos::column_layers(ColumnPos::default()) {
        assert_eq!(levels.chunk(pos).unwrap(), fresh.chunk(pos).unwrap());
    }
}
