//! Visible faces and their quads for the cells of one chunk.
use glam::{IVec3, Vec3};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, BlockShape, Face, RenderLayer, ShapeBox,
};

use crate::volume::{FaceLight, Volume};
use crate::{ChunkMeshes, MeshBlock, MeshInput, MeshPart, UvRect};

/// A single worker owns the padded samples and all layer outputs for one chunk.
#[derive(TypedBuilder)]
pub(super) struct ChunkMesher<'a> {
    pub(super) input: &'a MeshInput<'a>,
    pub(super) volume: Volume<'a>,
    /// Sides, in Face::ALL order, whose boundary faces no camera can see.
    unseen: [bool; 6],
    /// The only cell shows an item instead of a block in the world.
    #[builder(default)]
    pub(super) item: bool,
    #[builder(default)]
    pub(super) meshes: ChunkMeshes,
    pub(super) origin: BlockPos,
}

impl<'a> ChunkMesher<'a> {
    // Offset along the face normal just enough to avoid coplanar depth fights.
    const OVERLAY_OFFSET: f32 = 1. / 1024.;

    /// Cull full shared planes before computing lighting or projecting box faces.
    #[expect(
        clippy::indexing_slicing,
        reason = "center cells have one padded sample per axis"
    )]
    pub(super) fn cell(&mut self, index: usize, pos: BlockPos) {
        let id = self.volume.ids[index];
        // Mixed surface rows contain air gaps that need no material lookup.
        if id == BlockId::AIR {
            return;
        }
        let Some(block) = self.input.block(id) else {
            return;
        };
        // Plants have no boundary faces, fluid surface or texture rotation.
        if block.shape.is_plant() {
            self.plant(index, pos, id, block, None);
        } else if block.is_leaves() {
            self.leaves(index, pos, block);
        } else {
            self.solid(index, pos, id, block);
        }
    }

    /// Show the faces of a block that no neighbour covers.
    #[expect(
        clippy::indexing_slicing,
        reason = "center cells have one padded sample per axis"
    )]
    fn solid(
        &mut self,
        index: usize,
        pos: BlockPos,
        id: BlockId,
        block: &MeshBlock,
    ) {
        // Interior rock and water have the same ID on every side. Reject them
        // before computing rotations or looking up six identical materials.
        let fluid = block.layer == RenderLayer::Fluid;
        if block.is_dense() && self.volume.is_interior::<1>(index, fluid) {
            return;
        }
        let cell = MeshCell::builder()
            .index(index)
            .pos(pos)
            .block(block)
            .rotation(block.rotation(BlockPos(self.origin.0 + pos.0)))
            // A fluid above either side of a shared face keeps that surface at full height.
            .lowered(fluid && !self.is_fluid(index + Volume::PLANE))
            .sunk(self.volume.ids[index] != id)
            .build();
        for ((face, outside), unseen) in Face::ALL
            .into_iter()
            .zip(Volume::neighbors(index))
            .zip(self.unseen)
        {
            let next = BlockPos(pos.0 + face.normal());
            if unseen && next.chunk().0 != IVec3::ZERO {
                continue;
            }
            let other = self.volume.ids[outside];
            // Skip the second table lookup on buried sides of exposed cubes.
            if other == id
                && block.layer == RenderLayer::Opaque
                && block.shape.is_full()
            {
                continue;
            }
            let neighbor = self.input.block(other);
            let hidden = neighbor.is_some_and(|b| {
                !self.is_airy(outside, next)
                    && b.hides(&cell, face, other == id, || {
                        self.is_fluid(outside + Volume::PLANE)
                    })
            });
            if hidden && block.shape.is_full() {
                continue;
            }
            // The only visible boundary between two fluid cubes is a height step.
            let strip = !hidden
                && fluid
                && neighbor.is_some_and(|b| b.layer == RenderLayer::Fluid);
            // Skip per-part iteration and plane caching for the common single-box case.
            // The spawn benchmark benefits even with compact vertex lighting.
            if matches!(block.shape, BlockShape::Cube)
                && !cell.lowered
                && !strip
            {
                let light =
                    self.volume.lighting(cell.index, outside, face, true);
                let look = block.part(0);
                let rotation = cell.rotation + look.turns(face);
                let quad = Quad::new(cell.pos, face, None, light, rotation);
                self.emit(&cell, quad, face, None, look);
                continue;
            }
            self.face(&cell, face, outside, hidden, strip);
        }
        if !block.models.is_empty() {
            let light = self.volume.cell_light(index);
            self.cards(pos, block, Vec3::ZERO, |_| light);
        }
    }

    /// Look up the block in a cell of the padded volume.
    pub(super) fn block_at(&self, index: usize) -> Option<&'a MeshBlock> {
        let id = self.volume.ids.get(index)?;
        self.input.block(*id)
    }

    /// Test a cell of the padded volume for any liquid.
    pub(super) fn is_fluid(&self, index: usize) -> bool {
        self.block_at(index)
            .is_some_and(|block| block.layer == RenderLayer::Fluid)
    }

    /// Show what stands in snow and water, without a lookup for each visible cell.
    pub(super) fn finish(mut self) -> ChunkMeshes {
        for (&local, &id) in self.input.inner.into_iter().flatten() {
            let (x, y, z) = local.xyz();
            let pos = BlockPos(IVec3::new(x.into(), y.into(), z.into()));
            let index = Volume::index(pos.0.to_array());
            let (Some(block), Some(outer)) =
                (self.input.block(id), self.block_at(index))
            else {
                continue;
            };
            if block.shape.is_plant() {
                self.plant(index, pos, id, block, Some(outer));
            } else if outer.layer == RenderLayer::Fluid {
                self.solid(index, pos, id, block);
            }
        }
        self.meshes
    }

    /// Share at most two lighting samples across every box on this face.
    #[expect(
        clippy::indexing_slicing,
        reason = "the flag selects one of two planes"
    )]
    fn face(
        &mut self,
        cell: &MeshCell<'_>,
        face: Face,
        outside: usize,
        hidden: bool,
        strip: bool,
    ) {
        let block = cell.block;
        // Cubes expose the same canonical box list as partial shapes.
        let boxes = block.shape.boxes().iter().enumerate();
        let boxes = boxes.map(|(i, &part)| (part, block.part(i)));
        // A pattern knows its open sides, and shows them all in the same texture.
        let sides = block.shape.faces().iter().filter(|side| side.face == face);
        let sides = sides.map(|side| (side.bounds, MeshPart::default()));
        let mut lighting = [None; 2];
        for (part, look) in boxes.chain(sides) {
            let boundary = part.flush(face);
            // Full unions retain individual textures, but their internal planes are buried.
            if (hidden && boundary) || (!boundary && block.shape.is_full()) {
                continue;
            }
            let light =
                *lighting[usize::from(boundary)].get_or_insert_with(|| {
                    self.volume.lighting(cell.index, outside, face, boundary)
                });
            let part =
                (!matches!(block.shape, BlockShape::Cube)).then_some(part);
            let rotation = cell.rotation + look.turns(face);
            let mut quad = Quad::new(cell.pos, face, part, light, rotation);
            // Water keeps its frame UVs and original boundary light samples.
            if cell.lowered || strip {
                let surface = cell.pos.0.y as f32 + BlockShape::FLUID_SURFACE;
                for vertex in &mut quad.positions {
                    vertex[1] = if strip {
                        vertex[1].max(surface)
                    } else {
                        vertex[1].min(surface)
                    };
                }
            }
            // The sides and the lid would flicker with the faces of the water.
            if cell.sunk {
                quad.shift(face, -Self::OVERLAY_OFFSET);
            }
            self.emit(cell, quad, face, part, look);
        }
    }

    /// Share projection, lighting and diagonal choice between base and overlay.
    #[expect(
        clippy::indexing_slicing,
        reason = "Face discriminants address exactly six masks and tiles"
    )]
    #[inline]
    fn emit(
        &mut self,
        cell: &MeshCell<'_>,
        mut quad: Quad,
        face: Face,
        part: Option<ShapeBox>,
        look: MeshPart,
    ) {
        let block = cell.block;
        let index = face as usize;
        let part = part.map(|part| look.drawn(face, part));
        let project =
            |tile: UvRect| part.map_or(tile, |p| tile.projected(face, p));
        // A part overrides the source tile before the usual box projection.
        let (uv, frames) =
            look.tile.unwrap_or((block.uvs[index], block.frames[index]));
        // Thin cutout panels wrap their rim even when the sprite is static.
        let tile = match part {
            Some(p) if block.layer == RenderLayer::Cutout => uv.panel(face, p),
            _ => project(uv),
        };
        self.meshes[block.layer].push_face(
            &quad,
            tile,
            [frames.max(1).ilog2() as u8; 4],
            // Only tinted faces need a column lookup.
            block
                .tint
                .filter(|tint| tint.faces[index])
                .map(|tint| self.input.tint(tint, cell.pos)),
        );
        if let Some(overlay) = block.overlay.filter(|o| o.faces[index]) {
            quad.shift(face, Self::OVERLAY_OFFSET);
            // The block's colormap also drives overlays on untinted base faces.
            self.meshes[RenderLayer::Cutout].push_face(
                &quad,
                project(overlay.uv),
                [0; 4],
                block
                    .tint
                    .filter(|_| overlay.tint)
                    .map(|tint| self.input.tint(tint, cell.pos)),
            );
        }
    }
}

/// Reuse position-dependent attributes for every face of a visible cell.
#[derive(TypedBuilder)]
pub(super) struct MeshCell<'a> {
    index: usize,
    pos: BlockPos,
    pub(super) block: &'a MeshBlock,
    rotation: usize,
    pub(super) lowered: bool,
    /// Stands inside the water of its cell.
    sunk: bool,
}

/// The two material layers share these four ordered vertices.
pub(super) struct Quad {
    pub(super) positions: [[f32; 3]; 4],
    pub(super) light: FaceLight,
    pub(super) rotation: usize,
}

impl Quad {
    /// Move the face along its normal, outward or back into the block.
    fn shift(&mut self, face: Face, distance: f32) {
        let offset = (face.normal().as_vec3() * distance).to_array();
        for position in &mut self.positions {
            for (axis, delta) in position.iter_mut().zip(offset) {
                *axis += delta;
            }
        }
    }

    /// Preserve the original cube basis and scale it only for partial shapes.
    #[inline]
    pub(super) fn new(
        pos: BlockPos,
        face: Face,
        part: Option<ShapeBox>,
        light: FaceLight,
        rotation: usize,
    ) -> Self {
        let normal = face.normal().as_vec3();
        let mut center = pos.0.as_vec3() + 0.5 + normal * 0.5;
        // The top texture points north. Flip the bottom to keep both
        // horizontal faces aligned with the sides when unfolded.
        let vertical = match face {
            Face::Up => Face::North,
            Face::Down => Face::South,
            _ => Face::Up,
        };
        let mut up = vertical.normal().as_vec3() * 0.5;
        // Right cross up points outward, so both triangles wind CCW.
        let mut right = up.cross(normal);
        // Scale the oriented cube basis only for partial boxes. Both paths
        // retain the same vertex order, winding, shade and index emission.
        if let Some(part) = part {
            let bounds = part.to_aabb(pos);
            let size = (bounds.max - bounds.min).as_vec3();
            center = bounds.min.as_vec3() + (normal + 1.) * 0.5 * size;
            right *= size;
            up *= size;
        }
        Self {
            positions: [
                (center - right - up).to_array(),
                (center + right - up).to_array(),
                (center + right + up).to_array(),
                (center - right + up).to_array(),
            ],
            light,
            rotation: if matches!(face, Face::Up | Face::Down) {
                rotation
            } else {
                0
            },
        }
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::{ChunkMeshData, ColumnTints, MeshOverlay, PackedTint};
    use voxelith_core::{
        BlockTint, CELL_COUNT, COLUMN_CELLS, ChunkPos, ChunkStorage,
        ColormapId, Facing, LocalIndex, VoxelFace, VoxelLayer,
    };
    use voxelith_light::ChunkLight;

    /// Model chunks with solid, cutout, translucent and fluid blocks.
    struct Fixtures(ChunkStorage);

    impl Fixtures {
        const STONE: BlockId = BlockId(1);
        const CUTOUT: BlockId = BlockId(2);
        const WATER: BlockId = BlockId(3);
        const SALT: BlockId = BlockId(4);
        const GLASS: BlockId = BlockId(5);
        const GRASS: BlockId = BlockId(6);
        // Tests append this partial shape to the common table.
        const PARTIAL: BlockId = BlockId(7);
        const SLAB: ShapeBox = ShapeBox {
            min: [0; 3],
            max: [16, 8, 16],
        };

        /// Mesh a sparse row along X with optional neighbors at chunk edges.
        fn row(cells: &[(u8, BlockId)]) -> Self {
            let mut center = ChunkStorage::Uniform(BlockId::AIR);
            for &(x, id) in cells {
                center.set(LocalIndex::new(x, 7, 9), id);
            }
            Self(center)
        }

        /// Keep geometry tests focused on one opaque block type.
        fn mesh_blocks(
            cells: &[LocalIndex],
            neighbors: [Option<&ChunkStorage>; 6],
        ) -> ChunkMeshData {
            let mut center = ChunkStorage::Uniform(BlockId::AIR);
            for &cell in cells {
                center.set(cell, Self::STONE);
            }
            let [opaque, ..] = Self(center).build(neighbors).0;
            opaque
        }

        /// Keep distinct face tiles on every cube.
        fn blocks() -> [Option<MeshBlock>; 7] {
            let tiles = Face::ALL.map(|face| {
                let u = f32::from(face as u8) / 8.0;
                UvRect {
                    min: [u, 0.25],
                    max: [u + 0.125, 0.5],
                }
            });
            let block = |layer, tint| {
                Some(
                    MeshBlock::builder()
                        .layer(layer)
                        // The original coordinate scan exercises only cubes.
                        .shape(BlockShape::Cube)
                        // Separate AO from attenuation in the fixture registry.
                        .occluder(layer != RenderLayer::Fluid)
                        .light_opacity(if layer == RenderLayer::Opaque {
                            ChunkLight::MAX
                        } else {
                            1
                        })
                        .random_rotation(false)
                        .uvs(tiles)
                        .frames([0; 6])
                        .parts(Box::new([MeshPart::default()]))
                        .tint(tint)
                        .build(),
                )
            };
            let tint = Some(BlockTint {
                colormap: ColormapId(1),
                faces: [true; 6],
            });
            [
                None,
                block(RenderLayer::Opaque, None),
                block(RenderLayer::Cutout, tint),
                block(RenderLayer::Fluid, None),
                block(RenderLayer::Fluid, None),
                block(RenderLayer::Translucent, None),
                block(
                    RenderLayer::Opaque,
                    Some(BlockTint {
                        colormap: ColormapId(0),
                        faces: Face::ALL.map(|face| face == Face::Up),
                    }),
                ),
            ]
        }

        /// Exercise the real pack decoder, including per-part override validation.
        fn shape(boxes: serde_json::Value) -> BlockShape {
            let dir = tempfile::tempdir().expect("create pack root");
            let pack = dir.path().join("test");
            std::fs::create_dir_all(pack.join("blocks"))
                .expect("create blocks directory");
            std::fs::create_dir_all(pack.join("textures"))
                .expect("create textures directory");
            std::fs::write(pack.join("pack.json"), r#"{"id":"test"}"#)
                .expect("write pack metadata");
            std::fs::write(pack.join("textures/right.png"), [])
                .expect("write fixture texture");
            let block = serde_json::json!({"code":"part","solid":true,"textures":{"all":"right"},"shape":{"boxes":boxes}});
            std::fs::write(pack.join("blocks/part.json"), block.to_string())
                .expect("write shape fixture");
            let blocks = voxelith_core::Content::load(dir.path())
                .expect("load shape fixture")
                .blocks;
            blocks
                .def(blocks.id("test:part").expect("registered shape"))
                .expect("registered block")
                .shape
                .clone()
        }

        /// Give the additional ID stone's tiles so only its geometry changes.
        fn shaped(&self, parts: Vec<ShapeBox>) -> ChunkMeshData {
            self.shaped_lit(parts, &ChunkLight::Uniform(ChunkLight::MAX))
        }

        /// Set the shape and its lighting flags together, as the atlas does.
        fn shaped_lit(
            &self,
            parts: Vec<ShapeBox>,
            light: &ChunkLight,
        ) -> ChunkMeshData {
            let mut blocks = Vec::from(Self::blocks());
            let mut block = blocks[usize::from(Self::STONE.0)].clone().unwrap();
            // Decode through the pack boundary so coverage is cached like real blocks.
            let boxes: Vec<_> = parts
                .iter()
                .map(|part| [part.min, part.max].concat())
                .collect();
            block.shape = Self::shape(serde_json::json!(boxes));
            block.parts =
                vec![MeshPart::default(); block.shape.boxes().len()].into();
            block.occluder = block.shape.is_full();
            block.light_opacity = if block.shape.is_full() {
                ChunkLight::MAX
            } else {
                0
            };
            blocks.push(Some(block));
            let [opaque, ..] = self.lit(&blocks, light).0;
            opaque
        }

        /// Distinguish both maps and both axes to catch transposed cell lookups.
        fn tints() -> ColumnTints {
            ColumnTints {
                colors: vec![
                    (
                        ColormapId(0),
                        Box::new(
                            [PackedTint::from([0.25, 0.5, 0.125]);
                                COLUMN_CELLS],
                        ),
                    ),
                    (
                        ColormapId(1),
                        Box::new(std::array::from_fn(|i| {
                            [(i % 32) as f32 / 32., (i / 32) as f32 / 32., 0.5]
                                .into()
                        })),
                    ),
                ],
            }
        }

        /// Mesh the fixture using the same block table as the reference scan.
        fn build(&self, neighbors: [Option<&ChunkStorage>; 6]) -> ChunkMeshes {
            self.build_with_blocks(neighbors, &Self::blocks())
        }

        /// Allow framed glass on both sides of a seam without changing the reference scan.
        fn build_with_blocks(
            &self,
            neighbors: [Option<&ChunkStorage>; 6],
            blocks: &[Option<MeshBlock>],
        ) -> ChunkMeshes {
            // The geometry oracle uses the unlit fallback on all six seams. Loaded air exposes
            // a boundary face, unlike a missing chunk.
            let air = ChunkStorage::Uniform(BlockId::AIR);
            let mut chunks = [None; MeshInput::SLOTS];
            chunks[MeshInput::CENTER] = Some(&self.0);
            for (slot, chunk) in
                [22, 4, 10, 16, 14, 12].into_iter().zip(neighbors)
            {
                chunks[slot] = chunk.or(Some(&air));
            }
            MeshInput::builder()
                .chunks(chunks)
                .light([None; MeshInput::SLOTS])
                .blocks(blocks)
                .tints(&Self::tints())
                .build()
                .mesh_at(ChunkPos(Default::default()))
        }

        /// Isolate a lit center chunk between unlit air neighbours.
        fn lit(
            &self,
            blocks: &[Option<MeshBlock>],
            sky: &ChunkLight,
        ) -> ChunkMeshes {
            let air = ChunkStorage::Uniform(BlockId::AIR);
            let mut chunks = [Some(&air); MeshInput::SLOTS];
            let mut light = [None; MeshInput::SLOTS];
            chunks[MeshInput::CENTER] = Some(&self.0);
            light[MeshInput::CENTER] = Some(sky);
            MeshInput::builder()
                .chunks(chunks)
                .light(light)
                .blocks(blocks)
                .tints(&Self::tints())
                .build()
                .mesh_at(ChunkPos(IVec3::ZERO))
        }

        /// Give one corner a different value without exposing mutable production snapshots.
        fn contrast(level: u8, index: LocalIndex, value: u8) -> ChunkLight {
            let mut cells = Box::new([level; CELL_COUNT]);
            cells[usize::from(index.0)] = value;
            ChunkLight::Dense(cells)
        }

        /// Build the two touching walls with an optional diagonal blocker.
        fn corner(diagonal: bool) -> ChunkMeshData {
            let mut fixture = Self::row(&[(8, Self::STONE)]);
            fixture.0.set(LocalIndex::new(9, 8, 9), Self::STONE);
            fixture.0.set(LocalIndex::new(8, 8, 10), Self::STONE);
            if diagonal {
                fixture.0.set(LocalIndex::new(9, 8, 10), Self::STONE);
            }
            // A dark diagonal must be replaced even when the cell is air.
            let sky = Fixtures::contrast(
                ChunkLight::MAX,
                LocalIndex::new(9, 8, 10),
                0,
            );
            let [opaque, ..] = fixture.lit(&Self::blocks(), &sky).0;
            opaque
        }

        /// Retain the coordinate-based scan as an independent oracle for stride and seam handling.
        fn reference(
            &self,
            neighbors: [Option<&ChunkStorage>; 6],
        ) -> ChunkMeshes {
            let blocks = Self::blocks();
            let origin = ChunkPos(Default::default());
            let mut output = ChunkMeshes::default();
            for index in (0..CELL_COUNT as u16).map(LocalIndex) {
                let id = self.0.get(index);
                let Some(block) = &blocks[usize::from(id.0)] else {
                    continue;
                };
                let pos = origin.block(index);
                // Query the cell above independently of the padded-volume strides.
                let above = BlockPos(pos.0 + Face::Up.normal());
                let upper = if above.chunk() == origin {
                    Some(&self.0)
                } else {
                    neighbors[Face::Up as usize]
                };
                let lowered = block.layer == RenderLayer::Fluid
                    && !upper.is_some_and(|chunk| {
                        matches!(
                            chunk.get(above.local()),
                            Self::WATER | Self::SALT
                        )
                    });
                for (face, neighbor) in Face::ALL.into_iter().zip(neighbors) {
                    let next = BlockPos(pos.0 + face.normal());
                    let storage = if next.chunk() == origin {
                        Some(&self.0)
                    } else {
                        neighbor
                    };
                    let mut strip = false;
                    if let Some(chunk) = storage {
                        let other = chunk.get(next.local());
                        if (matches!(other, Self::STONE | Self::GRASS)
                            && !(lowered && face == Face::Up))
                            || (id == other
                                && block.layer == RenderLayer::Translucent)
                        {
                            continue;
                        }
                        if matches!(id, Self::WATER | Self::SALT)
                            && matches!(other, Self::WATER | Self::SALT)
                        {
                            if lowered || matches!(face, Face::Up | Face::Down)
                            {
                                continue;
                            }
                            // The reference supplies face neighbours only. A
                            // diagonal chunk above a side seam is always absent.
                            let higher = BlockPos(next.0 + Face::Up.normal());
                            let over = if higher.chunk() == next.chunk() {
                                Some(chunk)
                            } else if next.chunk() == origin {
                                neighbors[Face::Up as usize]
                            } else {
                                None
                            };
                            if over.is_some_and(|c| {
                                matches!(
                                    c.get(higher.local()),
                                    Self::WATER | Self::SALT
                                )
                            }) {
                                continue;
                            }
                            strip = true;
                        }
                    }
                    // Derive the expected mask and color independently of the table.
                    let (x, _, z) = index.xyz();
                    let tint = match id {
                        Self::CUTOUT => {
                            Some([f32::from(x) / 32., f32::from(z) / 32., 0.5])
                        },
                        Self::GRASS if face == Face::Up => {
                            Some([0.25, 0.5, 0.125])
                        },
                        _ => None,
                    };
                    output[block.layer].push_face(
                        // Geometry is independent of the new light attribute.
                        &Quad::new(
                            pos,
                            face,
                            // Use a fractional box as the independent vertex oracle.
                            if strip {
                                Some(ShapeBox {
                                    min: [0, 14, 0],
                                    max: [16; 3],
                                })
                            } else {
                                lowered.then_some(ShapeBox {
                                    min: [0; 3],
                                    max: [16, 14, 16],
                                })
                            },
                            FaceLight::uniform(face, ChunkLight::MAX.into()),
                            0,
                        ),
                        block.uvs[face as usize],
                        [0; 4],
                        tint.map(PackedTint::from),
                    );
                }
            }
            output
        }
    }

    /// Each vertex stores its tint separately from the directional shade.
    #[test]
    fn tinted_face_separates_shade() {
        let meshes = Fixtures::row(&[(8, Fixtures::CUTOUT)]).build([None; 6]);
        assert!(meshes.tinted());
        let color = PackedTint::from([0.25, 9. / 32., 0.5]);
        assert_eq!(meshes[RenderLayer::Cutout].colors, [color; 24]);
    }

    /// Untinted blocks stay white even with populated color grids.
    #[test]
    fn untinted_faces_unchanged() {
        let meshes = Fixtures::row(&[(8, Fixtures::STONE)]).build([None; 6]);
        assert!(!meshes.tinted());
        assert_eq!(meshes[RenderLayer::Opaque].colors, [PackedTint::WHITE; 24]);
    }

    /// Grass sides retain soil colors and a buried top cannot trigger remeshing.
    #[test]
    fn grass_only_up_face_tinted() {
        let mut fixture = Fixtures::row(&[(8, Fixtures::GRASS)]);
        let meshes = fixture.build([None; 6]);
        assert!(meshes.tinted());
        for (quad, face) in meshes[RenderLayer::Opaque]
            .colors
            .as_chunks::<4>()
            .0
            .iter()
            .zip(Face::ALL)
        {
            let color = if face == Face::Up {
                PackedTint::from([0.25, 0.5, 0.125])
            } else {
                PackedTint::WHITE
            };
            assert_eq!(*quad, [color; 4]);
        }
        fixture.0.set(LocalIndex::new(8, 8, 9), Fixtures::STONE);
        assert!(!fixture.build([None; 6]).tinted());
    }

    /// Check every emitted buffer and face order, including all six random neighbor planes.
    #[test]
    fn indexed_mesh_matches_coordinate_scan() {
        let mut seed = 20261218_u32;
        let mut random_chunk = |lake: bool| {
            // Fixed LCG sequence makes failures reproducible without an RNG dependency.
            let cells = std::array::from_fn(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let draw = seed >> 16;
                // A few gaps in the water open its surface at every depth.
                if lake && !draw.is_multiple_of(8) {
                    Fixtures::WATER
                } else {
                    BlockId((draw % 7) as u16)
                }
            });
            ChunkStorage::from_cells(&cells)
        };
        for (center, lake) in [
            (None, false),
            (None, false),
            (None, false),
            (None, true),
            (Some(Fixtures::STONE), false),
            (Some(Fixtures::WATER), false),
            (Some(Fixtures::WATER), true),
            (Some(Fixtures::CUTOUT), false),
        ] {
            let fixture = Fixtures(
                center
                    .map_or_else(|| random_chunk(lake), ChunkStorage::Uniform),
            );
            let chunks = Face::ALL.map(|_| random_chunk(lake));
            let neighbors = chunks.each_ref().map(Some);
            // Avoid formatting millions of vertex values on a single mismatched quad.
            assert!(
                fixture.build(neighbors) == fixture.reference(neighbors),
                "center: {center:?}, lake: {lake}"
            );
        }
    }

    /// Even a union covering a cell must produce the original six ordered quads.
    #[test]
    fn full_cube_output_unchanged() {
        let upper = ShapeBox {
            min: [0, 8, 0],
            max: [16; 3],
        };
        let mesh = Fixtures::row(&[(8, Fixtures::PARTIAL)])
            .shaped(vec![Fixtures::SLAB, upper]);
        let expected =
            Fixtures::row(&[(8, Fixtures::STONE)]).reference([None; 6]);
        assert_eq!(mesh, expected[RenderLayer::Opaque]);
        // Pin the original vertex order independently of the shared emitter.
        assert_eq!(
            mesh.positions[..4],
            [[8., 8., 10.], [9., 8., 10.], [9., 8., 9.], [8., 8., 9.],]
        );
        assert_eq!(mesh.light[..4], [[60, 0, 100, 0]; 4]);
        assert_eq!(mesh.colors, [PackedTint::WHITE; 24]);
    }

    /// Only vertical faces crop the tile, keeping the lower half upright.
    #[test]
    fn slab_emits_six_faces_with_half_uvs() {
        let mesh = Fixtures::row(&[(8, Fixtures::PARTIAL)])
            .shaped(vec![Fixtures::SLAB]);
        assert_eq!(mesh.face_count(), 6);
        for (i, face) in Face::ALL.into_iter().enumerate() {
            let u = i as f32 / 8.;
            let v = if matches!(face, Face::Up | Face::Down) {
                0.25
            } else {
                0.375
            };
            assert_eq!(
                mesh.uvs[4 * i..4 * i + 4],
                [[u, 0.5], [u + 0.125, 0.5], [u + 0.125, v], [u, v]]
            );
        }
        assert!(
            mesh.positions[..4]
                .iter()
                .all(|p| (p[1] - 7.5).abs() < f32::EPSILON)
        );
    }

    /// Each inset part keeps its own projection, including mirrored face axes.
    #[test]
    fn inset_boxes_project_each_vertex_inside_its_tile() {
        let parts = [
            ShapeBox {
                min: [1, 2, 3],
                max: [5, 6, 7],
            },
            ShapeBox {
                min: [6, 7, 8],
                max: [12, 13, 15],
            },
        ];
        let mesh =
            Fixtures::row(&[(8, Fixtures::PARTIAL)]).shaped(parts.to_vec());
        assert_eq!(mesh.face_count(), 12);
        for (i, (position, uv)) in
            mesh.positions.iter().zip(&mesh.uvs).enumerate()
        {
            let face = Face::ALL[i / 8];
            let part = parts[i / 4 % 2];
            let [x, y, z] = *position;
            let local = [x - 8., y - 7., z - 9.];
            for ((value, lo), hi) in
                local.into_iter().zip(part.min).zip(part.max)
            {
                assert!(
                    [f32::from(lo), f32::from(hi)].contains(&(value * 16.))
                );
            }
            // Recover UVs from the vertex's position in the original cell.
            let [x, y, z] = local;
            let [u, v] = match face {
                Face::Up => [x, z],
                Face::Down => [x, 1. - z],
                Face::North => [1. - x, 1. - y],
                Face::South => [x, 1. - y],
                Face::East => [1. - z, 1. - y],
                Face::West => [z, 1. - y],
            };
            assert_eq!(*uv, [(f32::from(face as u8) + u) / 8., 0.25 + v / 4.]);
        }
    }

    /// A gap above the slab exposes the underside of the next block.
    #[test]
    fn cube_above_slab_keeps_bottom_face() {
        let mut fixture = Fixtures::row(&[(8, Fixtures::PARTIAL)]);
        fixture.0.set(LocalIndex::new(8, 8, 9), Fixtures::STONE);
        let mesh = fixture.shaped(vec![Fixtures::SLAB]);
        assert!(mesh.positions.as_chunks::<4>().0.iter().any(|quad| {
            quad.iter().all(|p| (p[1] - 8.).abs() < f32::EPSILON)
        }));
    }

    /// The shared plane has one full-height quad belonging to the cube.
    #[test]
    fn slab_next_to_cube_culls_shared_side_only_on_cube() {
        let mesh =
            Fixtures::row(&[(8, Fixtures::PARTIAL), (9, Fixtures::STONE)])
                .shaped(vec![Fixtures::SLAB]);
        assert_eq!(mesh.face_count(), 11);
        let mut shared =
            mesh.positions.as_chunks::<4>().0.iter().filter(|quad| {
                quad.iter().all(|p| (p[0] - 9.).abs() < f32::EPSILON)
            });
        assert!(
            shared
                .next()
                .unwrap()
                .iter()
                .any(|p| (p[1] - 8.).abs() < f32::EPSILON)
        );
        assert!(shared.next().is_none());
    }

    /// The top of a thin layer is inside the cell, below the neighbor plane.
    #[test]
    fn snow_layer_top_face_not_culled_by_cube_above_gap() {
        let mut fixture = Fixtures::row(&[(8, Fixtures::PARTIAL)]);
        fixture.0.set(LocalIndex::new(8, 8, 9), Fixtures::STONE);
        let mesh = fixture.shaped(vec![ShapeBox {
            min: [0; 3],
            max: [16, 2, 16],
        }]);
        assert!(mesh.positions.as_chunks::<4>().0.iter().any(|quad| {
            quad.iter().all(|p| (p[1] - 7.125).abs() < f32::EPSILON)
        }));
    }

    /// A pot between full blocks shows both sides of its walls, and hides none of theirs.
    #[test]
    fn pattern_shows_every_open_side() {
        let square = |low: u8, high: u8| -> VoxelLayer {
            (low..high)
                .flat_map(|z| (low..high).map(move |x| (x, z)))
                .collect()
        };
        let wall = square(6, 10) - square(7, 9);
        let sides = VoxelLayer::faces(&[square(6, 10), wall, wall]);
        // Four walls with an inside, the floor from both sides, and the rim.
        assert_eq!(sides.len(), 4 + 4 + 2 + 4);
        let BlockShape::Boxes(extra) =
            Fixtures::shape(serde_json::json!([[7, 1, 7, 9, 2, 9]]))
        else {
            panic!("a box of soil");
        };
        let soil = UvRect {
            min: [0.5, 0.75],
            max: [0.75, 1.],
        };
        let mut blocks = Vec::from(Fixtures::blocks());
        let mut pot = blocks[usize::from(Fixtures::STONE.0)].clone().unwrap();
        pot.shape = BlockShape::Pattern {
            bounds: ShapeBox {
                min: [6, 0, 6],
                max: [10, 3, 10],
            },
            faces: sides.clone().into(),
            extra,
        };
        pot.parts = Box::new([Some((soil, 0)).into()]);
        pot.occluder = false;
        pot.light_opacity = 0;
        blocks.push(Some(pot));

        let pos = BlockPos(IVec3::new(8, 7, 9));
        let mut fixture = Fixtures::row(&[]);
        for face in Face::ALL {
            let around = BlockPos(pos.0 + face.normal());
            fixture.0.set(around.local(), Fixtures::STONE);
        }
        let light = ChunkLight::Uniform(ChunkLight::MAX);
        let empty = fixture.lit(&blocks, &light);
        fixture.0.set(pos.local(), Fixtures::PARTIAL);
        let meshes = fixture.lit(&blocks, &light);
        let mesh = &meshes[RenderLayer::Opaque];
        // Only the floor of the pot lies on a full block. The soil is a whole box.
        let added = mesh.face_count() - empty[RenderLayer::Opaque].face_count();
        assert_eq!(added, sides.len() - 1 + 6);
        let (quads, _) = mesh.positions.as_chunks::<4>();
        let (uvs, _) = mesh.uvs.as_chunks::<4>();
        for VoxelFace { face, bounds } in sides {
            let light = FaceLight::uniform(face, ChunkLight::MAX.into());
            let quad = Quad::new(pos, face, Some(bounds), light, 0);
            let shown: Vec<_> = quads
                .iter()
                .zip(uvs)
                .filter(|(positions, _)| **positions == quad.positions)
                .collect();
            let hidden = bounds.flush(face);
            assert_eq!(shown.len(), usize::from(!hidden), "{face:?}");
            // The side keeps its own tile although the soil has another one.
            let left = f32::from(face as u8) / 8.;
            assert!(shown.iter().all(|(_, uvs)| {
                uvs.iter().all(|[u, _]| (left..=left + 0.125).contains(u))
            }));
        }
        let filled = uvs.iter().flatten().filter(|[_, v]| *v > 0.75);
        assert_eq!(filled.count(), 6 * 4);
    }

    /// Partial cells retain even their shared sides throughout a uniform chunk.
    #[test]
    fn uniform_slabs_keep_interior_faces() {
        let mesh = Fixtures(ChunkStorage::Uniform(Fixtures::PARTIAL))
            .shaped(vec![Fixtures::SLAB]);
        assert_eq!(mesh.face_count(), CELL_COUNT * 6);
    }

    /// Four isolated blocks must each contribute only to their own layer.
    #[test]
    fn layers_partitioned() {
        let meshes = Fixtures::row(&[
            (0, Fixtures::STONE),
            (2, Fixtures::CUTOUT),
            (4, Fixtures::WATER),
            (6, Fixtures::GLASS),
        ])
        .build([None; 6]);
        for (mesh, x) in [
            (&meshes[RenderLayer::Opaque], 0.),
            (&meshes[RenderLayer::Cutout], 2.),
            (&meshes[RenderLayer::Fluid], 4.),
            (&meshes[RenderLayer::Translucent], 6.),
        ] {
            assert_eq!(mesh.face_count(), 6);
            assert!(
                mesh.positions.iter().all(|p| (x..=x + 1.).contains(&p[0]))
            );
        }
    }

    /// Side vertices meet the exposed top, but stacked cells meet at full height.
    #[test]
    fn water_top_lowered_without_fluid_above() {
        let mut fixture = Fixtures::row(&[(2, Fixtures::WATER)]);
        let meshes = fixture.build([None; 6]);
        let water = &meshes[RenderLayer::Fluid];
        assert_eq!(water.face_count(), 6);
        let top = 7. + 14. / 16.;
        let heights = |mesh: &ChunkMeshData| {
            mesh.positions
                .as_chunks::<4>()
                .0
                .iter()
                .map(|quad| quad.map(|p| p[1]))
                .collect::<Vec<_>>()
        };
        let faces = heights(water);
        assert_eq!(faces[0], [top; 4]);
        assert_eq!(&faces[2..], &[[7., 7., top, top]; 4]);

        fixture.0.set(LocalIndex::new(2, 8, 9), Fixtures::SALT);
        let stacked = fixture.build([None; 6]);
        let faces = heights(&stacked[RenderLayer::Fluid]);
        assert_eq!(faces.len(), 10);
        assert_eq!(&faces[1..5], &[[7., 7., 8., 8.]; 4]);
        assert!(!faces.contains(&[8.; 4]));
    }

    /// The higher water column alone must seal the exposed two-sixteenth step.
    #[test]
    fn full_fluid_beside_lowered_fluid_has_no_gap() {
        let mut fixture =
            Fixtures::row(&[(8, Fixtures::WATER), (9, Fixtures::SALT)]);
        fixture.0.set(LocalIndex::new(8, 8, 9), Fixtures::WATER);
        let meshes = fixture.build([None; 6]);
        let shared: Vec<_> = meshes[RenderLayer::Fluid]
            .positions
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|quad| {
                quad.iter()
                    .all(|p| (p[0] - 9.).abs() < f32::EPSILON && p[1] <= 8.)
            })
            .map(|quad| quad.map(|p| p[1]))
            .collect();
        assert_eq!(shared, [[7.875, 7.875, 8., 8.]]);
    }

    /// Matching fluid IDs hide both sides of their shared plane.
    #[test]
    fn water_water_internal_face_culled() {
        let meshes =
            Fixtures::row(&[(0, Fixtures::WATER), (1, Fixtures::WATER)])
                .build([None; 6]);
        assert_eq!(meshes[RenderLayer::Fluid].face_count(), 10);
    }

    /// Identical cutouts still need both faces behind the transparent pixels.
    #[test]
    fn cutouts_keep_faces_between_each_other() {
        let meshes =
            Fixtures::row(&[(0, Fixtures::CUTOUT), (1, Fixtures::CUTOUT)])
                .build([None; 6]);
        assert_eq!(meshes[RenderLayer::Cutout].face_count(), 12);
    }

    /// Only the opaque neighbor can hide the shared face.
    #[test]
    fn opaque_hides_cutout_face() {
        let meshes =
            Fixtures::row(&[(0, Fixtures::CUTOUT), (1, Fixtures::STONE)])
                .build([None; 6]);
        assert_eq!(meshes[RenderLayer::Cutout].face_count(), 5);
        assert_eq!(meshes[RenderLayer::Opaque].face_count(), 6);
    }

    /// A hidden pane must lose its cutout frame too, including across chunk boundaries.
    #[test]
    fn glass_frame_follows_hidden_faces() {
        let mut blocks = Fixtures::blocks().to_vec();
        let red = Fixtures::GLASS;
        let blue = BlockId(blocks.len().try_into().unwrap());
        let glass = blocks[usize::from(red.0)].as_mut().unwrap();
        glass.overlay = Some(MeshOverlay {
            faces: [true; 6],
            uv: glass.uvs[0],
            tint: false,
        });
        // Identical geometry with a different ID must retain both interface faces.
        let other = glass.clone();
        blocks.push(Some(other));
        let counts = |meshes: &ChunkMeshes| {
            [RenderLayer::Translucent, RenderLayer::Cutout]
                .map(|layer| meshes[layer].face_count())
        };
        for (neighbor, visible, opaque) in [
            (BlockId::AIR, 6, 0),
            (red, 10, 0),
            (blue, 12, 0),
            (Fixtures::STONE, 5, 6),
        ] {
            let row = Fixtures::row(&[(1, red), (2, neighbor)]);
            let meshes = row.build_with_blocks([None; 6], &blocks);
            assert_eq!(counts(&meshes), [visible; 2], "{neighbor:?}");
            assert_eq!(meshes[RenderLayer::Opaque].face_count(), opaque);
        }

        // An outer face might be dropped instead, so also inspect the seam on each side.
        let west = Fixtures::row(&[(31, red)]);
        let east = Fixtures::row(&[(0, red)]);
        for (center, face, adjacent) in
            [(&west, Face::East, &east), (&east, Face::West, &west)]
        {
            let mut neighbors = [None; 6];
            neighbors[face as usize] = Some(&adjacent.0);
            let meshes = center.build_with_blocks(neighbors, &blocks);
            assert_eq!(counts(&meshes), [5; 2], "{face:?}");
            for layer in [RenderLayer::Translucent, RenderLayer::Cutout] {
                // A hidden frame would sit just beyond the chunk, outside the pane.
                for quad in meshes[layer].positions.as_chunks::<4>().0 {
                    assert!(quad.iter().any(|p| p[0] > 0. && p[0] < 32.));
                }
            }
        }
    }

    /// Different glass IDs keep both faces even though they share one material.
    #[test]
    fn translucent_next_to_different_translucent_keeps_face() {
        let mut blocks = Fixtures::blocks().to_vec();
        // Allocate a second glass ID without changing the random scan's fixture range.
        blocks.push(blocks[usize::from(Fixtures::GLASS.0)].clone());
        let fixture =
            Fixtures::row(&[(0, Fixtures::GLASS), (1, Fixtures::PARTIAL)]);
        let meshes =
            fixture.lit(&blocks, &ChunkLight::Uniform(ChunkLight::MAX));
        assert_eq!(meshes[RenderLayer::Translucent].face_count(), 12);
    }

    /// The two blended materials keep both sides of a water/glass interface.
    #[test]
    fn translucent_next_to_fluid_keeps_face() {
        let meshes =
            Fixtures::row(&[(0, Fixtures::WATER), (1, Fixtures::GLASS)])
                .build([None; 6]);
        assert_eq!(meshes[RenderLayer::Translucent].face_count(), 6);
        assert_eq!(meshes[RenderLayer::Fluid].face_count(), 6);
    }

    /// Different fluid IDs must still hide both sides of their shared plane.
    #[test]
    fn different_fluids_share_no_internal_face() {
        let meshes =
            Fixtures::row(&[(0, Fixtures::WATER), (1, Fixtures::SALT)])
                .build([None; 6]);
        assert_eq!(meshes[RenderLayer::Fluid].face_count(), 10);
    }

    /// Different fluids must also cull shared faces across a chunk border.
    #[test]
    fn fluid_border_face_culled_by_different_neighbor_fluid() {
        let center = Fixtures::row(&[(31, Fixtures::WATER)]);
        let east = Fixtures::row(&[(0, Fixtures::SALT)]);
        let mut neighbors = [None; 6];
        neighbors[Face::East as usize] = Some(&east.0);
        let water = &center.build(neighbors)[RenderLayer::Fluid];
        assert_eq!(water.face_count(), 5);
        assert!(!water.positions.as_chunks::<4>().0.iter().any(|quad| {
            quad.iter().all(|p| (p[0] - 32.).abs() < f32::EPSILON)
        }));
    }

    /// Water at the opposite edge must hide exactly the east-facing quad.
    #[test]
    fn water_border_face_culled_by_neighbor_water() {
        let center = Fixtures::row(&[(31, Fixtures::WATER)]);
        let east = Fixtures::row(&[(0, Fixtures::WATER)]);
        assert_eq!(center.build([None; 6])[RenderLayer::Fluid].face_count(), 6);
        let mut neighbors = [None; 6];
        neighbors[Face::East as usize] = Some(&east.0);
        let water = &center.build(neighbors)[RenderLayer::Fluid];
        assert_eq!(water.face_count(), 5);
        assert!(!water.positions.as_chunks::<4>().0.iter().any(|quad| {
            quad.iter().all(|p| (p[0] - 32.).abs() < f32::EPSILON)
        }));
    }

    /// Each exposed face needs four local vertices and its own atlas tile.
    #[test]
    fn single_block_six_faces() {
        let mesh =
            Fixtures::mesh_blocks(&[LocalIndex::new(2, 3, 4)], [None; 6]);
        assert_eq!(mesh.face_count(), 6);
        assert_eq!(mesh.positions.len(), 24);
        assert_eq!(mesh.uvs.len(), 24);
        assert_eq!(mesh.colors.len(), 24);
        assert_eq!(mesh.indices.len(), 36);
        for (i, face) in Face::ALL.into_iter().enumerate() {
            let vertices = 4 * i..4 * i + 4;
            let normal = face.normal().as_vec3().to_array();
            let u = i as f32 / 8.0;
            for uv in [[u, 0.25], [u, 0.5], [u + 0.125, 0.25], [u + 0.125, 0.5]]
            {
                assert!(mesh.uvs[vertices.clone()].contains(&uv));
            }
            for &position in &mesh.positions[vertices] {
                for ((value, min), axis) in
                    position.into_iter().zip([2., 3., 4.]).zip(normal)
                {
                    assert!([min, min + 1.0].contains(&value));
                    if axis != 0.0 {
                        assert!(
                            (value - min - axis.max(0.0)).abs() < f32::EPSILON
                        );
                    }
                }
            }
        }
    }

    /// Both sides of the shared plane must disappear.
    #[test]
    fn adjacent_blocks_ten_faces() {
        let mesh = Fixtures::mesh_blocks(
            &[LocalIndex::new(2, 3, 4), LocalIndex::new(3, 3, 4)],
            [None; 6],
        );
        assert_eq!(mesh.face_count(), 10);
    }

    /// The opposite edge of a loaded chunk occludes only the matching cell.
    #[test]
    fn border_face_culled_by_neighbor() {
        let cells = [LocalIndex::new(31, 7, 9)];
        assert_eq!(Fixtures::mesh_blocks(&cells, [None; 6]).face_count(), 6);
        let mut east = ChunkStorage::Uniform(BlockId(1));
        let mut neighbors = [None; 6];
        neighbors[Face::East as usize] = Some(&east);
        let mesh = Fixtures::mesh_blocks(&cells, neighbors);
        assert_eq!(mesh.face_count(), 5);
        assert!(!mesh.positions.as_chunks::<4>().0.iter().any(|quad| {
            quad.iter().all(|p| (p[0] - 32.).abs() < f32::EPSILON)
        }));

        // Only the exact opposite cell should reveal the face again.
        east.set(LocalIndex::new(0, 7, 9), BlockId::AIR);
        let mut neighbors = [None; 6];
        neighbors[Face::East as usize] = Some(&east);
        assert_eq!(Fixtures::mesh_blocks(&cells, neighbors).face_count(), 6);
    }

    /// A chunk without neighbours omits its outward walls and floor but keeps inner faces.
    #[test]
    fn faces_toward_missing_chunks_are_skipped() {
        let tables = (Fixtures::blocks(), Fixtures::tints());
        let mesh = |cell: LocalIndex| {
            let mut center = ChunkStorage::Uniform(BlockId::AIR);
            center.set(cell, Fixtures::STONE);
            let mut chunks = [None; MeshInput::SLOTS];
            chunks[MeshInput::CENTER] = Some(&center);
            let input = MeshInput::builder()
                .chunks(chunks)
                .light([None; MeshInput::SLOTS])
                .blocks(&tables.0)
                .tints(&tables.1)
                .build();
            input.mesh_at(ChunkPos(IVec3::ZERO))[RenderLayer::Opaque]
                .face_count()
        };
        // Low corner: down, north and west. High corner: south and east, but never up.
        assert_eq!(mesh(LocalIndex::new(0, 0, 0)), 3);
        assert_eq!(mesh(LocalIndex::new(31, 31, 31)), 4);
        assert_eq!(mesh(LocalIndex::new(1, 1, 1)), 6);
    }

    /// Unlit chunks still supply directional shade and full skylight.
    #[test]
    fn shade_by_face() {
        let mesh = Fixtures::mesh_blocks(&[LocalIndex(0)], [None; 6]);
        assert_eq!(mesh.colors.len(), 24);
        for (i, shade) in [100, 50, 80, 80, 60, 60].into_iter().enumerate() {
            assert_eq!(mesh.light[4 * i..4 * i + 4], [[60, 0, shade, 0]; 4]);
        }
    }

    /// Back-face culling must retain both triangles when seen from outside.
    #[test]
    fn winding_faces_outward() {
        let mesh = Fixtures::mesh_blocks(&[LocalIndex(0)], [None; 6]);
        assert_eq!(mesh.indices.len(), 36);
        for (i, triangle) in mesh.indices.as_chunks::<3>().0.iter().enumerate()
        {
            let [a, b, c] =
                triangle.map(|index| mesh.positions[index as usize]);
            let [[x, y, z], [u, v, w]] =
                [b, c].map(|p| [p[0] - a[0], p[1] - a[1], p[2] - a[2]]);
            let cross = [y * w - z * v, z * u - x * w, x * v - y * u];
            assert_eq!(cross, Face::ALL[i / 2].normal().as_vec3().to_array());
        }
    }

    /// Three occupied samples leave only the face cell unobstructed.
    #[test]
    fn enclosed_corner_vertex_ao_is_0_4() {
        let mesh = Fixtures::corner(true);
        assert_eq!(mesh.positions[1], [9., 8., 10.]);
        assert_eq!(mesh.light[1], [60, 0, 40, 0]);
    }

    /// Light cannot leak diagonally through two touching side blockers.
    #[test]
    fn corner_excluded_when_both_sides_occlude() {
        let mesh = Fixtures::corner(false);
        assert_eq!(mesh.light[1], [60, 0, 40, 0]);
    }

    /// A diagonal neighbour contributes even when both edge chunks are absent.
    #[test]
    fn cross_chunk_corner_reads_diagonal_neighbour() {
        let mut center = ChunkStorage::Uniform(BlockId::AIR);
        center.set(LocalIndex::new(31, 7, 31), Fixtures::STONE);
        let mut diagonal = ChunkStorage::Uniform(BlockId::AIR);
        diagonal.set(LocalIndex::new(0, 8, 0), Fixtures::STONE);
        let mut chunks = [None; MeshInput::SLOTS];
        chunks[MeshInput::CENTER] = Some(&center);
        chunks[17] = Some(&diagonal);
        let mut light = [None; MeshInput::SLOTS];
        light[MeshInput::CENTER] = Some(&ChunkLight::Uniform(ChunkLight::MAX));
        let blocks = Fixtures::blocks();
        let tints = Fixtures::tints();
        let mut input = MeshInput::builder()
            .chunks(chunks)
            .light(light)
            .blocks(&blocks)
            .tints(&tints)
            .build();
        // A loaded but still unlit column must not contribute AO.
        assert_eq!(
            input.mesh_at(ChunkPos(Default::default()))[RenderLayer::Opaque]
                .light[1],
            [60, 0, 100, 0]
        );
        input.light[17] = Some(&ChunkLight::Uniform(0));
        assert_eq!(
            input.mesh_at(ChunkPos(Default::default()))[RenderLayer::Opaque]
                .light[1],
            [60, 0, 80, 0]
        );
        // A stale light snapshot cannot stand in for missing block data.
        input.chunks[17] = None;
        assert_eq!(
            input.mesh_at(ChunkPos(Default::default()))[RenderLayer::Opaque]
                .light[1],
            [60, 0, 100, 0]
        );
    }

    /// Glass must preserve both smooth light and ambient shading on the floor.
    #[test]
    fn glass_casts_no_ambient_occlusion() {
        use voxelith_core::{BlockRegistry, Content};

        let registry =
            Content::load(std::path::Path::new(BlockRegistry::BUNDLED_CONTENT))
                .unwrap()
                .blocks;
        let stone = registry.id("base:granite").unwrap();
        let glass = registry.id("base:glass").expect("clear glass");
        let leaves = registry.id("base:leaves-oak").unwrap();
        // Use the atlas constructor so the test covers the actual occlusion flags.
        let tile = UvRect {
            min: [0.; 2],
            max: [1.; 2],
        };
        let mut blocks = vec![None; registry.len()];
        for id in [stone, glass, leaves] {
            blocks[usize::from(id.0)] =
                Some(MeshBlock::new(registry.def(id).unwrap(), |_, _| tile));
        }
        // A different light sample in the wall also exposes unwanted substitution.
        let light =
            Fixtures::contrast(ChunkLight::MAX, LocalIndex::new(9, 8, 9), 0x7b);
        let floor = |wall| {
            let mut fixture = Fixtures::row(&[(8, stone)]);
            for z in 8..=10 {
                fixture.0.set(LocalIndex::new(9, 8, z), wall);
            }
            let [opaque, ..] = fixture.lit(&blocks, &light).0;
            // The floor is the lowest cell, and its top is the first quad.
            assert_eq!(opaque.positions[1], [9., 8., 10.]);
            *opaque.light.first_chunk::<4>().unwrap()
        };
        let open = floor(BlockId::AIR);
        // Full cutout cubes still occlude even though they transmit some light.
        assert!(floor(leaves)[1][2] < open[1][2]);
        assert!(floor(stone)[1][2] < open[1][2]);
        assert_eq!(floor(glass), open);
    }

    /// An opaque side lowers AO without pulling skylight toward zero.
    #[test]
    fn smooth_light_replaces_opaque_samples_with_face_cell() {
        let mut fixture = Fixtures::row(&[(8, Fixtures::STONE)]);
        let side = LocalIndex::new(9, 8, 9);
        fixture.0.set(side, Fixtures::STONE);
        let light = Fixtures::contrast(12, side, 0);
        let mut blocks = Fixtures::blocks();
        // Exercise opacity independently of solid geometry.
        for solid in [true, false] {
            blocks[1].as_mut().unwrap().occluder = solid;
            let mesh = fixture.lit(&blocks, &light);
            assert_eq!(
                mesh[RenderLayer::Opaque].light[1],
                [48, 0, if solid { 80 } else { 100 }, 0]
            );
        }
    }

    /// An inset top uses its own cell, regardless of light and stone above.
    #[test]
    fn slab_top_uses_own_cell_light() {
        let mut fixture = Fixtures::row(&[(8, Fixtures::PARTIAL)]);
        fixture.0.set(LocalIndex::new(9, 8, 9), Fixtures::STONE);
        let light =
            Fixtures::contrast(ChunkLight::MAX, LocalIndex::new(8, 7, 9), 6);
        let mesh = fixture.shaped_lit(vec![Fixtures::SLAB], &light);
        assert_eq!(mesh.light[..4], [[24, 0, 100, 0]; 4]);
    }

    /// Static panels also wrap the outermost sprite texels on their thin rims.
    #[test]
    fn static_cutout_panel_wraps_rim() {
        let fixture = Fixtures::row(&[(8, Fixtures::STONE)]);
        let mut blocks = Fixtures::blocks();
        let block = blocks[1].as_mut().unwrap();
        block.shape =
            Fixtures::shape(serde_json::json!([[2, 0, 7, 14, 12, 8]]));
        block.layer = RenderLayer::Cutout;
        let tile = block.uvs[Face::Up as usize];
        let meshes =
            fixture.lit(&blocks, &ChunkLight::Uniform(ChunkLight::MAX));
        let mesh = &meshes[RenderLayer::Cutout];
        assert_eq!(mesh.light[0][3], 0);
        assert_eq!(
            mesh.uvs[0],
            [tile.min[0], tile.min[1] + (tile.max[1] - tile.min[1]) / 16.]
        );
        assert_eq!(mesh.uvs[2], [tile.max[0], tile.min[1]]);
    }

    /// A full union still has separate textured halves and no visible internal seam.
    #[test]
    fn full_union_preserves_part_textures() {
        let fixture = Fixtures::row(&[(8, Fixtures::STONE)]);
        let mut blocks = Fixtures::blocks();
        let block = blocks[1].as_mut().unwrap();
        block.shape = Fixtures::shape(
            serde_json::json!([[0,0,0,8,16,16],{"box":[8,0,0,16,16,16],"texture":"right"}]),
        );
        assert!(block.shape.is_full());
        block.parts = Box::new([None.into(), Some((block.uvs[1], 8)).into()]);
        let meshes =
            fixture.lit(&blocks, &ChunkLight::Uniform(ChunkLight::MAX));
        let mesh = &meshes[RenderLayer::Opaque];
        assert_eq!(mesh.face_count(), 10);
        assert_eq!(mesh.light[0][3], 0);
        // Eight frames double three times.
        assert_eq!(mesh.light[4][3], 3);
        assert_eq!(mesh.positions[1][0], 8.5);
        assert_eq!(mesh.positions[4][0], 8.5);
    }

    /// A torch beside an opaque cell substitutes the face sample for both channels.
    #[test]
    fn block_light_smoothed_per_channel() {
        let mut fixture = Fixtures::row(&[(8, Fixtures::STONE)]);
        let side = LocalIndex::new(9, 8, 9);
        fixture.0.set(side, Fixtures::STONE);
        let mut cells = Box::new([0xc9; CELL_COUNT]);
        cells[usize::from(side.0)] = 0;
        cells[usize::from(LocalIndex::new(8, 8, 9).0)] = 0xd9;
        cells[usize::from(LocalIndex::new(8, 8, 10).0)] = 0xe9;
        let mesh = fixture.lit(&Fixtures::blocks(), &ChunkLight::Dense(cells));
        assert_eq!(
            mesh[RenderLayer::Opaque].light[1],
            [36, 13 + 13 + 14 + 12, 80, 0]
        );
    }

    /// Full packed light is valid even next to a missing neighbour.
    #[test]
    fn fallback_block_light_is_zero() {
        let mut fixture = Fixtures(ChunkStorage::Uniform(BlockId::AIR));
        fixture.0.set(LocalIndex::new(8, 31, 8), Fixtures::STONE);
        let mesh = fixture.lit(&Fixtures::blocks(), &ChunkLight::Uniform(0xff));
        let light = &mesh[RenderLayer::Opaque].light;
        assert_eq!(light[..4], [[60, 0, 100, 0]; 4]);
        assert_eq!(light[4..8], [[60, 60, 50, 0]; 4]);
    }

    /// Only block light distinguishes the diagonals in a dark room.
    #[test]
    fn diagonal_uses_max_channel() {
        let fixture = Fixtures::row(&[(8, Fixtures::STONE)]);
        let light = Fixtures::contrast(0xf0, LocalIndex::new(7, 8, 10), 0);
        let mesh = fixture.lit(&Fixtures::blocks(), &light);
        assert_eq!(mesh[RenderLayer::Opaque].light[0], [0, 45, 100, 0]);
        assert_eq!(mesh[RenderLayer::Opaque].indices[..6], [0, 1, 3, 1, 2, 3]);
    }

    /// Only vertex zero sees the dark diagonal sample, without any occluders.
    #[test]
    fn anisotropic_quad_flips_diagonal() {
        let fixture = Fixtures::row(&[(8, Fixtures::STONE)]);
        let light =
            Fixtures::contrast(ChunkLight::MAX, LocalIndex::new(7, 8, 10), 0);
        let meshes = fixture.lit(&Fixtures::blocks(), &light);
        let mesh = &meshes[RenderLayer::Opaque];
        assert_eq!(mesh.light[0], [45, 0, 100, 0]);
        assert_eq!(mesh.indices[..6], [0, 1, 3, 1, 2, 3]);
        assert_eq!(mesh.indices[6..12], [4, 5, 6, 4, 6, 7]);
    }

    /// A table built by hand may lack overrides, which must not lose the geometry.
    #[test]
    fn missing_parts_fall_back_to_face_textures() {
        let fixture = Fixtures::row(&[(8, Fixtures::STONE)]);
        let light = ChunkLight::Uniform(ChunkLight::MAX);
        let mut blocks = Fixtures::blocks();
        let slab = Fixtures::shape(serde_json::json!([[0, 0, 0, 16, 8, 16]]));
        for shape in [BlockShape::Cube, slab] {
            let mut block = blocks[1].take().unwrap();
            block.shape = shape;
            block.parts = Box::new([None.into()]);
            blocks[1] = Some(block.clone());
            let expected = fixture.lit(&blocks, &light);
            block.parts = Box::new([]);
            blocks[1] = Some(block);
            assert_eq!(fixture.lit(&blocks, &light), expected);
        }
    }

    /// Open sky leaves the tint white and puts display-space shade in the light attribute.
    #[test]
    fn shade_moves_from_color_to_uv1() {
        let meshes = Fixtures::row(&[(8, Fixtures::STONE)])
            .lit(&Fixtures::blocks(), &ChunkLight::Uniform(ChunkLight::MAX));
        let mesh = &meshes[RenderLayer::Opaque];
        assert_eq!(mesh.colors, [PackedTint::WHITE; 24]);
        for (i, shade) in [100, 50, 80, 80, 60, 60].into_iter().enumerate() {
            assert_eq!(mesh.light[i * 4..i * 4 + 4], [[60, 0, shade, 0]; 4]);
        }
    }

    /// Quarter turns permute the original four UVs while sides stay upright.
    #[test]
    fn random_rotation_is_deterministic_per_position() {
        let mut fixture = Fixtures::row(&[]);
        for i in 0..64 {
            fixture.0.set(
                LocalIndex::new(2 * (i % 8), 7, 2 * (i / 8)),
                Fixtures::STONE,
            );
        }
        let mut blocks = Fixtures::blocks();
        let plain = fixture.build([None; 6]);
        blocks[1].as_mut().unwrap().random_rotation = true;
        let rotated =
            fixture.lit(&blocks, &ChunkLight::Uniform(ChunkLight::MAX));
        assert_eq!(
            rotated,
            fixture.lit(&blocks, &ChunkLight::Uniform(ChunkLight::MAX))
        );
        let mut seen = [false; 4];
        for (a, b) in plain[RenderLayer::Opaque]
            .uvs
            .as_chunks::<24>()
            .0
            .iter()
            .zip(rotated[RenderLayer::Opaque].uvs.as_chunks::<24>().0)
        {
            let k = a[..4]
                .iter()
                .position(|uv| uv.map(f32::to_bits) == b[0].map(f32::to_bits))
                .unwrap();
            seen[k] = true;
            for j in [0, 4] {
                let mut expected = a[j..j + 4].to_vec();
                expected.rotate_left(k);
                assert_eq!(b[j..j + 4], expected);
            }
            assert_eq!(a[8..], b[8..]);
        }
        assert!(seen.into_iter().filter(|&used| used).count() >= 3);
    }

    /// A turned block shows on every face what it would show there without the turn.
    #[test]
    fn artwork_turns_with_its_block() {
        let boxes = serde_json::json!([[2, 0, 1, 13, 8, 6]]);
        let partial = Fixtures::shape(boxes);
        for shape in [BlockShape::Cube, partial] {
            // Name each corner by its place before the turn and by its texel.
            let corners = |facing: Facing| {
                let mut block = Fixtures::blocks()[1].clone().unwrap();
                block.uvs = facing.turned(&block.uvs);
                block.parts = Box::new([MeshPart { tile: None, facing }]);
                block.shape = match &shape {
                    BlockShape::Cube => BlockShape::Cube,
                    shape => {
                        let part = shape.boxes()[0].turned(facing);
                        let bounds = [part.min, part.max].concat();
                        Fixtures::shape(serde_json::json!([bounds]))
                    },
                };
                let mut fixture = Fixtures::row(&[]);
                let cell = LocalIndex::new(8, 8, 8);
                fixture.0.set(cell, Fixtures::STONE);
                let mut blocks = Fixtures::blocks();
                blocks[1] = Some(block);
                let light = ChunkLight::Uniform(ChunkLight::MAX);
                let meshes = fixture.lit(&blocks, &light);
                let data = &meshes[RenderLayer::Opaque];
                assert_eq!(data.face_count(), 6);
                let mut corners: Vec<_> = data
                    .positions
                    .iter()
                    .zip(&data.uvs)
                    .map(|(position, uv)| {
                        let local = Vec3::from_array(*position) - 8.;
                        let local = (0..facing.inverse() as u8)
                            .fold(local, |p, _| Vec3::new(1. - p.z, p.y, p.x));
                        let texel = local.to_array().map(|n| n * 16.);
                        [texel.as_slice(), &uv.map(|n| n * 1024.)]
                            .concat()
                            .into_iter()
                            .map(|n| n.round() as i32)
                            .collect::<Vec<_>>()
                    })
                    .collect();
                corners.sort_unstable();
                corners
            };
            let north = corners(Facing::North);
            for facing in Facing::ALL {
                assert_eq!(corners(facing), north, "{facing:?}");
            }
        }
    }

    /// Overlay tint bypasses the base mask and shares the base corner samples.
    #[test]
    fn grass_overlay_emits_tinted_cutout_quad() {
        let mut fixture =
            Fixtures::row(&[(8, Fixtures::GRASS), (9, Fixtures::STONE)]);
        fixture.0.set(LocalIndex::new(8, 8, 9), Fixtures::STONE);
        let mut blocks = Fixtures::blocks();
        let tile = UvRect {
            min: [0.75, 0.5],
            max: [1., 1.],
        };
        blocks[6].as_mut().unwrap().overlay = Some(MeshOverlay {
            faces: [false, false, true, true, true, true],
            uv: tile,
            tint: true,
        });
        let light = Fixtures::contrast(12, LocalIndex::new(9, 8, 8), 3);
        let meshes = fixture.lit(&blocks, &light);
        let base = &meshes[RenderLayer::Opaque];
        let overlay = &meshes[RenderLayer::Cutout];
        assert!(overlay.tinted && !base.tinted);
        assert_eq!(overlay.face_count(), 3);
        let color = Fixtures::tints().packed(ColormapId(0), 0);
        assert_eq!(overlay.colors, [color; 12]);
        assert_eq!(overlay.uvs[0], [0.75, 1.]);
        for (i, face) in [Face::North, Face::South, Face::West]
            .into_iter()
            .enumerate()
        {
            let offset = face.normal().as_vec3().to_array();
            for j in 4 * i..4 * i + 4 {
                let p = base.positions[j + 4];
                assert_eq!(
                    overlay.positions[j],
                    std::array::from_fn(|a| p[a] + offset[a] / 1024.)
                );
                assert_eq!(overlay.light[j], base.light[j + 4]);
            }
        }
    }
}
