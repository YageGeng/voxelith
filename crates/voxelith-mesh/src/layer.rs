//! One layer of voxels at the bottom of a cell, each in a color of its own.
use glam::IVec3;
use voxelith_core::{BlockPos, Face, VoxelLayer};

use crate::{
    ChunkMeshData, PackedTint, UvRect, mesher::Quad, volume::FaceLight,
};

impl ChunkMeshData {
    /// Show every voxel with the texels of its place, under one light level.
    ///
    /// The underside rests on the ground, so it stays out like the sides between voxels.
    pub fn of_layer(
        layer: &VoxelLayer,
        uvs: &[UvRect; 6],
        level: u8,
        tint: impl Fn(u8, u8) -> PackedTint,
    ) -> Self {
        let mut data = Self::default();
        for (x, z) in layer.voxels() {
            let part = VoxelLayer::part((x, z));
            for (face, uv) in Face::ALL.into_iter().zip(uvs) {
                let step = face.normal();
                // A step off the first row or column wraps to a voxel that never exists.
                let next = [(x, step.x), (z, step.z)]
                    .map(|(at, step)| at.wrapping_add_signed(step as i8));
                let hidden = match face {
                    Face::Up => false,
                    Face::Down => true,
                    _ => layer.has(next[0], next[1]),
                };
                if hidden {
                    continue;
                }
                let light = FaceLight::uniform(face, level.into());
                let quad = Quad::new(
                    BlockPos(IVec3::ZERO),
                    face,
                    Some(part),
                    light,
                    0,
                );
                data.push_face(
                    &quad,
                    uv.projected(face, part),
                    [0; 4],
                    Some(tint(x, z)),
                );
            }
        }
        data
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    use std::collections::HashMap;
    use voxelith_core::Pattern;

    const TILE: UvRect = UvRect {
        min: [0.25, 0.5],
        max: [0.5, 0.75],
    };

    impl ChunkMeshData {
        /// Collect the middle and the outward direction of every quad in sixteenths.
        fn faces(&self) -> Vec<(Vec3, IVec3)> {
            let (quads, []) = self.positions.as_chunks::<4>() else {
                panic!("incomplete quad");
            };
            quads
                .iter()
                .map(|quad| {
                    let [a, b, c, _] = quad.map(Vec3::from);
                    let normal = (b - a).cross(c - b).normalize();
                    ((a + c) * 8., normal.round().as_ivec3())
                })
                .collect()
        }
    }

    /// A whole plate shows its top and its rim only.
    #[test]
    fn whole_plate_has_no_inner_faces() {
        let data = ChunkMeshData::of_layer(
            &Pattern::WHOLE,
            &[TILE; 6],
            0x4f,
            |_, _| PackedTint::WHITE,
        );
        assert_eq!(data.face_count(), 100 + 4 * 10);
        let mut counts = HashMap::new();
        for (center, normal) in data.faces() {
            *counts.entry(normal).or_insert(0) += 1;
            // Every face lies on the hull of the plate.
            let [x, y, z] = center.to_array();
            match normal.to_array() {
                [0, 1, 0] => assert_eq!(y, 1.),
                [-1, 0, 0] => assert_eq!((x, y), (3., 0.5)),
                [1, 0, 0] => assert_eq!((x, y), (13., 0.5)),
                [0, 0, -1] => assert_eq!((z, y), (3., 0.5)),
                [0, 0, 1] => assert_eq!((z, y), (13., 0.5)),
                other => panic!("face towards {other:?}"),
            }
        }
        assert_eq!(counts[&IVec3::Y], 100);
        assert_eq!(counts.len(), 5);
        // Sky and block light fill both channels, and each side keeps its shade.
        let (quads, _) = data.light.as_chunks::<4>();
        for (quad, (_, normal)) in quads.iter().zip(data.faces()) {
            let shade = match normal.to_array() {
                [0, 1, 0] => 100,
                [0, 0, _] => 80,
                _ => 60,
            };
            assert_eq!(*quad, [[60, 16, shade, 0]; 4]);
        }
    }

    /// A gap opens the sides of its neighbours, also at the edge of the cell.
    #[test]
    fn gaps_show_the_voxels_around_them() {
        let tint = |_, _| PackedTint::WHITE;
        let faces = |layer: &VoxelLayer| {
            ChunkMeshData::of_layer(layer, &[TILE; 6], 15, tint).faces()
        };
        let holed: VoxelLayer =
            Pattern::WHOLE.voxels().filter(|&v| v != (7, 5)).collect();
        let open = faces(&holed);
        assert_eq!(open.len(), 99 + 4 * 10 + 4);
        for (center, normal) in [
            ([7., 0.5, 5.5], IVec3::X),
            ([8., 0.5, 5.5], IVec3::NEG_X),
            ([7.5, 0.5, 5.], IVec3::Z),
            ([7.5, 0.5, 6.], IVec3::NEG_Z),
        ] {
            assert!(open.contains(&(Vec3::from(center), normal)), "{normal}");
        }
        // A single voxel in either corner of the cell shows all five faces.
        for corner in [(0, 0), (15, 15)] {
            let single: VoxelLayer = [corner].into_iter().collect();
            assert_eq!(faces(&single).len(), 5);
        }
        assert!(faces(&VoxelLayer::default()).is_empty());
    }

    /// Each quad carries the color of its voxel and the texels below it.
    #[test]
    fn voxels_keep_their_own_color_and_texels() {
        let layer: VoxelLayer = [(3, 3), (4, 3), (12, 9)].into_iter().collect();
        let tint = |x: u8, z: u8| {
            PackedTint::from([f32::from(x) / 16., f32::from(z) / 16., 1.])
        };
        let mut uvs = [TILE; 6];
        uvs[Face::Up as usize] = UvRect {
            min: [0., 0.],
            max: [1., 1.],
        };
        let data = ChunkMeshData::of_layer(&layer, &uvs, 15, tint);
        for (i, (center, normal)) in data.faces().into_iter().enumerate() {
            // Step back from the face into the voxel that it belongs to.
            let inside = center - normal.as_vec3() * 0.5;
            let [x, _, z] = inside.as_u8vec3().to_array();
            assert!(layer.has(x, z));
            let range = i * 4..i * 4 + 4;
            assert_eq!(data.colors[range.clone()], [tint(x, z); 4]);
            let corners = &data.uvs[range];
            let low = corners
                .iter()
                .fold([f32::MAX; 2], |a, b| [a[0].min(b[0]), a[1].min(b[1])]);
            let high = corners
                .iter()
                .fold([f32::MIN; 2], |a, b| [a[0].max(b[0]), a[1].max(b[1])]);
            if normal == IVec3::Y {
                let edge = |at: u8| f32::from(at) / 16.;
                assert_eq!(low, [edge(x), edge(z)]);
                assert_eq!(high, [edge(x + 1), edge(z + 1)]);
            } else {
                // The sides show the lowest sixteenth of their texture.
                assert_eq!(high[1], 0.75);
                assert!((low[1] - (0.75 - 0.25 / 16.)).abs() < 1e-6);
            }
        }
    }
}
