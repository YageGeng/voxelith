//! The dense cells of one column while it is decorated.
use std::{collections::BTreeMap, sync::Arc};

use voxelith_core::{
    BlockId, BlockPos, CELL_COUNT, CHUNK_LAYERS, COLUMN_CELLS, ChunkCells,
    ChunkStorage, LocalIndex, WORLD_HEIGHT,
};

use super::Surface;

/// Cells are numbered upwards layer by layer, like those of the chunks they become.
pub(crate) struct ColumnCells {
    /// The sky stays unallocated until something reaches it.
    blocks: Vec<BlockId>,
    /// Water keeps its cell, so whatever stands in it is recorded beside the blocks.
    inner: BTreeMap<usize, BlockId>,
}

impl From<Vec<BlockId>> for ColumnCells {
    /// Start with nothing in the water.
    fn from(blocks: Vec<BlockId>) -> Self {
        Self {
            blocks,
            inner: BTreeMap::new(),
        }
    }
}

impl ColumnCells {
    /// Address one cell of a vertical line in a column. Nothing lies below the world, so a
    /// negative height means the lowest cell.
    pub(crate) fn index(y: i32, line: usize) -> usize {
        y.max(0).cast_unsigned() as usize * COLUMN_CELLS + line
    }

    /// Address the cell of a place in its column.
    pub(crate) fn of(pos: BlockPos) -> usize {
        Self::index(pos.0.y, pos.local().column())
    }

    /// Read a cell. Unallocated sky is air.
    pub(crate) fn at(&self, cell: usize) -> BlockId {
        self.blocks.get(cell).copied().unwrap_or(BlockId::AIR)
    }

    /// Replace a cell and allocate the sky up to it.
    pub(crate) fn put(&mut self, cell: usize, block: BlockId) {
        if cell >= self.blocks.len() {
            let chunks = cell / CELL_COUNT + 1;
            self.blocks.resize(chunks * CELL_COUNT, BlockId::AIR);
        }
        *self.blocks.get_mut(cell).expect("allocated cell") = block;
    }

    /// Read what stands in the water of a cell.
    pub(crate) fn within(&self, cell: usize) -> Option<BlockId> {
        self.inner.get(&cell).copied()
    }

    /// Put something into the water of a cell.
    pub(crate) fn sink(&mut self, cell: usize, block: BlockId) {
        self.inner.insert(cell, block);
    }

    /// Walk from a cell straight down to the floor of the world.
    pub(crate) fn down(cell: usize) -> impl Iterator<Item = usize> {
        (0..=cell).rev().step_by(COLUMN_CELLS)
    }
}

impl From<ColumnCells> for [ChunkCells; CHUNK_LAYERS as usize] {
    /// Pack the layers in storage order and hand each its share of the inner blocks.
    fn from(cells: ColumnCells) -> Self {
        let (layers, _) = cells.blocks.as_chunks::<CELL_COUNT>();
        let mut inner = cells.inner.into_iter().peekable();
        std::array::from_fn(|layer| {
            let storage = layers.get(layer).map_or(
                ChunkStorage::Uniform(BlockId::AIR),
                ChunkStorage::from_cells,
            );
            let within = |cell: &(usize, _)| cell.0 / CELL_COUNT == layer;
            let table = std::iter::from_fn(|| inner.next_if(within))
                .map(|(i, id)| (LocalIndex((i % CELL_COUNT) as u16), id));
            ChunkCells {
                storage: storage.into(),
                inner: Arc::new(table.collect()),
            }
        })
    }
}

/// Address the cells above one place of the surface.
pub(crate) struct SurfaceSite<'a> {
    pub(crate) surface: &'a Surface,
    pub(crate) ground: usize,
}

impl<'a> SurfaceSite<'a> {
    /// Exclude missing surfaces, the mouths of caves, houses and the ceiling before computing
    /// a dense index.
    pub(crate) fn new(surface: &'a Surface, index: usize) -> Option<Self> {
        let grows =
            !surface.is_barren() && (0..WORLD_HEIGHT - 1).contains(&surface.y);
        grows.then(|| Self {
            surface,
            ground: surface.y.cast_unsigned() as usize * COLUMN_CELLS + index,
        })
    }

    /// Address the cell at a height above this surface, where one touches the ground.
    pub(crate) fn above(&self, height: usize) -> usize {
        self.ground + height * COLUMN_CELLS
    }

    /// Reject water, trees and earlier placements before scanning soil or canopy.
    pub(crate) fn vacant(&self, cells: &ColumnCells) -> bool {
        cells.at(self.above(1)) == BlockId::AIR
    }

    /// Place into a free cell above this surface without moving the ground index.
    pub(crate) fn place_above(
        &self,
        cells: &mut ColumnCells,
        height: usize,
        block: BlockId,
    ) -> bool {
        // Check the real height before extending the column across a chunk seam.
        let remaining =
            (WORLD_HEIGHT - self.surface.y).cast_unsigned() as usize;
        let target = self.above(height);
        if !(1..remaining).contains(&height) || cells.at(target) != BlockId::AIR
        {
            return false;
        }
        cells.put(target, block);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl ColumnCells {
        /// Everything allocated so far, for tests that compare whole layers.
        pub(crate) fn blocks(&self) -> &[BlockId] {
            &self.blocks
        }

        /// Everything that stands in water, for tests that count or compare it.
        pub(crate) fn inner(&self) -> &BTreeMap<usize, BlockId> {
            &self.inner
        }
    }

    /// Reading leaves the sky unallocated, and writing fills it up by whole chunks.
    #[test]
    fn writes_allocate_whole_chunks() {
        let mut cells = ColumnCells::from(Vec::new());
        assert_eq!(cells.at(CELL_COUNT), BlockId::AIR);
        assert!(cells.blocks().is_empty());
        cells.put(CELL_COUNT, BlockId(7));
        assert_eq!(cells.blocks().len(), 2 * CELL_COUNT);
        assert_eq!(cells.at(CELL_COUNT), BlockId(7));
        cells.put(3, BlockId(5));
        assert_eq!(cells.blocks().len(), 2 * CELL_COUNT);
        let below = ColumnCells::down(2 * COLUMN_CELLS + 9);
        assert!(below.eq([2, 1, 0].map(|y| y * COLUMN_CELLS + 9)));
    }
}
