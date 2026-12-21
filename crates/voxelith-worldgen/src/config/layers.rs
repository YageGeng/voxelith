use std::collections::HashMap;

use serde::Deserialize;
use typed_builder::TypedBuilder;
use voxelith_core::BlockId;

use super::{ConfigFile, WorldGenError};

/// Keep the allowed surfaces explicit so a custom beach or lakebed need not accept items.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scatter<T> {
    pub stones: T,
    pub sticks: T,
    pub ground: Vec<T>,
}

/// Only the unripe bush belongs to terrain generation. Ripening is seasonal.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Forage<T> {
    pub blueberry: T,
    pub bolete: T,
}

#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct BlockLayers {
    pub layers: Vec<BlockLayer>,
    pub grass: HashMap<BlockId, BlockId>,
    // Packs without loose items can omit the entire placement rule.
    #[builder(default)]
    pub scatter: Option<Scatter<BlockId>>,
    // Keep forage independent of loose items for packs that provide only one.
    #[builder(default)]
    pub forage: Option<Forage<BlockId>>,
    pub beach: BlockId,
    pub lakebed: BlockId,
    pub oceanbed: BlockId,
    pub ice: BlockId,
    // Seasonal ice and snow are overlays, independent of permanent glacier ice.
    pub lake_ice: BlockId,
    pub snow_layers:
        [BlockId; crate::EnvironmentModel::MAX_SNOW_LAYERS as usize],
    pub fresh_water: BlockId,
    pub salt_water: BlockId,
    // The generator does not retain the registry. Classify both body cells at load.
    pub spawn_passable: Box<[bool]>,
}

#[derive(Debug, Clone)]
pub(crate) struct BlockLayer {
    pub gate: LayerGate,
    pub block: LayerBlock,
    pub thickness: u8,
}

#[derive(Debug, Clone)]
pub(crate) enum LayerBlock {
    Single(BlockId),
    ByFertility(Vec<(f32, BlockId)>),
}

#[derive(Debug, Copy, Clone, TypedBuilder)]
pub(crate) struct LayerGate {
    #[builder(default = f32::NEG_INFINITY)]
    pub min_temp: f32,
    #[builder(default = f32::INFINITY)]
    pub max_temp: f32,
    #[builder(default = f32::NEG_INFINITY)]
    pub min_rain: f32,
    #[builder(default = f32::INFINITY)]
    pub max_rain: f32,
    #[builder(default = f32::NEG_INFINITY)]
    pub min_fertility: f32,
    #[builder(default = f32::INFINITY)]
    pub max_fertility: f32,
    #[builder(default = i32::MIN)]
    pub min_y: i32,
    #[builder(default = i32::MAX)]
    pub max_y: i32,
}

#[derive(Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
struct LayersFile {
    layers: Vec<LayerRule>,
    grass: HashMap<String, String>,
    #[builder(default)]
    scatter: Option<Scatter<String>>,
    // Older terrain packs can omit both plants.
    #[builder(default)]
    forage: Option<Forage<String>>,
    beach: String,
    lakebed: String,
    oceanbed: String,
    ice: String,
    lake_ice: String,
    snow_layers: [String; crate::EnvironmentModel::MAX_SNOW_LAYERS as usize],
    fresh_water: String,
    salt_water: String,
}

// Keep the gate fields inline because serde flatten cannot deny unknown keys.
#[derive(Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
struct LayerRule {
    name: String,
    #[builder(default)]
    min_temp: Option<f32>,
    #[builder(default)]
    max_temp: Option<f32>,
    #[builder(default)]
    min_rain: Option<f32>,
    #[builder(default)]
    max_rain: Option<f32>,
    #[builder(default)]
    min_fertility: Option<f32>,
    #[builder(default)]
    max_fertility: Option<f32>,
    #[builder(default)]
    min_y: Option<i32>,
    #[builder(default)]
    max_y: Option<i32>,
    #[builder(default)]
    block: Option<String>,
    #[builder(default)]
    by_fertility: Option<Vec<FertilityRule>>,
    thickness: u8,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FertilityRule {
    min_fertility: f32,
    block: String,
}

impl TryFrom<&LayerRule> for LayerGate {
    type Error = &'static str;

    /// Reject reversed bounds and out-of-domain thresholds before applying defaults.
    fn try_from(rule: &LayerRule) -> Result<Self, Self::Error> {
        let defaults = LayerGate::builder().build();
        let gate = LayerGate::builder()
            .min_temp(rule.min_temp.unwrap_or(defaults.min_temp))
            .max_temp(rule.max_temp.unwrap_or(defaults.max_temp))
            .min_rain(rule.min_rain.unwrap_or(defaults.min_rain))
            .max_rain(rule.max_rain.unwrap_or(defaults.max_rain))
            .min_fertility(rule.min_fertility.unwrap_or(defaults.min_fertility))
            .max_fertility(rule.max_fertility.unwrap_or(defaults.max_fertility))
            .min_y(rule.min_y.unwrap_or(defaults.min_y))
            .max_y(rule.max_y.unwrap_or(defaults.max_y))
            .build();
        if gate.min_temp > gate.max_temp || gate.min_y > gate.max_y {
            return Err("min_temp/max_temp and min_y/max_y must be ordered");
        }
        if gate.min_rain > gate.max_rain
            || gate.min_fertility > gate.max_fertility
            || [
                rule.min_rain,
                rule.max_rain,
                rule.min_fertility,
                rule.max_fertility,
            ]
            .into_iter()
            .flatten()
            .any(|v| !(0.0..=1.0).contains(&v))
        {
            return Err(
                "rain and fertility limits must be ordered within 0..=1",
            );
        }
        Ok(gate)
    }
}

impl ConfigFile<'_> {
    /// Keep layer priority in file order and resolve both sides of each grass mapping.
    pub(super) fn layers(&self) -> Result<BlockLayers, WorldGenError> {
        let data: LayersFile = self.read()?;
        let layers = data
            .layers
            .into_iter()
            .enumerate()
            .map(|(i, rule)| self.layer(i, rule))
            .collect::<Result<Vec<_>, _>>()?;
        let mut grass = HashMap::with_capacity(data.grass.len());
        for (soil, surface) in data.grass {
            // Keep the map key and array indices in reference diagnostics.
            let path = format!("grass[{soil}]");
            grass.insert(
                self.block(&soil, &path)?,
                self.block(&surface, &path)?,
            );
        }
        // Resolve every configured depth before starting any environment workers.
        let mut snow_layers =
            [BlockId::AIR; crate::EnvironmentModel::MAX_SNOW_LAYERS as usize];
        for (i, (id, code)) in
            snow_layers.iter_mut().zip(data.snow_layers).enumerate()
        {
            *id = self.block(&code, &format!("snow_layers[{i}]"))?;
        }
        // Resolve both item IDs and their substrate whitelist before generation.
        let scatter = match data.scatter {
            Some(rule) => Some(Scatter {
                stones: self.block(&rule.stones, "scatter.stones")?,
                sticks: self.block(&rule.sticks, "scatter.sticks")?,
                ground: rule
                    .ground
                    .iter()
                    .enumerate()
                    .map(|(i, code)| {
                        self.block(code, &format!("scatter.ground[{i}]"))
                    })
                    .collect::<Result<_, _>>()?,
            }),
            None => None,
        };
        // Resolve plant IDs once, alongside the substrate and water mappings.
        let forage = match data.forage {
            Some(rule) => Some(Forage {
                blueberry: self.block(&rule.blueberry, "forage.blueberry")?,
                bolete: self.block(&rule.bolete, "forage.bolete")?,
            }),
            None => None,
        };
        // Built-in air is not marked replaceable. Only harmless decorations
        // may share its spawn clearance, even when a pack changes their IDs.
        let spawn_passable = self
            .registry
            .iter()
            .map(|(id, def)| {
                id == BlockId::AIR
                    || (!def.solid && def.replaceable && !def.fluid)
            })
            .collect();
        Ok(BlockLayers::builder()
            .spawn_passable(spawn_passable)
            .forage(forage)
            .scatter(scatter)
            .lake_ice(self.block(&data.lake_ice, "lake_ice")?)
            .snow_layers(snow_layers)
            .layers(layers)
            .grass(grass)
            .beach(self.block(&data.beach, "beach")?)
            .lakebed(self.block(&data.lakebed, "lakebed")?)
            .oceanbed(self.block(&data.oceanbed, "oceanbed")?)
            .ice(self.block(&data.ice, "ice")?)
            .fresh_water(self.block(&data.fresh_water, "fresh_water")?)
            .salt_water(self.block(&data.salt_water, "salt_water")?)
            .build())
    }

    /// Resolve exactly one material selector and retain the rule name for diagnostics.
    fn layer(
        &self,
        i: usize,
        rule: LayerRule,
    ) -> Result<BlockLayer, WorldGenError> {
        let invalid = |reason: &str| {
            self.invalid(format!("layers[{i}] ({}): {reason}", rule.name))
        };
        if rule.thickness == 0 {
            return Err(invalid("thickness must be positive"));
        }
        let gate = LayerGate::try_from(&rule).map_err(invalid)?;
        let block = match (rule.block, rule.by_fertility) {
            // Report the original JSON position before fertility tiers are sorted.
            (Some(code), None) => LayerBlock::Single(
                self.block(&code, &format!("layers[{i}].block"))?,
            ),
            (None, Some(options)) if !options.is_empty() => {
                let mut choices = Vec::with_capacity(options.len());
                for (j, option) in options.into_iter().enumerate() {
                    if !(0.0..=1.0).contains(&option.min_fertility) {
                        return Err(invalid(
                            "by_fertility min_fertility must be in 0..=1",
                        ));
                    }
                    choices.push((
                        option.min_fertility,
                        self.block(
                            &option.block,
                            &format!("layers[{i}].by_fertility[{j}].block"),
                        )?,
                    ));
                }
                // First match wins, with file order breaking ties.
                choices.sort_by(|a, b| b.0.total_cmp(&a.0));
                LayerBlock::ByFertility(choices)
            },
            _ => {
                return Err(invalid(
                    "expected exactly one block or nonempty by_fertility",
                ));
            },
        };
        Ok(BlockLayer {
            gate,
            block,
            thickness: rule.thickness,
        })
    }
}
