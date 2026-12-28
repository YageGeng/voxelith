//! Find the entries of a book by the block that they are about.
use crate::BlockId;

/// The places of all entries about each block, in the order of their book.
///
/// The crosshair of every frame and the walks of animals ask about blocks, most of which no
/// entry is about. The answer must therefore not take longer the more a pack has to offer.
#[derive(Debug, Clone, Default)]
pub(super) struct BlockIndex(Vec<Vec<usize>>);

impl BlockIndex {
    /// Add the entry at this place of the book to those of a block.
    pub(super) fn add(&mut self, block: BlockId, place: usize) {
        let id = usize::from(block.0);
        if id >= self.0.len() {
            self.0.resize_with(id + 1, Vec::new);
        }
        self.0.get_mut(id).expect("indexed block").push(place);
    }

    /// List the places of all entries about a block.
    pub(super) fn places(
        &self,
        block: BlockId,
    ) -> impl Iterator<Item = usize> + '_ {
        let places = self.0.get(usize::from(block.0));
        places.into_iter().flatten().copied()
    }
}
