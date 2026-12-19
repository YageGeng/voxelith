//! Climate and seasonal colors are decoded once and sampled in linear RGB.
use std::path::Path;

use glam::Vec3;
use serde::{Deserialize, Deserializer, de::Error};
use typed_builder::TypedBuilder;

use super::{ContentError, PackLoader};
use crate::smoothstep;

/// Index into the local registry's colormaps, independent of server block IDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ColormapId(pub u16);

/// A block's resolved map and face mask in Face::ALL order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockTint {
    pub colormap: ColormapId,
    pub faces: [bool; 6],
}

/// Annual climate and hemisphere-adjusted season at the bucket midpoint.
#[derive(Clone, Copy, Debug, TypedBuilder)]
pub struct TintSample {
    pub mean_temperature: f32,
    pub rainfall: f32,
    pub season_rel: f32,
    pub seasonal_temperature: f32,
}

/// Color and strength at one fraction of the seasonal cycle.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SeasonKey {
    pub at: f32,
    #[serde(deserialize_with = "Colormap::color")]
    pub color: [f32; 3],
    pub weight: f32,
}

/// A reusable seasonal target in linear RGB, before local climate and frost.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SeasonTint {
    pub color: [f32; 3],
    pub weight: f32,
}

/// Linear RGB values indexed by [cold | hot][dry | wet] before tinting.
#[derive(Clone, Debug)]
pub struct Colormap {
    pub(crate) climate: [[[f32; 3]; 2]; 2],
    pub(crate) season: Vec<SeasonKey>,
    pub(crate) frost: [f32; 3],
}

/// Named corners keep pack authors independent of the runtime array order.
#[derive(Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
struct Climate {
    #[serde(deserialize_with = "Colormap::color")]
    cold_dry: [f32; 3],
    #[serde(deserialize_with = "Colormap::color")]
    cold_wet: [f32; 3],
    #[serde(deserialize_with = "Colormap::color")]
    hot_dry: [f32; 3],
    #[serde(deserialize_with = "Colormap::color")]
    hot_wet: [f32; 3],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ColormapFile {
    climate: Climate,
    season: Vec<SeasonKey>,
    #[serde(deserialize_with = "Colormap::color")]
    frost: [f32; 3],
}

impl Colormap {
    // Climate corners span -20 to 35 C. Warm regions lose seasonal tint by 20 C.
    const COLD: f32 = -20.0;
    const CLIMATE_RANGE: f32 = 55.0;
    const SEASON_FADE_END: f32 = 20.0;
    const FULL_FROST: f32 = -4.0;

    /// Decode an exact #rrggbb string while serde still tracks its field path.
    fn color<'de, D: Deserializer<'de>>(d: D) -> Result<[f32; 3], D::Error> {
        let value = String::deserialize(d)?;
        let rgb = value
            .strip_prefix('#')
            .filter(|hex| {
                hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit())
            })
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .ok_or_else(|| {
                D::Error::custom(format!("expected #rrggbb, got {value:?}"))
            })?;
        let [_, r, g, b] = rgb.to_be_bytes();
        // Apply the sRGB transfer function before any color interpolation.
        Ok([r, g, b].map(|channel| {
            let x = f32::from(channel) / 255.0;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        }))
    }

    /// Validate key intervals once so sampling never divides by a zero span.
    pub(super) fn load(file: &Path) -> Result<Self, ContentError> {
        let ColormapFile {
            climate,
            season,
            frost,
        } = PackLoader::read_json(file)?;
        let mut previous = -1.0;
        for (index, key) in season.iter().enumerate() {
            if !(0.0..1.0).contains(&key.at) || key.at <= previous {
                return Err(ContentError::Invalid {
                    file: file.to_owned(),
                    path: format!("season[{index}].at"),
                    reason: "expected strictly increasing times in [0, 1)"
                        .into(),
                });
            }
            if !(0.0..=1.0).contains(&key.weight) {
                return Err(ContentError::Invalid {
                    file: file.to_owned(),
                    path: format!("season[{index}].weight"),
                    reason: "expected a weight in [0, 1]".into(),
                });
            }
            previous = key.at;
        }
        Ok(Self {
            climate: [
                [climate.cold_dry, climate.cold_wet],
                [climate.hot_dry, climate.hot_wet],
            ],
            season,
            frost,
        })
    }

    /// Apply climate, seasonal color and finally frost, all in linear RGB.
    pub fn sample(&self, s: &TintSample) -> [f32; 3] {
        self.sample_with(
            self.season_at(s.season_rel),
            s.mean_temperature,
            s.rainfall,
            s.seasonal_temperature,
        )
    }

    /// Sample the climate corners and frost using a precomputed seasonal target.
    pub fn sample_with(
        &self,
        season: SeasonTint,
        mean_temperature: f32,
        rainfall: f32,
        seasonal_temperature: f32,
    ) -> [f32; 3] {
        let rain = rainfall.clamp(0.0, 1.0);
        let warmth = ((mean_temperature - Self::COLD) / Self::CLIMATE_RANGE)
            .clamp(0.0, 1.0);
        let [cold, hot] = self
            .climate
            .map(|[dry, wet]| Vec3::from(dry).lerp(wet.into(), rain));
        let base = cold.lerp(hot, warmth);
        let strength = ((Self::SEASON_FADE_END - mean_temperature)
            / Self::SEASON_FADE_END)
            .clamp(0.0, 1.0);
        let tint = base.lerp(season.color.into(), season.weight * strength);
        let frost = smoothstep(seasonal_temperature / Self::FULL_FROST);
        tint.lerp(self.frost.into(), frost).into()
    }

    /// Factor the interpolation of finished endpoint tints into one reusable lerp.
    pub fn season_at(&self, season_rel: f32) -> SeasonTint {
        let (first, last) = match self.season.as_slice() {
            [] => return SeasonTint::default(),
            [key] => {
                return SeasonTint {
                    color: key.color,
                    weight: key.weight,
                };
            },
            [first, .., last] => (first, last),
        };
        let phase = season_rel.rem_euclid(1.0);
        let index = self.season.partition_point(|key| key.at <= phase);
        let (before, after) = self.season.split_at(index);
        let a = before.last().unwrap_or(last);
        let b = after.first().unwrap_or(first);
        // Extend the interval into the adjacent year on either side of the seam.
        let start = if before.is_empty() { a.at - 1.0 } else { a.at };
        let end = if after.is_empty() { b.at + 1.0 } else { b.at };
        let t = (phase - start) / (end - start);
        // Premultiply the endpoint contributions so a zero-weight color never
        // leaks into a neighbor. The remaining base coefficient is 1 - weight * strength.
        let left = a.weight * (1.0 - t);
        let right = b.weight * t;
        let weight = left + right;
        if weight == 0.0 {
            return SeasonTint::default();
        }
        SeasonTint {
            color: Vec3::from(a.color)
                .lerp(b.color.into(), right / weight)
                .into(),
            weight,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Empty seasons retain climate and frost, and a single key stays constant.
    #[test]
    fn empty_and_constant_seasons() {
        let mut map = Colormap {
            climate: [[[0.0; 3]; 2]; 2],
            season: Vec::new(),
            frost: [1.0; 3],
        };
        let mut input = TintSample::builder()
            .mean_temperature(0.0)
            .rainfall(0.0)
            .season_rel(0.25)
            .seasonal_temperature(-2.0)
            .build();
        assert!(
            Vec3::from(map.sample(&input)).abs_diff_eq(Vec3::splat(0.5), 1e-6)
        );
        map.season.push(SeasonKey {
            at: 0.5,
            color: [1.0, 0.0, 0.0],
            weight: 0.5,
        });
        input.seasonal_temperature = 0.0;
        for phase in [0.25, 0.5, 0.75] {
            input.season_rel = phase;
            assert!(
                Vec3::from(map.sample(&input)).abs_diff_eq(Vec3::X * 0.5, 1e-6)
            );
        }
    }
}
