//! Scatter loose items before forage so plants cannot displace earlier decorations.
use std::ops::RangeInclusive;

use glam::IVec2;
use voxelith_core::{BlockId, CHUNK_SIZE, COLUMN_CELLS, LocalIndex};

use crate::{
    BlockLayers, WorldSeed,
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

impl ColumnPass<'_> {
    /// Each world-aligned square contributes at most one loose block.
    const SCATTER_SPACING: i32 = 6;
    /// Distance between blueberry candidates in world blocks.
    const BLUEBERRY_SPACING: i32 = 8;
    /// Probability of a bush at an eligible site.
    const BLUEBERRY_CHANCE: f64 = 0.15;
    /// Include cold taiga edges while keeping the temperate upper limit.
    const BLUEBERRY_TEMPERATURE: RangeInclusive<f32> = -12.0..=20.0;
    /// Forest edges suitable for blueberries.
    const BLUEBERRY_FOREST: RangeInclusive<f32> = 0.2..=0.6;
    /// Distance between bolete candidates in world blocks.
    const BOLETE_SPACING: i32 = 6;
    /// Probability of a bolete at an eligible site.
    const BOLETE_CHANCE: f64 = 0.08;
    /// Minimum forest cover for boletes, including the boundary.
    const BOLETE_MIN_FOREST: f32 = 0.5;
    /// Maximum vertical distance from the mushroom to a canopy leaf.
    const BOLETE_CANOPY_HEIGHT: usize = 12;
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
                let roll =
                    seed.unit(p.x.into(), surface.y.into(), p.y.into(), draw);
                Some((p, site, roll))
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
        // Bushes and mushrooms grow only on dry land.
        let cells = &mut cells.blocks;
        // Both grids use the configured substrates, including taiga podzol.
        for (_, site, roll) in self.scatter_sites(
            surfaces,
            Self::BLUEBERRY_SPACING,
            WorldSeed::BLUEBERRY_JITTER,
            WorldSeed::BLUEBERRY_DRAW,
        ) {
            if roll >= Self::BLUEBERRY_CHANCE || !site.vacant(cells) {
                continue;
            }
            let ground = cells.get(site.ground).expect("in-world terrain");
            if Self::BLUEBERRY_TEMPERATURE.contains(&site.surface.temperature)
                && Self::BLUEBERRY_FOREST.contains(&site.surface.forest)
                && forage.ground.contains(ground)
            {
                // Scatter always occupies the first cell above its original support.
                site.place_above(cells, 1, forage.blueberry);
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
                || site.surface.forest < Self::BOLETE_MIN_FOREST
            {
                continue;
            }
            let ground = cells.get(site.ground).expect("in-world terrain");
            // A bolete can also grow on the bare variant of an eligible grassy soil.
            if !forage.ground.contains(ground)
                && !rules
                    .layers
                    .grass
                    .get(ground)
                    .is_some_and(|id| forage.ground.contains(id))
            {
                continue;
            }
            // Scan only generated cells directly above the mushroom, including overhanging trees.
            let canopy = cells
                .iter()
                .skip(site.above(2))
                .step_by(COLUMN_CELLS)
                .take(Self::BOLETE_CANOPY_HEIGHT)
                .any(|id| rules.trees.is_leaf(*id));
            if canopy {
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
            let wet =
                cells.blocks.get(bed).is_some_and(|&id| layers.is_water(id));
            // The seed draw is unchanged, but occupied sites need no exposure estimate.
            if !wet && !site.vacant(&cells.blocks) {
                continue;
            }
            // Count contiguous cover so ledges expose rock even at low altitude.
            let depth = cells
                .blocks
                .get(..=site.ground)
                .expect("in-world terrain")
                .iter()
                .rev()
                .step_by(COLUMN_CELLS)
                .take(BlockLayers::MAX_SOIL_DEPTH as usize)
                .take_while(|id| scatter.ground.contains(id))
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
            let ground = cells.blocks.get(site.ground);
            let washed = scatter.shells.as_ref().filter(|shells| {
                site.surface.is_washed()
                    && ground.is_some_and(|id| shells.ground.contains(id))
            });
            let item = if roll < stones {
                scatter.stones
            } else if roll < stones + sticks {
                scatter.sticks
            } else if let Some(shells) = washed
                && roll < stones + sticks + Self::SHELL_CHANCE
            {
                let y = site.surface.y.into();
                let channel = WorldSeed::SHELL_PICK;
                shells.pick(rules.seed.hash(p.x.into(), y, p.y.into(), channel))
            } else {
                continue;
            };
            if wet {
                cells.inner.insert(bed, item);
            } else {
                site.place_above(&mut cells.blocks, 1, item);
            }
        }
    }
}
