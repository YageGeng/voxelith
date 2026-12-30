//! Find places where people still live, and put their houses up on level floors.
use std::{borrow::Cow, sync::Arc};

use glam::{IVec2, Vec3Swizzles};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, COLUMN_CELLS, WORLD_HEIGHT,
};

use crate::{
    Generator, Settlements, WorldSeed,
    column::{ColumnCells, ColumnPass, Surface},
    config::{House, Lot, Settlement},
    trees::IRect,
};

/// One of the squares in the grid of one kind of settlement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct VillageSite {
    kind: usize,
    square: IVec2,
}

/// One house at its place in the world.
#[derive(Debug, Clone, Copy, TypedBuilder)]
struct Building {
    house: usize,
    turn: u8,
    area: IRect,
    /// The height of its floor, on which people stand.
    floor: i32,
}

/// A settlement that has found its place.
#[derive(Debug)]
pub(crate) struct Village {
    pub(crate) middle: IVec2,
    buildings: Vec<Building>,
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

impl IRect {
    /// Reach so much farther on every side.
    fn grown(self, by: i32) -> Self {
        Self {
            min: self.min - by,
            max: self.max + by,
        }
    }
}

impl Settlements {
    /// The most that the ground may rise from one end of a house to the other.
    const RISE: i32 = 3;
    /// No tree stands nearer to a house than this.
    const CLEARING: i32 = 2;
    /// The land that belongs to a house, around it and below its floor.
    pub const LAND: i32 = 4;
    const DEPTH: i32 = 8;
    /// The least distance between two kinds of settlements.
    const DISTANCE: i32 = 96;
}

impl Settlement {
    /// Choose one of the places that a square may have, with the turn of the whole settlement.
    fn place(
        &self,
        seed: WorldSeed,
        site: VillageSite,
        attempt: u32,
    ) -> (IVec2, u8) {
        let draw = seed.at(site.square, 0);
        let first = WorldSeed::SETTLEMENT
            + site.kind as u32 * WorldSeed::SETTLEMENT_KIND
            + 1
            + attempt * WorldSeed::SETTLEMENT_TRY;
        // The whole settlement stays inside of its square, so two of a kind never overlap.
        let room = u64::from((self.spacing - 2 * self.reach).cast_unsigned());
        let shift = [first, first + 1]
            .map(|channel| (draw.hash(channel) % room) as i32 + self.reach);
        let middle = site.square * self.spacing + IVec2::from(shift);
        (middle, (draw.hash(first + 2) % 4) as u8)
    }

    /// Tell which land a settlement at this place can take up.
    fn bounds(&self, middle: IVec2) -> IRect {
        IRect {
            min: middle,
            max: middle,
        }
        .grown(self.reach)
    }

    /// List the squares with a settlement that can reach into an area.
    fn squares(&self, area: IRect) -> impl Iterator<Item = IVec2> {
        let spacing = IVec2::splat(self.spacing);
        let start = area.min.div_euclid(spacing);
        let end = area.max.div_euclid(spacing);
        (start.y..=end.y)
            .flat_map(move |z| (start.x..=end.x).map(move |x| IVec2::new(x, z)))
    }
}

impl Generator {
    /// Visit every settlement with a house near an area.
    fn villages_near(
        &self,
        area: IRect,
    ) -> impl Iterator<Item = Arc<Village>> + '_ {
        self.villages_of(usize::MAX, area)
    }

    /// Visit only those of the first kinds. Every kind keeps clear of the ones before it, so
    /// nobody may ask for its own kind while it looks for a place.
    fn villages_of(
        &self,
        kinds: usize,
        area: IRect,
    ) -> impl Iterator<Item = Arc<Village>> + '_ {
        // The land around a house counts as well.
        let area = area.grown(Settlements::LAND);
        let all = self.rules().settlements.iter();
        let kinds =
            all.flat_map(move |it| it.kinds.iter().enumerate().take(kinds));
        kinds.flat_map(move |(kind, settlement)| {
            let sites = settlement.squares(area);
            let sites = sites.map(move |square| VillageSite { kind, square });
            sites.filter_map(move |site| {
                // Only the places that reach into the area count, and those before them. To
                // look at all the others would take far longer.
                let last = (0..settlement.tries).rfind(|&attempt| {
                    let seed = self.rules().seed;
                    let (middle, _) = settlement.place(seed, site, attempt);
                    settlement.bounds(middle).touches(area)
                });
                let village = self.village(site, last? + 1)?;
                let mut houses = village.buildings.iter();
                houses.any(|it| it.area.touches(area)).then_some(village)
            })
        })
    }

    /// Settle a square on the first good one of this many places, or find out that nobody
    /// lives on any of them. All columns agree about it, because everything comes from the
    /// seed and the bare terrain.
    fn village(&self, site: VillageSite, tries: u32) -> Option<Arc<Village>> {
        let settlements = self.rules().settlements.as_ref()?;
        let settlement = settlements.kinds.get(site.kind)?;
        let seed = self.rules().seed;
        let channel = WorldSeed::SETTLEMENT
            + site.kind as u32 * WorldSeed::SETTLEMENT_KIND;
        let empty = seed.at(site.square, 0).unit(channel)
            >= f64::from(settlement.chance);
        if empty {
            return None;
        }
        (0..tries).find_map(|attempt| {
            let village = self.villages.get_or_build((site, attempt), || {
                let place = settlement.place(seed, site, attempt);
                self.settle(settlements, site.kind, place).map(Arc::new)
            });
            village.as_ref().clone()
        })
    }

    /// Put all houses that are needed onto the land around a place, and the others where they
    /// fit.
    fn settle(
        &self,
        settlements: &Settlements,
        kind: usize,
        (middle, turn): (IVec2, u8),
    ) -> Option<Village> {
        let settlement = settlements.kinds.get(kind)?;
        // A world without any land to choose from begins at its origin.
        let bounds = settlement.bounds(middle);
        if bounds.contains(IVec2::ZERO) {
            return None;
        }
        let build = |lot: &Lot| {
            let house = settlements.houses.get(lot.house)?;
            let IRect { min, max } = lot.area(&settlements.houses, turn);
            let area = IRect {
                min: middle + min,
                max: middle + max,
            };
            let floor = self.level(area, house)?;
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
        let (needed, others): (Vec<_>, Vec<_>) =
            settlement.lots.iter().partition(|lot| lot.needed);
        for lot in needed {
            buildings.push(build(lot)?);
        }
        // Travellers do not put up their tents in front of a village.
        let alone = bounds.grown(Settlements::DISTANCE);
        if self.villages_of(kind, alone).next().is_some() {
            return None;
        }
        buildings.extend(others.into_iter().filter_map(build));
        Some(Village { middle, buildings })
    }

    /// Find the height of a floor on this land, or nothing where no house can stand.
    fn level(&self, area: IRect, house: &House) -> Option<i32> {
        let around = area.grown(Settlements::CLEARING);
        let border = self.rules().border;
        let inside =
            |p: IVec2| border.contains_block(BlockPos(p.extend(0).xzy()));
        if !inside(around.min) || !inside(around.max) {
            return None;
        }
        let (mut low, mut high) = (i32::MAX, i32::MIN);
        for column in around.columns() {
            let sites = self.terrain(column);
            let mut roots = sites.roots.iter();
            if roots.any(|root| around.contains(root.pos.xz())) {
                return None;
            }
            for (_, index) in area.cells_in(column * CHUNK_SIZE) {
                let surface = sites.surfaces().get(index)?;
                (low, high) = (low.min(surface.y), high.max(surface.y));
                if high - low > Settlements::RISE
                    || surface.sunk > 0
                    || surface.water_depth() > 0
                {
                    return None;
                }
            }
        }
        let [drawing, ..] = &house.turned;
        let floor = (low + high + 1).div_euclid(2) + 1;
        let fits = floor > house.buried as i32
            && floor + (drawing.height() as i32) < WORLD_HEIGHT;
        fits.then_some(floor)
    }

    /// Tell whether anybody lives on this land or right beside it.
    pub(crate) fn is_settled(&self, area: IRect) -> bool {
        self.villages_near(area).next().is_some()
    }

    /// Find out what in an area belongs to people who live there.
    fn estate_in(&self, area: IRect) -> Estate {
        let villages = self.villages_near(area);
        let lots = villages.flat_map(|village| {
            let lots = village.buildings.iter().map(|it| {
                let bottom = it.floor - Settlements::DEPTH;
                (it.area.grown(Settlements::LAND), bottom)
            });
            let lots = lots.filter(|(land, _)| land.touches(area));
            lots.collect::<Vec<_>>()
        });
        Estate(lots.collect())
    }

    /// Find out what in a column belongs to people who live there. This may have to look at
    /// a lot of terrain, so nobody should wait for it.
    pub fn estate(&self, column: IVec2) -> Estate {
        let min = column * CHUNK_SIZE;
        let max = min + CHUNK_SIZE - 1;
        self.estate_in(IRect { min, max })
    }

    /// Tell whether a cell belongs to people who live there, and is not for others to change.
    /// Whoever asks more than once should keep the [`Estate`] of the column.
    pub fn is_claimed(&self, pos: BlockPos) -> bool {
        let p = pos.0.xz();
        self.estate_in(IRect { min: p, max: p }).contains(pos)
    }

    /// Find the middle of the nearest settlement that traders tell the way to, unless it is
    /// right here or too far away for anybody to know. This can take a second in a new world.
    pub fn nearest_village(&self, from: IVec2) -> Option<IVec2> {
        /// How many squares away somebody still knows of it.
        const SQUARES: i32 = 2;
        let settlements = self.rules().settlements.as_ref()?;
        let known = settlements.kinds.iter().enumerate();
        let villages = known.filter(|(_, it)| it.known).filter_map(
            |(kind, settlement)| {
                let own = from.div_euclid(IVec2::splat(settlement.spacing));
                let away = |village: &Village| {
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
                        let site = VillageSite { kind, square };
                        let tries = settlement.tries;
                        let Some(village) = self.village(site, tries) else {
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

    /// List the settlements whose square lies this near, by the code of their kind, for
    /// statistics and scripts.
    pub fn villages(&self, radius: i32) -> impl Iterator<Item = (&str, IVec2)> {
        let all = self.rules().settlements.iter();
        let kinds = all.flat_map(|it| it.kinds.iter().enumerate());
        kinds.flat_map(move |(kind, settlement)| {
            let area = IRect {
                min: IVec2::splat(-radius),
                max: IVec2::splat(radius),
            };
            let sites = settlement.squares(area);
            let sites = sites.map(move |square| VillageSite { kind, square });
            let found =
                sites.filter_map(|site| self.village(site, settlement.tries));
            found.map(|it| (settlement.code.as_str(), it.middle))
        })
    }
}

impl ColumnPass<'_> {
    /// Build this column's share of all houses, over whatever has grown there. Returns the
    /// ground without the places that are built on.
    pub(super) fn build_villages<'s>(
        &self,
        surfaces: &'s [Surface],
        cells: &mut ColumnCells,
    ) -> Cow<'s, [Surface]> {
        let mut surfaces = Cow::Borrowed(surfaces);
        let Some(settlements) = &self.world.rules().settlements else {
            return surfaces;
        };
        let own = IRect {
            min: self.origin,
            max: self.origin + CHUNK_SIZE - 1,
        };
        for village in self.world.villages_near(own) {
            for building in &village.buildings {
                let house = settlements.houses.get(building.house);
                let house = house.expect("resolved house");
                let drawing = house.turned.get(usize::from(building.turn));
                let drawing = drawing.expect("one of four turns");
                for (p, index) in building.area.cells_in(self.origin) {
                    let ground =
                        surfaces.get(index).expect("horizontal cell").y;
                    let line = drawing.line(p - building.area.min);
                    let bottom = building.floor - house.buried as i32;
                    let mut built = false;
                    for (layer, block) in line.enumerate() {
                        let y = bottom + layer as i32;
                        let Some(block) = block else { continue };
                        let at = p - building.area.min;
                        let mut pairs = drawing.pairs.iter();
                        // No pair lies across the border of a column, where one half could be
                        // in memory without the other. Such a bed is missing as a whole.
                        let torn = pairs.any(|&(pair, half, way)| {
                            (pair, half) == (layer, at)
                                && !own.contains(p + way)
                        });
                        let block = if torn { BlockId::AIR } else { block };
                        // The lowest part of a floor never hangs in the air.
                        if !built && y < building.floor {
                            for y in ground + 1..y {
                                cells.put(
                                    Self::cell(y, index),
                                    settlements.foundation,
                                );
                            }
                        }
                        built = true;
                        cells.put(Self::cell(y, index), block);
                    }
                    if built {
                        // Nothing else may grow here, as in the mouth of a cave.
                        let surfaces = surfaces.to_mut();
                        if let Some(surface) = surfaces.get_mut(index) {
                            surface.sunk = surface.sunk.max(1);
                        }
                    }
                }
            }
        }
        surfaces
    }

    /// Address one cell of a vertical line. Houses only stand where all of them exist.
    fn cell(y: i32, index: usize) -> usize {
        y.max(0).cast_unsigned() as usize * COLUMN_CELLS + index
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, thread};

    use glam::IVec3;
    use voxelith_core::{Abundance, BlockId, CellState, ChunkCells, SEA_LEVEL};

    use super::*;
    use crate::tests::Bundled;

    /// The finished blocks around some houses, column by column.
    struct Land(HashMap<IVec2, Vec<ChunkCells>>);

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
        fn first(&self, code: &str) -> Arc<Village> {
            let settlements = self.rules().settlements.as_ref().unwrap();
            let kinds = &settlements.kinds;
            let kind = kinds.iter().position(|it| it.code == code).unwrap();
            (0..6)
                .flat_map(Self::ring)
                .find_map(|square| {
                    let site = VillageSite { kind, square };
                    self.village(site, kinds[kind].tries)
                })
                .expect(code)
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
            for code in ["camp", "village"] {
                let village = world.first(code);
                for building in &village.buildings {
                    let area = building.area;
                    let land = Land::of(&world, area.grown(1));
                    let house = &settlements.houses[building.house];
                    let drawing = &house.turned[usize::from(building.turn)];
                    let bottom = building.floor - house.buried as i32;
                    let mut found = 0;
                    for p in area.cells() {
                        let line = drawing.line(p - area.min);
                        for (y, block) in (bottom..).zip(line) {
                            let Some(block) = block else { continue };
                            let at = p.extend(y).xzy();
                            let name = &blocks.def(block).unwrap().code;
                            let place = format!("{} {at}", house.code);
                            let mut pairs = drawing.pairs.iter();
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
                            assert!(
                                blocks.is_attached(
                                    block,
                                    CellState::from(below),
                                    Some(above)
                                ),
                                "{place}: {name}"
                            );
                            let def = blocks.def(block).unwrap();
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
                let estate = world.estate(pos.column());
                assert_eq!(estate.contains(pos), claimed, "{pos:?}");
            }
            let area = building.area.grown(Settlements::LAND);
            assert!(world.ruins_near(area).next().is_none());
        }
        let all: Vec<_> = world.villages(2500).collect();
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

    /// People look for land away from the caves, whose places the rule for ores decides. It
    /// counts as soon as it is set, whatever anybody has asked before.
    #[test]
    fn the_rule_for_ores_moves_the_houses() {
        let pack = Bundled::load();
        let homes = |world: &Generator| -> Vec<_> {
            world.villages(1500).map(|(_, at)| at).collect()
        };
        // One camp of this world lies beside a cave that not every rule has.
        let asked = pack.world(24).with_ores(Abundance::Scarce);
        let scarce = homes(&asked);
        let old = homes(&asked.with_ores(Abundance::Rich));
        let new = homes(&pack.world(24).with_ores(Abundance::Rich));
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
        let near: Vec<[f64; 2]> = thread::scope(|scope| {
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
                                ["camp", "village"].map(|code| {
                                    let all = world.villages(2000);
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
        for (index, code) in ["camp", "village"].into_iter().enumerate() {
            let mut all: Vec<_> = near.iter().map(|it| it[index]).collect();
            all.sort_by(f64::total_cmp);
            let parts = [0, 10, 25, 50, 75, 90, 100];
            let parts = parts.map(|it| all[it * (all.len() - 1) / 100].round());
            eprintln!("from the spawn to the nearest {code}: {parts:?}");
            assert!(parts[5] < [900., 2500.][index], "{code}");
        }
    }
}
