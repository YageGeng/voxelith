//! Shapes of voxels that belong to no chunk, such as the work on a blank.
use glam::IVec3;
use voxelith_core::{BlockPos, Face, ShapeBox, VoxelFace, VoxelLayer};
use voxelith_light::PackedLight;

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
        level: PackedLight,
        tint: impl Fn(u8, u8) -> PackedTint,
    ) -> Self {
        let sides = layer.voxels().flat_map(|(x, z)| {
            let (tint, bounds) = (tint(x, z), ShapeBox::from([x, 0, z]));
            Face::ALL
                .into_iter()
                .filter(move |face| {
                    let step = face.normal();
                    // A step off the first row or column wraps to a voxel that never exists.
                    let next = [(x, step.x), (z, step.z)]
                        .map(|(at, step)| at.wrapping_add_signed(step as i8));
                    match face {
                        Face::Up => true,
                        Face::Down => false,
                        _ => !layer.has(next[0], next[1]),
                    }
                })
                .map(move |face| (VoxelFace { face, bounds }, tint))
        });
        Self::of_faces(sides, uvs, level)
    }

    /// Show rectangles in colors of their own, with the texels of their places.
    #[expect(
        clippy::indexing_slicing,
        reason = "Face discriminants address exactly six tiles"
    )]
    pub fn of_faces(
        sides: impl IntoIterator<Item = (VoxelFace, PackedTint)>,
        uvs: &[UvRect; 6],
        level: PackedLight,
    ) -> Self {
        let mut data = Self::default();
        for (VoxelFace { face, bounds }, tint) in sides {
            let light = FaceLight::uniform(face, level.0.into());
            let origin = BlockPos(IVec3::ZERO);
            let quad = Quad::new(origin, face, Some(bounds), light, 0);
            let uv = uvs[face as usize].projected(face, bounds);
            data.push_face(&quad, uv, [0; 4], Some(tint));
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
            PackedLight(0x4f),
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
            ChunkMeshData::of_layer(layer, &[TILE; 6], PackedLight(15), tint)
                .faces()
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

    /// A merged side spans the texels of all its voxels.
    #[test]
    fn rectangles_keep_their_place_and_color() {
        let sides = [
            (Face::Up, [2, 4, 6], [10, 5, 8]),
            (Face::Up, [0, 0, 15], [1, 1, 16]),
            (Face::East, [9, 0, 3], [10, 6, 7]),
        ];
        let tint = |i: usize| PackedTint::from([i as f32 / 4., 0.5, 1.]);
        let sides =
            sides.into_iter().enumerate().map(|(i, (face, min, max))| {
                let bounds = ShapeBox { min, max };
                (VoxelFace { face, bounds }, tint(i))
            });
        let whole = UvRect {
            min: [0.; 2],
            max: [1.; 2],
        };
        let data =
            ChunkMeshData::of_faces(sides, &[whole; 6], PackedLight(0xf3));
        assert_eq!(
            data.faces(),
            [
                (Vec3::new(6., 5., 7.), IVec3::Y),
                (Vec3::new(0.5, 1., 15.5), IVec3::Y),
                (Vec3::new(10., 3., 5.), IVec3::X),
            ]
        );
        for (i, colors) in data.colors.as_chunks::<4>().0.iter().enumerate() {
            assert_eq!(*colors, [tint(i); 4]);
        }
        let texels = |uvs: [[f32; 2]; 4]| uvs.map(|uv| uv.map(|at| at * 16.));
        let (uvs, _) = data.uvs.as_chunks::<4>();
        assert_eq!(texels(uvs[0]), [[2., 8.], [10., 8.], [10., 6.], [2., 6.]]);
        // Seen from the east, the image runs from south to north and down to the ground.
        assert_eq!(
            texels(uvs[2]),
            [[9., 16.], [13., 16.], [13., 10.], [9., 10.]]
        );
        assert!(data.light.iter().all(|light| light[..2] == [12, 60]));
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
        let data = ChunkMeshData::of_layer(&layer, &uvs, PackedLight(15), tint);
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
