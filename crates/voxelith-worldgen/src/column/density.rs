use glam::IVec2;
use voxelith_core::{CHUNK_SIZE, WORLD_HEIGHT};

use super::{ColumnPass, ColumnTerrain};
use crate::{
    Landform, climate::CellClimate, region::BlendedLandform, seed::Field3,
};

/// Keep exact climate and one borrowed or blended curve until the column is built.
#[derive(typed_builder::TypedBuilder)]
pub(super) struct Profile<'a> {
    pub climate: CellClimate,
    pub form: BlendedLandform<'a>,
    pub floor: usize,
    pub limit: usize,
}

impl<'a> Profile<'a> {
    const OCEAN_SHIFT: f32 = 64.0;

    /// Displace the last active key before rounding up to an exclusive block limit.
    #[expect(
        clippy::cast_sign_loss,
        reason = "the shifted height is clamped to the world"
    )]
    pub(super) fn new(climate: CellClimate, form: BlendedLandform<'a>) -> Self {
        let shift = climate.oceanicity * Self::OCEAN_SHIFT;
        // Round down to leave fractional transitions in the sampled interval.
        let floor =
            (form.floor() * WORLD_HEIGHT as f32 - shift).max(0.) as usize;
        let ceiling = form.ceiling();
        let mut limit = (ceiling * WORLD_HEIGHT as f32 - shift)
            .clamp(0., WORLD_HEIGHT as f32)
            .ceil() as usize;
        // Match key evaluation if the inverse conversion rounded onto an integer.
        if limit < ColumnTerrain::HEIGHT
            && (limit as f32 + shift) / (WORLD_HEIGHT as f32) < ceiling
        {
            limit += 1;
        }
        Self::builder()
            .climate(climate)
            .form(form)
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
    /// Interpolate only normalized noise. Ocean displacement and K stay local.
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
        let shift = profile.climate.oceanicity * Profile::OCEAN_SHIFT;
        let relative = |y: usize| (y as f32 + shift) / WORLD_HEIGHT as f32;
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

    /// A trilinear polynomial must interpolate exactly, even at the last cell.
    #[test]
    fn lattice_matches_analytic_density_with_fractional_shift() {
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
            .oceanicity(0.2578125)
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
        );
        for z in 0..32 {
            for x in 0..32 {
                let line = lattice.solids(x, z, &profile);
                for (y, solid) in line.iter().enumerate() {
                    let key =
                        profile.form.key((y as f32 + 16.5) / 384.0, &mut 0);
                    assert_eq!(
                        *solid,
                        noise(x, y, z) > 1.0 - key,
                        "({x}, {y}, {z})"
                    );
                }
            }
        }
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
