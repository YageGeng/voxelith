//! Put up what is left of old buildings, each as a whole across all the columns it covers.
use glam::{IVec2, Vec2Swizzles, Vec3Swizzles};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, COLUMN_CELLS, WORLD_HEIGHT,
};

use crate::{
    Generator, WorldSeed,
    column::{ColumnCells, ColumnPass, Surface, SurfaceSite},
    config::{Part, Plan, Ruins},
    trees::IRect,
};

/// One ruin at its place in the world.
#[derive(TypedBuilder)]
pub(crate) struct Ruin<'a> {
    pub plan: &'a Plan,
    /// The whole plan, also where it leaves the ground open.
    pub area: IRect,
    /// How many quarters the plan is turned.
    turn: u8,
    pub rock: BlockId,
    bricks: BlockId,
    /// The highest ground, by which a cellar lies level under all of the house. Without one,
    /// every wall stands on its own ground.
    #[builder(default)]
    level: Option<i32>,
}

/// What the land has to say about a ruin on it.
struct Footing {
    rock: BlockId,
    bricks: BlockId,
    highest: i32,
}

impl Ruin<'_> {
    /// Find the cell of the plan that lies at a place inside of the area.
    fn cell(&self, p: IVec2) -> IVec2 {
        let IVec2 { x, y } = p - self.area.min;
        let last = self.plan.size - 1;
        match self.turn {
            0 => IVec2::new(x, y),
            1 => IVec2::new(y, last.y - x),
            2 => last - IVec2::new(x, y),
            _ => IVec2::new(last.x - y, x),
        }
    }
}

impl Ruins {
    /// The most that the ground may rise from one end of a ruin to the other.
    const RISE: i32 = 2;
    /// The deepest water in which some of the walls may stand.
    const DEPTH: i32 = 2;
    /// So many blocks at most are missing from the top of a wall.
    const LOST: u32 = 2;

    /// Pick one of the vessels that occur in this climate.
    fn vessel(&self, temperature: f32, draw: f64) -> Option<BlockId> {
        let vessels = self.vessels.iter();
        let suited = vessels.filter(|it| temperature <= it.max_temp);
        WorldSeed::weighted_pick(draw, suited.map(|it| (it.block, it.weight)))
    }
}

impl Generator {
    /// Visit every ruin whose plan reaches into an area.
    pub(crate) fn ruins_near(
        &self,
        area: IRect,
    ) -> impl Iterator<Item = Ruin<'_>> {
        let ruins = self.rules().ruins.as_ref();
        ruins.into_iter().flat_map(move |ruins| {
            let spacing = IVec2::splat(ruins.spacing);
            let start = area.min.div_euclid(spacing);
            let end = area.max.div_euclid(spacing);
            let squares = (start.y..=end.y).flat_map(move |z| {
                (start.x..=end.x).map(move |x| IVec2::new(x, z))
            });
            squares.filter_map(move |square| self.ruin(ruins, square, area))
        })
    }

    /// Settle the only candidate of a square, unless its plan stays out of the area.
    ///
    /// Everything comes from the seed and the bare terrain, so all columns agree about it.
    fn ruin<'a>(
        &self,
        ruins: &'a Ruins,
        square: IVec2,
        near: IRect,
    ) -> Option<Ruin<'a>> {
        let draw = self.rules().seed.at(square, 0);
        if draw.unit(WorldSeed::RUIN) >= f64::from(ruins.chance) {
            return None;
        }
        let plan = WorldSeed::weighted_pick(
            draw.unit(WorldSeed::RUIN_PLAN),
            ruins.plans.iter().map(|plan| (plan, plan.weight)),
        )?;
        let turn = (draw.hash(WorldSeed::RUIN_TURN) % 4) as u8;
        let size = if turn % 2 == 0 {
            plan.size
        } else {
            plan.size.yx()
        };
        // The whole plan stays inside of its square, so two ruins never overlap.
        let room = (IVec2::splat(ruins.spacing) - size).as_uvec2() + 1;
        let shift = [
            (WorldSeed::RUIN_JITTER[0], room.x),
            (WorldSeed::RUIN_JITTER[1], room.y),
        ]
        .map(|(channel, room)| (draw.hash(channel) % u64::from(room)) as i32);
        let min = square * ruins.spacing + IVec2::from(shift);
        let area = IRect {
            min,
            max: min + size - 1,
        };
        // A world without any land to choose from begins at its origin.
        if !area.touches(near) || area.contains(IVec2::ZERO) {
            return None;
        }
        let Footing {
            rock,
            bricks,
            highest,
        } = self.building_site(ruins, plan, area)?;
        let ruin = Ruin::builder().plan(plan).area(area).turn(turn);
        let ruin = ruin.level(plan.has_cellar().then_some(highest));
        Some(ruin.rock(rock).bricks(bricks).build())
    }

    /// Check the land of a ruin and find the rock that it is made of.
    fn building_site(
        &self,
        ruins: &Ruins,
        plan: &Plan,
        area: IRect,
    ) -> Option<Footing> {
        let rules = self.rules();
        let inside =
            |p: IVec2| rules.border.contains_block(BlockPos(p.extend(0).xzy()));
        if !inside(area.min) || !inside(area.max) {
            return None;
        }
        let middle = (area.min + area.max).div_euclid(IVec2::splat(2));
        let (mut low, mut high) = (i32::MAX, i32::MIN);
        let mut found = None;
        // A cellar would fill with water, and steps in the ground would open its walls.
        let [rise, depth] = if plan.has_cellar() {
            [1, 0]
        } else {
            [Ruins::RISE, Ruins::DEPTH]
        };
        for column in area.columns() {
            let sites = self.terrain(column);
            if sites.roots.iter().any(|root| area.contains(root.pos.xz())) {
                return None;
            }
            let origin = column * CHUNK_SIZE;
            for (p, index) in area.cells_in(origin) {
                let surface = sites.surfaces().get(index)?;
                // Walls would stand in the mouth of a cave.
                if surface.sunk > 0 {
                    return None;
                }
                (low, high) = (low.min(surface.y), high.max(surface.y));
                if high - low > rise || surface.water_depth() > depth {
                    return None;
                }
                if p == middle {
                    // The first rock below the soil or the bed of the water.
                    let pass = ColumnPass::new(self, column);
                    let rocks = &ruins.rocks;
                    let known =
                        |id: &BlockId| rocks.iter().any(|it| it.0 == *id);
                    let rock = pass.dig(index, surface.y, known);
                    found = rock.and_then(|id| {
                        rocks.iter().find(|it| it.0 == id).copied()
                    });
                }
            }
        }
        // The ground must be deep enough for the buried layers, and the sky high enough.
        let top = high + plan.height() as i32;
        let fits = low >= plan.buried as i32 && top < WORLD_HEIGHT;
        // People who still live here have cleared away everything old.
        let (rock, bricks) =
            found.filter(|_| fits && !self.is_settled(area))?;
        Some(Footing {
            rock,
            bricks,
            highest: high,
        })
    }

    /// Tell whether a place belongs to a building, also where nothing is left of it.
    pub fn is_built(&self, p: IVec2) -> bool {
        let area = IRect { min: p, max: p };
        self.is_settled(area) || self.ruins_near(area).next().is_some()
    }
}

impl ColumnPass<'_> {
    /// Build this column's share of all ruins around the trees, which came before them.
    pub(super) fn build_ruins(
        &self,
        surfaces: &[Surface],
        cells: &mut ColumnCells,
    ) {
        let Some(ruins) = &self.world.rules().ruins else {
            return;
        };
        let near = IRect {
            min: self.origin,
            max: self.origin + CHUNK_SIZE - 1,
        };
        for ruin in self.world.ruins_near(near) {
            for (p, index) in ruin.area.cells_in(self.origin) {
                let surface = surfaces.get(index).expect("horizontal cell");
                if let Some(site) = SurfaceSite::new(surface, index) {
                    self.build_line(ruins, &ruin, p, &site, cells);
                }
            }
        }
    }

    /// Build one vertical line of a ruin on the ground right below it.
    fn build_line(
        &self,
        ruins: &Ruins,
        ruin: &Ruin<'_>,
        p: IVec2,
        site: &SurfaceSite<'_>,
        cells: &mut ColumnCells,
    ) {
        let rules = self.world.rules();
        let buried = ruin.plan.buried;
        let place = ruin.cell(p);
        let Some((top, highest)) = ruin.plan.top(place) else {
            return;
        };
        // Only walls crumble. Whatever stands on one keeps it whole.
        let lost = if highest.is_wall() {
            let draw = rules.seed.at(p, 0);
            (0..Ruins::LOST)
                .take_while(|&n| {
                    draw.unit(WorldSeed::RUIN_DECAY + n)
                        < f64::from(ruins.decay)
                })
                .count()
        } else {
            0
        };
        // Nothing crumbles below the ground.
        let end = (top + 1).saturating_sub(lost).max(buried);
        let wet = site.surface.water_depth() > 0;
        // Steps would be too high to climb if they followed the ground above them. Whatever
        // lies beside the house still rests on that.
        let level = ruin.level.filter(|_| {
            let mut below = ruin.plan.line(place).take(buried);
            below.any(|part| part.is_some())
        });
        let raised = level.map_or(0, |level| level - site.surface.y);
        let ground =
            site.ground + raised.cast_unsigned() as usize * COLUMN_CELLS;
        for (layer, part) in ruin.plan.line(place).enumerate().take(end) {
            // Nothing but walls stands in the water.
            let Some(part) = part.filter(|part| !wet || part.is_wall()) else {
                continue;
            };
            let cell = (ground + (layer + 1) * COLUMN_CELLS)
                .checked_sub(buried * COLUMN_CELLS)
                .expect("checked depth of the ground");
            let old = cells.at(cell);
            // A tree keeps all of its cells, and nothing floats above them.
            let free = layer < buried
                || old == BlockId::AIR
                || old == rules.layers.ice
                || rules.layers.is_water(old);
            if !free {
                break;
            }
            let draw = rules.seed.at(p, (cell / COLUMN_CELLS) as i32);
            let unit = draw.unit(WorldSeed::RUIN_PART);
            let block = match part {
                Part::Rock => Some(ruin.rock),
                Part::Bricks => Some(ruin.bricks),
                Part::Masonry if unit < f64::from(ruins.bricks) => {
                    Some(ruin.bricks)
                },
                Part::Masonry => Some(ruin.rock),
                Part::Water => Some(rules.layers.fresh_water),
                Part::Hollow => Some(BlockId::AIR),
                Part::Vessel => ruins.vessel(site.surface.temperature, unit),
                Part::Block(looks) => {
                    let turn = draw.hash(WorldSeed::RUIN_PART) % 4;
                    looks.get(turn as usize).copied()
                },
            };
            if let Some(block) = block {
                cells.put(cell, block);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{BTreeMap, HashMap, HashSet},
        thread,
    };

    use super::*;
    use crate::tests::Bundled;
    use glam::{DVec3, IVec3};
    use voxelith_core::{
        CELL_COUNT, CellState, ChunkCells, LocalIndex, SEA_LEVEL, WorldBorder,
    };

    impl IRect {
        /// Reach so far from the origin on every side.
        fn around(radius: i32) -> Self {
            Self {
                min: IVec2::splat(-radius),
                max: IVec2::splat(radius - 1),
            }
        }

        /// Find the place in the middle.
        fn middle(self) -> IVec2 {
            (self.min + self.max).div_euclid(IVec2::splat(2))
        }
    }

    impl Generator {
        /// Read the bare terrain of one place.
        fn surface(&self, p: IVec2) -> Surface {
            let pos = BlockPos(p.extend(0).xzy());
            self.terrain(pos.column()).surfaces()[pos.local().column()]
        }
    }

    /// The finished blocks around a ruin, column by column.
    struct Land(HashMap<IVec2, Vec<ChunkCells>>);

    impl Land {
        /// Generate the columns of an area, all of them in one world.
        fn of(world: &Generator, area: IRect) -> Self {
            Self(
                area.columns()
                    .map(|p| (p, world.generate_column(p).into()))
                    .collect(),
            )
        }

        /// Read a cell of the new world.
        fn cell(&self, p: IVec2, y: i32) -> CellState {
            let pos = BlockPos(p.extend(y).xzy());
            self.0[&pos.column()][pos.chunk().0.y.cast_unsigned() as usize]
                .cell(pos.local())
        }
    }

    /// Whichever column comes first, and whether its neighbours come at all, a ruin that
    /// crosses their seams is the same, and its walls go on without a gap.
    #[test]
    fn every_column_builds_the_same_ruin() {
        let pack = Bundled::load();
        let world = pack.world(3);
        let mut counts = HashSet::new();
        for ruin in world.ruins_near(IRect::around(900)) {
            let columns: Vec<_> = ruin.area.columns().collect();
            if columns.len() == 1 || counts.contains(&columns.len()) {
                continue;
            }
            counts.insert(columns.len());
            let whole = Land::of(&world, ruin.area);
            for &column in &columns {
                // This world has never seen any of the neighbours.
                let alone: Vec<_> =
                    pack.world(3).generate_column(column).into();
                assert!(alone == whole.0[&column], "{column}");
            }
            for p in ruin.area.cells() {
                // At least the lowest block of a wall this high stays.
                let line = ruin.plan.line(ruin.cell(p));
                let walls = line.skip(ruin.plan.buried).map_while(|it| it);
                let height = walls.filter(|it| it.is_wall()).count();
                if height <= Ruins::LOST as usize {
                    continue;
                }
                let foot = whole.cell(p, world.surface(p).y + 1).block;
                assert!([ruin.rock, ruin.bricks].contains(&foot), "{p}");
            }
        }
        assert_eq!(counts, HashSet::from([2, 4]));
    }

    /// Ruins only stand on fairly even ground without trees or deep water, everything in
    /// them has something to rest on, and only walls stand in the water.
    #[test]
    fn ruins_suit_their_place() {
        let pack = Bundled::load();
        let soil = pack.id("bony-soil");
        let [mut vessels, mut wet] = [0; 2];
        for seed in 1..=3 {
            let world = pack.world(seed);
            for ruin in world.ruins_near(IRect::around(1000)) {
                let land = Land::of(&world, ruin.area);
                let places = ruin.area.cells().map(|p| (p, world.surface(p)));
                let places: Vec<_> = places.collect();
                let heights = places.iter().map(|(_, it)| it.y);
                let (low, high) =
                    (heights.clone().min().unwrap(), heights.max().unwrap());
                assert!(high - low <= 2, "{low} {high}");
                for column in ruin.area.columns() {
                    let sites = world.terrain(column);
                    let mut roots = sites.roots.iter().map(|it| it.pos.xz());
                    assert!(!roots.any(|p| ruin.area.contains(p)));
                }
                for (p, surface) in places {
                    let depth = surface.water_depth();
                    assert!(depth <= 2);
                    wet += u32::from(depth > 0);
                    for y in surface.y..=surface.y + 8 {
                        let [below, cell, above] =
                            [-1, 0, 1].map(|dy| land.cell(p, y + dy));
                        let block = cell.occupant();
                        assert!(
                            pack.registry.is_attached(
                                block,
                                below,
                                Some(above.block)
                            ),
                            "{:?} at {p}, {y}",
                            pack.registry.def(block).unwrap().code
                        );
                        let ruins = pack.config.ruins.as_ref().unwrap();
                        let mut kinds = ruins.vessels.iter();
                        let vessel = kinds.any(|it| it.block == block);
                        vessels += u32::from(vessel);
                        assert!(depth <= 0 || !vessel && block != soil);
                    }
                }
            }
        }
        assert!(vessels > 50 && wet > 50, "{vessels} {wet}");
    }

    /// A cellar is level under uneven ground, so every step of its stairs is one block high.
    #[test]
    fn cellars_are_level() {
        let pack = Bundled::load();
        let mut uneven = 0;
        for seed in 0..=3 {
            let world = pack.world(seed);
            for ruin in world.ruins_near(IRect::around(1500)) {
                let Some(level) = ruin.level else { continue };
                let land = Land::of(&world, ruin.area);
                let lowest = ruin.area.cells().map(|p| world.surface(p).y);
                uneven += u32::from(lowest.min() < Some(level));
                let bottom = level - ruin.plan.buried as i32 + 1;
                for p in ruin.area.cells() {
                    let line = ruin.plan.line(ruin.cell(p));
                    let line = (bottom..=level).zip(line);
                    for (y, part) in line {
                        let Some(part) = part else { continue };
                        let block = land.cell(p, y).block;
                        let empty = block == BlockId::AIR;
                        let hollow = matches!(part, Part::Hollow);
                        assert_eq!(empty, hollow, "{seed}: {p}, {y}");
                    }
                }
            }
        }
        assert!(uneven > 3, "{uneven}");
    }

    /// A ruin gives way to every tree, and changes nothing that is not on its own land.
    #[test]
    fn ruins_leave_the_trees_alone() {
        let mut pack = Bundled::load();
        // Outcrops are the only decoration that needs several places at once.
        pack.config.layers.outcrops = Box::default();
        let world = pack.world(5);
        pack.config.ruins = None;
        let bare = pack.world(5);
        let is_tree = |id| world.is_wood(id) || world.rules().trees.is_leaf(id);
        let mut shaded = 0;
        for ruin in world.ruins_near(IRect::around(1200)) {
            let [new, old] = [&world, &bare].map(|it| Land::of(it, ruin.area));
            for p in ruin.area.columns().flat_map(|column| {
                let min = column * CHUNK_SIZE;
                let max = min + CHUNK_SIZE - 1;
                IRect { min, max }.cells()
            }) {
                let ground = world.surface(p).y;
                for y in ground - 4..ground + 24 {
                    let [new, old] = [&new, &old].map(|it| it.cell(p, y));
                    if is_tree(old.block) || is_tree(new.block) {
                        assert_eq!(new.block, old.block, "{p}, {y}");
                        shaded += u32::from(ruin.area.contains(p));
                    }
                    let other = world.ruins_near(IRect { min: p, max: p });
                    assert!(new == old || other.count() == 1, "{p}, {y}");
                }
            }
        }
        assert!(shaded > 0);
    }

    /// Vessels follow their weights, and those of the far north stay where it is cold.
    #[test]
    fn vessels_follow_the_climate() {
        let pack = Bundled::load();
        let ruins = pack.config.ruins.as_ref().unwrap();
        for (temperature, expected) in [
            (0., [22, 18, 18, 14, 10, 10, 40]),
            (0.1, [22, 18, 18, 14, 10, 10, 0]),
        ] {
            const DRAWS: u32 = 10_000;
            let mut found: HashMap<_, u32> = HashMap::new();
            for i in 0..DRAWS {
                let draw = f64::from(i) / f64::from(DRAWS);
                let vessel = ruins.vessel(temperature, draw).unwrap();
                *found.entry(vessel).or_default() += 1;
            }
            let themes = [
                "seeds", "grain", "forage", "ore", "tools", "farming", "arctic",
            ];
            let sum: u32 = expected.iter().sum();
            for (theme, weight) in themes.into_iter().zip(expected) {
                let vessel = pack.id(&format!("cracked-vessel-{theme}"));
                let count = found.get(&vessel).copied().unwrap_or_default();
                let share = weight * DRAWS / sum;
                assert!(count.abs_diff(share) <= 1, "{theme}: {count}");
            }
        }
    }

    /// A ruin is of the rock that lies below it, also where a pool has been carved into the
    /// layers above.
    #[test]
    fn walls_are_of_the_rock_below() {
        let mut pack = Bundled::load();
        let config = pack.config.clone();
        let ruins = pack.config.ruins.take().unwrap();
        let known: Vec<_> = ruins.rocks.iter().map(|it| it.0).collect();
        let mut pools = 0;
        // Hardly any ruin stands in a raised pool.
        for seed in 5..=7 {
            let border = WorldBorder::DEFAULT_RADIUS;
            let world = Generator::new(seed, border, config.clone());
            let bare = pack.world(seed);
            for ruin in world.ruins_near(IRect::around(1200)) {
                let p = ruin.area.middle();
                let surface = world.surface(p);
                pools += usize::from(surface.pool_depth > 0);
                let land = Land::of(&bare, IRect { min: p, max: p });
                let line = (0..=surface.y).rev();
                let mut line = line.map(|y| land.cell(p, y).block);
                let rock = line.find(|id| known.contains(id));
                assert_eq!(rock, Some(ruin.rock), "{p}");
            }
        }
        assert!(pools > 0);
    }

    /// The smallest worlds have no land to choose from and begin at the origin. Nothing ever
    /// stands there, even where every other place belongs to a ruin.
    #[test]
    fn small_worlds_begin_beside_the_ruins() {
        let mut pack = Bundled::load();
        // The shipped rules would put a broken corner onto the origin of this world.
        let world = Generator::new(152_423, 7, pack.config.clone());
        assert!(!world.is_built(IVec2::ZERO));
        let y = world.surface_height(0, 0).max(SEA_LEVEL - 1) + 1;
        let origin = DVec3::new(0.5, f64::from(y), 0.5);
        assert_eq!(world.spawn_point(), origin);
        let ruins = pack.config.ruins.as_mut().unwrap();
        ruins.chance = 1.;
        ruins.spacing = 32;
        for seed in 0..20 {
            let world = Generator::new(seed, 7, pack.config.clone());
            assert!(!world.is_built(IVec2::ZERO), "{seed}");
            let spawn = world.spawn_point().floor().as_ivec3();
            assert!(!world.is_built(spawn.xz()), "{seed}: {spawn}");
        }
    }

    /// Each of the four directions shows every cell of a plan exactly once.
    #[test]
    fn plans_turn_as_a_whole() {
        let pack = Bundled::load();
        let ruins = pack.config.ruins.as_ref().unwrap();
        for plan in &ruins.plans {
            let mut corners = HashSet::new();
            for turn in 0..4 {
                let min = IVec2::new(-7, 40);
                let size = [plan.size, plan.size.yx()][usize::from(turn % 2)];
                let area = IRect {
                    min,
                    max: min + size - 1,
                };
                let ruin = Ruin::builder().plan(plan).area(area).turn(turn);
                let ruin = ruin.rock(BlockId(1)).bricks(BlockId(2)).build();
                let cells = ruin.area.cells().map(|p| ruin.cell(p));
                let cells: HashSet<_> = cells.collect();
                let all = IRect {
                    min: IVec2::ZERO,
                    max: plan.size - 1,
                };
                assert_eq!(cells, all.cells().collect(), "{}", plan.code);
                // A mirrored building would show every cell as well.
                let [right, down] = [IVec2::X, IVec2::Y]
                    .map(|way| ruin.cell(min + way) - ruin.cell(min));
                assert_eq!(right.perp_dot(down), 1, "{}", plan.code);
                corners.insert(ruin.cell(min));
            }
            let own = [0, plan.size.x - 1]
                .map(|x| [0, plan.size.y - 1].map(|y| IVec2::new(x, y)));
            let own: HashSet<_> = own.into_iter().flatten().collect();
            assert_eq!(corners, own, "{}", plan.code);
        }
    }

    /// One ruin that stands on dry land, for the measurements below.
    #[derive(TypedBuilder)]
    struct Found {
        seed: i64,
        at: IVec3,
        plan: String,
        rock: BlockId,
        landform: u8,
        cold: bool,
    }

    /// What one world has shown.
    #[derive(Default, TypedBuilder)]
    #[builder(field_defaults(default))]
    struct Tally {
        ruins: Vec<Found>,
        in_water: usize,
        vessels: Vec<BlockId>,
        /// Places looked at, and how many of them are dry.
        places: u32,
        dry: u32,
        /// How far it is to a ruin from dry land and from the spawn.
        walks: Vec<f64>,
        starts: Vec<f64>,
    }

    impl Tally {
        const RADIUS: i32 = 2496;
        /// Nobody has counted the ruins beyond the edge.
        const MARGIN: i32 = 500;

        /// Look at the middle of one world, and at a strip of its far north.
        fn of(pack: &Bundled, seed: i64) -> Self {
            let world = pack.world(seed);
            let mut tally = Self::builder().build();
            let mut middles = Vec::new();
            for ruin in world.ruins_near(IRect::around(Self::RADIUS)) {
                middles.push(ruin.area.middle());
                tally.add(pack, &world, seed, &ruin);
            }
            let nearest = |p: IVec2| {
                let away = middles.iter().map(|it| it.distance_squared(p));
                f64::from(away.min().unwrap_or(i32::MAX)).sqrt()
            };
            let step = 128;
            for p in IRect::around(Self::RADIUS / step).cells() {
                let p = p * step;
                tally.places += 1;
                if world.surface(p).y < SEA_LEVEL {
                    continue;
                }
                tally.dry += 1;
                if p.abs().max_element() < Self::RADIUS - Self::MARGIN {
                    tally.walks.push(nearest(p));
                }
            }
            let spawn = world.spawn_point().floor().as_ivec3().xz();
            tally.starts.push(nearest(spawn));
            tally
        }

        /// Note one ruin and the vessels in it.
        fn add(
            &mut self,
            pack: &Bundled,
            world: &Generator,
            seed: i64,
            ruin: &Ruin<'_>,
        ) {
            let p = ruin.area.middle();
            let surface = world.surface(p);
            if surface.y < SEA_LEVEL {
                self.in_water += 1;
                return;
            }
            self.ruins.push(
                Found::builder()
                    .seed(seed)
                    .at(IVec3::new(p.x, surface.y, p.y))
                    .plan(ruin.plan.code.clone())
                    .rock(ruin.rock)
                    .landform(surface.landform)
                    .cold(surface.temperature <= 0.)
                    .build(),
            );
            let ruins = pack.config.ruins.as_ref().unwrap();
            for column in ruin.area.columns() {
                for chunk in world.generate_column(column) {
                    // Most chunks have nothing but rock or air.
                    let kinds = ruins.vessels.iter().map(|it| it.block);
                    let palette = chunk.storage.palette();
                    if kinds.clone().all(|it| !palette.contains(&it)) {
                        continue;
                    }
                    let all = (0..CELL_COUNT as u16).map(LocalIndex);
                    let all = all.map(|index| chunk.get(index));
                    self.vessels.extend(
                        all.filter(|id| kinds.clone().any(|it| it == *id)),
                    );
                }
            }
        }
    }

    /// Measure how far apart the ruins of real worlds are, and what they hold.
    #[test]
    #[ignore = "takes half a minute in release mode"]
    fn ruins_are_neither_rare_nor_common() {
        let pack = Bundled::load();
        let tallies: Vec<_> = thread::scope(|scope| {
            let jobs: Vec<_> = (0..4)
                .map(|worker| {
                    let pack = &pack;
                    let seeds = (1..=20).filter(move |it| it % 4 == worker);
                    scope.spawn(move || {
                        seeds.map(|it| Tally::of(pack, it)).collect::<Vec<_>>()
                    })
                })
                .collect();
            jobs.into_iter().flat_map(|it| it.join().unwrap()).collect()
        });
        let ruins: Vec<_> = tallies.iter().flat_map(|it| &it.ruins).collect();
        let sum = |of: fn(&Tally) -> u32| tallies.iter().map(of).sum::<u32>();
        let side = 2. * f64::from(Tally::RADIUS) / 1000.;
        let dry = f64::from(sum(|it| it.dry)) / f64::from(sum(|it| it.places));
        let area = side * side * tallies.len() as f64 * dry;
        let density = ruins.len() as f64 / area;
        let wet: usize = tallies.iter().map(|it| it.in_water).sum();
        eprintln!(
            "{} ruins on {area:.0} km² of land, {density:.1} per km² or one in \
             every {:.0} blocks, and {wet} more in the water",
            ruins.len(),
            1000. / density.sqrt()
        );
        for (name, of) in [
            ("land", (|it| &it.walks) as fn(&Tally) -> &Vec<f64>),
            ("the spawn", |it| &it.starts),
        ] {
            let mut all: Vec<_> = tallies.iter().flat_map(of).collect();
            all.sort_by(|a, b| a.total_cmp(b));
            let mean = all.iter().copied().sum::<f64>() / all.len() as f64;
            let parts = [0, 10, 25, 50, 75, 90, 100];
            let parts = parts.map(|it| all[it * (all.len() - 1) / 100].round());
            eprintln!("from {name} to the nearest: mean {mean:.0}, {parts:?}");
        }
        let code = |id| pack.registry.def(id).unwrap().code.as_str();
        let count = |names: &mut dyn Iterator<Item = &str>| {
            let mut counts = BTreeMap::<_, u32>::new();
            names.for_each(|it| *counts.entry(it.to_owned()).or_default() += 1);
            counts
        };
        let vessels: Vec<_> =
            tallies.iter().flat_map(|it| &it.vessels).collect();
        eprintln!(
            "plans {:?}\nrocks {:?}\nvessels {:?}",
            count(&mut ruins.iter().map(|it| it.plan.as_str())),
            count(&mut ruins.iter().map(|it| code(it.rock))),
            count(&mut vessels.iter().map(|&&it| code(it)))
        );
        let content = Bundled::pack();
        let copper = content.items.id("base:copper-nugget").unwrap();
        let copper = vessels.iter().filter_map(|&&id| {
            let loot = content.blocks.def(id)?.mining.loot.as_ref()?;
            let mut all = loot.entries.iter().zip(loot.chances());
            let (entry, chance) = all.find(|(it, _)| it.item == copper)?;
            let sum = entry.count.start() + entry.count.end();
            Some(chance * f32::from(sum) / 2.)
        });
        let copper = copper.sum::<f32>() / ruins.len() as f32;
        eprintln!("{copper:.2} copper nuggets in one ruin");
        for (index, form) in (0..).zip(&pack.config.landforms) {
            for cold in [false, true] {
                let here = ruins
                    .iter()
                    .filter(|it| (it.landform, it.cold) == (index, cold));
                eprintln!(
                    "{} (cold: {cold}): {}",
                    form.code,
                    here.clone().count()
                );
                for it in here.take(6) {
                    let IVec3 { x, y, z } = it.at;
                    eprintln!("  seed {}: {x} {y} {z} {}", it.seed, it.plan);
                }
            }
        }
        assert!((250. ..=350.).contains(&(1000. / density.sqrt())));
    }
}
