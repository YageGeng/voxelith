//! Tiled weather-dependent geometry independent of Bevy.

use glam::{DVec2, IVec2, Vec2};
use typed_builder::TypedBuilder;
use voxelith_core::smoothstep;

/// Row-major density, with one texel per horizontal cloud cell.
pub struct CloudDensity(pub Box<[u8; CloudDensity::CELLS]>);

impl CloudDensity {
    // Wrapping, texture addressing and drift must agree on a single tile size.
    pub const SIDE: u32 = 256;
    const CELLS: usize = (Self::SIDE * Self::SIDE) as usize;
}

/// Square, world-aligned weather samples, including a border for interpolation.
#[derive(TypedBuilder)]
pub struct RainGrid {
    pub origin: IVec2,
    pub step: i32,
    pub size: u32,
    pub values: Vec<f32>,
}

impl RainGrid {
    /// Anchor to multiples of 48 so moving the camera does not resample the field.
    pub fn sample(center: Vec2, mut sample: impl FnMut(IVec2) -> f32) -> Self {
        const STEP: i32 = 48;
        // Cover the expanded patch, half a grid step of rounding and the culling halo.
        const HALF: i32 = ((CloudMesher::EXTENT + 2. * CloudMesher::CELL)
            / STEP as f32
            + 0.5)
            .ceil() as i32;
        const SIZE: u32 = (2 * HALF + 1) as u32;
        let origin = ((center / STEP as f32).round().as_ivec2() - HALF) * STEP;
        let mut grid = Self::builder()
            .origin(origin)
            .step(STEP)
            .size(SIZE)
            .values(vec![0.; (SIZE * SIZE) as usize])
            .build();
        grid.update(|p, _| sample(p));
        grid
    }

    /// Convert a captured grid of annual means into instantaneous rain in place.
    pub fn update(&mut self, mut sample: impl FnMut(IVec2, f32) -> f32) {
        let size = self.size as usize;
        for (i, value) in self.values.iter_mut().enumerate() {
            let cell = IVec2::new((i % size) as i32, (i / size) as i32);
            *value = sample(self.origin + cell * self.step, *value);
        }
    }

    /// Interpolate four surrounding nodes, extending the nearest edge outside the grid.
    #[expect(
        clippy::indexing_slicing,
        reason = "both indices clamp to the square grid"
    )]
    pub fn at(&self, x: f32, z: f32) -> f32 {
        let last = self.size - 1;
        let p = ((Vec2::new(x, z) - self.origin.as_vec2()) / self.step as f32)
            .clamp(Vec2::ZERO, Vec2::splat(last as f32));
        let lo = p.as_uvec2();
        let hi = (lo + 1).min(glam::UVec2::splat(last));
        let t = p - lo.as_vec2();
        let row = |y| {
            let base = y * self.size;
            let a = self.values[(base + lo.x) as usize];
            let b = self.values[(base + hi.x) as usize];
            a + (b - a) * t.x
        };
        let a = row(lo.y);
        a + (row(hi.y) - a) * t.y
    }
}

/// Only directional shade is baked. The shader evaluates the moving fade.
#[derive(Debug, Default, PartialEq)]
pub struct CloudMeshData {
    pub positions: Vec<[f32; 3]>,
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
}

impl CloudMeshData {
    /// Append an outward-facing quad, sharing corners across its two triangles.
    fn face(&mut self, corners: [(Vec2, f32); 4], shade: f32) {
        let base = self.positions.len() as u32;
        // Grow each buffer once per quad instead of checking every vertex.
        self.positions.extend(corners.map(|(p, y)| [p.x, y, p.y]));
        self.colors.extend([[shade, shade, shade, 1.]; 4]);
        self.indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
    }
}

/// Build one patch from a periodic density field and stationary local weather.
#[derive(TypedBuilder)]
pub struct CloudMesher<'a> {
    pub density: &'a CloudDensity,
    pub rain: &'a RainGrid,
    pub center: Vec2,
    pub drift: Vec2,
}

impl CloudMesher<'_> {
    pub const CELL: f32 = 12.;
    pub const THICKNESS: f32 = 4.;
    pub const RADIUS: f32 = 512.;
    pub const FADE: f32 = 128.;
    // The patch can drift half a fade width before the next build.
    pub const MARGIN: f32 = Self::FADE * 0.5;
    const EXTENT: f32 = Self::RADIUS + Self::MARGIN;
    pub const PERIOD: f32 = Self::CELL * CloudDensity::SIDE as f32;
    // The way of a cloud for every block that the gusts drift, which makes about
    // 1.5 blocks per second.
    const PACE: f64 = 0.2;
    // Thresholds are measured in rain intensity.
    const DRY: f32 = 0.05;
    const OVERCAST: f32 = 0.6;

    /// Follow the wind, wrapped in double precision before narrowing it for rendering.
    pub fn offset(travelled: DVec2) -> Vec2 {
        let period = f64::from(Self::PERIOD);
        let wrapped = (travelled * Self::PACE).rem_euclid(DVec2::splat(period));
        wrapped.as_vec2() % Self::PERIOD
    }

    /// Reduce the density cutoff smoothly until even zero-density cells fill.
    pub fn threshold(rain: f32) -> f32 {
        0.5 * (1.
            - smoothstep((rain - Self::DRY) / (Self::OVERCAST - Self::DRY)))
    }

    /// Use the lower corner of the advected cell containing the eye as mesh origin.
    pub fn origin(&self) -> Vec2 {
        let phase = self.drift.rem_euclid(Vec2::splat(Self::CELL));
        ((self.center - phase) / Self::CELL).floor() * Self::CELL + phase
    }

    /// Cache occupancy once, then emit the two caps and only exposed vertical sides.
    #[expect(
        clippy::indexing_slicing,
        reason = "wrapped texels and a one-cell occupancy halo bound every index"
    )]
    pub fn mesh(&self) -> CloudMeshData {
        const HALF: i32 =
            (CloudMesher::EXTENT / CloudMesher::CELL).ceil() as i32 + 1;
        const SIDE: usize = (2 * HALF + 1) as usize;
        let origin = self.origin();
        let eye = self.center - origin;
        let tile = ((origin
            - self.drift.rem_euclid(Vec2::splat(Self::PERIOD)))
            / Self::CELL)
            .round()
            .as_ivec2();
        let mut filled = [[false; SIDE]; SIDE];
        for (z, row) in filled.iter_mut().enumerate() {
            for (x, solid) in row.iter_mut().enumerate() {
                let cell = IVec2::new(x as i32, z as i32) - HALF;
                let uv = (tile + cell)
                    .rem_euclid(IVec2::splat(CloudDensity::SIDE as i32))
                    .as_uvec2();
                let density =
                    self.density.0[(uv.y * CloudDensity::SIDE + uv.x) as usize];
                let mid = origin + (cell.as_vec2() + 0.5) * Self::CELL;
                *solid = f32::from(density) / 255.
                    >= Self::threshold(self.rain.at(mid.x, mid.y));
            }
        }
        let mut mesh = CloudMeshData::default();
        for z in 1..SIDE - 1 {
            for x in 1..SIDE - 1 {
                if !filled[z][x] {
                    continue;
                }
                let a = (IVec2::new(x as i32, z as i32) - HALF).as_vec2()
                    * Self::CELL;
                let b = a + Vec2::X * Self::CELL;
                let c = a + Self::CELL;
                let d = a + Vec2::Y * Self::CELL;
                // Include entire cells that intersect the extra ring; clipping would expose cracks.
                if eye.clamp(a, c).distance_squared(eye)
                    >= Self::EXTENT * Self::EXTENT
                {
                    continue;
                }
                let h = Self::THICKNESS;
                mesh.face([(a, 0.), (b, 0.), (c, 0.), (d, 0.)], 0.7);
                mesh.face([(a, h), (d, h), (c, h), (b, h)], 1.);
                for (p, q, neighbor, shade) in [
                    (a, b, filled[z - 1][x], 0.8),
                    (b, c, filled[z][x + 1], 0.9),
                    (c, d, filled[z + 1][x], 0.8),
                    (d, a, filled[z][x - 1], 0.9),
                ] {
                    if !neighbor {
                        mesh.face([(p, 0.), (p, h), (q, h), (q, 0.)], shade);
                    }
                }
            }
        }
        mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scene {
        density: CloudDensity,
        rain: RainGrid,
    }

    impl Scene {
        /// Supply a dry grid so only explicitly set pixels produce geometry.
        fn dry() -> Self {
            Self {
                density: CloudDensity(Box::new([0; CloudDensity::CELLS])),
                rain: RainGrid::sample(Vec2::ZERO, |_| 0.),
            }
        }

        /// Rebuild the same patch while moving its density field.
        fn mesh(&self, drift: Vec2) -> CloudMeshData {
            CloudMesher::builder()
                .density(&self.density)
                .rain(&self.rain)
                .center(Vec2::ZERO)
                .drift(drift)
                .build()
                .mesh()
        }
    }

    /// Rain only adds coverage and saturates at the overcast threshold.
    #[test]
    fn cloud_threshold_follows_rain() {
        for (r, t) in
            [(0., 0.5), (0.05, 0.5), (0.325, 0.25), (0.6, 0.), (1., 0.)]
        {
            assert!((CloudMesher::threshold(r) - t).abs() < 1e-6);
        }
        let samples =
            (0..=100).map(|i| CloudMesher::threshold(i as f32 / 100.));
        assert!(samples.rev().is_sorted());
    }

    /// Check outward winding, directional shades and shared face removal.
    #[test]
    fn cloud_faces_culled_between_cells() {
        let mut scene = Scene::dry();
        scene.density.0[0] = 255;
        let mesh = scene.mesh(Vec2::ZERO);
        assert_eq!(mesh.positions.len(), 24);
        assert_eq!(mesh.indices.len(), 36);
        for (quad, colors) in mesh
            .positions
            .as_chunks::<4>()
            .0
            .iter()
            .zip(mesh.colors.as_chunks::<4>().0)
        {
            let [a, b, c, _] = quad.map(glam::Vec3::from);
            let normal = (b - a).cross(c - a).normalize();
            assert!(normal.dot(a - glam::Vec3::new(6., 2., 6.)) > 0.);
            let shade = if normal.y > 0. {
                1.
            } else if normal.y < 0. {
                0.7
            } else if normal.x.abs() > 0. {
                0.9
            } else {
                0.8
            };
            assert!(colors.iter().all(|color| {
                glam::Vec4::from(*color)
                    .abs_diff_eq(glam::Vec4::new(shade, shade, shade, 1.), 1e-6)
            }));
        }
        scene.density.0[1] = 255;
        let pair = scene.mesh(Vec2::ZERO);
        assert_eq!(pair.positions.len(), 40);
        assert!(
            !pair
                .positions
                .as_chunks::<4>()
                .0
                .iter()
                .any(|q| q.iter().all(|p| (p[0] - 12.).abs() < 1e-6))
        );
    }

    /// A fifth of the wind's way, without losing the parts of a cell or the seam of a tile.
    #[test]
    fn cloud_offset_follows_the_wind() {
        for (travelled, expected) in [
            (DVec2::ZERO, Vec2::ZERO),
            (DVec2::new(2.5, 60.), Vec2::new(0.5, 12.)),
            (DVec2::new(15_360., -5.), Vec2::new(0., 3071.)),
            (DVec2::new(1.536e11 + 1., 0.), Vec2::new(0.2, 0.)),
        ] {
            let offset = CloudMesher::offset(travelled);
            assert!(offset.abs_diff_eq(expected, 1e-3), "{offset}");
        }
    }

    /// Track adjacent pixels across both the texture seam and a drift wrap.
    #[test]
    fn cloud_wrap_is_seamless() {
        let mut scene = Scene::dry();
        scene.density.0[255] = 255;
        scene.density.0[0] = 255;
        for axis in [Vec2::X, Vec2::Y] {
            let mesh = |drift: f32| scene.mesh(axis * drift);
            let d = 3066.5;
            let before = mesh(d);
            assert_eq!(before.positions.len(), 40);
            assert_eq!(before, mesh(d + 3072.));
            let after = mesh(d + 12.);
            assert_eq!(after, mesh((d + 12.) % 3072.));
            assert_eq!(before.indices, after.indices);
            assert_eq!(before.colors, after.colors);
            let pairs = before.positions.into_iter().zip(after.positions);
            for ([x, y, z], p) in pairs {
                assert_eq!([x + 12. * axis.x, y, z + 12. * axis.y], p);
            }
        }
    }

    /// Cover the entire motion margin with unfaded cells for the live shader.
    #[test]
    fn cloud_fade_at_range() {
        let mut scene = Scene::dry();
        scene.rain.values.fill(1.);
        let mesh = scene.mesh(Vec2::ZERO);
        assert!(mesh.positions.len() <= 60_000);
        assert!(mesh.colors.iter().all(|c| (c[3] - 1.).abs() < f32::EPSILON));
        assert!(
            mesh.positions
                .iter()
                .any(|[x, _, _]| *x >= CloudMesher::EXTENT)
        );
        for [x, _, z] in mesh.positions {
            assert!(
                x.hypot(z)
                    <= CloudMesher::EXTENT + CloudMesher::CELL * 2_f32.sqrt()
            );
        }
    }

    /// Exercise asymmetric fractions, a negative origin and the final sample.
    #[test]
    fn rain_grid_bilinear() {
        let grid = RainGrid::builder()
            .origin(IVec2::splat(-48))
            .step(48)
            .size(2)
            .values(vec![0., 0.5, 0.25, 1.])
            .build();
        for (x, z, value) in [
            (-48., -48., 0.),
            (0., 0., 1.),
            (-24., -24., 0.4375),
            (-36., -24., 0.28125),
        ] {
            assert!((grid.at(x, z) - value).abs() < 1e-6);
        }
    }
}
