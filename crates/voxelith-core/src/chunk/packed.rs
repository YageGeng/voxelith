//! Only the chunk module can construct or mutate a packed representation.
use super::{BlockId, CELL_COUNT, CodecError, LocalIndex};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawPalette")]
pub struct PalettedStorage {
    pub(super) palette: Vec<BlockId>,
    pub(super) bits: u8,
    pub(super) words: Vec<u64>,
}

/// Both the wire decoder and the save code resolver enter through this type.
#[derive(Deserialize)]
pub(super) struct RawPalette {
    pub palette: Vec<BlockId>,
    pub bits: u8,
    pub words: Vec<u64>,
}

impl TryFrom<RawPalette> for PalettedStorage {
    type Error = CodecError;

    /// Establish all packing invariants before allowing random or bulk access.
    fn try_from(raw: RawPalette) -> Result<Self, Self::Error> {
        Self::usage(raw.palette.len(), raw.bits, &raw.words)?;
        Self::distinct(raw)
    }
}

impl PalettedStorage {
    /// Check the packed layout, and tell which entries of a palette of this length any cell
    /// refers to.
    pub(super) fn usage(
        len: usize,
        bits: u8,
        words: &[u64],
    ) -> Result<Vec<bool>, CodecError> {
        // Validate widths before using them in shifts or step sizes.
        if !matches!(bits, 4 | 8 | 16) {
            return Err(CodecError::Corrupt(format!(
                "invalid bit width {bits}"
            )));
        }
        let width = usize::from(bits);
        if words.len() != CELL_COUNT * width / 64 {
            return Err(CodecError::Corrupt(format!(
                "{} words at {width} bits",
                words.len()
            )));
        }
        if len == 0 || len > 1 << width {
            return Err(CodecError::Corrupt(format!(
                "{len} palette entries at {width} bits"
            )));
        }
        let mut used = vec![false; len];
        let mask = (1_u64 << width) - 1;
        for word in words {
            for shift in (0..64).step_by(width) {
                let index = (word >> shift) & mask;
                let entry = used.get_mut(index as usize).ok_or_else(|| {
                    CodecError::Corrupt(format!("invalid packed index {index}"))
                })?;
                *entry = true;
            }
        }
        Ok(used)
    }

    /// Accept a checked layout unless two of its entries name the same block.
    pub(super) fn distinct(raw: RawPalette) -> Result<Self, CodecError> {
        let RawPalette {
            palette,
            bits,
            words,
        } = raw;
        // Duplicate IDs could exhaust a 16-bit palette before all IDs are present.
        let mut seen = [0u64; (u16::MAX as usize + 1) / 64];
        for &BlockId(id) in &palette {
            let slot = seen
                .get_mut(usize::from(id / 64))
                .expect("bitmap covers every block ID");
            let bit = 1u64 << (id % 64);
            if *slot & bit != 0 {
                return Err(CodecError::Corrupt(format!(
                    "duplicate palette ID {id}"
                )));
            }
            *slot |= bit;
        }
        Ok(Self {
            palette,
            bits,
            words,
        })
    }

    /// Double the width without changing palette order or cell positions.
    pub(super) fn widen(&mut self) {
        let bits = self.bits;
        let mask = (1_u64 << bits) - 1;
        let mut wider = vec![0; self.words.len() * 2];
        // Each old word maps to two new words, with zero-filled high bits.
        for (&source, pair) in
            self.words.iter().zip(wider.as_chunks_mut::<2>().0)
        {
            let mut remaining = source;
            for dest in pair {
                for shift in (0..64).step_by(usize::from(bits) * 2) {
                    *dest |= (remaining & mask) << shift;
                    remaining >>= bits;
                }
            }
        }
        self.words = wider;
        self.bits *= 2;
    }

    /// Specialize shifts and word strides so aligned mesh rows decode in bulk.
    #[inline]
    #[expect(
        clippy::indexing_slicing,
        reason = "the caller bounds the span and packed indices are validated on input"
    )]
    pub(super) fn decode_into<const BITS: u8>(
        &self,
        start: LocalIndex,
        out: &mut [BlockId],
    ) {
        let (slot, shift) = start.packed_location(BITS);
        let width = 64 / usize::from(BITS);
        let mask = (1u64 << BITS) - 1;
        let mut words = self.words[slot..].iter();
        let unpack = |group: &mut [BlockId], mut packed: u64| {
            for id in group {
                *id = self.palette[(packed & mask) as usize];
                packed >>= BITS;
            }
        };
        // Only an unaligned start requires consuming a partial first word.
        let mut rest = out;
        if shift != 0 {
            let packed = words.next().expect("first partial word") >> shift;
            let (head, tail) = rest.split_at_mut(
                rest.len().min(width - shift / usize::from(BITS)),
            );
            unpack(head, packed);
            rest = tail;
        }
        // Keep full words at a fixed trip count for the mesher and chunk expansion.
        let mut groups = rest.chunks_exact_mut(width);
        for (group, &word) in groups.by_ref().zip(&mut words) {
            unpack(group, word);
        }
        let tail = groups.into_remainder();
        if !tail.is_empty() {
            unpack(tail, *words.next().expect("last partial word"));
        }
    }
}
