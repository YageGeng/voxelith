use serde::Deserialize;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockId, BlockSupport};

use super::{ClimateRange, ConfigFile, WorldGenError};

/// Keep identical shape parameters while resolving the pack's vine code to an ID.
#[derive(Debug, Copy, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum TreeShape<B = BlockId> {
    Round,
    Cone,
    Umbrella { bend: (u8, u8) },
    Weeping { strands: (u8, u8) },
    Giant { vines: Option<HangingVines<B>> },
    Rooted { roots: (u8, u8) },
    Bush,
}

#[derive(Debug, Copy, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HangingVines<B = BlockId> {
    pub block: B,
    pub chance: f32,
    pub length: (u8, u8),
}

#[derive(Debug, Clone)]
pub(crate) struct Trees {
    pub spacing: i32,
    // Species without a local whitelist inherit the pack's tree substrates.
    pub ground: Box<[BlockId]>,
    pub species: Vec<TreeSpecies>,
}

#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct TreeSpecies {
    pub log: BlockId,
    pub leaves: BlockId,
    pub weight: f32,
    pub climate: ClimateRange,
    pub min_forest: f32,
    #[builder(default)]
    pub base_chance: f32,
    #[builder(default)]
    pub ground: Box<[BlockId]>,
    #[builder(default)]
    pub water_depth: u8,
    pub trunk: (u8, u8),
    pub crown_radius: (u8, u8),
    pub shape: TreeShape,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TreesFile {
    spacing: i32,
    #[serde(default)]
    ground: Vec<String>,
    species: Vec<SpeciesRule>,
}

// Keep flat species gates strict, including optional limits on tropical trees.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SpeciesRule {
    code: String,
    log: String,
    leaves: String,
    weight: f32,
    min_temp: f32,
    max_temp: Option<f32>,
    #[serde(default)]
    min_rain: f32,
    max_rain: Option<f32>,
    #[serde(default)]
    min_forest: f32,
    #[serde(default)]
    base_chance: f32,
    #[serde(default)]
    ground: Vec<String>,
    #[serde(default)]
    water_depth: u8,
    trunk: (u8, u8),
    crown_radius: (u8, u8),
    shape: TreeShape<String>,
}

impl ConfigFile<'_> {
    /// Resolve the pack in file order so a weighted draw has a stable species index.
    pub(super) fn trees(&self) -> Result<Trees, WorldGenError> {
        let data: TreesFile = self.read()?;
        if data.spacing <= 0 {
            return Err(self.invalid("spacing must be positive"));
        }
        let species = data
            .species
            .into_iter()
            .enumerate()
            .map(|(i, tree)| tree.resolve(self, i))
            .collect::<Result<_, _>>()?;
        Ok(Trees {
            spacing: data.spacing,
            ground: self.ground_blocks(&data.ground, "ground")?,
            species,
        })
    }
}

impl SpeciesRule {
    /// Validate every inclusive draw before the height and shape samplers use it.
    fn resolve(
        self,
        file: &ConfigFile<'_>,
        i: usize,
    ) -> Result<TreeSpecies, WorldGenError> {
        let path = format!("species[{i}]");
        let invalid = |reason: &str| file.invalid(format!("{path}.{reason}"));
        let climate = ClimateRange::builder()
            .min_temp(self.min_temp)
            .max_temp(self.max_temp.unwrap_or(f32::INFINITY))
            .min_rain(self.min_rain)
            // Rainfall is normalized. Omitted limits accept the full range.
            .max_rain(self.max_rain.unwrap_or(1.))
            .build();
        if self.code.trim().is_empty() {
            return Err(invalid("code must not be empty"));
        }
        if !self.weight.is_finite() || self.weight <= 0.0 {
            return Err(invalid("weight must be positive and finite"));
        }
        if !climate.is_valid() || !(0.0..=1.0).contains(&self.min_forest) {
            // Keep field-specific diagnostics for a rejected explicit upper limit.
            if (0.0..=1.0).contains(&self.min_rain)
                && !(self.min_rain..=1.0).contains(&climate.max_rain)
            {
                return Err(invalid("max_rain must be in min_rain..=1"));
            }
            return Err(invalid(
                "min_temp/max_temp must be ordered and min_rain/min_forest in 0..=1",
            ));
        }
        if !(0.0..=1.0).contains(&self.base_chance) {
            return Err(invalid("base_chance must be in 0..=1"));
        }
        let range = |name: &str, (low, high): (u8, u8)| {
            if low == 0 || low > high {
                Err(invalid(&format!("{name} must be positive and ordered")))
            } else {
                Ok((low, high))
            }
        };
        let leaves = file.block(&self.leaves, &format!("{path}.leaves"))?;
        let shape = match self.shape {
            TreeShape::Round => TreeShape::Round,
            TreeShape::Cone => TreeShape::Cone,
            TreeShape::Bush => TreeShape::Bush,
            TreeShape::Umbrella { bend } => TreeShape::Umbrella {
                bend: range("shape.umbrella.bend", bend)?,
            },
            TreeShape::Weeping { strands } => TreeShape::Weeping {
                strands: range("shape.weeping.strands", strands)?,
            },
            TreeShape::Rooted { roots } => {
                // Each root occupies a distinct compass direction.
                if roots.1 > 8 {
                    return Err(invalid(
                        "shape.rooted.roots exceeds eight directions",
                    ));
                }
                TreeShape::Rooted {
                    roots: range("shape.rooted.roots", roots)?,
                }
            },
            TreeShape::Giant { vines } => TreeShape::Giant {
                vines: vines
                    .map(|v| v.resolve(file, &path, leaves))
                    .transpose()?,
            },
        };
        Ok(TreeSpecies::builder()
            .log(file.block(&self.log, &format!("{path}.log"))?)
            .leaves(leaves)
            .weight(self.weight)
            .climate(climate)
            .min_forest(self.min_forest)
            .base_chance(self.base_chance)
            .ground(
                file.ground_blocks(&self.ground, &format!("{path}.ground"))?,
            )
            .water_depth(self.water_depth)
            .trunk(range("trunk", self.trunk)?)
            .crown_radius(range("crown_radius", self.crown_radius)?)
            .shape(shape)
            .build())
    }
}

impl HangingVines<String> {
    /// Resolve anchors now so the server's support check accepts every generated chain.
    fn resolve(
        self,
        file: &ConfigFile<'_>,
        species: &str,
        leaves: BlockId,
    ) -> Result<HangingVines, WorldGenError> {
        let path = format!("{species}.shape.giant.vines");
        if !(0.0..=1.0).contains(&self.chance) {
            return Err(file.invalid(format!("{path}.chance must be in 0..=1")));
        }
        if self.length.0 == 0 || self.length.0 > self.length.1 {
            return Err(file.invalid(format!(
                "{path}.length must be positive and ordered"
            )));
        }
        let block = file.block(&self.block, &format!("{path}.block"))?;
        let def = file.registry.def(block).expect("registered vine");
        if !matches!(def.support, Some(BlockSupport::Above))
            || !file.registry.is_attached(
                block,
                BlockId::AIR.into(),
                Some(leaves),
            )
        {
            return Err(file.invalid(format!(
                "{path}.block must hang from the configured leaves"
            )));
        }
        Ok(HangingVines {
            block,
            chance: self.chance,
            length: self.length,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{fs, path::Path};
    use voxelith_core::{BlockRegistry, Content};

    /// Reject invalid draw ranges and identify bad materials before generating columns.
    #[test]
    fn tree_rule_errors_identify_nested_fields() {
        let registry = Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
            .unwrap()
            .blocks;
        let dir = std::env::temp_dir()
            .join(format!("voxelith-tree-rules-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let file = ConfigFile {
            file: dir.join("trees.json"),
            registry: &registry,
        };
        let good = json!({
            "spacing":7, "ground":["base:podzol"],
            "species":[{
                "code":"test", "log":"base:log-jungle", "leaves":"base:leaves-jungle",
                "weight":1, "min_temp":20, "min_rain":0.6, "trunk":[14,22],
                "crown_radius":[5,6], "shape":{"giant":{"vines":{
                    "block":"base:vine","chance":0.3,"length":[2,6]
                }}}
            }]
        });
        fs::write(&file.file, good.to_string()).unwrap();
        file.trees().unwrap();
        for (field, value, expected) in [
            ("max_rain", json!(0.5), "max_rain"),
            ("max_rain", json!(1.1), "max_rain"),
            ("base_chance", json!(-0.1), "base_chance"),
            ("base_chance", json!(1.1), "base_chance"),
            ("ground", json!(["base:mud", "base:missing"]), "ground[1]"),
            ("shape", json!({"umbrella":{"bend":[3,2]}}), "bend"),
            ("shape", json!({"weeping":{"strands":[0,2]}}), "strands"),
            ("shape", json!({"rooted":{"roots":[3,0]}}), "roots"),
            (
                "shape",
                json!({"giant":{"vines":{"block":"base:missing","chance":1,"length":[1,1]}}}),
                "vines.block",
            ),
            (
                "shape",
                json!({"giant":{"vines":{"block":"base:mud","chance":1,"length":[1,1]}}}),
                "vines.block",
            ),
            (
                "shape",
                json!({"giant":{"vines":{"block":"base:vine","chance":1.1,"length":[1,1]}}}),
                "vines.chance",
            ),
            (
                "shape",
                json!({"giant":{"vines":{"block":"base:vine","chance":1,"length":[2,1]}}}),
                "vines.length",
            ),
        ] {
            let mut invalid = good.clone();
            invalid["species"][0][field] = value;
            fs::write(&file.file, invalid.to_string()).unwrap();
            let message = file.trees().unwrap_err().to_string();
            assert!(
                message.contains("species[0]") && message.contains(expected),
                "{message}"
            );
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
