use typed_builder::TypedBuilder;

use voxelith_core::smoothstep;

// Latitude is needed only at weather corners, not in every density profile.
use voxelith_climate::ClimateClock;

/// One horizontal cell retains raw forest noise for height-dependent tree suitability.
#[derive(Clone, Debug, PartialEq, TypedBuilder)]
pub(crate) struct CellClimate {
    pub temperature: f32,
    pub rainfall: f32,
    pub forest_noise: f32,
    /// The distance from the coast: zero where land starts to sink, and growing
    /// by about one tenth every twenty blocks towards the open sea.
    pub offshore: f32,
}

impl CellClimate {
    const FERTILITY_HEIGHT: f32 = 150.;
    const ALTITUDE_PENALTY: f32 = 0.5;
    const FERTILITY_MIN_TEMP: f32 = -5.;
    const FOREST_MIN_TEMP: f32 = -15.;
    const WARMTH_RANGE: f32 = 20.;
    const FOREST_MIN_RAIN: f32 = 0.2;
    const FOREST_FULL_RAIN: f32 = 0.6;
    /// The sea begins just inland of the waterline of a plain.
    const SEASIDE: f32 = 0.2;

    /// Tell the sea from the land with its lakes: salt water, beaches and rocks share
    /// this strict limit.
    pub fn is_seaside(&self) -> bool {
        self.offshore > Self::SEASIDE
    }

    /// Blend from land to the open sea, for everything that must not change abruptly.
    pub fn oceanicity(&self) -> f32 {
        smoothstep(self.offshore)
    }

    /// Apply the lapse rate only above sea level.
    pub fn temperature_at(&self, y: i32) -> f32 {
        ClimateClock::mean_at(self.temperature, y)
    }

    /// Share the formula with cached surfaces without retaining a second derived scalar.
    pub(crate) fn fertility(temperature: f32, rainfall: f32, y: i32) -> f32 {
        let height = ((y - voxelith_core::SEA_LEVEL) as f32
            / Self::FERTILITY_HEIGHT)
            .clamp(0.0, 1.0);
        let warmth = smoothstep(
            (temperature - Self::FERTILITY_MIN_TEMP) / Self::WARMTH_RANGE,
        );
        (rainfall * warmth * (1.0 - Self::ALTITUDE_PENALTY * height))
            .clamp(0.0, 1.0)
    }

    /// Suppress forest cover independently in dry and cold climates.
    pub fn forest_at(&self, y: i32) -> f32 {
        let moisture = smoothstep(
            (self.rainfall - Self::FOREST_MIN_RAIN)
                / (Self::FOREST_FULL_RAIN - Self::FOREST_MIN_RAIN),
        );
        let warmth = smoothstep(
            (self.temperature_at(y) - Self::FOREST_MIN_TEMP)
                / Self::WARMTH_RANGE,
        );
        (self.forest_noise * moisture * warmth).clamp(0.0, 1.0)
    }
}
