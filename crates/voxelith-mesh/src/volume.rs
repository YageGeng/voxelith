//! Padded X/Z/Y rows keep every face's nine samples in one allocation per channel.
use std::cell::Cell;

use voxelith_core::{BlockId, CHUNK_SIZE, Face, LocalIndex};
use voxelith_light::ChunkLight;

use super::{MeshBlock, MeshInput};

/// Widen nibbles into independent byte lanes for four-sample corner sums.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct PackedLevels(u16);

impl From<u8> for PackedLevels {
    /// Expand a chunk sample once, before adjacent faces reuse it.
    fn from(value: u8) -> Self {
        const { assert!(ChunkLight::MAX <= u8::MAX / 4) };
        Self(u16::from_le_bytes([value & ChunkLight::MAX, value >> 4]))
    }
}

impl PackedLevels {
    // A missing snapshot must be distinct from every valid pair of levels.
    const UNLIT: Self = Self(u16::MAX);

    /// Read the sky lane of a sample or corner sum.
    fn sky(self) -> u8 {
        self.0 as u8
    }

    /// Read the block lane of a sample or corner sum.
    fn block(self) -> u8 {
        (self.0 >> 8) as u8
    }
}

impl std::ops::Add for PackedLevels {
    type Output = Self;

    /// Four four-bit samples cannot carry into the neighbouring byte.
    fn add(self, other: Self) -> Self {
        Self(self.0 + other.0)
    }
}

// The worker keeps only owned buffers, never references to mesh snapshots.
thread_local! {
    static IDS: Cell<Vec<BlockId>> = const { Cell::new(Vec::new()) };
    static LEVELS: Cell<Vec<PackedLevels>> = const { Cell::new(Vec::new()) };
}

/// Geometry always sees loaded IDs, even when the corresponding light is pending.
pub(super) struct Volume<'a> {
    pub ids: Vec<BlockId>,
    levels: Vec<PackedLevels>,
    blocks: &'a [Option<MeshBlock>],
}

impl Drop for Volume<'_> {
    /// Return scratch space to this worker even when a job ends early.
    fn drop(&mut self) {
        IDS.set(std::mem::take(&mut self.ids));
        LEVELS.set(std::mem::take(&mut self.levels));
    }
}

/// Keep diagonal selection in the same place as the four corner weights.
#[derive(Clone, Copy)]
pub(super) struct FaceLight {
    pub corners: [[u8; 3]; 4],
    pub flip: bool,
}

impl FaceLight {
    /// Inset surfaces and open-sky fallback have no corner occlusion.
    pub fn uniform(face: Face, level: PackedLevels) -> Self {
        Self {
            corners: [[
                // Store the same quarter-level sums as smoothed faces.
                level.sky() * 4,
                level.block() * 4,
                face.shade_percent(),
            ]; 4],
            flip: false,
        }
    }
}

/// A corner sample may replace both channels even if it does not cast AO.
#[derive(Clone, Copy)]
struct Sample {
    level: PackedLevels,
    occluder: bool,
    opaque: bool,
}

impl Sample {
    /// Count AO in fifths and light in quarters to compare diagonals exactly.
    fn corner(self, a: Self, b: Self, diagonal: Self) -> (u8, u8, u8) {
        let blocked = a.occluder && b.occluder;
        let occluded = u8::from(self.occluder)
            + u8::from(a.occluder)
            + u8::from(b.occluder)
            + u8::from(diagonal.occluder || blocked);
        let light = |s: Self| {
            if s.occluder || s.opaque {
                self.level
            } else {
                s.level
            }
        };
        let sum = self.level
            + light(a)
            + light(b)
            + if blocked { self.level } else { light(diagonal) };
        (sum.sky(), sum.block(), 5 - occluded)
    }
}

impl<'a> From<&MeshInput<'a>> for Volume<'a> {
    /// Copy center rows in bulk and decode only the touching cells of neighbours.
    #[expect(
        clippy::indexing_slicing,
        reason = "each axis partitions the padded range into 1, 32 and 1 cells"
    )]
    fn from(input: &MeshInput<'a>) -> Self {
        let mut volume = Self {
            ids: IDS.take(),
            levels: LEVELS.take(),
            blocks: input.blocks,
        };
        // Missing slots must not inherit geometry or light from the previous job.
        volume.ids.clear();
        volume.ids.resize(Self::SIDE.pow(3), BlockId::AIR);
        volume.levels.clear();
        volume.levels.resize(Self::SIDE.pow(3), PackedLevels::UNLIT);
        // For each relative chunk coordinate: padded start, local start, length.
        let spans = [(0, Self::N - 1, 1), (1, 0, Self::N), (Self::N + 1, 0, 1)];
        for (slot, chunk) in input.chunks.iter().enumerate() {
            let Some(chunk) = chunk else { continue };
            let (px, x, nx) = spans[slot % 3];
            let (pz, z, nz) = spans[slot / 3 % 3];
            let (py, y, ny) = spans[slot / 9];
            let light = input.light[slot];
            for dy in 0..ny {
                for dz in 0..nz {
                    let dst =
                        (py + dy) * Self::PLANE + (pz + dz) * Self::SIDE + px;
                    // A full row starts at X zero. Preserve that alignment and
                    // the constant span length for the shared bulk decoder.
                    let y = (y + dy) as u8;
                    let z = (z + dz) as u8;
                    let start = LocalIndex::new(x as u8, y, z);
                    if nx == Self::N {
                        chunk.decode_into(
                            LocalIndex::new(0, y, z),
                            &mut volume.ids[dst..dst + Self::N],
                        );
                    } else {
                        // X seams only touch one cell of the adjacent chunk.
                        volume.ids[dst] = chunk.get(start);
                    }
                    let src = usize::from(start.0);
                    let levels = &mut volume.levels[dst..dst + nx];
                    match light {
                        Some(ChunkLight::Uniform(value)) => {
                            levels.fill(PackedLevels::from(*value))
                        },
                        Some(ChunkLight::Dense(values)) => {
                            for (dst, value) in
                                levels.iter_mut().zip(&values[src..src + nx])
                            {
                                *dst = PackedLevels::from(*value);
                            }
                        },
                        None => (),
                    }
                }
            }
        }
        volume
    }
}

impl Volume<'_> {
    pub const N: usize = CHUNK_SIZE as usize;
    pub const SIDE: usize = Self::N + 2;
    pub const PLANE: usize = Self::SIDE * Self::SIDE;

    /// Locate a cell of the chunk, which starts behind one padding cell on every axis.
    pub fn index(cell: [i32; 3]) -> usize {
        let [x, y, z] = cell.map(|axis| (axis + 1).cast_unsigned() as usize);
        y * Self::PLANE + z * Self::SIDE + x
    }

    /// Check that only its own block touches a run of cells along X.
    ///
    /// A fluid drops next to air, so it also shows below a neighbour's open surface.
    #[expect(
        clippy::indexing_slicing,
        reason = "center cells have one padded sample per axis"
    )]
    pub fn is_interior<const N: usize>(
        &self,
        start: usize,
        fluid: bool,
    ) -> bool {
        let id = self.ids[start];
        let same =
            |at: usize, len| self.ids[at..at + len].iter().all(|&v| v == id);
        let ringed = |at: usize| {
            same(at - 1, N + 2)
                && same(at - Self::SIDE, N)
                && same(at + Self::SIDE, N)
        };
        let above = start + Self::PLANE;
        ringed(start)
            && same(start - Self::PLANE, N)
            && (if fluid { ringed(above) } else { same(above, N) })
    }

    /// Return the padded neighbour indices in Face::ALL order.
    pub fn neighbors(i: usize) -> [usize; 6] {
        [
            i + Self::PLANE,
            i - Self::PLANE,
            i - Self::SIDE,
            i + Self::SIDE,
            i + 1,
            i - 1,
        ]
    }

    /// Ignore pending geometry for lighting while preserving it for face culling.
    #[expect(
        clippy::indexing_slicing,
        reason = "one step along each distinct axis stays in the padding"
    )]
    fn sample(&self, i: usize) -> Sample {
        let level = self.levels[i];
        let block = if level == PackedLevels::UNLIT {
            None
        } else {
            self.blocks[usize::from(self.ids[i].0)].as_ref()
        };
        Sample {
            level: if level == PackedLevels::UNLIT {
                ChunkLight::MAX.into()
            } else {
                level
            },
            occluder: block.is_some_and(|b| b.occluder),
            opaque: block.is_some_and(|b| b.light_opacity == ChunkLight::MAX),
        }
    }

    /// Read both levels inside a cell, where no face or corner dims the full shade.
    pub fn cell_light(&self, cell: usize) -> [u8; 3] {
        let level = self.sample(cell).level;
        [level.sky() * 4, level.block() * 4, 100]
    }

    /// Sample the face plane in the same right/up basis as the quad vertices.
    pub fn lighting(
        &self,
        cell: usize,
        outside: usize,
        face: Face,
        boundary: bool,
    ) -> FaceLight {
        if !boundary {
            return FaceLight::uniform(face, self.sample(cell).level);
        }
        let s = Self::SIDE as isize;
        let p = Self::PLANE as isize;
        let (right, up) = match face {
            Face::Up => (1, -s),
            Face::Down => (1, s),
            Face::North => (-1, p),
            Face::South => (1, p),
            Face::East => (-s, p),
            Face::West => (s, p),
        };
        let at = |delta| self.sample(outside.wrapping_add_signed(delta));
        let center = at(0);
        let [left, right_side, bottom, top] = [-right, right, -up, up].map(at);
        let corners = [
            center.corner(left, bottom, at(-right - up)),
            center.corner(right_side, bottom, at(right - up)),
            center.corner(right_side, top, at(right + up)),
            center.corner(left, top, at(-right + up)),
        ];
        // All weights have the same denominator (4 * 5), including the +1.
        let [a, b, c, d] = corners.map(|(sky, block, ao)| {
            u16::from(sky.max(block) + 4) * u16::from(ao)
        });
        // All face shades are tenths and AO is in fifths, so percentages are exact.
        let shade = face.shade_percent() / 5;
        FaceLight {
            corners: corners.map(|(sky, block, ao)| [sky, block, shade * ao]),
            flip: a + c < b + d,
        }
    }
}
