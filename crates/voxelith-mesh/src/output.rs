//! Vertex buffers for one chunk, split by render layer.
use std::path::Path;

use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockModel, BlockPos, ItemModel, RenderLayer, TextureRef,
};

use crate::mesher::Quad;
use crate::volume::{FaceLight, Volume};
use crate::{ColumnTints, MeshBlock, MeshInput, MeshPart, PackedTint, UvRect};

/// Indexed triangles with four vertices per quad.
#[derive(Debug, PartialEq, TypedBuilder)]
#[builder(field_defaults(default))]
pub struct ChunkMeshData {
    pub positions: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub colors: Vec<PackedTint>,
    /// Quarter-level sky and block sums, shade times AO in percent, and the motion: how
    /// often a strip of frames doubles, or five bits about how a plant's card sways.
    pub light: Vec<[u8; 4]>,
    pub indices: Vec<u32>,
    /// Track visible tint masks even while the climate grid is missing.
    pub tinted: bool,
    /// Plants or leaves look different from afar, even if none of them shows.
    pub varies: bool,
}

impl Default for ChunkMeshData {
    /// Initialize each layer through the same builder as standalone mesh data.
    fn default() -> Self {
        Self::builder().build()
    }
}

impl ChunkMeshData {
    /// Put another mesh behind this one.
    pub fn append(&mut self, mut more: Self) {
        let first = self.positions.len() as u32;
        self.positions.append(&mut more.positions);
        self.uvs.append(&mut more.uvs);
        self.colors.append(&mut more.colors);
        self.light.append(&mut more.light);
        self.indices
            .extend(more.indices.iter().map(|it| it + first));
        self.tinted |= more.tinted;
        self.varies |= more.varies;
    }

    /// Add all cards of a model under open sky, where only their own shade darkens them.
    #[expect(
        clippy::cast_sign_loss,
        reason = "the shade of a card is a fraction"
    )]
    pub fn push_cards(
        &mut self,
        model: &BlockModel,
        uv: impl Fn(&Path) -> UvRect,
    ) {
        for card in &model.0 {
            let [foot, tip] = card
                .shade
                .map(|shade| [60, 0, (shade * 100.).round() as u8]);
            let quad = Quad {
                positions: card.corners.map(Into::into),
                light: FaceLight {
                    corners: [foot, foot, tip, tip],
                    flip: false,
                },
                rotation: 0,
            };
            let tile = uv(&card.texture).crop(card.uv);
            self.push_face(&quad, tile, [0; 4], None);
        }
    }

    /// Emit both full and partial faces with independent tint and light data.
    ///
    /// `motion` is the last byte of the light at each corner.
    pub(super) fn push_face(
        &mut self,
        quad: &Quad,
        tile: UvRect,
        motion: [u8; 4],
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
            quad.light.corners.into_iter().zip(motion).map(
                |([sky, block, shade], motion)| [sky, block, shade, motion],
            ),
        );
        self.tinted |= tint.is_some();
        self.colors.extend([tint.unwrap_or(PackedTint::WHITE); 4]);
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
    /// Give standalone geometry an air-padded cell without allocating a world block ID.
    ///
    /// Cards join the foliage, which shows them from both sides.
    pub fn of_item(model: &ItemModel, uv: impl Fn(&Path) -> UvRect) -> Self {
        let parts = model
            .part_textures
            .iter()
            .map(|part| {
                let tile = part.as_ref().map(|t| (uv(t.path()), t.frames()));
                MeshPart::from(tile)
            })
            .collect();
        let block = MeshBlock::builder()
            .layer(RenderLayer::Opaque)
            .shape(model.shape.clone())
            .occluder(false)
            .light_opacity(0)
            .random_rotation(false)
            .uvs(model.textures.each_ref().map(|t| uv(t.path())))
            .frames(model.textures.each_ref().map(TextureRef::frames))
            .parts(parts)
            .build();
        // The local two-entry table and neutral tints exist only for this one mesh.
        let mut meshes = Self::of_block(
            BlockId(1),
            &[None, Some(block)],
            &ColumnTints::default(),
        );
        if let Some(cards) = &model.cards {
            meshes[RenderLayer::Foliage].push_cards(cards, uv);
        }
        meshes
    }

    /// Build the item of a block at the origin under open sky, without neighbours.
    ///
    /// Only plants for pots look different from the block, as a bunch for one hand.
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
        mesher.item = true;
        // Skip the chunk scan and visit just the first cell.
        let first = Volume::index([0; 3]);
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

    /// Tell whether the distance of the player matters to this chunk.
    pub fn varies(&self) -> bool {
        self.0.iter().any(|layer| layer.varies)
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
    use glam::Vec3;
    use voxelith_core::{
        BlockModel, BlockRegistry, BlockShape, ChunkPos, ChunkStorage, Content,
        LocalIndex, ModelCard,
    };

    impl ChunkMeshData {
        /// Count the faces, each of two indexed triangles.
        pub(crate) fn face_count(&self) -> usize {
            self.indices.len() / 6
        }
    }

    /// An identical set of thin boxes must keep each end grain tile and its projected UVs.
    #[test]
    fn item_model_matches_block_faces_and_part_overrides() {
        let registry = Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
            .unwrap()
            .blocks;
        let def = registry
            .def(registry.id("base:loose-sticks").unwrap())
            .unwrap();
        let uv = |texture: &Path| {
            let u = if texture.ends_with("loose_sticks_end.png") {
                0.5
            } else {
                0.
            };
            UvRect {
                min: [u, 0.],
                max: [u + 0.5, 0.5],
            }
        };
        let block = MeshBlock::new(def, |_, texture| uv(texture));
        let reference = ChunkMeshes::of_block(
            BlockId(1),
            &[None, Some(block)],
            &ColumnTints::default(),
        );
        let model = ItemModel::builder()
            .shape(def.shape.clone())
            .textures(def.art.textures.clone())
            .part_textures(def.art.part_textures.clone())
            .build();
        assert_eq!(ChunkMeshes::of_item(&model, uv), reference);
    }

    /// Cards keep their corners, the cut of their picture and the shade of both edges.
    #[test]
    fn cards_of_an_item_stand_beside_its_boxes() {
        let card = |lift: f32, shade| {
            ModelCard::builder()
                .corners([
                    Vec3::new(0.5, lift, 0.25),
                    Vec3::new(1.5, lift, 0.5),
                    Vec3::new(1.5, lift + 0.25, 0.75),
                    Vec3::new(0.5, lift + 0.25, 0.5),
                ])
                .uv([0.25, 0., 0.75, 0.5])
                .texture("stalk.png".into())
                .tint(false)
                .shade(shade)
                .build()
        };
        let cards = [card(0., [0.7, 0.925]), card(0.5, [1., 0.])];
        let plain = ItemModel::builder()
            .shape(BlockShape::Cube)
            .textures(Default::default())
            .part_textures(Box::new([None]))
            .build();
        let mut model = plain.clone();
        model.cards = Some(BlockModel(Box::new(cards.clone())));
        // Only the stalk lies in the second half of the sheet.
        let uv = |texture: &Path| {
            let u = if texture == Path::new("stalk.png") {
                0.5
            } else {
                0.
            };
            UvRect {
                min: [u, 0.],
                max: [u + 0.5, 1.],
            }
        };
        let meshes = ChunkMeshes::of_item(&model, uv);
        let boxes = ChunkMeshes::of_item(&plain, uv);
        for layer in RenderLayer::ALL {
            if layer != RenderLayer::Foliage {
                assert_eq!(meshes[layer], boxes[layer], "{layer:?}");
            }
        }
        assert!(boxes[RenderLayer::Foliage].positions.is_empty());
        let stalks = &meshes[RenderLayer::Foliage];
        assert_eq!(stalks.face_count(), cards.len());
        let corners = cards.iter().flat_map(|card| card.corners);
        let corners = corners.map(<[f32; 3]>::from);
        assert!(stalks.positions.iter().copied().eq(corners));
        let cut = [[0.625, 0.5], [0.875, 0.5], [0.875, 0.], [0.625, 0.]];
        assert_eq!(stalks.uvs, cut.repeat(2));
        let shades = [[70, 70, 93, 93], [100, 100, 0, 0]].concat();
        let light = shades.into_iter().map(|shade| [60, 0, shade, 0]);
        assert!(stalks.light.iter().copied().eq(light));
    }

    /// The hand holds a smaller bunch of what grows wild, but every other plant as it is.
    #[test]
    fn only_plants_for_pots_are_gathered() {
        let registry = Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
            .unwrap()
            .blocks;
        let tile = UvRect {
            min: [0.; 2],
            max: [1.; 2],
        };
        let tints = ColumnTints::default();
        let mut blocks: Vec<_> = registry
            .iter()
            .map(|(_, def)| Some(MeshBlock::new(def, |_, _| tile)))
            .collect();
        blocks[0] = None;
        let mut counts = [0; 2];
        for (id, def) in registry.iter() {
            if !def.shape.is_plant() || def.art.models.is_empty() {
                continue;
            }
            let model = ChunkMeshes::of_block(id, &blocks, &tints);
            let mut center = ChunkStorage::Uniform(BlockId::AIR);
            center.set(LocalIndex::new(0, 0, 0), id);
            let mut chunks = [None; MeshInput::SLOTS];
            chunks[MeshInput::CENTER] = Some(&center);
            let mut wild = MeshInput::builder()
                .chunks(chunks)
                .light([None; MeshInput::SLOTS])
                .blocks(&blocks)
                .tints(&tints)
                .build()
                .mesh_at(ChunkPos(Default::default()));
            // Only the wind of the world is missing in a hand.
            for light in &mut wild[RenderLayer::Foliage].light {
                light[3] = 0;
            }
            let potted = def.is_potted();
            counts[usize::from(potted)] += 1;
            if !potted {
                assert_eq!(model, wild, "{}", def.code);
                continue;
            }
            let [held, wild] = [&model, &wild].map(|mesh| {
                let foliage = &mesh[RenderLayer::Foliage];
                foliage.positions.as_chunks::<4>().0
            });
            assert_eq!(held.len(), wild.len());
            for (held, wild) in held.iter().zip(wild) {
                let [held, wild] = [held, wild].map(|quad| {
                    let [a, b, _, d] = quad.map(Vec3::from);
                    [b - a, d - a]
                });
                for (held, wild) in held.into_iter().zip(wild) {
                    let gap = held - wild * 0.6;
                    assert!(gap.length() < 1e-4, "{}: {gap}", def.code);
                }
            }
        }
        assert_eq!(counts[1], 7);
        assert!(counts[0] > 20, "{counts:?}");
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
            blocks[usize::from(id.0)] = Some(MeshBlock::new(def, |_, _| tile));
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
                assert_eq!(layer.light.capacity(), vertices, "{code}");
                assert_eq!(layer.indices.capacity(), indices, "{code}");
            }
            let surface = &model[def.art.render];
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
                "base:sand" => assert!(def.art.random_rotation),
                _ => {},
            }
        }
    }
}
