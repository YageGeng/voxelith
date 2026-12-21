//! Ground vegetation rules and block resolution for the last column pass.
use serde::Deserialize;
use typed_builder::TypedBuilder;
use voxelith_core::BlockId;

use super::{ClimateRange, ConfigFile, WorldGenError};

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

/// Resolve placement data per entry so even repeated roots retain their own fallback.
#[derive(Debug, Clone, Copy, TypedBuilder)]
pub(crate) struct Plant {
    pub block: BlockId,
    #[builder(default)]
    pub upper: Option<BlockId>,
    #[builder(default)]
    pub fallback: Option<BlockId>,
}

#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct Flower {
    pub plant: Plant,
    pub climate: ClimateRange,
    pub patch: f64,
    pub cover: f64,
    pub density: f64,
}

#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct Vegetation<F = Flower> {
    pub ground: Vec<BlockId>,
    pub cover: Cover,
    pub grass: Vec<(Plant, Curve)>,
    pub ferns: Ferns,
    pub flowers: Vec<F>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VegetationFile {
    ground: Vec<String>,
    cover: Cover,
    grass: Vec<WeightedBlock<Curve>>,
    ferns: Ferns<WeightedBlock<f32>>,
    flowers: Vec<FlowerRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WeightedBlock<W> {
    block: String,
    fallback: Option<String>,
    weight: W,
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
        path: &str,
    ) -> Result<Plant, WorldGenError> {
        // All three kinds of vegetation references use the pack's typed lookup.
        let block = self.block(code, &format!("{path}.block"))?;
        let def = self.registry.def(block).expect("registered plant");
        // An upper half is also a cross, but must never be picked as a root.
        if !def.shape.is_cross() || def.lower.is_some() {
            return Err(self.invalid(format!(
                "{path}.block: {code} must be a single or lower cross block"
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
            .fallback(fallback)
            .build())
    }

    /// Resolve each palette in file order so flower priority and weighted draws are stable.
    pub(super) fn vegetation(&self) -> Result<Vegetation, WorldGenError> {
        let data: VegetationFile = self.read()?;
        // Curve already rejects negative ordinates. Only these two curves
        // represent probabilities, while relative grass weights may exceed one.
        for (path, curve) in [
            ("cover.rain", &data.cover.rain),
            ("ferns.share", &data.ferns.share),
        ] {
            if curve.0.iter().any(|&(_, y)| y > 1.) {
                return Err(
                    self.invalid(format!("{path} values must be in 0..=1"))
                );
            }
        }
        if !(0.0..=1.0).contains(&data.cover.forest_penalty) {
            return Err(self.invalid("cover.forest_penalty must be in 0..=1"));
        }
        if !(0.0..=1.0).contains(&data.ferns.min_forest) {
            return Err(self.invalid("ferns.min_forest must be in 0..=1"));
        }
        let mut ground = Vec::with_capacity(data.ground.len());
        for (i, code) in data.ground.iter().enumerate() {
            let path = format!("ground[{i}]");
            let id = self.block(code, &path)?;
            let def = self.registry.def(id).expect("registered ground");
            if !def.supports() {
                return Err(self
                    .invalid(format!("{path}: {code} cannot support plants")));
            }
            ground.push(id);
        }

        let mut grass = Vec::with_capacity(data.grass.len());
        for (i, rule) in data.grass.into_iter().enumerate() {
            grass.push((
                self.plant(
                    &rule.block,
                    rule.fallback.as_deref(),
                    &format!("grass[{i}]"),
                )?,
                rule.weight,
            ));
        }
        let mut blocks = Vec::with_capacity(data.ferns.blocks.len());
        // Fern weights never vary by cell. Accumulate in the original f64
        // draw precision and retain zero-width entries for reference checks.
        let mut cumulative = 0.;
        for (i, rule) in data.ferns.blocks.into_iter().enumerate() {
            if !rule.weight.is_finite() || rule.weight < 0. {
                return Err(self.invalid(format!(
                    "ferns.blocks[{i}].weight must be finite and nonnegative"
                )));
            }
            cumulative += f64::from(rule.weight);
            blocks.push((
                self.plant(
                    &rule.block,
                    rule.fallback.as_deref(),
                    &format!("ferns.blocks[{i}]"),
                )?,
                cumulative,
            ));
        }
        let mut flowers = Vec::with_capacity(data.flowers.len());
        for (i, rule) in data.flowers.into_iter().enumerate() {
            let plant = self.plant(
                &rule.block,
                rule.fallback.as_deref(),
                &format!("flowers[{i}]"),
            )?;
            flowers.push(rule.resolve(plant).map_err(|reason| {
                self.invalid(format!("flowers[{i}].{reason}"))
            })?);
        }
        Ok(Vegetation::builder()
            .ground(ground)
            .cover(data.cover)
            .grass(grass)
            .ferns(Ferns {
                min_forest: data.ferns.min_forest,
                share: data.ferns.share,
                blocks,
            })
            .flowers(flowers)
            .build())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use voxelith_core::{BlockRegistry, Content};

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
                .plant(code, alternative, &format!("flowers[{i}]"))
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
