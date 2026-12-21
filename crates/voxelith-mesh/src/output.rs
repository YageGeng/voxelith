//! Vertex buffers for one chunk, split by render layer.
use typed_builder::TypedBuilder;
use voxelith_core::RenderLayer;

use crate::mesher::Quad;
use crate::{PackedTint, UvRect};

/// Indexed triangles with independent vertices for each visible block face.
#[derive(Debug, PartialEq, TypedBuilder)]
#[builder(field_defaults(default))]
pub struct ChunkMeshData {
    pub positions: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// One RGB10 word per vertex, with implicit opaque alpha.
    pub colors: Vec<u32>,
    /// Quarter-level sky and block sums, shade times AO in percent, and flat frame count.
    pub light: Vec<[u8; 4]>,
    pub indices: Vec<u32>,
    /// Track visible tint masks even while the climate grid is missing.
    pub tinted: bool,
}

impl Default for ChunkMeshData {
    /// Initialize each layer through the same builder as standalone mesh data.
    fn default() -> Self {
        Self::builder().build()
    }
}

impl ChunkMeshData {
    /// Count quads, each represented by two indexed triangles.
    pub fn face_count(&self) -> usize {
        self.indices.len() / 6
    }

    /// Emit both full and partial faces with independent tint and light data.
    pub(super) fn push_face(
        &mut self,
        quad: &Quad,
        tile: UvRect,
        frames: u8,
        tint: Option<PackedTint>,
    ) {
        // Reserve only layers that actually emit faces. A modest first
        // allocation avoids repeated growth without sizing sparse layers as terrain.
        if self.positions.is_empty() {
            let faces = 128;
            self.positions.reserve(faces * 4);
            self.uvs.reserve(faces * 4);
            self.colors.reserve(faces * 4);
            self.light.reserve(faces * 4);
            self.indices.reserve(faces * 6);
        }
        let base = self.positions.len() as u32;
        self.positions.extend(quad.positions);
        let [u0, v0] = tile.min;
        let [u1, v1] = tile.max;
        let mut uv = [[u0, v1], [u1, v1], [u1, v0], [u0, v0]];
        uv.rotate_left(quad.rotation);
        self.uvs.extend(uv);
        self.light.extend(
            quad.light
                .corners
                .map(|[sky, block, shade]| [sky, block, shade, frames]),
        );
        self.tinted |= tint.is_some();
        // All four vertices share a packed tint and an implicit alpha of one.
        let color = u32::from(tint.unwrap_or(PackedTint::WHITE));
        self.colors.extend([color; 4]);
        // Change only the shared edge, preserving winding and vertex order.
        let indices = if quad.light.flip {
            [0, 1, 3, 1, 2, 3]
        } else {
            [0, 1, 2, 0, 2, 3]
        };
        self.indices.extend(indices.map(|i| base + i));
    }
}

/// Independent buffers in RenderLayer::ALL order let the renderer skip empty layers.
#[derive(Debug, Default, PartialEq)]
pub struct ChunkMeshes(pub [ChunkMeshData; RenderLayer::ALL.len()]);

impl ChunkMeshes {
    /// A single visible tinted quad makes the whole chunk season-dependent.
    pub fn tinted(&self) -> bool {
        self.0.iter().any(|layer| layer.tinted)
    }
}

impl std::ops::Index<RenderLayer> for ChunkMeshes {
    type Output = ChunkMeshData;

    /// Address a layer by the same discriminant used for material slots.
    fn index(&self, layer: RenderLayer) -> &Self::Output {
        self.0.get(layer as usize).expect("registered render layer")
    }
}

impl std::ops::IndexMut<RenderLayer> for ChunkMeshes {
    /// Append faces directly to the buffer for the negotiated render layer.
    fn index_mut(&mut self, layer: RenderLayer) -> &mut Self::Output {
        self.0
            .get_mut(layer as usize)
            .expect("registered render layer")
    }
}
