//! Look around a place for everything that the first day needs.
use std::{
    collections::{HashMap, HashSet},
    fmt,
    ops::RangeInclusive,
    sync::{Arc, Mutex},
    thread,
};

use glam::{IVec2, IVec3, Vec3Swizzles};
use voxelith_climate::Latitude;
use voxelith_core::{
    BlockId, BlockPos, CHUNK_LAYERS, CHUNK_SIZE, COLUMN_CELLS, CellState,
    ChunkCells, LocalIndex, SEA_LEVEL, WORLD_HEIGHT,
};

use typed_builder::TypedBuilder;

use super::camp::Camp;
use crate::{ColumnRules, Generator, column::ColumnSites};

/// The top of one vertical line of blocks, as a walker meets it.
#[derive(Clone, Copy)]
pub(super) enum Floor {
    /// Something other than fresh water or dry ground with room for a body.
    Blocked,
    /// The height of the feet on dry ground.
    Dry(i32),
    /// The surface of fresh water, at the height of feet beside it.
    Water(i32),
}

/// What one column of the finished terrain has to offer.
#[derive(TypedBuilder)]
pub(super) struct Supplies {
    floors: Box<[Floor]>,
    /// Every floor that is fresh water.
    #[builder(default)]
    water: Vec<IVec2>,
    #[builder(default)]
    stones: Vec<IVec2>,
    #[builder(default)]
    sticks: Vec<IVec2>,
    #[builder(default)]
    food: Vec<IVec2>,
    #[builder(default)]
    clay: Vec<IVec2>,
    #[builder(default)]
    reeds: Vec<IVec2>,
    #[builder(default)]
    trees: Vec<IVec2>,
    /// Everything edible with its raw satiety. The food above leaves out the cattails,
    /// whose roots cost a camp its reeds.
    #[builder(default)]
    meals: Vec<(IVec2, f32)>,
}

/// What the bare terrain of a column allows before anything is planted on it.
#[derive(Clone, Copy, Default)]
pub(super) struct Promise {
    sticks: bool,
    /// The temperate dry land in the column itself: one bit for each X in one row for each Z.
    temperate: [u32; CHUNK_SIZE as usize],
    /// Fresh water and food also serve the first day.
    pub(super) camp: Camp,
}

/// What a search knows about one candidate on dry land. The counts begin as the most that
/// the bare terrain allows, and follow whatever the finished land turns out to have.
#[derive(Clone, Copy, TypedBuilder)]
pub(super) struct Site {
    pub(super) ground: IVec3,
    /// It lies in the north of the temperate zone, where the first season is what it is
    /// called.
    pub(super) temperate: bool,
    /// How many needs of the first day it could meet.
    pub(super) needs: u32,
    /// How many things a camp nearby could have, once somebody has asked.
    #[builder(default)]
    pub(super) camp: Option<u32>,
    /// What the finished land has shown.
    #[builder(default)]
    pub(super) provisions: Option<Provisions>,
}

/// How much one search had to do, for its log line and for the budgets of the tests.
#[derive(TypedBuilder)]
pub(super) struct Work {
    /// The candidates that were judged by the bare terrain.
    pub(super) candidates: usize,
    /// The columns whose bare terrain was read.
    pub(super) scouted: usize,
    /// The columns that were generated with everything on them.
    pub(super) generated: usize,
    /// How often the search itself fetched the terrain of a column. Generating one also
    /// looks at its neighbours, which this leaves out.
    pub(super) looks: usize,
}

impl fmt::Display for Work {
    /// Name every number, so that the log tells which part of a search was slow.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            candidates,
            scouted,
            generated,
            looks,
        } = self;
        write!(
            f,
            "{candidates} candidates, {scouted} scouted and {generated} generated \
             columns, and {looks} direct looks at the terrain"
        )
    }
}

/// How much of the first day one place takes care of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, TypedBuilder)]
pub(super) struct Provisions {
    pub(super) stones: bool,
    pub(super) sticks: bool,
    pub(super) water: bool,
    pub(super) food: bool,
}

impl Provisions {
    /// Every need is met.
    pub(super) const ALL: u32 = 4;

    /// Tell what any place could offer at most with the rules of this pack.
    fn limit(world: &Generator) -> Self {
        let rules = world.rules();
        let scatter = rules.layers.scatter.as_ref();
        let loose = scatter.is_some_and(|scatter| !scatter.ground.is_empty());
        Self::builder()
            .stones(loose)
            .sticks(loose)
            .water(true)
            .food(rules.has_boletes() || rules.has_berries())
            .build()
    }

    /// Count the needs that are met.
    pub(super) fn met(self) -> u32 {
        let Self {
            stones,
            sticks,
            water,
            food,
        } = self;
        [stones, sticks, water, food]
            .into_iter()
            .map(u32::from)
            .sum()
    }
}

/// Everything that one search has seen, since neighbouring places share most columns.
#[derive(TypedBuilder)]
pub(super) struct Survey<'a> {
    pub(super) world: &'a Generator,
    /// Nothing better exists in this world, so nobody has to look for it.
    pub(super) limit: Provisions,
    /// How many of the five things of a camp somebody has to look for.
    pub(super) camp_goal: u32,
    /// Every candidate so far, or nothing where there is only water.
    #[builder(default, setter(skip))]
    pub(super) sites: HashMap<IVec2, Option<Site>>,
    /// The looks at the terrain besides the first one at each column.
    #[builder(default, setter(skip))]
    looks: usize,
    #[builder(default, setter(skip))]
    pub(super) promises: HashMap<IVec2, Promise>,
    #[builder(default, setter(skip))]
    pub(super) supplies: HashMap<IVec2, Supplies>,
    /// The places around a spawn that could be a camp, as offsets.
    #[builder(default = Camp::places(), setter(skip))]
    pub(super) places: Arc<[IVec2]>,
    /// The most that each of these places in the world could have.
    #[builder(default, setter(skip))]
    pub(super) hopes: HashMap<IVec2, u32>,
    /// What they do have, or nothing where nobody can stand.
    #[builder(default, setter(skip))]
    pub(super) camps: HashMap<IVec2, Option<Camp>>,
}

impl<'a> Survey<'a> {
    /// The horizontal distance in blocks that still counts as nearby.
    const RADIUS: i32 = 50;
    /// The fewest places with loose stones, and with loose sticks.
    const LOOSE: usize = 4;
    /// The least raw satiety that has to grow nearby. A first day takes 800 to 1200, and
    /// somebody who looks for it also comes to places farther away.
    const FOOD: f32 = 800.;
    /// The annual mean of a temperate place at its height: the taiga begins below it and
    /// the subtropics above. Wild strawberries grow in the whole range.
    const TEMPERATE: RangeInclusive<f32> = 4.0..=18.0;
    /// A walker climbs one block at a time and drops down three.
    const CLIMB: i32 = 1;
    const DROP: i32 = 3;
    /// The most threads that share the work, which leaves some for the game itself.
    const WORKERS: usize = 8;
    /// How many runs of neighbouring columns there are for each thread.
    const SHARES: usize = 4;

    /// Start without any knowledge of this world.
    pub(super) fn new(world: &'a Generator) -> Self {
        let limit = Provisions::limit(world);
        Self::builder()
            .world(world)
            .limit(limit)
            .camp_goal(Camp::goal(world, limit.food))
            .build()
    }

    /// List the columns that reach into the neighbourhood of a place.
    pub(super) fn around(
        center: IVec2,
        radius: i32,
    ) -> impl Iterator<Item = IVec2> {
        let size = IVec2::splat(CHUNK_SIZE);
        let radius = IVec2::splat(radius);
        let min = (center - radius).div_euclid(size);
        let max = (center + radius).div_euclid(size);
        (min.y..=max.y)
            .flat_map(move |z| (min.x..=max.x).map(move |x| IVec2::new(x, z)))
    }

    /// Study every column that is still missing, on several threads.
    pub(super) fn study<T: Send>(
        world: &Generator,
        known: &mut HashMap<IVec2, T>,
        columns: impl Iterator<Item = IVec2>,
        of: fn(&Generator, IVec2) -> T,
    ) {
        let mut missing: Vec<_> =
            columns.filter(|p| !known.contains_key(p)).collect();
        // Neighbours on the same thread share the cached terrain between them.
        missing.sort_unstable_by_key(|p| p.to_array());
        missing.dedup();
        // Most places need no new column, or only the one that they stand on.
        if let [] | [_] = missing[..] {
            known.extend(missing.into_iter().map(|p| (p, of(world, p))));
            return;
        }
        let workers = thread::available_parallelism()
            .map_or(1, |count| count.get().min(Self::WORKERS));
        // The sea takes less time than a mountain, so whoever is done gets more.
        let share = missing.len().div_ceil(workers * Self::SHARES);
        let shares = Mutex::new(missing.chunks(share));
        thread::scope(|scope| {
            let work = || {
                let mut found = Vec::with_capacity(share);
                loop {
                    let next = shares.lock().expect("column survey").next();
                    let Some(share) = next else {
                        return found;
                    };
                    found.extend(share.iter().map(|&p| (p, of(world, p))));
                }
            };
            let workers = workers.min(missing.len());
            let jobs: Vec<_> =
                (0..workers).map(|_| scope.spawn(work)).collect();
            for job in jobs {
                known.extend(job.join().expect("column survey"));
            }
        });
    }

    /// Get to know the bare terrain around these places.
    pub(super) fn scout(&mut self, places: &[IVec2]) {
        let near = places.iter().flat_map(|&p| Self::around(p, Self::RADIUS));
        Self::study(self.world, &mut self.promises, near, Promise::of);
    }

    /// Give the most needs that the terrain around a scouted place could meet.
    pub(super) fn promise(&self, center: IVec2) -> u32 {
        let near = Self::around(center, Self::RADIUS)
            .filter_map(|p| self.promises.get(&p));
        let (sticks, camp) = near
            .fold((false, Camp::default()), |(sticks, camp), near| {
                (sticks | near.sticks, camp | near.camp)
            });
        Provisions::builder()
            .stones(self.limit.stones)
            .sticks(self.limit.sticks && sticks)
            .water(camp.has(Camp::WATER))
            .food(
                self.limit.food
                    && (camp.has(Camp::FOOD) || camp.has(Camp::REEDS)),
            )
            .build()
            .met()
    }

    /// Judge all new candidates by the bare terrain around them.
    pub(super) fn judge(&mut self, places: &[IVec2]) {
        let places = places.iter().copied();
        let mut new: Vec<_> =
            places.filter(|p| !self.sites.contains_key(p)).collect();
        self.scout(&new);
        // Places in the same column share one look at its terrain.
        let column = |p: IVec2| p.div_euclid(IVec2::splat(CHUNK_SIZE));
        new.sort_unstable_by_key(|&p| column(p).to_array());
        for places in new.chunk_by(|&a, &b| column(a) == column(b)) {
            let Some(&first) = places.first() else {
                continue;
            };
            self.looks += 1;
            let terrain = self.world.terrain(column(first));
            for &p in places {
                self.sites.insert(p, self.site(p, &terrain));
            }
        }
    }

    /// Note everything about a scouted candidate that costs next to nothing, unless it lies
    /// in the water or outside the world.
    fn site(&self, p: IVec2, terrain: &ColumnSites) -> Option<Site> {
        let local = p.rem_euclid(IVec2::splat(CHUNK_SIZE));
        let ground = IVec3::new(p.x, terrain.height(local), p.y);
        let pos = BlockPos(ground);
        if ground.y <= SEA_LEVEL
            || ground.y + 2 >= WORLD_HEIGHT
            || !self.world.rules().border.contains_block(pos)
        {
            return None;
        }
        let surface = terrain.surfaces().get(pos.local().column())?;
        // Nobody begins on the slope into a cave, or at the bottom of a shaft.
        if surface.sunk > 0 {
            return None;
        }
        Some(
            Site::builder()
                .ground(ground)
                .temperate(
                    Latitude::at(p.y).northern
                        && Self::TEMPERATE.contains(&surface.temperature),
                )
                .needs(self.promise(p))
                .build(),
        )
    }

    /// List all temperate places up to this distance in the columns scouted so far, the
    /// nearest first.
    pub(super) fn temperate_places(&self, reach: i32) -> Vec<IVec2> {
        let mut places = Vec::new();
        for (column, promise) in &self.promises {
            for (z, row) in (0..).zip(promise.temperate) {
                let cells = (0..CHUNK_SIZE).filter(|x| row >> x & 1 == 1);
                places.extend(
                    cells
                        .map(|x| column * CHUNK_SIZE + IVec2::new(x, z))
                        .filter(|p| {
                            (-reach..reach).contains(&p.x)
                                && (-reach..reach).contains(&p.y)
                                && p.length_squared()
                                    <= Generator::SPAWN_RADIUS.pow(2)
                        }),
                );
            }
        }
        places.sort_unstable_by_key(|p| (p.length_squared(), p.to_array()));
        places
    }

    /// Sum up the work so far.
    pub(super) fn work(&self) -> Work {
        let (scouted, generated) = (self.promises.len(), self.supplies.len());
        Work::builder()
            .candidates(self.sites.len())
            .scouted(scouted)
            .generated(generated)
            .looks(scouted + generated + self.looks)
            .build()
    }

    /// Look at one vertical line of a generated column.
    pub(super) fn floor(&self, p: IVec2) -> Floor {
        let size = IVec2::splat(CHUNK_SIZE);
        let [x, z] = p.rem_euclid(size).to_array();
        let index = LocalIndex::column_index(
            x.cast_unsigned() as u8,
            z.cast_unsigned() as u8,
        );
        self.supplies
            .get(&p.div_euclid(size))
            .and_then(|column| column.floors.get(index).copied())
            .unwrap_or(Floor::Blocked)
    }

    /// Compare the finished land around a place with the needs of the first day.
    ///
    /// Returns nothing if nobody can stand there, or if it lies in a ruin.
    pub(super) fn provisions(&mut self, ground: IVec3) -> Option<Provisions> {
        let center = ground.xz();
        let own = [center.div_euclid(IVec2::splat(CHUNK_SIZE))].into_iter();
        Self::study(self.world, &mut self.supplies, own, Supplies::of);
        if !matches!(self.floor(center), Floor::Dry(y) if y == ground.y + 1)
            || self.world.is_built(center)
        {
            return None;
        }
        let near = Self::around(center, Self::RADIUS);
        Self::study(self.world, &mut self.supplies, near, Supplies::of);
        let count = |places: fn(&Supplies) -> &[IVec2]| {
            Self::around(center, Self::RADIUS)
                .filter_map(|column| self.supplies.get(&column))
                .flat_map(places)
                .filter(|p| Self::is_near(center, **p, Self::RADIUS))
                .count()
        };
        let food: f32 = Self::around(center, Self::RADIUS)
            .filter_map(|column| self.supplies.get(&column))
            .flat_map(|column| &column.meals)
            .filter(|(p, _)| Self::is_near(center, *p, Self::RADIUS))
            .map(|(_, satiety)| satiety)
            .sum();
        Some(
            Provisions::builder()
                .stones(count(|column| &column.stones) >= Self::LOOSE)
                .sticks(count(|column| &column.sticks) >= Self::LOOSE)
                .water(self.walks_to_water(ground))
                .food(food >= Self::FOOD)
                .build(),
        )
    }

    /// Measure in a circle around the place.
    pub(super) fn is_near(center: IVec2, p: IVec2, radius: i32) -> bool {
        p.distance_squared(center) <= radius * radius
    }

    /// Follow dry ground from the feet until some step would end in fresh water.
    fn walks_to_water(&self, ground: IVec3) -> bool {
        let center = ground.xz();
        // No walk ends in water where there is none.
        if !Self::around(center, Self::RADIUS)
            .filter_map(|column| self.supplies.get(&column))
            .any(|column| !column.water.is_empty())
        {
            return false;
        }
        let mut open = vec![(center, ground.y + 1)];
        let mut seen = HashSet::from([center]);
        while let Some((p, feet)) = open.pop() {
            for side in [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y] {
                let next = p + side;
                if !Self::is_near(center, next, Self::RADIUS)
                    || seen.contains(&next)
                {
                    continue;
                }
                let step =
                    |y: i32| (-Self::DROP..=Self::CLIMB).contains(&(y - feet));
                match self.floor(next) {
                    Floor::Water(y) if step(y) => return true,
                    Floor::Dry(y) if step(y) => {
                        seen.insert(next);
                        open.push((next, y));
                    },
                    // Another side may still be low enough.
                    _ => {},
                }
            }
        }
        false
    }
}

impl Promise {
    /// Read the beds and the climate without generating any blocks.
    pub(super) fn of(world: &Generator, column: IVec2) -> Self {
        let rules = world.rules();
        let sites = world.terrain(column);
        let origin = column * CHUNK_SIZE;
        let berries: Vec<_> = rules.first_berries(origin.y).collect();
        let northern = Latitude::at(origin.y).northern;
        let mut sticks = false;
        let mut temperate = [0; CHUNK_SIZE as usize];
        let mut camp = Camp::TREES.when(!sites.roots.is_empty());
        for (i, surface) in sites.surfaces().iter().enumerate() {
            // Nothing lies or grows in the mouth of a cave.
            if surface.sunk > 0 {
                continue;
            }
            let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
            let p = origin + IVec2::new(x.into(), z.into());
            sticks |= surface.forest > 0.;
            if northern
                && surface.y > SEA_LEVEL
                && surface.water_depth() == 0
                && Survey::TEMPERATE.contains(&surface.temperature)
                && let Some(row) = temperate.get_mut(usize::from(z))
            {
                *row |= 1 << x;
            }
            let food = surface.may_grow_boletes()
                || berries.iter().any(|berry| surface.may_grow(berry));
            camp = camp
                | Camp::WATER.when(surface.has_fresh_water())
                | Camp::FOOD.when(food);
            // The others take a closer look, which one find makes superfluous.
            if let Some(goods) = &rules.spawn.camp {
                if !camp.has(Camp::CLAY) {
                    let ground = rules.ground(surface, p);
                    camp = camp | Camp::CLAY.when(goods.clay.contains(&ground));
                }
                if !camp.has(Camp::REEDS) {
                    let reeds = rules.may_stand(&goods.reeds, surface, p);
                    camp = camp | Camp::REEDS.when(reeds);
                }
            }
        }
        Self {
            sticks,
            temperate,
            camp,
        }
    }
}

impl Supplies {
    /// Pair everything that a camp needs with the places where it is.
    pub(super) fn goods(&self) -> [(Camp, &[IVec2]); 5] {
        [
            (Camp::WATER, &self.water),
            (Camp::CLAY, &self.clay),
            (Camp::REEDS, &self.reeds),
            (Camp::FOOD, &self.food),
            (Camp::TREES, &self.trees),
        ]
    }

    /// Generate the column as the game does, and note what lies on it.
    pub(super) fn of(world: &Generator, column: IVec2) -> Self {
        let chunks = world.generate_column(column);
        let sites = world.terrain(column);
        let ColumnRules { layers, spawn, .. } = world.rules();
        let origin = column * CHUNK_SIZE;
        let mut floors = Vec::with_capacity(COLUMN_CELLS);
        let [mut stones, mut sticks, mut food] = [const { Vec::new() }; 3];
        let [mut water, mut clay, mut reeds] = [const { Vec::new() }; 3];
        // A green bush ripens as soon as somebody comes near.
        let ripe = world.rules().first_berries(origin.y);
        let ripe: Vec<_> = ripe.map(|berry| berry.green).collect();
        let bolete = layers.forage.as_ref().map(|forage| forage.bolete);
        let mut meals = Vec::new();
        for (i, surface) in sites.surfaces().iter().enumerate() {
            let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
            let p = origin + IVec2::new(x.into(), z.into());
            let line = Line {
                chunks: &chunks,
                ground: IVec3::new(p.x, surface.y.max(0), p.y),
            };
            let above = line.block(1);
            if let Some(scatter) = &layers.scatter {
                stones.extend((above == scatter.stones).then_some(p));
                sticks.extend((above == scatter.sticks).then_some(p));
            }
            // Cattails and reeds also stand in the water.
            let plant = line.cell(1).occupant();
            let wild = ripe.contains(&above) || bolete == Some(above);
            food.extend(wild.then_some(p));
            let satiety = spawn.foods.get(usize::from(plant.0));
            let satiety = satiety.copied().unwrap_or_default();
            if satiety > 0. && (wild || !layers.is_bush(plant)) {
                meals.push((p, satiety));
            }
            if let Some(goods) = &spawn.camp {
                clay.extend(goods.clay.contains(&line.block(0)).then_some(p));
                reeds.extend(goods.reeds.contains(&plant).then_some(p));
            }
            let depth = surface.water_depth();
            floors.push(if line.stands_clear(world) {
                Floor::Dry(surface.y + 1)
            } else if depth > 0 && line.block(depth) == layers.fresh_water {
                water.push(p);
                Floor::Water(surface.y + depth + 1)
            } else {
                Floor::Blocked
            });
        }
        Self::builder()
            .water(water)
            .clay(clay)
            .reeds(reeds)
            .trees(sites.roots.iter().map(|root| root.pos.xz()).collect())
            .floors(floors.into())
            .stones(stones)
            .sticks(sticks)
            .food(food)
            .meals(meals)
            .build()
    }
}

/// The blocks above one place on the ground, in its generated column.
struct Line<'a> {
    chunks: &'a [ChunkCells; CHUNK_LAYERS as usize],
    ground: IVec3,
}

impl Line<'_> {
    /// Read the block at some height above the ground. The world ends in air.
    fn block(&self, dy: i32) -> BlockId {
        self.cell(dy).block
    }

    /// Read the same cell with whatever stands in its water.
    fn cell(&self, dy: i32) -> CellState {
        let pos = BlockPos(self.ground + IVec3::Y * dy);
        self.chunks
            .get(pos.chunk().0.y.cast_unsigned() as usize)
            .map_or(BlockId::AIR.into(), |chunk| chunk.cell(pos.local()))
    }

    /// Check for firm ground with room for a body.
    fn stands_clear(&self, world: &Generator) -> bool {
        let ColumnRules { layers, spawn, .. } = world.rules();
        let ground = self.block(0);
        // Allow air and replaceable non-fluid decorations in both body cells.
        // Keep the separate ground checks intact, including canopy exclusions.
        let clear = |dy| {
            spawn
                .passable
                .get(usize::from(self.block(dy).0))
                .copied()
                .unwrap_or(false)
        };
        ![BlockId::AIR, layers.ice].contains(&ground)
            && !layers.is_water(ground)
            && !world.rules().trees.is_leaf(ground)
            && clear(1)
            && clear(2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{Bundled, Grove};

    impl Survey<'_> {
        /// Judge a single place by its climate.
        fn is_temperate(&self, p: IVec2) -> bool {
            let column = p.div_euclid(IVec2::splat(CHUNK_SIZE));
            let site = self.site(p, &self.world.terrain(column));
            site.is_some_and(|site| site.temperate)
        }

        /// Lay out one strip of ground along the X axis, with walls on both sides.
        fn strip(&mut self, floors: &[Floor]) {
            self.supplies.clear();
            for (x, &floor) in (0..).zip(floors) {
                let column = IVec2::X * (x / CHUNK_SIZE);
                let supplies =
                    self.supplies.entry(column).or_insert_with(|| {
                        Supplies::builder()
                            .floors([Floor::Blocked; COLUMN_CELLS].into())
                            .build()
                    });
                if matches!(floor, Floor::Water(_)) {
                    supplies.water.push(IVec2::X * x);
                }
                supplies.floors[(x % CHUNK_SIZE).cast_unsigned() as usize] =
                    floor;
            }
        }
    }

    /// Threads only start for work that they can share.
    #[test]
    fn single_columns_stay_on_this_thread() {
        let world = Grove::load().world(1);
        let mut known = HashMap::new();
        let here = thread::current().id();
        let column = [IVec2::ONE; 2].into_iter();
        Survey::study(&world, &mut known, column, |_, _| {
            thread::current().id()
        });
        assert_eq!(known, HashMap::from([(IVec2::ONE, here)]));
        Survey::study(&world, &mut known, [IVec2::ONE].into_iter(), |_, _| {
            unreachable!("known already")
        });
    }

    /// The taiga is too cold for the first day, and the south has the wrong season.
    #[test]
    fn worlds_begin_in_the_northern_temperate_zone() {
        let mut grove = Grove::load();
        for (temperature, temperate) in
            [(3.9, false), (4., true), (18., true), (18.1, false)]
        {
            grove.surface.temperature = temperature;
            let world = grove.world(1);
            let survey = Survey::new(&world);
            assert_eq!(survey.is_temperate(IVec2::ZERO), temperate);
        }
        // Both latitudes have the same climate on opposite sides of the equator.
        let world = Bundled::load().world(0);
        let survey = Survey::new(&world);
        let any = |z| {
            (0..32).any(|x| survey.is_temperate(IVec2::new(x * CHUNK_SIZE, z)))
        };
        assert!(any(0) && !any(40_000));
    }

    /// Poor land with the right seasons comes before rich land without them, which only
    /// serves a world that has nothing else.
    #[test]
    fn temperate_land_comes_first() {
        let grove = Grove::load();
        for (west, found) in [(6., -16), (3.9, 0)] {
            let world =
                Generator::new(1, CHUNK_SIZE - 1, grove.pack.config.clone());
            let mut survey = Survey::new(&world);
            survey.camp_goal = 0;
            for column in Survey::around(IVec2::ZERO, 16 + Survey::RADIUS) {
                if (-1..=0).contains(&column.min_element())
                    && column.max_element() <= 0
                {
                    let mut surface = grove.surface;
                    surface.temperature = if column.x < 0 { west } else { 3.9 };
                    world.reliefs.get_or_build(column, || {
                        let surfaces = vec![surface; COLUMN_CELLS];
                        crate::ColumnTerrain::new(surfaces, Vec::new())
                    });
                }
                let promise = Promise {
                    sticks: true,
                    temperate: [if column.x < 0 && west > 4. {
                        u32::MAX
                    } else {
                        0
                    }; CHUNK_SIZE as usize],
                    camp: Camp::FOOD,
                };
                survey.promises.insert(column, promise);
                let floors = Floor::Dry(grove.surface.y + 1);
                let floors = [floors; COLUMN_CELLS].into();
                let supplies = Supplies::builder().floors(floors).build();
                survey.supplies.insert(column, supplies);
            }
            // Only the east has something to eat.
            let meal = (IVec2::X * 40, Survey::FOOD);
            let east = survey.supplies.get_mut(&IVec2::X).unwrap();
            east.meals.push(meal);
            let spawn = world.choose_spawn(&mut survey).unwrap();
            assert_eq!(spawn.ground.x, found);
            assert_eq!(spawn.provisions.food, found == 0);
        }
    }

    /// A strip of temperate land between the candidates still comes before a cold place.
    #[test]
    fn small_worlds_begin_on_their_temperate_strip() {
        let pack = Bundled::load();
        for (seed, border) in [(24, 15), (880, 31)] {
            let world = Generator::new(seed, border, pack.config.clone());
            let mut survey = Survey::new(&world);
            let spawn = world.choose_spawn(&mut survey).unwrap();
            assert!(survey.is_temperate(spawn.ground.xz()), "{seed}");
            assert_ne!(spawn.ground.xz() % Generator::SPAWN_STEP, IVec2::ZERO);
        }
    }

    /// In a large world too, every cell of a strip counts: the next one serves where nobody
    /// can stand on the nearest, or where it has more to offer.
    #[test]
    fn every_cell_of_a_strip_is_a_candidate() {
        let grove = Grove::load();
        let border = 129;
        let [near, far] = [IVec2::new(37, 5), IVec2::new(38, 5)];
        let index = |p: IVec2| {
            let [x, z] = p.rem_euclid(IVec2::splat(CHUNK_SIZE)).to_array();
            LocalIndex::column_index(
                x.cast_unsigned() as u8,
                z.cast_unsigned() as u8,
            )
        };
        for (blocked, meal, found) in [
            (false, None, near),
            (true, None, far),
            (false, Some(far), far),
        ] {
            let world = Generator::new(1, border, grove.pack.config.clone());
            let mut survey = Survey::new(&world);
            survey.camp_goal = 0;
            // Only the two cells are warm enough, and no candidate of the grid is.
            for column in Survey::around(IVec2::ZERO, border + Survey::RADIUS) {
                let mut surface = grove.surface;
                surface.temperature = 0.;
                let mut surfaces = vec![surface; COLUMN_CELLS];
                let mut floors =
                    vec![Floor::Dry(grove.surface.y + 1); COLUMN_CELLS];
                if column == IVec2::X {
                    for p in [near, far] {
                        surfaces[index(p)] = grove.surface;
                    }
                    if blocked {
                        floors[index(near)] = Floor::Blocked;
                    }
                }
                world.reliefs.get_or_build(column, || {
                    crate::ColumnTerrain::new(surfaces, Vec::new())
                });
                let supplies = Supplies::builder().floors(floors.into());
                survey.supplies.insert(column, supplies.build());
            }
            if let Some(eater) = meal {
                // As far as somebody at that place would go for it.
                let p = eater + IVec2::X * Survey::RADIUS;
                let column = p.div_euclid(IVec2::splat(CHUNK_SIZE));
                let supplies = survey.supplies.get_mut(&column).unwrap();
                supplies.meals.push((p, Survey::FOOD));
            }
            let spawn = world.choose_spawn(&mut survey).unwrap();
            assert_eq!(spawn.ground.xz(), found, "{blocked} {meal:?}");
        }
    }

    /// The closer look goes no farther than the search before it, which covers a circle.
    #[test]
    fn temperate_places_stay_in_the_circle() {
        let grove = Grove::load();
        let world = grove.world(1);
        let mut survey = Survey::new(&world);
        // The circle cuts through this column on the diagonal.
        let column = IVec2::splat(1448 / CHUNK_SIZE);
        let surfaces = vec![grove.surface; COLUMN_CELLS];
        world.reliefs.get_or_build(column, || {
            crate::ColumnTerrain::new(surfaces, Vec::new())
        });
        let promise = Promise::of(&world, column);
        assert_eq!(promise.temperate, [u32::MAX; CHUNK_SIZE as usize]);
        survey.promises.insert(column, promise);
        let places = survey.temperate_places(Generator::SPAWN_RADIUS);
        let farthest = places.last().unwrap().as_vec2().length();
        assert!((2047. ..=2048.).contains(&farthest), "{farthest}");
        assert!(places.len() < COLUMN_CELLS);
    }

    /// Only enough food within reach carries somebody through the first day.
    #[test]
    fn a_first_day_needs_enough_to_eat() {
        let world = Grove::load().world(1);
        let near = IVec2::X * Survey::RADIUS;
        for (meals, enough) in [
            (vec![(IVec2::ZERO, 500.), (near, 300.)], true),
            (vec![(IVec2::ZERO, 500.), (near, 299.)], false),
            (vec![(IVec2::ZERO, 500.), (near + IVec2::X, 300.)], false),
        ] {
            let mut survey = Survey::new(&world);
            for column in Survey::around(IVec2::ZERO, Survey::RADIUS) {
                let floors = [Floor::Dry(10); COLUMN_CELLS].into();
                let supplies = Supplies::builder().floors(floors);
                survey.supplies.insert(column, supplies.build());
            }
            let own = survey.supplies.get_mut(&IVec2::ZERO).unwrap();
            own.meals = meals;
            let found = survey.provisions(IVec3::Y * 9).unwrap();
            assert_eq!(found.food, enough);
        }
    }

    /// A bush only counts in its season, and a root always does.
    #[test]
    fn meals_follow_the_first_season() {
        use voxelith_climate::StartSeason;
        let pack = Bundled::load();
        let food = |name| {
            let def = pack.registry.def(pack.id(name)).unwrap();
            def.plant.as_ref().unwrap().food
        };
        let [strawberry, blueberry, root] = [
            "berry-bush-strawberry",
            "berry-bush-blueberry",
            "cattail-lower",
        ]
        .map(food);
        assert!((strawberry - blueberry).abs() > 1. && root > 0.);
        for (start, ripe, green) in [
            (StartSeason::LateSummer, blueberry, strawberry),
            (StartSeason::Spring, strawberry, blueberry),
        ] {
            let world = pack.world(0).starting_in(start);
            let meals: Vec<_> = (-6..6)
                .flat_map(|z| (-6..6).map(move |x| IVec2::new(x, z)))
                .flat_map(|column| Supplies::of(&world, column).meals)
                .map(|(_, satiety)| satiety)
                .collect();
            assert!(meals.contains(&ripe) && meals.contains(&root));
            assert!(!meals.contains(&green), "{start:?}");
        }
    }

    /// A walker takes single steps up, drops of three blocks, and no swim.
    #[test]
    fn water_has_to_be_within_a_walk() {
        use Floor::{Blocked, Dry, Water};
        let world = Grove::load().world(1);
        let mut survey = Survey::new(&world);
        for (floors, reached) in [
            (vec![Dry(10), Dry(10), Water(10)], true),
            (vec![Dry(10), Dry(11), Dry(8), Water(9)], true),
            (vec![Dry(10), Dry(12), Water(12)], false),
            (vec![Dry(10), Dry(6), Water(6)], false),
            // The shore must not be a cliff either.
            (vec![Dry(10), Water(7)], true),
            (vec![Dry(10), Water(6)], false),
            (vec![Dry(10), Blocked, Water(10)], false),
            ([vec![Dry(10); 50], vec![Water(10)]].concat(), true),
            ([vec![Dry(10); 51], vec![Water(10)]].concat(), false),
        ] {
            survey.strip(&floors);
            let ground = IVec3::Y * 9;
            assert_eq!(survey.walks_to_water(ground), reached, "{reached}");
        }
    }
}
