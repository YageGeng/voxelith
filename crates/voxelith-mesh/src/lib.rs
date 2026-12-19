//! Build chunk-local vertex buffers independently of the rendering engine.

use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, ChunkPos, ChunkStorage, Face, LocalIndex,
    RenderLayer,
};

/// Atlas bounds with the origin at the top left of the image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UvRect {
    pub min: [f32; 2],
    pub max: [f32; 2],
}

/// One negotiated ID resolves both visibility and all six atlas tiles.
#[derive(Clone, Copy, Debug)]
pub struct MeshBlock {
    pub layer: RenderLayer,
    pub fluid: bool,
    pub uvs: [UvRect; 6],
}

/// Read-only chunk snapshots and a shared table indexed by runtime block ID.
pub struct MeshInput<'a> {
    pub center: &'a ChunkStorage,
    /// Face order follows Face::ALL. Unloaded neighbors expose border faces.
    pub neighbors: [Option<&'a ChunkStorage>; 6],
    /// Air has no entry, so it neither emits nor occludes faces.
    pub blocks: &'a [Option<MeshBlock>],
}

/// Indexed triangles with independent vertices for each visible block face.
#[derive(Debug, PartialEq, TypedBuilder)]
#[builder(field_defaults(default))]
pub struct ChunkMeshData {
    pub positions: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
}

/// Independent buffers in RenderLayer::ALL order let the renderer skip empty layers.
#[derive(Debug, Default, PartialEq)]
pub struct ChunkMeshes(pub [ChunkMeshData; 3]);

impl Default for ChunkMeshData {
    /// Initialize each layer through the same builder as standalone mesh data.
    fn default() -> Self {
        Self::builder().build()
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

impl MeshInput<'_> {
    /// Resolve center and neighbor IDs through the same negotiated table.
    fn block(&self, id: BlockId) -> Option<&MeshBlock> {
        self.blocks
            .get(usize::from(id.0))
            .expect("unregistered block")
            .as_ref()
    }

    /// Partition visible faces without repeatedly decoding the center palette.
    #[expect(
        clippy::indexing_slicing,
        reason = "local strides stay in bounds after edge checks and Face::ALL covers the six neighbor and UV slots"
    )]
    pub fn build(&self) -> ChunkMeshes {
        let mut meshes = ChunkMeshes::default();
        // Uniform chunks need no expansion. Only cutouts can expose identical
        // interior faces, so all other uniform rows can skip straight to the rim.
        let (cells, uniform) = match self.center {
            ChunkStorage::Uniform(id) => {
                let Some(block) = self.block(*id) else {
                    return meshes;
                };
                (None, Some((*id, block)))
            },
            ChunkStorage::Paletted { .. } => {
                (Some(self.center.to_cells()), None)
            },
        };
        let shell = uniform.is_some_and(|(_, block)| {
            block.layer != RenderLayer::Cutout || block.fluid
        });
        let origin = ChunkPos(Default::default());
        const SIDE: usize = CHUNK_SIZE as usize;
        const PLANE: usize = SIDE * SIDE;
        const LAST: usize = SIDE - 1;
        for y in 0..SIDE {
            for z in 0..SIDE {
                let rim =
                    shell && (1..LAST).contains(&y) && (1..LAST).contains(&z);
                for x in (0..SIDE).step_by(if rim { LAST } else { 1 }) {
                    let i = y * PLANE + z * SIDE + x;
                    let (id, block) = if let Some(pair) = uniform {
                        pair
                    } else {
                        let id = cells.as_ref().expect("paletted center")[i];
                        let Some(block) = self.block(id) else {
                            continue;
                        };
                        (id, block)
                    };
                    let mesh = &mut meshes[block.layer];
                    let pos = origin.block(LocalIndex(i as u16));
                    // LocalIndex packs x, z, y in ascending stride order. Only
                    // boundary steps need a wrapped read from another palette.
                    let steps = [
                        (y == LAST, i + PLANE),
                        (y == 0, i.wrapping_sub(PLANE)),
                        (z == 0, i.wrapping_sub(SIDE)),
                        (z == LAST, i + SIDE),
                        (x == LAST, i + 1),
                        (x == 0, i.wrapping_sub(1)),
                    ];
                    for (face, (edge, next)) in Face::ALL.into_iter().zip(steps)
                    {
                        let other = if edge {
                            self.neighbors[face as usize].map(|chunk| {
                                chunk.get(
                                    BlockPos(pos.0 + face.normal()).local(),
                                )
                            })
                        } else if shell {
                            continue;
                        } else {
                            cells.as_ref().map(|cells| cells[next])
                        };
                        // Identical translucent IDs and all fluid pairs hide
                        // their shared plane. Cutouts alone keep both faces.
                        if let Some(other) = other
                            && let Some(adjacent) = self.block(other)
                            && (adjacent.layer == RenderLayer::Opaque
                                || (id == other
                                    && block.layer == RenderLayer::Translucent)
                                || (block.fluid && adjacent.fluid))
                        {
                            continue;
                        }
                        mesh.push_face(pos, face, block.uvs[face as usize]);
                    }
                }
            }
        }
        meshes
    }
}

impl ChunkMeshData {
    /// Count quads, each represented by two indexed triangles.
    pub fn face_count(&self) -> usize {
        self.indices.len() / 6
    }

    /// Append one outward-facing quad with upright texture coordinates.
    fn push_face(&mut self, pos: BlockPos, face: Face, tile: UvRect) {
        let normal = face.normal().as_vec3();
        let center = pos.0.as_vec3() + 0.5 + normal * 0.5;
        // The top texture points north. Flip the bottom to keep both
        // horizontal faces aligned with the sides when unfolded.
        let vertical = match face {
            Face::Up => Face::North,
            Face::Down => Face::South,
            _ => Face::Up,
        };
        let up = vertical.normal().as_vec3() * 0.5;
        // Right cross up points outward, so both triangles wind CCW.
        let right = up.cross(normal);
        let base = self.positions.len() as u32;
        self.positions.extend([
            (center - right - up).to_array(),
            (center + right - up).to_array(),
            (center + right + up).to_array(),
            (center - right + up).to_array(),
        ]);
        // Unlit materials need only the winding and baked shade, not vertex normals.
        let [u0, v0] = tile.min;
        let [u1, v1] = tile.max;
        self.uvs.extend([[u0, v1], [u1, v1], [u1, v0], [u0, v0]]);
        // Apply the face's directional shade uniformly without dimming alpha.
        let shade = face.shade();
        self.colors.extend([[shade, shade, shade, 1.0]; 4]);
        self.indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use voxelith_core::CELL_COUNT;

    /// Model a chunk with opaque stone, leaves and two distinct water IDs.
    struct Fixtures(ChunkStorage);

    impl Fixtures {
        const STONE: BlockId = BlockId(1);
        const LEAVES: BlockId = BlockId(2);
        const WATER: BlockId = BlockId(3);
        const SALT: BlockId = BlockId(4);
        const GLASS: BlockId = BlockId(5);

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
            let [opaque, _, _] = Self(center).build(neighbors).0;
            opaque
        }

        /// Use distinct face tiles for all registered block types.
        fn blocks() -> [Option<MeshBlock>; 6] {
            let tiles = Face::ALL.map(|face| {
                let u = f32::from(face as u8) / 8.0;
                UvRect {
                    min: [u, 0.25],
                    max: [u + 0.125, 0.5],
                }
            });
            let block = |layer, fluid| {
                Some(MeshBlock {
                    layer,
                    fluid,
                    uvs: tiles,
                })
            };
            [
                None,
                block(RenderLayer::Opaque, false),
                block(RenderLayer::Cutout, false),
                block(RenderLayer::Translucent, true),
                block(RenderLayer::Translucent, true),
                block(RenderLayer::Translucent, false),
            ]
        }

        /// Mesh the fixture using the same block table as the reference scan.
        fn build(&self, neighbors: [Option<&ChunkStorage>; 6]) -> ChunkMeshes {
            MeshInput {
                center: &self.0,
                neighbors,
                blocks: &Self::blocks(),
            }
            .build()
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
                for (face, neighbor) in Face::ALL.into_iter().zip(neighbors) {
                    let next = BlockPos(pos.0 + face.normal());
                    let storage = if next.chunk() == origin {
                        Some(&self.0)
                    } else {
                        neighbor
                    };
                    if let Some(chunk) = storage {
                        let other = chunk.get(next.local());
                        if other == Self::STONE
                            || (id == other
                                && block.layer == RenderLayer::Translucent)
                            || (matches!(id, Self::WATER | Self::SALT)
                                && matches!(other, Self::WATER | Self::SALT))
                        {
                            continue;
                        }
                    }
                    output[block.layer].push_face(
                        pos,
                        face,
                        block.uvs[face as usize],
                    );
                }
            }
            output
        }
    }

    /// Check every emitted buffer and face order, including all six random neighbor planes.
    #[test]
    fn indexed_mesh_matches_coordinate_scan() {
        let mut seed = 20261218_u32;
        let mut random_chunk = || {
            // Fixed LCG sequence makes failures reproducible without an RNG dependency.
            let cells = std::array::from_fn(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                BlockId(((seed >> 16) % 6) as u16)
            });
            ChunkStorage::from_cells(&cells)
        };
        for center in [
            None,
            None,
            None,
            Some(Fixtures::STONE),
            Some(Fixtures::WATER),
            Some(Fixtures::LEAVES),
        ] {
            let fixture = Fixtures(
                center
                    .map(ChunkStorage::Uniform)
                    .unwrap_or_else(&mut random_chunk),
            );
            let chunks = Face::ALL.map(|_| random_chunk());
            let neighbors = chunks.each_ref().map(Some);
            // Avoid formatting millions of vertex values on a single mismatched quad.
            assert!(
                fixture.build(neighbors) == fixture.reference(neighbors),
                "center: {center:?}"
            );
        }
    }

    /// Three isolated blocks must each contribute only to their own layer.
    #[test]
    fn layers_partitioned() {
        let meshes = Fixtures::row(&[
            (0, Fixtures::STONE),
            (2, Fixtures::LEAVES),
            (4, Fixtures::WATER),
        ])
        .build([None; 6]);
        for (mesh, x) in [
            (&meshes[RenderLayer::Opaque], 0.),
            (&meshes[RenderLayer::Cutout], 2.),
            (&meshes[RenderLayer::Translucent], 4.),
        ] {
            assert_eq!(mesh.face_count(), 6);
            assert!(
                mesh.positions.iter().all(|p| (x..=x + 1.).contains(&p[0]))
            );
        }
    }

    /// Matching translucent IDs hide both sides of their shared plane.
    #[test]
    fn water_water_internal_face_culled() {
        let meshes =
            Fixtures::row(&[(0, Fixtures::WATER), (1, Fixtures::WATER)])
                .build([None; 6]);
        assert_eq!(meshes[RenderLayer::Translucent].face_count(), 10);
    }

    /// Identical cutouts still need both faces behind the transparent pixels.
    #[test]
    fn leaves_keep_faces_between_each_other() {
        let meshes =
            Fixtures::row(&[(0, Fixtures::LEAVES), (1, Fixtures::LEAVES)])
                .build([None; 6]);
        assert_eq!(meshes[RenderLayer::Cutout].face_count(), 12);
    }

    /// Only the opaque neighbor can hide the shared face.
    #[test]
    fn opaque_hides_cutout_face() {
        let meshes =
            Fixtures::row(&[(0, Fixtures::LEAVES), (1, Fixtures::STONE)])
                .build([None; 6]);
        assert_eq!(meshes[RenderLayer::Cutout].face_count(), 5);
        assert_eq!(meshes[RenderLayer::Opaque].face_count(), 6);
    }

    /// Sharing a render layer does not cull faces between non-fluid blocks.
    #[test]
    fn translucent_next_to_different_translucent_keeps_face() {
        let meshes =
            Fixtures::row(&[(0, Fixtures::WATER), (1, Fixtures::GLASS)])
                .build([None; 6]);
        assert_eq!(meshes[RenderLayer::Translucent].face_count(), 12);
    }

    /// Different fluid IDs must still hide both sides of their shared plane.
    #[test]
    fn different_fluids_share_no_internal_face() {
        let meshes =
            Fixtures::row(&[(0, Fixtures::WATER), (1, Fixtures::SALT)])
                .build([None; 6]);
        assert_eq!(meshes[RenderLayer::Translucent].face_count(), 10);
    }

    /// Different fluids must also cull shared faces across a chunk border.
    #[test]
    fn fluid_border_face_culled_by_different_neighbor_fluid() {
        let center = Fixtures::row(&[(31, Fixtures::WATER)]);
        let east = Fixtures::row(&[(0, Fixtures::SALT)]);
        let mut neighbors = [None; 6];
        neighbors[Face::East as usize] = Some(&east.0);
        let water = &center.build(neighbors)[RenderLayer::Translucent];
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
        assert_eq!(
            center.build([None; 6])[RenderLayer::Translucent].face_count(),
            6
        );
        let mut neighbors = [None; 6];
        neighbors[Face::East as usize] = Some(&east.0);
        let water = &center.build(neighbors)[RenderLayer::Translucent];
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

    /// Directional shading modulates RGB without changing opacity.
    #[test]
    fn shade_by_face() {
        let mesh = Fixtures::mesh_blocks(&[LocalIndex(0)], [None; 6]);
        assert_eq!(mesh.colors.len(), 24);
        for (i, shade) in [1.0, 0.5, 0.8, 0.8, 0.7, 0.7].into_iter().enumerate()
        {
            assert_eq!(
                mesh.colors[4 * i..4 * i + 4],
                [[shade, shade, shade, 1.0]; 4]
            );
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
}
