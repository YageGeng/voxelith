//! Boxes whose six pictures lie unfolded on one sheet, for travellers and animals alike.
use bevy::{math::U64Vec2, prelude::*};
use voxelith_core::Face;
use voxelith_mesh::{ChunkMeshData, PackedTint};

/// Where a sheet holds the pictures of one box, in model pixels.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SkinBox {
    /// The upper left corner of the unfolded box.
    pub(crate) origin: UVec2,
    /// The width, height and depth.
    pub(crate) size: UVec3,
}

impl SkinBox {
    /// Find the lower right corner of the unfolded box, whatever numbers a file has.
    pub(crate) fn end(self) -> U64Vec2 {
        let [w, h, d] = self.size.as_u64vec3().to_array();
        self.origin.as_u64vec2() + U64Vec2::new(2 * (w + d), d + h)
    }

    /// Unfold the box: up and down on top, the four sides in one row below.
    pub(crate) fn faces(self) -> [(Face, URect); 6] {
        let [w, h, d] = self.size.to_array();
        let rect = |u, v, width, height| {
            let min = self.origin + UVec2::new(u, v);
            URect {
                min,
                max: min + UVec2::new(width, height),
            }
        };
        [
            (Face::Up, rect(d, 0, w, d)),
            (Face::Down, rect(d + w, 0, w, d)),
            (Face::East, rect(0, d, d, h)),
            (Face::North, rect(d, d, w, h)),
            (Face::West, rect(d + w, d, d, h)),
            (Face::South, rect(2 * d + w, d, w, h)),
        ]
    }

    /// Add all faces around a center, on a sheet with sides of this many model pixels.
    pub(crate) fn append(
        self,
        data: &mut ChunkMeshData,
        (center, half): (Vec3, Vec3),
        sheet: f32,
        [sky, block]: [u8; 2],
    ) {
        for (face, rect) in self.faces() {
            // The top unfolds toward the back of the head. Side faces all read upright.
            let normal = face.normal().as_vec3();
            let up = match face {
                Face::Up => Vec3::Z,
                Face::Down => Vec3::NEG_Z,
                _ => Vec3::Y,
            };
            let right = up.cross(normal);
            let first = data.positions.len() as u32;
            for offset in [-right - up, right - up, right + up, -right + up] {
                data.positions
                    .push((center + (normal + offset) * half).to_array());
            }
            let [u, v] = (rect.min.as_vec2() / sheet).to_array();
            let [s, t] = (rect.max.as_vec2() / sheet).to_array();
            data.uvs.extend([[u, t], [s, t], [s, v], [u, v]]);
            data.colors.extend([PackedTint::WHITE; 4]);
            data.light
                .extend([[sky, block, face.shade_percent(), 0]; 4]);
            data.indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Check the corners of every picture against the body, seen from outside.
    #[test]
    fn pictures_read_upright_from_outside() {
        let skin = SkinBox {
            origin: UVec2::new(3, 5),
            size: UVec3::new(4, 6, 2),
        };
        let mut data = ChunkMeshData::default();
        skin.append(&mut data, (Vec3::ZERO, Vec3::ONE), 32., [0; 2]);
        // The upper left pixel of each picture, and the corner of the body it belongs to.
        for (i, (face, pixel, corner)) in [
            (Face::Up, [5., 5.], Vec3::new(1., 1., 1.)),
            (Face::Down, [9., 5.], Vec3::new(1., -1., -1.)),
            (Face::East, [3., 7.], Vec3::new(1., 1., 1.)),
            (Face::North, [5., 7.], Vec3::new(1., 1., -1.)),
            (Face::West, [9., 7.], Vec3::new(-1., 1., -1.)),
            (Face::South, [11., 7.], Vec3::new(-1., 1., 1.)),
        ]
        .into_iter()
        .enumerate()
        {
            let quad = i * 4..i * 4 + 4;
            let points: Vec<_> = data.positions[quad.clone()]
                .iter()
                .map(|&point| Vec3::from(point))
                .collect();
            let uvs = &data.uvs[quad];
            let normal = face.normal().as_vec3();
            assert!(points.iter().all(|p| p.dot(normal) > 0.9), "{face:?}");
            // Counterclockwise corners face the viewer.
            let turn = (points[1] - points[0]).cross(points[2] - points[0]);
            assert!(turn.dot(normal) > 0., "{face:?}");
            // The third axis of the texture grows down, so mirrored pictures turn the other way.
            let edge = |j: usize| Vec2::from(uvs[j]) - Vec2::from(uvs[0]);
            assert!(edge(1).perp_dot(edge(2)) < 0., "{face:?}");
            let first = uvs
                .iter()
                .position(|uv| Vec2::from(*uv) * 32. == Vec2::from(pixel))
                .unwrap();
            assert_eq!(points[first], corner, "{face:?}");
        }
    }
}
