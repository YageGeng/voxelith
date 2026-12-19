//! Build chunk-local vertex buffers independently of the rendering engine.

use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, ChunkPos, ChunkStorage, Face, LocalIndex,
};

/// Atlas bounds with the origin at the top left of the image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UvRect {
    pub min: [f32; 2],
    pub max: [f32; 2],
}

/// Read-only chunk snapshot and lookup tables indexed by runtime block ID.
#[derive(TypedBuilder)]
pub struct MeshInput<'a> {
    pub center: &'a ChunkStorage,
    /// Face order follows Face::ALL. Unloaded neighbors expose border faces.
    pub neighbors: [Option<&'a ChunkStorage>; 6],
    pub solid: &'a [bool],
    pub uvs: &'a [[UvRect; 6]],
}

/// Indexed triangles with independent vertices for each visible block face.
#[derive(Debug, TypedBuilder)]
#[builder(field_defaults(default))]
pub struct ChunkMeshData {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
}

impl MeshInput<'_> {
    /// Use the same registry for center cells and neighboring occluders.
    fn is_solid(&self, id: BlockId) -> bool {
        *self
            .solid
            .get(usize::from(id.0))
            .expect("unregistered block")
    }

    /// Emit the visible faces of solid blocks in the center chunk.
    ///
    /// The solidity table must cover every encountered ID, and the atlas
    /// must contain a row for each solid ID in the center chunk.
    pub fn build(&self) -> ChunkMeshData {
        let mut mesh = ChunkMeshData::builder().build();
        // Most layers above the terrain contain only air.
        if let ChunkStorage::Uniform(id) = self.center
            && !self.is_solid(*id)
        {
            return mesh;
        }

        // Treat the center as chunk zero so all emitted positions are local.
        let origin = ChunkPos(Default::default());
        for index in (0..CHUNK_SIZE.pow(3) as u16).map(LocalIndex) {
            let id = self.center.get(index);
            if !self.is_solid(id) {
                continue;
            }
            let tiles =
                self.uvs.get(usize::from(id.0)).expect("missing block UVs");
            let pos = origin.block(index);
            for ((face, neighbor), &tile) in
                Face::ALL.into_iter().zip(self.neighbors).zip(tiles)
            {
                let next = BlockPos(pos.0 + face.normal());
                // local() wraps a step past either edge to the opposite edge.
                let storage = if next.chunk() == origin {
                    Some(self.center)
                } else {
                    neighbor
                };
                if storage
                    .is_some_and(|chunk| self.is_solid(chunk.get(next.local())))
                {
                    continue;
                }
                // ponytail: Defer greedy merging until vertex count is a bottleneck.
                mesh.push_face(pos, face, tile);
            }
        }
        mesh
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
        self.normals.extend([normal.to_array(); 4]);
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

    /// Keep the test atlas and solid block setup consistent across mesh cases.
    struct Fixtures;

    impl Fixtures {
        /// Mesh a sparse chunk with one registered solid and distinct atlas tiles.
        fn mesh_blocks(
            cells: &[LocalIndex],
            neighbors: [Option<&ChunkStorage>; 6],
        ) -> ChunkMeshData {
            let mut center = ChunkStorage::Uniform(BlockId::AIR);
            for &cell in cells {
                center.set(cell, BlockId(1));
            }
            let tiles = Face::ALL.map(|face| {
                let u = f32::from(face as u8) / 8.0;
                UvRect {
                    min: [u, 0.25],
                    max: [u + 0.125, 0.5],
                }
            });
            MeshInput::builder()
                .center(&center)
                .neighbors(neighbors)
                .solid(&[false, true])
                .uvs(&[
                    [UvRect {
                        min: [0.0; 2],
                        max: [0.0; 2],
                    }; 6],
                    tiles,
                ])
                .build()
                .build()
        }
    }

    /// Each exposed face needs four local vertices and its own atlas tile.
    #[test]
    fn single_block_six_faces() {
        let mesh =
            Fixtures::mesh_blocks(&[LocalIndex::new(2, 3, 4)], [None; 6]);
        assert_eq!(mesh.face_count(), 6);
        assert_eq!(mesh.positions.len(), 24);
        assert_eq!(mesh.normals.len(), 24);
        assert_eq!(mesh.uvs.len(), 24);
        assert_eq!(mesh.colors.len(), 24);
        assert_eq!(mesh.indices.len(), 36);
        for (i, face) in Face::ALL.into_iter().enumerate() {
            let vertices = 4 * i..4 * i + 4;
            let normal = face.normal().as_vec3().to_array();
            assert_eq!(mesh.normals[vertices.clone()], [normal; 4]);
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
        assert!(!mesh.normals.contains(&[1.0, 0.0, 0.0]));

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
