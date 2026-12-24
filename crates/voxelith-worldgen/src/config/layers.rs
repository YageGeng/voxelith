use std::collections::HashMap;

use serde::Deserialize;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockId, WaterUse};

use super::{ConfigFile, Depth, Landform, WorldGenError};
use crate::seed::PatchSize;

/// Keep the allowed surfaces explicit so a custom beach or lakebed need not accept items.
#[derive(Debug, Clone, Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scatter<T> {
    pub stones: T,
    pub sticks: T,
    // All ground lists are immutable after code resolution.
    pub ground: Box<[T]>,
    /// Whether the stones may lie in water, taken from their block.
    #[serde(skip)]
    pub sinks: bool,
}

/// Only the unripe bush belongs to terrain generation. Ripening is seasonal.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Forage<T> {
    pub blueberry: T,
    pub bolete: T,
    // Packs without a whitelist inherit their grass surfaces.
    #[serde(default)]
    pub ground: Box<[T]>,
}

/// Replace the saltwater bed only within the pack's climate and depth limits.
#[derive(Debug, Clone, Copy, Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
pub(crate) struct Shallows<T> {
    pub block: T,
    pub min_temp: f32,
    pub min_rain: f32,
    pub max_depth: i32,
}

/// The bed of every lake, with patches of other materials at some depths.
#[derive(Debug, Clone)]
pub(crate) struct LakeBed<N = PatchSize> {
    pub block: BlockId,
    pub thickness: u8,
    /// The first patch that covers a bed replaces the common block.
    pub patches: Box<[BedPatch<N>]>,
}

/// One material that replaces the common lakebed within its patches.
#[derive(Debug, Clone)]
pub(crate) struct BedPatch<N = PatchSize> {
    pub block: BlockId,
    pub depth: Depth,
    pub noise: N,
}

/// The floor of the sea, with groups of rocks between the common bed.
#[derive(Debug, Clone)]
pub(crate) struct SeaBed<N = PatchSize> {
    pub block: BlockId,
    pub thickness: u8,
    // Packs without a word about rocks have an even bed.
    pub rocks: Option<Rocks<N>>,
}

/// Rocks that rise in patches, where seaweed finds a hold.
#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct Rocks<N = PatchSize> {
    pub block: BlockId,
    /// Covers the edge of a patch, between the rock and the common bed.
    pub rim: BlockId,
    /// The highest rise above the common bed in blocks.
    pub height: u8,
    pub patch: N,
    /// Cuts the rise into steps and gullies.
    pub detail: N,
}

impl Rocks {
    /// Steps of three to four blocks in width.
    const DETAIL: PatchSize = PatchSize {
        wavelength: 7.,
        cover: 0.6,
    };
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
    scatter: Option<Scatter<String>>,
    // Older terrain packs can omit both plants.
    forage: Option<Forage<String>>,
    beach: String,
    lakebed: LakeBedRule,
    oceanbed: SeaBedRule,
    shallows: Option<Shallows<String>>,
    ice: String,
    lake_ice: String,
    snow_layers: [String; crate::EnvironmentModel::MAX_SNOW_LAYERS as usize],
    fresh_water: String,
    salt_water: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LakeBedRule {
    block: String,
    thickness: u8,
    #[serde(default)]
    patches: Vec<BedPatchRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BedPatchRule {
    block: String,
    depth: Depth,
    patch: f64,
    cover: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SeaBedRule {
    block: String,
    thickness: u8,
    rocks: Option<RocksRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RocksRule {
    block: String,
    rim: String,
    patch: f64,
    cover: f64,
    height: u8,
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
    thickness: u8,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FertilityRule {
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
    /// Keep layer priority in file order and resolve both sides of each grass mapping.
    pub(super) fn layers(
        &self,
        forms: &[Landform],
    ) -> Result<(BlockLayers, LakeBed, SeaBed), WorldGenError> {
        let data: LayersFile = self.read()?;
        let layers = data
            .layers
            .into_iter()
            .enumerate()
            .map(|(i, rule)| self.layer(i, rule, forms))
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
            Some(rule) => {
                let stones = self.block(&rule.stones, "scatter.stones")?;
                let sinks = self
                    .registry
                    .def(stones)
                    .is_some_and(|def| def.water != WaterUse::Displaces);
                Some(
                    Scatter::builder()
                        .stones(stones)
                        .sticks(self.block(&rule.sticks, "scatter.sticks")?)
                        .ground(
                            self.ground_blocks(&rule.ground, "scatter.ground")?,
                        )
                        .sinks(sinks)
                        .build(),
                )
            },
            None => None,
        };
        // Resolve plant IDs once, alongside the substrate and water mappings.
        let forage = match data.forage {
            Some(rule) => Some(Forage {
                blueberry: self.block(&rule.blueberry, "forage.blueberry")?,
                bolete: self.block(&rule.bolete, "forage.bolete")?,
                // Preserve the old grass-only fallback for packs without explicit soils.
                ground: if rule.ground.is_empty() {
                    grass.values().copied().collect()
                } else {
                    self.ground_blocks(&rule.ground, "forage.ground")?
                },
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
        let layers = BlockLayers::builder()
            .spawn_passable(spawn_passable)
            .forage(forage)
            .scatter(scatter)
            .lake_ice(self.block(&data.lake_ice, "lake_ice")?)
            .snow_layers(snow_layers)
            .layers(layers)
            .grass(grass)
            .beach(self.block(&data.beach, "beach")?)
            .shallows(
                data.shallows.map(|rule| self.shallows(rule)).transpose()?,
            )
            .ice(self.block(&data.ice, "ice")?)
            .fresh_water(self.block(&data.fresh_water, "fresh_water")?)
            .salt_water(self.block(&data.salt_water, "salt_water")?)
            .build();
        let lakebed = self.lakebed(data.lakebed)?;
        Ok((layers, lakebed, self.seabed(data.oceanbed)?))
    }

    /// Resolve the common floor of the sea and the size of its rocks.
    fn seabed(&self, rule: SeaBedRule) -> Result<SeaBed, WorldGenError> {
        if rule.thickness == 0 {
            return Err(self.invalid("oceanbed.thickness must be positive"));
        }
        let rocks = rule.rocks.map(|rocks| {
            if rocks.height == 0 {
                return Err(
                    self.invalid("oceanbed.rocks.height must be positive")
                );
            }
            let patch = PatchSize::try_from((rocks.patch, rocks.cover))
                .map_err(|reason| {
                    self.invalid(format!("oceanbed.rocks.{reason}"))
                })?;
            Ok(Rocks::builder()
                .block(self.block(&rocks.block, "oceanbed.rocks.block")?)
                .rim(self.block(&rocks.rim, "oceanbed.rocks.rim")?)
                .height(rocks.height)
                .patch(patch)
                .detail(Rocks::DETAIL)
                .build())
        });
        Ok(SeaBed {
            block: self.block(&rule.block, "oceanbed.block")?,
            thickness: rule.thickness,
            rocks: rocks.transpose()?,
        })
    }

    /// Resolve the common bed and the size of every patch in priority order.
    fn lakebed(&self, rule: LakeBedRule) -> Result<LakeBed, WorldGenError> {
        if rule.thickness == 0 {
            return Err(self.invalid("lakebed.thickness must be positive"));
        }
        let patches = rule
            .patches
            .into_iter()
            .enumerate()
            .map(|(i, patch)| {
                let path = format!("lakebed.patches[{i}]");
                Ok(BedPatch {
                    block: self
                        .block(&patch.block, &format!("{path}.block"))?,
                    depth: patch.depth,
                    noise: PatchSize::try_from((patch.patch, patch.cover))
                        .map_err(|reason| {
                            self.invalid(format!("{path}.{reason}"))
                        })?,
                })
            })
            .collect::<Result<_, WorldGenError>>()?;
        Ok(LakeBed {
            block: self.block(&rule.block, "lakebed.block")?,
            thickness: rule.thickness,
            patches,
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
        if !(0.0..=1.0).contains(&rule.min_rain) {
            return Err(self.invalid("shallows.min_rain must be in 0..=1"));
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
        if rule.thickness == 0 {
            return Err(invalid("thickness must be positive"));
        }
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
