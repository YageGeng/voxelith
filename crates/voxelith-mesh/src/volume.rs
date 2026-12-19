//! Padded X/Z/Y rows keep every face's nine samples in one allocation per channel.
use std::cell::Cell;

use voxelith_core::{BlockId, CHUNK_SIZE, Face, LocalIndex};
use voxelith_light::ChunkLight;

use super::{MeshBlock, MeshInput};

// The worker keeps only owned buffers, never references to mesh snapshots.
thread_local! {
    static IDS: Cell<Vec<BlockId>> = const { Cell::new(Vec::new()) };
    static LEVELS: Cell<Vec<u8>> = const { Cell::new(Vec::new()) };
}

/// Geometry always sees loaded IDs, even when the corresponding light is pending.
pub(super) struct Volume<'a> {
    pub ids: Vec<BlockId>,
    levels: Vec<u8>,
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
    pub uv: [[f32; 2]; 4],
    pub flip: bool,
}

impl FaceLight {
    // Normalize the four corner samples against direct sky.
    const MAX_SUM: f32 = (4 * ChunkLight::MAX) as f32;

    /// Inset surfaces and open-sky fallback have no corner occlusion.
    pub fn uniform(face: Face, level: u8) -> Self {
        Self {
            uv: [[f32::from(level) / f32::from(ChunkLight::MAX), face.shade()];
                4],
            flip: false,
        }
    }
}

/// A corner sample may replace skylight even if it does not cast AO.
#[derive(Clone, Copy)]
struct Sample {
    level: u8,
    occluder: bool,
    opaque: bool,
}

impl Sample {
    /// Count AO in fifths and light in quarters to compare diagonals exactly.
    fn corner(self, a: Self, b: Self, diagonal: Self) -> (u8, u8) {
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
        (sum, 5 - occluded)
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
        volume.levels.resize(Self::SIDE.pow(3), Self::UNLIT);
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
                        Some(ChunkLight::Uniform(value)) => levels.fill(*value),
                        Some(ChunkLight::Dense(values)) => {
                            levels.copy_from_slice(&values[src..src + nx])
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
    const N: usize = CHUNK_SIZE as usize;
    const UNLIT: u8 = u8::MAX;
    pub const SIDE: usize = Self::N + 2;
    pub const PLANE: usize = Self::SIDE * Self::SIDE;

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
        let block = if level == Self::UNLIT {
            None
        } else {
            self.blocks[usize::from(self.ids[i].0)].as_ref()
        };
        Sample {
            level: level.min(ChunkLight::MAX),
            occluder: block.is_some_and(|b| b.occluder),
            opaque: block.is_some_and(|b| b.light_opacity == ChunkLight::MAX),
        }
    }

    /// Sample the face plane in the same right/up basis as the quad vertices.
    #[expect(
        clippy::indexing_slicing,
        reason = "the current cell is inside the padded center"
    )]
    pub fn lighting(
        &self,
        cell: usize,
        outside: usize,
        face: Face,
        boundary: bool,
    ) -> FaceLight {
        if !boundary {
            return FaceLight::uniform(
                face,
                self.levels[cell].min(ChunkLight::MAX),
            );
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
        let [a, b, c, d] =
            corners.map(|(sum, ao)| u16::from(sum + 4) * u16::from(ao));
        FaceLight {
            uv: corners.map(|(sum, ao)| {
                [
                    f32::from(sum) / FaceLight::MAX_SUM,
                    face.shade() * (f32::from(ao) / 5.),
                ]
            }),
            flip: a + c < b + d,
        }
    }
}
