//! Scatter loose stones and sticks on the finished terrain and vegetation.
use glam::IVec2;
use voxelith_core::{
    BlockId, CELL_COUNT, CHUNK_SIZE, COLUMN_CELLS, LocalIndex, WORLD_HEIGHT,
};

use crate::{
    BlockLayers, WorldSeed,
    column::{ColumnPass, Surface},
};

impl ColumnPass<'_> {
    /// Each world-aligned square contributes at most one loose block.
    const SCATTER_SPACING: i32 = 6;
    // Keep the base probability and the two environmental contributions independent.
    const STONE_BASE: f64 = 0.04;
    const STONE_EXPOSURE: f64 = 0.10;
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

    /// Draw disjoint stone and stick intervals so neither probability is diluted by the other.
    pub(crate) fn scatter(
        &self,
        surfaces: &[Surface],
        cells: &mut Vec<BlockId>,
    ) {
        let rules = self.world.rules();
        let Some(scatter) = &rules.layers.scatter else {
            return;
        };
        for (p, index) in self
            .jittered_sites(Self::SCATTER_SPACING, WorldSeed::SCATTER_JITTER)
        {
            let surface = surfaces.get(index).expect("local scatter candidate");
            let y = surface.y;
            if !(0..WORLD_HEIGHT - 1).contains(&y) {
                continue;
            }
            let ground = y.cast_unsigned() as usize * COLUMN_CELLS + index;
            let target = ground + COLUMN_CELLS;
            if cells.get(target).is_some_and(|&id| id != BlockId::AIR) {
                continue;
            }
            // Count contiguous cover so ledges expose rock even at low altitude.
            let depth = cells
                .get(..=ground)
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
            let exposure = self.rock_exposure(surfaces, p, y, depth);
            let stones = Self::STONE_BASE + Self::STONE_EXPOSURE * exposure;
            let roll = rules.seed.unit(
                p.x.into(),
                y.into(),
                p.y.into(),
                WorldSeed::SCATTER_DRAW,
            );
            let block = if roll < stones {
                scatter.stones
            } else if roll
                < stones + Self::STICK_FOREST * f64::from(surface.forest)
            {
                scatter.sticks
            } else {
                continue;
            };
            // Unallocated sky is air until a placement crosses a chunk seam.
            if target >= cells.len() {
                cells.resize(
                    (target / CELL_COUNT + 1) * CELL_COUNT,
                    BlockId::AIR,
                );
            }
            *cells.get_mut(target).expect("in-world loose item") = block;
        }
    }
}
