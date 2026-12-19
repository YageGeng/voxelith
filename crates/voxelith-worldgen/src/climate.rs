use typed_builder::TypedBuilder;

use voxelith_core::smoothstep;

// Share altitude and latitude inputs with the seasonal simulation.
use crate::{ClimateClock, Generator, Latitude};

/// Annual mean climate at sea level, with normalized moisture and vegetation.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub struct ClimateSample {
    pub temperature: f32,
    pub rainfall: f32,
    pub fertility: f32,
    pub forest: f32,
    pub latitude: Latitude,
}

impl From<CellClimate> for ClimateSample {
    /// Apply the same vegetation rules used at terrain height at sea level.
    fn from(column: CellClimate) -> Self {
        Self::builder()
            .temperature(column.temperature)
            .rainfall(column.rainfall)
            .fertility(column.fertility_at(Generator::SEA_LEVEL))
            .forest(column.forest_at(Generator::SEA_LEVEL))
            .latitude(column.latitude)
            .build()
    }
}

/// One horizontal cell retains raw forest noise for height-dependent tree suitability.
#[derive(Clone, Debug, PartialEq, TypedBuilder)]
pub(crate) struct CellClimate {
    pub temperature: f32,
    pub rainfall: f32,
    pub forest_noise: f32,
    pub oceanicity: f32,
    pub latitude: Latitude,
}

impl CellClimate {
    /// Apply the lapse rate only above sea level.
    pub fn temperature_at(&self, y: i32) -> f32 {
        ClimateClock::mean_at(self.temperature, y)
    }

    /// Limit moisture by local warmth and halve fertility at 150 blocks up.
    pub fn fertility_at(&self, y: i32) -> f32 {
        Self::fertility(self.temperature_at(y), self.rainfall, y)
    }

    /// Share the formula with cached surfaces without retaining a second derived scalar.
    pub(crate) fn fertility(temperature: f32, rainfall: f32, y: i32) -> f32 {
        let height =
            ((y - Generator::SEA_LEVEL) as f32 / 150.0).clamp(0.0, 1.0);
        let warmth = smoothstep((temperature + 5.0) / 20.0);
        (rainfall * warmth * (1.0 - 0.5 * height)).clamp(0.0, 1.0)
    }

    /// Suppress forest cover independently in dry and cold climates.
    pub fn forest_at(&self, y: i32) -> f32 {
        let moisture = smoothstep((self.rainfall - 0.2) / (0.6 - 0.2));
        let warmth = smoothstep((self.temperature_at(y) + 15.0) / 20.0);
        (self.forest_noise * moisture * warmth).clamp(0.0, 1.0)
    }
}
