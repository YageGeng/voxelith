//! Find the entries of a book by the block or the item that they are about.
use super::def::Remap;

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

/// An entry of a [`Book`], which knows the blocks or items that it is about.
pub(super) trait Entry: Sized {
    /// The raw IDs of the blocks or items under which the book finds this entry.
    fn keys(&self) -> impl Iterator<Item = u16>;

    /// Follow every ID into the registry of a server. Without one of them the entry is gone.
    fn remapped(&self, ids: &Remap<'_>) -> Option<Self>;
}

/// Entries in pack and file order, found by the blocks or items that they are about.
#[derive(Debug, Clone)]
pub struct Book<T> {
    pub(super) entries: Vec<T>,
    pub(super) index: Index,
}

impl<T> Default for Book<T> {
    /// A book without any entry.
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            index: Index::default(),
        }
    }
}

impl<T> Book<T> {
    /// List every entry.
    pub fn all(&self) -> &[T] {
        &self.entries
    }
}

// Only adding and remapping need the keys. The bound sits on those methods, which only the
// crate can call, so that the public type does not name a private trait.
impl<T> Book<T> {
    /// Add an entry under every one of its keys.
    pub(super) fn push(&mut self, entry: T)
    where
        T: Entry,
    {
        for key in entry.keys() {
            self.index.add(key, self.entries.len());
        }
        self.entries.push(entry);
    }

    /// List the entries about a block or an item, by its raw ID.
    pub(super) fn about(&self, id: u16) -> impl Iterator<Item = &T> {
        let places = self.index.places(id).iter();
        places.filter_map(|&place| self.entries.get(place))
    }

    /// Find the first entry about a block or an item, for books with one entry each.
    pub(super) fn first_about(&self, id: u16) -> Option<&T> {
        self.about(id).next()
    }

    /// Leave out the entries that the server does not know.
    pub(super) fn remapped(&self, ids: &Remap<'_>) -> Self
    where
        T: Entry,
    {
        let mut book = Self::default();
        let known = self.entries.iter().filter_map(|it| it.remapped(ids));
        known.for_each(|entry| book.push(entry));
        book
    }
}
