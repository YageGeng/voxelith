use std::{hint::black_box, path::Path};

use criterion::Criterion;
use voxelith_core::{BlockRegistry, ColumnPos, Content};
use voxelith_worldgen::{Generator, WorldGenConfig};

/// Cycle through more than 2048 columns so only the region cache stays warm.
fn main() {
    let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
    // Keep full pack validation outside the timed loop.
    let registry = Content::load(root).expect("bundled blocks").blocks;
    let config =
        WorldGenConfig::load(root, &registry).expect("bundled terrain");
    let world =
        Generator::new(1, voxelith_core::WorldBorder::DEFAULT_RADIUS, config);
    for z in -2..2 {
        for x in -2..2 {
            // Prime the same sixteen regions through the column API.
            black_box(world.column_climate(ColumnPos(
                glam::IVec2::new(x, z) * (512 / voxelith_core::CHUNK_SIZE),
            )));
        }
    }
    let mut i = 0;
    let mut criterion = Criterion::default().configure_from_args();
    criterion.bench_function("generate_column", |b| {
        b.iter(|| {
            let column = ColumnPos::new(i % 64 - 32, i / 64 - 32);
            i = (i + 1) % 4096;
            world.generate_column(black_box(column))
        })
    });
    criterion.final_summary();
}
