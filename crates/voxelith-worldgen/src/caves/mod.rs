//! Lead caves through the bare land, each system as a whole across all the columns it covers.
mod dress;
mod plan;

use std::{collections::HashMap, sync::Arc};

use glam::{IVec2, IVec3, Vec3Swizzles};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockPos, CHUNK_SIZE, LocalIndex};

use crate::{Generator, area::IRect};
use plan::Planner;

/// The open cells of one vertical line, one above the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hollow {
    /// The lowest open cell.
    pub start: i32,
    /// The rock above, or the first cell above the natural ground if nothing is left of it.
    pub end: i32,
    /// Nothing covers this one but the sky.
    pub open: bool,
}

/// The part of a system that lies in one column.
#[derive(Debug, Default)]
struct Share {
    /// The hollows with the numbers of their lines, sorted by those and then upwards.
    hollows: Vec<(u16, Hollow)>,
    /// The feet on the ways for walking and right beside them, in the same order. Nothing gets
    /// in the way of anybody there.
    paths: Vec<(u16, i32)>,
}

/// One system of caves, from its mouth to its last hall.
#[derive(Debug, TypedBuilder)]
pub struct Cave {
    /// Where feet stand on the natural ground right before the slope, or the open air above
    /// the middle of a shaft.
    pub mouth: BlockPos,
    /// Whether one can walk in, and does not have to climb down.
    pub is_walkable: bool,
    /// Where feet stand in the middle of each hall, the one nearest to the mouth first.
    pub halls: Box<[BlockPos]>,
    /// The way of the feet from the mouth to the first hall, cell by cell, and then those from
    /// there to the lodes that the cave lays bare. All of them lead back as well.
    pub ways: Box<[Box<[BlockPos]>]>,
    /// All cells below this height are full of water.
    #[builder(default)]
    pub water: Option<i32>,
    /// The blocks of all passages and shafts, one after the other.
    pub length: u32,
    /// The ground on which some hunter may live.
    #[builder(default)]
    pub(crate) den: Option<BlockPos>,
    /// What each column needs to know, for all those with any hollow.
    shares: HashMap<IVec2, Share>,
}

impl Cave {
    /// List the hollows in one column with the numbers of their lines, the lowest first.
    pub(crate) fn hollows(&self, column: IVec2) -> &[(u16, Hollow)] {
        self.shares.get(&column).map_or(&[], |it| &it.hollows)
    }

    /// Find the highest feet on a way in a part of one line, or right beside it.
    fn path(
        &self,
        column: IVec2,
        index: usize,
        within: std::ops::Range<i32>,
    ) -> Option<i32> {
        let paths = &self.shares.get(&column)?.paths;
        let line = index as u16;
        let next = paths.partition_point(|&at| at < (line, within.end));
        let &(own, y) = paths.get(next.checked_sub(1)?)?;
        (own == line && within.contains(&y)).then_some(y)
    }

    /// Tell whether a tree at this place would hide the mouth or hang into the way.
    pub(crate) fn needs_light(&self, root: IVec2) -> bool {
        /// The trees keep so far away on all sides, along so many cells of the way.
        const CLEARING: i32 = 4;
        const OPENING: usize = 30;
        let way = self.ways.first().into_iter().flatten().take(OPENING);
        way.chain([&self.mouth])
            .any(|at| (at.0.xz() - root).abs().max_element() <= CLEARING)
    }

    /// List all open cells in no particular order, also those full of water.
    pub fn cells(&self) -> impl Iterator<Item = BlockPos> + '_ {
        self.shares.iter().flat_map(|(&column, share)| {
            share.hollows.iter().flat_map(move |(index, it)| {
                let (x, _, z) =
                    LocalIndex::from_column(usize::from(*index), 0).xyz();
                let corner = (column * CHUNK_SIZE).extend(0).xzy();
                let line = corner + IVec3::new(x.into(), 0, z.into());
                (it.start..it.end).map(move |y| BlockPos(line.with_y(y)))
            })
        })
    }

    /// Find the highest hollow in the line of a cell that does not begin above it.
    fn hollow_below(&self, at: IVec3) -> Option<&Hollow> {
        let pos = BlockPos(at);
        let index = pos.local().column() as u16;
        let all = self.hollows(pos.column());
        let next =
            all.partition_point(|(i, it)| (*i, it.start) <= (index, at.y));
        let (i, last) = all.get(next.checked_sub(1)?)?;
        (*i == index).then_some(last)
    }

    /// Tell whether the cave runs through a cell, or the sky above its mouth does.
    pub(crate) fn is_hollow(&self, at: IVec3) -> bool {
        self.hollow_below(at)
            .is_some_and(|it| it.open || at.y < it.end)
    }

    /// Tell whether a cell below the natural ground belongs to the cave.
    pub(crate) fn contains(&self, at: IVec3) -> bool {
        self.hollow_below(at).is_some_and(|it| at.y < it.end)
    }
}

impl Generator {
    /// Find the only system that can reach into a column. None of them leaves its square.
    pub(crate) fn cave(&self, column: IVec2) -> Option<Arc<Cave>> {
        let (rules, _) = self.rules().caves.as_ref()?;
        let square = column.div_euclid(IVec2::splat(rules.spacing));
        self.caves.get_or_build(square, || {
            let mut planner = Planner::new(self, square)?;
            let goals = |near| self.cave_goals(near);
            planner.settle(goals).map(Arc::new)
        })
    }

    /// Find the system that may open to the sky in a column.
    ///
    /// Mouths keep away from the edges of a square, so nobody has to plan the caves of all
    /// squares around to know the ground and the trees there.
    pub(crate) fn opening(&self, column: IVec2) -> Option<Arc<Cave>> {
        let (rules, _) = self.rules().caves.as_ref()?;
        let place = column.rem_euclid(IVec2::splat(rules.spacing));
        let inside =
            place.min_element() > 0 && place.max_element() < rules.spacing - 1;
        inside.then(|| self.cave(column)).flatten()
    }

    /// Name the first column of every square with a column in reach of this one. Planning the
    /// cave of any of its columns ahead saves all others the wait.
    pub fn cave_squares(
        &self,
        center: IVec2,
        reach: u32,
    ) -> impl Iterator<Item = IVec2> + use<> {
        let rules = self.rules();
        // Beyond the border there are no caves, but any number of squares.
        let edge = IVec2::splat(rules.border.0 / CHUNK_SIZE + 1);
        let reach = IVec2::splat(i32::try_from(reach).unwrap_or(i32::MAX));
        let min = center.saturating_sub(reach).max(-edge);
        let max = center.saturating_add(reach).min(edge);
        let spacing = rules.caves.as_ref().map(|(it, _)| it.spacing);
        spacing.into_iter().flat_map(move |spacing| {
            let size = IVec2::splat(spacing);
            let squares = IRect {
                min: min.div_euclid(size),
                max: max.div_euclid(size),
            };
            squares.cells().map(move |square| square * spacing)
        })
    }

    /// Plan the cave of the square around a column, unless somebody has done so. There is none
    /// for a column beyond the border.
    pub fn plan_cave(&self, column: IVec2) {
        if self.rules().border.contains_column(column) {
            self.cave(column);
        }
    }

    /// List the systems with a mouth in an area, whose corners are both part of it.
    pub fn caves_in(
        &self,
        min: IVec2,
        max: IVec2,
    ) -> impl Iterator<Item = Arc<Cave>> + '_ {
        // Beyond the border there are no caves, but numbers without room for a square.
        let edge = IVec2::splat(self.rules().border.0);
        let (min, max) = (min.max(-edge), max.min(edge));
        let spacing = self.rules().caves.as_ref().map(|(it, _)| it.spacing);
        spacing.into_iter().flat_map(move |spacing| {
            let size = IVec2::splat(spacing * CHUNK_SIZE);
            let (start, end) = (min.div_euclid(size), max.div_euclid(size));
            let squares = (start.y..=end.y)
                .flat_map(move |z| (start.x..=end.x).map(move |x| (x, z)));
            squares.filter_map(move |(x, z)| {
                let cave = self.cave(IVec2::new(x, z) * spacing)?;
                let mouth = cave.mouth.0;
                let mouth = IVec2::new(mouth.x, mouth.z);
                (mouth.clamp(min, max) == mouth).then_some(cave)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::tests::Bundled;
    use voxelith_core::{
        Abundance, BlockId, COLUMN_CELLS, ChunkCells, WORLD_HEIGHT, WorldBorder,
    };

    impl Cave {
        /// List the columns that this one runs through, from west to east.
        fn columns(&self) -> Vec<IVec2> {
            let mut columns: Vec<_> = self.shares.keys().copied().collect();
            columns.sort_unstable_by_key(|it| it.to_array());
            columns
        }

        /// List the lines below the open sky.
        fn openings(&self) -> impl Iterator<Item = IVec2> {
            let above = |it: &BlockPos| self.is_hollow(it.0.with_y(400));
            let open = self.cells().filter(above).map(|it| it.0.xz());
            open.collect::<HashSet<_>>().into_iter()
        }
    }

    /// Finished columns, generated once somebody looks at them.
    struct Land<'a> {
        world: &'a Generator,
        columns: HashMap<IVec2, Vec<ChunkCells>>,
    }

    impl<'a> Land<'a> {
        /// Start without any column.
        fn new(world: &'a Generator) -> Self {
            Self {
                world,
                columns: HashMap::new(),
            }
        }

        /// Read a block of the new world. Nothing is above it.
        fn at(&mut self, at: IVec3) -> BlockId {
            if at.y >= WORLD_HEIGHT {
                return BlockId::AIR;
            }
            let pos = BlockPos(at);
            let layers =
                self.columns.entry(pos.column()).or_insert_with(|| {
                    self.world.generate_column(pos.column()).into()
                });
            layers[pos.chunk().0.y.cast_unsigned() as usize].get(pos.local())
        }
    }

    impl Bundled {
        /// Collect caves of one kind from the middles of some worlds, at most four of each.
        fn caves(
            &self,
            seeds: std::ops::Range<i64>,
            wanted: impl Fn(&Cave) -> bool,
        ) -> Vec<(Generator, Vec<Arc<Cave>>)> {
            let around = seeds.map(|seed| {
                let world = self.world(seed);
                let near = IVec2::splat(1500);
                let caves = world.caves_in(-near, near);
                let caves = caves.filter(|it| wanted(it)).take(4).collect();
                (world, caves)
            });
            around.collect()
        }

        /// Generate everything but the caves.
        fn uncut(&self, seed: i64) -> Generator {
            let mut config = self.config.clone();
            config.caves = None;
            Generator::new(seed, WorldBorder::DEFAULT_RADIUS, config)
        }
    }

    /// Whichever column comes first, and whether its neighbours come at all, a cave that
    /// crosses their seams is the same.
    #[test]
    fn every_column_digs_the_same_cave() {
        let pack = Bundled::load();
        for (world, caves) in pack.caves(3..5, |it| it.shares.len() > 4) {
            let seed = world.rules.seed.0;
            let cave = &caves[0];
            let columns = cave.columns();
            let there = columns.iter().map(|&it| world.generate_column(it));
            let there: Vec<_> = there.collect();
            let other = pack.world(seed);
            for (&column, old) in columns.iter().zip(&there).rev() {
                assert!(*old == other.generate_column(column), "{column}");
            }
            // These worlds have never seen any other part of it.
            for i in [0, columns.len() / 2, columns.len() - 1] {
                let alone = pack.world(seed).generate_column(columns[i]);
                assert!(there[i] == alone, "{}", columns[i]);
            }
        }
    }

    /// Everybody can walk down every slope to the first hall and back, step by step, also when
    /// all the dripstone is there. The passage has its height and its width all the way.
    #[test]
    fn slopes_lead_to_the_first_hall_and_back() {
        let pack = Bundled::load();
        let blocks = &pack.registry;
        let solid = |id| blocks.def(id).is_some_and(|it| it.solid);
        let mut count = 0;
        for (world, caves) in pack.caves(0..12, |it| it.is_walkable) {
            let mut land = Land::new(&world);
            for cave in caves {
                count += 1;
                let way = &cave.ways[0];
                assert_eq!(way[0], cave.mouth);
                assert_eq!(way.last(), cave.halls.first());
                for step in way.windows(2) {
                    let step = step[1].0 - step[0].0;
                    assert_eq!(step.xz().abs().element_sum(), 1);
                    assert!(step.y.abs() <= 1, "{:?}", cave.mouth);
                }
                for &BlockPos(feet) in &way[1..] {
                    let free = |land: &mut Land<'_>, at: IVec3, tall| {
                        (0..tall).all(|y| !solid(land.at(at + IVec3::Y * y)))
                    };
                    assert!(solid(land.at(feet - IVec3::Y)), "{feet}");
                    assert!(free(&mut land, feet, 3), "{feet}");
                    assert!(!blocks.is_fluid(land.at(feet)), "{feet}");
                    // Rubble may lie beside the way, but there is air above it.
                    if cave.is_hollow(feet) {
                        let wide =
                            [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z]
                                .map(|side| {
                                    cave.is_hollow(feet + side + IVec3::Y)
                                });
                        assert!(wide.contains(&true), "{feet}");
                    }
                }
            }
        }
        assert!(count >= 30, "{count}");
    }

    /// Whatever grows in a cave leaves room for two beside each other on every covered step of
    /// all ways, and the columns at the edge of a square never see the sky from below.
    #[test]
    fn ways_keep_their_width() {
        let pack = Bundled::load();
        let blocks = &pack.registry;
        let solid = |id| blocks.def(id).is_some_and(|it| it.solid);
        let mut steps = 0;
        for (world, caves) in pack.caves(1..9, |it| it.is_walkable) {
            let spacing = world.rules.caves.as_ref().unwrap().0.spacing;
            let mut land = Land::new(&world);
            for cave in caves {
                for p in cave.openings() {
                    let column = BlockPos(p.extend(0).xzy()).column();
                    let place = column.rem_euclid(IVec2::splat(spacing));
                    assert!(place.min_element() > 0, "{p}");
                    assert!(place.max_element() < spacing - 1, "{p}");
                }
                for &BlockPos(feet) in cave.ways.iter().flatten() {
                    if !cave.is_hollow(feet) || cave.is_hollow(feet.with_y(400))
                    {
                        continue;
                    }
                    let mut free = |x, z| {
                        let at = feet + IVec3::new(x, 0, z);
                        (1..3).all(|y| !solid(land.at(at + IVec3::Y * y)))
                    };
                    let sides = [(1, 1), (1, -1), (-1, 1), (-1, -1)];
                    let wide = sides
                        .into_iter()
                        .any(|(x, z)| free(x, z) && free(x, 0) && free(0, z));
                    assert!(wide, "{feet}");
                    steps += 1;
                }
            }
        }
        assert!(steps > 1000, "{steps}");
    }

    /// A cave leads to the first lode that one can walk to, and its last step has the rock of
    /// the lode right beside it.
    #[test]
    fn ways_lay_lodes_bare() {
        let mut pack = Bundled::load();
        // Real lodes would lead the planner to other places than the goals below.
        pack.config.ores = None;
        let mut shown = [0; 3];
        for (world, caves) in pack.caves(0..9, |it| it.is_walkable) {
            for cave in caves {
                let spacing = world.rules.caves.as_ref().unwrap().0.spacing;
                let square =
                    cave.halls[0].column().div_euclid(IVec2::splat(spacing));
                let hall = cave.halls[0].0;
                // The first two are out of reach, one because of its distance.
                let goals = [
                    hall + IVec3::new(200, 0, 0),
                    hall + IVec3::new(0, -60, 20),
                    hall + IVec3::new(22, -4, 9),
                    hall + IVec3::new(-18, 5, 24),
                    hall + IVec3::new(5, -9, -30),
                ];
                let mut planner = Planner::new(&world, square).unwrap();
                let cave = planner.settle(|_| goals.to_vec()).unwrap();
                shown[cave.ways.len() - 1] += 1;
                for way in cave.ways.iter().skip(1) {
                    assert_eq!(way[0], cave.halls[0]);
                    let view = way.last().unwrap().0;
                    let goal = goals.iter().find(|&&goal| {
                        let away = goal - view;
                        away.y == 1 && away.xz().abs().element_sum() == 1
                    });
                    let goal = *goal.expect("a way that ends beside a lode");
                    assert!(!cave.is_hollow(goal) && cave.is_hollow(view));
                    let eaten = cave.cells().filter(|it| {
                        it.0.y == goal.y
                            && it.0.xz().distance_squared(goal.xz()) <= 16
                    });
                    // About half of a lode with a radius of four remains in the wall.
                    assert!(eaten.count() < 32);
                }
                for step in cave.ways.iter().flat_map(|way| way.windows(2)) {
                    assert!((step[1].0.y - step[0].0.y).abs() <= 1);
                }
            }
        }
        let [none, one, two] = shown;
        assert!(one + two >= 30 && none * 10 <= one + two, "{shown:?}");
    }

    /// Most caves that one can walk into lead to real ore, which nothing hides from the end of
    /// the way.
    #[test]
    fn ways_end_at_real_ore() {
        let pack = Bundled::load();
        let is_ore = |id| {
            let def = pack.registry.def(id).unwrap();
            ["base:ore-", "base:quartz-vein"]
                .iter()
                .any(|code| def.code.starts_with(code))
        };
        let [mut all, mut rich, mut copper] = [0; 3];
        for (world, caves) in pack.caves(0..9, |it| it.is_walkable) {
            let mut land = Land::new(&world);
            for cave in caves {
                all += 1;
                let mut codes = String::new();
                for way in cave.ways.iter().skip(1) {
                    let eyes = way.last().unwrap().0 + IVec3::Y;
                    let sides =
                        [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];
                    let mut shown = sides.map(|side| land.at(eyes + side));
                    shown.sort_by_key(|&id| !is_ore(id));
                    let def = pack.registry.def(shown[0]).unwrap();
                    assert!(is_ore(shown[0]), "{} at {eyes}", def.code);
                    codes += &def.code;
                }
                rich += u32::from(cave.ways.len() > 1);
                copper += u32::from(
                    codes.contains("copper") || codes.contains("malachite"),
                );
            }
        }
        assert!(all >= 30 && rich * 5 >= all * 3, "{rich} of {all}");
        assert!(copper >= 5, "{copper} with copper");
    }

    /// The rule for ores counts as soon as it is set, whatever anybody has asked before.
    #[test]
    fn the_rule_for_ores_moves_the_caves() {
        let pack = Bundled::load();
        let column = IVec2::new(-3, -24);
        let asked = pack.world(0).with_ores(Abundance::Scarce);
        let near = IVec2::splat(900);
        assert!(asked.caves_in(-near, near).count() > 0);
        asked.generate_column(column);
        let [old, new] = [asked, pack.world(0)].map(|world| {
            let world = world.with_ores(Abundance::Rich);
            let ways = world.caves_in(-near, near).map(|it| it.ways.clone());
            let ways = ways.collect::<Vec<_>>();
            (ways, world.generate_column(column))
        });
        assert!(old == new);
    }

    /// A cave with fewer halls than the pack wants is none at all, and there is nothing to
    /// find where the world has long ended.
    #[test]
    fn caves_keep_to_their_limits() {
        let mut pack = Bundled::load();
        let rules = pack.config.caves.as_mut().unwrap();
        (rules.halls, rules.depth) = (4..=5, 60);
        let world = pack.world(0);
        let near = IVec2::splat(1500);
        let halls = world.caves_in(-near, near).map(|it| it.halls.len());
        let halls: Vec<_> = halls.collect();
        assert!(halls.len() > 3 && halls.iter().all(|n| (4..=5).contains(n)));
        for far in [IVec2::MAX, IVec2::MIN] {
            assert_eq!(world.caves_in(far, far).count(), 0);
        }
    }

    /// There is enough rock between a cave and all water, the ground above and the floor of the
    /// world, and its own water is level and stays inside.
    #[test]
    fn caves_hold_tight() {
        let pack = Bundled::load();
        let blocks = &pack.registry;
        let fresh = pack.id("water-fresh");
        let mut wet = 0;
        for (world, caves) in pack.caves(20..26, |_| true) {
            let mut land = Land::new(&world);
            for cave in caves {
                let level = cave.water.unwrap_or(0);
                wet += u32::from(level > 0);
                let way = cave.ways.iter().flatten();
                assert!(way.map(|it| it.0.y).min().is_none_or(|y| y >= level));
                let mut tops: HashMap<IVec2, i32> = HashMap::new();
                for BlockPos(at) in cave.cells() {
                    assert!(at.y >= 8);
                    let block = land.at(at);
                    if at.y < level {
                        assert_eq!(block, fresh, "{at}");
                    } else {
                        assert!(!blocks.is_fluid(block), "{at}");
                    }
                    for side in [
                        IVec3::X,
                        IVec3::NEG_X,
                        IVec3::Z,
                        IVec3::NEG_Z,
                        IVec3::Y,
                    ] {
                        let next = at + side;
                        if !cave.is_hollow(next) {
                            let block = land.at(next);
                            assert!(!blocks.is_fluid(block), "{next}");
                        }
                    }
                    let top = tops.entry(at.xz()).or_insert(at.y);
                    *top = at.y.max(*top);
                }
                // Every third line stands for its neighbours.
                for (p, top) in tops {
                    if (p.x + p.y) % 3 != 0 {
                        continue;
                    }
                    let near = IRect {
                        min: p - 8,
                        max: p + 8,
                    };
                    for q in near.cells() {
                        let pos = BlockPos(q.extend(0).xzy());
                        let sites = world.terrain(pos.column());
                        let bed = sites.surfaces()[pos.local().column()];
                        assert!(
                            bed.water_depth() <= 0 || bed.y - top >= 8,
                            "{p}: {top} below {}",
                            bed.y
                        );
                    }
                }
            }
        }
        assert!(wet >= 6, "{wet}");
    }

    /// Ground water also fills the foot of a shaft that comes down from the sky, so nobody
    /// falls past the water into a dry hole.
    #[test]
    fn water_rises_into_open_shafts() {
        let pack = Bundled::load();
        let fresh = pack.id("water-fresh");
        for (seed, mouth) in
            [(6, IVec2::new(-878, -880)), (13, IVec2::new(-969, 968))]
        {
            let world = pack.world(seed);
            let cave = world.caves_in(mouth, mouth).next().expect("cave");
            let level = cave.water.expect("ground water");
            let mut land = Land::new(&world);
            let mut open = 0;
            for BlockPos(at) in cave.cells().filter(|it| it.0.y < level) {
                assert_eq!(land.at(at), fresh, "{at}");
                open += u32::from(cave.is_hollow(at.with_y(400)));
            }
            assert!(open > 0, "{mouth}");
        }
    }

    /// A cave takes only its own cells away. The holes that the land always had keep their
    /// water and their shape, and nothing hangs in the air above a mouth.
    #[test]
    fn the_rest_of_the_land_stays() {
        let pack = Bundled::load();
        for (world, caves) in pack.caves(3..6, |_| true) {
            let old = pack.uncut(world.rules.seed.0);
            assert!(
                old.caves_in(IVec2::splat(-999), IVec2::ONE)
                    .next()
                    .is_none()
            );
            let (mut land, mut uncut) = (Land::new(&world), Land::new(&old));
            for cave in caves {
                for column in cave.columns() {
                    let corner = (column * CHUNK_SIZE).extend(0).xzy();
                    for index in 0..COLUMN_CELLS {
                        let (x, _, z) = LocalIndex::from_column(index, 0).xyz();
                        let foot = corner + IVec3::new(x.into(), 0, z.into());
                        let ground = old.surface_height(foot.x, foot.z);
                        for y in 0..=ground {
                            let at = foot.with_y(y);
                            if !cave.is_hollow(at) {
                                let same = land.at(at) == uncut.at(at);
                                assert!(same, "{at} below {ground}");
                            }
                        }
                    }
                }
                for p in cave.openings() {
                    let y = world.surface_height(p.x, p.y);
                    let above = IVec3::new(p.x, y + 1, p.y);
                    assert!(cave.is_hollow(above));
                    // Nothing grows on the bare floor, and only ground water gets in.
                    if cave.water.is_none_or(|level| level <= above.y) {
                        assert_eq!(land.at(above), BlockId::AIR, "{above}");
                    }
                    assert_ne!(land.at(above - IVec3::Y), BlockId::AIR);
                }
                // Roots stand on whole ground.
                for column in cave.columns() {
                    for (root, _) in world.tree_roots(column) {
                        let ground = root.0 - IVec3::Y;
                        assert!(!cave.is_hollow(ground), "{ground}");
                        assert_ne!(land.at(ground), BlockId::AIR);
                    }
                }
            }
        }
    }

    /// The cells of a cave end at the natural ground, and the column that keeps them knows each
    /// one, but neither the rock around it nor the sky above a mouth.
    #[test]
    fn columns_know_the_cells_of_their_caves() {
        let pack = Bundled::load();
        let mut open = 0;
        for (world, caves) in pack.caves(3..6, |_| true) {
            for cave in caves {
                let own: HashSet<_> = cave.cells().map(|it| it.0).collect();
                let columns = cave.columns().into_iter();
                let natives: HashMap<_, _> =
                    columns.map(|it| (it, world.native(it))).collect();
                for &at in &own {
                    let ground = world.bare_surface(at.xz()).y;
                    assert!(at.y <= ground, "{at} above {ground}");
                    open += u32::from(at.y == ground);
                    for near in [IVec3::ZERO, IVec3::Y, IVec3::NEG_Y] {
                        let pos = BlockPos(at + near);
                        assert_eq!(
                            natives[&pos.column()].is_cave(pos),
                            own.contains(&pos.0),
                            "{pos:?}"
                        );
                    }
                }
            }
        }
        assert!(open > 100, "{open}");
    }

    /// Whoever looks ahead finds each square around exactly once, also beyond the origin.
    #[test]
    fn squares_around_a_column_are_known() {
        let world = Bundled::load().world(1);
        let spacing = world.rules.caves.as_ref().unwrap().0.spacing;
        let near = |center, reach| -> Vec<_> {
            world.cave_squares(center, reach).collect()
        };
        assert_eq!(near(IVec2::ZERO, 0), [IVec2::ZERO]);
        let around = near(IVec2::ZERO, 1);
        let [west, east] = [IVec2::new(-spacing, 0), IVec2::ZERO];
        let [north, both] = [IVec2::new(0, -spacing), IVec2::splat(-spacing)];
        assert_eq!(around, [both, north, west, east]);
        // There is nothing to plan beyond the walls.
        let far = world.cave_squares(IVec2::MAX, 9).count();
        assert_eq!(far, 0);
        let mut pack = Bundled::load();
        pack.config.caves = None;
        assert_eq!(pack.world(1).cave_squares(IVec2::ZERO, 9).count(), 0);
    }

    /// Mouths leave the origin alone, and no world begins in one.
    #[test]
    fn worlds_never_begin_in_a_mouth() {
        let pack = Bundled::load();
        let mut nearest = i32::MAX;
        for seed in 0..12 {
            let world = pack.world(seed);
            let spawn = world.spawn_point().floor().as_ivec3();
            let near = IVec2::splat(500);
            let around = spawn.xz() - near..spawn.xz() + near;
            for cave in world.caves_in(around.start, around.end) {
                for p in cave.openings() {
                    assert!(p != spawn.xz() && p != IVec2::ZERO);
                    nearest = nearest.min(p.distance_squared(spawn.xz()));
                }
            }
        }
        assert!(nearest < 250 * 250, "{nearest}");
    }

    /// Dripstone and crusts hold where they are, and grow only in caves.
    #[test]
    fn whatever_grows_in_a_cave_holds() {
        let pack = Bundled::load();
        let blocks = &pack.registry;
        let rules = pack.config.caves.as_ref().unwrap();
        let dripstone = rules.dripstone.as_ref().unwrap();
        let crust = rules.crust.unwrap().block;
        let kinds = [
            dripstone.stalactite.as_slice(),
            dripstone.stalagmite.as_slice(),
            &[crust],
        ];
        let mut counts = [0; 3];
        for (world, caves) in pack.caves(0..5, |_| true) {
            let mut land = Land::new(&world);
            for cave in caves {
                for BlockPos(at) in cave.cells() {
                    let block = land.at(at);
                    let kind = kinds.iter().position(|it| it.contains(&block));
                    let Some(kind) = kind else { continue };
                    counts[kind] += 1;
                    let below = land.at(at - IVec3::Y);
                    let above = land.at(at + IVec3::Y);
                    assert!(
                        blocks.is_attached(block, below.into(), Some(above)),
                        "{at}"
                    );
                    assert!(at.y >= cave.water.unwrap_or(0));
                }
            }
        }
        eprintln!("stalactites, stalagmites and crusts: {counts:?}");
        assert!(counts.iter().all(|&count| count > 100), "{counts:?}");
    }
}
