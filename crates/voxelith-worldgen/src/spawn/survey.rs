//! Look around a place for everything that the first day needs.
use std::{
    collections::{HashMap, HashSet},
    thread,
};

use glam::{IVec2, IVec3, Vec3Swizzles};
use voxelith_core::{
    BlockId, BlockPos, CHUNK_LAYERS, CHUNK_SIZE, COLUMN_CELLS, ChunkCells,
    LocalIndex,
};

use typed_builder::TypedBuilder;

use crate::Generator;

/// The top of one vertical line of blocks, as a walker meets it.
#[derive(Clone, Copy)]
enum Floor {
    /// Something other than fresh water or dry ground with room for a body.
    Blocked,
    /// The height of the feet on dry ground.
    Dry(i32),
    /// The surface of fresh water, at the height of feet beside it.
    Water(i32),
}

/// What one column of the finished terrain has to offer.
#[derive(TypedBuilder)]
struct Supplies {
    floors: Box<[Floor]>,
    /// Whether any of the floors is fresh water.
    water: bool,
    #[builder(default)]
    stones: Vec<IVec2>,
    #[builder(default)]
    sticks: Vec<IVec2>,
    #[builder(default)]
    food: Vec<IVec2>,
}

/// What the bare terrain of a column allows before anything is planted on it.
#[derive(Clone, Copy, Default)]
struct Promise {
    water: bool,
    sticks: bool,
    food: bool,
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
            .food(rules.has_boletes())
            .build()
    }

    /// Count the needs that are met.
    pub(super) fn met(self) -> u32 {
        [self.stones, self.sticks, self.water, self.food]
            .into_iter()
            .map(u32::from)
            .sum()
    }
}

/// Everything that one search has seen, since neighbouring places share most columns.
#[derive(TypedBuilder)]
pub(super) struct Survey<'a> {
    world: &'a Generator,
    /// Nothing better exists in this world, so nobody has to look for it.
    pub(super) limit: Provisions,
    #[builder(default, setter(skip))]
    promises: HashMap<IVec2, Promise>,
    #[builder(default, setter(skip))]
    supplies: HashMap<IVec2, Supplies>,
}

impl<'a> Survey<'a> {
    /// The horizontal distance in blocks that still counts as nearby.
    const RADIUS: i32 = 50;
    /// The fewest places with loose stones, and with loose sticks.
    const LOOSE: usize = 4;
    /// A walker climbs one block at a time and drops down three.
    const CLIMB: i32 = 1;
    const DROP: i32 = 3;
    /// The most threads that share the work, which leaves some for the game itself.
    const WORKERS: usize = 8;

    /// Start without any knowledge of this world.
    pub(super) fn new(world: &'a Generator) -> Self {
        Self::builder()
            .world(world)
            .limit(Provisions::limit(world))
            .build()
    }

    /// List the columns that reach into the neighbourhood of a place.
    fn around(center: IVec2) -> impl Iterator<Item = IVec2> {
        let size = IVec2::splat(CHUNK_SIZE);
        let radius = IVec2::splat(Self::RADIUS);
        let min = (center - radius).div_euclid(size);
        let max = (center + radius).div_euclid(size);
        (min.y..=max.y)
            .flat_map(move |z| (min.x..=max.x).map(move |x| IVec2::new(x, z)))
    }

    /// Study every column that is still missing, on several threads.
    fn study<T: Send>(
        world: &Generator,
        known: &mut HashMap<IVec2, T>,
        columns: impl Iterator<Item = IVec2>,
        of: fn(&Generator, IVec2) -> T,
    ) {
        let missing: HashSet<_> =
            columns.filter(|p| !known.contains_key(p)).collect();
        let missing: Vec<_> = missing.into_iter().collect();
        // Most places need no new column, or only the one that they stand on.
        if let [] | [_] = missing[..] {
            known.extend(missing.into_iter().map(|p| (p, of(world, p))));
            return;
        }
        let workers = thread::available_parallelism()
            .map_or(1, |count| count.get().min(Self::WORKERS));
        let share = missing.len().div_ceil(workers).max(1);
        thread::scope(|scope| {
            let jobs: Vec<_> = missing
                .chunks(share)
                .map(|part| {
                    scope.spawn(move || {
                        part.iter()
                            .map(|&p| (p, of(world, p)))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            for job in jobs {
                known.extend(job.join().expect("column survey"));
            }
        });
    }

    /// Get to know the bare terrain around these places.
    pub(super) fn scout(&mut self, places: &[IVec2]) {
        let near = places.iter().flat_map(|&p| Self::around(p));
        Self::study(self.world, &mut self.promises, near, Promise::of);
    }

    /// Give the most needs that the terrain around a scouted place could meet.
    pub(super) fn promise(&self, center: IVec2) -> u32 {
        let near = Self::around(center).filter_map(|p| self.promises.get(&p));
        let best = near.fold(Promise::default(), |best, near| Promise {
            water: best.water | near.water,
            sticks: best.sticks | near.sticks,
            food: best.food | near.food,
        });
        Provisions::builder()
            .stones(self.limit.stones)
            .sticks(self.limit.sticks && best.sticks)
            .water(best.water)
            .food(self.limit.food && best.food)
            .build()
            .met()
    }

    /// Look at one vertical line of a generated column.
    fn floor(&self, p: IVec2) -> Floor {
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
    /// Returns nothing if nobody can stand there.
    pub(super) fn provisions(&mut self, ground: IVec3) -> Option<Provisions> {
        let center = ground.xz();
        let own = [center.div_euclid(IVec2::splat(CHUNK_SIZE))].into_iter();
        Self::study(self.world, &mut self.supplies, own, Supplies::of);
        if !matches!(self.floor(center), Floor::Dry(y) if y == ground.y + 1) {
            return None;
        }
        let near = Self::around(center);
        Self::study(self.world, &mut self.supplies, near, Supplies::of);
        let count = |places: fn(&Supplies) -> &[IVec2]| {
            Self::around(center)
                .filter_map(|column| self.supplies.get(&column))
                .flat_map(places)
                .filter(|p| Self::is_near(center, **p))
                .count()
        };
        Some(
            Provisions::builder()
                .stones(count(|column| &column.stones) >= Self::LOOSE)
                .sticks(count(|column| &column.sticks) >= Self::LOOSE)
                .water(self.walks_to_water(ground))
                .food(count(|column| &column.food) > 0)
                .build(),
        )
    }

    /// Measure in a circle around the place.
    fn is_near(center: IVec2, p: IVec2) -> bool {
        p.distance_squared(center) <= Self::RADIUS * Self::RADIUS
    }

    /// Follow dry ground from the feet until some step would end in fresh water.
    fn walks_to_water(&self, ground: IVec3) -> bool {
        let center = ground.xz();
        // No walk ends in water where there is none.
        if !Self::around(center)
            .filter_map(|column| self.supplies.get(&column))
            .any(|column| column.water)
        {
            return false;
        }
        let mut open = vec![(center, ground.y + 1)];
        let mut seen = HashSet::from([center]);
        while let Some((p, feet)) = open.pop() {
            for side in [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y] {
                let next = p + side;
                if !Self::is_near(center, next) || seen.contains(&next) {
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
    fn of(world: &Generator, column: IVec2) -> Self {
        let sites = world.terrain(column);
        let mut promise = Self::default();
        for surface in sites.surfaces() {
            promise.water |= surface.has_fresh_water();
            promise.sticks |= surface.forest > 0.;
            promise.food |= surface.may_grow_boletes();
        }
        promise
    }
}

impl Supplies {
    /// Generate the column as the game does, and note what lies on it.
    fn of(world: &Generator, column: IVec2) -> Self {
        let chunks = world.generate_column(column);
        let sites = world.terrain(column);
        let layers = &world.rules().layers;
        let origin = column * CHUNK_SIZE;
        let mut floors = Vec::with_capacity(COLUMN_CELLS);
        let [mut stones, mut sticks, mut food] = [const { Vec::new() }; 3];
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
            if let Some(forage) = &layers.forage {
                // Berries are still green when a game begins.
                food.extend((above == forage.bolete).then_some(p));
            }
            let depth = surface.water_depth();
            floors.push(if line.stands_clear(world) {
                Floor::Dry(surface.y + 1)
            } else if depth > 0 && line.block(depth) == layers.fresh_water {
                Floor::Water(surface.y + depth + 1)
            } else {
                Floor::Blocked
            });
        }
        Self::builder()
            .water(floors.iter().any(|at| matches!(at, Floor::Water(_))))
            .floors(floors.into())
            .stones(stones)
            .sticks(sticks)
            .food(food)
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
        let pos = BlockPos(self.ground + IVec3::Y * dy);
        self.chunks
            .get(pos.chunk().0.y.cast_unsigned() as usize)
            .map_or(BlockId::AIR, |chunk| chunk.get(pos.local()))
    }

    /// Check for firm ground with room for a body.
    fn stands_clear(&self, world: &Generator) -> bool {
        let layers = &world.rules().layers;
        let ground = self.block(0);
        // Allow air and replaceable non-fluid decorations in both body cells.
        // Keep the separate ground checks intact, including canopy exclusions.
        let clear = |dy| {
            layers
                .spawn_passable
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
    use crate::tests::Grove;

    impl Survey<'_> {
        /// Count the columns that this search has generated.
        pub(in crate::spawn) fn studied(&self) -> usize {
            self.supplies.len()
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
                            .water(false)
                            .build()
                    });
                supplies.water |= matches!(floor, Floor::Water(_));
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
