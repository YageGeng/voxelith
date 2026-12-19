use glam::IVec3;
use serde::{Deserialize, Serialize};

use crate::Face;

pub const CHUNK_SIZE: i32 = 32;
pub const WORLD_HEIGHT: i32 = 384;
pub const CHUNK_LAYERS: i32 = WORLD_HEIGHT / CHUNK_SIZE;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BlockPos(pub IVec3);

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChunkPos(pub IVec3);

/// Linear cell index in x, z, y order, from 0 through 32767.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LocalIndex(pub u16);

impl BlockPos {
    /// Use floor division so that block -1 belongs to chunk -1.
    pub fn chunk(self) -> ChunkPos {
        ChunkPos(self.0.div_euclid(IVec3::splat(CHUNK_SIZE)))
    }

    /// Map each coordinate into the non-negative local range.
    pub fn local(self) -> LocalIndex {
        let local = self.0.rem_euclid(IVec3::splat(CHUNK_SIZE)).as_u8vec3();
        LocalIndex::new(local.x, local.y, local.z)
    }

    /// Check the world's half-open vertical block range.
    pub fn in_world(self) -> bool {
        (0..WORLD_HEIGHT).contains(&self.0.y)
    }

    /// List the chunks whose visible faces can change after this edit.
    pub fn touching_chunks(self) -> Vec<ChunkPos> {
        if !self.in_world() {
            return Vec::new();
        }
        let own = self.chunk();
        let local = self.0 - own.origin().0;
        let mut chunks = vec![own];
        // Test the step locally to avoid overflowing at extreme world X/Z.
        for face in Face::ALL {
            let step = face.normal();
            let adjacent = local + step;
            if adjacent.min_element() < 0
                || adjacent.max_element() >= CHUNK_SIZE
            {
                let neighbor = ChunkPos(own.0 + step);
                if neighbor.in_world() {
                    chunks.push(neighbor);
                }
            }
        }
        chunks
    }
}

impl ChunkPos {
    /// Return the world position of the chunk's lowest-coordinate cell.
    pub fn origin(self) -> BlockPos {
        BlockPos(self.0 * CHUNK_SIZE)
    }

    /// Convert a local storage index back to world coordinates.
    pub fn block(self, index: LocalIndex) -> BlockPos {
        let (x, y, z) = index.xyz();
        BlockPos(self.origin().0 + IVec3::new(x.into(), y.into(), z.into()))
    }

    /// Check whether this layer exists in the world.
    pub fn in_world(self) -> bool {
        (0..CHUNK_LAYERS).contains(&self.0.y)
    }
}

impl LocalIndex {
    /// Pack five bits per coordinate, keeping horizontal rows contiguous.
    pub const fn new(x: u8, y: u8, z: u8) -> Self {
        assert!(x < 32 && y < 32 && z < 32);
        Self(x as u16 | (z as u16) << 5 | (y as u16) << 10)
    }

    /// Unpack the storage order into conventional x, y, z coordinates.
    pub const fn xyz(self) -> (u8, u8, u8) {
        (
            (self.0 & 31) as u8,
            (self.0 >> 10) as u8,
            ((self.0 >> 5) & 31) as u8,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::ivec3;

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
        assert_eq!(index.0, 1 + 3 * 32 + 2 * 1024);
        assert_eq!(index.xyz(), (1, 2, 3));
        assert_eq!(LocalIndex::new(31, 31, 31).0, 32767);
    }

    /// Edits affect face neighbours but never diagonals or missing layers.
    #[test]
    fn touching_chunks_on_corner() {
        let own = ChunkPos(ivec3(0, 0, 0));
        let chunks = BlockPos(ivec3(0, 0, 31)).touching_chunks();
        assert_eq!(chunks.len(), 3);
        assert!(chunks.contains(&own));
        assert!(chunks.contains(&ChunkPos(ivec3(-1, 0, 0))));
        assert!(chunks.contains(&ChunkPos(ivec3(0, 0, 1))));
        assert_eq!(BlockPos(ivec3(1, 2, 3)).touching_chunks(), [own]);
        assert!(
            BlockPos(ivec3(1, 31, 3))
                .touching_chunks()
                .contains(&ChunkPos(ivec3(0, 1, 0)))
        );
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
