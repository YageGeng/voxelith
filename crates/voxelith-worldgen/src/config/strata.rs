use std::collections::HashMap;

use serde::Deserialize;
use typed_builder::TypedBuilder;
use voxelith_core::BlockId;

use super::{ConfigFile, WorldGenError};

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RockGroup {
    Sedimentary,
    Metamorphic,
    Igneous,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GenDirection {
    TopDown,
    BottomUp,
}

#[derive(Debug, Clone)]
pub(crate) struct RockStrata<B = Stratum> {
    pub base_rock: BlockId,
    pub groups: [f32; 3],
    pub beds: Vec<B>,
}

#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct Stratum {
    pub block: BlockId,
    pub group: RockGroup,
    pub direction: GenDirection,
    pub amplitude: f32,
    pub wavelength: f32,
    pub offset: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StrataFile {
    base_rock: String,
    groups: HashMap<RockGroup, f32>,
    strata: Vec<StratumRule>,
}

/// Serde reads block names from packs before the loader builds each resolved stratum.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StratumRule {
    block: String,
    group: RockGroup,
    direction: GenDirection,
    amplitude: f32,
    wavelength: f32,
    offset: f32,
}

impl ConfigFile<'_> {
    /// Preserve layer order and check every stratum against its group's budget.
    pub(super) fn strata(&self) -> Result<RockStrata, WorldGenError> {
        let data: StrataFile = self.read()?;
        // Distinguish the foundation from individual beds on lookup errors.
        let base_rock = self.block(&data.base_rock, "base_rock")?;
        // Keep readable group names in JSON and resolve them to dense indices once.
        let mut groups = [0.; 3];
        for (group, cap) in &data.groups {
            *groups.get_mut(*group as usize).expect("known rock group") = *cap;
            if !cap.is_finite() || *cap < 0.0 {
                return Err(self.invalid(format!(
                    "groups.{group:?} must be finite and nonnegative"
                )));
            }
        }
        self.fits("strata", data.strata.len())?;
        let mut strata = Vec::with_capacity(data.strata.len());
        for (i, s) in data.strata.into_iter().enumerate() {
            if !data.groups.contains_key(&s.group) {
                return Err(self.invalid(format!(
                    "strata[{i}].group has no thickness cap"
                )));
            }
            if !s.wavelength.is_finite() || s.wavelength <= 0.0 {
                return Err(self.invalid(format!(
                    "strata[{i}].wavelength must be positive and finite"
                )));
            }
            if !s.amplitude.is_finite() || s.amplitude < 0.0 {
                return Err(self.invalid(format!(
                    "strata[{i}].amplitude must be finite and nonnegative"
                )));
            }
            if !s.offset.is_finite() {
                return Err(
                    self.invalid(format!("strata[{i}].offset must be finite"))
                );
            }
            strata.push(
                Stratum::builder()
                    .block(self.block(&s.block, &format!("strata[{i}].block"))?)
                    .group(s.group)
                    .direction(s.direction)
                    .amplitude(s.amplitude)
                    .wavelength(s.wavelength)
                    .offset(s.offset)
                    .build(),
            );
        }
        Ok(RockStrata {
            base_rock,
            groups,
            beds: strata,
        })
    }
}
