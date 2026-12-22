use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, OnceLock},
    thread,
};

use glam::{IVec2, IVec3};
// Run seasonal checks against the water produced by the complete column pass.
use voxelith_climate::{CalendarConfig, ClimateClock, GameTime};
use voxelith_core::{
    BlockId, BlockRegistry, CHUNK_SIZE, COLUMN_CELLS, ChunkStorage, Content,
    LocalIndex, SEA_LEVEL, WORLD_HEIGHT, WorldBorder,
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
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        // Use the same validated palette as the server generator.
        let registry = Content::load(root).expect("bundled registry").blocks;
        let config =
            WorldGenConfig::load(root, &registry).expect("bundled terrain");
        Self { registry, config }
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
            self.config.tree_blocks().map(|(log, _)| log).collect();
        assert!(logs.contains(&log));
        let world =
            Generator::new(seed, WorldBorder::DEFAULT_RADIUS, self.config);
        let column = Column(world.generate_column(pos));
        // Neither tundra nor sand can host a tree. The same column must also
        // contain a real trunk on neighbouring grass at these two transitions.
        let treeless = matches!(ground, "base:soil-tundra" | "base:sand");
        let root_bed = id(if treeless {
            "base:soil-low-grass"
        } else {
            ground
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
            if treeless {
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
                if let Some(upper) = def.upper {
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
        IVec2::new(305, -304),
        "base:soil-tundra",
        ("base:log-spruce", 0, 5),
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
        ("base:log-spruce", 2, 30),
        &["base:fern", "base:fern-large-lower"],
    );
    // Keep the dense stand above and also check a nearby forest edge for both foods.
    Terrain::load().check_ecosystem(
        0,
        IVec2::new(-200, -303),
        "base:podzol",
        ("base:log-spruce", 18, 4),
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
        ("base:log-pine", 22, 10),
        &["base:bunchgrass", "base:sagebrush"],
    );
}

/// Check a desert margin where acacia stops exactly at the exposed sand.
#[test]
fn ecosystem_desert() {
    Terrain::load().check_ecosystem(
        2,
        IVec2::new(-211, 545),
        "base:sand",
        ("base:log-acacia", 6, 1),
        &["base:cactus", "base:dead-bush"],
    );
}

/// Short grass and paired savanna blades coexist around an umbrella tree.
#[test]
fn ecosystem_savanna() {
    Terrain::load().check_ecosystem(
        0,
        IVec2::new(-328, 354),
        "base:soil-medium-grass",
        ("base:log-acacia", 26, 0),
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
        ("base:log-jungle", 22, 26),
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
        IVec2::new(-334, -428),
        "base:peat",
        ("base:log-spruce", 5, 20),
        &["base:cottongrass", "base:shrub-dwarf"],
    );
}

/// Mud banks carry reeds and cattails beside the floating pads.
#[test]
fn ecosystem_willow_marsh() {
    Terrain::load().check_ecosystem(
        1,
        IVec2::new(-40, 100),
        "base:mud",
        ("base:log-willow", 19, 28),
        &["base:reed-lower", "base:cattail-lower", "base:lily-pad"],
    );
}

/// A tropical pool must retain both rooted mangroves and exposed fresh water.
#[test]
fn ecosystem_mangrove() {
    Terrain::load().check_ecosystem(
        0,
        IVec2::new(-61, 422),
        "base:mud",
        ("base:log-mangrove", 10, 25),
        &["base:lily-pad"],
    );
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

/// Neighbouring cells can change material on a three-way blend without a majority.
#[test]
fn dominant_landform_reaches_each_surface() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/config/fixtures/valid");
    let registry = Content::load(&root).unwrap().blocks;
    let config = WorldGenConfig::load(&root, &registry).unwrap();
    let world = Generator::new(1, WorldBorder::DEFAULT_RADIUS, config);
    let column = Column(world.generate_column(IVec2::new(7, -16)));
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
            columns.insert(p, Column(world.generate_column(p)));
            climate.insert(p, world.column_climate(p));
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
    let column = Column(world.generate_column(pos));
    let surface =
        ColumnSurface::from_column(&column.0.each_ref(), &model.blocks);
    // January and July noon exercise the same seasonal overlay as natural lakes.
    let [winter, summer] = [2700., 3996.].map(|total_hours| {
        model.column(pos, &surface, GameTime { total_hours })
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
    let column = Column(world.generate_column(pos));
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

/// Match each split tree to an uncut copy, including overhangs beyond the old search radius.
#[test]
fn all_tree_shapes_match_across_column_border() {
    use serde_json::{Value, json};
    use std::fs;

    let Terrain { registry, .. } = Terrain::load();
    let root = std::env::temp_dir()
        .join(format!("voxelith-tree-border-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let dir = root.join("base/worldgen");
    fs::create_dir_all(&dir).unwrap();
    let base = Path::new(BlockRegistry::BUNDLED_CONTENT).join("base/worldgen");
    for name in ["rockstrata.json", "vegetation.json"] {
        fs::copy(base.join(name), dir.join(name)).unwrap();
    }
    // Isolate a single flat bed. Rooted trees sit in two cells of fresh water.
    let read = |file: &str| -> Value {
        serde_json::from_slice(&fs::read(base.join(file)).unwrap()).unwrap()
    };
    let mut layers = read("blocklayers.json");
    layers["layers"] =
        json!([{"name":"soil","block":"base:soil-low","thickness":1}]);
    layers["lakebed"] = json!("base:mud");
    fs::write(dir.join("blocklayers.json"), layers.to_string()).unwrap();
    let mut flat = read("landforms.json")["landforms"][0].clone();
    flat["thresholds"] = json!([1, 1, 1, 1, 1, 1, 1, 1]);
    let [log, leaf, vine] =
        ["base:log-jungle", "base:leaves-jungle", "base:vine"]
            .map(|name| registry.id(name).unwrap());

    for (shape, radius, height) in [
        (json!("round"), 3, 6),
        (json!("cone"), 3, 9),
        (json!({"umbrella":{"bend":[2,2]}}), 4, 7),
        (json!({"weeping":{"strands":[3,3]}}), 3, 7),
        (
            json!({"giant":{"vines":{"block":"base:vine","chance":1,"length":[4,4]}}}),
            5,
            18,
        ),
        (json!({"rooted":{"roots":[4,4]}}), 1, 7),
        (json!("bush"), 2, 1),
    ] {
        let wet = shape.get("rooted").is_some();
        let y = if wet {
            voxelith_core::SEA_LEVEL - 3
        } else {
            168
        };
        let level = f64::from(y) / f64::from(WORLD_HEIGHT);
        flat["y_keys"] =
            json!([[0, 1], [level, 1], [level + 0.001, 0], [1, 0]]);
        let forms = json!({"land_cover":1,"landforms":[flat]});
        fs::write(dir.join("landforms.json"), forms.to_string()).unwrap();
        let trees = json!({
            "spacing":64, "ground":["base:soil-low-grass"],
            "species":[{
                "code":"test", "log":"base:log-jungle","leaves":"base:leaves-jungle",
                "weight":1,"min_temp":-100,"max_temp":100,"min_rain":0,"min_forest":0,
                "trunk":[height,height],"crown_radius":[radius,radius],"shape":shape,
                "base_chance":1,"water_depth":if wet {2} else {0},
                "ground":if wet {vec!["base:mud"]} else {vec![]},
            }]
        });
        fs::write(dir.join("trees.json"), trees.to_string()).unwrap();
        let config = WorldGenConfig::load(&root, &registry).unwrap();
        // The fixed jitter sites share z=16, eastward bends and cardinal roots.
        // Vary only the distance between the root and the x=32 column boundary.
        let render = |seed, x: i32, reverse| {
            let world = Generator::new(
                seed,
                WorldBorder::DEFAULT_RADIUS,
                config.clone(),
            );
            let mut positions = [IVec2::ZERO, IVec2::X];
            if reverse {
                positions.reverse();
            }
            let mut blocks = HashMap::new();
            for pos in positions {
                let col = Column(world.generate_column(pos));
                for dx in -7..=7 {
                    if (x + dx) / CHUNK_SIZE != pos.x {
                        continue;
                    }
                    let local_x =
                        (x + dx).rem_euclid(CHUNK_SIZE).cast_unsigned() as u8;
                    for dz in -7..=7 {
                        for dy in 1..=24 {
                            let id = col.at(
                                local_x,
                                y + dy,
                                (16_i32 + dz).cast_unsigned() as u8,
                            );
                            if [log, leaf, vine].contains(&id) {
                                blocks.insert(IVec3::new(dx, dy, dz), id);
                            }
                        }
                    }
                }
            }
            // A prior height query would warm the root cache even in reverse order.
            assert_eq!(world.surface_height(x, 16), y);
            blocks
        };
        let reference = render(10691, 16, false);
        assert_eq!(reference[&IVec3::Y], log);
        assert!(
            reference.iter().any(|(p, id)| p.x > 0 && *id == leaf),
            "{shape}"
        );
        if shape.get("giant").is_some() {
            // The eastern shaft adds one block to both the leaf and vine reach.
            assert_eq!(reference.get(&IVec3::new(6, 18, 0)), Some(&leaf));
            assert_eq!(reference.get(&IVec3::new(6, 17, 0)), Some(&vine));
        }
        if wet {
            assert_eq!(reference[&IVec3::new(3, 1, 0)], log);
            assert_eq!(reference[&(IVec3::Y * 2)], log);
        }
        for reverse in [true, false] {
            assert_eq!(render(68327, 31, reverse), reference, "{shape}");
            if shape.get("umbrella").is_some() {
                assert_eq!(reference[&IVec3::new(6, 8, 0)], leaf);
            }
            if shape.get("umbrella").is_some() || shape.get("giant").is_some() {
                assert_eq!(render(97341, 26, reverse), reference, "{shape}");
            }
            if wet {
                assert_eq!(render(40206, 29, reverse), reference, "{shape}");
            }
        }
    }
    fs::remove_dir_all(root).unwrap();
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
