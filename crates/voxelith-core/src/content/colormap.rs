//! Climate and seasonal colors are decoded once and sampled in linear RGB.
use std::collections::HashMap;

use glam::Vec3;
use serde::{Deserialize, Deserializer, de::Error};
use typed_builder::TypedBuilder;

use super::{
    ContentError,
    pack::{PackFile, PackLoader},
};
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
    /// Without a season, the colors are those of the annual means.
    #[builder(default)]
    pub season: SeasonTint,
    #[builder(default = *mean_temperature)]
    pub seasonal_temperature: f32,
    /// The share of the open sea, which only colors water.
    #[builder(default)]
    pub sea: f32,
}

/// Color and strength at one fraction of the seasonal cycle.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SeasonKey {
    at: f32,
    #[serde(deserialize_with = "Colormap::color")]
    color: [f32; 3],
    weight: f32,
}

/// A reusable seasonal target in linear RGB, before local climate and frost.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SeasonTint {
    pub color: [f32; 3],
    pub weight: f32,
}

/// Linear RGB maps use either seasonal climate corners or the annual temperature and,
/// for water, the share of the open sea.
#[derive(Clone, Debug)]
pub struct Colormap(MapKind);

// Keep the validated tracks private so sampling can rely on ordered endpoints.
#[derive(Clone, Debug)]
enum MapKind {
    Climate {
        // Corners are indexed by [cold | hot][dry | wet].
        climate: [[[f32; 3]; 2]; 2],
        season: Vec<SeasonKey>,
        frost: [f32; 3],
    },
    Temperature {
        stops: Stops,
        // Only water has another color out at sea.
        sea: Option<Stops>,
    },
}

/// Colors at rising temperatures, which stay constant beyond both ends.
#[derive(Clone, Debug)]
struct Stops(Vec<(f32, [f32; 3])>);

impl Stops {
    /// Check the order of the temperatures and name the wrong entry of a field.
    fn load(
        field: &str,
        stops: Vec<(f32, Color)>,
    ) -> Result<Self, (String, &'static str)> {
        if stops.len() < 2 {
            return Err((field.into(), "expected at least two stops"));
        }
        let mut previous = f32::NEG_INFINITY;
        for (index, &(temperature, _)) in stops.iter().enumerate() {
            if !temperature.is_finite() || temperature <= previous {
                return Err((
                    format!("{field}[{index}][0]"),
                    "expected strictly increasing finite temperatures",
                ));
            }
            previous = temperature;
        }
        Ok(Self(
            stops.into_iter().map(|(t, Color(c))| (t, c)).collect(),
        ))
    }

    /// Blend between the two stops around a temperature.
    fn at(&self, temperature: f32) -> Vec3 {
        let index = self.0.partition_point(|(t, _)| *t <= temperature);
        let (before, after) = self.0.split_at(index);
        match (before.last(), after.first()) {
            (Some(&(a, left)), Some(&(b, right))) => {
                Vec3::from(left).lerp(right.into(), (temperature - a) / (b - a))
            },
            (end, start) => {
                let (_, color) = end.or(start).expect("at least two stops");
                (*color).into()
            },
        }
    }
}

/// Named corners keep pack authors independent of the runtime array order.
#[derive(Deserialize)]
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

/// Reuse the corner decoder inside temperature pairs and optional fields.
#[derive(Deserialize)]
struct Color(#[serde(deserialize_with = "Colormap::color")] [f32; 3]);

// Decode fields directly so serde retains nested error paths for both forms.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ColormapFile {
    #[serde(default, deserialize_with = "ColormapFile::present")]
    climate: Option<Climate>,
    #[serde(default, deserialize_with = "ColormapFile::present")]
    season: Option<Vec<SeasonKey>>,
    #[serde(default, deserialize_with = "ColormapFile::present")]
    frost: Option<Color>,
    #[serde(default, deserialize_with = "ColormapFile::present")]
    temperature_stops: Option<Vec<(f32, Color)>>,
    #[serde(default, deserialize_with = "ColormapFile::present")]
    sea_stops: Option<Vec<(f32, Color)>>,
}

impl ColormapFile {
    /// Only missing keys are optional, so explicit nulls cannot mix map forms.
    fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
        d: D,
    ) -> Result<Option<T>, D::Error> {
        T::deserialize(d).map(Some)
    }
}

impl Colormap {
    // Climate corners span -20 to 35 C. Warm regions lose seasonal tint by 20 C.
    const COLD: f32 = -20.0;
    const CLIMATE_RANGE: f32 = 55.0;
    const SEASON_FADE_END: f32 = 20.0;
    const FULL_FROST: f32 = -4.0;

    /// Read exactly this many hexadecimal digits behind the sign of a color.
    pub(super) fn digits(text: &str, count: usize) -> Option<u32> {
        text.strip_prefix('#')
            .filter(|hex| {
                hex.len() == count && hex.bytes().all(|b| b.is_ascii_hexdigit())
            })
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
    }

    /// Decode an exact #rrggbb string while serde still tracks its field path.
    fn color<'de, D: Deserializer<'de>>(d: D) -> Result<[f32; 3], D::Error> {
        let value = String::deserialize(d)?;
        let rgb = Self::digits(&value, 6).ok_or_else(|| {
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
    fn load(file: &PackFile<'_>) -> Result<Self, ContentError> {
        let data: ColormapFile = file.read()?;
        if let Some(stops) = data.temperature_stops {
            if data.climate.is_some()
                || data.season.is_some()
                || data.frost.is_some()
            {
                return Err(file.invalid(
                    "temperature_stops",
                    "cannot combine temperature stops with climate, season or frost",
                ));
            }
            let load = |field, stops| {
                Stops::load(field, stops)
                    .map_err(|(key, reason)| file.invalid(key, reason))
            };
            return Ok(Self(MapKind::Temperature {
                stops: load("temperature_stops", stops)?,
                sea: data
                    .sea_stops
                    .map(|stops| load("sea_stops", stops))
                    .transpose()?,
            }));
        }
        if data.sea_stops.is_some() {
            return Err(file.invalid(
                "sea_stops",
                "expected temperature_stops beside them",
            ));
        }
        let climate = data.climate.ok_or_else(|| {
            file.invalid("climate", "missing climate or temperature_stops")
        })?;
        let season = data
            .season
            .ok_or_else(|| file.invalid("season", "missing season"))?;
        let Color(frost) = data
            .frost
            .ok_or_else(|| file.invalid("frost", "missing frost"))?;
        let mut previous = -1.0;
        for (index, key) in season.iter().enumerate() {
            if !(0.0..1.0).contains(&key.at) || key.at <= previous {
                return Err(file.invalid(
                    format!("season[{index}].at"),
                    "expected strictly increasing times in [0, 1)",
                ));
            }
            if !(0.0..=1.0).contains(&key.weight) {
                return Err(file.invalid(
                    format!("season[{index}].weight"),
                    "expected a weight in [0, 1]",
                ));
            }
            previous = key.at;
        }
        Ok(Self(MapKind::Climate {
            climate: [
                [climate.cold_dry, climate.cold_wet],
                [climate.hot_dry, climate.hot_wet],
            ],
            season,
            frost,
        }))
    }

    /// Return the share of frost in a sampled color. Annual maps never freeze.
    pub fn frost(&self, sample: TintSample) -> f32 {
        match self.0 {
            MapKind::Temperature { .. } => 0.,
            MapKind::Climate { .. } => {
                smoothstep(sample.seasonal_temperature / Self::FULL_FROST)
            },
        }
    }

    /// Use one precomputed seasonal target for every cell on a latitude row.
    pub fn sample_with(&self, sample: TintSample) -> [f32; 3] {
        let TintSample {
            season,
            mean_temperature,
            rainfall,
            sea,
            ..
        } = sample;
        // Temperature-only maps bypass season and frost.
        let (climate, frost_color) = match &self.0 {
            MapKind::Temperature { stops, sea: at_sea } => {
                let color = stops.at(mean_temperature);
                return at_sea
                    .as_ref()
                    .map_or(color, |stops| {
                        color.lerp(stops.at(mean_temperature), sea)
                    })
                    .into();
            },
            MapKind::Climate { climate, frost, .. } => (climate, *frost),
        };
        let rain = rainfall.clamp(0.0, 1.0);
        let warmth = ((mean_temperature - Self::COLD) / Self::CLIMATE_RANGE)
            .clamp(0.0, 1.0);
        let [cold, hot] =
            climate.map(|[dry, wet]| Vec3::from(dry).lerp(wet.into(), rain));
        let base = cold.lerp(hot, warmth);
        let strength = ((Self::SEASON_FADE_END - mean_temperature)
            / Self::SEASON_FADE_END)
            .clamp(0.0, 1.0);
        let tint = base.lerp(season.color.into(), season.weight * strength);
        tint.lerp(frost_color.into(), self.frost(sample)).into()
    }

    /// Factor the interpolation of finished endpoint tints into one reusable lerp.
    pub fn season_at(&self, season_rel: f32) -> SeasonTint {
        // Annual maps have no seasonal target to cache.
        let MapKind::Climate { season, .. } = &self.0 else {
            return SeasonTint::default();
        };
        let (first, last) = match season.as_slice() {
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
        let index = season.partition_point(|key| key.at <= phase);
        let (before, after) = season.split_at(index);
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

/// The maps of all packs in the order of their IDs, with their names.
#[derive(Default)]
pub(super) struct Colormaps {
    ids: HashMap<String, ColormapId>,
    pub(super) maps: Vec<Colormap>,
}

impl Colormaps {
    /// Assign every ID before any block can refer to another pack.
    pub(super) fn load(packs: &[PackLoader]) -> Result<Self, ContentError> {
        let mut colormaps = Self::default();
        for pack in packs {
            for file in pack.json_files("colormaps")? {
                // The name comes from the file itself, outside its JSON fields.
                let stem = file
                    .path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .ok_or_else(|| {
                        file.invalid(".", "invalid colormap filename")
                    })?;
                let code = file.code(stem);
                let id =
                    u16::try_from(colormaps.maps.len()).map_err(|error| {
                        file.invalid(".", format!("ID of {code}: {error}"))
                    })?;
                colormaps.maps.push(Colormap::load(&file)?);
                if colormaps.ids.insert(code.clone(), ColormapId(id)).is_some()
                {
                    return Err(
                        file.invalid(".", format!("duplicate colormap {code}"))
                    );
                }
            }
        }
        Ok(colormaps)
    }

    /// Find the map that a key refers to, in the pack of the file or a named one.
    pub(super) fn id(
        &self,
        file: &PackFile<'_>,
        key: &str,
        name: &str,
    ) -> Result<ColormapId, ContentError> {
        let code = file.qualified(name);
        self.ids.get(&code).copied().ok_or_else(|| {
            file.invalid(key, format!("unknown colormap {code}"))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Empty seasons retain climate and frost, and a single key stays constant.
    #[test]
    fn empty_and_constant_seasons() {
        let mut map = Colormap(MapKind::Climate {
            climate: [[[0.0; 3]; 2]; 2],
            season: Vec::new(),
            frost: [1.0; 3],
        });
        let mut input = TintSample::builder()
            .mean_temperature(0.0)
            .rainfall(0.0)
            .season(map.season_at(0.25))
            .seasonal_temperature(-2.0)
            .build();
        assert!(
            Vec3::from(map.sample_with(input))
                .abs_diff_eq(Vec3::splat(0.5), 1e-6)
        );
        // Only the climate variant carries a season track.
        let MapKind::Climate { season, .. } = &mut map.0 else {
            unreachable!()
        };
        season.push(SeasonKey {
            at: 0.5,
            color: [1.0, 0.0, 0.0],
            weight: 0.5,
        });
        input.seasonal_temperature = 0.0;
        for phase in [0.25, 0.5, 0.75] {
            input.season = map.season_at(phase);
            assert!(
                Vec3::from(map.sample_with(input))
                    .abs_diff_eq(Vec3::X * 0.5, 1e-6)
            );
        }
    }

    /// A repeated map code must identify the second file at the JSON root.
    #[test]
    fn duplicate_colormap_reports_its_source() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/content/fixtures/layers");
        // Give two existing packs the same namespace to force a name collision.
        let packs = ["test", "zextra"].map(|name| PackLoader {
            root: root.join(name),
            id: "test".into(),
        });
        let error = Colormaps::load(&packs).err();
        assert!(
            matches!(error, Some(ContentError::Invalid { file, path, reason })
            if file == root.join("zextra/colormaps/grass.json")
                && path == "." && reason.contains("test:grass"))
        );
    }
}
