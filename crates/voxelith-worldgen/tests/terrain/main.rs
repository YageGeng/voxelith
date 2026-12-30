//! Survey the terrain that the bundled pack generates.
mod clay;
mod coast;
mod dens;
mod reeds;
mod reefs;
mod salt;
mod spawn;
// Water plants are judged by the raw rules of the pack.
mod waters;
mod wild;

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, LazyLock, OnceLock},
    thread,
};

use glam::{IVec2, IVec3};
// Run seasonal checks against the water produced by the complete column pass.
use voxelith_climate::{CalendarConfig, ClimateClock, GameTime};
use voxelith_core::{
    BlockId, BlockRegistry, BlockSupport, CELL_COUNT, CHUNK_LAYERS, CHUNK_SIZE,
    COLUMN_CELLS, CellState, ChunkCells, ColumnPos, Content, Face, LocalIndex,
    SEA_LEVEL, WORLD_HEIGHT, WaterUse, WorldBorder,
};
use voxelith_worldgen::{
    ColumnSurface, EnvironmentModel, Generator, WorldGenConfig,
};

/// Keep the registry used to resolve IDs available for checking generated cells.
struct Terrain {
    registry: BlockRegistry,
    config: WorldGenConfig,
}

impl Terrain {
    /// Load real material IDs so chunk assertions survive registry reordering.
    fn load() -> Self {
        static CONFIG: LazyLock<WorldGenConfig> = LazyLock::new(|| {
            let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
            // Use the same validated palette as the server generator.
            WorldGenConfig::load(root, &Terrain::pack().blocks)
                .expect("bundled terrain")
        });
        Self {
            registry: Self::pack().blocks.clone(),
            config: CONFIG.clone(),
        }
    }

    /// Load the bundled pack once for all tests.
    fn pack() -> &'static Content {
        static PACK: LazyLock<Content> = LazyLock::new(|| {
            Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
                .expect("bundled pack")
        });
        &PACK
    }

    /// Spread numbered pieces of work over a few threads.
    fn survey<T: Send>(count: i32, work: impl Fn(i32) -> T + Sync) -> Vec<T> {
        const WORKERS: i32 = 8;
        thread::scope(|scope| {
            let runs: Vec<_> = (0..WORKERS)
                .map(|worker| {
                    let own = (worker..count).step_by(WORKERS as usize);
                    let work = &work;
                    scope.spawn(move || own.map(work).collect::<Vec<_>>())
                })
                .collect();
            runs.into_iter()
                .flat_map(|run| run.join().expect("survey worker"))
                .collect()
        })
    }

    /// Survey the places of a square grid around the origin.
    fn survey_grid<T: Send>(
        side: i32,
        work: impl Fn(IVec2) -> T + Sync,
    ) -> Vec<T> {
        Self::survey(side * side, |i| {
            work(IVec2::new(i % side, i / side) - IVec2::splat(side / 2))
        })
    }

    /// Check a real root and plants from the same column in the seed 0..8 survey.
    fn check_ecosystem(
        self,
        seed: i64,
        pos: IVec2,
        ground: &str,
        (tree, root_x, root_z): (&str, u8, u8),
        plants: &[&str],
    ) {
        let id =
            |name| self.registry.id(name).expect("bundled ecosystem block");
        let water = id("base:water-fresh");
        let log = id(tree);
        let logs: HashSet<_> =
            self.config.tree_blocks().map(|[log, ..]| log).collect();
        assert!(logs.contains(&log));
        let world =
            Generator::new(seed, WorldBorder::DEFAULT_RADIUS, self.config);
        let column = Column(world.generate_column(ColumnPos(pos)));
        // Neither tundra nor sand can host a tree. The same column must also
        // contain a real trunk on neighbouring grass at these two transitions.
        let root_bed = id(match ground {
            "base:soil-tundra" => "base:soil-poor-grass",
            "base:sand" => "base:soil-low-grass",
            _ => ground,
        });
        // Check a known root, not a branch, an aerial foot or a one-log jungle bush.
        let root = pos * CHUNK_SIZE + IVec2::new(root_x.into(), root_z.into());
        let y = world.surface_height(root.x, root.y);
        assert_eq!(column.at(root_x, y, root_z), root_bed, "bed at {root}");
        for dy in [1, 2] {
            assert_eq!(
                column.at(root_x, y + dy, root_z),
                log,
                "{tree} at {root}"
            );
        }
        let soil = id(ground);
        let mut counts: Vec<_> = plants.iter().map(|&name| (name, 0)).collect();
        let mut beds = 0;
        for i in 0..COLUMN_CELLS {
            let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
            let p = pos * CHUNK_SIZE + IVec2::new(x.into(), z.into());
            let y = world.surface_height(p.x, p.y);
            let at = |h| column.at(x, h, z);
            let bed = at(y);
            if bed != soil {
                continue;
            }
            beds += 1;
            if soil != root_bed {
                assert!(!logs.contains(&at(y + 1)), "tree on {ground} at {p}");
            }
            let mut top = y;
            while at(top + 1) == water {
                top += 1;
            }
            let block = at(top + 1);
            let def = self.registry.def(block).expect("generated block");
            if let Some((_, count)) =
                counts.iter_mut().find(|(code, _)| *code == def.code)
            {
                assert!(
                    self.registry.is_attached(
                        block,
                        at(top).into(),
                        Some(at(top + 2))
                    ),
                    "unattached at {p}"
                );
                if let Some(upper) = def.half(Face::Up) {
                    assert_eq!(at(top + 2), upper, "missing upper at {p}");
                }
                *count += 1;
            }
        }
        eprintln!(
            "seed {seed} {pos}: {beds} {ground}, {tree} root ({root_x},{},{root_z}), {counts:?}",
            y + 1
        );
        assert!(beds > 0, "no {ground} at {pos}");
        assert!(counts.iter().all(|(_, n)| *n > 0), "{counts:?} at {pos}");
    }
}

/// Confirm the cold edge gives way to treeless tundra below the spruce stand.
#[test]
fn ecosystem_tundra() {
    Terrain::load().check_ecosystem(
        0,
        IVec2::new(306, -310),
        "base:soil-tundra",
        ("base:log-spruce", 0, 21),
        &["base:shrub-dwarf", "base:cottongrass", "base:lichen"],
    );
}

/// A cold spruce stand must offer edible berries as well as both sizes of fern.
#[test]
fn ecosystem_taiga() {
    Terrain::load().check_ecosystem(
        0,
        IVec2::new(-202, -304),
        "base:podzol",
        ("base:log-spruce", 27, 12),
        &["base:fern", "base:fern-large-lower"],
    );
    // Keep the dense stand above and also check a nearby forest edge for both foods.
    Terrain::load().check_ecosystem(
        0,
        IVec2::new(-202, -305),
        "base:podzol",
        ("base:log-spruce", 28, 27),
        &["base:berry-bush-blueberry", "base:mushroom-bolete"],
    );
}

/// A cool, dry grassland can still sustain a sparse pine.
#[test]
fn ecosystem_steppe() {
    Terrain::load().check_ecosystem(
        2,
        IVec2::new(-247, 0),
        "base:soil-low-grass",
        ("base:log-pine", 11, 25),
        &["base:bunchgrass", "base:sagebrush"],
    );
}

/// Check a desert margin where acacia stops exactly at the exposed sand.
#[test]
fn ecosystem_desert() {
    Terrain::load().check_ecosystem(
        2,
        IVec2::new(-212, 547),
        "base:sand",
        ("base:log-acacia", 1, 16),
        &["base:cactus", "base:dead-bush"],
    );
}

/// Short grass and paired savanna blades coexist around an umbrella tree.
#[test]
fn ecosystem_savanna() {
    Terrain::load().check_ecosystem(
        0,
        IVec2::new(-329, 354),
        "base:soil-medium-grass",
        ("base:log-acacia", 23, 3),
        &["base:grass-savanna-lower", "base:grass-short"],
    );
}

/// Find an orchid patch on fertile soil in a stand with giant trees.
#[test]
fn ecosystem_rainforest() {
    Terrain::load().check_ecosystem(
        0,
        IVec2::new(-310, 354),
        "base:soil-high-grass",
        ("base:log-jungle", 12, 8),
        &[
            "base:grass-tall",
            "base:fern-large-lower",
            "base:flower-orchid",
        ],
    );
}

/// Only dwarf spruce grows from peat within the bog.
#[test]
fn ecosystem_bog() {
    Terrain::load().check_ecosystem(
        0,
        IVec2::new(-334, -429),
        "base:peat",
        ("base:log-spruce", 2, 0),
        &["base:cottongrass", "base:shrub-dwarf"],
    );
}

/// Mud banks carry reeds and cattails beside the floating pads.
#[test]
fn ecosystem_willow_marsh() {
    Terrain::load().check_ecosystem(
        1,
        IVec2::new(-40, 99),
        "base:mud",
        ("base:log-willow", 16, 2),
        &["base:reed-lower", "base:cattail-lower", "base:lily-pad"],
    );
}

/// A tropical pool must retain both rooted mangroves and exposed fresh water.
#[test]
fn ecosystem_mangrove() {
    Terrain::load().check_ecosystem(
        0,
        IVec2::new(-307, 345),
        "base:mud",
        ("base:log-mangrove", 24, 21),
        &["base:lily-pad"],
    );
}

struct Column([ChunkCells; CHUNK_LAYERS as usize]);

impl Column {
    /// Read by local horizontal coordinates and absolute elevation.
    fn at(&self, x: u8, y: i32, z: u8) -> BlockId {
        self.cell(x, y, z).block
    }

    /// Read the same place together with whatever stands in its water.
    fn cell(&self, x: u8, y: i32, z: u8) -> CellState {
        self.0
            .get((y / 32).cast_unsigned() as usize)
            .expect("valid layer")
            .cell(LocalIndex::new(x, (y % 32).cast_unsigned() as u8, z))
    }
}

/// A plant on land or in water between its vertical neighbours.
struct Rooted {
    below: CellState,
    id: BlockId,
    above: BlockId,
}

/// Keep both vertical neighbours of each plant, even across chunk seams.
struct PlantSurvey {
    registry: BlockRegistry,
    cells: HashMap<IVec3, Rooted>,
}

impl PlantSurvey {
    const SIDE: i32 = 8;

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
                def.shape.is_plant()
            };
            let mut plants = HashMap::new();
            for cz in 0..Self::SIDE {
                for cx in 0..Self::SIDE {
                    let column = Column(world.generate_column(ColumnPos(
                        origin + IVec2::new(cx, cz),
                    )));
                    for (layer, chunk) in column.0.iter().enumerate() {
                        let mut palette = chunk.storage.palette().iter();
                        if chunk.inner.is_empty()
                            && !palette.any(|&id| plant(id))
                        {
                            continue;
                        }
                        for index in (0..CELL_COUNT as u16).map(LocalIndex) {
                            let id = chunk.cell(index).occupant();
                            if !plant(id) {
                                continue;
                            }
                            let (x, dy, z) = index.xyz();
                            let y = layer as i32 * CHUNK_SIZE + i32::from(dy);
                            let p = IVec3::new(
                                cx * CHUNK_SIZE + i32::from(x),
                                y,
                                cz * CHUNK_SIZE + i32::from(z),
                            );
                            let [below, above] = [y - 1, y + 1].map(|h| {
                                if (0..WORLD_HEIGHT).contains(&h) {
                                    column.cell(x, h, z)
                                } else {
                                    BlockId::AIR.into()
                                }
                            });
                            let plant = Rooted {
                                below,
                                id,
                                above: above.block,
                            };
                            plants.insert(p, plant);
                        }
                    }
                }
            }
            Self {
                registry,
                cells: plants,
            }
        })
    }
}

/// A plant cannot replace earlier decoration or float above an invalid substrate.
#[test]
fn vegetation_only_on_ground_blocks() {
    let survey = PlantSurvey::sample();
    // Identify base soils independently of the configured ground whitelist.
    let soils = [
        "base:soil-poor-grass",
        "base:soil-low-grass",
        "base:soil-medium-grass",
        "base:soil-high-grass",
        // Cold forests and high mountains have a floor of their own.
        "base:podzol",
        "base:soil-tundra",
    ]
    .map(|code| survey.registry.id(code).unwrap());
    assert!(!survey.cells.is_empty());
    for (pos, &Rooted { below, id, .. }) in &survey.cells {
        let def = survey.registry.def(id).unwrap();
        let holds = |id| below.blocks().any(|block| block == id);
        if let Some(lower) = def.half(Face::Down) {
            assert!(holds(lower), "{pos}");
        } else if let Some(BlockSupport::BelowAny(beds)) = &def.support {
            assert!(beds.iter().any(|&id| holds(id)), "{} at {pos}", def.code);
        } else if def.water == WaterUse::Holds {
            // Reeds take any firm shore or lakebed.
            let bed = survey.registry.def(below.block).unwrap();
            assert!(bed.solid, "{} at {pos}", def.code);
        } else if def.replaceable {
            // Bushes and mushrooms follow rules of their own.
            assert!(soils.contains(&below.block), "{} at {pos}", def.code);
        }
    }
}

/// Both directions of every generated pair must agree with the registry.
#[test]
fn two_block_plants_are_paired() {
    let survey = PlantSurvey::sample();
    let mut count = 0;
    for (pos, &Rooted { below, id, above }) in &survey.cells {
        let def = survey.registry.def(id).unwrap();
        if let Some(upper) = def.half(Face::Up) {
            assert_eq!(above, upper, "{} at {pos}", def.code);
            count += 1;
        }
        if let Some(lower) = def.half(Face::Down) {
            assert_eq!(below.occupant(), lower, "{} at {pos}", def.code);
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
    for (&p, &Rooted { id, .. }) in &survey.cells {
        // Exclude only the outer ring, keeping real neighbours across column edges.
        if !interior.contains(&p.x)
            || !interior.contains(&p.z)
            || survey.registry.def(id).unwrap().half(Face::Down).is_some()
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
                        .is_some_and(|plant| plant.id == flower)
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

/// Neighbouring cells can change material on a three-way blend without a majority.
#[test]
fn dominant_landform_reaches_each_surface() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/config/fixtures/valid");
    let registry = Content::load(&root).unwrap().blocks;
    let config = WorldGenConfig::load(&root, &registry).unwrap();
    let world = Generator::new(1, WorldBorder::DEFAULT_RADIUS, config);
    let column = Column(world.generate_column(ColumnPos::new(7, -16)));
    // At z=-512 both cells have the same climate and height. Lakeland beats
    // mountains 36.73% to 35.71% at x=248, then loses 36.22% to 36.61%.
    for (x, material) in [(248, "base:mud"), (249, "base:soil-low-grass")] {
        let y = world.surface_height(x, -512);
        let local_x = x.rem_euclid(CHUNK_SIZE) as u8;
        assert_eq!(column.at(local_x, y, 0), registry.id(material).unwrap());
    }
}

/// Check every water face, including both layers of deep pools and the outer seams.
#[test]
fn pools_never_spill_across_column_seams() {
    let Terrain { registry, config } = Terrain::load();
    let water = registry.id("base:water-fresh").unwrap();
    let mud = registry.id("base:mud").unwrap();
    let peat = registry.id("base:peat").unwrap();
    let world = Generator::new(2, WorldBorder::DEFAULT_RADIUS, config);
    // Keep a one-column margin around the natural wetland, so even the
    // perimeter is checked against independently generated neighbours.
    let origin = IVec2::new(25, 17);
    let mut columns = HashMap::new();
    let mut climate = HashMap::new();
    for z in -1..=8 {
        for x in -1..=8 {
            let p = origin + IVec2::new(x, z);
            columns.insert(p, Column(world.generate_column(ColumnPos(p))));
            climate.insert(p, world.column_climate(ColumnPos(p)));
        }
    }
    let size = IVec2::splat(CHUNK_SIZE);
    let at = |p: IVec2, y| {
        let local = p.rem_euclid(size).as_u8vec2();
        columns[&p.div_euclid(size)].at(local.x, y, local.y)
    };
    let mut wet = HashSet::new();
    let mut seams = 0;
    let mut depths = [0, 0];
    let directions = [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y];
    for z in 0..8 * CHUNK_SIZE {
        for x in 0..8 * CHUNK_SIZE {
            let p = origin * CHUNK_SIZE + IVec2::new(x, z);
            let Some(top) = (SEA_LEVEL..=SEA_LEVEL + 2)
                .rev()
                .find(|&y| at(p, y) == water)
            else {
                continue;
            };
            // Walls stand in the shallowest of these waters.
            if world.is_built(p) {
                continue;
            }
            let column = p.div_euclid(size);
            wet.insert(column);
            let depth = 1 + i32::from(at(p, top - 1) == water);
            depths[usize::from(depth == 2)] += 1;
            // This wetland crosses the 5 °C boundary. Layers used the
            // original height, before water replaced the top one or two cells.
            let local = p.rem_euclid(size).as_u8vec2();
            let i = LocalIndex::column_index(local.x, local.y);
            let temperature =
                ClimateClock::mean_at(climate[&column].temperature[i], top);
            let bed = if temperature <= 5. { peat } else { mud };
            assert_eq!(at(p, top - depth), bed, "pool bed at {p}");
            assert_eq!(world.surface_height(p.x, p.y), top - depth, "{p}");
            for d in directions {
                let near = p + d;
                for y in top - depth + 1..=top {
                    let block = at(near, y);
                    assert!(
                        block == water || registry.def(block).unwrap().solid,
                        "pool {p} spills into {near} at y={y}"
                    );
                    seams += usize::from(column != near.div_euclid(size));
                }
            }
        }
    }
    // Count a connected component rather than unrelated wet spots in the square.
    let mut pending = vec![origin + IVec2::splat(4)];
    let mut connected = 0;
    while let Some(column) = pending.pop() {
        if wet.remove(&column) {
            connected += 1;
            pending.extend(directions.map(|d| column + d));
        }
    }
    eprintln!(
        "Connected wet columns: {connected}, seam faces: {seams}, depths: {depths:?}"
    );
    assert!(connected >= 50 && seams > 0 && depths.iter().all(|&n| n > 0));
}

/// Actual bog pools must register as exposed lakes and freeze with seasonal ice.
#[test]
fn pools_are_fresh_water_and_freeze() {
    let Terrain { registry, config } = Terrain::load();
    let world =
        Arc::new(Generator::new(1, WorldBorder::DEFAULT_RADIUS, config));
    let model = EnvironmentModel::new(
        Arc::clone(&world),
        &registry,
        CalendarConfig::default(),
    )
    .unwrap();
    let pos = IVec2::new(26, -331);
    let column = Column(world.generate_column(ColumnPos(pos)));
    let storages = column.0.each_ref().map(|chunk| chunk.storage.as_ref());
    let surface = ColumnSurface::from_column(&storages, &model.blocks);
    // January and July noon exercise the same seasonal overlay as natural lakes.
    let [winter, summer] = [2700., 3996.].map(|total_hours| {
        model.column(ColumnPos(pos), &surface, GameTime { total_hours })
    });
    assert_eq!(model.blocks.ice, registry.id("base:lake-ice").unwrap());
    let fresh = registry.id("base:water-fresh").unwrap();
    let peat = registry.id("base:peat").unwrap();
    let mut seasonal = 0;
    for (i, &lake) in surface.lake.iter().enumerate() {
        let Some(y) = lake.filter(|&y| y >= SEA_LEVEL) else {
            continue;
        };
        let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
        assert_eq!(column.at(x, y, z), fresh);
        let bed = y - 1 - i32::from(column.at(x, y - 1, z) == fresh);
        assert_eq!(column.at(x, bed, z), peat);
        seasonal += usize::from(winter.frozen(i, 0.) && !summer.frozen(i, 0.));
    }
    assert!(seasonal > 0, "no generated pool froze and thawed");
}

/// A thick glacier can cover dry bogs, but a carved pool must expose the peat below.
#[test]
fn pools_keep_peat_below_glacier_cover() {
    let Terrain { registry, config } = Terrain::load();
    let world = Generator::new(2, WorldBorder::DEFAULT_RADIUS, config);
    let pos = IVec2::new(1123, -1026);
    let ice = registry.id("base:ice").unwrap();
    let peat = registry.id("base:peat").unwrap();
    let fresh = registry.id("base:water-fresh").unwrap();
    // Prepare the height cache first, as a neighbouring canopy search would.
    let origin = pos * CHUNK_SIZE;
    world.surface_height(origin.x, origin.y);
    let column = Column(world.generate_column(ColumnPos(pos)));
    let (mut dry, mut pools) = (0, 0);
    for i in 0..COLUMN_CELLS {
        let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
        let y = world
            .surface_height(origin.x + i32::from(x), origin.y + i32::from(z));
        if column.at(x, y + 1, z) == fresh {
            assert_eq!(column.at(x, y, z), peat, "bed at {x} {y} {z}");
            pools += 1;
        } else if column.at(x, y, z) == ice {
            dry += 1;
        }
    }
    assert!(dry > 0 && pools > 0, "{dry} glacier sites, {pools} pools");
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
        // Seed -123 spawns on land in the first of these columns and has a
        // planted lake in the second. Distant samples can be ocean.
        .chain([IVec2::X, IVec2::new(-10, 35)])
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
            let mut result: Vec<_> = order
                .iter()
                .map(|&p| world.generate_column(ColumnPos(p)))
                .collect();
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
                .flat_map(|cells| cells.storage.palette())
                .any(|&id| terrain.registry.def(id).unwrap().shape.is_plant()),
            "no plants in the compared columns"
        );
        assert!(columns.iter().flatten().any(|c| !c.inner.is_empty()));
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
        let col = Column(world.generate_column(ColumnPos(p)));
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
    let trees: HashSet<_> = terrain.config.tree_blocks().flatten().collect();
    let world = Generator::new(
        19,
        voxelith_core::WorldBorder::DEFAULT_RADIUS,
        terrain.config,
    );
    for p in [IVec2::new(-2, -16), IVec2::splat(17), IVec2::new(1, -938)] {
        let col = Column(world.generate_column(ColumnPos(p)));
        for x in 0..32 {
            for z in 0..32 {
                let h = (0..WORLD_HEIGHT)
                    .rev()
                    .find(|&y| {
                        let id = col.at(x, y, z);
                        registry.def(id).is_some_and(|block| block.solid)
                            && !trees.contains(&id)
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
                .generate_column(ColumnPos(p))
                .iter()
                .all(|c| c.storage.palette() == [BlockId::AIR])
        );
    }
    let col = Column(world.generate_column(ColumnPos::default()));
    assert_ne!(col.at(11, 0, 11), BlockId::AIR);
    assert_eq!(col.at(12, 0, 11), BlockId::AIR);
    assert_eq!(world.surface_height(12, 0), 0);
    let negative = Column(world.generate_column(ColumnPos(IVec2::NEG_ONE)));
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
    let column = Column(
        world.generate_column(ColumnPos(at.div_euclid(IVec2::splat(32)))),
    );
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
            .any(|[.., leaves]| leaves == ground)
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
