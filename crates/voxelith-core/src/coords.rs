use std::ops::RangeInclusive;

use glam::{DVec3, IVec2, IVec3, Vec3Swizzles};
use serde::{Deserialize, Serialize};

use crate::{Aabb, BlockId, ChunkCells, Face, SplitMix64};

/// One axis occupies this many bits in the packed X/Z/Y index.
pub const CHUNK_BITS: u32 = 5;
pub const CHUNK_SIZE: i32 = 1 << CHUNK_BITS;
/// Storage, codecs and mesh scans share the same cell count.
pub const CELL_COUNT: usize = CHUNK_SIZE.pow(3) as usize;
/// A horizontal layer shared by climate grids, tints and heightmaps.
pub const COLUMN_CELLS: usize = (CHUNK_SIZE * CHUNK_SIZE) as usize;
pub const SEA_LEVEL: i32 = 160;
pub const WORLD_HEIGHT: i32 = 384;
pub const CHUNK_LAYERS: i32 = WORLD_HEIGHT / CHUNK_SIZE;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BlockPos(pub IVec3);

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChunkPos(pub IVec3);

/// A column of chunks, counted in chunks along world X and Z. The `y` of the vector is the
/// world Z, like in every horizontal vector.
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct ColumnPos(pub IVec2);

impl ColumnPos {
    /// Name a column by its numbers along X and Z.
    pub const fn new(x: i32, z: i32) -> Self {
        Self(IVec2::new(x, z))
    }

    /// The level position of the first cell of this column, the one with the least X and Z.
    pub fn origin(self) -> IVec2 {
        self.0 * CHUNK_SIZE
    }

    /// Visit this column and the eight around it.
    pub fn neighborhood(self) -> impl Iterator<Item = Self> {
        (-1..=1)
            .flat_map(move |z| (-1..=1).map(move |x| self + IVec2::new(x, z)))
    }

    /// The largest distance along either axis, in columns.
    pub fn chebyshev_distance(self, other: Self) -> u32 {
        (self.0 - other.0).abs().max_element().cast_unsigned()
    }
}

impl std::fmt::Display for ColumnPos {
    /// Write the column like its vector, such as `[3, -4]`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::ops::Deref for ColumnPos {
    type Target = IVec2;

    /// Read the numbers of a column like those of any other vector.
    fn deref(&self) -> &IVec2 {
        &self.0
    }
}

impl std::ops::Add<IVec2> for ColumnPos {
    type Output = Self;

    /// Step so many columns along X and Z.
    fn add(self, step: IVec2) -> Self {
        Self(self.0 + step)
    }
}

impl std::ops::Sub for ColumnPos {
    type Output = IVec2;

    /// Tell how many columns lie between two, along X and Z.
    fn sub(self, other: Self) -> IVec2 {
        self.0 - other.0
    }
}

/// Storage order also gives sparse environment offsets a stable file order.
#[derive(
    Copy,
    Clone,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
)]
#[serde(try_from = "u16")]
pub struct LocalIndex(pub u16);

impl TryFrom<u16> for LocalIndex {
    type Error = &'static str;

    /// Reject invalid cells before a batch or saved offset reaches a chunk.
    fn try_from(raw: u16) -> Result<Self, Self::Error> {
        (usize::from(raw) < CELL_COUNT)
            .then_some(Self(raw))
            .ok_or("cell outside chunk")
    }
}

/// Continuous horizontal walls at ±b enclose only complete unit cells.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WorldBorder(pub i32);

impl WorldBorder {
    pub const DEFAULT_RADIUS: i32 = 29_999_984;

    /// Share the half-open cell interval with rectangular generation passes.
    pub fn cells(self) -> std::ops::Range<i32> {
        let b = self.0.max(0);
        -b..b
    }

    /// The positive wall is the far face of the last playable cell.
    pub fn contains_block(self, pos: BlockPos) -> bool {
        let cells = self.cells();
        cells.contains(&pos.0.x) && cells.contains(&pos.0.z)
    }

    /// Tell whether any cell of a chunk column lies between the walls.
    pub fn contains_column(self, column: ColumnPos) -> bool {
        let range = self.chunk_range();
        range.contains(&column.x) && range.contains(&column.y)
    }

    /// Bodies may touch either wall without crossing it. There is none above or below, but
    /// nobody gets farther up or down than the widest land reaches.
    pub fn contains_body(self, body: &Aabb) -> bool {
        let b = f64::from(self.0);
        body.min.y.abs() <= f64::from(Self::DEFAULT_RADIUS)
            && body.min.x >= -b
            && body.min.z >= -b
            && body.max.x <= b
            && body.max.z <= b
    }

    /// Shorten a motion so that the body ends at a wall. A body beyond one may only return.
    pub fn confine(self, body: &Aabb, motion: DVec3) -> DVec3 {
        let wall = DVec3::splat(f64::from(self.0));
        let least = (-wall - body.min).min(DVec3::ZERO);
        let most = (wall - body.max).max(DVec3::ZERO);
        motion.clamp(least, most).with_y(motion.y)
    }

    /// Return signed horizontal clearance, negative beyond the nearest wall.
    pub fn distance(self, position: DVec3) -> f64 {
        f64::from(self.0) - position.x.abs().max(position.z.abs())
    }

    /// List the columns that a view covers. Those that only touch a wall are left out.
    pub fn columns(
        self,
        center: ColumnPos,
        radius: u32,
    ) -> impl Iterator<Item = ColumnPos> {
        let rows = self.extent(center.y, radius);
        self.extent(center.x, radius)
            .flat_map(move |x| rows.clone().map(move |z| ColumnPos::new(x, z)))
    }

    /// Clip a view along one axis without overflowing at extreme radii.
    fn extent(self, axis: i32, radius: u32) -> RangeInclusive<i32> {
        let (first, last) = self.chunk_range().into_inner();
        axis.saturating_sub_unsigned(radius).max(first)
            ..=axis.saturating_add_unsigned(radius).min(last)
    }

    /// Include partial chunks but exclude chunks touching only the positive face.
    pub fn chunk_range(self) -> RangeInclusive<i32> {
        let cells = self.cells();
        cells.start.div_euclid(CHUNK_SIZE)
            ..=(cells.end - 1).div_euclid(CHUNK_SIZE)
    }
}

impl From<DVec3> for BlockPos {
    /// Find the cell that a point is in.
    fn from(point: DVec3) -> Self {
        Self(point.floor().as_ivec3())
    }
}

impl BlockPos {
    /// Find the column of chunks that this cell is in.
    pub fn column(self) -> ColumnPos {
        self.chunk().column()
    }

    /// Find the middle of the floor of this cell, where whoever stands in it has the feet.
    pub fn footing(self) -> DVec3 {
        self.0.as_dvec3() + DVec3::new(0.5, 0., 0.5)
    }

    /// Use floor division so that block -1 belongs to chunk -1.
    #[inline]
    pub fn chunk(self) -> ChunkPos {
        // An arithmetic shift is floor division for a power-of-two chunk edge.
        ChunkPos(self.0 >> CHUNK_BITS)
    }

    /// Map each coordinate into the non-negative local range.
    #[inline]
    pub fn local(self) -> LocalIndex {
        // The low bits give the Euclidean remainder even for negative coordinates.
        let local = (self.0 & IVec3::splat(CHUNK_SIZE - 1)).as_u8vec3();
        LocalIndex::new(local.x, local.y, local.z)
    }

    /// The place at height zero above a point of the level, as level searches ask about
    /// columns and borders.
    pub const fn level(p: IVec2) -> Self {
        Self(IVec3::new(p.x, 0, p.y))
    }

    /// Mix the column of this place, which plants that stand there share at every height.
    pub fn column_hash(self) -> u64 {
        let x = u64::from(self.0.x.cast_unsigned());
        let z = u64::from(self.0.z.cast_unsigned());
        SplitMix64((x << 32) | z).draw()
    }

    /// Draw a fixed number in 0..=1 for this place, a different one for every salt.
    #[expect(
        clippy::cast_sign_loss,
        reason = "only the bits of a position enter its hash"
    )]
    pub fn fraction(self, salt: u32) -> f64 {
        let [x, y, z] = self.0.to_array().map(|axis| u64::from(axis as u32));
        let place = SplitMix64(x | z << 32).draw();
        let draw = SplitMix64(place ^ (y | u64::from(salt) << 32)).draw();
        f64::from((draw >> 32) as u32) / f64::from(u32::MAX)
    }

    /// Check the world's half-open vertical block range.
    pub fn in_world(self) -> bool {
        (0..WORLD_HEIGHT).contains(&self.0.y)
    }
}

impl ChunkPos {
    /// Preserve storage order and let skylight scan down without collecting layers.
    pub fn column_layers(
        column: ColumnPos,
    ) -> impl DoubleEndedIterator<Item = Self> {
        (0..CHUNK_LAYERS).map(move |y| Self(IVec3::new(column.x, y, column.y)))
    }

    /// Find the column that this chunk is a layer of.
    pub fn column(self) -> ColumnPos {
        ColumnPos(self.0.xz())
    }

    /// Visit every chunk whose one-cell padding contains this cell of ours.
    ///
    /// Smooth lighting and occlusion also sample diagonals. The result includes
    /// this chunk and may include layers outside the world.
    pub fn sampling(self, index: LocalIndex) -> impl Iterator<Item = Self> {
        // Whole-chunk offsets cannot overflow at the world coordinate limits.
        let (x, y, z) = index.xyz();
        let range = |v: u8| {
            -i32::from(v == 0)..=i32::from(i32::from(v) == CHUNK_SIZE - 1)
        };
        range(y).flat_map(move |y| {
            range(z).flat_map(move |z| {
                range(x).map(move |x| Self(self.0 + IVec3::new(x, y, z)))
            })
        })
    }

    /// Return the world position of the chunk's lowest-coordinate cell.
    #[inline]
    pub fn origin(self) -> BlockPos {
        BlockPos(self.0 * CHUNK_SIZE)
    }

    /// Reject untrusted chunk coordinates that overflow the block grid.
    pub fn checked_origin(self) -> Option<BlockPos> {
        self.0.checked_mul(IVec3::splat(CHUNK_SIZE)).map(BlockPos)
    }

    /// Convert a local storage index back to world coordinates.
    #[inline]
    pub fn block(self, index: LocalIndex) -> BlockPos {
        let (x, y, z) = index.xyz();
        BlockPos(self.origin().0 + IVec3::new(x.into(), y.into(), z.into()))
    }

    /// Check whether this layer exists in the world.
    pub fn in_world(self) -> bool {
        (0..CHUNK_LAYERS).contains(&self.0.y)
    }
}

/// The cells between two corners, both of them included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub min: IVec3,
    pub max: IVec3,
}

impl From<IVec3> for Span {
    /// Start with a single cell.
    fn from(cell: IVec3) -> Self {
        Self {
            min: cell,
            max: cell,
        }
    }
}

impl From<ChunkPos> for Span {
    /// Cover all cells of a chunk.
    fn from(chunk: ChunkPos) -> Self {
        let min = chunk.origin().0;
        let max = min + (CHUNK_SIZE - 1);
        Self { min, max }
    }
}

impl Span {
    /// Reach equally far to both sides of a cell along each axis.
    pub fn around(center: BlockPos, reach: IVec3) -> Self {
        Self {
            min: center.0 - reach,
            max: center.0 + reach,
        }
    }

    /// Add a margin on every side.
    pub fn grown(self, margin: IVec3) -> Self {
        Self {
            min: self.min - margin,
            max: self.max + margin,
        }
    }

    /// Count the cells along each axis.
    pub fn size(&self) -> IVec3 {
        self.max - self.min + 1
    }

    /// Grow just enough to cover one more cell.
    pub fn include(&mut self, cell: IVec3) {
        self.min = self.min.min(cell);
        self.max = self.max.max(cell);
    }

    /// Check for common cells.
    pub(crate) fn overlaps(&self, other: &Self) -> bool {
        self.min.cmple(other.max).all() && other.min.cmple(self.max).all()
    }

    /// List the chunks that the span touches, up to the ends of the world and from the
    /// lowest layer upwards.
    pub fn chunks(&self) -> impl Iterator<Item = ChunkPos> + use<> {
        let [first, last] = [self.min, self.max].map(|end| end >> CHUNK_BITS);
        let layers = first.y.max(0)..=last.y.min(CHUNK_LAYERS - 1);
        layers.flat_map(move |y| {
            (first.z..=last.z).flat_map(move |z| {
                (first.x..=last.x).map(move |x| ChunkPos(IVec3::new(x, y, z)))
            })
        })
    }

    /// List the chunk columns that the span touches.
    pub(crate) fn columns(&self) -> impl Iterator<Item = ColumnPos> + use<> {
        let [min, max] = [self.min, self.max].map(|end| end.xz() >> CHUNK_BITS);
        (min.x..=max.x).flat_map(move |x| {
            (min.y..=max.y).map(move |z| ColumnPos::new(x, z))
        })
    }

    /// Find all blocks of some kinds, layer by layer. Whatever is not in memory has none.
    ///
    /// The palettes tell in advance which layers have none, and those are nearly all.
    pub fn find<'a>(
        &self,
        layer: impl Fn(ChunkPos) -> Option<&'a ChunkCells>,
        wanted: impl Fn(BlockId) -> bool,
    ) -> Vec<(BlockPos, BlockId)> {
        let mut found = Vec::new();
        for pos in self.chunks() {
            let Some(cells) = layer(pos) else {
                continue;
            };
            if !cells.storage.palette().iter().any(|&id| wanted(id)) {
                continue;
            }
            let own = Self::from(pos);
            let (from, to) = (self.min.max(own.min), self.max.min(own.max));
            for y in from.y..=to.y {
                for z in from.z..=to.z {
                    for x in from.x..=to.x {
                        let at = BlockPos(IVec3::new(x, y, z));
                        let block = cells.get(at.local());
                        if wanted(block) {
                            found.push((at, block));
                        }
                    }
                }
            }
        }
        found
    }
}

impl LocalIndex {
    // Inline these checks so bounded row scans can eliminate them across crates.
    const MASK: u16 = (CHUNK_SIZE - 1) as u16;

    /// Address a horizontal grid without synthesizing a world height.
    #[inline]
    pub const fn column_index(x: u8, z: u8) -> usize {
        assert!(x < CHUNK_SIZE as u8 && z < CHUNK_SIZE as u8);
        x as usize | (z as usize) << CHUNK_BITS
    }

    /// Combine a horizontal grid offset with a local height.
    #[inline]
    pub const fn from_column(column: usize, y: u8) -> Self {
        assert!(column < COLUMN_CELLS && y < CHUNK_SIZE as u8);
        Self(column as u16 | (y as u16) << (2 * CHUNK_BITS))
    }

    /// Ignore the vertical bits when looking up a climate or surface cell.
    #[inline]
    pub const fn column(self) -> usize {
        self.0 as usize & (COLUMN_CELLS - 1)
    }

    /// Pack five bits per coordinate, keeping horizontal rows contiguous.
    #[inline]
    pub const fn new(x: u8, y: u8, z: u8) -> Self {
        Self::from_column(Self::column_index(x, z), y)
    }

    /// Visit the outermost cells on one side of a chunk.
    pub fn rim(side: Face) -> impl Iterator<Item = Self> {
        const LAST: u8 = (CHUNK_SIZE - 1) as u8;
        (0..=LAST)
            .flat_map(|a| (0..=LAST).map(move |b| (a, b)))
            .map(move |(a, b)| match side {
                Face::Up => Self::new(a, LAST, b),
                Face::Down => Self::new(a, 0, b),
                Face::North => Self::new(a, b, 0),
                Face::South => Self::new(a, b, LAST),
                Face::East => Self::new(LAST, a, b),
                Face::West => Self::new(0, a, b),
            })
    }

    /// Unpack the storage order into conventional x, y, z coordinates.
    #[inline]
    pub const fn xyz(self) -> (u8, u8, u8) {
        (
            (self.0 & Self::MASK) as u8,
            (self.0 >> (2 * CHUNK_BITS)) as u8,
            ((self.0 >> CHUNK_BITS) & Self::MASK) as u8,
        )
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use glam::ivec3;

    /// Pin the two different cell endpoints and both closed body endpoints.
    #[test]
    fn walls_enclose_only_complete_cells() {
        let border = WorldBorder(CHUNK_SIZE);
        for (v, inside) in [(-33, false), (-32, true), (31, true), (32, false)]
        {
            for axis in [IVec3::X, IVec3::Z] {
                assert_eq!(border.contains_block(BlockPos(axis * v)), inside);
            }
        }
        let mut body = Aabb {
            min: DVec3::splat(-32.),
            max: DVec3::splat(32.),
        };
        assert!(border.contains_body(&body));
        assert!(border.distance(body.min).abs() < f64::EPSILON);
        body.max.z += 0.1;
        assert!(!border.contains_body(&body));
        assert!(border.distance(body.max) < 0.);
        body.max.z = 32.;
        for (height, inside) in [(0., true), (0.125, false)] {
            body.min.y = f64::from(WorldBorder::DEFAULT_RADIUS) + height;
            assert_eq!(border.contains_body(&body), inside);
            body.min.y = -body.min.y;
            assert_eq!(border.contains_body(&body), inside);
        }
        assert_eq!(border.chunk_range(), -1..=0);
        assert_eq!(WorldBorder(33).chunk_range(), -2..=1);
        assert!(WorldBorder(0).chunk_range().is_empty());
    }

    /// Validate extreme coordinates before origin arithmetic or subscription loops.
    #[test]
    fn checked_origins_and_clipped_interest() {
        for edge in [i32::MIN, i32::MAX] {
            let chunk = BlockPos(IVec3::X * edge).chunk();
            assert_eq!(chunk.checked_origin(), Some(chunk.origin()));
            assert_eq!(ChunkPos(IVec3::X * edge).checked_origin(), None);
            assert_eq!(WorldBorder(33).extent(edge, u32::MAX), -2..=1);
        }
        assert!(WorldBorder(0).extent(0, 1).is_empty());
        assert_eq!(WorldBorder(32).extent(-1, 0), -1..=-1);
    }

    /// Truncating division would put negative blocks in the wrong chunk.
    #[test]
    fn negative_block_maps_to_previous_chunk() {
        let pos = BlockPos(ivec3(-1, 0, -33));
        assert_eq!(pos.chunk(), ChunkPos(ivec3(-1, 0, -2)));
        assert_eq!(pos.local().xyz(), (31, 0, 31));
        assert_eq!(pos.chunk().origin(), BlockPos(ivec3(-32, 0, -64)));
        assert_eq!(pos.chunk().block(pos.local()), pos);
    }

    /// Pin the x-fastest, then z, then y storage layout in both directions.
    #[test]
    fn local_index_layout() {
        let index = LocalIndex::new(1, 2, 3);
        assert_eq!(
            usize::from(index.0),
            1 + 3 * CHUNK_SIZE as usize + 2 * COLUMN_CELLS
        );
        assert_eq!(index.column(), LocalIndex::column_index(1, 3));
        assert_eq!(LocalIndex::from_column(index.column(), 2), index);
        assert_eq!(index.xyz(), (1, 2, 3));
        assert_eq!(LocalIndex::new(31, 31, 31).0, 32767);
    }

    /// Every cell on a side has its neighbor on that side in another chunk.
    #[test]
    fn a_rim_borders_the_next_chunk() {
        let chunk = ChunkPos(ivec3(5, 1, -3));
        for side in Face::ALL {
            let cells: BTreeSet<_> = LocalIndex::rim(side).collect();
            assert_eq!(cells.len(), COLUMN_CELLS);
            for index in cells {
                let next = BlockPos(chunk.block(index).0 + side.normal());
                assert_eq!(next.chunk().0, chunk.0 + side.normal());
            }
        }
    }

    /// A corner cell is padding for eight chunks and an inner cell for its own only.
    #[test]
    fn sampling_includes_diagonals() {
        let own = ChunkPos(ivec3(5, 0, -3));
        let found: Vec<_> = own.sampling(LocalIndex::new(0, 31, 0)).collect();
        assert_eq!(found.len(), 8);
        for pos in [own.0, own.0 + ivec3(-1, 1, -1), own.0 + ivec3(-1, 0, 0)] {
            assert!(found.contains(&ChunkPos(pos)));
        }
        assert!(own.sampling(LocalIndex::new(1, 30, 2)).eq([own]));
    }

    /// Motions end at the walls on both sides, and never lead farther out.
    #[test]
    fn bodies_stop_at_the_border() {
        let border = WorldBorder(32);
        for (x, wanted, allowed) in [
            (30., 1., 1.),
            (30., 5., 1.5),
            (-30., -5., -1.5),
            (31.5, 1., 0.),
            (40., 1., 0.),
            (40., -1., -1.),
        ] {
            for axis in [DVec3::X, DVec3::Z] {
                let center = axis * x;
                let body = Aabb {
                    min: center - 0.5,
                    max: center + 0.5,
                };
                let motion = border.confine(&body, axis * wanted - DVec3::Y);
                assert_eq!(motion, axis * allowed - DVec3::Y, "{x} {wanted}");
            }
        }
    }

    /// Block and chunk bounds must agree at both ends of the world.
    #[test]
    fn in_world_bounds() {
        for (y, valid) in [(-1, false), (0, true), (383, true), (384, false)] {
            let pos = BlockPos(ivec3(-100, y, 100));
            assert_eq!(pos.in_world(), valid);
            assert_eq!(pos.chunk().in_world(), valid);
        }
    }
}
