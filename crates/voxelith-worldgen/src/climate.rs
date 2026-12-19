use typed_builder::TypedBuilder;

use crate::Generator;

/// Normalized distance from a pole and the current side of the equator.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Latitude {
    pub t: f32,
    pub northern: bool,
}

impl Latitude {
    pub(crate) const POLAR_EQUATOR_DISTANCE: f64 = 50_000.0;

    /// Wrap world Z into a triangle wave with the origin in the temperate belt.
    pub fn at(z: i32, polar_equator_distance: f64) -> Self {
        let p = polar_equator_distance;
        let phase = (f64::from(z) + 0.6 * p).rem_euclid(2.0 * p);
        Self {
            t: (1.0 - (phase - p).abs() / p) as f32,
            northern: phase < p,
        }
    }

    /// Interpolate annual mean Celsius before regional temperature variation.
    pub(crate) fn base_temperature(self) -> f32 {
        -20.0 + 50.0 * self.t
    }
}

/// Annual mean climate at sea level, with normalized moisture and vegetation.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub struct ClimateSample {
    pub temperature: f32,
    pub rainfall: f32,
    pub fertility: f32,
    pub forest: f32,
    pub latitude: Latitude,
}

impl From<ColumnClimate> for ClimateSample {
    /// Apply the same vegetation rules used at terrain height at sea level.
    fn from(column: ColumnClimate) -> Self {
        Self::builder()
            .temperature(column.temperature)
            .rainfall(column.rainfall)
            .fertility(column.fertility_at(Generator::SEA_LEVEL))
            .forest(column.forest_at(Generator::SEA_LEVEL))
            .latitude(column.latitude)
            .build()
    }
}

/// Retain uncorrected forest noise so terrain height can change tree suitability.
#[derive(Clone, Debug, PartialEq, TypedBuilder)]
pub(crate) struct ColumnClimate {
    pub temperature: f32,
    pub rainfall: f32,
    pub forest_noise: f32,
    pub oceanicity: f32,
    pub latitude: Latitude,
}

impl ColumnClimate {
    /// Apply the lapse rate only above sea level.
    pub fn temperature_at(&self, y: i32) -> f32 {
        self.temperature - 0.15 * (y - Generator::SEA_LEVEL).max(0) as f32
    }

    /// Limit moisture by local warmth and halve fertility at 150 blocks up.
    pub fn fertility_at(&self, y: i32) -> f32 {
        Self::fertility(self.temperature_at(y), self.rainfall, y)
    }

    /// Share the formula with cached surfaces without retaining a second derived scalar.
    pub(crate) fn fertility(temperature: f32, rainfall: f32, y: i32) -> f32 {
        let height =
            ((y - Generator::SEA_LEVEL) as f32 / 150.0).clamp(0.0, 1.0);
        let warmth = smoothstep(-5.0, 15.0, temperature);
        (rainfall * warmth * (1.0 - 0.5 * height)).clamp(0.0, 1.0)
    }

    /// Suppress forest cover independently in dry and cold climates.
    pub fn forest_at(&self, y: i32) -> f32 {
        let moisture = smoothstep(0.2, 0.6, self.rainfall);
        let warmth = smoothstep(-15.0, 5.0, self.temperature_at(y));
        (self.forest_noise * moisture * warmth).clamp(0.0, 1.0)
    }
}

/// Cubic interpolation between two bounds is pure math with no world state.
fn smoothstep(low: f32, high: f32, value: f32) -> f32 {
    let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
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
