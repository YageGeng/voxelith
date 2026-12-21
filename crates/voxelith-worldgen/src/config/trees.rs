use serde::Deserialize;
use typed_builder::TypedBuilder;
use voxelith_core::BlockId;

use super::{ClimateRange, ConfigFile, WorldGenError};

#[derive(Debug, Copy, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CrownShape {
    Round,
    Cone,
}

#[derive(Debug, Clone)]
pub(crate) struct Trees {
    pub spacing: i32,
    pub species: Vec<TreeSpecies>,
}

#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct TreeSpecies {
    pub log: BlockId,
    pub leaves: BlockId,
    pub weight: f32,
    pub climate: ClimateRange,
    pub min_forest: f32,
    pub trunk: (u8, u8),
    pub crown_radius: (u8, u8),
    pub crown: CrownShape,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TreesFile {
    spacing: i32,
    species: Vec<SpeciesRule>,
}

#[derive(Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
struct SpeciesRule {
    code: String,
    log: String,
    leaves: String,
    weight: f32,
    min_temp: f32,
    max_temp: f32,
    min_rain: f32,
    min_forest: f32,
    trunk: (u8, u8),
    crown_radius: (u8, u8),
    crown: CrownShape,
}

impl ConfigFile<'_> {
    /// Turn flat climate limits and inclusive size ranges into tree definitions.
    pub(super) fn trees(&self) -> Result<Trees, WorldGenError> {
        let data: TreesFile = self.read()?;
        if data.spacing <= 0 {
            return Err(self.invalid("spacing must be positive"));
        }
        let mut species = Vec::with_capacity(data.species.len());
        for (i, tree) in data.species.into_iter().enumerate() {
            let invalid =
                |reason: &str| self.invalid(format!("species[{i}].{reason}"));
            let climate = ClimateRange::builder()
                .min_temp(tree.min_temp)
                .max_temp(tree.max_temp)
                .min_rain(tree.min_rain)
                .build();
            if tree.code.trim().is_empty() {
                return Err(invalid("code must not be empty"));
            }
            if !tree.weight.is_finite() || tree.weight <= 0.0 {
                return Err(invalid("weight must be positive and finite"));
            }
            if !climate.is_valid() || !(0.0..=1.0).contains(&tree.min_forest) {
                return Err(invalid(
                    "min_temp/max_temp must be ordered and min_rain/min_forest in 0..=1",
                ));
            }
            for (name, (low, high)) in
                [("trunk", tree.trunk), ("crown_radius", tree.crown_radius)]
            {
                if low == 0 || low > high {
                    return Err(invalid(&format!(
                        "{name} must be positive and ordered"
                    )));
                }
            }
            // Identify the exact trunk or canopy reference in a failed species.
            species.push(
                TreeSpecies::builder()
                    .log(self.block(&tree.log, &format!("species[{i}].log"))?)
                    .leaves(
                        self.block(
                            &tree.leaves,
                            &format!("species[{i}].leaves"),
                        )?,
                    )
                    .weight(tree.weight)
                    .climate(climate)
                    .min_forest(tree.min_forest)
                    .trunk(tree.trunk)
                    .crown_radius(tree.crown_radius)
                    .crown(tree.crown)
                    .build(),
            );
        }
        Ok(Trees {
            spacing: data.spacing,
            species,
        })
    }
}
