// Keep persistence separate from in-memory palette operations.
pub mod codec;
mod packed;
pub(crate) use codec::Checksummed;
pub use codec::CodecError;
use packed::PalettedStorage;

use std::{borrow::Cow, collections::BTreeMap, sync::Arc};

use serde::{Deserialize, Serialize};

use crate::{
    Barrel, Blank, BlockId, BlockPos, CELL_COUNT, Cast, ChestSlots, Farm,
    FireState, ItemStack, LocalIndex, SignText, Strung, WORLD_HEIGHT,
};
use glam::{DVec3, IVec3, Vec3};
use typed_builder::TypedBuilder;

/// A block together with the thing that it surrounds: a plant below snow, or
/// whatever stands in water and its ice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellState {
    pub block: BlockId,
    pub inner: Option<BlockId>,
}

impl CellState {
    /// Name the thing inside, or the block itself when it surrounds nothing.
    pub fn occupant(self) -> BlockId {
        self.inner.unwrap_or(self.block)
    }

    /// Name what stays when the occupant leaves: the block around it, or air.
    pub fn vacated(self) -> BlockId {
        self.inner.map_or(BlockId::AIR, |_| self.block)
    }

    /// Exchange the thing inside, or the block itself when it surrounds nothing.
    pub fn with_occupant(self, id: BlockId) -> Self {
        match self.inner {
            Some(_) => Self {
                inner: Some(id),
                ..self
            },
            None => id.into(),
        }
    }

    /// Read the cell above another one. Nothing but air lies above the world, while a layer
    /// that is not loaded stays unknown.
    pub fn above(
        pos: BlockPos,
        cell: impl Fn(BlockPos) -> Option<Self>,
    ) -> Option<Self> {
        let above = BlockPos(pos.0 + IVec3::Y);
        if above.0.y >= WORLD_HEIGHT {
            return Some(BlockId::AIR.into());
        }
        cell(above)
    }

    /// List the block and the thing inside, for rules that either of them can meet.
    pub fn blocks(self) -> impl Iterator<Item = BlockId> {
        std::iter::once(self.block).chain(self.inner)
    }
}

impl From<BlockId> for CellState {
    /// An ordinary block surrounds nothing.
    fn from(block: BlockId) -> Self {
        Self { block, inner: None }
    }
}

/// Uniform chunks allocate no cell array. Paletted chunks store indices
/// starting at the least significant end of each word.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChunkStorage {
    Uniform(BlockId),
    Paletted(PalettedStorage),
}

impl LocalIndex {
    /// Locate the word and bit offset for this cell at the current width.
    #[inline]
    fn packed_location(self, bits: u8) -> (usize, usize) {
        // Each allowed width divides 64, so an entry never spans two words.
        let offset = usize::from(self.0) * usize::from(bits);
        (offset / 64, offset % 64)
    }
}

impl ChunkStorage {
    /// Pack a generated chunk in LocalIndex order without repeated palette searches.
    #[expect(
        clippy::indexing_slicing,
        reason = "the lookup covers the largest input ID"
    )]
    pub fn from_cells(cells: &[BlockId; CELL_COUNT]) -> Self {
        let first = cells[0];
        if cells.iter().all(|&id| id == first) {
            return Self::Uniform(first);
        }

        // Index by block ID so even a full chunk of distinct IDs stays linear.
        let max = cells.iter().map(|id| id.0).max().unwrap_or_default();
        let mut entries = vec![u16::MAX; usize::from(max) + 1];
        let mut palette = Vec::new();
        for &id in cells {
            let entry = &mut entries[usize::from(id.0)];
            if *entry == u16::MAX {
                *entry = palette.len() as u16;
                palette.push(id);
            }
        }
        let bits = match palette.len() {
            ..=16 => 4,
            17..=256 => 8,
            _ => 16,
        };
        // Fold backwards so the first index sits in the least significant bits.
        let words = cells
            .chunks_exact(64 / usize::from(bits))
            .map(|group| {
                group.iter().rfold(0u64, |word, id| {
                    (word << bits) | u64::from(entries[usize::from(id.0)])
                })
            })
            .collect();
        Self::Paletted(PalettedStorage {
            palette,
            bits,
            words,
        })
    }

    /// Leave out the entries of the palette that no cell has any more.
    ///
    /// Edits only ever add entries. A pack can drop a block that is long gone from here, and
    /// nobody should have to know its code then.
    fn compacted(&self) -> Cow<'_, Self> {
        let Self::Paletted(data) = self else {
            return Cow::Borrowed(self);
        };
        let used =
            PalettedStorage::usage(data.palette.len(), data.bits, &data.words);
        if used.expect("a valid layout in memory").contains(&false) {
            Cow::Owned(Self::from_cells(&self.to_cells()))
        } else {
            Cow::Borrowed(self)
        }
    }

    /// Include the sole uniform ID so registry checks never need the layout.
    #[inline]
    pub fn palette(&self) -> &[BlockId] {
        match self {
            Self::Uniform(id) => std::slice::from_ref(id),
            Self::Paletted(data) => &data.palette,
        }
    }

    /// Count the bytes of the packed cells.
    pub fn size(&self) -> usize {
        match self {
            Self::Uniform(id) => size_of_val(id),
            Self::Paletted(data) => {
                size_of_val(&*data.palette) + size_of_val(&*data.words)
            },
        }
    }

    /// Validate runtime IDs separately from the structural checks at decode time.
    pub fn validate_ids(&self, registry_len: usize) -> Result<(), CodecError> {
        if let Some(id) = self
            .palette()
            .iter()
            .find(|id| usize::from(id.0) >= registry_len)
        {
            return Err(CodecError::Corrupt(format!(
                "invalid block ID {}",
                id.0
            )));
        }
        Ok(())
    }

    /// Decode whole rows and arbitrary subranges through the same validated layout.
    #[inline]
    pub fn decode_into(&self, start: LocalIndex, out: &mut [BlockId]) {
        assert!(usize::from(start.0) + out.len() <= CELL_COUNT);
        match self {
            Self::Uniform(id) => out.fill(*id),
            // A padded X seam consumes just one entry.
            Self::Paletted(_) if out.len() == 1 => out.fill(self.get(start)),
            Self::Paletted(data) => match data.bits {
                4 => data.decode_into::<4>(start, out),
                8 => data.decode_into::<8>(start, out),
                16 => data.decode_into::<16>(start, out),
                _ => unreachable!("validated palette width"),
            },
        }
    }

    /// Expand directly on the heap to keep worker stacks small.
    pub fn to_cells(&self) -> Box<[BlockId; CELL_COUNT]> {
        let mut cells: Box<[BlockId; CELL_COUNT]> =
            vec![BlockId::AIR; CELL_COUNT]
                .into_boxed_slice()
                .try_into()
                .expect("fixed chunk size");
        self.decode_into(LocalIndex(0), cells.as_mut_slice());
        cells
    }

    /// Resolve the cell's palette entry without unpacking its neighbours.
    #[inline]
    pub fn get(&self, index: LocalIndex) -> BlockId {
        match self {
            Self::Uniform(id) => *id,
            Self::Paletted(PalettedStorage {
                palette,
                bits,
                words,
            }) => {
                let (slot, shift) = index.packed_location(*bits);
                let word = words.get(slot).expect("cell outside chunk");
                let entry = (word >> shift) & ((1 << bits) - 1);
                *palette.get(entry as usize).expect("invalid palette index")
            },
        }
    }

    /// Change one cell, allocating a palette only on the first distinct write.
    pub fn set(&mut self, index: LocalIndex, id: BlockId) {
        if let Self::Uniform(original) = *self {
            if original == id {
                return;
            }
            *self = Self::Paletted(PalettedStorage {
                palette: vec![original],
                bits: 4,
                words: vec![0; CELL_COUNT / 16],
            });
        }
        let Self::Paletted(data) = self else {
            unreachable!("uniform writes were handled above")
        };
        let entry = data
            .palette
            .iter()
            .position(|&value| value == id)
            .unwrap_or_else(|| {
                let next = data.palette.len();
                if next == 1 << data.bits {
                    data.widen();
                }
                data.palette.push(id);
                next
            });
        let (slot, shift) = index.packed_location(data.bits);
        let word = data.words.get_mut(slot).expect("cell outside chunk");
        let mask = ((1_u64 << data.bits) - 1) << shift;
        *word = (*word & !mask) | ((entry as u64) << shift);
    }
}

/// Every cell of a chunk: one block each, and the few things inside snow, water and ice.
///
/// Light, liquids and weather read only the storage. A clone shares both halves
/// until one of them changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkCells {
    pub storage: Arc<ChunkStorage>,
    pub inner: Arc<BTreeMap<LocalIndex, BlockId>>,
}

impl From<ChunkStorage> for ChunkCells {
    /// Start with blocks that surround nothing.
    fn from(storage: ChunkStorage) -> Self {
        Self {
            storage: Arc::new(storage),
            inner: Arc::default(),
        }
    }
}

impl ChunkCells {
    /// Read the block of a cell, whatever it surrounds.
    #[inline]
    pub fn get(&self, index: LocalIndex) -> BlockId {
        self.storage.get(index)
    }

    /// Read the block together with whatever it surrounds at this index.
    #[inline]
    pub fn cell(&self, index: LocalIndex) -> CellState {
        CellState {
            block: self.get(index),
            inner: self.inner.get(&index).copied(),
        }
    }

    /// Find all blocks of some kinds in the whole layer, in the order of the cells.
    ///
    /// The palette tells in advance whether there are none.
    pub fn find(
        &self,
        wanted: impl Fn(BlockId) -> bool,
    ) -> impl Iterator<Item = (LocalIndex, BlockId)> {
        let some = self.storage.palette().iter().any(|&id| wanted(id));
        let cells = if some { CELL_COUNT } else { 0 };
        (0..cells)
            .map(|cell| LocalIndex(cell as u16))
            .map(|index| (index, self.get(index)))
            .filter(move |&(_, id)| wanted(id))
    }

    /// Replace one cell and return its old state.
    ///
    /// A change on one side keeps the other shared with snapshots.
    pub fn set(&mut self, index: LocalIndex, cell: CellState) -> CellState {
        let old = self.cell(index);
        if old.inner != cell.inner {
            let inner = Arc::make_mut(&mut self.inner);
            if let Some(id) = cell.inner {
                inner.insert(index, id);
            } else {
                inner.remove(&index);
            }
        }
        if old.block != cell.block {
            Arc::make_mut(&mut self.storage).set(index, cell.block);
        }
        old
    }
}

/// A player's removal persists until thaw or the end of the replay window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EnvOffset {
    pub snow: f32,
    pub ice: f32,
    pub year: u32,
}

impl EnvOffset {
    /// Keep the previous calendar year because its winter can span New Year.
    pub fn expired(&self, current_year: u32) -> bool {
        self.year < current_year.saturating_sub(1)
    }

    /// Clamp both channels on thaw and report changes that require a new save.
    pub fn decay(&mut self, snow: f32, ice: f32) -> bool {
        let changed = self.snow > snow || self.ice > ice;
        self.snow = self.snow.min(snow);
        self.ice = self.ice.min(ice);
        changed
    }
}

/// Use runtime stacks in memory and code-based stacks in the disk codec.
#[derive(
    Clone, Copy, Debug, PartialEq, Serialize, Deserialize, TypedBuilder,
)]
pub struct SavedItem<S = ItemStack> {
    pub pos: DVec3,
    pub stack: S,
    pub age: f32,
    // Preserve death-drop identity and its extended lifetime across eviction.
    #[builder(default)]
    pub keep_separate: bool,
    /// Where a thrown weapon points that sticks in a block. Everything else just lies there.
    #[builder(default)]
    pub stuck: Option<Vec3>,
}

impl<S> SavedItem<S> {
    /// Convert the stack, which may be unknown, and keep everything else.
    fn map_stack<T>(
        self,
        convert: impl FnOnce(S) -> Option<T>,
    ) -> Option<SavedItem<T>> {
        Some(
            SavedItem::builder()
                .pos(self.pos)
                .stack(convert(self.stack)?)
                .age(self.age)
                .keep_separate(self.keep_separate)
                .stuck(self.stuck)
                .build(),
        )
    }
}

/// What a block of one of these kinds holds beyond its cell. No two of the kinds share a
/// cell, so one entry per cell is enough.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CellNote {
    /// A blank with a chosen shape.
    Blank(Blank),
    /// Whatever lies on an anvil.
    Anvil(ItemStack),
    /// A mould with metal in it or some of its life behind it.
    Cast(Cast),
    /// How many uses are left of a part of a rope that somebody has hung up.
    Rope(u16),
    /// The text on a sign.
    Sign(SignText),
    /// Whatever is in a barrel.
    Barrel(Barrel),
    /// The strap on a pulley.
    Strap(Strung),
}

/// A chunk tracks player edits separately from its generated cells.
#[derive(Clone, Debug, TypedBuilder)]
pub struct Chunk {
    // Hourly jobs, sibling scans and pending saves share immutable snapshots.
    pub cells: ChunkCells,
    /// A persistent edit since the save queue last captured this chunk.
    /// The queue retains unacknowledged snapshots even while this flag is clear.
    #[builder(default)]
    pub dirty: bool,
    /// Player removal offsets are server-side state, separate from wire storage.
    #[builder(default)]
    pub env_offsets: Arc<BTreeMap<LocalIndex, EnvOffset>>,
    /// The whole world hour in which a player last picked, cut or planted what stands
    /// in a cell. It goes as soon as another plant or block takes the place.
    #[builder(default)]
    pub tended: BTreeMap<LocalIndex, u32>,
    /// Last save snapshot; live entities remain authoritative between saves.
    #[builder(default)]
    pub items: Vec<SavedItem>,
    /// Both pit variants and burning torches have persistent state.
    #[builder(default)]
    pub fires: BTreeMap<LocalIndex, FireState>,
    /// Occupied chests only. A chest without an entry is empty.
    #[builder(default)]
    pub chests: BTreeMap<LocalIndex, ChestSlots>,
    /// How fast food spoils at most in those chests that stood in a cellar when somebody
    /// last looked, see [`crate::Room::cellar`]. It counts while the walls are not loaded.
    #[builder(default)]
    pub cellars: BTreeMap<LocalIndex, f32>,
    /// What blanks, anvils, moulds, ropes, signs, barrels and pulleys hold beyond their
    /// cells. A block
    /// of one of these kinds without an entry is new or empty.
    #[builder(default)]
    pub notes: BTreeMap<LocalIndex, CellNote>,
    /// The water and the growth of all farmland.
    #[builder(default)]
    pub farms: BTreeMap<LocalIndex, Farm>,
    /// Fractional hours matter for fire catch-up even between spoilage ticks.
    #[builder(default)]
    pub saved_time: f64,
}

impl From<ChunkCells> for Chunk {
    /// Freshly generated layers have no player history.
    fn from(cells: ChunkCells) -> Self {
        // Generated chunks start with empty offset and item snapshots.
        Self::builder().cells(cells).build()
    }
}

impl Chunk {
    /// Create an unedited chunk filled with one block type.
    pub fn uniform(id: BlockId) -> Self {
        ChunkCells::from(ChunkStorage::Uniform(id)).into()
    }

    /// Look at the blank at this index, if somebody has chosen its shape.
    pub fn blank(&self, index: LocalIndex) -> Option<Blank> {
        match self.notes.get(&index)? {
            CellNote::Blank(blank) => Some(*blank),
            _ => None,
        }
    }

    /// Look at whatever lies on the anvil at this index.
    pub fn anvil(&self, index: LocalIndex) -> Option<&ItemStack> {
        match self.notes.get(&index)? {
            CellNote::Anvil(stack) => Some(stack),
            _ => None,
        }
    }

    /// Look at the mould at this index, if it is not new.
    pub fn cast(&self, index: LocalIndex) -> Option<Cast> {
        match self.notes.get(&index)? {
            CellNote::Cast(cast) => Some(*cast),
            _ => None,
        }
    }

    /// Tell how many uses are left of the rope at this index, if it is not new.
    pub fn rope(&self, index: LocalIndex) -> Option<u16> {
        match self.notes.get(&index)? {
            CellNote::Rope(left) => Some(*left),
            _ => None,
        }
    }

    /// Read the text on the sign at this index.
    pub fn sign(&self, index: LocalIndex) -> Option<&SignText> {
        match self.notes.get(&index)? {
            CellNote::Sign(text) => Some(text),
            _ => None,
        }
    }

    /// Look into the barrel at this index, if there is anything in it.
    pub fn barrel(&self, index: LocalIndex) -> Option<&Barrel> {
        match self.notes.get(&index)? {
            CellNote::Barrel(barrel) => Some(barrel),
            _ => None,
        }
    }

    /// Look at the strap on the pulley at this index.
    pub fn strap(&self, index: LocalIndex) -> Option<&Strung> {
        match self.notes.get(&index)? {
            CellNote::Strap(strap) => Some(strap),
            _ => None,
        }
    }

    /// Copy the notes that clients see. Ropes keep their wear to the server, and straps come
    /// together with the shafts.
    pub fn client_notes(&self) -> BTreeMap<LocalIndex, CellNote> {
        let notes = self.notes.iter();
        let seen = notes.filter(|(_, note)| {
            !matches!(note, CellNote::Rope(_) | CellNote::Strap(_))
        });
        seen.map(|(&index, note)| (index, note.clone())).collect()
    }

    /// Note something at this index, or forget what was there.
    pub fn set_note(&mut self, index: LocalIndex, note: Option<CellNote>) {
        match note {
            Some(note) => self.notes.insert(index, note),
            None => self.notes.remove(&index),
        };
    }

    /// Read a cell without affecting persistence state.
    #[inline]
    pub fn get(&self, index: LocalIndex) -> BlockId {
        self.cells.get(index)
    }

    /// Read the block together with whatever it surrounds at this index.
    #[inline]
    pub fn cell(&self, index: LocalIndex) -> CellState {
        self.cells.cell(index)
    }

    /// Change a cell without marking a player edit.
    ///
    /// A plain block removes the inner one, even when the outer one is unchanged.
    pub fn set_environment(
        &mut self,
        index: LocalIndex,
        cell: impl Into<CellState>,
    ) {
        let cell = cell.into();
        let old = self.cells.set(index, cell);
        // Replacing a block invalidates its state, but water may freeze around
        // it. Pit transitions must carry their rack and fuel across explicitly.
        if old.occupant() != cell.occupant() {
            self.fires.remove(&index);
            self.chests.remove(&index);
            self.cellars.remove(&index);
            self.notes.remove(&index);
            self.farms.remove(&index);
        }
    }

    /// Apply a player edit and mark the chunk for persistence.
    pub fn set_edited(
        &mut self,
        index: LocalIndex,
        cell: impl Into<CellState>,
    ) {
        self.set_environment(index, cell);
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Exercise width boundaries, sparse IDs and every packed word position.
    #[test]
    fn bulk_storage_uses_minimum_width() {
        let mut cells = [BlockId(u16::MAX); CELL_COUNT];
        assert_eq!(
            ChunkStorage::from_cells(&cells),
            ChunkStorage::Uniform(cells[0])
        );
        assert_eq!(*ChunkStorage::from_cells(&cells).to_cells(), cells);
        for (count, width) in [
            (2, 4),
            (16, 4),
            (17, 8),
            (256, 8),
            (257, 16),
            (CELL_COUNT, 16),
        ] {
            for (i, id) in cells.iter_mut().enumerate() {
                *id = BlockId(u16::MAX - (i % count) as u16);
            }
            let storage = ChunkStorage::from_cells(&cells);
            // Exercise partial words and row boundaries independently of full decoding.
            for start in [0, 1, 15, 31, CELL_COUNT - 33] {
                let mut span = [BlockId::AIR; 33];
                storage.decode_into(LocalIndex(start as u16), &mut span);
                assert_eq!(span, cells.get(start..start + 33).unwrap());
            }
            // Check both directions at every palette-width transition.
            assert_eq!(*storage.to_cells(), cells);
            assert_eq!(ChunkStorage::from_cells(&storage.to_cells()), storage);
            assert_eq!(storage.palette().len(), count);
            assert!(
                matches!(&storage,ChunkStorage::Paletted(data) if data.bits==width)
            );
            for (i, &id) in cells.iter().enumerate() {
                assert_eq!(storage.get(LocalIndex(i as u16)), id);
            }
        }
    }

    /// Widen exactly when full and preserve all previous packed entries.
    #[test]
    fn palette_grows() {
        let mut storage = ChunkStorage::Uniform(BlockId::AIR);
        let mut written = 0;
        // Air occupies the first palette slot before any writes.
        for (count, width) in [(1, 4), (15, 4), (17, 8), (255, 8), (300, 16)] {
            for id in written + 1..=count {
                storage.set(LocalIndex(id), BlockId(id));
                assert_eq!(storage.get(LocalIndex(id)), BlockId(id));
            }
            written = count;
            let ChunkStorage::Paletted(data) = &storage else {
                unreachable!()
            };
            assert_eq!(data.bits, width);
            assert_eq!(data.words.len(), CELL_COUNT * usize::from(width) / 64);
            for id in 0..=count {
                assert_eq!(storage.get(LocalIndex(id)), BlockId(id));
            }
        }
        storage.set(LocalIndex(299), BlockId::AIR);
        assert_eq!(storage.get(LocalIndex(299)), BlockId::AIR);
        assert_eq!(storage.get(LocalIndex(298)), BlockId(298));
        assert!(matches!(
            storage,
            ChunkStorage::Paletted(PalettedStorage { bits: 16, .. })
        ));
    }

    /// Only a changed cell should force allocation in a uniform chunk.
    #[test]
    fn uniform_becomes_paletted() {
        let mut storage = ChunkStorage::Uniform(BlockId(5));
        let last = LocalIndex(32767);
        storage.set(last, BlockId(5));
        assert!(matches!(storage, ChunkStorage::Uniform(BlockId(5))));
        storage.set(last, BlockId(9));
        assert!(matches!(
            storage,
            ChunkStorage::Paletted(PalettedStorage { bits: 4, .. })
        ));
        assert_eq!(storage.get(last), BlockId(9));
        for i in 0..32767 {
            assert_eq!(storage.get(LocalIndex(i)), BlockId(5));
        }
    }

    /// Generated chunks start clean and retain the player's edit.
    #[test]
    fn set_edited_marks_dirty() {
        let mut chunk = Chunk::uniform(BlockId::AIR);
        assert!(!chunk.dirty);
        // Editing a shared snapshot must preserve the worker's old cells.
        let snapshot = chunk.clone();
        assert!(Arc::ptr_eq(&chunk.cells.storage, &snapshot.cells.storage));
        chunk.set_edited(LocalIndex(42), BlockId(7));
        assert_eq!(snapshot.get(LocalIndex(42)), BlockId::AIR);
        assert!(chunk.dirty);
        assert_eq!(chunk.get(LocalIndex(42)), BlockId(7));
    }
}
