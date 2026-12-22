use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{ConfigFile, WorldGenError};

#[derive(Debug, Copy, Clone, Deserialize, TypedBuilder)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ClimateRange {
    #[builder(default = f32::NEG_INFINITY)]
    pub min_temp: f32,
    #[builder(default = f32::INFINITY)]
    pub max_temp: f32,
    #[builder(default = 0.0)]
    pub min_rain: f32,
    #[builder(default = 1.0)]
    pub max_rain: f32,
}

impl Default for ClimateRange {
    /// An omitted climate gate admits the full temperature and rainfall range.
    fn default() -> Self {
        Self::builder().build()
    }
}

impl ClimateRange {
    /// Use inclusive gates for both species and terrain selection.
    pub(crate) fn contains(self, temp: f32, rain: f32) -> bool {
        (self.min_temp..=self.max_temp).contains(&temp)
            && (self.min_rain..=self.max_rain).contains(&rain)
    }

    /// Both tree and landform gates use normalized rainfall and Celsius bounds.
    pub(super) fn is_valid(&self) -> bool {
        self.min_temp <= self.max_temp
            && self.min_rain >= 0.0
            && self.min_rain <= self.max_rain
            && self.max_rain <= 1.0
    }
}

#[derive(Debug, Clone, Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
pub(crate) struct Landform {
    pub code: String,
    pub weight: f32,
    #[serde(default)]
    #[builder(default)]
    pub climate: ClimateRange,
    pub octaves: [f32; Landform::OCTAVES],
    pub thresholds: [f32; Landform::OCTAVES],
    pub y_keys: Vec<(f32, f32)>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LandformsFile {
    #[serde(default = "LandformsFile::default_cover")]
    land_cover: f32,
    landforms: Vec<Landform>,
}

impl LandformsFile {
    /// Use the M1 land probability when a pack leaves it unspecified.
    fn default_cover() -> f32 {
        0.6
    }
}

impl ConfigFile<'_> {
    /// Validate noise normalization and the domain of each interpolation curve.
    pub(super) fn landforms(
        &self,
    ) -> Result<(f32, Vec<Landform>), WorldGenError> {
        let data: LandformsFile = self.read()?;
        let unit = 0.0..=1.0;
        if !unit.contains(&data.land_cover) {
            return Err(self.invalid("land_cover must be in 0..=1"));
        }
        if data.landforms.is_empty() {
            return Err(self.invalid("landforms must not be empty"));
        }
        // Surface cells and layer gates share a zero-based, one-byte index.
        if data.landforms.len() > usize::from(u8::MAX) + 1 {
            return Err(self.invalid("landforms allows at most 256 entries"));
        }
        for (i, form) in data.landforms.iter().enumerate() {
            let invalid =
                |reason: &str| self.invalid(format!("landforms[{i}].{reason}"));
            if form.code.trim().is_empty() {
                return Err(invalid("code must not be empty"));
            }
            if !form.weight.is_finite() || form.weight <= 0.0 {
                return Err(invalid("weight must be positive and finite"));
            }
            if !form.climate.is_valid() {
                return Err(invalid(
                    "climate requires ordered temperatures and rain in 0..=1",
                ));
            }
            // Density divides by the sum of amplitudes, independent of the dead zones.
            let sum = form.octaves.iter().sum::<f32>();
            if !sum.is_finite()
                || sum <= 0.0
                || form.octaves.iter().any(|&a| a < 0.0)
            {
                return Err(invalid(
                    "octaves must be nonnegative with a positive finite sum",
                ));
            }
            if !form.thresholds.iter().all(|t| unit.contains(t)) {
                return Err(invalid("thresholds must be in 0..=1"));
            }
            let keys = &form.y_keys;
            if !matches!(keys.as_slice(), [(0.0, _), .., (1.0, _)])
                || !keys.iter().all(|(_, k)| unit.contains(k))
                || !keys.array_windows().all(|[(a, _), (b, _)]| a < b)
            {
                return Err(invalid(
                    "y_keys must increase strictly from 0 to 1 with values in 0..=1",
                ));
            }
        }
        Ok((data.land_cover, data.landforms))
    }
}
