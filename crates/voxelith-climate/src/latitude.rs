/// Normalized distance from a pole and the current side of the equator.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Latitude {
    pub t: f32,
    pub northern: bool,
}

impl Latitude {
    /// Default pole-to-equator distance in blocks, half the repeating latitude period.
    pub const POLAR_EQUATOR_DISTANCE: f64 = 50_000.0;

    /// Wrap world Z into a triangle wave with the origin in the temperate belt.
    pub fn at(z: i32, polar_equator_distance: f64) -> Self {
        let p = polar_equator_distance;
        let phase = (f64::from(z) + 0.6 * p).rem_euclid(2.0 * p);
        Self {
            t: (1.0 - (phase - p).abs() / p) as f32,
            northern: phase < p,
        }
    }

    /// Measure latitude in quarter turns, positive north of the equator.
    pub fn signed(&self) -> f32 {
        if self.northern {
            1.0 - self.t
        } else {
            self.t - 1.0
        }
    }

    /// Interpolate annual mean Celsius before regional temperature variation.
    pub fn base_temperature(self) -> f32 {
        -20.0 + 50.0 * self.t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The origin is in the northern temperate belt.
    #[test]
    fn temperate_at_origin() {
        let lat = Latitude::at(0, 50_000.0);
        assert!((lat.t - 0.6).abs() < 1e-6 && lat.northern);
    }

    /// The two turning points also pin the baseline sea-level temperatures.
    #[test]
    fn pole_and_equator() {
        let pole = Latitude::at(-30_000, 50_000.0);
        let equator = Latitude::at(20_000, 50_000.0);
        assert!(pole.t.abs() < 1e-6 && (equator.t - 1.0).abs() < 1e-6);
        assert!((pole.base_temperature() + 20.0).abs() < 1e-6);
        assert!((equator.base_temperature() - 30.0).abs() < 1e-6);
    }

    /// The equator itself starts the southern half of each period.
    #[test]
    fn hemisphere_flips_at_equator() {
        assert!(Latitude::at(19_999, 50_000.0).northern);
        assert!(!Latitude::at(20_000, 50_000.0).northern);
        assert!(!Latitude::at(20_001, 50_000.0).northern);
    }

    /// Mirrored positions must have opposite signed latitudes.
    #[test]
    fn signed_latitude_changes_sign_across_equator() {
        let north = Latitude::at(-5000, 50_000.0);
        let south = Latitude::at(45_000, 50_000.0);
        assert!((north.signed() - 0.5).abs() < f32::EPSILON);
        assert!((south.signed() + 0.5).abs() < f32::EPSILON);
    }

    /// Negative positions must wrap just like positive positions for any period.
    #[test]
    fn periodic() {
        for z in [-29_000_000, -17_001, -1, 0, 27_654_321] {
            assert_eq!(
                Latitude::at(z, 8500.0),
                Latitude::at(z + 17_000, 8500.0)
            );
        }
    }
}
