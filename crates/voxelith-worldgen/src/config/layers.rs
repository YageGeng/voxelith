use std::{collections::HashMap, num::NonZeroU8};

use serde::Deserialize;
use typed_builder::TypedBuilder;
use voxelith_core::{Berry, BlockId, WaterUse};

use super::{
    Bed, ConfigFile, Landform, SeaBed, WorldGenError,
    beds::{BedRule, SeaBedRule},
    spawn::{CampGoods, SpawnRules},
};
use crate::seed::PatchSize;

/// Keep the allowed surfaces explicit so a custom beach or lakebed need not accept items.
#[derive(Debug, Clone, Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scatter<T> {
    pub stones: T,
    pub sticks: T,
    // All ground lists are immutable after code resolution.
    pub ground: Box<[T]>,
    // Packs without a sea have no use for shells.
    #[builder(default)]
    pub shells: Option<Shells<T>>,
    /// Whether the stones may lie in water, taken from their block.
    #[serde(skip)]
    pub sinks: bool,
}

/// Shells of equal chance that the sea washes onto some kinds of ground.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Shells<T> {
    pub blocks: Box<[T]>,
    pub ground: Box<[T]>,
}

/// What players can gather, and the ground that it grows on.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Forage<T> {
    pub bolete: T,
    // Packs without a whitelist inherit their grass surfaces.
    #[serde(default)]
    pub ground: Box<[T]>,
    /// The berries of all packs, whose bushes name the climate that they need.
    #[serde(skip)]
    pub berries: Box<[Berry]>,
}

/// Replace the saltwater bed only within the pack's climate and depth limits.
#[derive(Debug, Clone, Copy, Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
pub(crate) struct Shallows<T> {
    pub block: T,
    pub min_temp: f32,
    #[serde(deserialize_with = "ConfigFile::share")]
    pub min_rain: f32,
    pub max_depth: i32,
}

/// A few blocks of a mineral that stick out of dry ground, far apart from each other.
#[derive(Debug, Clone, Copy, Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
pub(crate) struct MineralOutcrop<T> {
    pub block: T,
    /// The coldest annual mean at the ground, since nobody finds it below lasting snow.
    pub min_temp: f32,
    #[serde(deserialize_with = "ConfigFile::share")]
    pub max_rain: f32,
    /// The side of the squares that hold at most one outcrop each.
    pub spacing: i32,
    #[serde(deserialize_with = "ConfigFile::share")]
    pub chance: f64,
    /// The fewest and the most blocks, including those in the ground.
    pub size: [u8; 2],
    /// Whether the mineral only covers the ground, one block at each place.
    #[serde(default)]
    pub crust: bool,
}

/// Another ground that takes the place of the grass in patches of low land.
#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct Deposit {
    /// Lies on top, above the block itself.
    pub top: BlockId,
    pub block: BlockId,
    /// The number of layers with the top.
    pub thickness: u8,
    /// The highest place in blocks above the waterline.
    pub max_rise: u8,
    pub min_temp: f32,
    pub min_rain: f32,
    pub patch: PatchSize,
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
    // Existing packs keep their beach and oceanbed at every depth.
    #[builder(default)]
    pub shallows: Option<Shallows<BlockId>>,
    #[builder(default)]
    pub outcrops: Box<[MineralOutcrop<BlockId>]>,
    pub ice: BlockId,
    // Seasonal ice and snow are overlays, independent of permanent glacier ice.
    pub lake_ice: BlockId,
    pub snow_layers:
        [BlockId; crate::EnvironmentModel::MAX_SNOW_LAYERS as usize],
    pub fresh_water: BlockId,
    pub salt_water: BlockId,
}

/// Everything that one file says about the ground, for the parts of the generator that each
/// of it belongs to.
#[derive(TypedBuilder)]
pub(super) struct Grounds {
    pub(super) layers: BlockLayers,
    pub(super) deposits: Vec<Deposit>,
    pub(super) lakebed: Bed,
    pub(super) seabed: SeaBed,
    pub(super) spawn: SpawnRules,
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

#[derive(Debug, Clone, TypedBuilder)]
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
    pub min_forest: f32,
    // An empty whitelist admits every dominant landform.
    #[builder(default)]
    pub landforms: Box<[u8]>,
    #[builder(default = f32::NEG_INFINITY)]
    pub min_fertility: f32,
    #[builder(default = f32::INFINITY)]
    pub max_fertility: f32,
    #[builder(default = i32::MIN)]
    pub min_y: i32,
    #[builder(default = i32::MAX)]
    pub max_y: i32,
}

/// Serde reads block codes before the loader resolves them to registry IDs.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LayersFile {
    layers: Vec<LayerRule>,
    grass: HashMap<String, String>,
    #[serde(default)]
    deposits: Vec<DepositRule>,
    scatter: Option<Scatter<String>>,
    // Older terrain packs can omit both plants.
    forage: Option<Forage<String>>,
    camp: Option<CampGoods<String>>,
    beach: String,
    lakebed: BedRule,
    oceanbed: SeaBedRule,
    shallows: Option<Shallows<String>>,
    #[serde(default)]
    outcrops: Vec<MineralOutcrop<String>>,
    ice: String,
    lake_ice: String,
    snow_layers: [String; crate::EnvironmentModel::MAX_SNOW_LAYERS as usize],
    fresh_water: String,
    salt_water: String,
}

/// A deposit with its patches as the pack writes it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DepositRule {
    top: String,
    block: String,
    thickness: NonZeroU8,
    max_rise: u8,
    min_temp: f32,
    #[serde(deserialize_with = "ConfigFile::share")]
    min_rain: f32,
    patch: f64,
    cover: f64,
}

// Keep the gate fields inline because serde flatten cannot deny unknown keys.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LayerRule {
    name: String,
    min_temp: Option<f32>,
    max_temp: Option<f32>,
    min_rain: Option<f32>,
    max_rain: Option<f32>,
    min_forest: Option<f32>,
    #[serde(default)]
    landforms: Vec<String>,
    min_fertility: Option<f32>,
    max_fertility: Option<f32>,
    min_y: Option<i32>,
    max_y: Option<i32>,
    block: Option<String>,
    by_fertility: Option<Vec<FertilityRule>>,
    thickness: NonZeroU8,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FertilityRule {
    #[serde(deserialize_with = "ConfigFile::share")]
    min_fertility: f32,
    block: String,
}

impl TryFrom<(&LayerRule, &[Landform])> for LayerGate {
    type Error = String;

    /// Validate thresholds and resolve each code once, preserving its JSON index.
    fn try_from(
        (rule, forms): (&LayerRule, &[Landform]),
    ) -> Result<Self, Self::Error> {
        let landforms = rule
            .landforms
            .iter()
            .enumerate()
            .map(|(i, code)| {
                // The landform loader guarantees all pack indices fit in a byte.
                forms
                    .iter()
                    .position(|form| form.code == *code)
                    .map(|index| index as u8)
                    .ok_or_else(|| {
                        format!("landforms[{i}]: unknown landform {code}")
                    })
            })
            .collect::<Result<_, _>>()?;
        if rule.min_forest.is_some_and(|v| !(0.0..=1.0).contains(&v)) {
            return Err("min_forest must be in 0..=1".into());
        }
        let defaults = LayerGate::builder().build();
        let gate = LayerGate::builder()
            .min_temp(rule.min_temp.unwrap_or(defaults.min_temp))
            .max_temp(rule.max_temp.unwrap_or(defaults.max_temp))
            .min_rain(rule.min_rain.unwrap_or(defaults.min_rain))
            .max_rain(rule.max_rain.unwrap_or(defaults.max_rain))
            .min_forest(rule.min_forest.unwrap_or(defaults.min_forest))
            .landforms(landforms)
            .min_fertility(rule.min_fertility.unwrap_or(defaults.min_fertility))
            .max_fertility(rule.max_fertility.unwrap_or(defaults.max_fertility))
            .min_y(rule.min_y.unwrap_or(defaults.min_y))
            .max_y(rule.max_y.unwrap_or(defaults.max_y))
            .build();
        if gate.min_temp > gate.max_temp || gate.min_y > gate.max_y {
            return Err(
                "min_temp/max_temp and min_y/max_y must be ordered".into()
            );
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
                "rain and fertility limits must be ordered within 0..=1".into(),
            );
        }
        Ok(gate)
    }
}

impl ConfigFile<'_> {
    /// Resolve the whole file, keeping the priority of the layers in its order.
    pub(super) fn layers(
        &self,
        forms: &[Landform],
    ) -> Result<Grounds, WorldGenError> {
        let data: LayersFile = self.read()?;
        let layers = data.layers.into_iter().enumerate();
        let layers = layers
            .map(|(i, rule)| self.layer(i, rule, forms))
            .collect::<Result<Vec<_>, _>>()?;
        let grass = self.grass(data.grass)?;
        let snow_layers = self.snow_layers(&data.snow_layers)?;
        let scatter = data.scatter.map(|rule| self.scatter(rule));
        let forage = data.forage.map(|rule| self.forage(&rule, &grass));
        let shallows = data.shallows.map(|rule| self.shallows(rule));
        self.fits("outcrops", data.outcrops.len())?;
        let outcrops = data.outcrops.iter().enumerate();
        let outcrops = outcrops
            .map(|(i, rule)| self.outcrop(&format!("outcrops[{i}]"), rule));
        let layers = BlockLayers::builder()
            .layers(layers)
            .grass(grass)
            .snow_layers(snow_layers)
            .scatter(scatter.transpose()?)
            .forage(forage.transpose()?)
            .shallows(shallows.transpose()?)
            .outcrops(outcrops.collect::<Result<_, _>>()?)
            .beach(self.block(&data.beach, "beach")?)
            .ice(self.block(&data.ice, "ice")?)
            .lake_ice(self.block(&data.lake_ice, "lake_ice")?)
            .fresh_water(self.block(&data.fresh_water, "fresh_water")?)
            .salt_water(self.block(&data.salt_water, "salt_water")?)
            .build();
        self.fits("deposits", data.deposits.len())?;
        let deposits = data.deposits.iter().enumerate();
        let deposits = deposits
            .map(|(i, rule)| self.deposit(&format!("deposits[{i}]"), rule));
        Ok(Grounds::builder()
            .layers(layers)
            .deposits(deposits.collect::<Result<_, _>>()?)
            .lakebed(self.bed("lakebed", data.lakebed)?)
            .seabed(self.seabed(data.oceanbed)?)
            .spawn(self.spawn(data.camp)?)
            .build())
    }

    /// Resolve both sides of each grass mapping.
    fn grass(
        &self,
        rules: HashMap<String, String>,
    ) -> Result<HashMap<BlockId, BlockId>, WorldGenError> {
        let pair = |(soil, surface): (String, String)| {
            // Keep the map key in reference diagnostics.
            let path = format!("grass[{soil}]");
            Ok((self.block(&soil, &path)?, self.block(&surface, &path)?))
        };
        rules.into_iter().map(pair).collect()
    }

    /// Resolve every configured depth before starting any environment workers.
    fn snow_layers(
        &self,
        codes: &[String; crate::EnvironmentModel::MAX_SNOW_LAYERS as usize],
    ) -> Result<
        [BlockId; crate::EnvironmentModel::MAX_SNOW_LAYERS as usize],
        WorldGenError,
    > {
        let mut layers =
            [BlockId::AIR; crate::EnvironmentModel::MAX_SNOW_LAYERS as usize];
        for (i, (id, code)) in layers.iter_mut().zip(codes).enumerate() {
            *id = self.block(code, &format!("snow_layers[{i}]"))?;
        }
        Ok(layers)
    }

    /// Resolve the loose items and the ground that they lie on.
    fn scatter(
        &self,
        rule: Scatter<String>,
    ) -> Result<Scatter<BlockId>, WorldGenError> {
        let stones = self.block(&rule.stones, "scatter.stones")?;
        let def = self.registry.def(stones);
        let shells = rule.shells.map(|rule| self.shells(&rule));
        Ok(Scatter::builder()
            .stones(stones)
            .sticks(self.block(&rule.sticks, "scatter.sticks")?)
            .ground(self.blocks(&rule.ground, "scatter.ground")?)
            .shells(shells.transpose()?)
            .sinks(def.is_some_and(|def| def.water != WaterUse::Displaces))
            .build())
    }

    /// Resolve the mushrooms, and find the berries of all packs.
    fn forage(
        &self,
        rule: &Forage<String>,
        grass: &HashMap<BlockId, BlockId>,
    ) -> Result<Forage<BlockId>, WorldGenError> {
        let blocks = self.registry.iter();
        let berries = blocks.filter_map(|(id, def)| {
            def.berry().filter(|berry| berry.green == id)
        });
        Ok(Forage {
            bolete: self.block(&rule.bolete, "forage.bolete")?,
            // Preserve the old grass-only fallback for packs without explicit soils.
            ground: if rule.ground.is_empty() {
                grass.values().copied().collect()
            } else {
                self.blocks(&rule.ground, "forage.ground")?
            },
            berries: berries.cloned().collect(),
        })
    }

    /// Resolve both blocks of a deposit and the size of its patches.
    fn deposit(
        &self,
        path: &str,
        rule: &DepositRule,
    ) -> Result<Deposit, WorldGenError> {
        if !rule.min_temp.is_finite() {
            return Err(self.invalid(format!("{path}.min_temp must be finite")));
        }
        Ok(Deposit::builder()
            .top(self.block(&rule.top, &format!("{path}.top"))?)
            .block(self.block(&rule.block, &format!("{path}.block"))?)
            .thickness(rule.thickness.get())
            .max_rise(rule.max_rise)
            .min_temp(rule.min_temp)
            .min_rain(rule.min_rain)
            .patch(self.patch(path, (rule.patch, rule.cover))?)
            .build())
    }

    /// Resolve the shells, which lie in the water as well as on the beach.
    fn shells(
        &self,
        rule: &Shells<String>,
    ) -> Result<Shells<BlockId>, WorldGenError> {
        let path = "scatter.shells.blocks";
        let blocks = self.blocks(&rule.blocks, path)?;
        if blocks.is_empty() {
            return Err(self.invalid(format!("{path} must not be empty")));
        }
        for (i, &id) in blocks.iter().enumerate() {
            let def = self.registry.def(id).expect("registered shell");
            if def.water != WaterUse::Holds {
                return Err(self.invalid(format!(
                    "{path}[{i}]: {} must hold water",
                    def.code
                )));
            }
        }
        Ok(Shells {
            blocks,
            ground: self.blocks(&rule.ground, "scatter.shells.ground")?,
        })
    }

    /// Reject unusable shallow-water limits and resolve the alternative bed material.
    fn shallows(
        &self,
        rule: Shallows<String>,
    ) -> Result<Shallows<BlockId>, WorldGenError> {
        if !rule.min_temp.is_finite() {
            return Err(self.invalid("shallows.min_temp must be finite"));
        }
        if rule.max_depth <= 0 {
            return Err(self.invalid("shallows.max_depth must be positive"));
        }
        Ok(Shallows::builder()
            .block(self.block(&rule.block, "shallows.block")?)
            .min_temp(rule.min_temp)
            .min_rain(rule.min_rain)
            .max_depth(rule.max_depth)
            .build())
    }

    /// Resolve the mineral and reject outcrops that no column could hold.
    fn outcrop(
        &self,
        path: &str,
        rule: &MineralOutcrop<String>,
    ) -> Result<MineralOutcrop<BlockId>, WorldGenError> {
        if !rule.min_temp.is_finite() {
            return Err(self.invalid(format!("{path}.min_temp must be finite")));
        }
        if rule.spacing <= 0 {
            return Err(
                self.invalid(format!("{path}.spacing must be positive"))
            );
        }
        let [min, max] = rule.size;
        let most = MineralOutcrop::<BlockId>::cells(rule.crust).len();
        if min == 0 || min > max || usize::from(max) > most {
            return Err(self.invalid(format!(
                "{path}.size must be ordered within 1..={most}"
            )));
        }
        Ok(MineralOutcrop::builder()
            .block(self.block(&rule.block, &format!("{path}.block"))?)
            .min_temp(rule.min_temp)
            .max_rain(rule.max_rain)
            .spacing(rule.spacing)
            .chance(rule.chance)
            .size(rule.size)
            .crust(rule.crust)
            .build())
    }

    /// Resolve exactly one material selector and retain the rule name for diagnostics.
    fn layer(
        &self,
        i: usize,
        rule: LayerRule,
        forms: &[Landform],
    ) -> Result<BlockLayer, WorldGenError> {
        let invalid = |reason: &str| {
            self.invalid(format!("layers[{i}] ({}): {reason}", rule.name))
        };
        // Keep nested field paths contiguous even when a layer has a display name.
        let gate = LayerGate::try_from((&rule, forms)).map_err(|reason| {
            self.invalid(format!("layers[{i}].{reason} ({})", rule.name))
        })?;
        let block = match (rule.block, rule.by_fertility) {
            // Report the original JSON position before fertility tiers are sorted.
            (Some(code), None) => LayerBlock::Single(
                self.block(&code, &format!("layers[{i}].block"))?,
            ),
            (None, Some(options)) if !options.is_empty() => {
                let mut choices = Vec::with_capacity(options.len());
                for (j, option) in options.into_iter().enumerate() {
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
            thickness: rule.thickness.get(),
        })
    }
}
