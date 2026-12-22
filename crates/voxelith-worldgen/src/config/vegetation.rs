//! Ground vegetation rules and block resolution for the last column pass.
use std::sync::Arc;

use serde::Deserialize;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockAttachments, BlockId, BlockRegistry, BlockSupport};

use super::{ClimateRange, ConfigFile, WorldGenError};
use crate::column::Surface;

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
    /// Interpolate the enclosing segment, clamping beyond either end of the table.
    pub(crate) fn at(&self, x: f32) -> f32 {
        for &[(left, a), (right, b)] in self.0.array_windows() {
            if x <= right {
                let t = ((x - left) / (right - left)).max(0.);
                return a + (b - a) * t;
            }
        }
        self.0.last().expect("nonempty curve").1
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Cover {
    pub rain: Curve,
    // A community without a forest adjustment keeps its full cover.
    #[serde(default)]
    pub forest_penalty: f32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Ferns<B = (Plant, f64)> {
    pub min_forest: f32,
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
    // Flowers use their own patch density and understory draws are pre-summed.
    #[builder(default = Weight::Constant(1.))]
    pub weight: Weight,
}

#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct Flower {
    pub plant: Plant,
    pub climate: ClimateRange,
    pub patch: f64,
    pub cover: f64,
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
    pub name: String,
    pub ground: Box<[BlockId]>,
    pub climate: ClimateGate,
    pub cover: Cover,
    pub plants: Box<[Plant]>,
    #[builder(default)]
    pub understory: Option<Ferns>,
    pub flowers: Box<[F]>,
}

#[derive(Debug, Clone)]
pub(crate) struct Vegetation<F = Flower> {
    pub communities: Box<[Community<F>]>,
    // All palettes and seeded worlds share just the placement lookups.
    pub blocks: Arc<PlantBlocks>,
}

/// Share the core attachment table and only scan fluids named as community ground.
#[derive(Debug)]
pub(crate) struct PlantBlocks {
    attachments: Arc<BlockAttachments>,
    fluid_ground: Box<[bool]>,
}

impl PlantBlocks {
    /// Filter fluids at load time so an unplantable ocean costs one lookup at its bed.
    fn new(registry: &BlockRegistry, communities: &[Community]) -> Self {
        let mut fluid_ground = vec![false; registry.len()];
        for &ground in communities.iter().flat_map(|c| &c.ground) {
            if registry.def(ground).is_some_and(|def| def.fluid) {
                *fluid_ground
                    .get_mut(usize::from(ground.0))
                    .expect("registered ground") = true;
            }
        }
        Self {
            attachments: Arc::clone(registry.attachments()),
            fluid_ground: fluid_ground.into_boxed_slice(),
        }
    }

    /// Reject obstructions and fluids for which the pack has no surface community.
    pub(crate) fn accepts_fluid(&self, id: BlockId) -> bool {
        self.fluid_ground.get(usize::from(id.0)) == Some(&true)
    }

    /// Generated terrain has no buried plants until the first seasonal pass.
    pub(crate) fn is_attached(
        &self,
        block: BlockId,
        below: BlockId,
        above: Option<BlockId>,
    ) -> bool {
        self.attachments.is_attached(block, below.into(), above)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VegetationFile {
    communities: Vec<CommunityRule>,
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
    min_rain: f32,
    patch: f64,
    cover: f64,
    density: f64,
}

impl FlowerRule {
    /// Validate flower gates before they become divisors and quantiles at seeding.
    fn resolve(self, plant: Plant) -> Result<Flower, &'static str> {
        let climate = ClimateRange::builder()
            .min_temp(self.min_temp)
            .max_temp(self.max_temp)
            .min_rain(self.min_rain)
            .build();
        // Keep rain errors on their own field instead of blaming temperature.
        if climate.min_temp > climate.max_temp {
            return Err("min_temp/max_temp must be ordered");
        }
        if !(0.0..=1.0).contains(&climate.min_rain) {
            return Err("min_rain must be in 0..=1");
        }
        // Sub-block divisors can push world coordinates outside the noise lattice.
        if !self.patch.is_finite() || self.patch < 1. {
            return Err("patch must be finite and at least one block");
        }
        if !(0.0..=1.0).contains(&self.cover) {
            return Err("cover must be in 0..=1");
        }
        if !(0.0..=1.0).contains(&self.density) {
            return Err("density must be in 0..=1");
        }
        Ok(Flower::builder()
            .plant(plant)
            .climate(climate)
            .patch(self.patch)
            .cover(self.cover)
            .density(self.density)
            .build())
    }
}

impl ConfigFile<'_> {
    /// Validate the root and its optional single-block replacement before placement.
    fn plant(
        &self,
        code: &str,
        fallback: Option<&str>,
        stack: Option<(u8, u8)>,
        path: &str,
    ) -> Result<Plant, WorldGenError> {
        // All three kinds of vegetation references use the pack's typed lookup.
        let block = self.block(code, &format!("{path}.block"))?;
        let def = self.registry.def(block).expect("registered plant");
        // Cacti and pads use boxes with an explicit substrate whitelist.
        if def.lower.is_some()
            || (!def.shape.is_cross()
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
            || (def.upper.is_some() && stack.1 > 1)
        {
            return Err(self.invalid(format!(
                "{path}.stack must be positive, ordered and [1, 1] for pairs"
            )));
        }
        let fallback = if let Some(short) = fallback {
            let path = format!("{path}.fallback");
            if def.upper.is_none() {
                return Err(
                    self.invalid(format!("{path}: {code} has no upper half"))
                );
            }
            let id = self.block(short, &path)?;
            let alt = self.registry.def(id).expect("registered fallback");
            if !alt.shape.is_cross()
                || alt.upper.is_some()
                || alt.lower.is_some()
            {
                return Err(self.invalid(format!(
                    "{path}: {short} must be a single cross block"
                )));
            }
            Some(id)
        } else {
            None
        };
        Ok(Plant::builder()
            .block(block)
            .upper(def.upper)
            .stack(stack)
            .fallback(fallback)
            .build())
    }

    /// Resolve palettes first so only their plant IDs need attachment rules.
    pub(super) fn vegetation(&self) -> Result<Vegetation, WorldGenError> {
        let data: VegetationFile = self.read()?;
        let communities: Box<[_]> = data
            .communities
            .into_iter()
            .enumerate()
            .map(|(i, rule)| rule.resolve(self, i))
            .collect::<Result<_, _>>()?;
        let blocks = Arc::new(PlantBlocks::new(self.registry, &communities));
        Ok(Vegetation {
            communities,
            blocks,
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
        if self.cover.rain.0.iter().any(|&(_, y)| y > 1.) {
            return Err(invalid("cover.rain values must be in 0..=1"));
        }
        if !(0.0..=1.0).contains(&self.cover.forest_penalty) {
            return Err(invalid("cover.forest_penalty must be in 0..=1"));
        }
        let mut ground = Vec::with_capacity(self.ground.len());
        for (i, code) in self.ground.iter().enumerate() {
            let field = format!("{path}.ground[{i}]");
            let id = file.block(code, &field)?;
            let def = file.registry.def(id).expect("registered ground");
            // A fluid can host whitelist-based plants even without a solid face.
            if !def.supports() && !def.fluid {
                return Err(file.invalid(format!(
                    "{field}: {code} cannot support plants"
                )));
            }
            ground.push(id);
        }
        let mut plants = Vec::with_capacity(self.plants.len());
        for (i, rule) in self.plants.into_iter().enumerate() {
            let field = format!("{path}.plants[{i}]");
            let mut plant = file.plant(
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
            plant.weight = rule.weight;
            plants.push(plant);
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
            .name(self.name)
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
        if !(0.0..=1.0).contains(&self.min_forest) {
            return Err(file.invalid(format!(
                "{path}.understory.min_forest must be in 0..=1"
            )));
        }
        if self.share.0.iter().any(|&(_, y)| y > 1.) {
            return Err(file.invalid(format!(
                "{path}.understory.share values must be in 0..=1"
            )));
        }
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
    use std::{collections::HashSet, path::Path};
    use voxelith_core::{BlockRegistry, Content};

    /// A partial palette must not let an orphan upper half rest on ordinary rock.
    #[test]
    fn negotiated_upper_keeps_its_pair_rule_without_a_lower_id() {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let registry = Content::load(root)
            .unwrap()
            .blocks
            .reordered(
                &["core:air", "base:granite", "base:reed-upper"]
                    .map(String::from),
            )
            .unwrap();
        let rock = registry.id("base:granite").unwrap();
        let reed = registry.id("base:reed-upper").unwrap();
        let rule: CommunityRule = serde_json::from_value(serde_json::json!({
            "name":"test", "ground":["base:granite"], "cover":{"rain":[[0,1]]},
            "plants":[{"block":"base:reed-upper","weight":1}]
        }))
        .unwrap();
        let file = ConfigFile {
            file: root.join("base/worldgen/vegetation.json"),
            registry: &registry,
        };
        let blocks =
            PlantBlocks::new(&registry, &[rule.resolve(&file, 0).unwrap()]);
        assert!(!registry.is_attached(reed, rock.into(), None));
        assert_eq!(
            blocks.is_attached(reed, rock, None),
            registry.is_attached(reed, rock.into(), None)
        );
    }

    /// Compare every resolved plant, upper and fallback against all possible neighbours.
    #[test]
    fn precomputed_attachments_match_registry() {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let registry = Content::load(root).unwrap().blocks;
        let rules = ConfigFile {
            file: root.join("base/worldgen/vegetation.json"),
            registry: &registry,
        }
        .vegetation()
        .unwrap();
        // Enumerate independently so the compiler cannot hide a skipped palette.
        let mut ids = HashSet::new();
        for community in &rules.communities {
            let understory = community
                .understory
                .iter()
                .flat_map(|ferns| &ferns.blocks)
                .map(|(plant, _)| plant);
            for plant in community
                .plants
                .iter()
                .chain(understory)
                .chain(community.flowers.iter().map(|flower| &flower.plant))
            {
                ids.insert(plant.block);
                ids.extend(plant.upper);
                ids.extend(plant.fallback);
            }
        }
        assert!(!ids.is_empty());
        for (below, def) in registry.iter() {
            // Include air, ordinary ground, fluids, ice and the lower halves
            // themselves so an upper cannot accidentally use generic support.
            let hosts_plants = def.fluid
                && rules.communities.iter().any(|c| c.ground.contains(&below));
            assert_eq!(
                rules.blocks.accepts_fluid(below),
                hosts_plants,
                "{}",
                def.code
            );
            for &plant in &ids {
                assert_eq!(
                    rules.blocks.is_attached(plant, below, None),
                    registry.is_attached(plant, below.into(), None),
                    "{} on {}",
                    registry.def(plant).unwrap().code,
                    def.code
                );
            }
        }
        eprintln!("{} plant IDs × {} substrates", ids.len(), registry.len());
    }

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
            .oceanicity(0.)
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
        let registry = Content::load(root).unwrap().blocks;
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
