//! Plant the sea, lakes, pools and shores before the land communities follow.
use std::collections::BTreeMap;

use glam::IVec2;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockAttachments, BlockId};

use crate::{
    ColumnRules, WorldSeed,
    column::{ColumnCells, ColumnPass, Surface, SurfaceSite},
    config::{Aquatic, Plant},
    seed::{NoisePatch, PositionSeed},
};

/// A water plant with the noise that places its regions and patches in the world.
#[derive(TypedBuilder)]
pub(super) struct AquaticPatch {
    rule: Aquatic,
    range: NoisePatch,
    patch: NoisePatch,
    channel: u32,
}

impl AquaticPatch {
    /// Give each plant stable noise channels in the order of the pack.
    pub(super) fn new(rule: Aquatic, seed: WorldSeed, index: u32) -> Self {
        let noise =
            |channel, size| NoisePatch::new(seed, channel + index, size);
        Self::builder()
            .range(noise(WorldSeed::AQUATIC_RANGE, rule.range))
            .patch(noise(WorldSeed::AQUATIC_PATCH, rule.patch))
            .channel(WorldSeed::AQUATIC_DRAW + index)
            .rule(rule)
            .build()
    }

    /// Check for a ground that carries the plant. A floating one lies on the fluid itself.
    fn rests(
        &self,
        below: BlockId,
        fluid: BlockId,
        attachments: &BlockAttachments,
    ) -> bool {
        let Aquatic { plant, floats, .. } = &self.rule;
        // The stack alone decides how often a plant stands on itself.
        *floats == (below == fluid)
            && plant.block != below
            && attachments.is_attached(plant.block, below.into(), plant.upper)
    }

    /// Check the depth and the warmth of the water, which rule out most plants.
    fn suits(&self, surface: &Surface) -> bool {
        self.rule.depth.contains(surface.water_depth())
            && self.rule.temperature.contains(&surface.temperature)
    }

    /// Draw the density of a place before any noise.
    fn grows(&self, p: IVec2, draw: &PositionSeed) -> bool {
        draw.unit(self.channel) < self.rule.density
            && self.patch.covers(p)
            && self.range.covers(p)
    }
}

impl Plant {
    /// Stand on the bed below this fluid, leaving one cell of it above a stem, and
    /// count the cells that hold the plant now.
    fn stand(
        &self,
        site: &SurfaceSite<'_>,
        fluid: BlockId,
        cells: &mut ColumnCells,
        draw: &PositionSeed,
    ) -> u8 {
        let depth = site.surface.water_depth();
        // The upper half always reaches the air, where a branch can stop the pair. A root in
        // the cell of the lower one stops both, or the upper half would hang in the air.
        if let Some(top) = self.upper {
            let own = if depth == 0 { BlockId::AIR } else { fluid };
            if cells.at(site.above(1)) != own
                || !site.place_above(cells, 2, top)
            {
                return 0;
            }
        }
        if depth == 0 {
            return site.place_above(cells, 1, self.block).into();
        }
        let room = u8::try_from(depth - 1).unwrap_or(u8::MAX);
        let height = self.height(draw).min(room).max(1);
        for h in 1..=height {
            let cell = site.above(h.into());
            // A root or a branch in the water ends the stem below it.
            if cells.at(cell) != fluid {
                return h - 1;
            }
            cells.sink(cell, self.block);
        }
        height
    }
}

/// The water plants of a pack while they are chosen for the places of one column.
struct Choice<'a> {
    rules: &'a ColumnRules,
    // A column has few kinds of water and ground, and each carries only some plants.
    lists: BTreeMap<[u16; 2], Vec<&'a AquaticPatch>>,
}

impl<'a> Choice<'a> {
    /// Find the first plant that grows on this block, or floats if that is the fluid
    /// itself. The draw that let it grow also decides its height.
    fn plant(
        &mut self,
        p: IVec2,
        floor: &Surface,
        fluid: BlockId,
        below: BlockId,
    ) -> Option<(&'a Aquatic, PositionSeed)> {
        let plants = &self.rules.vegetation;
        let list = self.lists.entry([fluid.0, below.0]).or_insert_with(|| {
            // A trunk or permanent ice on the bed is no fluid and has no plants.
            let lists = plants.aquatic.iter().filter(|(id, _)| *id == fluid);
            lists
                .flat_map(|(_, list)| list)
                .filter(|entry| entry.rests(below, fluid, &plants.attachments))
                .collect()
        });
        let mut list =
            list.iter().filter(|entry| entry.suits(floor)).peekable();
        // Most places suit no plant and need no draw.
        list.peek()?;
        let draw = self.rules.seed.at(p, floor.y);
        let entry = list.find(|entry| entry.grows(p, &draw))?;
        Some((&entry.rule, draw))
    }
}

impl ColumnRules {
    /// Tell whether any water of this pack grows one of these plants.
    pub(crate) fn has_water(&self, blocks: &[BlockId]) -> bool {
        self.vegetation
            .aquatic
            .iter()
            .flat_map(|(_, list)| list)
            .any(|entry| blocks.contains(&entry.rule.plant.block))
    }

    /// Foretell whether one of these plants could stand here, whatever the ground is.
    pub(crate) fn may_stand(
        &self,
        blocks: &[BlockId],
        surface: &Surface,
        p: IVec2,
    ) -> bool {
        if surface.water_depth() == 0 && !surface.is_shore() {
            return false;
        }
        let draw = self.seed.at(p, surface.y);
        let plants = self.vegetation.aquatic.iter();
        plants
            .flat_map(|(_, list)| list)
            .filter(|entry| blocks.contains(&entry.rule.plant.block))
            .any(|entry| entry.suits(surface) && entry.grows(p, &draw))
    }
}

impl ColumnPass<'_> {
    /// Choose one plant for each bed or shore and for the top of each solid plant,
    /// then one for the water above them.
    pub(crate) fn plant_water(
        &self,
        surfaces: &[Surface],
        cells: &mut ColumnCells,
    ) {
        let rules = self.world.rules();
        let mut choice = Choice {
            rules,
            lists: BTreeMap::new(),
        };
        for (i, surface) in surfaces.iter().enumerate() {
            let depth = surface.water_depth();
            if depth == 0 && !surface.is_shore() {
                continue;
            }
            let Some(site) = SurfaceSite::new(surface, i) else {
                continue;
            };
            // The world's wall leaves air in place of the ground behind it.
            let ground = cells.at(site.ground);
            if ground == BlockId::AIR {
                continue;
            }
            // A shore takes the plants of the water that would flood it.
            let fluid = if depth > 0 {
                cells.at(site.above(1))
            } else if site.vacant(cells) {
                rules.layers.water(surface)
            } else {
                continue;
            };
            let p = self.position(i);
            let (mut floor, mut below) = (*surface, ground);
            while let Some((rule, draw)) =
                choice.plant(p, &floor, fluid, below)
                && let Some(site) = SurfaceSite::new(&floor, i)
                // A loose stone keeps its place on the bed.
                && cells.within(site.above(1)).is_none()
            {
                let height = rule.plant.stand(&site, fluid, cells, &draw);
                (floor, below) = (floor.raised(height), rule.plant.block);
                // Only a solid top carries more, and nothing climbs out of the water.
                if !rule.solid || height == 0 || floor.water_depth() == 0 {
                    break;
                }
            }
            let height = depth.cast_unsigned() as usize;
            if depth > 0
                && cells.at(site.above(height)) == fluid
                && let Some((rule, _)) = choice.plant(p, surface, fluid, fluid)
            {
                let pad = rule.plant.block;
                site.place_above(cells, height + 1, pad);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, ops::RangeInclusive};
    use voxelith_core::ColumnPos;

    use super::*;
    use crate::{Generator, WorldGenConfig, tests::Bundled};
    use voxelith_core::{
        BlockRegistry, CELL_COUNT, CHUNK_SIZE, COLUMN_CELLS, Face, LocalIndex,
        SEA_LEVEL, WorldBorder,
    };

    /// Flat water of any depth, planted with some of the bundled species.
    #[derive(TypedBuilder)]
    struct Lake {
        registry: BlockRegistry,
        config: WorldGenConfig,
        surface: Surface,
        water: BlockId,
        bed: BlockId,
    }

    /// The cells of a lake with the index of its bed.
    struct Planted {
        cells: ColumnCells,
        ground: usize,
    }

    impl Planted {
        /// Fill whole layers by their height above the bed.
        fn fill(&mut self, levels: RangeInclusive<usize>, block: BlockId) {
            let [start, end] = [*levels.start(), levels.end() + 1]
                .map(|h| self.ground + h * COLUMN_CELLS);
            for cell in start..end {
                self.cells.put(cell, block);
            }
        }

        /// Read one level above the bed at a horizontal index.
        fn at(&self, i: usize, h: usize) -> (BlockId, Option<BlockId>) {
            let cell = self.ground + h * COLUMN_CELLS + i;
            (self.cells.at(cell), self.cells.within(cell))
        }

        /// Count the cells of one plant in the water above a horizontal index.
        fn stem(&self, i: usize, plant: BlockId) -> usize {
            (1..)
                .take_while(|&h| self.at(i, h).1 == Some(plant))
                .count()
        }
    }

    impl Lake {
        /// Keep only the named plants and let them grow wherever they are able to.
        fn new(plants: &[&str]) -> Self {
            let Bundled {
                registry,
                mut config,
            } = Bundled::load();
            let codes: Vec<_> = plants
                .iter()
                .map(|code| registry.id(code).unwrap())
                .collect();
            // The first plant decides between a lake and the sea.
            let (water, list) = config
                .vegetation
                .aquatic
                .iter_mut()
                .find(|(_, list)| {
                    list.iter().any(|entry| entry.plant.block == codes[0])
                })
                .unwrap();
            let water = *water;
            list.sort_by_key(|entry| {
                codes.iter().position(|&id| id == entry.plant.block)
            });
            *list = list
                .iter()
                .filter(|entry| codes.contains(&entry.plant.block))
                .cloned()
                .map(|mut entry| {
                    entry.range.cover = 1.;
                    entry.patch.cover = 1.;
                    entry.density = 1.;
                    entry
                })
                .collect();
            assert_eq!(list.len(), plants.len());
            Self::builder()
                .config(config)
                .surface(Self::shore(false))
                .water(water)
                .bed(registry.id("base:sand").unwrap())
                .registry(registry)
                .build()
        }

        /// Flood a warm reef, where pedestals may carry sea whips.
        fn reef() -> (Self, [BlockId; 2]) {
            let codes = ["base:reef-pedestal", "base:sea-whip"];
            let mut reef = Self::new(&codes);
            reef.surface.temperature = 26.;
            reef.bed = reef.id("base:reef-rock-gray");
            let plants = codes.map(|code| reef.id(code));
            (reef, plants)
        }

        /// Change the rule of one plant.
        fn change(
            &mut self,
            plant: BlockId,
            change: impl FnOnce(&mut Aquatic),
        ) {
            let lists = self.config.vegetation.aquatic.iter_mut();
            let mut rules = lists.flat_map(|(_, list)| list);
            change(rules.find(|rule| rule.plant.block == plant).unwrap());
        }

        /// Describe temperate ground at the waterline of a lake or of the sea.
        fn shore(seaside: bool) -> Surface {
            Surface::builder()
                .y(SEA_LEVEL - 1)
                .temperature(15.)
                .rainfall(0.6)
                .forest(0.)
                .seaside(seaside)
                .build()
        }

        /// Look up a block of the bundled pack.
        fn id(&self, code: &str) -> BlockId {
            self.registry.id(code).unwrap()
        }

        /// Plant the water over its bed after the caller has changed some of its cells.
        fn plant(
            &mut self,
            depth: usize,
            change: impl FnOnce(&mut Planted),
        ) -> Planted {
            self.surface.y = SEA_LEVEL - 1 - depth as i32;
            let sky =
                vec![BlockId::AIR; (SEA_LEVEL as usize + 2) * COLUMN_CELLS];
            let mut lake = Planted {
                cells: sky.into(),
                ground: self.surface.y.cast_unsigned() as usize * COLUMN_CELLS,
            };
            lake.fill(0..=depth, self.water);
            lake.fill(0..=0, self.bed);
            change(&mut lake);
            let world = Generator::new(
                7,
                WorldBorder::DEFAULT_RADIUS,
                self.config.clone(),
            );
            ColumnPass::new(&world, ColumnPos::new(-3, 1))
                .plant_water(&[self.surface; COLUMN_CELLS], &mut lake.cells);
            lake
        }
    }

    /// Every stem starts on the bed and leaves at least one cell of open water.
    #[test]
    fn stems_leave_the_surface_free() {
        let mut lake = Lake::new(&["base:milfoil"]);
        let milfoil = lake.id("base:milfoil");
        // Milfoil grows one to four cells high, between two and eight cells deep.
        for (depth, heights) in
            [(1, 0..=0), (2, 1..=1), (4, 1..=3), (8, 1..=4), (9, 0..=0)]
        {
            let planted = lake.plant(depth, |_| {});
            let mut seen = vec![0; 5];
            for i in 0..COLUMN_CELLS {
                seen[planted.stem(i, milfoil)] += 1;
            }
            for (height, count) in seen.iter().enumerate() {
                assert_eq!(
                    *count > 0,
                    heights.contains(&height),
                    "depth {depth}: {seen:?}"
                );
            }
            // Nothing else changes, neither the water nor a cell above a gap.
            let stems: usize = seen.iter().zip(0..).map(|(n, h)| n * h).sum();
            assert_eq!(planted.cells.inner().len(), stems);
        }
    }

    /// Reeds stand on a dry shore or in one cell of water, but never on a beach.
    #[test]
    fn pairs_stand_on_shores_and_in_shallows() {
        let mut lake = Lake::new(&["base:reed-lower"]);
        let [lower, upper, water] =
            ["base:reed-lower", "base:reed-upper", "base:water-fresh"]
                .map(|code| lake.id(code));
        let shore = lake.plant(0, |_| {});
        assert_eq!(shore.at(5, 1), (lower, None));
        assert_eq!(shore.at(5, 2), (upper, None));
        assert!(shore.cells.inner().is_empty());
        // A branch over the water stops the whole pair.
        let wet = lake.plant(1, |lake| {
            lake.cells.put(lake.ground + 2 * COLUMN_CELLS, lower);
        });
        assert_eq!(wet.at(5, 1), (water, Some(lower)));
        assert_eq!(wet.at(5, 2), (upper, None));
        assert_eq!(wet.at(0, 1), (water, None));
        let deep = lake.plant(2, |_| {});
        assert!(deep.cells.inner().is_empty());
        lake.surface = Lake::shore(true);
        let beach = lake.plant(0, |_| {});
        assert_eq!(beach.at(5, 1), (BlockId::AIR, None));
    }

    /// Pads lie on open fresh water of a lake or a pool, and on nothing else.
    #[test]
    fn floating_plants_need_open_fresh_water() {
        let mut lake = Lake::new(&["base:lily-pad"]);
        let [pad, ice, log, salt] = [
            "base:lily-pad",
            "base:ice",
            "base:log-willow",
            "base:water-salt",
        ]
        .map(|code| lake.id(code));
        for depth in [1, 3] {
            let planted = lake.plant(depth, |lake| {
                let top = lake.ground + depth * COLUMN_CELLS;
                lake.cells.put(top, ice);
                lake.cells.put(top + COLUMN_CELLS + 1, log);
            });
            assert_eq!(planted.at(0, depth + 1).0, BlockId::AIR);
            assert_eq!(planted.at(1, depth + 1).0, log);
            assert_eq!(planted.at(2, depth + 1).0, pad);
            let salty = lake.plant(depth, |lake| lake.fill(1..=depth, salt));
            assert_eq!(salty.at(2, depth + 1).0, BlockId::AIR);
        }
        assert_eq!(lake.plant(4, |_| {}).at(2, 5).0, BlockId::AIR);
        // A plant that stands never lies on the water, even if that could carry it.
        lake.change(pad, |rule| rule.floats = false);
        assert_eq!(lake.plant(3, |_| {}).at(2, 4).0, BlockId::AIR);
    }

    /// The upper half of a pair never hangs alone in the air above a root that has taken the
    /// place of the lower one.
    #[test]
    fn a_root_stops_both_halves_of_a_pair() {
        let pack = Bundled::load();
        let [water, log] =
            ["water-fresh", "log-mangrove"].map(|it| pack.id(it));
        let lower = pack.id("cattail-lower");
        let upper = pack.registry.def(lower).unwrap().half(Face::Up);
        let plant = Plant::builder().block(lower).upper(upper).build();
        let world = pack.world(1);
        for (depth, own) in [(0, BlockId::AIR), (1, water)] {
            let surface = Surface::builder()
                .y(SEA_LEVEL - 1 - depth)
                .temperature(15.)
                .rainfall(0.5)
                .forest(0.)
                .build();
            let site = SurfaceSite::new(&surface, 0).unwrap();
            let draw = world.rules().seed.at(IVec2::ZERO, surface.y);
            for (taken, height) in [(own, 1), (log, 0)] {
                let mut cells = ColumnCells::from(Vec::new());
                cells.put(site.above(1), taken);
                let stands = plant.stand(&site, water, &mut cells, &draw);
                assert_eq!(stands, height, "{depth}");
                let top = cells.at(site.above(2));
                assert_eq!(top != BlockId::AIR, height > 0, "{depth}");
            }
        }
    }

    /// Stones and trunks that came first stay, and a branch cuts a stem short.
    #[test]
    fn earlier_placements_keep_their_cells() {
        let mut lake = Lake::new(&["base:hornwort"]);
        let [hornwort, stone, log] =
            ["base:hornwort", "base:loose-stones", "base:log-mangrove"]
                .map(|code| lake.id(code));
        let planted = lake.plant(6, |lake| {
            let first = lake.ground + COLUMN_CELLS;
            lake.cells.sink(first, stone);
            lake.cells.put(first + 1, log);
            lake.fill(2..=2, log);
        });
        assert_eq!(planted.at(0, 1).1, Some(stone));
        assert_eq!(planted.at(1, 1), (log, None));
        assert!((2..COLUMN_CELLS).all(|i| planted.stem(i, hornwort) == 1));
    }

    /// The first plant that suits the bed wins it, and a floating one joins it above.
    #[test]
    fn a_bed_and_its_surface_choose_separately() {
        let codes = ["base:tape-grass", "base:milfoil", "base:lily-pad"];
        let mut lake = Lake::new(&codes);
        let [grass, milfoil, pad] = codes.map(|code| lake.id(code));
        // Tape grass comes first but does not root in gravel.
        for (bed, plant) in [("base:gravel", milfoil), ("base:sand", grass)] {
            lake.bed = lake.id(bed);
            let planted = lake.plant(3, |_| {});
            for i in 0..COLUMN_CELLS {
                assert_eq!(planted.at(i, 1).1, Some(plant), "{bed}");
                assert_eq!(planted.at(i, 4).0, pad);
            }
        }
        lake.surface.temperature = 4.;
        let cold = lake.plant(3, |_| {});
        assert_eq!(cold.at(0, 1).1, Some(milfoil));
        assert_eq!(cold.at(0, 4).0, BlockId::AIR);
    }

    /// A pedestal offers its top to a coral, which counts its own depth from there.
    #[test]
    fn solid_plants_carry_others() {
        let (mut reef, [pedestal, whip]) = Lake::reef();
        // Whips need five cells of water, one more than the pedestal leaves of five.
        for (depth, above) in [(3, None), (5, None), (6, Some(whip))] {
            let planted = reef.plant(depth, |_| {});
            for i in 0..COLUMN_CELLS {
                assert_eq!(planted.at(i, 1), (reef.water, Some(pedestal)));
                assert_eq!(planted.at(i, 2), (reef.water, above), "{depth}");
                assert_eq!(planted.at(i, 3).1, None, "{depth}");
            }
        }
        // Something soft carries nothing, even where a coral would find a hold.
        reef.change(pedestal, |rule| rule.solid = false);
        let planted = reef.plant(8, |_| {});
        assert_eq!(planted.cells.inner().len(), COLUMN_CELLS);
    }

    /// No coral stands in the place of a pedestal that finds no room or no rock.
    #[test]
    fn missing_pedestals_carry_nothing() {
        let (mut reef, [pedestal, _]) = Lake::reef();
        let log = reef.id("base:log-mangrove");
        for (height, pedestals) in [(1, 0), (2, COLUMN_CELLS)] {
            let planted = reef.plant(8, |reef| reef.fill(height..=height, log));
            let plants = planted.cells.inner();
            assert_eq!(plants.len(), pedestals, "{height}");
            assert!(plants.values().all(|&plant| plant == pedestal));
        }
        reef.bed = reef.id("base:sand");
        assert!(reef.plant(8, |_| {}).cells.inner().is_empty());
    }

    /// Pedestals on top of each other carry a single coral, on the last one.
    #[test]
    fn stacked_pedestals_carry_one_coral() {
        let (mut reef, [pedestal, whip]) = Lake::reef();
        reef.change(pedestal, |rule| rule.plant.stack = (2, 3));
        let planted = reef.plant(9, |_| {});
        let mut heights = BTreeSet::new();
        for i in 0..COLUMN_CELLS {
            let height = planted.stem(i, pedestal);
            heights.insert(height);
            assert_eq!(planted.at(i, height + 1).1, Some(whip));
            assert_eq!(planted.at(i, height + 2).1, None);
        }
        assert!(heights.into_iter().eq([2, 3]));
    }

    /// No plant climbs out of the water, even if its rule allows it to stand on a shore.
    #[test]
    fn solid_plants_end_at_the_surface() {
        let (mut reef, [pedestal, whip]) = Lake::reef();
        for plant in [pedestal, whip] {
            reef.change(plant, |rule| rule.depth = (0, 9).try_into().unwrap());
        }
        let planted = reef.plant(1, |_| {});
        assert_eq!(planted.at(0, 1).1, Some(pedestal));
        assert_eq!(planted.at(0, 2).0, BlockId::AIR);
    }

    /// A solid plant that grows on itself is no higher than its stack allows.
    #[test]
    fn solid_stems_grow_like_soft_ones() {
        let mut lake = Lake::new(&["base:milfoil"]);
        let milfoil = lake.id("base:milfoil");
        lake.change(milfoil, |rule| rule.depth = (0, 9).try_into().unwrap());
        for depth in 0..=9 {
            let [soft, solid] = [false, true].map(|solid| {
                lake.change(milfoil, |rule| rule.solid = solid);
                lake.plant(depth, |_| {}).cells
            });
            assert_eq!(soft.inner(), solid.inner(), "{depth}");
            assert_eq!(soft.blocks(), solid.blocks(), "{depth}");
        }
    }

    /// Water plants change nothing on land except along the shores.
    #[test]
    fn dry_land_keeps_its_vegetation() {
        let Bundled { registry, config } = Bundled::load();
        let mut bare = config.clone();
        bare.vegetation.aquatic = Box::default();
        let [planted, bare] = [config, bare].map(|config| {
            Generator::new(0, WorldBorder::DEFAULT_RADIUS, config)
        });
        let (mut dry, mut changed) = (0, 0);
        // A temperate lake with its surroundings and a willow marsh.
        for corner in [ColumnPos::new(-4, 155), ColumnPos::new(547, 95)] {
            for i in 0..36 {
                let column = corner + IVec2::new(i % 6, i / 6);
                let terrain = planted.terrain(column);
                let after = planted.generate_column(column);
                let before = bare.generate_column(column);
                let is_wet = |i: usize| {
                    let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
                    let y = terrain.height(IVec2::new(x.into(), z.into()));
                    let above = (y + 1).cast_unsigned() as usize;
                    let layer = &before[above / CHUNK_SIZE as usize];
                    let height = (above % CHUNK_SIZE as usize) as u8;
                    let block = layer.get(LocalIndex::from_column(i, height));
                    y < SEA_LEVEL || registry.is_fluid(block)
                };
                dry += (0..COLUMN_CELLS).filter(|&i| !is_wet(i)).count();
                for (after, before) in after.iter().zip(&before) {
                    // Most layers hold neither water nor a shore.
                    if after == before {
                        continue;
                    }
                    for i in (0..CELL_COUNT as u16).map(LocalIndex) {
                        if after.cell(i) != before.cell(i) {
                            assert!(is_wet(i.column()), "{column} at {i:?}");
                            changed += 1;
                        }
                    }
                }
            }
        }
        assert!(
            dry > 10_000 && changed > 1000,
            "{dry} dry, {changed} changed"
        );
    }
}
