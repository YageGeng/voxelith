//! Scatter loose items before forage so plants cannot displace earlier decorations.
use std::ops::RangeInclusive;

use glam::IVec2;
use voxelith_core::{
    BlockId, CELL_COUNT, CHUNK_SIZE, COLUMN_CELLS, LocalIndex, WORLD_HEIGHT,
};

use crate::{
    BlockLayers, WorldSeed,
    column::{ColumnPass, Surface},
};

/// A surface cell with a valid placement height in the receiving column.
struct ScatterSite<'a> {
    surface: &'a Surface,
    ground: usize,
}

impl ScatterSite<'_> {
    /// Reject water, trees and earlier placements before scanning soil or canopy.
    fn vacant(&self, cells: &[BlockId]) -> bool {
        // Unallocated sky is air until a successful placement extends the column.
        cells
            .get(self.ground + COLUMN_CELLS)
            .is_none_or(|id| *id == BlockId::AIR)
    }

    /// Write a vacant site, allocating sky only after all placement checks pass.
    fn place(&self, cells: &mut Vec<BlockId>, block: BlockId) {
        let target = self.ground + COLUMN_CELLS;
        if target >= cells.len() {
            cells.resize((target / CELL_COUNT + 1) * CELL_COUNT, BlockId::AIR);
        }
        *cells.get_mut(target).expect("in-world scatter site") = block;
    }
}

impl ColumnPass<'_> {
    /// Each world-aligned square contributes at most one loose block.
    const SCATTER_SPACING: i32 = 6;
    /// Distance between blueberry candidates in world blocks.
    const BLUEBERRY_SPACING: i32 = 8;
    /// Probability of a bush at an eligible site.
    const BLUEBERRY_CHANCE: f64 = 0.15;
    /// Inclusive annual mean temperature range in degrees Celsius.
    const BLUEBERRY_TEMPERATURE: RangeInclusive<f32> = 5.0..=20.0;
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
    ) -> impl Iterator<Item = (IVec2, ScatterSite<'a>, f64)> {
        let seed = self.world.rules().seed;
        self.jittered_sites(spacing, jitter)
            .filter_map(move |(p, index)| {
                let surface =
                    surfaces.get(index).expect("local scatter candidate");
                let y = surface.y;
                if !(0..WORLD_HEIGHT - 1).contains(&y) {
                    return None;
                }
                let ground = y.cast_unsigned() as usize * COLUMN_CELLS + index;
                let roll = seed.unit(p.x.into(), y.into(), p.y.into(), draw);
                Some((p, ScatterSite { surface, ground }, roll))
            })
    }

    /// Give stones and sticks priority over the two independent plant grids.
    pub(crate) fn scatter(
        &self,
        surfaces: &[Surface],
        cells: &mut Vec<BlockId>,
    ) {
        let rules = self.world.rules();
        self.scatter_loose(surfaces, cells);
        let Some(forage) = rules.layers.forage else {
            return;
        };
        // Only configured grass variants support bushes; leave ripening to the server.
        let grass = &rules.layers.grass;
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
                && grass.values().any(|id| id == ground)
            {
                site.place(cells, forage.blueberry);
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
            if !grass.contains_key(ground)
                && !grass.values().any(|id| id == ground)
            {
                continue;
            }
            // Scan only generated cells directly above the mushroom, including overhanging trees.
            let canopy = cells
                .iter()
                .skip(site.ground + 2 * COLUMN_CELLS)
                .step_by(COLUMN_CELLS)
                .take(Self::BOLETE_CANOPY_HEIGHT)
                .any(|id| {
                    rules.trees.species.iter().any(|tree| tree.leaves == *id)
                });
            if canopy {
                site.place(cells, forage.bolete);
            }
        }
    }

    /// Draw disjoint stone and stick intervals so neither probability is diluted by the other.
    fn scatter_loose(&self, surfaces: &[Surface], cells: &mut Vec<BlockId>) {
        let Some(scatter) = &self.world.rules().layers.scatter else {
            return;
        };
        for (p, site, roll) in self.scatter_sites(
            surfaces,
            Self::SCATTER_SPACING,
            WorldSeed::SCATTER_JITTER,
            WorldSeed::SCATTER_DRAW,
        ) {
            // The seed draw is unchanged, but occupied sites need no exposure estimate.
            if !site.vacant(cells) {
                continue;
            }
            // Count contiguous cover so ledges expose rock even at low altitude.
            let depth = cells
                .get(..=site.ground)
                .expect("in-world terrain")
                .iter()
                .rev()
                .step_by(COLUMN_CELLS)
                .take(BlockLayers::MAX_SOIL_DEPTH as usize)
                .take_while(|id| scatter.ground.contains(id))
                .count();
            if depth == 0 {
                continue;
            }
            let exposure =
                self.rock_exposure(surfaces, p, site.surface.y, depth);
            let stones = Self::STONE_BASE + Self::STONE_EXPOSURE * exposure;
            let block = if roll < stones {
                scatter.stones
            } else if roll
                < stones + Self::STICK_FOREST * f64::from(site.surface.forest)
            {
                scatter.sticks
            } else {
                continue;
            };
            site.place(cells, block);
        }
    }
}
