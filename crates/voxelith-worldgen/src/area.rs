//! Level rectangles, and how plans turn on them.
use glam::{IVec2, IVec3, Vec2Swizzles};
use voxelith_core::{BlockPos, CHUNK_SIZE, ColumnPos, Facing};

/// Inclusive horizontal bounds in world blocks, independent of Bevy.
#[derive(Debug, Clone, Copy)]
pub(crate) struct IRect {
    pub min: IVec2,
    pub max: IVec2,
}

impl IRect {
    /// Cover a single place.
    pub(crate) fn at(p: IVec2) -> Self {
        Self { min: p, max: p }
    }

    /// Cover a whole column.
    pub(crate) fn column(column: ColumnPos) -> Self {
        let min = column.origin();
        let max = min + CHUNK_SIZE - 1;
        Self { min, max }
    }

    /// Reach so much farther on every side.
    pub(crate) fn grown(self, by: i32) -> Self {
        Self {
            min: self.min - by,
            max: self.max + by,
        }
    }

    /// Tell whether a place lies inside or on the edge.
    pub(crate) fn contains(self, p: IVec2) -> bool {
        p.clamp(self.min, self.max) == p
    }

    /// Tell whether both have a cell in common.
    pub(crate) fn touches(self, other: Self) -> bool {
        self.min.cmple(other.max).all() && other.min.cmple(self.max).all()
    }

    /// List all places, across any number of columns.
    pub(crate) fn cells(self) -> impl Iterator<Item = IVec2> {
        (self.min.y..=self.max.y).flat_map(move |z| {
            (self.min.x..=self.max.x).map(move |x| IVec2::new(x, z))
        })
    }

    /// List the squares of a grid with a share of the area, by their numbers.
    pub(crate) fn squares(self, spacing: i32) -> impl Iterator<Item = IVec2> {
        let size = IVec2::splat(spacing);
        Self {
            min: self.min.div_euclid(size),
            max: self.max.div_euclid(size),
        }
        .cells()
    }

    /// List the columns with a share of the area.
    pub(crate) fn columns(self) -> impl Iterator<Item = ColumnPos> {
        self.squares(CHUNK_SIZE).map(ColumnPos)
    }

    /// List the places in the column that begins here, with their vertical lines.
    pub(crate) fn cells_in(
        self,
        origin: IVec2,
    ) -> impl Iterator<Item = (IVec2, usize)> {
        let min = self.min.max(origin);
        let max = self.max.min(origin + CHUNK_SIZE - 1);
        (min.y..=max.y).flat_map(move |z| {
            (min.x..=max.x).map(move |x| {
                let pos = BlockPos(IVec3::new(x, 0, z));
                (IVec2::new(x, z), pos.local().column())
            })
        })
    }
}

/// So many quarters clockwise, from none to three.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Turn(u8);

impl Turn {
    /// All four of them, each at the place of its number.
    pub(crate) const ALL: [Self; 4] = [Self(0), Self(1), Self(2), Self(3)];

    /// Make one of any number, such as a draw.
    pub(crate) fn new(quarters: u64) -> Self {
        Self((quarters % 4) as u8)
    }

    /// Tell its place in lists with one entry for each turn.
    pub(crate) fn index(self) -> usize {
        self.0.into()
    }

    /// Turn once more.
    pub(crate) fn then(self, other: Self) -> Self {
        Self((self.0 + other.0) % 4)
    }

    /// Tell the size of a drawing after the turn.
    pub(crate) fn size(self, size: IVec2) -> IVec2 {
        if self.0.is_multiple_of(2) {
            size
        } else {
            size.yx()
        }
    }

    /// Find the cell of a drawing of this size that lies at a place after the turn.
    pub(crate) fn source(self, size: IVec2, at: IVec2) -> IVec2 {
        let last = size - 1;
        let IVec2 { x, y } = at;
        match self.0 {
            0 => at,
            1 => IVec2::new(y, last.y - x),
            2 => last - at,
            _ => IVec2::new(last.x - y, x),
        }
    }

    /// Turn a place around the origin.
    pub(crate) fn around(self, at: IVec2) -> IVec2 {
        (0..self.0).fold(at, |at, _| IVec2::new(-at.y, at.x))
    }

    /// Turn a direction.
    pub(crate) fn facing(self, from: Facing) -> Facing {
        let index = (from as usize + self.index()) % Facing::ALL.len();
        *Facing::ALL.get(index).expect("one of four directions")
    }
}
