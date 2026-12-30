//! Keep what is known about a square tile by tile, without hashing any position.
use glam::IVec2;
use voxelith_core::CHUNK_SIZE;

use crate::column::Tile;

/// One value for each tile of a square and of the ring around it, once somebody needs it.
pub(super) struct Grid<T> {
    /// The first tile, which is part of the ring.
    corner: IVec2,
    width: i32,
    tiles: Box<[Option<T>]>,
}

impl<T> Grid<T> {
    /// Start without any value for a square of so many columns.
    pub(super) fn new(square: IVec2, spacing: i32) -> Self {
        let tiles = spacing * CHUNK_SIZE / Tile::SIZE;
        let width = tiles + 2;
        Self {
            corner: square * tiles - 1,
            width,
            tiles: (0..width * width).map(|_| None).collect(),
        }
    }

    /// Number a tile, unless it lies beyond the ring.
    fn index(&self, tile: Tile) -> Option<usize> {
        let at = tile.0 - self.corner;
        let inside = at.min_element() >= 0 && at.max_element() < self.width;
        inside.then(|| (at.y * self.width + at.x).cast_unsigned() as usize)
    }

    /// Read what is known about a tile.
    pub(super) fn get(&self, tile: Tile) -> Option<&T> {
        self.tiles.get(self.index(tile)?)?.as_ref()
    }

    /// Find the place for the value of a tile, which must not lie beyond the ring.
    pub(super) fn slot(&mut self, tile: Tile) -> &mut Option<T> {
        let index = self.index(tile).expect("a tile of the square");
        self.tiles.get_mut(index).expect("a slot per tile")
    }

    /// List the tiles with a value.
    pub(super) fn iter(&self) -> impl Iterator<Item = (Tile, &T)> {
        let tiles = (0..).zip(&self.tiles);
        tiles.filter_map(|(index, value)| {
            let at = IVec2::new(index % self.width, index / self.width);
            Some((Tile(self.corner + at), value.as_ref()?))
        })
    }

    /// Forget all values.
    pub(super) fn clear(&mut self) {
        self.tiles.fill_with(|| None);
    }
}

impl<T: Clone + Default> Grid<Box<[T]>> {
    /// Read the value of one vertical line, if its tile has any.
    pub(super) fn line(&self, p: IVec2) -> Option<&T> {
        let (tile, index) = Tile::of(p);
        self.get(tile)?.get(index)
    }

    /// Change the value of one vertical line. The first one of a tile makes room for all.
    pub(super) fn line_mut(&mut self, p: IVec2) -> &mut T {
        const LINES: usize = (Tile::SIZE * Tile::SIZE) as usize;
        let (tile, index) = Tile::of(p);
        let lines = self.slot(tile);
        let lines =
            lines.get_or_insert_with(|| vec![T::default(); LINES].into());
        lines.get_mut(index).expect("local line")
    }
}
