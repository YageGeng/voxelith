//! Plant lakes, pools and their shores before the land communities follow.
use glam::IVec2;
use typed_builder::TypedBuilder;
use voxelith_core::BlockId;

use crate::{
    WorldSeed,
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
    /// Stand on the bed below this fluid, leaving one cell of it above a stem.
    fn stand(
        &self,
        site: &SurfaceSite<'_>,
        fluid: BlockId,
        cells: &mut ColumnCells,
        draw: &PositionSeed,
    ) {
        // The upper half always reaches the air, where a branch can stop the pair.
        if let Some(top) = self.upper
            && !site.place_above(&mut cells.blocks, 2, top)
        {
            return;
        }
        let depth = site.surface.water_depth();
        if depth == 0 {
            site.place_above(&mut cells.blocks, 1, self.block);
            return;
        }
        let height = i32::from(self.height(draw)).min(depth - 1).max(1);
        for h in 1..=height.cast_unsigned() as usize {
            let cell = site.above(h);
            // A root or a branch in the water ends the stem below it.
            if cells.blocks.get(cell) != Some(&fluid) {
                break;
            }
            cells.inner.insert(cell, self.block);
        }
    }
}

impl ColumnPass<'_> {
    /// Choose one plant for each bed or shore, then one for the water above it.
    pub(crate) fn plant_water(
        &self,
        surfaces: &[Surface],
        cells: &mut ColumnCells,
    ) {
        let rules = self.world.rules();
        let plants = &rules.vegetation;
        for (i, surface) in surfaces.iter().enumerate() {
            let depth = surface.water_depth();
            if depth == 0 && !surface.is_shore() {
                continue;
            }
            let Some(site) = SurfaceSite::new(surface, i) else {
                continue;
            };
            // The world's wall leaves air in place of the ground behind it.
            let ground =
                *cells.blocks.get(site.ground).expect("in-world terrain");
            if ground == BlockId::AIR {
                continue;
            }
            // A shore takes the plants of the water that would flood it.
            let fluid = if depth > 0 {
                *cells.blocks.get(site.above(1)).expect("flooded cell")
            } else if site.vacant(&cells.blocks) {
                rules.layers.water(surface)
            } else {
                continue;
            };
            // A trunk or permanent ice on the bed has no list either.
            let Some((_, list)) =
                plants.aquatic.iter().find(|(id, _)| *id == fluid)
            else {
                continue;
            };
            let p = self.position(i);
            let draw = rules.seed.at(p.x.into(), surface.y.into(), p.y.into());
            let choose = |floats: bool, below: BlockId| {
                let entry = list.iter().find(|entry| {
                    let Aquatic { plant, .. } = &entry.rule;
                    entry.rule.floats == floats
                        && entry.suits(surface)
                        && plants.attachments.is_attached(
                            plant.block,
                            below.into(),
                            plant.upper,
                        )
                        && entry.grows(p, &draw)
                });
                entry.map(|entry| &entry.rule.plant)
            };
            // A loose stone keeps its place on the bed.
            if let Some(plant) = choose(false, ground)
                && !cells.inner.contains_key(&site.above(1))
            {
                plant.stand(&site, fluid, cells, &draw);
            }
            let height = depth.cast_unsigned() as usize;
            if depth > 0
                && cells.blocks.get(site.above(height)) == Some(&fluid)
                && let Some(plant) = choose(true, fluid)
            {
                site.place_above(&mut cells.blocks, height + 1, plant.block);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{ops::RangeInclusive, path::Path};

    use super::*;
    use crate::{Generator, WorldGenConfig};
    use voxelith_core::{
        BlockRegistry, CELL_COUNT, CHUNK_SIZE, COLUMN_CELLS, Content,
        LocalIndex, SEA_LEVEL, WorldBorder,
    };

    /// A flat lake of any depth, planted with some of the bundled species.
    struct Lake {
        registry: BlockRegistry,
        config: WorldGenConfig,
        surface: Surface,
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
            self.cells.blocks[start..end].fill(block);
        }

        /// Read one level above the bed at a horizontal index.
        fn at(&self, i: usize, h: usize) -> (BlockId, Option<BlockId>) {
            let cell = self.ground + h * COLUMN_CELLS + i;
            let ColumnCells { blocks, inner } = &self.cells;
            (blocks[cell], inner.get(&cell).copied())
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
            let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
            let registry = Content::load(root).unwrap().blocks;
            let mut config = WorldGenConfig::load(root, &registry).unwrap();
            let codes: Vec<_> = plants
                .iter()
                .map(|code| registry.id(code).unwrap())
                .collect();
            let (_, list) = &mut config.vegetation.aquatic[0];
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
            Self {
                registry,
                config,
                surface: Self::shore(0.),
            }
        }

        /// Describe temperate ground at the waterline, more or less near the ocean.
        fn shore(oceanicity: f32) -> Surface {
            Surface::builder()
                .y(SEA_LEVEL - 1)
                .temperature(15.)
                .rainfall(0.6)
                .forest(0.)
                .oceanicity(oceanicity)
                .build()
        }

        /// Look up a block of the bundled pack.
        fn id(&self, code: &str) -> BlockId {
            self.registry.id(code).unwrap()
        }

        /// Plant fresh water over sand after the caller has changed some of its cells.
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
            lake.fill(0..=depth, self.id("base:water-fresh"));
            lake.fill(0..=0, self.id("base:sand"));
            change(&mut lake);
            let world = Generator::new(
                7,
                WorldBorder::DEFAULT_RADIUS,
                self.config.clone(),
            );
            ColumnPass::new(&world, IVec2::new(-3, 1))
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
            assert_eq!(planted.cells.inner.len(), stems);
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
        assert!(shore.cells.inner.is_empty());
        // A branch over the water stops the whole pair.
        let wet = lake.plant(1, |lake| {
            lake.cells.blocks[lake.ground + 2 * COLUMN_CELLS] = lower;
        });
        assert_eq!(wet.at(5, 1), (water, Some(lower)));
        assert_eq!(wet.at(5, 2), (upper, None));
        assert_eq!(wet.at(0, 1), (water, None));
        let deep = lake.plant(2, |_| {});
        assert!(deep.cells.inner.is_empty());
        lake.surface = Lake::shore(0.4);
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
                lake.cells.blocks[top] = ice;
                lake.cells.blocks[top + COLUMN_CELLS + 1] = log;
            });
            assert_eq!(planted.at(0, depth + 1).0, BlockId::AIR);
            assert_eq!(planted.at(1, depth + 1).0, log);
            assert_eq!(planted.at(2, depth + 1).0, pad);
            let salty = lake.plant(depth, |lake| lake.fill(1..=depth, salt));
            assert_eq!(salty.at(2, depth + 1).0, BlockId::AIR);
        }
        assert_eq!(lake.plant(4, |_| {}).at(2, 5).0, BlockId::AIR);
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
            lake.cells.inner.insert(first, stone);
            lake.cells.blocks[first + 1] = log;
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
        for (bed, plant) in [("base:sand", grass), ("base:gravel", milfoil)] {
            let block = lake.id(bed);
            let planted = lake.plant(3, |lake| lake.fill(0..=0, block));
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

    /// Water plants change nothing on land except along the shores.
    #[test]
    fn dry_land_keeps_its_vegetation() {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let registry = Content::load(root).unwrap().blocks;
        let config = WorldGenConfig::load(root, &registry).unwrap();
        let mut bare = config.clone();
        bare.vegetation.aquatic = Box::default();
        let [planted, bare] = [config, bare].map(|config| {
            Generator::new(0, WorldBorder::DEFAULT_RADIUS, config)
        });
        let (mut dry, mut changed) = (0, 0);
        // A temperate lake with its surroundings and a willow marsh.
        for corner in [IVec2::new(-4, 155), IVec2::new(547, 95)] {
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
