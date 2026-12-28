//! What the search for a place to begin has to know about the blocks.
use serde::Deserialize;
use voxelith_core::{BlockDef, BlockId};

use super::{ConfigFile, WorldGenError};

/// What a good camp has around it, besides fresh water, food and trees.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CampGoods<T> {
    pub clay: Box<[T]>,
    pub reeds: Box<[T]>,
}

/// The blocks around a spawn. The generator does not retain the registry, so both tables
/// answer by the ID of a block.
#[derive(Debug, Clone)]
pub(crate) struct SpawnRules {
    // Without these a camp only looks for water, food and trees.
    pub camp: Option<CampGoods<BlockId>>,
    /// Whether a body has room in the cell of this block.
    pub passable: Box<[bool]>,
    /// How much each block feeds somebody who gathers it raw and in season.
    pub foods: Box<[f32]>,
}

impl ConfigFile<'_> {
    /// Resolve the goods of a camp and sort all blocks by what they mean to a player.
    pub(super) fn spawn(
        &self,
        camp: Option<CampGoods<String>>,
    ) -> Result<SpawnRules, WorldGenError> {
        let camp = camp.map(|rule| {
            Ok(CampGoods {
                clay: self.blocks(&rule.clay, "camp.clay")?,
                reeds: self.blocks(&rule.reeds, "camp.reeds")?,
            })
        });
        // Built-in air is not marked replaceable. Only harmless decorations
        // may share its spawn clearance, even when a pack changes their IDs.
        let passable = self.registry.iter().map(|(id, def)| {
            id == BlockId::AIR || (!def.solid && def.replaceable && !def.fluid)
        });
        // A wild crop is a seedling for much of the time, so nobody can count on it.
        let feeds = |def: &BlockDef| {
            let plant = def.plant.as_ref();
            plant.filter(|_| def.crop().is_none()).map(|it| it.food)
        };
        let foods = self.registry.iter();
        let foods = foods.map(|(_, def)| feeds(def).unwrap_or_default());
        Ok(SpawnRules {
            camp: camp.transpose()?,
            passable: passable.collect(),
            foods: foods.collect(),
        })
    }
}
