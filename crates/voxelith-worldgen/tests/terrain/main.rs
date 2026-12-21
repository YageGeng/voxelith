use std::{collections::HashMap, path::Path, sync::OnceLock, thread};

use glam::{IVec2, IVec3};
use voxelith_core::{
    BlockId, BlockRegistry, CHUNK_SIZE, COLUMN_CELLS, ChunkStorage, Content,
    LocalIndex, WORLD_HEIGHT, WorldBorder,
};
use voxelith_worldgen::{Generator, WorldGenConfig};

/// Keep the registry used to resolve IDs available for checking generated cells.
struct Terrain {
    registry: BlockRegistry,
    config: WorldGenConfig,
}

impl Terrain {
    /// Load real material IDs so chunk assertions survive registry reordering.
    fn load() -> Self {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        // Use the same validated palette as the server generator.
        let registry = Content::load(root).expect("bundled registry").blocks;
        let config =
            WorldGenConfig::load(root, &registry).expect("bundled terrain");
        Self { registry, config }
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

/// Keep both vertical neighbours of each cross, even across chunk seams.
struct PlantSurvey {
    registry: BlockRegistry,
    cells: HashMap<IVec3, [BlockId; 3]>,
}

impl PlantSurvey {
    const SIDE: i32 = 6;

    /// Inspect all layers of a contiguous square around the first land spawn.
    fn sample() -> &'static Self {
        static SAMPLE: OnceLock<PlantSurvey> = OnceLock::new();
        SAMPLE.get_or_init(|| {
            let Terrain { registry, config } = Terrain::load();
            let world = Generator::new(1, WorldBorder::DEFAULT_RADIUS, config);
            let spawn = world.spawn_point().floor().as_ivec3();
            let origin = IVec2::new(spawn.x, spawn.z)
                .div_euclid(IVec2::splat(CHUNK_SIZE))
                - IVec2::splat(Self::SIDE / 2);
            let plant = |id| {
                let def = registry.def(id).expect("generated block");
                def.shape.is_cross()
            };
            let mut cells = HashMap::new();
            for cz in 0..Self::SIDE {
                for cx in 0..Self::SIDE {
                    let column = Column(
                        world.generate_column(origin + IVec2::new(cx, cz)),
                    );
                    for (layer, chunk) in column.0.iter().enumerate() {
                        if !chunk.palette().iter().copied().any(plant) {
                            continue;
                        }
                        for (i, &id) in chunk.to_cells().iter().enumerate() {
                            if !plant(id) {
                                continue;
                            }
                            let (x, dy, z) = LocalIndex(i as u16).xyz();
                            let y = layer as i32 * CHUNK_SIZE + i32::from(dy);
                            let p = IVec3::new(
                                cx * CHUNK_SIZE + i32::from(x),
                                y,
                                cz * CHUNK_SIZE + i32::from(z),
                            );
                            let neighbours = [y - 1, y, y + 1].map(|h| {
                                if (0..WORLD_HEIGHT).contains(&h) {
                                    column.at(x, h, z)
                                } else {
                                    BlockId::AIR
                                }
                            });
                            cells.insert(p, neighbours);
                        }
                    }
                }
            }
            Self { registry, cells }
        })
    }
}

/// A plant cannot replace earlier decoration or float above an invalid substrate.
#[test]
fn vegetation_only_on_ground_blocks() {
    let survey = PlantSurvey::sample();
    // Identify base soils independently of the configured ground whitelist.
    let soils = [
        "base:soil-low-grass",
        "base:soil-medium-grass",
        "base:soil-high-grass",
    ]
    .map(|code| survey.registry.id(code).unwrap());
    assert!(!survey.cells.is_empty());
    for (pos, &[below, id, _]) in &survey.cells {
        let def = survey.registry.def(id).unwrap();
        if let Some(lower) = def.lower {
            assert_eq!(below, lower, "{pos}");
        } else {
            assert!(soils.contains(&below), "{} at {pos}", def.code);
        }
    }
}

/// Both directions of every generated pair must agree with the registry.
#[test]
fn two_block_plants_are_paired() {
    let survey = PlantSurvey::sample();
    let mut count = 0;
    for (pos, &[below, id, above]) in &survey.cells {
        let def = survey.registry.def(id).unwrap();
        if let Some(upper) = def.upper {
            assert_eq!(above, upper, "{} at {pos}", def.code);
            count += 1;
        }
        if let Some(lower) = def.lower {
            assert_eq!(below, lower, "{} at {pos}", def.code);
        }
    }
    assert!(count > 0, "no two-block plants sampled");
}

/// Dandelions should have same-height cardinal neighbours far more often than chance.
#[test]
fn flowers_grow_in_patches() {
    let survey = PlantSurvey::sample();
    let flower = survey.registry.id("base:flower-dandelion").unwrap();
    let (mut neighbours, mut flowers, mut vegetated) = (0, 0, 0);
    let interior = 1..PlantSurvey::SIDE * CHUNK_SIZE - 1;
    for (&p, &[_, id, _]) in &survey.cells {
        // Exclude only the outer ring, keeping real neighbours across column edges.
        if !interior.contains(&p.x)
            || !interior.contains(&p.z)
            || survey.registry.def(id).unwrap().lower.is_some()
        {
            continue;
        }
        vegetated += 1;
        if id == flower {
            flowers += 1;
            if [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z].iter().any(
                |d| {
                    survey
                        .cells
                        .get(&(p + *d))
                        .is_some_and(|cell| cell[1] == flower)
                },
            ) {
                neighbours += 1;
            }
        }
    }
    assert!(flowers >= 100, "only {flowers} dandelions");
    let ratio = f64::from(neighbours) / f64::from(flowers);
    let share = f64::from(flowers) / f64::from(vegetated);
    eprintln!(
        "Dandelion neighbours: {neighbours}/{flowers} = {ratio:.6}, share: {flowers}/{vegetated} = {share:.6}"
    );
    assert!(ratio >= 3.0 * share, "{ratio} vs. {share}");
}

/// Independent caches and reversed generation order must give identical bytes.
#[test]
fn deterministic_columns() {
    let terrain = Terrain::load();
    // Draw independent test coordinates without exposing internal seed channels.
    let mut random = voxelith_core::SplitMix64(7);
    let positions: Vec<_> = (0..16)
        .map(|_| {
            IVec2::from_array(
                [0, 1].map(|_| (random.draw() % 1_800_000) as i32 - 900_000),
            )
        })
        // Seed -123 spawns on land in this column. Distant samples can be ocean.
        .chain([IVec2::X])
        .collect();
    thread::scope(|s| {
        let run = |reverse: bool| {
            let world = Generator::new(
                -123,
                voxelith_core::WorldBorder::DEFAULT_RADIUS,
                terrain.config.clone(),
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
        let columns = a.join().unwrap();
        assert!(columns == b.join().unwrap());
        // Ensure the order comparison exercises the final vegetation pass.
        assert!(
            columns
                .iter()
                .flatten()
                .flat_map(ChunkStorage::palette)
                .any(|&id| terrain.registry.def(id).unwrap().shape.is_cross()),
            "no plants in the compared columns"
        );
    });
}

/// Water must also fill any gaps below overhangs.
#[test]
fn below_sea_level_air_becomes_water() {
    let world = Generator::new(
        12,
        voxelith_core::WorldBorder::DEFAULT_RADIUS,
        Terrain::load().config,
    );
    for p in [IVec2::ZERO, IVec2::new(-17, 23), IVec2::splat(1234)] {
        let col = Column(world.generate_column(p));
        for y in 0..voxelith_core::SEA_LEVEL {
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
    let registry = &terrain.registry;
    // Non-solid forage and loose items never contribute to the terrain height.
    let trees: Vec<_> = terrain.config.tree_blocks().collect();
    let world = Generator::new(
        19,
        voxelith_core::WorldBorder::DEFAULT_RADIUS,
        terrain.config,
    );
    for p in [IVec2::new(-1, -16), IVec2::splat(17), IVec2::new(1, -938)] {
        let col = Column(world.generate_column(p));
        for x in 0..32 {
            for z in 0..32 {
                let h = (0..WORLD_HEIGHT)
                    .rev()
                    .find(|&y| {
                        let id = col.at(x, y, z);
                        registry.def(id).is_some_and(|block| block.solid)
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
    let world = Generator::new(0, 12, Terrain::load().config);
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
                    let config = terrain.config.clone();
                    scope.spawn(move || {
                        Self::measure(&Generator::new(
                            seed,
                            voxelith_core::WorldBorder::DEFAULT_RADIUS,
                            config,
                        ))
                    })
                });
                runs.map(|run| run.join().expect("coverage worker"))
            })
        })
    }

    /// Sample a complete 32-square column near the centre of each 1024-square
    /// tile. Count all blocks above sea level, including land in coastal chunks.
    fn measure(world: &Generator) -> Self {
        let mut land = 0;
        let mut plains = 0;
        // Cover eight continent wavelengths so a single coastal basin cannot dominate.
        let axis = (-16384 + 512..16384).step_by(1024);
        let sea = voxelith_core::SEA_LEVEL;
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
    let registry = &terrain.registry;
    let fresh = registry.id("base:water-fresh").unwrap();
    let salt = registry.id("base:water-salt").unwrap();
    let world = Generator::new(
        1,
        voxelith_core::WorldBorder::DEFAULT_RADIUS,
        terrain.config.clone(),
    );
    let feet = world.spawn_point();
    let p = feet.floor().as_ivec3();
    assert_eq!(feet, p.as_dvec3() + glam::DVec3::new(0.5, 0.0, 0.5));
    let at = IVec2::new(p.x, p.z);
    assert_eq!(at % 16, IVec2::ZERO);
    assert!(at.length_squared() <= 2048 * 2048);
    let y = world.surface_height(p.x, p.z);
    assert_eq!(p.y, y + 1);
    assert!(y > voxelith_core::SEA_LEVEL);
    let column = Column(world.generate_column(at.div_euclid(IVec2::splat(32))));
    let ground =
        column.at(p.x.rem_euclid(32) as u8, y, p.z.rem_euclid(32) as u8);
    assert!(
        ![BlockId::AIR, fresh, salt, registry.id("base:ice").unwrap()]
            .contains(&ground)
    );
    assert!(
        !terrain
            .config
            .tree_blocks()
            .any(|(_, leaves)| leaves == ground)
    );
}

/// Cold and warm terrain caches must pick the same first viable candidate.
#[test]
fn spawn_is_deterministic() {
    let terrain = Terrain::load();
    let a = Generator::new(
        7,
        voxelith_core::WorldBorder::DEFAULT_RADIUS,
        terrain.config.clone(),
    );
    let b = Generator::new(
        7,
        voxelith_core::WorldBorder::DEFAULT_RADIUS,
        terrain.config,
    );
    let first = a.spawn_point();
    assert_eq!(first, a.spawn_point());
    assert_eq!(first, b.spawn_point());
}
