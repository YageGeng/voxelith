//! Shared block timing and independent drop-table rolls.
use super::{GameMode, ItemStack};
use crate::{BlockDef, DropEntry, ItemDef, ToolDef};

impl BlockDef {
    /// Use the same tool match for timing, tier checks and wear.
    fn matching_tool(&self, held: Option<&ItemDef>) -> Option<ToolDef> {
        held.and_then(|item| item.tool)
            // The loader excludes ignition tools from block requirements.
            .filter(|tool| Some(tool.kind) == self.tool)
    }

    /// Only a matching tool spends durability on a completed, non-instant survival break.
    pub fn wears(&self, held: Option<&ItemDef>) -> bool {
        self.hardness > 0. && self.matching_tool(held).is_some()
    }

    /// Return the required hold time, or None for an inaccessible block.
    pub fn mining_seconds(
        &self,
        held: Option<&ItemDef>,
        mode: GameMode,
    ) -> Option<f32> {
        // Negative hardness protects fluids even from instant creative mining.
        if self.hardness < 0. {
            return None;
        }
        if mode == GameMode::Creative || self.hardness == 0. {
            return Some(0.);
        }
        let matching = self.matching_tool(held);
        if self.tier > 0 && matching.is_none_or(|tool| tool.tier < self.tier) {
            return None;
        }
        Some(self.hardness / matching.map_or(1., |tool| tool.speed))
    }
}

impl DropEntry {
    /// Test this entry once and sample its inclusive count only on success.
    pub fn roll(&self, rng: &mut fastrand::Rng) -> Option<ItemStack> {
        // Food starts aging on the ground, before any pickup occurs.
        (rng.f32() < self.chance).then(|| {
            ItemStack::builder()
                .item(self.item)
                .count(rng.u16(self.count.clone()))
                .durability(self.durability)
                .spoil(self.perishable.then_some(0))
                .build()
        })
    }
}
