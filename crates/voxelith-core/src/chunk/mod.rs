// Keep persistence separate from in-memory palette operations.
pub mod codec;
mod packed;
pub use codec::CodecError;
use packed::PalettedStorage;

use std::{collections::BTreeMap, sync::Arc};

use serde::{Deserialize, Serialize};

use crate::{
    BlockId, CELL_COUNT, ChestSlots, FireState, ItemStack, LocalIndex,
};
use glam::DVec3;
use typed_builder::TypedBuilder;

/// Keep a cell's visible block and any plant buried beneath its snow together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellState {
    pub block: BlockId,
    pub buried: Option<BlockId>,
}

impl From<BlockId> for CellState {
    /// An ordinary block replacement carries no buried plant.
    fn from(block: BlockId) -> Self {
        Self {
            block,
            buried: None,
        }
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

    /// Include the sole uniform ID so registry checks never need the layout.
    #[inline]
    pub fn palette(&self) -> &[BlockId] {
        match self {
            Self::Uniform(id) => std::slice::from_ref(id),
            Self::Paletted(data) => &data.palette,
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
}

/// A chunk tracks player edits separately from generated storage.
#[derive(Clone, Debug, TypedBuilder)]
pub struct Chunk {
    // Hourly jobs, sibling scans and pending saves share immutable snapshots.
    pub storage: Arc<ChunkStorage>,
    #[builder(default)]
    pub dirty: bool,
    /// Player removal offsets are server-side state, separate from wire storage.
    #[builder(default)]
    pub env_offsets: Arc<BTreeMap<LocalIndex, EnvOffset>>,
    /// Plants buried under snow, shared with snapshots until a plant changes.
    #[builder(default)]
    pub buried: Arc<BTreeMap<LocalIndex, BlockId>>,
    /// Calendar year of the last harvest at each bush, kept off the wire.
    #[builder(default)]
    pub harvested: BTreeMap<LocalIndex, u16>,
    /// Last save snapshot; live entities remain authoritative between saves.
    #[builder(default)]
    pub items: Vec<SavedItem>,
    /// Both pit variants and burning torches have persistent state.
    #[builder(default)]
    pub fires: BTreeMap<LocalIndex, FireState>,
    /// Occupied chests only. A chest without an entry is empty.
    #[builder(default)]
    pub chests: BTreeMap<LocalIndex, ChestSlots>,
    /// Fractional hours matter for fire catch-up even between spoilage ticks.
    #[builder(default)]
    pub saved_time: f64,
}

impl From<ChunkStorage> for Chunk {
    /// Freshly generated layers have no player history.
    fn from(storage: ChunkStorage) -> Self {
        // Generated chunks start with empty offset and item snapshots.
        Self::builder().storage(Arc::new(storage)).build()
    }
}

impl Chunk {
    /// Create an unedited chunk filled with one block type.
    pub fn uniform(id: BlockId) -> Self {
        ChunkStorage::Uniform(id).into()
    }

    /// Read a cell without affecting persistence state.
    #[inline]
    pub fn get(&self, index: LocalIndex) -> BlockId {
        self.storage.get(index)
    }

    /// Read the visible block together with any plant buried at this index.
    #[inline]
    pub fn cell(&self, index: LocalIndex) -> CellState {
        CellState {
            block: self.get(index),
            buried: self.buried.get(&index).copied(),
        }
    }

    /// Plain writes remove any buried plant, even when the block is unchanged.
    pub fn set_environment(&mut self, index: LocalIndex, id: BlockId) {
        self.set_cell_environment(index, id.into());
    }

    /// Apply a complete environmental change without marking a player edit.
    pub fn set_cell_environment(&mut self, index: LocalIndex, cell: CellState) {
        // Depth-only changes must keep the plant table shared with save snapshots.
        if self.buried.get(&index).copied() != cell.buried {
            let buried = Arc::make_mut(&mut self.buried);
            if let Some(plant) = cell.buried {
                buried.insert(index, plant);
            } else {
                buried.remove(&index);
            }
        }
        // Buried-only changes leave block state and the shared palette intact.
        if self.get(index) == cell.block {
            return;
        }
        // Replacing a block invalidates its state. Pit transitions must carry
        // their rack and fuel across the edit explicitly.
        self.fires.remove(&index);
        self.chests.remove(&index);
        Arc::make_mut(&mut self.storage).set(index, cell.block);
    }

    /// Ignore passive countdowns when acknowledging saves, but retain new fuel and rack edits.
    pub fn matches_fire_snapshot(&self, saved: &Self) -> bool {
        self.fires.len() == saved.fires.len()
            && self.fires.iter().all(|(index, state)| {
                match (state, saved.fires.get(index)) {
                    (
                        FireState::Torch { hours_left },
                        Some(FireState::Torch { hours_left: old }),
                    ) => hours_left <= old,
                    (
                        FireState::Pit { fuel_hours, rack },
                        Some(FireState::Pit {
                            fuel_hours: old,
                            rack: previous,
                        }),
                    ) => {
                        fuel_hours <= old
                            && match (rack, previous) {
                                (None, None) => true,
                                (Some(a), Some(b)) => {
                                    a.stack == b.stack
                                        && a.cooked_hours >= b.cooked_hours
                                },
                                _ => false,
                            }
                    },
                    _ => false,
                }
            })
    }

    /// Apply a player edit and mark the chunk for persistence.
    pub fn set_edited(&mut self, index: LocalIndex, id: BlockId) {
        self.set_environment(index, id);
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
        assert!(Arc::ptr_eq(&chunk.storage, &snapshot.storage));
        chunk.set_edited(LocalIndex(42), BlockId(7));
        assert_eq!(snapshot.get(LocalIndex(42)), BlockId::AIR);
        assert!(chunk.dirty);
        assert_eq!(chunk.get(LocalIndex(42)), BlockId(7));
    }
}
