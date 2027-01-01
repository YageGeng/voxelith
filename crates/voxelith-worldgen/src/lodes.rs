//! Put ore into the rock, one whole lode at a time across all the columns that it covers.
use std::{
    cmp::Reverse,
    collections::BinaryHeap,
    sync::{Arc, OnceLock},
};

use glam::{IVec2, IVec3, Vec3Swizzles};
use typed_builder::TypedBuilder;
use voxelith_core::{
    Abundance, BlockId, BlockPos, OreSign, Reading, SEA_LEVEL, WORLD_HEIGHT,
};

use crate::{
    Generator, WorldSeed,
    area::IRect,
    cache::LruCache,
    column::{ColumnCells, ColumnPass, Surface, SurfaceSite},
    config::{Formation, Host, LodePlace, LodeShape, Ore, OreId, Ores},
    seed::{NoisePatch, PositionSeed},
};

/// Which ore each block of the registry consists of, by the number of the block.
#[derive(Default)]
pub(crate) struct OreBlocks(Vec<Option<OreId>>);

/// Where an ore gathers.
pub(crate) struct OreField {
    /// Everything about an ore draws from a seed of its own, so no other one can move it.
    seed: WorldSeed,
    patch: NoisePatch,
    /// Moves the noise, which is zero at its origin for every seed. Without it no world would
    /// have a field where its players begin.
    shift: IVec2,
}

/// The place where a rule may put one lode.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct LodeSite {
    ore: OreId,
    formation: u16,
    middle: IVec2,
}

/// One ore in a lode.
struct Part {
    ore: OreId,
    /// How much of the lode consists of it.
    fill: f32,
    /// How far the draws for its grades move towards the best one.
    skew: f32,
}

/// One lode at its place in the world.
#[derive(TypedBuilder)]
pub(crate) struct Lode {
    /// What the lode is made of, apart from its inclusions.
    pub ore: OreId,
    /// Always in a rock that can hold the ore.
    pub center: IVec3,
    /// The whole shape, also where other rock interrupts it.
    pub area: IRect,
    /// The cells of this shape, counted from the middle.
    cells: Box<[IVec3]>,
    /// The ore itself, followed by whatever is included in it.
    parts: Box<[Part]>,
    /// The places above the ore where stones may lie on the ground.
    stones: Box<[IVec2]>,
}

impl<'a> FromIterator<&'a Ores> for OreBlocks {
    /// Note all blocks of these ores. The first ore keeps a block that several of them name.
    fn from_iter<I: IntoIterator<Item = &'a Ores>>(ores: I) -> Self {
        let mut all = Self::default();
        let kinds = ores.into_iter().flat_map(|ores| &ores.kinds);
        for (id, ore) in (0..).map(OreId).zip(kinds) {
            let blocks = ore.hosts.iter().flat_map(|host| &host.blocks);
            for block in blocks.flatten() {
                let index = usize::from(block.0);
                if index >= all.0.len() {
                    all.0.resize(index + 1, None);
                }
                if let Some(owner) = all.0.get_mut(index) {
                    owner.get_or_insert(id);
                }
            }
        }
        all
    }
}

impl OreBlocks {
    /// Find the ore in a block.
    fn get(&self, block: BlockId) -> Option<OreId> {
        self.0.get(usize::from(block.0)).copied().flatten()
    }
}

impl OreField {
    /// How far the noise moves along each axis. That is many wavelengths of any field.
    const SHIFT: [i32; 2] = [0, 1 << 20];

    /// Tell how rich a place is. Any place will do, even one that no world reaches.
    fn density(&self, p: IVec2) -> f32 {
        self.patch.intensity(p.wrapping_add(self.shift))
    }
}

impl Ores {
    /// Give each ore a field that depends on its code but not on its place in the list.
    pub(crate) fn seeded(self, seed: WorldSeed) -> Ores<OreField> {
        let kinds = self.kinds.into_iter().map(|ore| {
            let seed = seed.named(&ore.code);
            let patch = NoisePatch::new(seed, WorldSeed::ORE_FIELD, ore.field);
            let draw = seed.at(IVec2::ZERO, 0);
            let shift = WorldSeed::ORE_SHIFT
                .map(|channel| draw.between(channel, OreField::SHIFT));
            let shift = shift.into();
            Ore::builder()
                .code(ore.code)
                .hosts(ore.hosts)
                .grades(ore.grades)
                .deepening(ore.deepening)
                .field(OreField { seed, patch, shift })
                .stones(ore.stones)
                .floor(ore.floor)
                .formations(ore.formations)
                .inclusion(ore.inclusion)
                .strike(ore.strike)
                .build()
        });
        Ores {
            crystals: self.crystals,
            kinds: kinds.collect(),
        }
    }
}

impl Ores<OreField> {
    /// Look up one of the ores.
    fn get(&self, id: OreId) -> Option<&Ore<OreField>> {
        self.kinds.get(usize::from(id.0))
    }

    /// List all ores with their IDs.
    fn iter(&self) -> impl Iterator<Item = (OreId, &Ore<OreField>)> {
        (0..).map(OreId).zip(&self.kinds)
    }
}

impl Ore<OreField> {
    /// Find what a rock is to this ore, if it can hold any.
    fn host(&self, rock: BlockId) -> Option<&Host> {
        self.hosts.iter().find(|host| host.rock == rock)
    }

    /// Recognize the blocks of this ore in any rock.
    fn owns(&self, block: BlockId) -> bool {
        let blocks = self.hosts.iter().flat_map(|host| &host.blocks);
        blocks.flatten().any(|id| *id == block)
    }

    /// Tell whether a cell of a lode belongs to the share that consists of ore.
    fn fills(&self, p: IVec3, fill: f32) -> bool {
        Self::is_filled(&self.draw(p), fill)
    }

    /// Mix the place of a cell once for everything that this ore draws there.
    fn draw(&self, p: IVec3) -> PositionSeed {
        self.field.seed.at(p.xz(), p.y)
    }

    /// Do the same as [`Self::fills`] with the draw of the cell.
    fn is_filled(draw: &PositionSeed, fill: f32) -> bool {
        draw.unit(WorldSeed::ORE_FILL) < f64::from(fill)
    }

    /// Choose the block for one cell of this rock.
    fn block(
        &self,
        host: &Host,
        draw: &PositionSeed,
        skew: f32,
        crystals: f32,
    ) -> Option<BlockId> {
        let unit = draw.unit(WorldSeed::ORE_GRADE);
        let unit = unit + (1. - unit) * f64::from(skew);
        let grades = self.grades.iter().copied().enumerate();
        let grade = WorldSeed::weighted_pick(unit, grades)?;
        let best = host.blocks.len() - 1;
        let looks = host.blocks.get(grade.min(best))?;
        let has_crystals =
            draw.unit(WorldSeed::ORE_CRYSTAL) < f64::from(crystals);
        looks.get(usize::from(has_crystals)).copied()
    }
}

impl Formation {
    /// Draw the place of the only candidate of a square.
    fn middle(&self, square: IVec2, draw: &PositionSeed) -> IVec2 {
        let shift = WorldSeed::LODE_JITTER
            .map(|channel| draw.between(channel, [0, self.spacing - 1]));
        square * self.spacing + IVec2::from(shift)
    }
}

impl LodeShape {
    /// The most that a vein rises or falls along its way.
    const SLOPE: f64 = 0.25;

    /// List the cells of one lode around its middle.
    fn cells(self, height: i32, draw: &PositionSeed) -> Vec<IVec3> {
        let (Self::Disc(span) | Self::Vein(span)) = self;
        let size = draw.between(WorldSeed::LODE_SIZE, span);
        let mut cells = self.form(size, height);
        if let Self::Vein(_) = self {
            let turn = draw.unit(WorldSeed::LODE_TURN);
            let way = glam::DVec2::from_angle(turn * std::f64::consts::PI);
            // Every step enters a new cell.
            let way = way / way.abs().max_element();
            let slope = draw.unit(WorldSeed::LODE_SLOPE) * 2. - 1.;
            let way = way.extend(slope * Self::SLOPE).xzy();
            for cell in &mut cells {
                let step = (way * f64::from(cell.x)).round().as_ivec3();
                *cell = step + IVec3::Y * cell.y;
            }
        }
        cells
    }
}

impl Lode {
    /// Stones lie on the ground where the ore is at most so deep in the rock.
    const SIGNED_DEPTH: i32 = 10;
    /// So much soil at most covers the rock at a place that is worth a closer look.
    const SOIL: i32 = 8;
    /// The fewest and the most places with stones above one lode.
    const STONES: [i32; 2] = [1, 4];
}

impl Generator {
    /// List the ores of this world with their codes.
    pub fn ores(&self) -> impl Iterator<Item = (OreId, &str)> {
        let ores = self.rules().ores.iter().flat_map(Ores::iter);
        ores.map(|(id, ore)| (id, ore.code.as_str()))
    }

    /// Tell how rich the land is in an ore, from zero to one in the middle of a field.
    ///
    /// The lodes draw against this very number. Neither the rules of a world nor the lodes
    /// in the topmost rock change it.
    pub fn ore_density(&self, ore: OreId, p: IVec2) -> f32 {
        let ores = self.rules().ores.as_ref();
        let ore = ores.and_then(|ores| ores.get(ore));
        ore.map_or(0., |ore| ore.field.density(p))
    }

    /// Tell what a prospecting pick can learn about a place, the richest ore first.
    ///
    /// The odds come from the same density and the same rules as the lodes. They know
    /// nothing of the rock, which players have to judge themselves.
    #[expect(
        clippy::cast_sign_loss,
        reason = "both a density and its odds begin at zero"
    )]
    pub fn prospect(&self, p: IVec2) -> Reading {
        let ores = self.rules().ores.iter().flat_map(Ores::iter);
        let sign = |(id, ore): (_, &Ore<_>)| {
            let density = self.ore_density(id, p);
            let odds = f64::from(density) * ore.strike;
            let sign = OreSign {
                ore: ore.code.clone(),
                density: (density * 100.).round() as u8,
                odds: (odds * 10_000.).round() as u16,
            };
            let shows = ore.strike > 0. && density >= OreSign::FAINT;
            shows.then_some(sign)
        };
        let mut signs: Vec<_> = ores.filter_map(sign).collect();
        signs.sort_by_key(|sign| Reverse(sign.density));
        Reading { pos: p, signs }
    }

    /// Name the ore that a block consists of, which also covers those that nobody can
    /// prospect for.
    pub fn ore_in(&self, block: BlockId) -> Option<&str> {
        let rules = self.rules();
        let ore = rules.ores.as_ref()?.get(rules.ore_blocks.get(block)?)?;
        Some(&ore.code)
    }

    /// Visit every lode that reaches into an area, in an order that all columns share.
    pub(crate) fn lodes_near(
        &self,
        area: IRect,
    ) -> impl Iterator<Item = Arc<Lode>> {
        let ores = self.rules().ores.iter().flat_map(Ores::iter);
        let rules = ores.flat_map(|(id, ore)| {
            let formations = (0..).zip(&ore.formations);
            formations.map(move |(i, rule)| (id, ore, i, rule))
        });
        let lodes = rules.flat_map(move |(id, ore, formation, rule)| {
            let reach = rule.shape.reach();
            let near = area.grown(reach);
            near.squares(rule.spacing).filter_map(move |square| {
                let draw = ore.field.seed.at(square, i32::from(formation));
                let middle = rule.middle(square, &draw);
                // Most lodes of the surroundings stay out of this column, which is much
                // faster to find out than the density.
                if !near.contains(middle)
                    || !self.has_lode(id, rule, middle, &draw)
                {
                    return None;
                }
                let site = LodeSite {
                    ore: id,
                    formation,
                    middle,
                };
                let build = || self.lode(site, rule, &draw).map(Arc::new);
                self.lodes.get_or_build(site, build)
            })
        });
        lodes.filter(move |lode| lode.area.touches(area))
    }

    /// List a cell of ore in the middle of every lode around the first hall of a cave. The pack
    /// puts the ores first that people need most, and so does this list.
    pub(crate) fn cave_goals(&self, near: IRect) -> Vec<IVec3> {
        let middle = (near.min + near.max) / 2;
        let mut lodes: Vec<_> = self.lodes_near(near).collect();
        lodes.sort_by_key(|lode| {
            (lode.ore.0, lode.center.xz().distance_squared(middle))
        });
        let ores = self.rules().ores.as_ref();
        let ore_in = |lode: Arc<Lode>| {
            let (ore, part) = (ores?.get(lode.ore)?, lode.parts.first()?);
            let cells = lode.cells.iter().map(|p| p + lode.center);
            let cells = cells.filter(|at| ore.fills(*at, part.fill));
            // Another rock may reach into the lode, but hardly ever into the first cells, so
            // nobody has to sort all the others.
            let mut nearest: BinaryHeap<_> = cells
                .enumerate()
                .map(|(i, at)| (at.distance_squared(lode.center), i, at))
                .map(|(away, i, at)| Reverse((away, i, at.to_array())))
                .collect();
            std::iter::from_fn(|| nearest.pop())
                .map(|Reverse((_, _, at))| IVec3::from(at))
                .find(|at| ore.host(self.bare_line(at.xz()).at(at.y)).is_some())
        };
        lodes.into_iter().filter_map(ore_in).collect()
    }

    /// Tell whether the only candidate of a square, which lies here, really has a lode. The ore
    /// must be dense enough for that.
    fn has_lode(
        &self,
        ore: OreId,
        rule: &Formation,
        middle: IVec2,
        draw: &PositionSeed,
    ) -> bool {
        let rules = self.rules();
        let roll = draw.unit(WorldSeed::LODE);
        let chance = f64::from(rule.chance * rules.abundance.factor());
        let pos = BlockPos::level(middle);
        if roll >= chance || !rules.border.contains_block(pos) {
            return false;
        }
        // Nobody can prospect for the lodes in the topmost rock, which lie anywhere.
        rule.place == LodePlace::Outcrop
            || roll < chance * f64::from(self.ore_density(ore, middle))
    }

    /// Shape one lode around its place, unless there is some other rock.
    ///
    /// Everything comes from the seed and the bare ground, so all columns agree about it.
    fn lode(
        &self,
        site: LodeSite,
        rule: &Formation,
        draw: &PositionSeed,
    ) -> Option<Lode> {
        let ore = self.rules().ores.as_ref()?.get(site.ore)?;
        let line = self.bare_line(site.middle);
        let ground = line.surface.y;
        let (y, [min, max]) = match rule.place {
            LodePlace::Outcrop => (line.rock?, [0; 2]),
            LodePlace::Shallow(range) => {
                (ground - draw.between(WorldSeed::LODE_DEPTH, range), range)
            },
            LodePlace::SeaLevel(range) => (
                SEA_LEVEL - draw.between(WorldSeed::LODE_DEPTH, range),
                range,
            ),
            LodePlace::Any(range @ [min, max]) => {
                let whole = [0, ground.max(0)];
                let depth = draw.between(WorldSeed::LODE_DEPTH, whole);
                if !(min..=max).contains(&depth) {
                    return None;
                }
                (ground - depth, range)
            },
        };
        ore.host(line.at(y))?;
        let center = site.middle.extend(y).xzy();
        let top = match rule.place {
            LodePlace::SeaLevel(_) => SEA_LEVEL,
            _ => ground,
        };
        let depth = (top - y - min) as f32 / (max - min).max(1) as f32;
        let own = Part {
            ore: site.ore,
            fill: rule.fill,
            skew: ore.deepening * depth.clamp(0., 1.),
        };
        let height = draw.between(WorldSeed::LODE_HEIGHT, rule.height);
        let mut cells = rule.shape.cells(height, draw);
        if rule.place == LodePlace::Outcrop {
            // The highest layer follows the rock below the soil of each place.
            let highest = height - height / 2 - 1;
            cells.retain_mut(|p| {
                let place = site.middle + p.xz();
                let rock = self.bare_line(place).rock;
                *p = place.extend(p.y - highest + rock.unwrap_or(0)).xzy();
                rock.is_some()
            });
        } else {
            cells.iter_mut().for_each(|p| *p += center);
        }
        let bounds = |area: IRect, p: &IVec3| IRect {
            min: area.min.min(p.xz()),
            max: area.max.max(p.xz()),
        };
        let area = IRect {
            min: site.middle,
            max: site.middle,
        };
        let stones = self.stone_places(ore, &own, &cells, draw);
        let parts = std::iter::once(own)
            .chain(self.inclusions(site.ore, center, ground))
            .collect();
        Some(
            Lode::builder()
                .ore(site.ore)
                .center(center)
                .area(cells.iter().fold(area, bounds))
                .cells(cells.iter().map(|p| p - center).collect())
                .parts(parts)
                .stones(stones)
                .build(),
        )
    }

    /// Choose what else the lode of an ore holds.
    fn inclusions(
        &self,
        parent: OreId,
        center: IVec3,
        ground: i32,
    ) -> impl Iterator<Item = Part> {
        let ores = self.rules().ores.iter().flat_map(Ores::iter);
        ores.filter_map(move |(id, ore)| {
            let rule = ore.inclusion.as_ref()?;
            let [min, max] = rule.depth;
            let depth = ground - center.y;
            if rule.parent != parent || !(min..=max).contains(&depth) {
                return None;
            }
            // The rule of the world has already changed how many lodes there are.
            let draw = ore.field.seed.at(center.xz(), center.y);
            let chance = rule.chance * self.ore_density(id, center.xz());
            let deep = (depth - min) as f32 / (max - min).max(1) as f32;
            let found = draw.unit(WorldSeed::LODE) < f64::from(chance);
            found.then_some(Part {
                ore: id,
                fill: rule.fill,
                skew: ore.deepening * deep,
            })
        })
    }

    /// Find some places on dry ground that have the ore right below them, not too deep.
    fn stone_places(
        &self,
        ore: &Ore<OreField>,
        part: &Part,
        cells: &[IVec3],
        draw: &PositionSeed,
    ) -> Box<[IVec2]> {
        let mut places = Vec::new();
        if ore.stones.is_none() {
            return places.into();
        }
        let count = draw.between(WorldSeed::LODE_STONES, Lode::STONES);
        // A few of the cells are enough, so nobody has to sort all of them.
        let filled = cells.iter().enumerate().filter_map(|(i, &p)| {
            let draw = ore.draw(p);
            let order = (draw.hash(WorldSeed::LODE_STONES), i, p.to_array());
            Ore::is_filled(&draw, part.fill).then_some(Reverse(order))
        });
        let mut filled: BinaryHeap<_> = filled.collect();
        while places.len() < count.cast_unsigned() as usize
            && let Some(Reverse((_, _, p))) = filled.pop()
        {
            let p = IVec3::from(p);
            if places.contains(&p.xz()) {
                continue;
            }
            // The rock below the soil takes more time to find.
            let surface = self.bare_surface(p.xz());
            if surface.y - p.y > Lode::SIGNED_DEPTH + Lode::SOIL
                || surface.y < p.y
                || surface.water_depth() > 0
            {
                continue;
            }
            let line = self.bare_line(p.xz());
            let depth = line.rock.map(|rock| rock - p.y);
            if depth.is_some_and(|it| (0..=Lode::SIGNED_DEPTH).contains(&it))
                && ore.host(line.at(p.y)).is_some()
            {
                places.push(p.xz());
            }
        }
        places.into()
    }

    /// Recognize rock and the ore in it, which nobody can put down again.
    pub fn is_rock(&self, block: BlockId) -> bool {
        let rules = self.rules();
        rules.strata.has(block) || rules.ore_blocks.get(block).is_some()
    }

    /// Change how many lodes there are, which the rules of a world decide.
    pub fn with_ores(mut self, abundance: Abundance) -> Self {
        self.rules.abundance = abundance;
        // Caves lead to the lodes, and the ground, all buildings and the spawn follow the
        // caves.
        self.caves = LruCache::new(Self::CAVE_CAPACITY);
        self.columns = LruCache::new(Self::COLUMN_CAPACITY);
        self.ruins = LruCache::new(Self::RUIN_CAPACITY);
        self.plots = LruCache::new(Self::PLOT_CAPACITY);
        self.spawn = OnceLock::new();
        self
    }
}

impl ColumnPass<'_> {
    /// Collect all lodes with a share in this column.
    pub(super) fn lodes(&self) -> Vec<Arc<Lode>> {
        self.world.lodes_near(self.area()).collect()
    }

    /// Cover the whole column.
    pub(super) fn area(&self) -> IRect {
        IRect::column(BlockPos::level(self.origin).column())
    }

    /// Turn rock into ore, but only the kinds of rock that can hold it.
    pub(super) fn place_lodes(
        &self,
        lodes: &[Arc<Lode>],
        cells: &mut ColumnCells,
    ) {
        let Some(ores) = &self.world.rules().ores else {
            return;
        };
        let area = self.area();
        for lode in lodes {
            let parts = lode
                .parts
                .iter()
                .map(|part| (part, ores.get(part.ore).expect("ore of a lode")));
            for p in lode.cells.iter().map(|p| p + lode.center) {
                if !area.contains(p.xz()) || !(1..WORLD_HEIGHT).contains(&p.y) {
                    continue;
                }
                let cell = ColumnCells::of(BlockPos(p));
                // An inclusion takes the place of the lode itself, but never of bare rock.
                for (i, (part, ore)) in parts.clone().enumerate() {
                    let draw = ore.draw(p);
                    if let Some(host) = ore.host(cells.at(cell))
                        && Ore::is_filled(&draw, part.fill)
                        && let Some(block) =
                            ore.block(host, &draw, part.skew, ores.crystals)
                    {
                        cells.put(cell, block);
                    } else if i == 0 {
                        break;
                    }
                }
            }
            if let Some(ore) = ores.get(lode.ore) {
                self.lay_floor(lode, ore, cells);
            }
        }
    }

    /// Turn the rock right below the ore of a lode into whatever belongs there.
    fn lay_floor(
        &self,
        lode: &Lode,
        ore: &Ore<OreField>,
        cells: &mut ColumnCells,
    ) {
        let Some(floor) = ore.floor else {
            return;
        };
        let area = self.area();
        // Whatever kind of rock it is, and whether the ore can be in there or not.
        let strata = &self.world.rules().strata;
        for p in lode.cells.iter().map(|p| p + lode.center) {
            if !area.contains(p.xz()) || !(2..WORLD_HEIGHT).contains(&p.y) {
                continue;
            }
            let above = cells.at(ColumnCells::of(BlockPos(p)));
            let below = ColumnCells::of(BlockPos(p - IVec3::Y));
            // This also fills the gaps between two layers of ore.
            if ore.owns(above) && strata.has(cells.at(below)) {
                cells.put(below, floor);
            }
        }
    }

    /// Leave stones on the open ground above the ore that is really there, but not on the land
    /// of a building.
    pub(super) fn mark_lodes(
        &self,
        lodes: &[Arc<Lode>],
        is_built: impl Fn(IVec2) -> bool,
        surfaces: &[Surface],
        cells: &mut ColumnCells,
    ) {
        let rules = self.world.rules();
        let Some(ores) = &rules.ores else {
            return;
        };
        for lode in lodes {
            let ore = ores.get(lode.ore).expect("ore of a lode");
            let Some(stones) = ore.stones else {
                continue;
            };
            for &p in &lode.stones {
                if !self.area().contains(p) {
                    continue;
                }
                let index = BlockPos::level(p).local().column();
                let surface = surfaces.get(index).expect("horizontal cell");
                let Some(site) = SurfaceSite::new(surface, index) else {
                    continue;
                };
                let below = ColumnCells::down(site.ground)
                    .map(|cell| cells.at(cell))
                    .skip_while(|&block| !self.world.is_rock(block));
                let has_ore = below
                    .take(Lode::SIGNED_DEPTH as usize + 1)
                    .any(|block| ore.owns(block));
                if has_ore
                    && surface.water_depth() <= 0
                    && site.vacant(cells)
                    && !self.is_shaded(&site, cells)
                    && !is_built(p)
                    && rules.vegetation.attachments.is_attached(
                        stones,
                        cells.at(site.ground).into(),
                        None,
                    )
                {
                    site.place_above(cells, 1, stones);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{HashMap, HashSet},
        thread,
    };
    use voxelith_core::CHUNK_SIZE;
    use voxelith_core::ColumnPos;

    use super::*;
    use crate::{config::RockStrata, tests::Bundled};
    use voxelith_core::{
        CELL_COUNT, CellState, ChunkCells, LocalIndex, Race, SEA_LEVEL,
        WindSite,
    };

    impl IRect {
        /// Reach so far from a place on every side.
        fn near(p: IVec2, radius: i32) -> Self {
            Self {
                min: p - radius,
                max: p + radius,
            }
        }
    }

    /// The finished blocks of one column.
    struct Finished {
        origin: IVec2,
        chunks: Vec<ChunkCells>,
    }

    impl Finished {
        /// Generate one column.
        fn of(world: &Generator, column: ColumnPos) -> Self {
            Self {
                origin: column.origin(),
                chunks: world.generate_column(column).into(),
            }
        }

        /// Read one cell by its place in the world.
        fn at(&self, p: IVec3) -> CellState {
            let layer = (p.y / CHUNK_SIZE).cast_unsigned() as usize;
            self.chunks[layer].cell(BlockPos(p).local())
        }

        /// List all cells that are not air.
        fn blocks(&self) -> impl Iterator<Item = (IVec3, BlockId)> {
            (0..).zip(&self.chunks).flat_map(move |(layer, chunk)| {
                let empty = *chunk.storage.palette() == [BlockId::AIR];
                let count = if empty { 0 } else { CELL_COUNT };
                (0..count as u16).map(LocalIndex).map(move |index| {
                    let (x, y, z) = index.xyz();
                    let local = IVec3::new(x.into(), y.into(), z.into());
                    let base = self.origin.extend(layer * CHUNK_SIZE).xzy();
                    (base + local, chunk.get(index))
                })
            })
        }
    }

    impl Generator {
        /// Lend the ores of a world that has some.
        fn kinds(&self) -> &Ores<OreField> {
            self.rules().ores.as_ref().expect("ores")
        }

        /// Find an ore of the pack by its code.
        fn ore(&self, code: &str) -> OreId {
            let mut ores = self.ores();
            ores.find(|(_, it)| *it == code).expect(code).0
        }

        /// Tell whether some land around the spawn lies in a field of copper, and whether
        /// stones with copper lie on the ground there, which may belong to a thin lode.
        fn copper_signs(&self) -> [bool; 2] {
            const RADIUS: i32 = 500;
            let spawn = self.spawn_point().floor().as_ivec3().xz();
            let copper = ["native-copper", "malachite"].map(|it| self.ore(it));
            let grid = || (-RADIUS..=RADIUS).step_by(20);
            let mut places =
                grid().flat_map(|x| grid().map(move |z| IVec2::new(x, z)));
            let field = places.any(|p| {
                p.length_squared() <= RADIUS * RADIUS
                    && copper
                        .iter()
                        .any(|&ore| self.ore_density(ore, spawn + p) > 0.)
                    && self.bare_surface(spawn + p).water_depth() <= 0
            });
            let area = IRect::near(spawn, RADIUS);
            let lodes = self.lodes_near(area);
            let mut lodes = lodes.filter(|lode| copper.contains(&lode.ore));
            let stones = lodes.any(|lode| {
                let ore = self.kinds().get(lode.ore).expect("copper");
                lode.stones.iter().any(|p| {
                    let column = BlockPos::level(*p).column();
                    p.distance_squared(spawn) <= RADIUS * RADIUS
                        && Finished::of(self, column).blocks().any(
                            |(at, block)| {
                                at.xz() == *p && Some(block) == ore.stones
                            },
                        )
                })
            });
            [field, stones]
        }
    }

    impl Lode {
        /// Tell whether it lies in the topmost rock, where every place has its own height.
        fn is_outcrop(&self, world: &Generator) -> bool {
            world.bare_line(self.center.xz()).rock == Some(self.center.y)
        }
    }

    /// Whichever column comes first, and whether its neighbours come at all, a lode that
    /// crosses their seams is the same, and so are the stones above it.
    #[test]
    fn every_column_holds_the_same_lodes() {
        let pack = Bundled::load();
        let world = pack.world(3);
        let lodes: Vec<_> =
            world.lodes_near(IRect::near(IVec2::ZERO, 400)).collect();
        let crossing = lodes
            .iter()
            .filter(|lode| lode.area.columns().count() > 1)
            .take(12);
        let mut seen = HashSet::new();
        for lode in crossing {
            // No column leaves out any of its share.
            let ore = world.kinds().get(lode.ore).unwrap();
            let own = lode.parts.first().unwrap();
            let finished: HashMap<_, _> = lode
                .area
                .columns()
                .map(|column| (column, Finished::of(&world, column)))
                .collect();
            for p in lode.cells.iter().map(|p| p + lode.center) {
                let rock = world.bare_line(p.xz()).at(p.y);
                if ore.fills(p, own.fill) && ore.host(rock).is_some() {
                    let column = &finished[&BlockPos(p).column()];
                    assert_ne!(column.at(p).block, rock, "{p}");
                }
            }
            let mut columns: Vec<_> = lode.area.columns().collect();
            // Go against the usual order in the world that knows everything.
            columns.reverse();
            for column in columns {
                if !seen.insert(column) {
                    continue;
                }
                let whole = world.generate_column(column);
                assert!(
                    whole == pack.world(3).generate_column(column),
                    "{column}"
                );
            }
        }
        assert!(seen.len() > 12);
    }

    /// Ore only takes the place of a rock that can hold it, in a depth that the rules allow,
    /// and inclusions only that of the lode around them.
    #[test]
    fn ore_stays_in_its_rock() {
        let pack = Bundled::load();
        let world = pack.world(5);
        let ores = world.kinds();
        let mut counts = vec![0; ores.kinds.len()];
        for column in IRect::near(IVec2::new(300, 500), 200).columns() {
            let finished = Finished::of(&world, column);
            for (p, block) in finished.blocks() {
                let mut kinds = ores.iter();
                let Some((id, ore)) = kinds.find(|(_, ore)| ore.owns(block))
                else {
                    continue;
                };
                counts[usize::from(id.0)] += 1;
                let bare = world.bare_line(p.xz()).at(p.y);
                // Ores without grades look alike in all of their rocks.
                let hosts = ore.hosts.iter().filter(|host| {
                    host.blocks.iter().flatten().any(|it| *it == block)
                });
                // The rock of an inclusion is itself in a rock.
                let fits = hosts.map(|host| host.rock).any(|host| {
                    bare == host
                        || ores.kinds.iter().any(|vein| {
                            vein.owns(host) && vein.host(bare).is_some()
                        })
                });
                assert!(fits, "{} in {bare:?} at {p}", ore.code);
            }
        }
        assert!(
            counts.iter().filter(|it| **it > 0).count() > 4,
            "{counts:?}"
        );
        let mut inclusions = 0;
        for lode in world.lodes_near(IRect::near(IVec2::ZERO, 1200)) {
            let center = lode.center;
            let line = world.bare_line(center.xz());
            let ore = ores.get(lode.ore).unwrap();
            assert!(ore.host(line.at(center.y)).is_some());
            let depth = line.surface.y - center.y;
            let deep = ore.formations.iter().any(|rule| match rule.place {
                LodePlace::Outcrop => lode.is_outcrop(&world),
                LodePlace::Shallow([min, max]) | LodePlace::Any([min, max]) => {
                    (min..=max).contains(&depth)
                },
                LodePlace::SeaLevel(_) => false,
            });
            assert!(deep, "{} at {center}", ore.code);
            for part in &lode.parts[1..] {
                let rule = ores.get(part.ore).unwrap().inclusion.as_ref();
                let [min, max] = rule.unwrap().depth;
                assert!((min..=max).contains(&depth));
                assert!(world.ore_density(part.ore, center.xz()) > 0.);
                inclusions += 1;
            }
        }
        assert!(inclusions > 5, "{inclusions}");
    }

    /// Tin that belongs to a quartz vein is in the quartz, and never in the granite of a gap
    /// that the vein has left, which could hold it as well.
    #[test]
    fn inclusions_stay_inside_of_their_lode() {
        let mut pack = Bundled::load();
        let kinds = &mut pack.config.ores.as_mut().unwrap().kinds;
        let tin = kinds.iter_mut().find(|ore| ore.code == "cassiterite");
        tin.unwrap().formations = Box::default();
        let world = pack.world(0);
        let mut count = 0;
        for column in IRect::near(IVec2::new(60, -587), 300).columns() {
            for (at, block) in Finished::of(&world, column).blocks() {
                let code = &pack.registry.def(block).unwrap().code;
                if code.contains("ore-cassiterite") {
                    assert!(code.ends_with("quartz-vein"), "{code} at {at}");
                    count += 1;
                }
            }
        }
        assert!(count > 10, "{count}");
    }

    /// No rock holds a better grade than its own best one, crystals are rare, and the share
    /// of better grades rises with the depth where a rule says so.
    #[test]
    fn grades_follow_the_rules() {
        const DRAWS: i32 = 40_000;
        let pack = Bundled::load();
        let world = pack.world(1);
        let ores = world.kinds();
        let ore = ores.get(world.ore("native-copper")).unwrap();
        let shares = |rock: &str, skew| {
            let host = ore.host(pack.id(rock)).unwrap();
            let mut counts = [0; 4];
            let mut crystals = 0;
            for i in 0..DRAWS {
                let p = IVec3::new(i, 60, -i);
                let block =
                    ore.block(host, &ore.draw(p), skew, ores.crystals).unwrap();
                let mut grades = host.blocks.iter();
                let grade = grades.position(|it| it.contains(&block)).unwrap();
                counts[grade] += 1;
                crystals += i32::from(host.blocks[grade][1] == block);
            }
            let percent =
                |count: i32| 100. * f64::from(count) / f64::from(DRAWS);
            (counts.map(percent), percent(crystals))
        };
        let (basalt, crystals) = shares("basalt", 0.);
        for (share, expected) in basalt.into_iter().zip([35., 40., 20., 5.]) {
            assert!((share - expected).abs() < 1., "{basalt:?}");
        }
        assert!((crystals - 2.).abs() < 0.3, "{crystals}");
        // Granite has no bountiful copper, so its rich one takes over that share.
        let (granite, _) = shares("granite", 0.);
        assert!((granite[2] - 25.).abs() < 1. && granite[3] == 0.);
        let (deep, _) = shares("basalt", 0.5);
        assert!(deep[0] < 1. && deep[3] > 9., "{deep:?}");
    }

    /// The number of lodes follows the very density that anybody can read, and there are
    /// none where it is zero.
    #[test]
    fn lodes_follow_the_density() {
        const SIDE: i32 = 400;
        let world = Bundled::load().world(7);
        let id = world.ore("native-copper");
        let ore = world.kinds().get(id).unwrap();
        let rule = &ore.formations[0];
        // Squares and lodes by the density at the place of the candidate.
        let (mut squares, mut lodes) = ([0.; 5], [0.; 5]);
        let mut expected = [0.; 5];
        for i in 0..SIDE * SIDE {
            let square = IVec2::new(i % SIDE, i / SIDE) - SIDE / 2;
            let draw = ore.field.seed.at(square, 0);
            let p = rule.middle(square, &draw);
            let density = world.ore_density(id, p);
            // Bin zero is only for places without any ore.
            let bin = (0..4).filter(|i| density * 4. > *i as f32).count();
            squares[bin] += 1.;
            expected[bin] += f64::from(density * rule.chance);
            if world.has_lode(id, rule, p, &draw) {
                lodes[bin] += 1.;
            }
        }
        assert!(squares.iter().all(|count| *count > 500.), "{squares:?}");
        assert_eq!(lodes[0], 0.);
        for bin in 1..5 {
            let error: f64 = lodes[bin] - expected[bin];
            assert!(
                error.abs() < 4. * expected[bin].sqrt(),
                "{lodes:?} {expected:?}"
            );
        }
    }

    /// A rule of the world changes how many lodes there are, but neither the density nor
    /// the ones that every world has.
    #[test]
    fn worlds_have_more_or_less_ore() {
        let pack = Bundled::load();
        let area = IRect::near(IVec2::ZERO, 1000);
        let rules = [Abundance::Scarce, Abundance::Standard, Abundance::Rich];
        let lodes = rules.map(|rule| {
            let world = pack.world(2).with_ores(rule);
            let found: HashSet<_> = world
                .lodes_near(area)
                .map(|lode| (lode.ore, lode.center))
                .collect();
            let densities: Vec<_> = world
                .ores()
                .map(|(id, _)| world.ore_density(id, IVec2::new(90, -40)))
                .collect();
            (found, densities)
        });
        let [scarce, standard, rich] = &lodes;
        assert!(scarce.0.is_subset(&standard.0));
        assert!(standard.0.is_subset(&rich.0));
        assert!(scarce.1 == standard.1 && standard.1 == rich.1);
        for (few, many) in [(scarce, standard), (standard, rich)] {
            let ratio = many.0.len() as f64 / few.0.len() as f64;
            assert!((1.7..2.3).contains(&ratio), "{ratio}");
        }
    }

    /// A pack can add, remove and reorder ores without moving any other one.
    #[test]
    fn ores_do_not_move_each_other() {
        let mut pack = Bundled::load();
        let list = |world: &Generator, code: &str| -> Vec<_> {
            let id = world.ore(code);
            let lodes = world.lodes_near(IRect::near(IVec2::ZERO, 600));
            let own = lodes.filter(|lode| lode.ore == id);
            let own = own.map(|lode| (lode.center, lode.stones.clone()));
            own.chain([(IVec3::ZERO, Box::default())]).collect()
        };
        let world = pack.world(4);
        let before = ["malachite", "lignite"].map(|code| list(&world, code));
        let kinds = &mut pack.config.ores.as_mut().unwrap().kinds;
        let mut left = std::mem::take(kinds).into_vec();
        left.retain(|ore| ["malachite", "lignite"].contains(&&*ore.code));
        left.reverse();
        *kinds = left.into();
        let world = pack.world(4);
        assert_eq!(world.ores().count(), 2);
        let after = ["malachite", "lignite"].map(|code| list(&world, code));
        assert!(before == after && before.iter().all(|it| it.len() > 5));
    }

    /// Whoever finds stones finds the same ore right below them, not deep in the rock. They
    /// lie in the open and on dry ground, and a lode below water or trees shows none.
    #[test]
    fn stones_lie_above_their_ore() {
        let pack = Bundled::load();
        let world = pack.world(11);
        let ores = world.kinds();
        let strata: &RockStrata<_> = &world.rules().strata;
        let wet = [pack.id("water-fresh"), pack.id("water-salt")];
        let mut counts = vec![0; ores.kinds.len()];
        for lode in world.lodes_near(IRect::near(IVec2::ZERO, 700)) {
            assert!(lode.stones.len() <= 4);
            for &p in &lode.stones {
                let column = Finished::of(&world, BlockPos::level(p).column());
                let ore = ores.get(lode.ore).unwrap();
                let place = |y| p.extend(y).xzy();
                let height = (0..WORLD_HEIGHT)
                    .rev()
                    .find(|&y| Some(column.at(place(y)).block) == ore.stones);
                let Some(height) = height else {
                    continue;
                };
                counts[usize::from(lode.ore.0)] += 1;
                let line = (0..height).rev();
                let line = line.map(|y| column.at(place(y)).block);
                let mut rock = line.skip_while(|block| {
                    !strata.has(*block)
                        && !ores.kinds.iter().any(|ore| ore.owns(*block))
                });
                assert!(rock.by_ref().take(11).any(|it| ore.owns(it)), "{p}");
                assert!(
                    !wet.contains(&column.at(place(height + 1)).occupant())
                );
                for y in height + 1..height + 10 {
                    let block = column.at(place(y)).block;
                    assert!(!world.rules().trees.is_leaf(block), "{p}");
                }
                assert!(!world.is_built(p));
            }
        }
        assert!(counts.iter().sum::<i32>() > 20, "{counts:?}");
        // Gold, silver and tin in a vein do not show from above.
        for code in ["gold", "silver"] {
            assert_eq!(counts[usize::from(world.ore(code).0)], 0);
        }
    }

    /// Right below coal there is never bare rock, but fire clay, whichever kind of rock was
    /// there before.
    #[test]
    fn coal_seams_lie_on_fire_clay() {
        let pack = Bundled::load();
        let world = pack.world(9);
        let ores = world.kinds();
        let strata: &RockStrata<_> = &world.rules().strata;
        let clay = pack.id("fire-clay-bed");
        let mut beds = 0;
        for code in ["lignite", "coal", "anthracite"] {
            let id = world.ore(code);
            let ore = ores.get(id).unwrap();
            let lodes = world.lodes_near(IRect::near(IVec2::ZERO, 1500));
            for lode in lodes.filter(|lode| lode.ore == id).take(8) {
                let column = BlockPos(lode.center).column();
                let finished = Finished::of(&world, column);
                let area = IRect::column(column);
                let places = lode.cells.iter().map(|p| p + lode.center);
                for p in places.filter(|p| area.contains(p.xz()) && p.y > 2) {
                    let below = finished.at(p - IVec3::Y).block;
                    if ore.owns(finished.at(p).block) {
                        assert!(!strata.has(below), "{code} at {p}");
                        beds += usize::from(below == clay);
                    }
                }
            }
        }
        assert!(beds > 100, "{beds}");
    }

    /// Whoever digs a hole through the ore, such as a cave, takes the stones above it along.
    #[test]
    fn stones_vanish_with_their_ore() {
        let pack = Bundled::load();
        let world = pack.world(11);
        let ores = world.kinds();
        let granite = pack.id("granite");
        let lodes = world.lodes_near(IRect::near(IVec2::ZERO, 700));
        let places = lodes.flat_map(|lode| lode.stones.to_vec());
        let columns: HashSet<_> =
            places.map(|p| BlockPos::level(p).column()).collect();
        let mut counts = [0; 2];
        for &column in &columns {
            let pass = ColumnPass::new(&world, column);
            let sites = world.terrain(column);
            let lodes = pass.lodes();
            let finished = Finished::of(&world, column);
            let stones =
                |block| ores.kinds.iter().any(|ore| ore.stones == Some(block));
            for (count, barren) in counts.iter_mut().zip([false, true]) {
                let chunks = finished.chunks.iter();
                let blocks = chunks.flat_map(|chunk| {
                    (0..CELL_COUNT as u16).map(|i| chunk.get(LocalIndex(i)))
                });
                // Start with the ground before anybody has put stones there.
                let blocks = blocks.map(|block| {
                    if stones(block) {
                        BlockId::AIR
                    } else if barren
                        && ores.kinds.iter().any(|ore| ore.owns(block))
                    {
                        granite
                    } else {
                        block
                    }
                });
                let mut cells = ColumnCells::from(blocks.collect::<Vec<_>>());
                let built = |p| world.is_built(p);
                pass.mark_lodes(&lodes, built, sites.surfaces(), &mut cells);
                let all = cells.blocks().iter();
                *count += all.filter(|block| stones(**block)).count();
            }
        }
        let [there, gone] = counts;
        assert!(there > 20 && gone == 0, "{counts:?}");
    }

    /// Most lodes of copper are worth the way, and none takes a week to dig out.
    #[test]
    fn copper_lodes_have_a_fair_size() {
        let world = Bundled::load().world(6);
        let kinds = world.kinds();
        let lodes = world.lodes_near(IRect::near(IVec2::ZERO, 1500));
        let copper = ["native-copper", "malachite"].map(|it| world.ore(it));
        let mut sizes: Vec<_> = lodes
            .filter(|it| copper.contains(&it.ore) && !it.is_outcrop(&world))
            .map(|lode| {
                let ore = kinds.get(lode.ore).unwrap();
                let fill = lode.parts[0].fill;
                let cells = lode.cells.iter().map(|p| p + lode.center);
                let holds = |p: &IVec3| {
                    let rock = || world.bare_line(p.xz()).at(p.y);
                    ore.fills(*p, fill) && ore.host(rock()).is_some()
                };
                cells.filter(holds).count()
            })
            .collect();
        sizes.sort_unstable();
        let fair = sizes.iter().filter(|it| (20..=60).contains(*it)).count();
        let share = fair as f64 / sizes.len() as f64;
        let part = |i: usize| sizes[sizes.len() * i / 20];
        let spread = [1, 5, 10, 15, 19].map(part);
        assert!(sizes.len() > 150 && share > 0.8, "{share} {spread:?}");
    }

    /// Everybody who prospects relies on these numbers, and so do worlds that exist.
    #[test]
    fn readings_and_lodes_stay_as_they_are() {
        let world = Bundled::load().world(1);
        let readings: Vec<_> = world
            .ores()
            .map(|(id, code)| {
                let places = [(0, 0), (-1500, 2100), (900, -1700)];
                let read = places.map(|p| {
                    (world.ore_density(id, p.into()) * 1000.).round() as i32
                });
                (code, read)
            })
            .collect();
        let expected = [
            ("native-copper", [163, 0, 504]),
            ("malachite", [490, 455, 363]),
            ("quartz", [55, 855, 0]),
            ("cassiterite", [348, 0, 140]),
            ("sphalerite", [0, 0, 364]),
            ("bismuthinite", [241, 146, 0]),
            ("silver", [0, 234, 0]),
            ("gold", [872, 264, 0]),
            ("hematite", [0, 0, 0]),
            ("magnetite", [0, 441, 223]),
            ("coal", [0, 139, 556]),
            ("lignite", [929, 0, 405]),
            ("anthracite", [156, 0, 46]),
            ("bauxite", [0, 0, 0]),
            ("olivine", [416, 785, 233]),
            ("ilmenite", [0, 0, 0]),
        ];
        assert_eq!(readings, expected);
        let lodes = world.lodes_near(IRect::near(IVec2::new(-1500, 2100), 90));
        let lodes: Vec<_> = lodes
            .map(|lode| {
                let code = &world.kinds().get(lode.ore).unwrap().code;
                (code.as_str(), lode.center.to_array(), lode.cells.len())
            })
            .collect();
        let expected = [
            ("malachite", [-1519, 164, 2186], 90),
            ("malachite", [-1567, 176, 2189], 69),
            ("quartz", [-1574, 164, 2013], 22),
            ("quartz", [-1524, 119, 2035], 42),
            ("quartz", [-1483, 119, 2067], 66),
            ("quartz", [-1407, 90, 2070], 30),
            ("quartz", [-1595, 203, 2082], 38),
            ("quartz", [-1414, 88, 2116], 39),
            ("quartz", [-1533, 141, 2166], 42),
            ("magnetite", [-1539, 133, 2032], 138),
        ];
        assert_eq!(lodes, expected);
    }

    /// A pick reads what the lodes themselves draw against. The odds are the share of columns
    /// that a lode really covers, wherever the land is as rich as the reading says.
    #[test]
    fn readings_tell_the_truth_about_lodes() {
        const SIDE: i32 = 6000;
        const STEP: i32 = 60;
        let pack = Bundled::load();
        let world = pack.world(9);
        let kinds = world.kinds();
        let codes = [
            "native-copper",
            "malachite",
            "hematite",
            "magnetite",
            "lignite",
            "coal",
            "anthracite",
        ];
        for code in codes {
            let id = world.ore(code);
            let ore = kinds.get(id).unwrap();
            let area = IRect::near(IVec2::ZERO, SIDE / 2);
            // Any rock will do here, as the reading promises nothing about it.
            let mut covered = 0;
            for (i, rule) in ore.formations.iter().enumerate() {
                if rule.place == LodePlace::Outcrop {
                    continue;
                }
                let square = SIDE / 2 / rule.spacing;
                for i_z in (-square..square)
                    .flat_map(|z| (-square..square).map(move |x| (x, z)))
                {
                    let place = IVec2::from(i_z);
                    let draw = ore.field.seed.at(place, i as i32);
                    let middle = rule.middle(place, &draw);
                    if !world.has_lode(id, rule, middle, &draw) {
                        continue;
                    }
                    let height =
                        draw.between(WorldSeed::LODE_HEIGHT, rule.height);
                    let cells = rule.shape.cells(height, &draw);
                    let columns: HashSet<_> = cells
                        .iter()
                        .map(|cell| cell + middle.extend(60).xzy())
                        .filter(|cell| ore.fills(*cell, rule.fill))
                        .map(|cell| cell.xz())
                        .collect();
                    covered += columns.len();
                }
            }
            let grid = || (area.min.x..area.max.x).step_by(STEP as usize);
            let places =
                grid().flat_map(|x| grid().map(move |z| IVec2::new(x, z)));
            let (mut odds, mut count) = (0., 0.);
            for p in places {
                let reading = world.prospect(p);
                let sign = reading.signs.iter().find(|it| it.ore == code);
                let density = world.ore_density(id, p);
                assert_eq!(sign.is_some(), density >= 0.05, "{code} at {p}");
                if let Some(sign) = sign {
                    let error = f32::from(sign.density) - density * 100.;
                    assert!(error.abs() <= 0.5001, "{code} at {p}");
                }
                odds += sign.map_or(0., |it| f64::from(it.odds)) / 10_000.;
                count += 1.;
            }
            let promised = odds / count;
            let real = covered as f64 / f64::from(SIDE).powi(2);
            let error = promised / real;
            assert!((0.9..1.1).contains(&error), "{code}: {promised} {real}");
        }
        // Nobody reads anything about veins, and what is in them does not count either.
        let told: HashSet<_> = (0..4000)
            .flat_map(|i| {
                let p = IVec2::new(i % 60, i / 60) * 150;
                world.prospect(p).signs.into_iter().map(|it| it.ore)
            })
            .collect();
        let all: HashSet<_> =
            world.ores().map(|(_, code)| code.to_owned()).collect();
        let silent: HashSet<_> =
            all.difference(&told).map(String::as_str).collect();
        assert_eq!(silent, HashSet::from(["quartz", "silver", "gold"]));
    }

    /// A world reads the same after every start, down to the last digit.
    #[test]
    fn readings_do_not_depend_on_the_start() {
        let read = || {
            let world = Bundled::load().world(9);
            [(8532, 783), (12366, 11529)].map(|p| world.prospect(p.into()))
        };
        let first = read();
        for _ in 0..12 {
            assert_eq!(read(), first);
        }
    }

    /// However rare a pack makes its lodes, their odds are still numbers.
    #[test]
    fn rare_lodes_have_small_odds() {
        let rule = Formation::builder()
            .place(LodePlace::Shallow([4, 9]))
            .shape(LodeShape::Disc([3, 3]))
            .height([1, 1])
            .fill(1.)
            .chance(1.);
        let near = rule.clone().spacing(1000).build().strike();
        assert!((near - 37e-6).abs() < 1e-12, "{near}");
        let far = rule.spacing(50_000).build().strike();
        assert!((far * 2500. - near).abs() < 1e-12, "{far}");
    }

    /// Whoever samples a grid and follows the brightest readings ends up where the lodes are.
    #[test]
    fn grids_lead_to_the_middle_of_a_field() {
        let pack = Bundled::load();
        let (mut near, mut usual) = (0, 0);
        for seed in 0..12 {
            let world = pack.world(seed);
            let ids = ["native-copper", "malachite"].map(|it| world.ore(it));
            let copper = |p: IVec2| {
                let signs = world.prospect(p).signs;
                let own = signs.iter().filter(|it| {
                    ids.iter().any(|id| {
                        world.kinds().get(*id).unwrap().code == it.ore
                    })
                });
                own.map(|it| it.odds).sum::<u16>()
            };
            let count = |middle: IVec2| {
                let lodes = world.lodes_near(IRect::near(middle, 96));
                lodes
                    .filter(|it| {
                        ids.contains(&it.ore) && !it.is_outcrop(&world)
                    })
                    .count()
            };
            let grid = (-8..=8)
                .flat_map(|x| (-8..=8).map(move |z| IVec2::new(x, z) * 48));
            let best = grid.max_by_key(|p| copper(*p)).unwrap();
            near += count(best);
            usual += count(IVec2::ZERO);
        }
        assert!(near > 2 * usual, "{near} {usual}");
    }

    /// The noise behind the fields is zero at its origin, but players begin there, so the
    /// fields of every world lie somewhere else.
    #[test]
    fn worlds_can_begin_in_a_field() {
        const WORLDS: i64 = 200;
        let pack = Bundled::load();
        let ore = pack.config.ores.as_ref().unwrap().kinds[0].clone();
        let cover = ore.field.cover;
        let mut ores = pack.config.ores.clone().unwrap();
        ores.kinds = [ore].into();
        let rich = (0..WORLDS).filter(|&seed| {
            let ores = ores.clone().seeded(WorldSeed(seed));
            ores.kinds[0].field.density(IVec2::ZERO) > 0.
        });
        let share = rich.count() as f64 / WORLDS as f64;
        assert!((share - cover).abs() < 0.12, "{share}");
    }

    /// How far somebody walks from the spawn of one world for everything that iron needs.
    #[derive(Debug, Default)]
    struct Prospects {
        /// The way to the nearest lode worth a shaft, how deep that lies, and the cells of ore
        /// within half a kilometre.
        lodes: Vec<Option<(f64, i32, usize)>>,
        /// The best share of the fair wind on a tower of ten blocks.
        wind: f32,
        /// The way to a lake that can feed a water wheel.
        lake: Option<f64>,
    }

    impl Prospects {
        const GOODS: [(&'static str, &'static [&'static str]); 3] = [
            ("iron", &["hematite", "magnetite"]),
            ("coal", &["lignite", "coal", "anthracite"]),
            ("bauxite", &["bauxite"]),
        ];

        /// Look around the spawn of a world.
        fn of(world: &Generator) -> Self {
            let spawn = world.spawn_point().floor().as_ivec3().xz();
            let away = |p: IVec2| (p - spawn).as_dvec2().length();
            let ids = Self::GOODS.map(|(_, codes)| {
                codes.iter().map(|it| world.ore(it)).collect()
            });
            let ids: [Vec<OreId>; 3] = ids;
            let mut all: Vec<_> = world
                .lodes_near(IRect::near(spawn, 1000))
                .map(|it| (away(it.center.xz()), it))
                .collect();
            all.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut columns = HashMap::new();
            let mut seen = HashSet::new();
            let find = |ids: &Vec<OreId>| {
                let mut near: Option<(f64, i32)> = None;
                let mut sum = 0;
                for (way, lode) in &all {
                    if !ids.contains(&lode.ore) {
                        continue;
                    }
                    // The nearest one is all that counts farther away.
                    if *way > 520. && near.is_some() {
                        break;
                    }
                    // Caves and other lodes can have taken some of it, so look at what is
                    // really there.
                    let cells = lode.cells.iter().map(|p| p + lode.center);
                    let holds = |p: &IVec3| {
                        let column = BlockPos(*p).column();
                        let land = columns
                            .entry(column)
                            .or_insert_with(|| Finished::of(world, column));
                        (1..WORLD_HEIGHT).contains(&p.y)
                            && ids.iter().any(|&id| {
                                let ore = world.kinds().get(id).unwrap();
                                ore.owns(land.at(*p).block)
                            })
                    };
                    let cells: Vec<_> = cells.filter(holds).collect();
                    let ground = Self::ground(world, lode.center.xz());
                    if cells.len() < 20 || ground.water_depth() > 0 {
                        continue;
                    }
                    let close = cells.iter().filter(|p| away(p.xz()) < 500.);
                    sum += close.filter(|p| seen.insert(**p)).count();
                    near.get_or_insert((*way, ground.y - lode.center.y));
                }
                near.map(|(way, depth)| (way, depth, sum))
            };
            let lodes = ids.iter().map(find).collect();
            Self {
                lodes,
                wind: Self::wind(world, spawn),
                lake: Self::lake(world, spawn).map(away),
            }
        }

        /// Look at the surface of a place with the pools of the marshes, which are carved last.
        fn ground(world: &Generator, p: IVec2) -> Surface {
            let pos = BlockPos::level(p);
            let terrain = world.terrain(pos.column());
            terrain.surfaces()[pos.local().column()]
        }

        /// Try towers in a grid around a place, by the ground alone. Trees do not count.
        fn wind(world: &Generator, spawn: IVec2) -> f32 {
            const STEP: i32 = 3;
            let mut known = HashMap::new();
            let mut height = |p: IVec2| {
                let p = p.div_euclid(IVec2::splat(STEP));
                *known
                    .entry(p)
                    .or_insert_with(|| world.bare_surface(p * STEP).y)
            };
            let grid = || (-300..=300).step_by(12);
            let mut best = 0_f32;
            for p in grid().flat_map(|x| grid().map(move |z| IVec2::new(x, z)))
            {
                let p = spawn + p;
                let ground = height(p);
                if ground < SEA_LEVEL {
                    continue;
                }
                let hub = BlockPos(p.extend(ground + 10).xzy());
                let land = std::cell::RefCell::new(&mut height);
                let open = WindSite::view(hub, |at| {
                    at.0.y <= (land.borrow_mut())(at.0.xz())
                });
                let site = WindSite::builder().height(hub.0.y).open(open);
                let site = site.coast(0.).crowd(0).roofed(false).build();
                best = best.max(site.factor());
            }
            best
        }

        /// Find the nearest cell of a lake that is large enough for a water wheel.
        fn lake(world: &Generator, spawn: IVec2) -> Option<IVec2> {
            /// Look at every third place only. A lake of that size is hardly thinner.
            const STEP: i32 = 3;
            /// Nobody has to see all of a great lake.
            const MOST: usize = 20_000;
            let mut seen = HashSet::new();
            let mut levels = HashMap::new();
            // The height of the fresh water in a place, if there is any.
            let mut level = |p: IVec2| {
                *levels.entry(p).or_insert_with(|| {
                    let ground = Self::ground(world, p);
                    let depth = ground.water_depth();
                    (depth > 0 && !ground.seaside).then_some(ground.y + depth)
                })
            };
            let away = |p: IVec2| (p - spawn).length_squared();
            let mut best: Option<IVec2> = None;
            for ring in 0..400 {
                // Nothing in this ring lies nearer than its middle.
                let edge = ring * STEP;
                if best.is_some_and(|it| away(it) <= edge * edge) {
                    break;
                }
                for p in Generator::ring(ring).map(|p| spawn + p * STEP) {
                    if best.is_some_and(|it| away(it) <= away(p)) {
                        continue;
                    }
                    let Some(own) = level(p) else { continue };
                    if !seen.insert(p) {
                        continue;
                    }
                    // The nearest shore of a lake can lie between the places.
                    let mut open = vec![p];
                    let mut next = 0;
                    while let Some(&at) = open.get(next)
                        && open.len() < MOST
                    {
                        next += 1;
                        for side in Race::SIDES.map(|it| at + it.xz()) {
                            if level(side) == Some(own) && seen.insert(side) {
                                open.push(side);
                            }
                        }
                    }
                    if open.len() >= Race::LAKE {
                        let near = open.into_iter().chain(best);
                        best = near.min_by_key(|at| away(*at));
                    }
                }
            }
            best
        }
    }

    /// Nobody has to begin the age of iron from traders: ore, coal, a windy hill and a lake lie
    /// within a day of walking from every spawn.
    #[test]
    #[ignore = "a survey of many worlds for release builds"]
    fn iron_and_power_are_within_reach() {
        const WORLDS: i64 = 20;
        const WORKERS: i64 = 10;
        let pack = Bundled::load();
        let mut all: Vec<(i64, Prospects)> = thread::scope(|scope| {
            let jobs: Vec<_> = (0..WORKERS)
                .map(|worker| {
                    let pack = &pack;
                    let seeds =
                        (1..=WORLDS).filter(move |it| it % WORKERS == worker);
                    scope.spawn(move || {
                        seeds
                            .map(|it| (it, Prospects::of(&pack.world(it))))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            jobs.into_iter().flat_map(|it| it.join().unwrap()).collect()
        });
        all.sort_by_key(|(seed, _)| *seed);
        for (seed, it) in &all {
            eprint!("seed {seed:2}:");
            for ((name, _), lode) in Prospects::GOODS.iter().zip(&it.lodes) {
                match lode {
                    Some((way, depth, sum)) => {
                        eprint!(" {name} {way:.0} deep {depth} cells {sum},");
                    },
                    None => eprint!(" no {name},"),
                }
            }
            eprintln!(
                " wind {:.2}, lake {:?}",
                it.wind,
                it.lake.map(f64::round)
            );
        }
        for (seed, it) in &all {
            for ((name, _), lode) in Prospects::GOODS.iter().zip(&it.lodes) {
                let near = lode.is_some_and(|it| it.0 < 1000.);
                assert!(near, "seed {seed}: no {name}");
            }
            assert!(it.wind > 0.8, "seed {seed}: no wind");
            let near = it.lake.is_some_and(|it| it < 500.);
            assert!(near, "seed {seed}: no lake");
        }
    }

    /// Nearly every world has a field of copper within half a kilometre of its spawn, and stones
    /// on the ground that tell of it. Without any fields only the stones of thin lodes remain.
    #[test]
    fn copper_is_never_far() {
        const WORLDS: i64 = 20;
        let mut pack = Bundled::load();
        let mut bare = pack.config.clone();
        for ore in &mut bare.ores.as_mut().unwrap().kinds {
            ore.field.cover = 0.;
        }
        let whole = std::mem::replace(&mut pack.config, bare);
        assert_eq!(pack.world(2).copper_signs(), [false, true]);
        pack.config = whole;
        let found = thread::scope(|scope| {
            let jobs: Vec<_> = (0..4)
                .map(|worker| {
                    let pack = &pack;
                    let seeds = (1..=WORLDS).filter(move |it| it % 4 == worker);
                    scope.spawn(move || {
                        let worlds = seeds.map(|seed| pack.world(seed));
                        worlds
                            .filter(|it| it.copper_signs() == [true; 2])
                            .count()
                    })
                })
                .collect();
            jobs.into_iter().map(|it| it.join().unwrap()).sum::<usize>()
        });
        assert!(found >= 19, "{found}");
    }
}
