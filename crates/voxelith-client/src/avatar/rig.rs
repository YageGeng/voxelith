//! A joint-local box and a cutout clothing shell share each part's mesh.
use std::path::Path;

use bevy::prelude::*;
use image::RgbaImage;
use voxelith_core::Face;
use voxelith_mesh::ChunkMeshData;
use voxelith_protocol::PlayerPose;

use super::Side;
use crate::skin_box::SkinBox;

/// The six rigid joints of the traveller.
#[derive(Component, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum AvatarPart {
    Head,
    Body,
    // Encode laterality once, including for legs that share the same stride sample.
    Arm(Side),
    Leg(Side),
}

impl AvatarPart {
    pub const ALL: [Self; 6] = [
        Self::Head,
        Self::Body,
        Self::Arm(Side::Right),
        Self::Arm(Side::Left),
        Self::Leg(Side::Right),
        Self::Leg(Side::Left),
    ];
    // Hand grips share the exact pixel scale of the shoulder-local mesh.
    pub(super) const UNIT: f32 = PlayerPose::HEIGHT as f32 / 32.;

    /// Locate the joint relative to the feet, with the right side on positive X.
    pub fn pivot(self) -> Vec3 {
        let pivot = match self {
            Self::Head | Self::Body => Vec3::new(0., 24., 0.),
            Self::Arm(side) => Vec3::new(side.sign() * 5., 22., 0.),
            Self::Leg(side) => Vec3::new(side.sign() * 2., 12., 0.),
        };
        pivot * Self::UNIT
    }

    /// Lean everything above the hips forward, while the head keeps its line of sight.
    pub(super) fn bend(self, crouch: f32, rotation: Quat) -> Transform {
        const LEAN: f32 = 25_f32.to_radians();
        let pivot = self.pivot();
        if matches!(self, Self::Leg(_)) || crouch <= 0. {
            return Transform::from_translation(pivot).with_rotation(rotation);
        }
        let hips = Vec3::Y * 12. * Self::UNIT;
        let lean = Quat::from_rotation_x(-LEAN * crouch);
        let turned = match self {
            Self::Body => lean * rotation,
            _ => rotation,
        };
        Transform::from_translation(hips + lean * (pivot - hips))
            .with_rotation(turned)
    }

    /// Measure the box in model pixels before either layer expands.
    fn size(self) -> UVec3 {
        match self {
            Self::Head => UVec3::splat(8),
            Self::Body => UVec3::new(8, 12, 4),
            _ => UVec3::new(4, 12, 4),
        }
    }

    /// Use the same outer dimensions for the mesh and close-camera visibility.
    pub(super) fn half_size(self, outer: bool) -> Vec3 {
        let padding = match (self, outer) {
            (_, false) => 0.,
            (Self::Head, true) => 0.5,
            _ => 0.25,
        };
        (self.size().as_vec3() * 0.5 + padding) * Self::UNIT
    }

    /// Unfold one layer in physical texels, of which the sheet has two per model pixel.
    fn faces(self, outer: bool) -> [(Face, URect); 6] {
        self.skin(outer).faces().map(|(face, rect)| {
            let [min, max] = [rect.min, rect.max].map(|corner| corner * 2);
            (face, URect { min, max })
        })
    }

    /// Find the pictures of one layer on the sheet.
    fn skin(self, outer: bool) -> SkinBox {
        let (base, clothes) = match self {
            Self::Head => ((0, 0), (32, 0)),
            Self::Body => ((16, 16), (16, 32)),
            Self::Arm(Side::Right) => ((40, 16), (40, 32)),
            Self::Arm(Side::Left) => ((32, 48), (48, 48)),
            Self::Leg(Side::Right) => ((0, 16), (0, 32)),
            Self::Leg(Side::Left) => ((16, 48), (0, 48)),
        };
        let (x, y) = if outer { clothes } else { base };
        SkinBox {
            origin: UVec2::new(x, y),
            size: self.size(),
        }
    }

    /// Reject invalid artwork at boot before a save is opened or a material is published.
    ///
    /// The base of a skin has to be opaque, but a garment leaves out what it does not cover.
    pub(super) fn load_sheet(
        path: &Path,
        garment: bool,
    ) -> Result<RgbaImage, String> {
        let pixels = image::open(path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .into_rgba8();
        if pixels.dimensions() != (128, 128) {
            return Err(format!("{}: expected a 128x128 skin", path.display()));
        }
        // Empty regions of the unfolded sheet do not belong to either layer.
        for outer in [false, true] {
            for (_, rect) in
                Self::ALL.into_iter().flat_map(|part| part.faces(outer))
            {
                for y in rect.min.y..rect.max.y {
                    for x in rect.min.x..rect.max.x {
                        let alpha = pixels.get_pixel(x, y).0[3];
                        if alpha != 255 && !((outer || garment) && alpha == 0) {
                            return Err(format!(
                                "{}: invalid skin alpha at ({x}, {y})",
                                path.display()
                            ));
                        }
                    }
                }
            }
        }
        Ok(pixels)
    }

    /// Build both layers around the same joint, preserving terrain face shade and light packing.
    pub(super) fn mesh(self, level: u8) -> ChunkMeshData {
        let center = match self {
            Self::Head => Vec3::Y * 4.,
            Self::Arm(side) => Vec3::new(side.sign(), -4., 0.),
            _ => Vec3::NEG_Y * 6.,
        } * Self::UNIT;
        let mut data = ChunkMeshData::default();
        // Body and item meshes use the same quarter-level vertex encoding.
        let [sky, block] = ChunkMeshData::light_channels(level);
        // Keep one rigid box and its clothing shell, independent of what the hand carries.
        for outer in [false, true] {
            let half = self.half_size(outer);
            // The sheet measures 64 model pixels.
            self.skin(outer).append(
                &mut data,
                (center, half),
                64.,
                [sky, block],
            );
        }
        data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Check every layer's actual vertices, winding and UV rectangle against the flattened skin.
    #[test]
    fn skin_faces_use_their_regions() {
        use AvatarPart::*;
        let mut count = 0;
        for (part, origins, w, h, d) in [
            (Head, [(0, 0), (32, 0)], 8, 8, 8),
            (Body, [(16, 16), (16, 32)], 8, 12, 4),
            (Arm(Side::Right), [(40, 16), (40, 32)], 4, 12, 4),
            (Arm(Side::Left), [(32, 48), (48, 48)], 4, 12, 4),
            (Leg(Side::Right), [(0, 16), (0, 32)], 4, 12, 4),
            (Leg(Side::Left), [(16, 48), (0, 48)], 4, 12, 4),
        ] {
            let mesh = part.mesh(0x7b);
            assert_eq!(mesh.indices.len(), 12 * 6);
            for ((x, y), layer) in
                origins.into_iter().zip(mesh.indices.as_chunks::<36>().0)
            {
                let mut seen = Vec::new();
                for quad in layer.as_chunks::<6>().0 {
                    let [a, b, c] = [0, 1, 2]
                        .map(|i| Vec3::from(mesh.positions[quad[i] as usize]));
                    let normal =
                        (b - a).cross(c - a).normalize().round().as_ivec3();
                    assert!(!seen.contains(&normal));
                    seen.push(normal);
                    let (u, v, width, height) = match normal.to_array() {
                        [0, 1, 0] => (x + d, y, w, d),
                        [0, -1, 0] => (x + d + w, y, w, d),
                        [1, 0, 0] => (x, y + d, d, h),
                        [0, 0, -1] => (x + d, y + d, w, h),
                        [-1, 0, 0] => (x + d + w, y + d, d, h),
                        [0, 0, 1] => (x + 2 * d + w, y + d, w, h),
                        _ => unreachable!(),
                    };
                    let uv = |i: usize| {
                        (Vec2::from(mesh.uvs[quad[i] as usize]) * 64.)
                            .to_array()
                    };
                    assert_eq!(uv(0), [u as f32, (v + height) as f32]);
                    assert_eq!(uv(2), [(u + width) as f32, v as f32]);
                    if normal.y == 0 {
                        assert!(c.y > a.y, "upright side texture");
                    }
                    assert_eq!(mesh.light[quad[0] as usize][..2], [44, 28]);
                    count += 1;
                }
            }
        }
        assert_eq!(count, 72);
    }

    /// The hand must end in one flat, unmarked face.
    #[test]
    fn block_hands_have_no_finger_details() {
        let root = Path::new(voxelith_core::BlockRegistry::BUNDLED_CONTENT);
        let skin = image::open(root.join("base/textures/entity/traveler.png"))
            .unwrap()
            .into_rgba8();
        for part in Side::ALL.map(AvatarPart::Arm) {
            let [_, (_, end), ..] = part.faces(false);
            let color = skin.get_pixel(end.min.x, end.min.y);
            for y in end.min.y..end.max.y {
                for x in end.min.x..end.max.x {
                    assert_eq!(skin.get_pixel(x, y), color);
                }
            }
        }
    }

    /// The inner figure spans the collision height; only the clothing layer protrudes.
    #[test]
    fn avatar_fits_the_player_bounds() {
        use AvatarPart::*;
        for (part, pivot, min, max) in [
            (Head, [0, 24, 0], [-4, 24, -4], [4, 32, 4]),
            (Body, [0, 24, 0], [-4, 12, -2], [4, 24, 2]),
            (Arm(Side::Right), [5, 22, 0], [4, 12, -2], [8, 24, 2]),
            (Arm(Side::Left), [-5, 22, 0], [-8, 12, -2], [-4, 24, 2]),
            (Leg(Side::Right), [2, 12, 0], [0, 0, -2], [4, 12, 2]),
            (Leg(Side::Left), [-2, 12, 0], [-4, 0, -2], [0, 12, 2]),
        ] {
            let unit = 1.8 / 32.;
            assert_eq!(part.pivot(), IVec3::from(pivot).as_vec3() * unit);
            let mesh = part.mesh(0);
            assert_eq!(mesh.positions.len(), 48);
            let extra = if part == Head { 0.5 } else { 0.25 };
            for (points, pad) in
                mesh.positions.as_chunks::<24>().0.iter().zip([0., extra])
            {
                let points =
                    points.iter().map(|&p| Vec3::from(p) + part.pivot());
                let low = points.clone().reduce(Vec3::min).unwrap();
                let high = points.reduce(Vec3::max).unwrap();
                assert!(low.abs_diff_eq(
                    (IVec3::from(min).as_vec3() - pad) * unit,
                    1e-6
                ));
                assert!(high.abs_diff_eq(
                    (IVec3::from(max).as_vec3() + pad) * unit,
                    1e-6
                ));
            }
        }
    }
}
