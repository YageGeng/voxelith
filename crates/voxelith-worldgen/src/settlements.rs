//! Find places where people still live, and put their houses up on level floors.
use std::{
    borrow::Cow,
    sync::{Arc, OnceLock},
};

use glam::{IVec2, Vec3Swizzles};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockId, BlockPos, ColumnPos, WORLD_HEIGHT};

use crate::{
    Generator, Settlements, WorldSeed,
    area::{IRect, Turn},
    column::{ColumnCells, ColumnPass, Surface},
    config::{House, Lot, Settlement},
    footing::Footing,
};

/// One of the squares in the grid of one kind of settlement, by the number of the kind.
pub(crate) type PlotKey = (usize, IVec2);

/// Everything that is known about such a square: the places that it offers, in the order in
/// which people look at them. A square where nobody wants to live has none.
pub(crate) struct Plot {
    places: Box<[Place]>,
}

/// One of these places.
struct Place {
    middle: IVec2,
    /// How the whole settlement is turned.
    turn: Turn,
    /// Whoever lives here, as soon as somebody has looked at the land.
    colony: OnceLock<Option<Arc<Colony>>>,
}

/// One house at its place in the world.
#[derive(Debug, Clone, Copy, TypedBuilder)]
struct Building {
    house: usize,
    turn: Turn,
    area: IRect,
    /// The height of its floor, on which people stand.
    floor: i32,
}

/// A settlement that has found its place, which is a village as well as a lone camp.
#[derive(Debug)]
pub(crate) struct Colony {
    middle: IVec2,
    buildings: Vec<Building>,
}

impl Colony {
    /// Tell whether one of the houses stands within an area or right beside it, so that some of
    /// its land belongs to the people there.
    pub(crate) fn claims(&self, area: IRect) -> bool {
        let area = area.grown(Settlements::LAND);
        self.buildings.iter().any(|it| it.area.touches(area))
    }
}

/// The land around some houses, which only the people there may change.
#[derive(Debug, Clone, Default)]
pub struct Estate(Box<[(IRect, i32)]>);

impl Estate {
    /// Tell whether a cell belongs to it. The sky does, but not the rock far below.
    pub fn contains(&self, pos: BlockPos) -> bool {
        let p = pos.0.xz();
        let mut lots = self.0.iter();
        lots.any(|(land, bottom)| land.contains(p) && pos.0.y >= *bottom)
    }
}

impl Settlements {
    /// Houses have level floors, which a step or a dug foundation evens out.
    const FOOTING: Footing = Footing {
        rise: 3,
        depth: 0,
        clearing: 2,
    };
    /// The land that belongs to a house, around it and below its floor.
    pub const LAND: i32 = 4;
    const DEPTH: i32 = 8;
    /// The least distance between two kinds of settlements.
    const DISTANCE: i32 = 96;
}

impl Settlement {
    /// Draw all places of a square, unless nobody wants to live there.
    fn plot(&self, seed: WorldSeed, (kind, square): PlotKey) -> Plot {
        let draw = seed.at(square, 0);
        let first =
            WorldSeed::SETTLEMENT + kind as u32 * WorldSeed::SETTLEMENT_KIND;
        let empty = draw.unit(first) >= f64::from(self.chance);
        let tries = if empty { 0 } else { self.tries };
        let IRect { min, max } = self.middles(square);
        let places = (0..tries).map(|attempt| {
            let first = first + 1 + attempt * WorldSeed::SETTLEMENT_TRY;
            let middle = IVec2::new(
                draw.between(first, [min.x, max.x]),
                draw.between(first + 1, [min.y, max.y]),
            );
            Place {
                middle,
                turn: Turn::new(draw.hash(first + 2)),
                colony: OnceLock::new(),
            }
        });
        Plot {
            places: places.collect(),
        }
    }

    /// Tell where the middle of the settlement of a square can be. The whole of it stays inside
    /// of its square, so two of a kind never overlap.
    fn middles(&self, square: IVec2) -> IRect {
        let corner = square * self.spacing;
        IRect {
            min: corner + self.reach,
            max: corner + self.spacing - self.reach - 1,
        }
    }

    /// Tell which land a settlement at this place can take up.
    fn bounds(&self, middle: IVec2) -> IRect {
        IRect::at(middle).grown(self.reach)
    }
}

impl Generator {
    /// Visit every settlement with a house whose land reaches into an area.
    pub(crate) fn colonies_near(
        &self,
        area: IRect,
    ) -> impl Iterator<Item = Arc<Colony>> + '_ {
        let all = self.rules().settlements.iter();
        all.flat_map(move |all| self.colonies_of(&all.kinds, area))
    }

    /// Visit only those of the first kinds. Every kind keeps clear of the ones before it, so
    /// nobody may ask for its own kind while it looks for a place.
    fn colonies_of<'a>(
        &'a self,
        kinds: &'a [Settlement],
        area: IRect,
    ) -> impl Iterator<Item = Arc<Colony>> + 'a {
        let land = area.grown(Settlements::LAND);
        kinds
            .iter()
            .enumerate()
            .flat_map(move |(kind, settlement)| {
                let squares = land.squares(settlement.spacing);
                squares.filter_map(move |square| {
                    let plot = self.plot(settlement, (kind, square));
                    // Only the places that reach into the area count, and those before them. To
                    // look at all the others would take far longer.
                    let last = plot.places.iter().rposition(|place| {
                        settlement.bounds(place.middle).touches(land)
                            && self.reaches(settlement, place, land)
                    });
                    let colony =
                        self.colony(kind, plot.places.get(..=last?)?)?;
                    colony.claims(area).then_some(colony)
                })
            })
    }

    /// Tell whether any house of a settlement at this place would reach into an area. The
    /// corners between them are wide.
    fn reaches(
        &self,
        settlement: &Settlement,
        place: &Place,
        area: IRect,
    ) -> bool {
        let settlements = self.rules().settlements.as_ref();
        settlements.is_some_and(|all| {
            settlement.lots.iter().any(|lot| {
                let IRect { min, max } = lot.area(&all.houses, place.turn);
                let house = IRect {
                    min: place.middle + min,
                    max: place.middle + max,
                };
                house.touches(area)
            })
        })
    }

    /// Share the places of a square, so nobody has to draw them again.
    fn plot(&self, settlement: &Settlement, key: PlotKey) -> Arc<Plot> {
        let seed = self.rules().seed;
        self.plots.get_or_build(key, || settlement.plot(seed, key))
    }

    /// Settle on the first good one of these places, or find out that nobody lives on any of
    /// them. All columns agree about it, because everything comes from the seed and the bare
    /// terrain.
    fn colony(&self, kind: usize, places: &[Place]) -> Option<Arc<Colony>> {
        places.iter().find_map(|place| {
            let settle = || self.settle(kind, place).map(Arc::new);
            place.colony.get_or_init(settle).as_ref().map(Arc::clone)
        })
    }

    /// Put all houses that are needed onto the land around a place, and the others where they
    /// fit.
    fn settle(&self, kind: usize, place: &Place) -> Option<Colony> {
        let settlements = self.rules().settlements.as_ref()?;
        let settlement = settlements.kinds.get(kind)?;
        let &Place { middle, turn, .. } = place;
        // A world without any land to choose from begins at its origin, which must not lie on
        // the land of others either.
        let bounds = settlement.bounds(middle);
        if bounds.grown(Settlements::LAND).contains(IVec2::ZERO) {
            return None;
        }
        let build = |lot: &Lot| {
            let house = settlements.houses.get(lot.house)?;
            let IRect { min, max } = lot.area(&settlements.houses, turn);
            let area = IRect {
                min: middle + min,
                max: middle + max,
            };
            let floor = self.floor(area, house)?;
            Some(
                Building::builder()
                    .house(lot.house)
                    .turn(lot.turned(turn))
                    .area(area)
                    .floor(floor)
                    .build(),
            )
        };
        let mut buildings = Vec::with_capacity(settlement.lots.len());
        // Look at what is needed first, so that most bad places cost little.
        for lot in settlement.lots.iter().filter(|lot| lot.needed) {
            buildings.push(build(lot)?);
        }
        // Travellers do not put up their tents in front of a village.
        let alone = bounds.grown(Settlements::DISTANCE);
        let earlier = settlements.kinds.get(..kind)?;
        if self.colonies_of(earlier, alone).next().is_some() {
            return None;
        }
        let others = settlement.lots.iter().filter(|lot| !lot.needed);
        buildings.extend(others.filter_map(build));
        Some(Colony { middle, buildings })
    }

    /// Find the height of a floor on this land, or nothing where no house can stand.
    fn floor(&self, area: IRect, house: &House) -> Option<i32> {
        let (low, high) = Settlements::FOOTING.find(self, area)?.into_inner();
        let floor = (low + high + 1).div_euclid(2) + 1;
        let fits = floor > house.buried as i32
            && floor + (house.height() as i32) < WORLD_HEIGHT;
        fits.then_some(floor)
    }

    /// Tell whether anybody lives on this land or so near that some of it belongs to them.
    pub(crate) fn is_settled(&self, area: IRect) -> bool {
        self.colonies_near(area).next().is_some()
    }

    /// Find out what in a column belongs to people who live there. This may have to look at
    /// a lot of terrain, so nobody should wait for it, and whoever asks more than once should
    /// keep the answer.
    pub fn estate(&self, column: ColumnPos) -> Estate {
        // Nobody lives beyond the border, where the numbers may not have room for a square.
        if !self.rules().border.contains_column(column) {
            return Estate::default();
        }
        let area = IRect::column(column);
        let mut lots = Vec::new();
        for colony in self.colonies_near(area) {
            lots.extend(colony.buildings.iter().filter_map(|it| {
                let land = it.area.grown(Settlements::LAND);
                let bottom = it.floor - Settlements::DEPTH;
                land.touches(area).then_some((land, bottom))
            }));
        }
        Estate(lots.into())
    }

    /// Find the middle of the nearest settlement that traders tell the way to, unless it is
    /// right here or too far away for anybody to know. This can take a second in a new world.
    pub fn nearest_village(&self, from: IVec2) -> Option<IVec2> {
        /// How many squares away somebody still knows of it.
        const SQUARES: i32 = 2;
        let rules = self.rules();
        let settlements = rules.settlements.as_ref()?;
        // Nobody asks from beyond the border, where the numbers may not have room for this.
        if !rules.border.contains_block(BlockPos::level(from)) {
            return None;
        }
        let known = settlements.kinds.iter().enumerate();
        let villages = known.filter(|(_, it)| it.known).filter_map(
            |(kind, settlement)| {
                let own = from.div_euclid(IVec2::splat(settlement.spacing));
                let away = |village: &Colony| {
                    (village.middle - from).as_dvec2().length_squared()
                };
                let mut best: Option<(f64, IVec2)> = None;
                for ring in 0..=SQUARES {
                    // Nothing in this ring can be nearer than its inner edge.
                    let edge = f64::from((ring - 1).max(0))
                        * f64::from(settlement.spacing);
                    if best.is_some_and(|(least, _)| least <= edge * edge) {
                        break;
                    }
                    for square in Self::ring(ring).map(|at| own + at) {
                        // Its middle keeps away from the edges, so many squares cannot have
                        // a nearer one. To look at all of them would take far longer.
                        let room = settlement.middles(square);
                        let gap = from.clamp(room.min, room.max) - from;
                        let least = gap.as_dvec2().length_squared();
                        if best.is_some_and(|(near, _)| near <= least) {
                            continue;
                        }
                        let plot = self.plot(settlement, (kind, square));
                        let Some(village) = self.colony(kind, &plot.places)
                        else {
                            continue;
                        };
                        let bounds = settlement.bounds(village.middle);
                        let next = away(&village);
                        if !bounds.contains(from)
                            && best.is_none_or(|(least, _)| next < least)
                        {
                            best = Some((next, village.middle));
                        }
                    }
                }
                best
            },
        );
        let nearest = villages.min_by(|a, b| a.0.total_cmp(&b.0));
        nearest.map(|(_, middle)| middle)
    }
}

impl ColumnPass<'_> {
    /// Build this column's share of all houses of its settlements, over whatever has grown
    /// there. Returns the ground, on which the places below a house are marked.
    pub(super) fn build_houses<'s>(
        &self,
        colonies: &[Arc<Colony>],
        surfaces: &'s [Surface],
        cells: &mut ColumnCells,
    ) -> Cow<'s, [Surface]> {
        let mut surfaces = Cow::Borrowed(surfaces);
        let Some(settlements) = &self.world.rules().settlements else {
            return surfaces;
        };
        let own = IRect::column(BlockPos::level(self.origin).column());
        for building in colonies.iter().flat_map(|it| &it.buildings) {
            let house = settlements.houses.get(building.house);
            let house = house.expect("resolved house");
            let turned = house.turned(building.turn);
            let bottom = building.floor - house.buried as i32;
            for (p, index) in building.area.cells_in(self.origin) {
                let ground = surfaces.get(index).expect("horizontal cell").y;
                let line = turned.drawing.line(p - building.area.min);
                let mut parts = (bottom..)
                    .zip(line)
                    .filter_map(|(y, block)| Some((y, block?)))
                    .peekable();
                let Some(&(lowest, _)) = parts.peek() else {
                    continue;
                };
                // The lowest part of a floor never hangs in the air.
                if lowest < building.floor {
                    for y in ground + 1..lowest {
                        let cell = ColumnCells::index(y, index);
                        cells.put(cell, settlements.foundation);
                    }
                }
                for (y, block) in parts {
                    cells.put(ColumnCells::index(y, index), block);
                }
                let surface = surfaces.to_mut().get_mut(index);
                surface.expect("horizontal cell").built = true;
            }
            // No pair lies across the border of a column, where one half could be in memory
            // without the other. Such a bed is missing as a whole.
            for &(layer, at, way) in &turned.pairs {
                let p = building.area.min + at;
                if own.contains(p) && !own.contains(p + way) {
                    let index = BlockPos::level(p).local().column();
                    let cell = ColumnCells::index(bottom + layer as i32, index);
                    cells.put(cell, BlockId::AIR);
                }
            }
        }
        surfaces
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, thread};
    use voxelith_core::CHUNK_SIZE;

    use glam::IVec3;
    use voxelith_core::{
        Abundance, CellState, ChunkCells, SEA_LEVEL, WorldBorder,
    };

    use super::*;
    use crate::tests::Bundled;

    /// The finished blocks around some houses, column by column.
    struct Land(HashMap<ColumnPos, Vec<ChunkCells>>);

    impl Land {
        /// Generate the columns of an area, all of them in one world.
        fn of(world: &Generator, area: IRect) -> Self {
            let columns =
                area.columns().map(|p| (p, world.generate_column(p).into()));
            Self(columns.collect())
        }

        /// Read one block. There is nothing above and below the world.
        fn at(&self, p: IVec3) -> BlockId {
            let pos = BlockPos(p);
            if !pos.in_world() {
                return BlockId::AIR;
            }
            let layer = pos.chunk().0.y.cast_unsigned() as usize;
            self.0[&pos.column()][layer].get(pos.local())
        }
    }

    impl Generator {
        /// Find the first settlement of a kind around the origin, with its houses.
        fn first(&self, code: &str) -> Arc<Colony> {
            let settlements = self.rules().settlements.as_ref().unwrap();
            let kinds = &settlements.kinds;
            let kind = kinds.iter().position(|it| it.code == code).unwrap();
            (0..6)
                .flat_map(Self::ring)
                .find_map(|square| {
                    let plot = self.plot(&kinds[kind], (kind, square));
                    self.colony(kind, &plot.places)
                })
                .expect(code)
        }

        /// List the settlements whose square lies this near, by the code of their kind.
        fn colonies(&self, radius: i32) -> impl Iterator<Item = (&str, IVec2)> {
            let settlements = self.rules().settlements.as_ref().unwrap();
            let kinds = settlements.kinds.iter().enumerate();
            kinds.flat_map(move |(kind, settlement)| {
                let near = IRect::at(IVec2::ZERO).grown(radius);
                let squares = near.squares(settlement.spacing);
                squares.filter_map(move |square| {
                    let plot = self.plot(settlement, (kind, square));
                    let colony = self.colony(kind, &plot.places)?;
                    Some((settlement.code.as_str(), colony.middle))
                })
            })
        }

        /// Tell whether a cell belongs to people who live there.
        fn is_claimed(&self, pos: BlockPos) -> bool {
            self.estate(pos.column()).contains(pos)
        }
    }

    /// Every house is whole: nothing in it would fall off, both halves of a door or a trader
    /// belong together, and nobody has to climb over a step at the walls.
    #[test]
    fn houses_are_whole() {
        let pack = Bundled::load();
        let blocks = &pack.registry;
        let settlements = pack.config.settlements.clone().unwrap();
        for seed in 1..=4 {
            let world = pack.world(seed);
            for code in ["camp", "hamlet", "village"] {
                let village = world.first(code);
                for building in &village.buildings {
                    let area = building.area;
                    let land = Land::of(&world, area.grown(1));
                    let house = &settlements.houses[building.house];
                    let turned = house.turned(building.turn);
                    let (drawing, pairs) = (&turned.drawing, &turned.pairs);
                    let bottom = building.floor - house.buried as i32;
                    let mut found = 0;
                    for p in area.cells() {
                        let line = drawing.line(p - area.min);
                        for (y, block) in (bottom..).zip(line) {
                            let Some(block) = block else { continue };
                            let at = p.extend(y).xzy();
                            let name = &blocks.def(block).unwrap().code;
                            let place = format!("{} {at}", house.code);
                            let mut pairs = pairs.iter();
                            let size = IVec2::splat(CHUNK_SIZE);
                            let torn = pairs.any(|&(pair, half, way)| {
                                let here =
                                    (y - bottom).cast_unsigned() as usize;
                                (pair, half) == (here, p - area.min)
                                    && p.div_euclid(size)
                                        != (p + way).div_euclid(size)
                            });
                            if torn {
                                assert_eq!(land.at(at), BlockId::AIR);
                                continue;
                            }
                            assert_eq!(land.at(at), block, "{place} {name}");
                            let below = land.at(at - IVec3::Y);
                            let above = land.at(at + IVec3::Y);
                            let def = blocks.def(block).unwrap();
                            // Signs hang on the wall behind them.
                            let held = def.back().map_or_else(
                                || {
                                    let below = CellState::from(below);
                                    blocks.is_attached(
                                        block,
                                        below,
                                        Some(above),
                                    )
                                },
                                |side| {
                                    let wall = land.at(at + side.normal());
                                    blocks.leans(block, wall)
                                },
                            );
                            assert!(held, "{place}: {name}");
                            if let Some(half) = def.partner() {
                                let other = at + half.side.normal();
                                assert_eq!(
                                    land.at(other),
                                    half.block,
                                    "{place}: {name}"
                                );
                                found += 1;
                            }
                            if y == building.floor - 1 {
                                let solid = blocks.def(below).unwrap();
                                assert!(solid.solid, "{place} on {below:?}");
                            }
                        }
                    }
                    assert!(found > 0, "{}", house.code);
                }
            }
        }
    }

    /// People keep the land around their houses, but not the sky of their neighbours nor the
    /// rock far below. Nobody else builds there, and no world begins there.
    #[test]
    fn land_around_houses_is_claimed() {
        let world = Bundled::load().world(3);
        let village = world.first("village");
        assert!(village.buildings.len() >= 3);
        for building in &village.buildings {
            let IRect { min, max } = building.area;
            for (p, y, claimed) in [
                (min, building.floor, true),
                (max, building.floor + 40, true),
                (min - Settlements::LAND, building.floor, true),
                (max, building.floor - Settlements::DEPTH, true),
                (max, building.floor - Settlements::DEPTH - 1, false),
            ] {
                let pos = BlockPos(p.extend(y).xzy());
                assert_eq!(world.is_claimed(pos), claimed, "{pos:?}");
            }
            let area = building.area.grown(Settlements::LAND);
            assert!(world.ruins_near(area).next().is_none());
        }
        let all: Vec<_> = world.colonies(2500).collect();
        for (i, (kind, one)) in all.iter().enumerate() {
            let others = all.iter().skip(i + 1).filter(|it| it.0 != *kind);
            for (_, other) in others {
                let apart = (one - other).abs().max_element();
                assert!(apart > Settlements::DISTANCE, "{one} and {other}");
            }
        }
        let far = village.middle + 200;
        assert!(!world.is_claimed(BlockPos(far.extend(SEA_LEVEL + 9).xzy())));
        // Whoever asks from there is told the way here, and whoever is here to another one.
        let nearest = world.nearest_village(village.middle + 60);
        assert_eq!(nearest, Some(village.middle));
        assert_ne!(world.nearest_village(village.middle), nearest);
        for seed in 0..8 {
            let world = Bundled::load().world(seed);
            let spawn = world.spawn_point().floor().as_ivec3();
            assert!(!world.is_claimed(BlockPos(spawn)), "{seed}");
            assert!(!world.is_claimed(BlockPos(IVec3::ZERO)), "{seed}");
        }
    }

    /// The smallest worlds begin at the origin, where everybody may build. The land around a
    /// house keeps away from there as well, not only the house.
    #[test]
    fn nobody_owns_the_origin() {
        let pack = Bundled::load();
        // A house would stand less than five cells from the origin of these worlds.
        for seed in [35_216, 35_949, 36_307] {
            let world = pack.world(seed);
            let origin = BlockPos(IVec3::Y * SEA_LEVEL);
            assert!(!world.is_claimed(origin), "{seed}");
            assert!(!world.is_built(IVec2::ZERO), "{seed}");
        }
    }

    /// Nobody lives beyond the border, and whoever asks for a place there gets an answer.
    #[test]
    fn there_are_no_houses_beyond_the_numbers() {
        let world = Bundled::load().world(1);
        for x in [i32::MIN, i32::MIN + 1, i32::MAX - 1, i32::MAX] {
            for far in [IVec2::splat(x), IVec2::new(x, 0), IVec2::new(0, x)] {
                assert!(!world.is_built(far));
                assert!(world.nearest_village(far).is_none());
                assert!(world.estate(ColumnPos(far)).0.is_empty());
            }
        }
        let edge = WorldBorder::DEFAULT_RADIUS - 1;
        for far in [IVec2::splat(edge), IVec2::splat(-edge)] {
            let column = BlockPos::level(far).column();
            assert!(!world.is_built(far) && world.estate(column).0.is_empty());
            world.nearest_village(far);
        }
    }

    /// People look for land away from the caves, whose places the rule for ores decides. It
    /// counts as soon as it is set, whatever anybody has asked before.
    #[test]
    fn the_rule_for_ores_moves_the_houses() {
        let pack = Bundled::load();
        let homes = |world: &Generator| -> Vec<_> {
            world.colonies(1500).map(|(_, at)| at).collect()
        };
        // One camp of this world lies beside a cave that not every rule has.
        let asked = pack.world(16).with_ores(Abundance::Scarce);
        let scarce = homes(&asked);
        let old = homes(&asked.with_ores(Abundance::Rich));
        let new = homes(&pack.world(16).with_ores(Abundance::Rich));
        assert_eq!(old, new);
        assert_ne!(scarce, new);
    }

    /// A house in the middle of two columns is the same whichever of them comes first.
    #[test]
    fn columns_agree_about_settlements() {
        let pack = Bundled::load();
        let village = pack.world(5).first("village");
        let area = village.buildings[0].area.grown(CHUNK_SIZE);
        let columns: Vec<_> = area.columns().collect();
        let (one, other) = (pack.world(5), pack.world(5));
        let first: Vec<_> =
            columns.iter().map(|&p| one.generate_column(p)).collect();
        for (&column, first) in columns.iter().zip(first).rev() {
            let again = other.generate_column(column);
            assert!(again == first, "{column}");
        }
    }

    /// Measure how far people have to walk to somebody who trades with them.
    #[test]
    #[ignore = "takes a minute in release mode"]
    fn settlements_are_within_reach() {
        const SEEDS: i64 = 100;
        let pack = Bundled::load();
        let near: Vec<[f64; 3]> = thread::scope(|scope| {
            let jobs: Vec<_> = (0..8)
                .map(|worker| {
                    let pack = &pack;
                    let seeds = (1..=SEEDS).filter(move |it| it % 8 == worker);
                    scope.spawn(move || {
                        seeds
                            .map(|seed| {
                                let world = pack.world(seed);
                                let spawn = world.spawn_point();
                                let spawn = spawn.floor().as_ivec3().xz();
                                ["camp", "hamlet", "village"].map(|code| {
                                    let all = world.colonies(2000);
                                    let all = all.filter(|it| it.0 == code);
                                    let away = all.map(|(_, at)| {
                                        (at - spawn).as_dvec2().length()
                                    });
                                    away.fold(f64::INFINITY, f64::min)
                                })
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            jobs.into_iter().flat_map(|it| it.join().unwrap()).collect()
        });
        for (index, code) in
            ["camp", "hamlet", "village"].into_iter().enumerate()
        {
            let mut all: Vec<_> = near.iter().map(|it| it[index]).collect();
            all.sort_by(f64::total_cmp);
            let parts = [0, 10, 25, 50, 75, 90, 100];
            let parts = parts.map(|it| all[it * (all.len() - 1) / 100].round());
            eprintln!("from the spawn to the nearest {code}: {parts:?}");
            assert!(parts[5] < [900., 1600., 2500.][index], "{code}");
        }
    }
}
