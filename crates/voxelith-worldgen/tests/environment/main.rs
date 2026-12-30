use std::{
    path::Path,
    sync::{Arc, LazyLock},
    thread,
};

use glam::IVec2;
use voxelith_climate::{CalendarConfig, ClimateClock, GameTime};
use voxelith_core::{
    BlockId, BlockRegistry, CHUNK_LAYERS, CHUNK_SIZE, COLUMN_CELLS,
    ChunkStorage, ColumnPos, Content, EnvOffset, LocalIndex, WORLD_HEIGHT,
    WorldBorder,
};
use voxelith_worldgen::{
    ColumnEnvironment, ColumnSurface, EnvironmentModel, Generator,
    WorldGenConfig,
};

struct World {
    generator: Arc<Generator>,
    registry: BlockRegistry,
    model: EnvironmentModel,
}

impl World {
    // Sample the same January noon at temperate and polar latitudes.
    const TEMPERATE: IVec2 = IVec2::new(-8, -8);
    const POLAR: IVec2 = IVec2::new(-8, -920);
    const COLD: IVec2 = IVec2::new(0, -320);
    // Use January and July at noon to separate freeze and thaw.
    const WINTER: i32 = 2700;
    const SUMMER: i32 = 3996;

    /// Keep synthetic surfaces independent of the bundled terrain configuration.
    fn new() -> Self {
        // Use the validated pack IDs for the surface palette, loaded once for all tests.
        static PACK: LazyLock<(BlockRegistry, WorldGenConfig)> =
            LazyLock::new(|| {
                let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
                let registry = Content::load(root).expect("blocks").blocks;
                let config =
                    WorldGenConfig::load(root, &registry).expect("worldgen");
                (registry, config)
            });
        let (registry, config) = PACK.clone();
        let generator =
            Arc::new(Generator::new(42, WorldBorder::DEFAULT_RADIUS, config));
        // Surface IDs must come from the same registry as the environment model.
        let model = EnvironmentModel::new(
            Arc::clone(&generator),
            &registry,
            CalendarConfig::default(),
        )
        .expect("environment blocks");
        Self {
            generator,
            registry,
            model,
        }
    }

    /// Fix elevation to isolate weather from terrain and tree placement.
    fn flat(&self, column: ColumnPos, hour: i32) -> ColumnEnvironment {
        let surface = ColumnSurface {
            support: Box::new([Some(voxelith_core::SEA_LEVEL); COLUMN_CELLS]),
            lake: Box::new([Some(voxelith_core::SEA_LEVEL - 1); COLUMN_CELLS]),
        };
        self.model.column(
            column,
            &surface,
            GameTime {
                total_hours: hour.into(),
            },
        )
    }

    /// Sample a 14 by 14 lattice spanning the region containing the site.
    fn mean_layers(&self, column: ColumnPos) -> f32 {
        let origin = column.div_euclid(IVec2::splat(16)) * 16;
        let mut sum = 0;
        for z in 0..14 {
            for x in 0..14 {
                let p = (IVec2::new(x, z) * 2 + IVec2::ONE) * 512 / 28;
                let env =
                    self.flat(ColumnPos(origin + p / CHUNK_SIZE), Self::WINTER);
                let cell = p.x % CHUNK_SIZE + CHUNK_SIZE * (p.y % CHUNK_SIZE);
                let layers = env.snow_layers(cell.cast_unsigned() as usize, 0.);
                assert!(layers <= 8);
                sum += u32::from(layers);
            }
        }
        sum as f32 / 196.
    }

    /// Place fixture blocks in the first row, including across chunk seams.
    fn surface(&self, blocks: &[(u8, i32, &str)]) -> ColumnSurface {
        let mut chunks: [_; CHUNK_LAYERS as usize] =
            std::array::from_fn(|_| ChunkStorage::Uniform(BlockId::AIR));
        for &(x, y, code) in blocks {
            let layer = (y / CHUNK_SIZE).cast_unsigned() as usize;
            chunks.get_mut(layer).expect("layer").set(
                LocalIndex::new(x, (y % CHUNK_SIZE).cast_unsigned() as u8, 0),
                self.registry.id(code).expect(code),
            );
        }
        ColumnSurface::from_column(&chunks.each_ref(), &self.model.blocks)
    }
}

/// Reject a registry too small for the resolved environment palette before scheduling work.
#[test]
fn incomplete_environment_palette_is_rejected() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/environment/fixtures");
    let registry = Content::load(&fixture)
        .expect("partial surface blocks")
        .blocks;
    assert!(matches!(
        EnvironmentModel::new(
            World::new().generator,
            &registry,
            CalendarConfig::default()
        ),
        Err(voxelith_core::ContentError::InvalidRegistry(_))
    ));
}

/// The January noon sample should have patchy shallow cover.
#[test]
fn temperate_winter_one_to_three_layers() {
    let mean = World::new().mean_layers(ColumnPos(World::TEMPERATE));
    println!("temperate mean {mean}");
    assert!((1.0..=3.0).contains(&mean));
}

/// A northern site close to the pole accumulates nearly a full block.
#[test]
fn polar_winter_deep_snow() {
    let mean = World::new().mean_layers(ColumnPos(World::POLAR));
    println!("polar mean {mean}");
    assert!((6.0..=8.0).contains(&mean));
}

/// Check all months at the equator as well as temperate midsummer.
#[test]
fn summer_and_equator_bare() {
    let world = World::new();
    for env in (0..12)
        .map(|m| world.flat(ColumnPos::new(0, 625), World::WINTER + m * 216))
        .chain([world.flat(ColumnPos(World::TEMPERATE), World::SUMMER)])
    {
        assert!((0..COLUMN_CELLS).all(|i| env.snow_layers(i, 0.) == 0));
    }
}

/// Track the thaw hourly so a single jump cannot pass as gradual melting.
#[test]
fn spring_melts_gradually() {
    let world = World::new();
    let mut previous = 0;
    let mut melt_days = Vec::new();
    let year = CalendarConfig::default().hours_per_year() as i32;
    for hour in year + 432..year + 1080 {
        let current =
            world.flat(ColumnPos(World::COLD), hour).snow_layers(0, 0.);
        assert!(previous < 2 || current > 0, "hour {hour}");
        if current < previous {
            melt_days.push(hour / 24);
        }
        previous = current;
    }
    melt_days.dedup();
    assert!(melt_days.len() >= 3, "{melt_days:?}");
    assert_eq!(previous, 0);
}

/// Independent caches on different threads must agree down to the last bit.
#[test]
fn deterministic_across_instances() {
    let query =
        || World::new().flat(ColumnPos(World::TEMPERATE), World::WINTER);
    let other = thread::spawn(query);
    let a = query();
    let b = other.join().expect("worker");
    assert_eq!(a.snow, b.snow);
    assert_eq!(a.ice, b.ice);
}

/// Exercise incremental extension, anchor changes, large jumps and rewinding.
#[test]
fn time_jump_matches_fresh_model() {
    let world = World::new();
    let surface = ColumnSurface {
        support: Box::new(std::array::from_fn(|i| {
            Some(i as i32 % WORLD_HEIGHT)
        })),
        lake: Box::new([Some(170); COLUMN_CELLS]),
    };
    let year = CalendarConfig::default().hours_per_year() as i32;
    let boundary = year * 2;
    for hour in (boundary - 24..=boundary + 24).chain([
        year * 1000 + 108,
        World::WINTER,
        0,
    ]) {
        let time = GameTime {
            total_hours: f64::from(hour) + 0.75,
        };
        let actual =
            world
                .model
                .column(ColumnPos(World::TEMPERATE), &surface, time);
        if hour % 12 == 0 {
            let fresh = EnvironmentModel::new(
                Arc::clone(&world.generator),
                &world.registry,
                CalendarConfig::default(),
            )
            .expect("environment blocks");
            let expected =
                fresh.column(ColumnPos(World::TEMPERATE), &surface, time);
            assert_eq!(actual.snow, expected.snow);
            assert_eq!(actual.ice, expected.ice);
        }
    }
}

/// A shortened calendar makes an independent full replay at one corner inexpensive.
#[test]
fn corner_matches_previous_year_replay() {
    let world = World::new();
    let calendar = CalendarConfig {
        days_per_month: 1,
        ..Default::default()
    };
    let model = EnvironmentModel::new(
        Arc::clone(&world.generator),
        &world.registry,
        calendar,
    )
    .expect("environment blocks");
    let clock = ClimateClock::new(world.generator.climate_seed(), calendar);
    let year = calendar.hours_per_year() as i32;
    let end = 3 * year + 12;
    // The first column cell is exactly the shared region corner.
    let climate = world.generator.column_climate(ColumnPos::default());
    let mut snow = 0.0_f32;
    let mut ice = 0.0_f32;
    for hour in 2 * year..end {
        let time = GameTime {
            total_hours: hour.into(),
        };
        let instant = clock.instant(&time);
        let temperature = |y| {
            instant.temperature(
                ClimateClock::mean_at(climate.temperature[0], y),
                climate.rainfall[0],
                &voxelith_climate::Latitude::at(0),
            )
        };
        let t = temperature(WORLD_HEIGHT - 1);
        let rain = instant.precipitation(0, 0, climate.rainfall[0]);
        let change = if t > 1.5 || (rain < 0.05 && t > 0.) {
            -t / 15.
        } else {
            rain / 3.
        };
        snow = (snow + change).clamp(0., 9.6);
        ice = (ice
            + ((-4. - temperature(voxelith_core::SEA_LEVEL)) / 10.)
                .clamp(-1., 1.))
        .clamp(0., 48.);
    }
    let surface = ColumnSurface {
        support: Box::new([Some(WORLD_HEIGHT - 1); COLUMN_CELLS]),
        lake: Box::new([Some(voxelith_core::SEA_LEVEL - 1); COLUMN_CELLS]),
    };
    let env = model.column(
        ColumnPos::default(),
        &surface,
        GameTime {
            total_hours: f64::from(end) + 0.99,
        },
    );
    assert_eq!(env.snow[0].to_bits(), snow.to_bits());
    assert_eq!(env.ice[0].to_bits(), ice.to_bits());
}

/// Adjacent samples can differ by at most one region step of either cap.
#[test]
fn continuous_across_region_border() {
    let world = World::new();
    let a = world.flat(ColumnPos::new(-1, -8), World::WINTER);
    let b = world.flat(ColumnPos::new(0, -8), World::WINTER);
    for (left, right, cap) in [(&a.snow, &b.snow, 9.6), (&a.ice, &b.ice, 48.)] {
        for (l, r) in left
            .as_chunks::<32>()
            .0
            .iter()
            .zip(right.as_chunks::<32>().0)
        {
            assert!((l[31] - r[0]).abs() <= cap / 512. + 1e-5);
        }
    }
}

/// Halfway between the threshold endpoints, patches should be spatially mixed.
#[test]
fn thresholds_vary_per_cell_and_channel() {
    let mut env = World::new().flat(ColumnPos(World::TEMPERATE), 0);
    env.snow.fill(1.35);
    env.ice.fill(30.);
    let mut outcomes = [0; 4];
    for i in 0..COLUMN_CELLS {
        let snow = env.snow_layers(i, 0.);
        assert!(snow <= 1);
        let index = 2 * usize::from(snow) + usize::from(env.frozen(i, 0.));
        *outcomes.get_mut(index).expect("two binary decisions") += 1;
    }
    assert!(outcomes.into_iter().all(|n| (180..340).contains(&n)));
}

/// Shovelling suppresses the old snow only, and an empty surface clears the offset.
#[test]
fn offset_decays_with_potential() {
    let env = World::new().flat(ColumnPos(World::POLAR), World::WINTER);
    // Only a reduction should schedule another save, and it must never renew the year.
    let mut offset = EnvOffset {
        snow: env.snow[0],
        ice: 0.,
        year: 2,
    };
    assert_eq!(env.snow_layers(0, offset.snow), 0);
    for (potential, expected, changed) in
        [(3., 3., true), (6., 3., false), (0., 0., true)]
    {
        assert_eq!(offset.decay(potential, 0.), changed);
        assert!((offset.snow - expected).abs() < f32::EPSILON);
        assert_eq!(offset.year, 2);
    }
    assert!(env.snow_layers(0, offset.snow) >= 6);
}

/// Full snow is an existing overlay. A roof takes the snow of the ground below,
/// while leaves keep it off without carrying any.
#[test]
fn support_moves_to_roofs_and_ends_at_leaves() {
    let world = World::new();
    let surface = world.surface(&[
        (0, 120, "base:granite"),
        (0, 159, "base:leaves-oak"),
        (0, 175, "base:slab-planks"),
        (1, 170, "base:planks"),
        (1, 171, "base:snow-layer-8"),
        (2, 175, "base:slab-planks"),
    ]);
    assert_eq!(surface.support[..3], [None, Some(170), None]);
}

/// Loose items and boletes neither support snow nor disappear under it.
#[test]
fn snow_skips_loose_item_cells() {
    let world = World::new();
    let surface = world.surface(&[
        (0, 159, "base:granite"),
        (0, 160, "base:loose-stones"),
        (1, 159, "base:granite"),
        (1, 160, "base:loose-sticks"),
        (2, 159, "base:granite"),
        (2, 160, "base:mushroom-bolete"),
    ]);
    assert_eq!(surface.support[..3], [Some(159); 3]);
    for code in [
        "base:loose-stones",
        "base:loose-sticks",
        "base:mushroom-bolete",
    ] {
        let id = world.registry.id(code).unwrap();
        assert!(!world.model.blocks.snow.contains(&id), "{code}");
        // Snow can now bury plants, but these box models must keep their cell.
        for depth in [1, 8] {
            assert_eq!(
                world.model.blocks.snow_cell(id.into(), depth),
                None,
                "{code}"
            );
        }
    }
}

/// Only exposed fresh water freezes, and breaking the ice cancels current potential.
#[test]
fn cold_fresh_lake_freezes_salt_never() {
    let world = World::new();
    let surface = world.surface(&[
        (0, 159, "base:water-fresh"),
        (1, 159, "base:water-salt"),
        (2, 159, "base:water-fresh"),
        (2, 160, "base:ice"),
        (3, 159, "base:water-fresh"),
        (3, 160, "base:planks"),
        // A bridge with an air gap leaves the top water cell exposed.
        (4, 159, "base:water-fresh"),
        (4, 169, "base:planks"),
    ]);
    assert_eq!(surface.lake[0], Some(159));
    assert_eq!(surface.support[0], None);
    let env = world.model.column(
        ColumnPos(World::COLD),
        &surface,
        GameTime {
            total_hours: World::WINTER.into(),
        },
    );
    assert!(env.frozen(0, 0.));
    assert_eq!(surface.support[4], Some(169));
    assert_eq!(surface.lake[4], Some(159));
    assert!(env.frozen(4, 0.));
    assert!(!env.frozen(0, env.ice[0]));
    assert!(
        (1..4)
            .all(|i| surface.lake.get(i) == Some(&None) && !env.frozen(i, 0.))
    );
    assert_eq!(env.snow[0].to_bits(), 0);
}

/// Existing seasonal ice must remain addressable when the lake thaws.
#[test]
fn summer_lake_open() {
    let world = World::new();
    let surface = world
        .surface(&[(0, 159, "base:water-fresh"), (1, 159, "base:lake-ice")]);
    let env = world.model.column(
        ColumnPos(World::COLD),
        &surface,
        GameTime {
            total_hours: World::SUMMER.into(),
        },
    );
    for i in 0..2 {
        assert_eq!(surface.lake.get(i), Some(&Some(159)));
        assert!(!env.frozen(i, 0.));
    }
}
