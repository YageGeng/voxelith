//! Find the entries of a book by the block or the item that they are about.

/// The places of all entries about each ID, in the order of their book.
///
/// The crosshair of every frame and the walks of animals ask about blocks, most of which no
/// entry is about, and every look at a bag asks about items. The answer must therefore not
/// take longer the more a pack has to offer.
#[derive(Debug, Clone, Default)]
pub(super) struct Index(Vec<Vec<usize>>);

impl Index {
    /// Add the entry at this place of the book to those of a block or an item. Naming it
    /// several times in a row counts once.
    pub(super) fn add(&mut self, id: u16, place: usize) {
        let id = usize::from(id);
        if id >= self.0.len() {
            self.0.resize_with(id + 1, Vec::new);
        }
        let places = self.0.get_mut(id).expect("indexed entry");
        if places.last() != Some(&place) {
            places.push(place);
        }
    }

    /// Lend the places of all entries about a block or an item.
    pub(super) fn places(&self, id: u16) -> &[usize] {
        self.0.get(usize::from(id)).map_or(&[], Vec::as_slice)
    }

    /// Follow the IDs into the registry of a server, and the entries to their new places in
    /// a book without those that the server lacks.
    pub(super) fn remapped(
        &self,
        id: impl Fn(u16) -> Option<u16>,
        place: impl Fn(usize) -> Option<usize>,
    ) -> Self {
        let mut index = Self::default();
        for (old, places) in (0..=u16::MAX).zip(&self.0) {
            let Some(new) = id(old).filter(|_| !places.is_empty()) else {
                continue;
            };
            for place in places.iter().filter_map(|&it| place(it)) {
                index.add(new, place);
            }
        }
        index
    }
}
