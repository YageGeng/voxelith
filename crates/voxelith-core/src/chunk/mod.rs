// Keep persistence separate from in-memory palette operations.
pub mod codec;
pub use codec::CodecError;

use serde::{Deserialize, Serialize};

use crate::{BlockId, CELL_COUNT, LocalIndex};

/// Uniform chunks allocate no cell array. Paletted chunks store indices
/// starting at the least significant end of each word.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChunkStorage {
    Uniform(BlockId),
    Paletted {
        palette: Vec<BlockId>,
        bits: u8,
        words: Vec<u64>,
    },
}

impl LocalIndex {
    /// Locate the word and bit offset for this cell at the current width.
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
        Self::Paletted {
            palette,
            bits,
            words,
        }
    }

    /// Expand in LocalIndex order, decoding each packed word only once.
    pub fn to_cells(&self) -> Box<[BlockId; CELL_COUNT]> {
        let fill = match self {
            Self::Uniform(id) => *id,
            Self::Paletted { .. } => BlockId::AIR,
        };
        // Allocate directly on the heap to keep worker stacks small.
        let mut cells: Box<[BlockId; CELL_COUNT]> = vec![fill; CELL_COUNT]
            .into_boxed_slice()
            .try_into()
            .expect("fixed chunk size");
        if let Self::Paletted {
            palette,
            bits,
            words,
        } = self
        {
            let mask = (1u64 << bits) - 1;
            for (group, &word) in
                cells.chunks_exact_mut(64 / usize::from(*bits)).zip(words)
            {
                let mut remaining = word;
                for id in group {
                    *id = *palette
                        .get((remaining & mask) as usize)
                        .expect("valid palette entry");
                    remaining >>= bits;
                }
            }
        }
        cells
    }

    /// Resolve the cell's palette entry without unpacking its neighbours.
    pub fn get(&self, index: LocalIndex) -> BlockId {
        match self {
            Self::Uniform(id) => *id,
            Self::Paletted {
                palette,
                bits,
                words,
            } => {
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
            *self = Self::Paletted {
                palette: vec![original],
                bits: 4,
                words: vec![0; CELL_COUNT / 16],
            };
        }
        let Self::Paletted {
            palette,
            bits,
            words,
        } = self
        else {
            unreachable!("uniform writes were handled above")
        };
        let entry = palette
            .iter()
            .position(|&value| value == id)
            .unwrap_or_else(|| {
                let next = palette.len();
                if next == 1 << *bits {
                    Self::widen(words, *bits);
                    *bits *= 2;
                }
                palette.push(id);
                next
            });
        let (slot, shift) = index.packed_location(*bits);
        let word = words.get_mut(slot).expect("cell outside chunk");
        let mask = ((1_u64 << *bits) - 1) << shift;
        *word = (*word & !mask) | ((entry as u64) << shift);
    }

    /// Double the width without changing palette order or cell positions.
    fn widen(words: &mut Vec<u64>, bits: u8) {
        // ponytail: Never shrink or compact until memory pressure warrants it.
        let mask = (1_u64 << bits) - 1;
        let mut wider = vec![0; words.len() * 2];
        // Each old word maps to two new words, with zero-filled high bits.
        for (&source, pair) in words.iter().zip(wider.as_chunks_mut::<2>().0) {
            let mut remaining = source;
            for dest in pair {
                for shift in (0..64).step_by(usize::from(bits) * 2) {
                    *dest |= (remaining & mask) << shift;
                    remaining >>= bits;
                }
            }
        }
        *words = wider;
    }
}

/// A chunk tracks player edits separately from generated storage.
#[derive(Clone, Debug)]
pub struct Chunk {
    pub storage: ChunkStorage,
    pub dirty: bool,
}

impl Chunk {
    /// Create an unedited chunk filled with one block type.
    pub fn uniform(id: BlockId) -> Self {
        Self {
            storage: ChunkStorage::Uniform(id),
            dirty: false,
        }
    }

    /// Read a cell without affecting persistence state.
    pub fn get(&self, index: LocalIndex) -> BlockId {
        self.storage.get(index)
    }

    /// Apply a player edit and mark the chunk for persistence.
    pub fn set_edited(&mut self, index: LocalIndex, id: BlockId) {
        self.storage.set(index, id);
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
            // Check both directions at every palette-width transition.
            assert_eq!(*storage.to_cells(), cells);
            assert_eq!(ChunkStorage::from_cells(&storage.to_cells()), storage);
            assert!(
                matches!(&storage, ChunkStorage::Paletted { bits, palette, .. }
                if *bits == width && palette.len() == count)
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
            assert!(
                matches!(&storage, ChunkStorage::Paletted { bits, words, .. }
                if *bits == width && words.len() == CELL_COUNT * usize::from(width) / 64)
            );
            for id in 0..=count {
                assert_eq!(storage.get(LocalIndex(id)), BlockId(id));
            }
        }
        storage.set(LocalIndex(299), BlockId::AIR);
        assert_eq!(storage.get(LocalIndex(299)), BlockId::AIR);
        assert_eq!(storage.get(LocalIndex(298)), BlockId(298));
        assert!(matches!(storage, ChunkStorage::Paletted { bits: 16, .. }));
    }

    /// Only a changed cell should force allocation in a uniform chunk.
    #[test]
    fn uniform_becomes_paletted() {
        let mut storage = ChunkStorage::Uniform(BlockId(5));
        let last = LocalIndex(32767);
        storage.set(last, BlockId(5));
        assert!(matches!(storage, ChunkStorage::Uniform(BlockId(5))));
        storage.set(last, BlockId(9));
        assert!(matches!(storage, ChunkStorage::Paletted { bits: 4, .. }));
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
        chunk.set_edited(LocalIndex(42), BlockId(7));
        assert!(chunk.dirty);
        assert_eq!(chunk.get(LocalIndex(42)), BlockId(7));
    }
}
