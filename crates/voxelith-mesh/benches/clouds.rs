use std::{hint::black_box, path::Path};

use criterion::Criterion;
use glam::Vec2;
use voxelith_climate::{CalendarConfig, ClimateClock, GameTime};
use voxelith_core::BlockRegistry;
use voxelith_mesh::clouds::{CloudDensity, CloudMesher, RainGrid};

/// Include the climate noise and bilinear lookup, excluding one-time PNG decoding.
fn main() {
    let path = Path::new(BlockRegistry::BUNDLED_CONTENT)
        .join("base/textures/environment/clouds.png");
    let pixels = image::open(path).expect("bundled cloud map").into_luma8();
    let density = CloudDensity(
        pixels
            .into_raw()
            .into_boxed_slice()
            .try_into()
            .expect("256 square"),
    );
    let clock = ClimateClock::new(
        17,
        CalendarConfig::default(),
        voxelith_climate::Latitude::POLAR_EQUATOR_DISTANCE,
    );
    let time = GameTime::NEW_WORLD;
    let center = Vec2::ZERO;
    let sample = || {
        let instant = clock.instant(&time);
        // A dry-to-wet gradient exercises both sparse and dense portions in one build.
        RainGrid::sample(center, |p| {
            let mean = (ClimateClock::NEUTRAL_RAINFALL as f32
                + p.x as f32 / 1024.)
                .clamp(0., 1.);
            instant.precipitation(p.x, p.y, mean)
        })
    };
    // Guard the benchmark against a future change to the seeded noise.
    let grid = sample();
    let minimum = grid.values.iter().copied().fold(1., f32::min);
    let maximum = grid.values.iter().copied().fold(0., f32::max);
    println!("rain range: {minimum}..{maximum}");
    assert!(minimum <= 0.05 && maximum >= 0.6);
    let rebuild = || {
        let rain = sample();
        CloudMesher::builder()
            .density(&density)
            .rain(&rain)
            .center(center)
            .drift(CloudMesher::offset(time.total_hours * 3600.))
            .build()
            .mesh()
    };
    let count = rebuild().positions.len();
    println!("cloud vertices: {count}");
    assert!(count <= 60_000);
    let mut criterion = Criterion::default().configure_from_args();
    criterion.bench_function("clouds", |b| b.iter(black_box(&rebuild)));
    criterion.final_summary();
}
