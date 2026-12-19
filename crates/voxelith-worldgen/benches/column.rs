use std::{hint::black_box, path::Path};

use criterion::Criterion;
use glam::IVec2;
use voxelith_core::BlockRegistry;
use voxelith_worldgen::{Generator, WorldGenConfig};

/// Cycle through more than 2048 columns so only the region cache stays warm.
fn main() {
    let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
    let registry = BlockRegistry::load(root).expect("bundled blocks");
    let config =
        WorldGenConfig::load(root, &registry).expect("bundled terrain");
    let world = Generator::new(1, voxelith_core::WorldBorder::DEFAULT, config);
    for z in -2..2 {
        for x in -2..2 {
            black_box(world.climate_at(x * 512, z * 512));
        }
    }
    let mut i = 0;
    let mut criterion = Criterion::default().configure_from_args();
    criterion.bench_function("generate_column", |b| {
        b.iter(|| {
            let column = IVec2::new(i % 64 - 32, i / 64 - 32);
            i = (i + 1) % 4096;
            world.generate_column(black_box(column))
        })
    });
    criterion.final_summary();
}
