use std::{collections::HashMap, hint::black_box, path::Path};

use criterion::{BatchSize, Criterion};
use glam::{IVec2, Vec3Swizzles, ivec3};
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, CHUNK_SIZE, ChunkCells, ChunkPos,
    ChunkStorage, Content, WORLD_HEIGHT, WorldBorder,
};
use voxelith_light::{BlockSource, LightTables, WorldLight};
use voxelith_worldgen::{Generator, WorldGenConfig};

#[derive(Default)]
struct Terrain(HashMap<ChunkPos, ChunkCells>);

impl BlockSource for Terrain {
    /// Borrow the generated blocks without measuring terrain generation.
    fn chunk(&self, pos: ChunkPos) -> Option<&ChunkStorage> {
        Some(&self.0.get(&pos)?.storage)
    }
}

/// Benchmark arrival and an independent surface edit at the seed-zero spawn.
fn main() {
    let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
    // Keep full pack validation outside the timed loop.
    let registry = Content::load(root).expect("bundled blocks").blocks;
    let config =
        WorldGenConfig::load(root, &registry).expect("bundled terrain");
    let world = Generator::new(0, WorldBorder::DEFAULT_RADIUS, config);
    let spawn = BlockPos(world.spawn_point().floor().as_ivec3());
    let center = spawn.chunk().0.xz();
    let mut blocks = Terrain::default();
    // Match production attenuation and covered-face rules for every block.
    let mut sky = WorldLight::new(LightTables::from(&registry));
    for z in -1..=1 {
        for x in -1..=1 {
            let col = center + IVec2::new(x, z);
            blocks.0.extend(
                ChunkPos::column_layers(col).zip(world.generate_column(col)),
            );
            if col != center {
                sky.light_column(col, &blocks);
            }
        }
    }
    let mut criterion = Criterion::default().configure_from_args();
    criterion.bench_function("light_column", |b| {
        b.iter_batched_ref(
            || sky.clone(),
            |s| s.light_column(black_box(center), &blocks),
            BatchSize::SmallInput,
        )
    });
    // Prepare the same lit column for both edit benchmarks.
    sky.light_column(center, &blocks);
    // Passable vegetation can occupy the spawn cell and reach across a layer seam.
    let edit = (spawn.0.y..WORLD_HEIGHT)
        .map(|y| BlockPos(spawn.0.with_y(y)))
        .find(|p| {
            blocks
                .chunk(p.chunk())
                .expect("loaded layer")
                .get(p.local())
                == BlockId::AIR
        })
        .expect("air at or above spawn");
    let chunk = edit.chunk();
    let local = edit.local();
    assert_eq!(sky.chunk(chunk).expect("lit edit layer").block(local), 0);
    let layer = blocks.0.get_mut(&chunk).expect("edit layer");
    assert_eq!(layer.get(local), BlockId::AIR);
    let stone = registry.id("base:andesite").expect("stone");
    layer.set(local, stone.into());
    criterion.bench_function("single_edit", |b| {
        b.iter_batched_ref(
            || sky.clone(),
            |s| s.edit(black_box(&[(edit, BlockId::AIR)]), &blocks),
            BatchSize::SmallInput,
        )
    });
    // Start from the same snapshot as the single edit and cover one
    // exposed air cell per shaft, like a column-wide hourly snowfall.
    blocks
        .0
        .get_mut(&chunk)
        .expect("edit layer")
        .set(local, BlockId::AIR.into());
    let snow = registry.id("base:snow-layer-1").expect("snow");
    let mut edits = Vec::new();
    let origin = center * CHUNK_SIZE;
    for z in origin.y..origin.y + CHUNK_SIZE {
        for x in origin.x..origin.x + CHUNK_SIZE {
            let y = (0..WORLD_HEIGHT)
                .rev()
                .find(|&y| {
                    let p = BlockPos(ivec3(x, y, z));
                    blocks
                        .chunk(p.chunk())
                        .expect("loaded layer")
                        .get(p.local())
                        != BlockId::AIR
                })
                .expect("surface");
            let p = BlockPos(ivec3(x, y + 1, z));
            blocks
                .0
                .get_mut(&p.chunk())
                .expect("surface layer")
                .set(p.local(), snow.into());
            edits.push((p, BlockId::AIR));
        }
    }
    criterion.bench_function("batch_edit_1024", |b| {
        b.iter_batched_ref(
            || sky.clone(),
            |s| s.edit(black_box(&edits), &blocks),
            BatchSize::SmallInput,
        )
    });
    criterion.final_summary();
}
