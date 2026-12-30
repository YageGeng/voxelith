//! Scatter loose items before forage so plants cannot displace earlier decorations.
use std::ops::RangeInclusive;

use glam::IVec2;
use voxelith_climate::{CalendarConfig, Latitude};
use voxelith_core::{Berry, BlockId, CHUNK_SIZE, Climate, LocalIndex};

use crate::{
    BlockLayers, ColumnRules, LayerBlock, WorldSeed,
    column::{ColumnCells, ColumnPass, Surface, SurfaceSite},
    config::Shells,
};

impl Shells<BlockId> {
    /// Give every kind the same chance.
    fn pick(&self, draw: u64) -> BlockId {
        let index = draw % self.blocks.len() as u64;
        *self.blocks.get(index as usize).expect("listed shell")
    }
}

impl Surface {
    /// Boletes need the shade of a dense forest.
    pub(crate) fn may_grow_boletes(&self) -> bool {
        self.forest >= ColumnPass::BOLETE_MIN_FOREST
    }

    /// Berries need the climate that their bush names, and the edge of a forest.
    pub(crate) fn may_grow(&self, berry: &Berry) -> bool {
        ColumnPass::BERRY_FOREST.contains(&self.forest)
            && berry.habitat.judge(self.temperature, self.rainfall)
                == Climate::Suitable
    }
}

impl BlockLayers {
    /// Recognize the bushes, which feed nobody out of season.
    pub(crate) fn is_bush(&self, plant: BlockId) -> bool {
        let forage = self.forage.iter();
        let mut berries = forage.flat_map(|forage| &forage.berries);
        berries.any(|berry| berry.green == plant)
    }

    /// Check the soil of forage, which can also be the bare variant of a grassy one.
    fn feeds_forage(&self, ground: BlockId) -> bool {
        self.forage.as_ref().is_some_and(|forage| {
            forage.ground.contains(&ground)
                || self
                    .grass
                    .get(&ground)
                    .is_some_and(|id| forage.ground.contains(id))
        })
    }
}

impl ColumnRules {
    /// List the berries that are ripe at this latitude when the world begins.
    pub(crate) fn first_berries(&self, z: i32) -> impl Iterator<Item = &Berry> {
        let calendar = CalendarConfig::default();
        // The first month does not depend on the length of a month.
        let date = calendar.new_world_in(self.start).date(&calendar);
        let month = date.local_month(Latitude::at(z).hemisphere);
        let forage = self.layers.forage.iter();
        forage
            .flat_map(|forage| &forage.berries)
            .filter(move |berry| berry.months.contains(&month))
    }

    /// Tell whether this pack has a tree and some dry ground for boletes at all.
    pub(crate) fn has_boletes(&self) -> bool {
        self.trees.may_grow()
            && self.has_ground(|id| self.layers.feeds_forage(id))
    }

    /// Tell whether some berries are ripe near the origin on the first day.
    pub(crate) fn has_berries(&self) -> bool {
        self.first_berries(0).next().is_some()
            && self.has_ground(|id| self.layers.feeds_forage(id))
    }

    /// Look for a block of this kind among everything that dry land can consist of.
    pub(crate) fn has_ground(&self, feeds: impl Fn(BlockId) -> bool) -> bool {
        let layers = &self.layers;
        let soil = layers.layers.iter().any(|layer| match &layer.block {
            LayerBlock::Single(id) => feeds(*id),
            LayerBlock::ByFertility(choices) => {
                choices.iter().any(|&(_, id)| feeds(id))
            },
        });
        // The rock lies open wherever no layer covers it.
        let rocks = self.strata.beds.iter().map(|(bed, _)| bed.block);
        let mut others = [self.strata.base_rock, layers.beach]
            .into_iter()
            .chain(rocks)
            .chain(self.deposits.iter().map(|(deposit, _)| deposit.top));
        soil || others.any(feeds)
    }
}

impl ColumnPass<'_> {
    /// Each world-aligned square contributes at most one loose block.
    const SCATTER_SPACING: i32 = 6;
    /// Distance between the candidates for berry bushes in world blocks.
    const BERRY_SPACING: i32 = 8;
    /// Probability of a bush of one kind at a site that suits it.
    const BERRY_CHANCE: f64 = 0.15;
    /// All berries grow along the edges of forests.
    const BERRY_FOREST: RangeInclusive<f32> = 0.2..=0.6;
    /// Distance between bolete candidates in world blocks.
    const BOLETE_SPACING: i32 = 6;
    /// Probability of a bolete at an eligible site.
    const BOLETE_CHANCE: f64 = 0.08;
    /// Minimum forest cover for boletes, including the boundary.
    const BOLETE_MIN_FOREST: f32 = 0.5;
    /// Maximum vertical distance from a loose block to the leaves that shade it.
    const CANOPY_HEIGHT: usize = 12;
    /// Stone probability on fully covered flat ground.
    const STONE_BASE: f64 = 0.04;
    /// Extra stone probability on fully exposed ground.
    const STONE_EXPOSURE: f64 = 0.10;
    /// Stick probability at full forest cover.
    const STICK_FOREST: f64 = 0.12;
    /// Probability of a shell on ground that the sea washes.
    const SHELL_CHANCE: f64 = 0.10;
    /// A two-block step between cardinal neighbours gives full slope exposure.
    const EXPOSED_STEP: f64 = 2.;
    /// Give equal weight to slope and the loss of cover from full depth to one block.
    const SLOPE_WEIGHT: f64 = 0.5;

    /// Estimate local exposure without building neighbouring terrain at column edges.
    fn rock_exposure(
        &self,
        surfaces: &[Surface],
        p: IVec2,
        y: i32,
        depth: usize,
    ) -> f64 {
        let local = p - self.origin;
        let step = [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y]
            .into_iter()
            .filter_map(|delta| {
                let q = local + delta;
                if q.min_element() < 0 || q.max_element() >= CHUNK_SIZE {
                    return None;
                }
                let i = LocalIndex::column_index(
                    q.x.cast_unsigned() as u8,
                    q.y.cast_unsigned() as u8,
                );
                surfaces.get(i).map(|s| s.y.abs_diff(y))
            })
            .max()
            .unwrap_or(0);
        let slope = (f64::from(step) / Self::EXPOSED_STEP).min(1.);
        let full = f64::from(BlockLayers::MAX_SOIL_DEPTH);
        let thin = (full - depth as f64) / (full - 1.);
        slope * Self::SLOPE_WEIGHT + thin * (1. - Self::SLOPE_WEIGHT)
    }

    /// Look for leaves right above the ground, also those of trees that lean over it.
    pub(crate) fn is_shaded(
        &self,
        site: &SurfaceSite<'_>,
        cells: &ColumnCells,
    ) -> bool {
        let trees = &self.world.rules().trees;
        (2..2 + Self::CANOPY_HEIGHT)
            .any(|height| trees.is_leaf(cells.at(site.above(height))))
    }

    /// Map world-space jitter to the same ground index and seed coordinates for each grid.
    fn scatter_sites<'a>(
        &self,
        surfaces: &'a [Surface],
        spacing: i32,
        jitter: [u32; 2],
        draw: u32,
    ) -> impl Iterator<Item = (IVec2, SurfaceSite<'a>, f64)> {
        let seed = self.world.rules().seed;
        self.jittered_sites(spacing, jitter)
            .filter_map(move |(p, index)| {
                let surface =
                    surfaces.get(index).expect("local scatter candidate");
                let site = SurfaceSite::new(surface, index)?;
                Some((p, site, seed.at(p, surface.y).unit(draw)))
            })
    }

    /// Give stones and sticks priority over the two independent plant grids.
    pub(crate) fn scatter(
        &self,
        surfaces: &[Surface],
        cells: &mut ColumnCells,
    ) {
        let rules = self.world.rules();
        self.scatter_loose(surfaces, cells);
        let Some(forage) = &rules.layers.forage else {
            return;
        };
        // Bushes and mushrooms grow only on dry land. Both grids use the
        // configured substrates, including taiga podzol.
        // Disjoint intervals of one draw keep the kinds from displacing each other.
        let kinds = forage.berries.len() as f64;
        let chance = Self::BERRY_CHANCE.min(1. / kinds);
        for (_, site, roll) in self.scatter_sites(
            surfaces,
            Self::BERRY_SPACING,
            WorldSeed::BERRY_JITTER,
            WorldSeed::BERRY_DRAW,
        ) {
            #[expect(
                clippy::cast_sign_loss,
                reason = "a roll is never negative"
            )]
            let kind = (roll / chance) as usize;
            let Some(berry) = forage.berries.get(kind) else {
                continue;
            };
            if site.surface.may_grow(berry)
                && site.vacant(cells)
                && forage.ground.contains(&cells.at(site.ground))
            {
                // Scatter always occupies the first cell above its original support.
                site.place_above(cells, 1, berry.green);
            }
        }
        for (_, site, roll) in self.scatter_sites(
            surfaces,
            Self::BOLETE_SPACING,
            WorldSeed::BOLETE_JITTER,
            WorldSeed::BOLETE_DRAW,
        ) {
            if roll >= Self::BOLETE_CHANCE
                || !site.vacant(cells)
                || !site.surface.may_grow_boletes()
            {
                continue;
            }
            if !rules.layers.feeds_forage(cells.at(site.ground)) {
                continue;
            }
            if self.is_shaded(&site, cells) {
                site.place_above(cells, 1, forage.bolete);
            }
        }
    }

    /// Draw disjoint intervals so that no loose item dilutes the chance of another.
    fn scatter_loose(&self, surfaces: &[Surface], cells: &mut ColumnCells) {
        let rules = self.world.rules();
        let layers = &rules.layers;
        let Some(scatter) = &layers.scatter else {
            return;
        };
        for (p, site, roll) in self.scatter_sites(
            surfaces,
            Self::SCATTER_SPACING,
            WorldSeed::SCATTER_JITTER,
            WorldSeed::SCATTER_DRAW,
        ) {
            let bed = site.above(1);
            let wet = layers.is_water(cells.at(bed));
            // Occupied sites need no exposure estimate.
            if !wet && !site.vacant(cells) {
                continue;
            }
            // Count contiguous cover so ledges expose rock even at low altitude.
            let depth = ColumnCells::down(site.ground)
                .take(BlockLayers::MAX_SOIL_DEPTH as usize)
                .take_while(|&cell| scatter.ground.contains(&cells.at(cell)))
                .count();
            let stones = if depth > 0 && (!wet || scatter.sinks) {
                let exposure =
                    self.rock_exposure(surfaces, p, site.surface.y, depth);
                Self::STONE_BASE + Self::STONE_EXPOSURE * exposure
            } else {
                0.
            };
            // Sticks would float away.
            let sticks = if depth > 0 && !wet {
                Self::STICK_FOREST * f64::from(site.surface.forest)
            } else {
                0.
            };
            let washed = scatter.shells.as_ref().filter(|shells| {
                site.surface.is_washed()
                    && shells.ground.contains(&cells.at(site.ground))
            });
            let item = if roll < stones {
                scatter.stones
            } else if roll < stones + sticks {
                scatter.sticks
            } else if let Some(shells) = washed
                && roll < stones + sticks + Self::SHELL_CHANCE
            {
                let draw = rules.seed.at(p, site.surface.y);
                shells.pick(draw.hash(WorldSeed::SHELL_PICK))
            } else {
                continue;
            };
            if wet {
                cells.sink(bed, item);
            } else {
                site.place_above(cells, 1, item);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use voxelith_core::ColumnPos;

    use super::*;
    use crate::tests::Grove;
    use voxelith_core::{CELL_COUNT, COLUMN_CELLS, SEA_LEVEL};

    /// Compare each placement with the same terrain and trees before scattering.
    #[test]
    fn loose_items_deterministic_and_on_surface() {
        let mut grove = Grove::load();
        // Isolate loose items so plants cannot change the reference diff.
        grove.pack.config.layers.forage = None;
        // Otherwise a removed stone can expose one or two plant cells in the reference.
        grove.pack.config.vegetation.communities = Box::default();
        grove.pack.config.vegetation.aquatic = Box::default();
        grove.pack.config.layers.scatter.as_mut().unwrap().shells = None;
        let [stones, sticks, fresh, salt] =
            ["loose-stones", "loose-sticks", "water-fresh", "water-salt"]
                .map(|name| grove.pack.id(name));
        let ground = [
            "soil-poor",
            "soil-low",
            "soil-medium",
            "soil-high",
            "soil-poor-grass",
            "soil-low-grass",
            "soil-medium-grass",
            "soil-high-grass",
            "sand",
            "gravel",
        ]
        .map(|name| grove.pack.id(name));
        // Cross a vertical chunk seam, then repeat on snow, in a lake and in the sea.
        let sea = SEA_LEVEL;
        for (forest, temperature, y, water, expected) in [
            (1., 6., sea + CHUNK_SIZE - 1, None, [true, true]),
            (0., 6., sea + CHUNK_SIZE - 1, None, [true, false]),
            (1., -12., sea - 1, None, [false, false]),
            (1., 6., sea - 2, Some(fresh), [true, false]),
            (1., 6., sea - 2, Some(salt), [true, false]),
        ] {
            grove.surface.forest = forest;
            grove.surface.temperature = temperature;
            grove.surface.y = y;
            grove.surface.seaside = water == Some(salt);
            let column = ColumnPos(IVec2::NEG_ONE);
            let generated = grove.world(3).generate_column(column);
            assert!(generated == grove.world(3).generate_column(column));
            let scatter = grove.pack.config.layers.scatter.take();
            let bare = grove.world(3).generate_column(column);
            grove.pack.config.layers.scatter = scatter;
            let support = &bare[(y / CHUNK_SIZE).cast_unsigned() as usize];
            let mut sites = HashSet::new();
            let mut found = [false; 2];
            for (layer, (after, before)) in
                generated.iter().zip(&bare).enumerate()
            {
                if after == before {
                    continue;
                }
                for index in 0..CELL_COUNT {
                    let [new, old] = [after, before]
                        .map(|chunk| chunk.cell(LocalIndex(index as u16)));
                    if new == old {
                        continue;
                    }
                    // Dry items fill the air and stones on a bed keep their water.
                    let id = new.occupant();
                    if new.inner.is_some() {
                        assert_eq!(
                            [new.block, old.block].map(Some),
                            [water; 2]
                        );
                    } else {
                        assert_eq!(old, BlockId::AIR.into());
                    }
                    assert!(id == stones || id == sticks);
                    found[usize::from(id == sticks)] = true;
                    let height = layer as i32 * CHUNK_SIZE
                        + (index / COLUMN_CELLS) as i32;
                    assert_eq!(height, y + 1);
                    let local = LocalIndex::from_column(
                        index % COLUMN_CELLS,
                        y.rem_euclid(CHUNK_SIZE) as u8,
                    );
                    assert!(ground.contains(&support.get(local)));
                    let (x, _, z) = local.xyz();
                    let p = column.origin() + IVec2::new(x.into(), z.into());
                    assert!(sites.insert(p.div_euclid(IVec2::splat(6))));
                }
            }
            assert_eq!(found, expected);
        }
    }

    /// Shells lie on the sand on both sides of the waterline, beside the other items.
    #[test]
    fn shells_lie_on_washed_sand() {
        let mut grove = Grove::load();
        grove.pack.config.layers.forage = None;
        grove.pack.config.vegetation.communities = Box::default();
        grove.pack.config.vegetation.aquatic = Box::default();
        grove.surface.forest = 0.;
        let sea = SEA_LEVEL;
        let mut kinds = HashSet::new();
        for (y, seaside, expected) in [
            (sea + 2, true, false),
            (sea + 1, true, true),
            (sea - 1, true, true),
            (sea - 2, true, true),
            (sea - 17, true, true),
            (sea - 18, true, false),
            // Neither a meadow at the same height nor the bed of a lake.
            (sea, false, false),
            (sea - 4, false, false),
        ] {
            (grove.surface.y, grove.surface.seaside) = (y, seaside);
            let world = grove.world(5);
            let scatter = grove.pack.config.layers.scatter.as_mut().unwrap();
            let shells = scatter.shells.take().unwrap();
            let bare = grove.world(5);
            let mut count = 0;
            for column in [
                ColumnPos(IVec2::NEG_ONE),
                ColumnPos(IVec2::NEG_X),
                ColumnPos(IVec2::NEG_Y),
                ColumnPos(IVec2::ZERO),
            ] {
                let layer = ((y + 1) / CHUNK_SIZE).cast_unsigned() as usize;
                let [after, before] = [&world, &bare]
                    .map(|world| world.generate_column(column)[layer].clone());
                for i in (0..CELL_COUNT as u16).map(LocalIndex) {
                    let [new, old] = [&after, &before].map(|c| c.cell(i));
                    if new == old {
                        continue;
                    }
                    // Stones and the water keep their cells.
                    assert_eq!(old.inner, None, "{y}");
                    let height = i32::from(i.xyz().1);
                    assert_eq!(height, (y + 1).rem_euclid(CHUNK_SIZE));
                    if new.inner.is_some() {
                        assert_eq!(new.block, old.block, "{y}");
                    } else {
                        assert_eq!(old, BlockId::AIR.into(), "{y}");
                    }
                    assert!(shells.blocks.contains(&new.occupant()), "{y}");
                    kinds.insert(new.occupant());
                    count += 1;
                }
            }
            assert_eq!(count > 0, expected, "{y}, {seaside}");
            // One square of 36 cells in ten.
            assert!(count < 25, "{count} at {y}");
            grove.pack.config.layers.scatter.as_mut().unwrap().shells =
                Some(shells);
        }
        assert_eq!(kinds.len(), 3);
    }

    /// Compare complete columns with a loose-items-only reference at the same seed.
    #[test]
    fn bushes_and_mushrooms_deterministic_and_placed() {
        let mut grove = Grove::load();
        // Keep the reference air above grass soil when forage is switched off.
        grove.pack.config.vegetation.communities = Box::default();
        // Keep only IDs across the temporary removal of the configured ground list.
        let forage = grove.pack.config.layers.forage.as_ref().unwrap();
        let (berries, bolete) = (forage.berries.clone(), forage.bolete);
        assert_eq!(berries.len(), 4);
        // The ground is the last row of a chunk. Both plants and the entire
        // canopy check belong to the next chunk, even if it began as sky.
        let y = SEA_LEVEL + CHUNK_SIZE - 1;
        grove.surface.y = y;
        let layer = ((y + 1) / CHUNK_SIZE).cast_unsigned() as usize;
        let leaves = grove
            .pack
            .config
            .trees
            .species
            .iter()
            .map(|tree| tree.leaves)
            .collect::<Vec<_>>();
        let podzol = grove.pack.id("podzol");
        // Include the cold forest edge where both grids can land on podzol.
        for (temperature, forest) in [
            (5., 0.2),
            (20., 0.6),
            (4., 0.4),
            (4., 0.5),
            (21., 0.4),
            (10., 0.19),
            (10., 0.61),
            (10., 1.),
            (-12., 1.),
        ] {
            grove.surface.temperature = temperature;
            grove.surface.forest = forest;
            let world = grove.world(1);
            let repeat = grove.world(1);
            let forage = grove.pack.config.layers.forage.take().unwrap();
            let reference = grove.world(1);
            grove.pack.config.layers.forage = Some(forage);

            let grass = &grove.pack.config.layers.grass;
            let mut bushes = HashSet::new();
            let suited: HashSet<_> = berries
                .iter()
                .filter(|berry| {
                    let [coldest, warmest] = berry.habitat.temperature;
                    (coldest..=warmest).contains(&temperature)
                        && (0.2..=0.6).contains(&forest)
                })
                .map(|berry| berry.green)
                .collect();
            let mut boletes = false;
            for column in [
                ColumnPos(IVec2::NEG_ONE),
                ColumnPos(IVec2::NEG_X),
                ColumnPos(IVec2::NEG_Y),
                ColumnPos(IVec2::ZERO),
            ] {
                let generated = world.generate_column(column);
                assert!(generated == repeat.generate_column(column));
                let before = reference.generate_column(column);
                for i in 0..COLUMN_CELLS {
                    let at = |dy| {
                        generated[layer].get(LocalIndex::from_column(i, dy))
                    };
                    let id = at(0);
                    let old = before[layer].get(LocalIndex::from_column(i, 0));
                    if id == old {
                        continue;
                    }
                    // A changed cell must have been empty even after loose items were placed.
                    assert_eq!(old, BlockId::AIR);
                    let ground = generated[layer - 1].get(
                        LocalIndex::from_column(i, (CHUNK_SIZE - 1) as u8),
                    );
                    let forage_ground = grass.values().any(|&g| g == ground)
                        || ground == podzol;
                    if suited.contains(&id) {
                        assert!(forage_ground);
                        bushes.insert(id);
                    } else {
                        assert_eq!(id, bolete);
                        assert!(
                            forest >= 0.5
                                && (forage_ground
                                    || grass.contains_key(&ground))
                        );
                        assert!((1..=12).any(|dy| leaves.contains(&at(dy))));
                        boletes = true;
                    }
                }
            }
            assert_eq!(bushes, suited, "{temperature} {forest}");
            if forest >= 1. && temperature > 0. {
                assert!(boletes);
            }
        }
    }

    /// Hold candidate draws fixed while moving the canopy and blocking every target.
    #[test]
    fn forage_respects_canopy_limit_and_occupied_cells() {
        let mut grove = Grove::load();
        let loose = grove.pack.config.layers.scatter.take().unwrap();
        let layers = &grove.pack.config.layers;
        let forage = layers.forage.as_ref().unwrap();
        let (&soil, &grass) = layers.grass.iter().next().unwrap();
        let leaf = grove.pack.config.trees.species[0].leaves;
        let world = grove.world(2);
        let pass = ColumnPass::new(&world, ColumnPos::default());
        grove.surface.y = 0;
        grove.surface.forest = 0.5;
        let podzol = grove.pack.id("podzol");
        // Use bare soil to isolate mushrooms and grass to exercise both grids.
        for (ground, distance, occupied, bush, mushroom) in [
            (soil, 12, BlockId::AIR, false, true),
            (soil, 13, BlockId::AIR, false, false),
            (grass, 12, BlockId::AIR, true, true),
            (podzol, 12, BlockId::AIR, true, true),
            (grass, 12, loose.stones, false, false),
            (grass, 12, loose.sticks, false, false),
            (grass, 12, layers.fresh_water, false, false),
            (layers.snow_layers[0], 12, BlockId::AIR, false, false),
        ] {
            let mut cells = vec![BlockId::AIR; CELL_COUNT];
            let rows = cells.as_chunks_mut::<COLUMN_CELLS>().0;
            rows[0].fill(ground);
            rows[1].fill(occupied);
            rows[1 + distance].fill(leaf);
            // Test the cold threshold independently of the topsoil selector.
            grove.surface.temperature = if ground == podzol { -8. } else { 6. };
            let mut cells = ColumnCells::from(cells);
            pass.scatter(&[grove.surface; COLUMN_CELLS], &mut cells);
            let targets = &cells.blocks()[COLUMN_CELLS..2 * COLUMN_CELLS];
            let bushes = forage.berries.iter().map(|berry| berry.green);
            let grown = bushes.filter(|green| targets.contains(green)).count();
            assert_eq!(grown > 0, bush);
            assert_eq!(targets.contains(&forage.bolete), mushroom);
            if occupied != BlockId::AIR {
                assert!(targets.iter().all(|&id| id == occupied));
            }
        }
    }
}
