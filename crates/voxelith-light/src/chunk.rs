use voxelith_core::{CELL_COUNT, LocalIndex};

/// Select one nibble without disturbing the other during propagation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Channel {
    Sky,
    Block,
}

impl Channel {
    pub(super) const ALL: [Self; 2] = [Self::Sky, Self::Block];
}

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
    pub fn sky(&self, i: LocalIndex) -> u8 {
        self.packed(i) & Self::MAX
    }

    /// Read the high nibble independently of direct sky.
    pub fn block(&self, i: LocalIndex) -> u8 {
        self.packed(i) >> 4
    }

    /// Select the current propagation channel from a packed snapshot.
    pub(super) fn level(&self, i: LocalIndex, channel: Channel) -> u8 {
        match channel {
            Channel::Sky => self.sky(i),
            Channel::Block => self.block(i),
        }
    }

    /// Fetch both channels with a single storage lookup.
    fn packed(&self, i: LocalIndex) -> u8 {
        match self {
            Self::Uniform(level) => *level,
            Self::Dense(cells) => {
                *cells.get(usize::from(i.0)).expect("local cell")
            },
        }
    }

    /// Defer the uniformity scan during a batch of propagation writes.
    // Let the shaft scan specialize the packed write for its fixed sky channel.
    #[inline]
    pub(super) fn set_deferred(
        &mut self,
        i: LocalIndex,
        level: u8,
        channel: Channel,
    ) {
        debug_assert!(level <= Self::MAX);
        // Mesh snapshots store both channels even when only one wave changed.
        let merge = |old: u8| match channel {
            Channel::Sky => (old & 0xf0) | level,
            Channel::Block => (old & Self::MAX) | (level << 4),
        };
        if let Self::Uniform(old) = *self {
            if merge(old) == old {
                return;
            }
            *self = Self::Dense(Box::new([old; CELL_COUNT]));
        }
        if let Self::Dense(cells) = self {
            let cell = cells.get_mut(usize::from(i.0)).expect("local cell");
            *cell = merge(*cell);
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
