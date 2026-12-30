//! Buildings that a pack draws in characters, layer by layer.
use glam::IVec2;
use voxelith_core::CHUNK_SIZE;

use super::{ConfigFile, WorldGenError};

/// A building with something in some of its cells. The land stays as it is in the others.
#[derive(Debug, Clone)]
pub(crate) struct Drawing<T> {
    pub size: IVec2,
    /// Rows from north to south for each layer.
    layers: Box<[Box<[Option<T>]>]>,
}

impl<T: Copy> Drawing<T> {
    /// Take over layers that all have this size.
    pub(super) fn new(size: IVec2, layers: Box<[Box<[Option<T>]>]>) -> Self {
        Self { size, layers }
    }

    /// Count all layers, also those in the ground.
    pub(crate) fn height(&self) -> usize {
        self.layers.len()
    }

    /// Find the place of a cell in every layer.
    fn index(&self, at: IVec2) -> usize {
        (at.y * self.size.x + at.x).cast_unsigned() as usize
    }

    /// Read one vertical line from the lowest layer upwards.
    pub(crate) fn line(
        &self,
        at: IVec2,
    ) -> impl DoubleEndedIterator<Item = Option<T>> + ExactSizeIterator {
        let index = self.index(at);
        let layers = self.layers.iter();
        layers.map(move |layer| layer.get(index).copied().flatten())
    }

    /// Read one cell, which can lie outside.
    pub(super) fn cell(&self, layer: usize, at: IVec2) -> Option<T> {
        let inside = at.cmpge(IVec2::ZERO).all() && at.cmplt(self.size).all();
        let layer = self.layers.get(layer).filter(|_| inside)?;
        layer.get(self.index(at)).copied().flatten()
    }
}

impl ConfigFile<'_> {
    /// A wider drawing would reach beyond the columns whose terrain a column reads anyway.
    const WIDEST: i32 = CHUNK_SIZE;
    /// A pack keeps every turn of a house, so taller drawings would only waste memory.
    const TALLEST: usize = 64;

    /// Require layers of one size that is not too large, and return it.
    pub(super) fn even_layers(
        &self,
        layers: &[Vec<String>],
        path: &str,
    ) -> Result<IVec2, WorldGenError> {
        let path = format!("{path}.layers");
        self.within(&path, layers.len(), Self::TALLEST)?;
        let rows = layers.first().map_or(0, Vec::len);
        let width = layers.first().and_then(|layer| layer.first());
        let width = width.map_or(0, |row| row.chars().count());
        let sides = 1..=Self::WIDEST as usize;
        let even = layers.iter().all(|layer| {
            layer.len() == rows
                && layer.iter().all(|row| row.chars().count() == width)
        });
        if !sides.contains(&rows) || !sides.contains(&width) || !even {
            return Err(self.invalid(format!(
                "{path} must all have the same size of 1 to {} cells",
                Self::WIDEST
            )));
        }
        Ok(IVec2::new(width as i32, rows as i32))
    }
}
