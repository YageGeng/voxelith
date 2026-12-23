//! Vertex buffers for one chunk, split by render layer.
use typed_builder::TypedBuilder;
use voxelith_core::{BlockId, BlockPos, ItemModel, RenderLayer, TextureRef};

use crate::mesher::Quad;
use crate::volume::Volume;
use crate::{ColumnTints, MeshBlock, MeshInput, PackedTint, UvRect};

/// Indexed triangles with four vertices per quad, shared by both sides of a plant.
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
    /// Above RGB10, 0 marks ordinary faces, 1 the (0,0)–(1,1) XZ diagonal
    /// and 2 the (1,0)–(0,1) diagonal, so both sides can share a sprite.
    pub const CROSS_MASK: u32 = 3 << Self::CROSS_SHIFT;
    const CROSS_SHIFT: u32 = 30;

    /// Expand a single packed sky and block sample to the terrain vertex's four-corner sums.
    pub fn light_channels(level: u8) -> [u8; 2] {
        [
            (level & voxelith_light::ChunkLight::MAX) * 4,
            (level >> 4) * 4,
        ]
    }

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

    /// Tag the last plant quad for view-dependent U coordinates and draw both sides.
    pub(super) fn push_back_face(&mut self, plane: u32) {
        // All four vertices use the same normal when choosing the sprite direction.
        let colors = self.colors.last_chunk_mut::<4>().expect("plant quad");
        for color in colors {
            *color |= plane << Self::CROSS_SHIFT;
        }
        // Opposite triangle windings preserve visibility with back-face culling.
        let &[a, b, c, d, e, f] = self
            .indices
            .last_chunk()
            .expect("a front face precedes its back");
        self.indices.extend([c, b, a, f, e, d]);
    }
}

/// Independent buffers in RenderLayer::ALL order let the renderer skip empty layers.
#[derive(Debug, Default, PartialEq)]
pub struct ChunkMeshes(pub [ChunkMeshData; RenderLayer::ALL.len()]);

impl ChunkMeshes {
    /// Give standalone geometry an air-padded cell without allocating a world block ID.
    pub fn of_item(
        model: &ItemModel,
        uv: impl Fn(&TextureRef) -> UvRect,
    ) -> Self {
        // Thin tools need the box projection. Only crossed planes wrap a cutout sprite.
        let layer = if model.shape.is_cross() {
            RenderLayer::Cutout
        } else {
            RenderLayer::Opaque
        };
        let parts = model
            .part_textures
            .iter()
            .map(|part| part.as_ref().map(|t| (uv(t), t.frames())))
            .collect();
        let block = MeshBlock::builder()
            .layer(layer)
            .shape(model.shape.clone())
            .occluder(false)
            .light_opacity(0)
            .random_rotation(false)
            .uvs(model.textures.each_ref().map(uv))
            .frames(model.textures.each_ref().map(TextureRef::frames))
            .parts(parts)
            .build();
        // The local two-entry table and neutral tints exist only for this one mesh.
        Self::of_block(
            BlockId(1),
            &[None, Some(block)],
            &ColumnTints::default(),
        )
    }

    /// Build one block at the origin under open sky, with no occluding neighbours.
    pub fn of_block(
        id: BlockId,
        blocks: &[Option<MeshBlock>],
        tints: &ColumnTints,
    ) -> Self {
        // Empty snapshots initialise the scratch volume to air and open sky.
        let input = MeshInput::builder()
            .chunks([None; MeshInput::SLOTS])
            .light([None; MeshInput::SLOTS])
            .blocks(blocks)
            .tints(tints)
            .build();
        let origin = BlockPos(Default::default());
        let mut mesher = input.mesher(origin, [false; 6]);
        // Skip the chunk scan and visit just the first cell inside the one-cell halo.
        let first = Volume::PLANE + Volume::SIDE + 1;
        *mesher.volume.ids.get_mut(first).expect("padded origin") = id;
        mesher.cell(first, origin);
        // Only isolated models outlive the upload as templates for relighting.
        // Release the chunk-sized reservations once, before caching any model.
        let mut model = mesher.finish();
        for layer in &mut model.0 {
            layer.positions.shrink_to_fit();
            layer.uvs.shrink_to_fit();
            layer.colors.shrink_to_fit();
            layer.light.shrink_to_fit();
            layer.indices.shrink_to_fit();
        }
        model
    }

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MeshOverlay;
    use std::path::Path;
    use voxelith_core::{
        BlockRegistry, ChunkPos, ChunkStorage, Content, LocalIndex,
    };

    /// An identical set of thin boxes must keep each end grain tile and its projected UVs.
    #[test]
    fn item_model_matches_block_faces_and_part_overrides() {
        let registry = Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
            .unwrap()
            .blocks;
        let def = registry
            .def(registry.id("base:loose-sticks").unwrap())
            .unwrap();
        let uv = |texture: &TextureRef| {
            let u = if texture.path().ends_with("loose_sticks_end.png") {
                0.5
            } else {
                0.
            };
            UvRect {
                min: [u, 0.],
                max: [u + 0.5, 0.5],
            }
        };
        let block = MeshBlock::new(def, None, |t| (uv(t), t.frames()));
        let reference = ChunkMeshes::of_block(
            BlockId(1),
            &[None, Some(block)],
            &ColumnTints::default(),
        );
        let model = ItemModel {
            shape: def.shape.clone(),
            textures: def.textures.clone(),
            part_textures: def.part_textures.clone(),
        };
        assert_eq!(ChunkMeshes::of_item(&model, uv), reference);
    }

    /// Compare every vertex, UV and light sample with a loaded, air-padded origin.
    #[test]
    fn block_model_matches_isolated_block() {
        let registry = Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
            .unwrap()
            .blocks;
        let tile = UvRect {
            min: [0.; 2],
            max: [1.; 2],
        };
        let air = ChunkStorage::Uniform(BlockId::AIR);
        let tints = ColumnTints::default();
        let mut blocks = vec![None; registry.len()];
        for code in
            ["base:planks", "base:glass", "base:slab-planks", "base:sand"]
        {
            let id = registry.id(code).unwrap();
            let def = registry.def(id).unwrap();
            let overlay = def.overlay.as_ref().map(|frame| MeshOverlay {
                faces: frame.faces,
                uv: tile,
                tint: frame.tint,
            });
            blocks[usize::from(id.0)] =
                Some(MeshBlock::new(def, overlay, |_| (tile, 0)));
            let model = ChunkMeshes::of_block(id, &blocks, &tints);
            let mut center = air.clone();
            center.set(LocalIndex::new(0, 0, 0), id);
            let mut chunks = [Some(&air); MeshInput::SLOTS];
            chunks[MeshInput::CENTER] = Some(&center);
            let reference = MeshInput::builder()
                .chunks(chunks)
                .light([None; MeshInput::SLOTS])
                .blocks(&blocks)
                .tints(&tints)
                .build()
                .mesh_at(ChunkPos(Default::default()));
            assert_eq!(model, reference, "{code}");
            // Isolated models stay resident for the session, unlike chunk scratch space.
            for layer in &model.0 {
                let vertices = layer.positions.len();
                let indices = layer.indices.len();
                assert_eq!(layer.positions.capacity(), vertices, "{code}");
                assert_eq!(layer.uvs.capacity(), vertices, "{code}");
                assert_eq!(layer.colors.capacity(), vertices, "{code}");
                // Cubes, slabs and cutout glass frames never need a plant normal.
                assert!(
                    layer.colors.iter().all(|word| word >> 30 == 0),
                    "{code}"
                );
                assert_eq!(layer.light.capacity(), vertices, "{code}");
                assert_eq!(layer.indices.capacity(), indices, "{code}");
            }
            let surface = &model[def.render];
            assert_eq!(surface.face_count(), 6, "{code}");
            assert!(
                surface
                    .light
                    .iter()
                    .all(|&[sky, block, ..]| (sky, block) == (60, 0))
            );
            match code {
                "base:glass" => {
                    assert_eq!(model[RenderLayer::Cutout].face_count(), 6)
                },
                "base:slab-planks" => {
                    let heights = surface.positions.iter().map(|p| p[1]);
                    assert_eq!(
                        (
                            heights.clone().min_by(f32::total_cmp),
                            heights.max_by(f32::total_cmp)
                        ),
                        (Some(0.), Some(0.5))
                    );
                },
                "base:sand" => assert!(def.random_rotation),
                _ => {},
            }
        }
    }
}
