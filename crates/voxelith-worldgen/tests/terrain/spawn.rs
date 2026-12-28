//! Check what a new game finds around the place where it begins.
use std::{
    collections::{HashMap, HashSet},
    ops::RangeInclusive,
    path::Path,
    time::{Duration, Instant},
};

use glam::{IVec2, IVec3};
use typed_builder::TypedBuilder;
use voxelith_climate::{ClimateClock, StartSeason};
use voxelith_core::{
    BlockId, BlockRegistry, CHUNK_SIZE, COLUMN_CELLS, Content, ItemDef,
    LocalIndex, WORLD_HEIGHT, WorldBorder,
};
use voxelith_worldgen::Generator;

use super::{Column, Terrain};

/// The finished blocks around one spawn, read without any help from the search.
struct Neighbourhood {
    columns: HashMap<IVec2, Column>,
    feet: IVec3,
}

impl Neighbourhood {
    const RADIUS: i32 = 50;

    /// Generate everything within reach of the feet.
    fn new(world: &Generator, feet: IVec3) -> Self {
        let size = IVec2::splat(CHUNK_SIZE);
        let center = IVec2::new(feet.x, feet.z);
        let reach = IVec2::splat(Self::RADIUS);
        let [min, max] = [center - reach, center + reach]
            .map(|corner| corner.div_euclid(size));
        let columns = (min.y..=max.y)
            .flat_map(|z| (min.x..=max.x).map(move |x| IVec2::new(x, z)))
            .map(|p| (p, Column(world.generate_column(p))))
            .collect();
        Self { columns, feet }
    }

    /// Read one block.
    fn at(&self, p: IVec3) -> BlockId {
        let size = IVec2::splat(CHUNK_SIZE);
        let line = IVec2::new(p.x, p.z);
        let [x, z] = line.rem_euclid(size).to_array();
        let column = self.columns.get(&line.div_euclid(size)).expect("near");
        column.at(x.cast_unsigned() as u8, p.y, z.cast_unsigned() as u8)
    }

    /// List the cells of the circle around the spawn.
    fn circle(&self) -> impl Iterator<Item = IVec3> {
        let feet = self.feet.with_y(0);
        let side = -Self::RADIUS..=Self::RADIUS;
        side.clone()
            .flat_map(move |z| side.clone().map(move |x| IVec3::new(x, 0, z)))
            .filter(|p| p.length_squared() <= Self::RADIUS * Self::RADIUS)
            .map(move |p| feet + p)
    }

    /// Count the places with each of these blocks.
    fn count(&self, blocks: [BlockId; 3]) -> [usize; 3] {
        let mut counts = [0; 3];
        for p in self.circle() {
            for y in 0..WORLD_HEIGHT {
                let block = self.at(p.with_y(y));
                for (count, wanted) in counts.iter_mut().zip(blocks) {
                    *count += usize::from(block == wanted);
                }
            }
        }
        counts
    }

    /// Walk over the ground, without the help of surface heights, until water is near.
    fn reaches(&self, water: BlockId, solid: &HashSet<BlockId>) -> bool {
        let is_solid = |p| solid.contains(&self.at(p));
        let is_open = |p| !is_solid(p) && self.at(p) != water;
        let mut open = vec![self.feet];
        let mut seen: HashSet<_> = open.iter().copied().collect();
        while let Some(feet) = open.pop() {
            for side in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
                for dy in -3..=1 {
                    let next = feet + side + IVec3::Y * dy;
                    let away = (next - self.feet).with_y(0);
                    if away.length_squared() > Self::RADIUS * Self::RADIUS {
                        continue;
                    }
                    let ground = next - IVec3::Y;
                    if !is_open(next) || !is_open(next + IVec3::Y) {
                        continue;
                    }
                    if self.at(ground) == water {
                        return true;
                    }
                    if is_solid(ground) && seen.insert(next) {
                        open.push(next);
                    }
                }
            }
        }
        false
    }
}

/// The distances at which a survey of one spawn found something, and what it missed.
#[derive(TypedBuilder)]
struct Findings {
    seed: i64,
    /// What the first day needs but does not get.
    poor: bool,
    #[builder(default)]
    camp: Option<f64>,
    /// Which of the five things the nearest camp does without.
    lacks: [bool; 5],
    #[builder(default)]
    clay: Option<f64>,
    #[builder(default)]
    berries: Option<f64>,
}

/// Everything around one spawn that a camp could use, column by column.
#[derive(TypedBuilder)]
struct Goods<'a> {
    terrain: &'a Terrain,
    world: &'a Generator,
    berries: Vec<BlockId>,
    /// Water, clay, reeds, food and trees, and then the ripe berries on their own.
    #[builder(default)]
    columns: HashMap<IVec2, [Vec<IVec2>; 6]>,
}

impl<'a> Goods<'a> {
    const NAMES: [&'static str; 5] =
        ["water", "clay", "reeds", "food", "trees"];
    /// So far around the camp and so far from the spawn.
    const RADIUS: i32 = 32;
    const REACH: i32 = 150;
    /// How far anybody would go for clay or berries.
    const FAR: i32 = 1500;

    /// Prepare to look around in this world.
    fn new(
        terrain: &'a Terrain,
        world: &'a Generator,
        start: StartSeason,
    ) -> Self {
        let month = start.month();
        let bushes = terrain.registry.iter();
        let berries = bushes.filter_map(|(id, def)| {
            let berry = def.berry()?;
            // All spawns lie on the northern half.
            (berry.green == id && berry.months.contains(&month)).then_some(id)
        });
        Self::builder()
            .terrain(terrain)
            .world(world)
            .berries(berries.collect())
            .build()
    }

    /// Generate a column and list what lies on its ground.
    fn column(&self, pos: IVec2) -> [Vec<IVec2>; 6] {
        let id = |code: &str| self.terrain.registry.id(code).expect(code);
        let [water, clay, turf, reed, cattail, bolete] = [
            "water-fresh",
            "clay-soil",
            "clay-soil-grass",
            "reed-lower",
            "cattail-lower",
            "mushroom-bolete",
        ]
        .map(|code| id(&format!("base:{code}")));
        let column = Column(self.world.generate_column(pos));
        let mut goods = [const { Vec::new() }; 6];
        for i in 0..COLUMN_CELLS {
            let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
            let p = pos * CHUNK_SIZE + IVec2::new(x.into(), z.into());
            let y = self.world.surface_height(p.x, p.y);
            let ground = column.at(x, y, z);
            let above = column.cell(x, y + 1, z);
            let plant = above.occupant();
            let berry = self.berries.contains(&plant);
            let found = [
                above.block == water,
                [clay, turf].contains(&ground),
                [reed, cattail].contains(&plant),
                berry || plant == bolete,
                false,
                berry,
            ];
            for (list, found) in goods.iter_mut().zip(found) {
                list.extend(found.then_some(p));
            }
        }
        let trees = self.world.tree_roots(pos);
        goods[4].extend(trees.map(|(at, _)| IVec2::new(at.0.x, at.0.z)));
        goods
    }

    /// Visit the columns that reach into a circle, generating those that are missing.
    fn around(
        &mut self,
        center: IVec2,
        radius: i32,
    ) -> impl Iterator<Item = &[Vec<IVec2>; 6]> {
        let size = IVec2::splat(CHUNK_SIZE);
        let [min, max] = [-radius, radius]
            .map(|side| (center + IVec2::splat(side)).div_euclid(size));
        let columns: Vec<_> = (min.y..=max.y)
            .flat_map(|z| (min.x..=max.x).map(move |x| IVec2::new(x, z)))
            .collect();
        for &pos in &columns {
            if !self.columns.contains_key(&pos) {
                let goods = self.column(pos);
                self.columns.insert(pos, goods);
            }
        }
        let known = &self.columns;
        columns.into_iter().filter_map(|pos| known.get(&pos))
    }

    /// Measure the way to the nearest of one kind of thing.
    fn nearest(&mut self, spawn: IVec2, kind: usize) -> Option<f64> {
        (1..=Self::FAR / CHUNK_SIZE).find_map(|ring| {
            let radius = ring * CHUNK_SIZE;
            let near = self.around(spawn, radius).filter_map(|it| it.get(kind));
            let best =
                near.flatten().map(|p| p.distance_squared(spawn)).min()?;
            (best <= radius * radius).then(|| f64::from(best).sqrt())
        })
    }

    /// Find the nearest dry place with four of the five things in reach.
    fn camp(
        &mut self,
        spawn: IVec2,
        solid: &HashSet<BlockId>,
    ) -> Option<(f64, [bool; 5])> {
        const STEP: i32 = 4;
        let side = Self::REACH / STEP;
        let mut places: Vec<_> = (-side..=side)
            .flat_map(|z| (-side..=side).map(move |x| IVec2::new(x, z)))
            .map(|cell| cell * STEP)
            .filter(|p| p.length_squared() <= Self::REACH * Self::REACH)
            .collect();
        places.sort_by_key(|p| p.length_squared());
        places.into_iter().find_map(|offset| {
            let place = spawn + offset;
            let has: [bool; 5] = std::array::from_fn(|kind| {
                self.around(place, Self::RADIUS)
                    .filter_map(|it| it.get(kind))
                    .flatten()
                    .any(|p| {
                        p.distance_squared(place) <= Self::RADIUS * Self::RADIUS
                    })
            });
            if has.iter().filter(|&&has| has).count() < 4 {
                return None;
            }
            let y = self.world.surface_height(place.x, place.y);
            let [x, z] = place.rem_euclid(IVec2::splat(CHUNK_SIZE)).to_array();
            let pos = place.div_euclid(IVec2::splat(CHUNK_SIZE));
            let column = Column(self.world.generate_column(pos));
            let at = |y| {
                column.at(x.cast_unsigned() as u8, y, z.cast_unsigned() as u8)
            };
            let water = self.terrain.registry.id("base:water-fresh");
            let dry = solid.contains(&at(y))
                && [1, 2].iter().all(|dy| {
                    let body = at(y + dy);
                    !solid.contains(&body) && Some(body) != water
                });
            let way = f64::from(offset.length_squared()).sqrt();
            dry.then(|| (way, has.map(|has| !has)))
        })
    }
}

impl Terrain {
    /// Require everything for the first day and a camp around the spawns of these seeds.
    fn check_spawns(
        &self,
        seeds: &[i64],
        start: StartSeason,
        surroundings: bool,
    ) {
        let menu = Larder::menu(start);
        let id = |code: &str| self.registry.id(code).expect(code);
        let blocks = self.registry.iter();
        let solid = blocks
            .filter_map(|(id, def)| def.solid.then_some(id))
            .collect();
        let world = |seed| {
            let border = WorldBorder::DEFAULT_RADIUS;
            Generator::new(seed, border, self.config.clone()).starting_in(start)
        };
        // One search at a time has all threads to itself, as in the game.
        let spawns: Vec<_> = seeds
            .iter()
            .map(|&seed| {
                let first = world(seed);
                let start = Instant::now();
                let spawn = first.spawn_point();
                (seed, spawn, start.elapsed())
            })
            .collect();
        let findings = Self::survey(seeds.len() as i32, |index| {
            let &(seed, spawn, time) =
                spawns.get(index.cast_unsigned() as usize).expect("a spawn");
            let second = world(seed);
            assert_eq!(spawn, second.spawn_point(), "seed {seed}");
            let feet = spawn.floor().as_ivec3();
            let near = Neighbourhood::new(&second, feet);
            let [stones, sticks, boletes] = near.count([
                id("base:loose-stones"),
                id("base:loose-sticks"),
                id("base:mushroom-bolete"),
            ]);
            let water = near.reaches(id("base:water-fresh"), &solid);
            let mut goods = Goods::new(self, &second, start);
            let center = IVec2::new(feet.x, feet.z);
            let berries: usize = goods
                .berries
                .iter()
                .map(|&bush| near.count([bush; 3])[0])
                .sum();
            let camp = goods.camp(center, &solid);
            eprintln!(
                "seed {seed}: {spawn} in {time:.0?}, {stones} stones, {sticks} sticks, {boletes} boletes, {berries} ripe bushes, water {water}, camp {camp:?}"
            );
            let mut nearest =
                |kind| surroundings.then(|| goods.nearest(center, kind));
            let [clay, berries_away] =
                [1, 5].map(|kind| nearest(kind).flatten());
            let larder = Larder::new(&second, seed, &menu);
            // The figures of the design, on purpose without those of the search.
            let [_, [food, _], ..] = larder.food;
            let temperate = (4.0..=18.).contains(&larder.temperature);
            Findings::builder()
                .seed(seed)
                .poor(
                    stones < 4
                        || sticks < 4
                        || !water
                        || !temperate
                        || food < 800.,
                )
                .camp(camp.map(|(way, _)| way))
                .lacks(camp.map_or([true; 5], |(_, lacks)| lacks))
                .clay(clay)
                .berries(berries_away)
                .build()
        });
        let times = spawns.iter().map(|&(.., time)| time);
        eprintln!(
            "average {:.2?}, longest {:.2?}",
            times.clone().sum::<Duration>() / spawns.len() as u32,
            times.max().expect("some seeds")
        );
        type Way = fn(&Findings) -> Option<f64>;
        let ways: [(&str, Way); 3] = [
            ("camp", |it| it.camp),
            ("clay", |it| it.clay),
            ("ripe berries", |it| it.berries),
        ];
        for (name, way) in ways {
            let mut ways: Vec<_> = findings.iter().filter_map(way).collect();
            ways.sort_by(f64::total_cmp);
            let share = |part: usize| ways.get(ways.len() * part / 10);
            eprintln!(
                "{name}: median {:.0?}, nine in ten within {:.0?}, found by {}",
                share(5),
                share(9),
                ways.len()
            );
        }
        for (kind, name) in Goods::NAMES.iter().enumerate() {
            let lacks = |it: &&Findings| it.lacks.get(kind) == Some(&true);
            let lacking = findings.iter().filter(lacks).count();
            eprintln!("{lacking} camps have no {name}");
        }
        let failed: Vec<_> = findings
            .iter()
            .filter(|it| it.poor || it.camp.is_none())
            .map(|it| it.seed)
            .collect();
        assert!(failed.is_empty(), "poor spawns: {failed:?}");
    }
}

/// A few worlds stand for the many below.
#[test]
fn spawns_provide_for_the_first_day() {
    let terrain = Terrain::load();
    // The nearest place of seed 0 has too little to eat, and that of seed 37 is too cold.
    for start in [StartSeason::LateSummer, StartSeason::Spring] {
        terrain.check_spawns(&[0, 1, 5, 37, 96], start, false);
    }
}

/// Measure the search and its results over a hundred worlds.
#[test]
#[ignore = "takes a minute or two"]
fn a_hundred_spawns_provide_for_the_first_day() {
    let seeds: Vec<_> = (0..100).collect();
    Terrain::load().check_spawns(&seeds, StartSeason::default(), true);
}

/// What one spawn has to eat within each distance, and how warm it is.
#[derive(TypedBuilder)]
struct Larder {
    seed: i64,
    spawn: IVec3,
    time: Duration,
    /// The annual mean at the height of the feet.
    temperature: f32,
    /// The satiety of the berries, the boletes and the roots, raw and roasted.
    food: [[f32; 2]; Larder::RADII.len()],
}

impl Larder {
    const RADII: [i32; 5] = [32, 50, 75, 100, 150];

    /// List what grows wild with its raw and its roasted satiety in one season.
    fn menu(start: StartSeason) -> HashMap<BlockId, [f32; 2]> {
        let content = Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
            .expect("bundled content");
        let satiety = |item| {
            let def = content.items.def(item).expect("an item");
            // Nobody can bite into what only goes into a pot.
            let bite = |def: &ItemDef| {
                Some(def.food?.plain()?.satiety.unwrap_or_default())
            };
            let raw = bite(def)?;
            let roasted =
                def.heat.cooks_into.and_then(|item| content.items.def(item));
            Some([raw, roasted.and_then(bite).unwrap_or(raw)])
        };
        let mean = |count: &RangeInclusive<u16>| {
            f32::midpoint((*count.start()).into(), (*count.end()).into())
        };
        let blocks = &content.blocks;
        let mut menu = HashMap::new();
        for (id, def) in blocks.iter() {
            if let Some(berry) = def.berry() {
                if berry.green == id && berry.months.contains(&start.month()) {
                    let food = satiety(berry.fruit).expect("edible");
                    menu.insert(id, food.map(|it| it * mean(&berry.count)));
                }
                continue;
            }
            let stub = def.plant.as_ref().and_then(|plant| plant.cut_into);
            let stub = stub.and_then(|stub| blocks.def(stub));
            for drop in [Some(def), stub]
                .into_iter()
                .flatten()
                .flat_map(|def| &def.mining.drops)
            {
                if let Some(food) = satiety(drop.item) {
                    let count = mean(&drop.count) * drop.chance;
                    menu.insert(id, food.map(|it| it * count));
                }
            }
        }
        menu
    }

    /// Search for the spawn of one world and count what grows around it.
    fn new(
        world: &Generator,
        seed: i64,
        menu: &HashMap<BlockId, [f32; 2]>,
    ) -> Self {
        let start = Instant::now();
        let spawn = world.spawn_point().floor().as_ivec3();
        let time = start.elapsed();
        let size = IVec2::splat(CHUNK_SIZE);
        let center = IVec2::new(spawn.x, spawn.z);
        let far = Self::RADII.into_iter().max().expect("a radius");
        let far = IVec2::splat(far);
        let [min, max] =
            [center - far, center + far].map(|it| it.div_euclid(size));
        let mut food = [[0.; 2]; Self::RADII.len()];
        for z in min.y..=max.y {
            for x in min.x..=max.x {
                let pos = IVec2::new(x, z);
                let column = Column(world.generate_column(pos));
                for i in 0..COLUMN_CELLS {
                    let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
                    let p = pos * CHUNK_SIZE + IVec2::new(x.into(), z.into());
                    let y = world.surface_height(p.x, p.y);
                    let Some(meal) =
                        menu.get(&column.cell(x, y + 1, z).occupant())
                    else {
                        continue;
                    };
                    let away = p.distance_squared(center);
                    for (sum, radius) in food.iter_mut().zip(Self::RADII) {
                        if away <= radius * radius {
                            sum[0] += meal[0];
                            sum[1] += meal[1];
                        }
                    }
                }
            }
        }
        let grid = world.column_climate(center.div_euclid(size));
        let local = center.rem_euclid(size);
        let index = LocalIndex::column_index(
            local.x.cast_unsigned() as u8,
            local.y.cast_unsigned() as u8,
        );
        Self::builder()
            .seed(seed)
            .spawn(spawn)
            .time(time)
            .temperature(ClimateClock::mean_at(
                *grid.temperature.get(index).expect("a cell"),
                spawn.y - 1,
            ))
            .food(food)
            .build()
    }

    /// Print the poorest place, the poorest tenth and the middle of some values.
    fn print(name: &str, mut values: Vec<f32>) {
        values.sort_by(f32::total_cmp);
        let last = values.len() - 1;
        let at = |part| values.get(last * part / 100).expect("a value");
        eprintln!(
            "{name}: least {:.1}, 5% {:.1}, 10% {:.1}, 25% {:.1}, median {:.1}, 90% {:.1}, most {:.1}",
            at(0),
            at(5),
            at(10),
            at(25),
            at(50),
            at(90),
            at(100)
        );
    }
}

/// Measure what the first day has to offer in both seasons.
#[test]
#[ignore = "takes a minute or two"]
fn wild_food_around_a_hundred_spawns() {
    let terrain = Terrain::load();
    for start in [StartSeason::LateSummer, StartSeason::Spring] {
        let menu = Larder::menu(start);
        let larders = Terrain::survey(100, |seed| {
            let border = WorldBorder::DEFAULT_RADIUS;
            let world =
                Generator::new(seed.into(), border, terrain.config.clone())
                    .starting_in(start);
            Larder::new(&world, seed.into(), &menu)
        });
        eprintln!("== {start:?}");
        Larder::print(
            "annual mean",
            larders.iter().map(|it| it.temperature).collect(),
        );
        for (i, radius) in Larder::RADII.into_iter().enumerate() {
            for (j, name) in ["raw", "roasted"].into_iter().enumerate() {
                let food = larders.iter().map(|it| it.food[i][j]).collect();
                Larder::print(&format!("{name} food within {radius}"), food);
            }
        }
        for it in &larders {
            eprintln!(
                "seed {}: {} {:.1} C, {:?}, {:.0?}",
                it.seed, it.spawn, it.temperature, it.food, it.time
            );
        }
    }
}
