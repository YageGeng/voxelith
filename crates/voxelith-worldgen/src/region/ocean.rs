use glam::IVec2;

use super::{Grid, RegionFields};

impl RegionFields {
    const OCEAN_WARP_WAVELENGTH: f64 = 1536.;
    const OCEAN_WARP_AMPLITUDE: f64 = 512.;
    const CONTINENT_WAVELENGTH: f64 = 4096.;
    const CONTINENT_WEIGHTS: [f64; 6] = [0.8, 1.0, 0.72, 0.45, 0.28, 0.16];
    const COAST_WIDTH: f64 = 0.46;
    /// Far out at sea. Its negative lies far inland.
    const OPEN_SEA: f32 = 2.;

    /// Evaluate a continuous continent field from 4096 down to 128 blocks.
    fn continent(&self, p: IVec2) -> f64 {
        let mut q = Self::warp(
            p,
            &self.ocean,
            Self::OCEAN_WARP_WAVELENGTH,
            Self::OCEAN_WARP_AMPLITUDE,
        ) / Self::CONTINENT_WAVELENGTH;
        let mut value = 0.0;
        for (field, weight) in
            self.continents.iter().zip(Self::CONTINENT_WEIGHTS)
        {
            value += weight * field.sample(q.x, q.y);
            q *= 2.0;
        }
        value
    }

    /// Measure the distance from the coast in field space, zero where land starts to sink.
    ///
    /// One tenth is about twenty blocks. Bilinear interpolation between the pixels
    /// keeps the slope of the floor smooth.
    pub(super) fn ocean_map(
        &self,
        origin: IVec2,
        land_cover: f32,
    ) -> Grid<f32, 32> {
        // Symmetric quantiles every 2.5 percent from 2^16 uniformly hashed
        // positions on each seed 0..16. Interpolate once per region so the
        // coastline follows the requested probability without a world scan.
        const QUANTILES: [f64; 21] = [
            0.0, 0.0233, 0.0464, 0.0699, 0.0935, 0.1179, 0.1426, 0.1678,
            0.1941, 0.2213, 0.2494, 0.2792, 0.3107, 0.3444, 0.3811, 0.4220,
            0.4686, 0.5244, 0.5949, 0.6995, 1.38,
        ];
        let offset = f64::from(land_cover) - 0.5;
        let rank = offset.abs() * 40.0;
        // Tiny positive probabilities can also round to the outermost rank.
        if rank >= 20.0 {
            let offshore = Self::OPEN_SEA.copysign(0.5 - land_cover);
            return Grid(vec![offshore; Grid::<f32, 32>::SIDE.pow(2)]);
        }
        #[expect(
            clippy::cast_sign_loss,
            reason = "absolute percentile rank is nonnegative"
        )]
        let [a, b] = QUANTILES
            .array_windows()
            .nth(rank as usize)
            .expect("interior probability");
        let threshold = offset.signum() * (a + (b - a) * rank.fract());
        Grid(Grid::<_, 32>::sample(origin, 0, |p| {
            ((self.continent(p) - threshold) / Self::COAST_WIDTH + 0.5) as f32
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WorldSeed;

    /// Measure the ocean mask directly so noisy island peaks cannot hide straight
    /// shelves. For each 32-block square crossing 0.5, estimate the gradient at
    /// its centre. Isotropic contours fall within 5.7 degrees of an axis ~13%
    /// of the time. Allow up to 25% for natural variation and correlated samples.
    #[test]
    fn no_axis_aligned_coastlines() {
        let mut aligned = 0;
        let mut coast = 0;
        for seed in 1..=4 {
            let fields = RegionFields::from(WorldSeed(seed));
            for z in -4..4 {
                for x in -4..4 {
                    let map = fields.ocean_map(IVec2::new(x, z) * 512, 0.6);
                    let side = Grid::<f32, 32>::SIDE;
                    for row in 1..=16 {
                        for col in 1..=16 {
                            let i = row * side + col;
                            let corners = [i, i + 1, i + side, i + side + 1]
                                .map(|k| map.0[k]);
                            if corners.iter().all(|&v| v <= 0.5)
                                || corners.iter().all(|&v| v > 0.5)
                            {
                                continue;
                            }
                            let [a, b, c, d] = corners;
                            let dx = ((b - a) + (d - c)).abs();
                            let dz = ((c - a) + (d - b)).abs();
                            coast += 1;
                            aligned +=
                                usize::from(dx.min(dz) <= 0.1 * dx.max(dz));
                        }
                    }
                }
            }
        }
        eprintln!("Axis-aligned shelf samples: {aligned}/{coast}");
        assert!(coast > 0 && 4 * aligned < coast, "{aligned}/{coast}");
    }
}
