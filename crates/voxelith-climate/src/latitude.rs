/// The side of the equator, which decides when the seasons come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hemisphere {
    North,
    South,
}

impl Hemisphere {
    /// So many months the seasons here come after those of the north.
    pub const fn month_shift(self) -> u32 {
        match self {
            Self::North => 0,
            Self::South => crate::CalendarConfig::MONTHS / 2,
        }
    }

    /// The same as a share of the year.
    pub fn year_shift(self) -> f64 {
        f64::from(self.month_shift()) / f64::from(crate::CalendarConfig::MONTHS)
    }
}

/// Normalized distance from a pole and the current side of the equator.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Latitude {
    pub t: f32,
    pub hemisphere: Hemisphere,
}

impl Latitude {
    /// Distance from a pole to the equator in blocks, half of the repeating period.
    const POLAR_DISTANCE: f64 = 50_000.0;

    /// Wrap world Z into a triangle wave with the origin in the temperate belt.
    pub fn at(z: i32) -> Self {
        let p = Self::POLAR_DISTANCE;
        let phase = (f64::from(z) + 0.6 * p).rem_euclid(2.0 * p);
        Self {
            t: (1.0 - (phase - p).abs() / p) as f32,
            hemisphere: if phase < p {
                Hemisphere::North
            } else {
                Hemisphere::South
            },
        }
    }

    /// Measure latitude in quarter turns, positive north of the equator.
    pub fn signed(&self) -> f32 {
        match self.hemisphere {
            Hemisphere::North => 1.0 - self.t,
            Hemisphere::South => self.t - 1.0,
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
        let lat = Latitude::at(0);
        assert!((lat.t - 0.6).abs() < 1e-6);
        assert_eq!(lat.hemisphere, Hemisphere::North);
    }

    /// The two turning points also pin the baseline sea-level temperatures.
    #[test]
    fn pole_and_equator() {
        let pole = Latitude::at(-30_000);
        let equator = Latitude::at(20_000);
        assert!(pole.t.abs() < 1e-6 && (equator.t - 1.0).abs() < 1e-6);
        assert!((pole.base_temperature() + 20.0).abs() < 1e-6);
        assert!((equator.base_temperature() - 30.0).abs() < 1e-6);
    }

    /// The equator itself starts the southern half of each period.
    #[test]
    fn hemisphere_flips_at_equator() {
        assert_eq!(Latitude::at(19_999).hemisphere, Hemisphere::North);
        assert_eq!(Latitude::at(20_000).hemisphere, Hemisphere::South);
        assert_eq!(Latitude::at(20_001).hemisphere, Hemisphere::South);
    }

    /// Mirrored positions must have opposite signed latitudes.
    #[test]
    fn signed_latitude_changes_sign_across_equator() {
        let north = Latitude::at(-5000);
        let south = Latitude::at(45_000);
        assert!((north.signed() - 0.5).abs() < f32::EPSILON);
        assert!((south.signed() + 0.5).abs() < f32::EPSILON);
    }

    /// Negative positions must wrap just like positive positions.
    #[test]
    fn periodic() {
        for z in [-29_000_000, -17_001, -1, 0, 27_654_321] {
            assert_eq!(Latitude::at(z), Latitude::at(z + 100_000));
        }
    }
}
