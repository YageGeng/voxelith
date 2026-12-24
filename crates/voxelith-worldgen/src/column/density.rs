use glam::IVec2;
use voxelith_core::{CHUNK_SIZE, WORLD_HEIGHT};

use super::{ColumnPass, ColumnTerrain, layers::Outcrop};
use crate::{
    Landform, climate::CellClimate, region::BlendedLandform, seed::Field3,
};

/// How a landform sinks and flattens on its way out to sea.
#[derive(Clone, Copy)]
pub(super) struct Sinking {
    depth: f32,
    squeeze: f32,
}

impl Sinking {
    /// Blocks of depth by the distance from the coast: the beach, the shelf with
    /// its slowly falling floor, and the drop to the deep sea.
    const DEPTH: [(f32, f32); 4] =
        [(0., 0.), (0.45, 11.), (0.85, 19.), (1.2, 62.)];
    /// The ground of the plains. Whatever stands higher loses height at sea.
    const PLAIN: f32 = 166.;
    /// Only one part in `1 + squeeze` of that height remains, at last a quarter.
    const SQUEEZE: [(f32, f32); 2] = [(0., 0.), (0.6, 3.)];

    /// Follow both curves, less the blocks by which rocks rise above the floor.
    pub(super) fn new(offshore: f32, rise: f32) -> Self {
        let at =
            |curve: &[_]| BlendedLandform::interpolate(curve, offshore, &mut 0);
        Self {
            depth: at(&Self::DEPTH) - rise,
            squeeze: at(&Self::SQUEEZE),
        }
    }

    /// Find which height of the landform shows at a height in the world.
    fn landform(self, y: f32) -> f32 {
        let y = y + self.depth;
        y + self.squeeze * (y - Self::PLAIN).max(0.)
    }

    /// Find where a height of the landform shows in the world.
    fn world(self, height: f32) -> f32 {
        let relief = (height - Self::PLAIN).max(0.);
        height.min(Self::PLAIN) + relief / (1. + self.squeeze) - self.depth
    }
}

/// Keep exact climate and one borrowed or blended curve until the column is built.
#[derive(typed_builder::TypedBuilder)]
pub(super) struct Profile<'a> {
    pub climate: CellClimate,
    pub form: BlendedLandform<'a>,
    pub outcrop: Outcrop,
    sinking: Sinking,
    pub floor: usize,
    pub limit: usize,
}

impl<'a> Profile<'a> {
    /// Displace the last active key before rounding up to an exclusive block limit.
    #[expect(
        clippy::cast_sign_loss,
        reason = "the displaced height is clamped to the world"
    )]
    pub(super) fn new(
        climate: CellClimate,
        form: BlendedLandform<'a>,
        outcrop: Outcrop,
    ) -> Self {
        let sinking = Sinking::new(climate.offshore, outcrop.rise);
        let world = |key: f32| {
            let height = sinking.world(key * WORLD_HEIGHT as f32);
            height.clamp(0., WORLD_HEIGHT as f32)
        };
        // Round down to leave fractional transitions in the sampled interval.
        let floor = world(form.floor()) as usize;
        let ceiling = form.ceiling();
        let mut limit = world(ceiling).ceil() as usize;
        // Match key evaluation if the inverse conversion rounded onto an integer.
        if limit < ColumnTerrain::HEIGHT
            && sinking.landform(limit as f32) / (WORLD_HEIGHT as f32) < ceiling
        {
            limit += 1;
        }
        Self::builder()
            .climate(climate)
            .form(form)
            .outcrop(outcrop)
            .sinking(sinking)
            .floor(floor)
            .limit(limit)
            .build()
    }
}

/// Include the positive X, Z and Y faces so neighbours share boundary samples.
pub(super) struct Lattice([[f32; Self::LEVELS]; Self::SIDE * Self::SIDE]);

impl Landform {
    // Retain the Nyquist octave and exclude all wavelengths below two samples.
    pub(crate) const OCTAVES: usize = (BlendedLandform::BASE_WAVELENGTH
        / (2 * Lattice::STEP))
        .ilog2() as usize
        + 1;
}

impl Lattice {
    const STEP: usize = 4;
    const RISE: usize = 8;
    const SIDE: usize = CHUNK_SIZE as usize / Self::STEP + 1;
    const LEVELS: usize = ColumnTerrain::HEIGHT / Self::RISE + 1;
}

impl ColumnPass<'_> {
    /// Reuse in-column blends and sample only the active vertical range.
    pub(super) fn lattice(&self, profiles: &[Profile<'_>]) -> Lattice {
        let rules = self.world.rules();
        // Include the lower face of the first partially solid span.
        let first =
            profiles.iter().map(|p| p.floor).min().unwrap_or(0) / Lattice::RISE;
        let limit = profiles.iter().map(|p| p.limit).max().unwrap_or(0);
        let levels = limit.div_ceil(Lattice::RISE) + 1;
        Lattice(std::array::from_fn(|i| {
            let x = (i % Lattice::SIDE) * Lattice::STEP;
            let z = (i / Lattice::SIDE) * Lattice::STEP;
            let p = self.origin + IVec2::new(x as i32, z as i32);
            let edge;
            let form = if x == CHUNK_SIZE as usize || z == CHUNK_SIZE as usize {
                edge = self.region.landform(&rules.landforms, p);
                &edge
            } else {
                &profiles
                    .get(z * CHUNK_SIZE as usize + x)
                    .expect("interior vertex")
                    .form
            };
            let mut samples = [0.; Lattice::LEVELS];
            for (j, n) in
                samples.iter_mut().take(levels).enumerate().skip(first)
            {
                *n = form.density(
                    &rules.density,
                    p.x,
                    (j * Lattice::RISE) as i32,
                    p.y,
                );
            }
            samples
        }))
    }
}

impl Lattice {
    /// Interpolate only normalized noise. The sinking and K stay local.
    #[expect(
        clippy::indexing_slicing,
        reason = "the final lattice face supplies each last cell's far corner"
    )]
    pub(super) fn solids(
        &self,
        x: usize,
        z: usize,
        profile: &Profile<'_>,
    ) -> [bool; ColumnTerrain::HEIGHT] {
        // ponytail: If lattice artifacts become visible, sample per block with
        // Vintage Story's upper and lower bound early exits.
        let i = z / Self::STEP * Self::SIDE + x / Self::STEP;
        let tx = (x % Self::STEP) as f32 / Self::STEP as f32;
        let tz = (z % Self::STEP) as f32 / Self::STEP as f32;
        let horizontal = |j: usize| {
            let row =
                |k: usize| self.0[k][j] * (1.0 - tx) + self.0[k + 1][j] * tx;
            row(i) * (1.0 - tz) + row(i + Self::SIDE) * tz
        };
        let relative =
            |y: usize| profile.sinking.landform(y as f32) / WORLD_HEIGHT as f32;
        let form = &profile.form;
        // Bound each linear noise span against all curve extrema inside it,
        // including non-monotone profiles and fractional ocean displacements.
        let mut result = [false; ColumnTerrain::HEIGHT];
        let mut cursor = 0;
        // Only complete spans can be skipped without shifting the lattice.
        let first = profile.floor / Self::RISE;
        result[..first * Self::RISE].fill(true);
        let mut lower = horizontal(first);
        let mut k0 = form.key(relative(first * Self::RISE), &mut cursor);
        for (j, span) in result[..profile.limit]
            .chunks_mut(Self::RISE)
            .enumerate()
            .skip(first)
        {
            let y = j * Self::RISE;
            let upper = horizontal(j + 1);
            let end = relative(y + Self::RISE);
            // Save the start cursor for spans that need per-block evaluation.
            let mut block = cursor;
            let k1 = form.key(end, &mut cursor);
            let (mut min, mut max) = (k0.min(k1), k0.max(k1));
            for &(_, k) in &form.keys[block..cursor] {
                min = min.min(k);
                max = max.max(k);
            }
            if lower.min(upper) > 1.0 - min {
                span.fill(true);
            } else if lower.max(upper) > 1.0 - max {
                for (dy, solid) in span.iter_mut().enumerate() {
                    let t = dy as f32 / Self::RISE as f32;
                    let n = lower * (1.0 - t) + upper * t;
                    *solid = n > 1.0 - form.key(relative(y + dy), &mut block);
                }
            }
            lower = upper;
            k0 = k1;
        }
        result
    }
}

impl BlendedLandform<'_> {
    // The noise wavelength is in blocks, independent of the column grid area.
    const BASE_WAVELENGTH: usize = 1024;
    const VERTICAL_FREQUENCY: f64 = 0.25;

    /// Normalize by the full amplitude sum even when a dead zone removes an octave.
    fn density(
        &self,
        fields: &[Field3; Landform::OCTAVES],
        x: i32,
        y: i32,
        z: i32,
    ) -> f32 {
        let mut sum = 0.0;
        let mut amplitude = 0.0;
        for (i, ((field, a), threshold)) in fields
            .iter()
            .zip(self.octaves)
            .zip(self.thresholds)
            .enumerate()
        {
            let f = f64::from(1 << i) / Self::BASE_WAVELENGTH as f64;
            let v = field.sample(
                f64::from(x) * f,
                f64::from(y) * f * Self::VERTICAL_FREQUENCY,
                f64::from(z) * f,
            );
            sum += f64::from(a)
                * v.signum()
                * (v.abs() - f64::from(threshold)).max(0.0);
            amplitude += f64::from(a);
        }
        (0.5 + 0.5 * sum / amplitude).clamp(0.0, 1.0) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Generator;

    /// Inland nothing moves, and at sea every height finds its way back.
    #[test]
    fn sinking_starts_at_the_coast_and_is_reversible() {
        for offshore in [-2., -0.1, 0.] {
            let inland = Sinking::new(offshore, 0.);
            for y in 0..WORLD_HEIGHT {
                let y = y as f32 + 0.3;
                assert_eq!((inland.landform(y), inland.world(y)), (y, y));
            }
        }
        for offshore in [0.1, 0.45, 0.7, 1., 2.] {
            let sea = Sinking::new(offshore, 2.5);
            for height in (0..WORLD_HEIGHT).step_by(7) {
                let height = height as f32;
                let back = sea.landform(sea.world(height));
                assert!((back - height).abs() < 1e-3, "{height}: {back}");
            }
        }
    }

    /// Plains follow the curve, mountains keep a quarter of their height, and rocks
    /// stand on top of both.
    #[test]
    fn the_floor_of_the_sea_follows_its_curve() {
        for (offshore, depth) in [
            (0., -6.),
            (0.45, 5.),
            (0.65, 9.),
            (0.85, 13.),
            (1.2, 56.),
            (2., 56.),
        ] {
            let sea = Sinking::new(offshore, 0.);
            let plain = sea.world(Sinking::PLAIN);
            let actual = voxelith_core::SEA_LEVEL as f32 - plain;
            assert!((actual - depth).abs() < 1e-3, "{offshore}: {actual}");
            if offshore >= 0.6 {
                let peak = sea.world(Sinking::PLAIN + 80.);
                assert!((peak - plain - 20.).abs() < 1e-3);
            }
            let rock = Sinking::new(offshore, 4.).world(Sinking::PLAIN);
            assert!((rock - plain - 4.).abs() < 1e-3);
        }
    }

    /// A trilinear polynomial must interpolate exactly, even at the last cell.
    #[test]
    fn lattice_matches_analytic_density_at_sea() {
        // Binary fractions keep the reference independent of interpolation order.
        let noise = |x: usize, y: usize, z: usize| {
            (x + 1) as f32 * (y + 1) as f32 * (z + 1) as f32 / 524_288.0
        };
        let lattice = Lattice(std::array::from_fn(|i| {
            std::array::from_fn(|j| {
                noise(
                    i % Lattice::SIDE * Lattice::STEP,
                    j * Lattice::RISE,
                    i / Lattice::SIDE * Lattice::STEP,
                )
            })
        }));
        let climate = CellClimate::builder()
            .temperature(0.0)
            .rainfall(0.0)
            .forest_noise(0.0)
            .offshore(0.7)
            .build();
        let profile = Profile::new(
            climate,
            // This analytic density has a single contributing landform.
            BlendedLandform::builder()
                .dominant(0)
                .octaves([1.0; Landform::OCTAVES])
                .thresholds([0.0; Landform::OCTAVES])
                .keys(
                    vec![(0.0, 1.0), (0.5, 0.8), (0.75, 0.0), (1.0, 0.0)]
                        .into(),
                )
                .build(),
            Outcrop::default(),
        );
        for z in 0..32 {
            for x in 0..32 {
                let line = lattice.solids(x, z, &profile);
                for (y, solid) in line.iter().enumerate() {
                    let height = profile.sinking.landform(y as f32);
                    let key = profile.form.key(height / 384.0, &mut 0);
                    assert_eq!(
                        *solid,
                        noise(x, y, z) > 1.0 - key,
                        "({x}, {y}, {z})"
                    );
                }
            }
        }
    }

    /// A pack may raise its rocks by up to 255 blocks, but the world ends above them.
    #[test]
    fn rocks_end_at_the_top_of_the_world() {
        let climate = CellClimate::builder()
            .temperature(0.)
            .rainfall(0.)
            .forest_noise(0.)
            .offshore(0.3)
            .build();
        let form = BlendedLandform::builder()
            .dominant(0)
            .octaves([1.; Landform::OCTAVES])
            .thresholds([0.; Landform::OCTAVES])
            .keys(vec![(0., 1.), (0.6, 1.), (0.7, 0.), (1., 0.)].into())
            .build();
        let outcrop = Outcrop {
            rise: 255.,
            ..Outcrop::default()
        };
        let profile = Profile::new(climate, form, outcrop);
        let lattice = Lattice([[0.5; Lattice::LEVELS]; Lattice::SIDE.pow(2)]);
        assert!(lattice.solids(0, 0, &profile).iter().all(|&solid| solid));
    }

    /// Full-height sampling must agree for inland, coastal and submerged columns.
    #[test]
    fn bounded_density_matches_full_height() {
        use std::path::Path;
        use voxelith_core::{BlockRegistry, Content, WorldBorder};
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        // Use the validated block table before adjusting terrain settings.
        let registry = Content::load(root).unwrap().blocks;
        let mut config = crate::WorldGenConfig::load(root, &registry).unwrap();
        for cover in [0., 0.6, 1.] {
            config.land_cover = cover;
            let world =
                Generator::new(1, WorldBorder::DEFAULT_RADIUS, config.clone());
            let pass = ColumnPass::new(&world, IVec2::NEG_ONE);
            let mut profiles = pass.profiles();
            assert!(profiles.iter().all(|p| p.limit < ColumnTerrain::HEIGHT));
            let first =
                profiles.iter().map(|p| p.floor).min().unwrap() / Lattice::RISE;
            assert!(first > 0);
            let bounded = pass.lattice(&profiles);
            // The lower faces must stay untouched, not just unused during interpolation.
            assert!(bounded.0.iter().all(|samples| {
                samples[..first].iter().all(|n| n.to_bits() == 0)
            }));
            let lines: Vec<_> = profiles
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    bounded.solids(
                        i % CHUNK_SIZE as usize,
                        i / CHUNK_SIZE as usize,
                        p,
                    )
                })
                .collect();
            for p in &mut profiles {
                // Force both the lattice and the span walker to visit every level.
                p.floor = 0;
                p.limit = ColumnTerrain::HEIGHT;
            }
            let full = pass.lattice(&profiles);
            for (i, p) in profiles.iter().enumerate() {
                assert_eq!(
                    lines[i],
                    full.solids(
                        i % CHUNK_SIZE as usize,
                        i / CHUNK_SIZE as usize,
                        p
                    )
                );
            }
        }
    }
}
