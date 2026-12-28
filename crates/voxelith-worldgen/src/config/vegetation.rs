//! Ground vegetation rules and block resolution for the last column pass.
use std::{collections::BTreeMap, sync::Arc};

use serde::{Deserialize, Deserializer, de::Error};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockAttachments, BlockId, BlockSupport, Face};

use super::{
    ClimateRange, ConfigFile, WorldGenError,
    aquatic::{Aquatic, AquaticRule},
};
use crate::{column::Surface, seed::PatchSize};

#[derive(Debug, Clone, Deserialize)]
#[serde(try_from = "Vec<(f32, f32)>")]
pub(crate) struct Curve(Vec<(f32, f32)>);

impl TryFrom<Vec<(f32, f32)>> for Curve {
    type Error = &'static str;

    /// Reject invalid interpolation intervals while Serde still knows the field path.
    fn try_from(points: Vec<(f32, f32)>) -> Result<Self, Self::Error> {
        if points.is_empty()
            || points
                .iter()
                .any(|(x, y)| !x.is_finite() || !y.is_finite() || *y < 0.)
            || points.array_windows().any(|[(x, _), (next, _)]| next <= x)
        {
            return Err(
                "expected finite points with strictly increasing x and nonnegative y",
            );
        }
        Ok(Self(points))
    }
}

impl Curve {
    /// Read a curve whose values are shares of the whole.
    fn shares<'de, D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        let curve = Self::deserialize(de)?;
        if curve.0.iter().any(|&(_, share)| share > 1.) {
            return Err(D::Error::custom("expected values in 0..=1"));
        }
        Ok(curve)
    }

    /// Interpolate the enclosing segment, clamping beyond either end of the table.
    pub(crate) fn at(&self, x: f32) -> f32 {
        Self::follow(&self.0, x)
    }

    /// Interpolate a table that is part of the code in the same way.
    pub(crate) fn follow(points: &[(f32, f32)], x: f32) -> f32 {
        for &[(left, a), (right, b)] in points.array_windows() {
            if x <= right {
                let t = ((x - left) / (right - left)).max(0.);
                return a + (b - a) * t;
            }
        }
        points.last().expect("nonempty curve").1
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Cover {
    #[serde(deserialize_with = "Curve::shares")]
    pub rain: Curve,
    // A community without a forest adjustment keeps its full cover.
    #[serde(default, deserialize_with = "ConfigFile::share")]
    pub forest_penalty: f32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Ferns<B = (Plant, f64)> {
    #[serde(deserialize_with = "ConfigFile::share")]
    pub min_forest: f32,
    #[serde(deserialize_with = "Curve::shares")]
    pub share: Curve,
    // Resolved entries hold the exclusive upper end of each draw interval.
    pub blocks: Vec<B>,
}

/// Use a scalar for constant palettes without manufacturing a fertility table.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub(crate) enum Weight {
    Constant(f32),
    Fertility(Curve),
}

/// Resolve placement data per entry so repeated roots retain their own fallback.
#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct Plant {
    pub block: BlockId,
    #[builder(default)]
    pub upper: Option<BlockId>,
    #[builder(default)]
    pub fallback: Option<BlockId>,
    #[builder(default = (1, 1))]
    pub stack: (u8, u8),
}

#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct Flower {
    pub plant: Plant,
    pub climate: ClimateRange,
    pub patch: PatchSize,
    pub density: f64,
}

/// Missing limits have no ramp, including at zero and full rainfall or forest cover.
#[derive(Debug, Clone, Copy, Default, Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
pub(crate) struct ClimateGate {
    #[builder(default, setter(strip_option))]
    min_temp: Option<f32>,
    #[builder(default, setter(strip_option))]
    max_temp: Option<f32>,
    #[builder(default, setter(strip_option))]
    min_rain: Option<f32>,
    #[builder(default, setter(strip_option))]
    max_rain: Option<f32>,
    #[builder(default, setter(strip_option))]
    min_forest: Option<f32>,
    #[builder(default, setter(strip_option))]
    max_forest: Option<f32>,
}

impl ClimateGate {
    /// Reject inverted bounds and retain the specific field in pack diagnostics.
    fn validate(&self) -> Result<(), &'static str> {
        for (low, high, min, max, normalized) in [
            (self.min_temp, self.max_temp, "min_temp", "max_temp", false),
            (self.min_rain, self.max_rain, "min_rain", "max_rain", true),
            (
                self.min_forest,
                self.max_forest,
                "min_forest",
                "max_forest",
                true,
            ),
        ] {
            let invalid = |v: f32| {
                !v.is_finite() || (normalized && !(0.0..=1.).contains(&v))
            };
            if low.is_some_and(invalid) {
                return Err(min);
            }
            if high.is_some_and(invalid)
                || low.zip(high).is_some_and(|(a, b)| a > b)
            {
                return Err(max);
            }
        }
        Ok(())
    }

    /// Centre each linear ramp on its limit and test the tightest edge with one draw.
    pub(crate) fn contains_faded(&self, surface: &Surface, draw: f64) -> bool {
        // Distances are in full ramp widths, with zero at the half-way point.
        let (mut lower, mut upper) = (f32::INFINITY, f32::INFINITY);
        for (value, min, max, width) in [
            (surface.temperature, self.min_temp, self.max_temp, 2.),
            (surface.rainfall, self.min_rain, self.max_rain, 0.05),
            (surface.forest, self.min_forest, self.max_forest, 0.05),
        ] {
            // Compare the endpoints in the surface's precision. Subtracting
            // first can turn a full ramp into 0.9999995 at e.g. 0.6 + 0.025.
            let distance = |limit: f32| {
                if value <= limit - width * 0.5 {
                    -0.5
                } else if value >= limit + width * 0.5 {
                    0.5
                } else {
                    (value - limit) / width
                }
            };
            if let Some(min) = min {
                lower = lower.min(distance(min));
            }
            if let Some(max) = max {
                upper = upper.min(-distance(max));
            }
        }
        // Opposite limits split the same draw into complementary intervals.
        // Otherwise both gates could reject half the cells at a shared edge.
        if lower <= upper {
            draw < 0.5 + f64::from(lower)
        } else {
            draw >= 0.5 - f64::from(upper)
        }
    }
}

#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct Community<F = Flower> {
    pub ground: Box<[BlockId]>,
    pub climate: ClimateGate,
    pub cover: Cover,
    // Flowers have a patch density instead, and the weights of ferns are pre-summed.
    pub plants: Box<[(Plant, Weight)]>,
    #[builder(default)]
    pub understory: Option<Ferns>,
    pub flowers: Box<[F]>,
}

#[derive(Debug, Clone)]
pub(crate) struct Vegetation<F = Flower, A = Aquatic> {
    pub communities: Box<[Community<F>]>,
    /// The plants of each fluid. The first match wins.
    pub aquatic: Box<[(BlockId, Box<[A]>)]>,
    // All palettes and seeded worlds share just the placement lookups.
    pub attachments: Arc<BlockAttachments>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VegetationFile {
    communities: Vec<CommunityRule>,
    // Sorted fluids keep the noise channels independent of the file's order.
    #[serde(default)]
    aquatic: BTreeMap<String, Vec<AquaticRule>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CommunityRule {
    name: String,
    ground: Vec<String>,
    #[serde(default)]
    climate: ClimateGate,
    cover: Cover,
    plants: Vec<WeightedBlock<Weight>>,
    understory: Option<Ferns<WeightedBlock<f32>>>,
    #[serde(default)]
    flowers: Vec<FlowerRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WeightedBlock<W> {
    block: String,
    fallback: Option<String>,
    weight: W,
    stack: Option<(u8, u8)>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FlowerRule {
    block: String,
    fallback: Option<String>,
    min_temp: f32,
    max_temp: f32,
    #[serde(deserialize_with = "ConfigFile::share")]
    min_rain: f32,
    /// Wild grain keeps to the drier part of the grassland.
    #[serde(default = "FlowerRule::any_rain")]
    max_rain: f32,
    patch: f64,
    cover: f64,
    #[serde(deserialize_with = "ConfigFile::share")]
    density: f64,
}

impl FlowerRule {
    /// Most flowers have no upper limit of rain.
    fn any_rain() -> f32 {
        1.
    }

    /// Validate flower gates before they become divisors and quantiles at seeding.
    fn resolve(self, plant: Plant) -> Result<Flower, &'static str> {
        let climate = ClimateRange::builder()
            .min_temp(self.min_temp)
            .max_temp(self.max_temp)
            .min_rain(self.min_rain)
            .max_rain(self.max_rain)
            .build();
        if climate.min_temp > climate.max_temp {
            return Err("min_temp/max_temp must be ordered");
        }
        if !climate.is_valid() {
            return Err("min_rain/max_rain must be ordered within 0..=1");
        }
        let patch = PatchSize::try_from((self.patch, self.cover))?;
        Ok(Flower::builder()
            .plant(plant)
            .climate(climate)
            .patch(patch)
            .density(self.density)
            .build())
    }
}

impl ConfigFile<'_> {
    /// Validate the root and its optional single-block replacement before placement.
    pub(super) fn plant(
        &self,
        code: &str,
        fallback: Option<&str>,
        stack: Option<(u8, u8)>,
        path: &str,
    ) -> Result<Plant, WorldGenError> {
        let block = self.block(code, &format!("{path}.block"))?;
        let def = self.registry.def(block).expect("registered plant");
        // A cactus is a box with an explicit substrate whitelist.
        if def.half(Face::Down).is_some()
            || (!def.shape.is_plant()
                && !matches!(def.support, Some(BlockSupport::BelowAny(_))))
        {
            return Err(self.invalid(format!(
                "{path}.block: {code} must be a plant root"
            )));
        }
        // Repeating a lower half would strand its required upper half.
        let stack = stack.unwrap_or((1, 1));
        if stack.0 == 0
            || stack.0 > stack.1
            || (def.half(Face::Up).is_some() && stack.1 > 1)
        {
            return Err(self.invalid(format!(
                "{path}.stack must be positive, ordered and [1, 1] for pairs"
            )));
        }
        let fallback = if let Some(short) = fallback {
            let path = format!("{path}.fallback");
            if def.half(Face::Up).is_none() {
                return Err(
                    self.invalid(format!("{path}: {code} has no upper half"))
                );
            }
            let id = self.block(short, &path)?;
            let alt = self.registry.def(id).expect("registered fallback");
            if !alt.shape.is_plant()
                || alt.half(Face::Up).is_some()
                || alt.half(Face::Down).is_some()
            {
                return Err(self.invalid(format!(
                    "{path}: {short} must be a single plant block"
                )));
            }
            Some(id)
        } else {
            None
        };
        Ok(Plant::builder()
            .block(block)
            .upper(def.half(Face::Up))
            .stack(stack)
            .fallback(fallback)
            .build())
    }

    /// Resolve the communities of the land and the plants of every fluid.
    pub(super) fn vegetation(&self) -> Result<Vegetation, WorldGenError> {
        let data: VegetationFile = self.read()?;
        // All flowers share one list of noise fields, and so do all water plants.
        let flowers = data.communities.iter().map(|it| it.flowers.len());
        self.fits("communities.flowers", flowers.sum())?;
        self.fits("aquatic", data.aquatic.values().map(Vec::len).sum())?;
        let communities = data
            .communities
            .into_iter()
            .enumerate()
            .map(|(i, rule)| rule.resolve(self, i))
            .collect::<Result<_, _>>()?;
        let mut aquatic = Vec::with_capacity(data.aquatic.len());
        for (code, rules) in data.aquatic {
            let path = format!("aquatic.{code}");
            let fluid = self.block(&code, &path)?;
            if !self.registry.is_fluid(fluid) {
                return Err(self.invalid(format!("{path} must be a fluid")));
            }
            let plants = rules
                .into_iter()
                .enumerate()
                .map(|(i, rule)| {
                    rule.resolve(self, fluid, &format!("{path}[{i}]"))
                })
                .collect::<Result<_, _>>()?;
            aquatic.push((fluid, plants));
        }
        Ok(Vegetation {
            communities,
            aquatic: aquatic.into(),
            attachments: Arc::clone(self.registry.attachments()),
        })
    }
}

impl CommunityRule {
    /// Resolve the local substrate and palettes without losing the community index.
    fn resolve(
        self,
        file: &ConfigFile<'_>,
        index: usize,
    ) -> Result<Community, WorldGenError> {
        let path = format!("communities[{index}]");
        let invalid = |reason: &str| file.invalid(format!("{path}.{reason}"));
        if self.name.trim().is_empty() {
            return Err(invalid("name must not be empty"));
        }
        if self.ground.is_empty() {
            return Err(invalid("ground must not be empty"));
        }
        self.climate.validate().map_err(|field| {
            invalid(&format!("climate.{field} is out of range or inverted"))
        })?;
        let mut ground = Vec::with_capacity(self.ground.len());
        for (i, code) in self.ground.iter().enumerate() {
            let field = format!("{path}.ground[{i}]");
            let id = file.block(code, &field)?;
            let def = file.registry.def(id).expect("registered ground");
            // The plants of a fluid belong to the aquatic list.
            if !def.supports() {
                return Err(file.invalid(format!(
                    "{field}: {code} cannot support plants"
                )));
            }
            ground.push(id);
        }
        let mut plants = Vec::with_capacity(self.plants.len());
        for (i, rule) in self.plants.into_iter().enumerate() {
            let field = format!("{path}.plants[{i}]");
            let plant = file.plant(
                &rule.block,
                rule.fallback.as_deref(),
                rule.stack,
                &field,
            )?;
            if let Weight::Constant(value) = rule.weight
                && (!value.is_finite() || value < 0.)
            {
                return Err(file.invalid(format!(
                    "{field}.weight must be finite and nonnegative"
                )));
            }
            plants.push((plant, rule.weight));
        }
        let understory = self
            .understory
            .map(|ferns| ferns.resolve(file, &path))
            .transpose()?;
        let mut flowers = Vec::with_capacity(self.flowers.len());
        for (i, rule) in self.flowers.into_iter().enumerate() {
            let field = format!("{path}.flowers[{i}]");
            let plant = file.plant(
                &rule.block,
                rule.fallback.as_deref(),
                None,
                &field,
            )?;
            flowers.push(
                rule.resolve(plant).map_err(|reason| {
                    file.invalid(format!("{field}.{reason}"))
                })?,
            );
        }
        Ok(Community::builder()
            .ground(ground.into_boxed_slice())
            .climate(self.climate)
            .cover(self.cover)
            .plants(plants.into_boxed_slice())
            .understory(understory)
            .flowers(flowers.into_boxed_slice())
            .build())
    }
}

impl Ferns<WeightedBlock<f32>> {
    /// Pre-sum the constant understory weights once, preserving zero-width intervals.
    fn resolve(
        self,
        file: &ConfigFile<'_>,
        path: &str,
    ) -> Result<Ferns, WorldGenError> {
        let mut blocks = Vec::with_capacity(self.blocks.len());
        let mut cumulative = 0.;
        for (i, rule) in self.blocks.into_iter().enumerate() {
            let field = format!("{path}.understory.blocks[{i}]");
            if !rule.weight.is_finite() || rule.weight < 0. {
                return Err(file.invalid(format!(
                    "{field}.weight must be finite and nonnegative"
                )));
            }
            cumulative += f64::from(rule.weight);
            blocks.push((
                file.plant(
                    &rule.block,
                    rule.fallback.as_deref(),
                    rule.stack,
                    &field,
                )?,
                cumulative,
            ));
        }
        Ok(Ferns {
            min_forest: self.min_forest,
            share: self.share,
            blocks,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use voxelith_core::BlockRegistry;

    /// Decimal limits must reach full or zero membership even at extreme hash draws.
    #[test]
    fn fade_endpoints_are_exact() {
        let gate = ClimateGate::builder()
            .min_rain(0.6)
            .max_forest(0.75)
            .build();
        let mut site = Surface::builder()
            .y(voxelith_core::SEA_LEVEL)
            .temperature(15.)
            .rainfall(0.625)
            .forest(0.)
            .build();
        let last = 1. - f64::EPSILON;
        assert!(gate.contains_faded(&site, last));
        site.rainfall = 1.;
        site.forest = 0.725;
        assert!(gate.contains_faded(&site, 0.));
        site.forest = 0.775;
        assert!(!gate.contains_faded(&site, last));
        site.rainfall = 0.;
        site.forest = 1.;
        assert!(ClimateGate::default().contains_faded(&site, last));
    }

    /// A pack can reuse one lower half with different short forms or none at all.
    #[test]
    fn fallbacks_belong_to_individual_entries() {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let registry = crate::tests::Bundled::pack().blocks.clone();
        let file = ConfigFile {
            file: root.join("base/worldgen/vegetation.json"),
            registry: &registry,
        };
        let code = "base:flower-lupine-lower";
        let alternatives =
            [Some("base:flower-daisy"), None, Some("base:flower-poppy")];
        for (i, alternative) in alternatives.into_iter().enumerate() {
            let plant = file
                .plant(code, alternative, None, &format!("flowers[{i}]"))
                .unwrap();
            assert_eq!(
                plant.fallback,
                alternative.map(|alt| registry.id(alt).unwrap())
            );
        }
    }

    /// Curves clamp outside their domain and interpolate each segment independently.
    #[test]
    fn vegetation_curves_clamp_and_interpolate() {
        let curve = Curve(vec![(0.1, 6.), (0.5, 2.), (0.8, 5.)]);
        for (x, y) in [(-1., 6.), (0.3, 4.), (0.5, 2.), (0.6, 3.), (1., 5.)] {
            assert!((curve.at(x) - y).abs() < 1e-5, "at {x}");
        }
        assert!((Curve(vec![(0.5, 3.)]).at(0.1) - 3.).abs() < 1e-5);
    }
}
