//! Plants of the sea, lakes and shores, listed per fluid in the order of priority.
use std::ops::RangeInclusive;

use serde::Deserialize;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockId, CHUNK_SIZE, CellState, WaterUse};

use super::{ConfigFile, Plant, WorldGenError};
use crate::seed::PatchSize;

/// Inclusive limits of the water above a bed in cells. Zero is a dry shore.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(try_from = "(i32, i32)")]
pub(crate) struct Depth {
    min: i32,
    max: i32,
}

impl TryFrom<(i32, i32)> for Depth {
    type Error = &'static str;

    /// Reject impossible limits while Serde still knows the field path.
    fn try_from((min, max): (i32, i32)) -> Result<Self, Self::Error> {
        if min < 0 || min > max {
            return Err("expected two ordered, nonnegative depths");
        }
        Ok(Self { min, max })
    }
}

impl Depth {
    /// Check one bed against both limits.
    pub(crate) fn contains(self, depth: i32) -> bool {
        (self.min..=self.max).contains(&depth)
    }
}

/// A plant that stands on a bed or floats on the water, with the places it likes.
#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct Aquatic {
    pub plant: Plant,
    /// A block that cannot stand in water lies on its surface instead.
    pub floats: bool,
    /// A solid block offers its top to another plant.
    pub solid: bool,
    pub depth: Depth,
    pub temperature: RangeInclusive<f32>,
    /// The regions that have this plant, so that lakes differ from each other.
    pub range: PatchSize,
    /// Its patches within these regions.
    pub patch: PatchSize,
    pub density: f64,
}

impl Aquatic {
    /// A region spans a few lakes, but never the whole view.
    const REGION: f64 = 350.;
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AquaticRule {
    block: String,
    depth: Depth,
    min_temp: f32,
    max_temp: f32,
    stack: Option<(u8, u8)>,
    range: f64,
    patch: f64,
    cover: f64,
    density: f64,
}

impl AquaticRule {
    /// Derive from the block where the plant stands and check that its depths allow it.
    pub(super) fn resolve(
        self,
        file: &ConfigFile<'_>,
        fluid: BlockId,
        path: &str,
    ) -> Result<Aquatic, WorldGenError> {
        let invalid = |reason: &str| file.invalid(format!("{path}.{reason}"));
        let plant = file.plant(&self.block, None, self.stack, path)?;
        let def = file.registry.def(plant.block).expect("registered plant");
        let floats = def.water == WaterUse::Displaces;
        let rests = |inner: Option<BlockId>| {
            let below = CellState {
                block: fluid,
                inner,
            };
            file.registry.is_attached(plant.block, below, plant.upper)
        };
        if floats && !rests(None) {
            return Err(invalid(
                "block neither stands in this fluid nor on it",
            ));
        }
        if self.depth.min == 0 && def.water != WaterUse::Holds {
            return Err(invalid("depth must be positive for a plant in water"));
        }
        // The upper half of a pair only stands in the air.
        if plant.upper.is_some() && (floats || self.depth.max > 1) {
            return Err(invalid("depth must be at most 1 for a pair"));
        }
        if plant.stack.1 > 1 {
            if floats || !rests(Some(plant.block)) {
                return Err(invalid(
                    "stack needs a plant that grows on itself",
                ));
            }
            // The mesher joins stems within a chunk, whose top is the waterline.
            if self.depth.max > CHUNK_SIZE {
                return Err(invalid(&format!(
                    "depth must be at most {CHUNK_SIZE} for a stem"
                )));
            }
        }
        let temperature = self.min_temp..=self.max_temp;
        if temperature.is_empty() {
            return Err(invalid("min_temp/max_temp must be ordered"));
        }
        for (field, share) in [("range", self.range), ("density", self.density)]
        {
            if !(0.0..=1.0).contains(&share) {
                return Err(invalid(&format!("{field} must be in 0..=1")));
            }
        }
        let patch = file.patch(path, (self.patch, self.cover))?;
        Ok(Aquatic::builder()
            .plant(plant)
            .floats(floats)
            .solid(def.solid)
            .depth(self.depth)
            .temperature(temperature)
            .range(PatchSize {
                wavelength: Aquatic::REGION,
                cover: self.range,
            })
            .patch(patch)
            .density(self.density)
            .build())
    }
}
