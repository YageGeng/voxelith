//! Chunk snapshots and the scan that turns them into meshes.
use std::collections::BTreeMap;

use glam::ivec3;
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, BlockTint, CHUNK_SIZE, ChunkPos, ChunkStorage, Face,
    LocalIndex, RenderLayer,
};
use voxelith_light::ChunkLight;

use crate::mesher::ChunkMesher;
use crate::volume::Volume;
use crate::{ChunkMeshes, ColumnTints, MeshBlock, PackedTint};

/// Read-only chunk snapshots and a shared table indexed by runtime block ID.
#[derive(TypedBuilder)]
pub struct MeshInput<'a> {
    /// X varies fastest, then Z, then Y. Only the center is required.
    pub chunks: [Option<&'a ChunkStorage>; MeshInput::SLOTS],
    /// Only the center chunk emits plants buried under its snow layers.
    #[builder(default)]
    pub buried: Option<&'a BTreeMap<LocalIndex, BlockId>>,
    /// Missing light leaves the geometry visible under open sky.
    pub light: [Option<&'a ChunkLight>; MeshInput::SLOTS],
    /// Air has no entry, so it neither emits nor occludes faces.
    pub blocks: &'a [Option<MeshBlock>],
    /// All vertical layers share one season snapshot.
    pub tints: &'a ColumnTints,
    /// Show plants and leaves with half of their cards, enlarged to cover as much.
    #[builder(default)]
    pub distant: bool,
}

impl MeshInput<'_> {
    /// The center and its one-chunk halo on every axis.
    pub const SLOTS: usize = 3 * 3 * 3;
    pub const CENTER: usize = Self::SLOTS / 2;

    /// Enumerate snapshots in the padded volume's X/Z/Y slot order.
    pub fn neighborhood(center: ChunkPos) -> [ChunkPos; MeshInput::SLOTS] {
        std::array::from_fn(|slot| {
            let i = slot as i32;
            let mut pos = center.0;
            pos.x += i % 3 - 1;
            pos.z += i / 3 % 3 - 1;
            pos.y += i / 9 - 1;
            ChunkPos(pos)
        })
    }

    /// Find the sides without a loaded neighbour, where a camera never stands.
    ///
    /// They face the void below the world or lie past the view distance and point away from
    /// the player. The arrival of a column remeshes its neighbours, which restores the faces.
    fn unseen(&self) -> [bool; 6] {
        Face::ALL.map(|face| {
            let n = face.normal();
            let slot = Self::CENTER as i32 + n.x + 3 * n.z + 9 * n.y;
            // Players can fly above the topmost layer, which has no neighbour either.
            face != Face::Up
                && matches!(
                    self.chunks.get(slot.cast_unsigned() as usize),
                    Some(None)
                )
        })
    }

    /// Resolve center and neighbor IDs through the same negotiated table.
    pub(super) fn block(&self, id: BlockId) -> Option<&MeshBlock> {
        self.blocks
            .get(usize::from(id.0))
            .expect("unregistered block")
            .as_ref()
    }

    /// Sample the climate color of the column that holds a chunk-local cell.
    pub(super) fn tint(&self, tint: BlockTint, pos: BlockPos) -> PackedTint {
        let p = pos.0.as_u8vec3();
        self.tints
            .packed(tint.colormap, LocalIndex::column_index(p.x, p.z))
    }

    /// Share the padded volume and lighting path between terrain and isolated models.
    pub(super) fn mesher(
        &self,
        origin: BlockPos,
        unseen: [bool; 6],
    ) -> ChunkMesher<'_> {
        ChunkMesher::builder()
            .input(self)
            .volume(Volume::from(self))
            .unseen(unseen)
            .origin(origin)
            .build()
    }

    /// Hash world positions for texture rotation while keeping vertices local.
    #[expect(
        clippy::indexing_slicing,
        reason = "each row lies in the center of the padded volume"
    )]
    pub fn mesh_at(&self, chunk: ChunkPos) -> ChunkMeshes {
        let center = self.chunks[Self::CENTER].expect("mesh center is loaded");
        // Only uniform full blocks that hide each other can skip the interior.
        let shell = if let ChunkStorage::Uniform(id) = center {
            let Some(block) = self.block(*id) else {
                return ChunkMeshes::default();
            };
            // Cutouts and leaves can reveal interior faces through their gaps.
            block.shape.is_full()
                && !matches!(
                    block.layer,
                    RenderLayer::Cutout | RenderLayer::Foliage
                )
        } else {
            false
        };
        // Only world chunks hide boundary faces towards missing neighbours.
        let mut mesher = self.mesher(chunk.origin(), self.unseen());
        let last = CHUNK_SIZE - 1;
        for y in 0..CHUNK_SIZE {
            for z in 0..CHUNK_SIZE {
                let rim =
                    shell && (1..last).contains(&y) && (1..last).contains(&z);
                let row = (y + 1).cast_unsigned() as usize * Volume::PLANE
                    + (z + 1).cast_unsigned() as usize * Volume::SIDE
                    + 1;
                // Air-only rows are common above the surface. Reject them in
                // bulk before running any per-cell block and face lookups.
                if mesher.volume.ids[row..row + CHUNK_SIZE as usize]
                    .iter()
                    .all(|&id| id == BlockId::AIR)
                {
                    continue;
                }
                // A buried run of identical opaque cubes has no visible faces.
                // Compare whole slices so a worker can reject 32 cells at once.
                let ids = &mesher.volume.ids;
                let id = ids[row];
                let width = CHUNK_SIZE as usize;
                if !rim
                    && id != BlockId::AIR
                    && ids[row - 1..row + width + 1].iter().all(|&v| v == id)
                    && self.block(id).is_some_and(|b| {
                        b.shape.is_full() && b.layer == RenderLayer::Opaque
                    })
                    && [Volume::PLANE, Volume::SIDE].into_iter().all(|d| {
                        ids[row - d..row - d + width] == ids[row..row + width]
                            && ids[row + d..row + d + width]
                                == ids[row..row + width]
                    })
                {
                    continue;
                }
                for x in (0..CHUNK_SIZE).step_by(if rim {
                    last.cast_unsigned() as usize
                } else {
                    1
                }) {
                    // Vertex coordinates are already local, so no packed-index round trip is needed.
                    mesher.cell(
                        row + x.cast_unsigned() as usize,
                        BlockPos(ivec3(x, y, z)),
                    );
                }
            }
        }
        // Emit sparse plants only after all visible cells have been scanned.
        mesher.finish()
    }
}
