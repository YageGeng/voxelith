use std::{hint::black_box, path::Path, sync::Arc};

use criterion::{BatchSize, Criterion};
use glam::IVec2;
use voxelith_climate::{CalendarConfig, GameTime};
use voxelith_core::{BlockRegistry, COLUMN_CELLS, Content, WorldBorder};
use voxelith_worldgen::{
    ColumnSurface, EnvironmentModel, Generator, WorldGenConfig,
};

/// Compare a warm column with a nearly two-year replay from an empty region cache.
fn main() {
    let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
    // Keep full pack validation outside the timed loop.
    let registry = Content::load(root).expect("bundled blocks").blocks;
    let config =
        WorldGenConfig::load(root, &registry).expect("bundled terrain");
    let generator =
        Arc::new(Generator::new(42, WorldBorder::DEFAULT_RADIUS, config));
    let model = EnvironmentModel::new(
        Arc::clone(&generator),
        &registry,
        CalendarConfig::default(),
    )
    .expect("environment blocks");
    let time = GameTime {
        total_hours: CalendarConfig::default().hours_per_year() * 2. - 1.,
    };
    let column = IVec2::new(-8, -8);
    // Exercise both interpolations for all cells, even over water.
    let surface = ColumnSurface {
        support: Box::new([Some(180); COLUMN_CELLS]),
        lake: Box::new([Some(159); COLUMN_CELLS]),
    };
    black_box(model.column(column, &surface, time));
    let mut criterion = Criterion::default().configure_from_args();
    criterion.bench_function("environment_warm_column", |b| {
        b.iter(|| model.column(black_box(column), &surface, time))
    });
    // Include extraction from a real column to expose scan costs separately.
    let chunks = generator.generate_column(column);
    criterion.bench_function("environment_warm_with_surface", |b| {
        b.iter(|| {
            let storages = chunks.each_ref().map(|c| c.storage.as_ref());
            let surface = ColumnSurface::from_column(&storages, &model.blocks);
            model.column(column, &surface, time)
        })
    });
    // Construct the clock outside the timed loop, retaining only terrain maps.
    criterion.bench_function("environment_cold_region", |b| {
        b.iter_batched_ref(
            || {
                EnvironmentModel::new(
                    Arc::clone(&generator),
                    &registry,
                    CalendarConfig::default(),
                )
                .expect("environment blocks")
            },
            |cold| cold.column(column, &surface, time),
            BatchSize::PerIteration,
        )
    });
    criterion.final_summary();
}
