use std::{path::Path, sync::OnceLock, thread};

use glam::IVec2;
use voxelith_core::{
    BlockId, BlockRegistry, CHUNK_SIZE, COLUMN_CELLS, ChunkStorage, LocalIndex,
    WORLD_HEIGHT,
};
use voxelith_worldgen::{Generator, WorldGenConfig, WorldSeed};

struct Terrain(WorldGenConfig);

impl Terrain {
    /// Load real material IDs so chunk assertions survive registry reordering.
    fn load() -> Self {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let registry = BlockRegistry::load(root).expect("bundled registry");
        Self(WorldGenConfig::load(root, &registry).expect("bundled terrain"))
    }
}

struct Column([ChunkStorage; voxelith_core::CHUNK_LAYERS as usize]);

impl Column {
    /// Read by local horizontal coordinates and absolute elevation.
    fn at(&self, x: u8, y: i32, z: u8) -> BlockId {
        self.0
            .get((y / 32).cast_unsigned() as usize)
            .expect("valid layer")
            .get(LocalIndex::new(x, (y % 32).cast_unsigned() as u8, z))
    }
}

/// Compare every row with point sampling across independently selected regions.
#[test]
fn column_climate_matches_climate_at() {
    let seed = WorldSeed(7);
    let world = Generator::new(
        seed.0,
        voxelith_core::WorldBorder::DEFAULT,
        Terrain::load().0,
    );
    for i in 0..4 {
        let column = IVec2::from_array([0, 1].map(|axis| {
            (seed.hash(i, 0, 0, axis) % 1_800_000) as i32 - 900_000
        }));
        let data = world.column_climate(column);
        let side = voxelith_core::CHUNK_SIZE;
        let origin = column * side;
        for (i, (&temperature, &rainfall)) in data
            .temperature
            .iter()
            .zip(data.rainfall.iter())
            .enumerate()
        {
            let sample = world.climate_at(
                origin.x + i as i32 % side,
                origin.y + i as i32 / side,
            );
            assert_eq!(
                (temperature, rainfall),
                (sample.temperature, sample.rainfall)
            );
        }
    }
}

/// Independent caches and reversed generation order must give identical bytes.
#[test]
fn deterministic_columns() {
    let terrain = Terrain::load();
    let positions: Vec<_> = (0..16)
        .map(|i| {
            IVec2::from_array([0, 1].map(|axis| {
                (WorldSeed(7).hash(i, 0, 0, axis) % 1_800_000) as i32 - 900_000
            }))
        })
        .collect();
    thread::scope(|s| {
        let run = |reverse: bool| {
            let world = Generator::new(
                -123,
                voxelith_core::WorldBorder::DEFAULT,
                terrain.0.clone(),
            );
            let mut order = positions.clone();
            if reverse {
                order.reverse();
            }
            let mut result: Vec<_> =
                order.iter().map(|&p| world.generate_column(p)).collect();
            if reverse {
                result.reverse();
            }
            result
        };
        let a = s.spawn(move || run(false));
        let b = s.spawn(move || run(true));
        assert!(a.join().unwrap() == b.join().unwrap());
    });
}

/// Water must also fill any gaps below overhangs.
#[test]
fn below_sea_level_air_becomes_water() {
    let world = Generator::new(
        12,
        voxelith_core::WorldBorder::DEFAULT,
        Terrain::load().0,
    );
    for p in [IVec2::ZERO, IVec2::new(-17, 23), IVec2::splat(1234)] {
        let col = Column(world.generate_column(p));
        for y in 0..Generator::SEA_LEVEL {
            for x in 0..32 {
                for z in 0..32 {
                    assert_ne!(col.at(x, y, z), BlockId::AIR);
                }
            }
        }
    }
}

/// The public height counts solid ice but ignores liquids and air.
#[test]
fn surface_height_matches_generated_column() {
    let terrain = Terrain::load();
    let registry =
        BlockRegistry::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
    let fresh = registry.id("base:water-fresh").unwrap();
    let salt = registry.id("base:water-salt").unwrap();
    // Terrain height excludes vegetation even when a neighbour overhangs this column.
    let trees: Vec<_> = terrain.0.tree_blocks().collect();
    let world = Generator::new(
        19,
        voxelith_core::WorldBorder::DEFAULT,
        terrain.0.clone(),
    );
    for p in [IVec2::new(-1, -16), IVec2::splat(17), IVec2::new(1, -938)] {
        let col = Column(world.generate_column(p));
        for x in 0..32 {
            for z in 0..32 {
                let h = (0..WORLD_HEIGHT)
                    .rev()
                    .find(|&y| {
                        let id = col.at(x, y, z);
                        ![BlockId::AIR, fresh, salt].contains(&id)
                            && !trees
                                .iter()
                                .any(|&(log, leaves)| id == log || id == leaves)
                    })
                    .unwrap_or(0);
                assert_eq!(
                    world.surface_height(
                        p.x * 32 + i32::from(x),
                        p.y * 32 + i32::from(z)
                    ),
                    h
                );
            }
        }
    }
}

/// Clip partial columns at both walls and reject distant chunks before scaling.
#[test]
fn outside_border_is_air() {
    let world = Generator::new(0, 12, Terrain::load().0);
    for p in [IVec2::X, IVec2::splat(-2), IVec2::splat(i32::MAX)] {
        assert!(
            world
                .generate_column(p)
                .iter()
                .all(|c| *c == ChunkStorage::Uniform(BlockId::AIR))
        );
    }
    let col = Column(world.generate_column(IVec2::ZERO));
    assert_ne!(col.at(11, 0, 11), BlockId::AIR);
    assert_eq!(col.at(12, 0, 11), BlockId::AIR);
    assert_eq!(world.surface_height(12, 0), 0);
    let negative = Column(world.generate_column(IVec2::NEG_ONE));
    assert_ne!(negative.at(20, 0, 20), BlockId::AIR);
    assert_eq!(negative.at(19, 0, 20), BlockId::AIR);
    assert_eq!(world.surface_height(-13, 0), 0);
}

struct Survey {
    land: f64,
    plains: f64,
}

impl Survey {
    /// Share the expensive column builds between both four-seed coverage checks.
    fn samples() -> &'static [Self; 4] {
        static SAMPLES: OnceLock<[Survey; 4]> = OnceLock::new();
        SAMPLES.get_or_init(|| {
            let terrain = Terrain::load();
            thread::scope(|scope| {
                let runs = [1, 2, 3, 4].map(|seed| {
                    let config = terrain.0.clone();
                    scope.spawn(move || {
                        Self::measure(&Generator::new(
                            seed,
                            voxelith_core::WorldBorder::DEFAULT,
                            config,
                        ))
                    })
                });
                runs.map(|run| run.join().expect("coverage worker"))
            })
        })
    }

    /// Sample a complete 32-square column near the centre of each 128-square
    /// tile. Count all blocks above sea level, including land in coastal chunks.
    fn measure(world: &Generator) -> Self {
        let mut land = 0;
        let mut plains = 0;
        let axis = (-2048 + 64..2048).step_by(128);
        let sea = Generator::SEA_LEVEL;
        for z in axis.clone() {
            for x in axis.clone() {
                let (mut low, mut high) = (WORLD_HEIGHT, 0);
                for dz in 0..CHUNK_SIZE {
                    for dx in 0..CHUNK_SIZE {
                        let y = world.surface_height(x + dx, z + dz);
                        land += usize::from(y > sea);
                        low = low.min(y);
                        high = high.max(y);
                    }
                }
                // Require the entire footprint to be both low and flat. This
                // excludes high tablelands, beaches and partly submerged coasts.
                if low > sea && high <= sea + 12 && high - low <= 4 {
                    plains += 1;
                }
            }
        }
        Self {
            land: land as f64 / (axis.len().pow(2) * COLUMN_CELLS) as f64,
            plains: (plains * COLUMN_CELLS) as f64 / land as f64,
        }
    }
}

/// Regional variation should stay bounded around the shipped land cover.
#[test]
fn land_fraction_matches_land_cover() {
    let fractions = Survey::samples().each_ref().map(|s| s.land);
    eprintln!("Above-sea fractions for seeds 1..=4: {fractions:?}");
    assert!(
        fractions.iter().all(|v| (0.45..=0.70).contains(v)),
        "{fractions:?}"
    );
}

/// Low grasslands must be common for each seed, even excluding transitional slopes.
#[test]
fn plains_are_common_and_flat() {
    let fractions = Survey::samples().each_ref().map(|s| s.plains);
    eprintln!("Low flat fractions of land for seeds 1..=4: {fractions:?}");
    assert!(fractions.iter().all(|v| *v >= 0.25), "{fractions:?}");
}

/// Use actual terrain to check the feet, the ground material and the search grid.
#[test]
fn spawn_on_land_above_sea() {
    let terrain = Terrain::load();
    let registry =
        BlockRegistry::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
    let fresh = registry.id("base:water-fresh").unwrap();
    let salt = registry.id("base:water-salt").unwrap();
    let world = Generator::new(
        1,
        voxelith_core::WorldBorder::DEFAULT,
        terrain.0.clone(),
    );
    let feet = world.spawn_point();
    let p = feet.floor().as_ivec3();
    assert_eq!(feet, p.as_dvec3() + glam::DVec3::new(0.5, 0.0, 0.5));
    let at = IVec2::new(p.x, p.z);
    assert_eq!(at % 16, IVec2::ZERO);
    assert!(at.length_squared() <= 2048 * 2048);
    let y = world.surface_height(p.x, p.z);
    assert_eq!(p.y, y + 1);
    assert!(y > Generator::SEA_LEVEL);
    let column = Column(world.generate_column(at.div_euclid(IVec2::splat(32))));
    let ground =
        column.at(p.x.rem_euclid(32) as u8, y, p.z.rem_euclid(32) as u8);
    assert!(
        ![BlockId::AIR, fresh, salt, registry.id("base:ice").unwrap()]
            .contains(&ground)
    );
    assert!(!terrain.0.tree_blocks().any(|(_, leaves)| leaves == ground));
}

/// Cold and warm terrain caches must pick the same first viable candidate.
#[test]
fn spawn_is_deterministic() {
    let terrain = Terrain::load();
    let a = Generator::new(
        7,
        voxelith_core::WorldBorder::DEFAULT,
        terrain.0.clone(),
    );
    let b = Generator::new(7, voxelith_core::WorldBorder::DEFAULT, terrain.0);
    let first = a.spawn_point();
    assert_eq!(first, a.spawn_point());
    assert_eq!(first, b.spawn_point());
}
