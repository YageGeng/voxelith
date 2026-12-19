use voxelith_core::{CELL_COUNT, LocalIndex};

/// Immutable snapshots share an allocation until the first changed cell.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ChunkLight {
    Uniform(u8),
    Dense(Box<[u8; CELL_COUNT]>),
}

impl ChunkLight {
    // The cell count is a whole number of cache lines, with no ignored tail.
    const SCAN_WIDTH: usize = 64;
    /// Direct sky fills the entire four-bit skylight range.
    pub const MAX: u8 = 15;

    /// Read the skylight nibble in the same storage order as blocks.
    pub fn get(&self, i: LocalIndex) -> u8 {
        match self {
            Self::Uniform(level) => *level,
            Self::Dense(cells) => {
                *cells.get(usize::from(i.0)).expect("local cell")
            },
        }
    }

    /// Defer the uniformity scan during a batch of propagation writes.
    pub(super) fn set_deferred(&mut self, i: LocalIndex, level: u8) {
        assert!(level <= Self::MAX);
        if let Self::Uniform(old) = *self {
            if level == old {
                return;
            }
            *self = Self::Dense(Box::new([old; CELL_COUNT]));
        }
        if let Self::Dense(cells) = self {
            *cells.get_mut(usize::from(i.0)).expect("local cell") = level;
        }
    }

    /// Scan once per modified chunk after both propagation phases have settled.
    pub(super) fn compact(&mut self) {
        const { assert!(CELL_COUNT.is_multiple_of(Self::SCAN_WIDTH)) };
        if let Self::Dense(cells) = self
            && let Some(&first) = cells.first()
            // Compare complete cache lines so long uniform prefixes vectorize.
            && cells.as_chunks::<{Self::SCAN_WIDTH}>().0.iter().all(|row| *row == [first; Self::SCAN_WIDTH])
        {
            *self = Self::Uniform(first);
        }
    }
}
