//! Shared block timing and independent drop-table rolls.
use super::{GameMode, HeldSlot, Inventory, ItemStack};
use crate::{
    BlockDef, Content, DropEntry, ItemDef, ItemId, ItemRegistry, Quality,
    ToolDef,
};

/// Bind a mining attempt to one hotbar cell even when it is empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MiningTool {
    pub slot: HeldSlot,
    item: Option<(ItemId, Option<u16>, Quality)>,
}

impl Inventory {
    /// Ignore pickups and food aging while tracking changes to the main hand and wear.
    pub fn mining_tool(&self) -> MiningTool {
        let slot = self.main_hand();
        MiningTool {
            slot,
            item: self
                .held(slot)
                .map(|stack| (stack.item, stack.durability, stack.quality)),
        }
    }
}

impl MiningTool {
    /// Resolve the captured item for both break timing and durability costs. A broken tool,
    /// which only a damaged save can bring back, is none.
    pub fn def<'a>(&self, items: &'a ItemRegistry) -> Option<&'a ItemDef> {
        let (item, left, _) = self.item?;
        items.def(item).filter(|_| left != Some(0))
    }

    /// Return the hold time of a block as [`BlockDef::mining_seconds`] does. A better tool of
    /// the right kind needs less of it.
    pub fn seconds(
        &self,
        block: &BlockDef,
        mode: GameMode,
        items: &ItemRegistry,
    ) -> Option<f32> {
        let held = self.def(items);
        let seconds = block.mining_seconds(held, mode)?;
        let quality = self.item.filter(|_| block.wears(held));
        Some(seconds / quality.map_or(1., |(.., quality)| quality.speed()))
    }
}

impl BlockDef {
    /// Use the same tool match for timing, tier checks and wear.
    fn matching_tool<'a>(
        &self,
        held: Option<&'a ItemDef>,
    ) -> Option<&'a ToolDef> {
        held.and_then(|item| item.tool.as_ref())
            // The loader excludes ignition tools from block requirements.
            .filter(|tool| {
                let wanted = self.mining.tool;
                wanted.is_some_and(|wanted| tool.kind().serves_as(wanted))
            })
    }

    /// Only a matching tool spends durability on a completed, non-instant survival break.
    pub fn wears(&self, held: Option<&ItemDef>) -> bool {
        self.mining.hardness > 0. && self.matching_tool(held).is_some()
    }

    /// Return the required hold time, or None for an inaccessible block.
    pub fn mining_seconds(
        &self,
        held: Option<&ItemDef>,
        mode: GameMode,
    ) -> Option<f32> {
        // Negative hardness protects fluids even from instant creative mining.
        if self.mining.hardness < 0. {
            return None;
        }
        if mode == GameMode::Creative || self.mining.hardness == 0. {
            return Some(0.);
        }
        let matching = self.matching_tool(held);
        if self.mining.tier > 0
            && matching.is_none_or(|tool| tool.tier < self.mining.tier)
        {
            return None;
        }
        Some(self.mining.hardness / matching.map_or(1., |tool| tool.speed))
    }
}

impl DropEntry {
    /// Test this entry once and sample its inclusive count only on success.
    pub fn roll(
        &self,
        rng: &mut fastrand::Rng,
        content: &Content,
    ) -> Option<ItemStack> {
        if rng.f32() >= self.chance {
            return None;
        }
        // Food starts aging on the ground, before any pickup occurs.
        ItemStack::fresh(self.item, rng.u16(self.count.clone()), content)
    }
}

#[cfg(test)]
mod tests {
    use crate::{Inventory, ItemId, ItemStack};

    /// Pickups and off-hand edits preserve mining, while selection, item and wear bind it.
    #[test]
    fn mining_tracks_only_the_selected_slot_item_and_wear() {
        let mut inventory = Inventory::default();
        let mut stack = ItemStack::builder().item(ItemId(1)).count(1).build();
        let empty = inventory.mining_tool();
        inventory.offhand = Some(stack);
        assert_eq!(inventory.mining_tool(), empty);
        inventory.hotbar[0] = Some(stack);
        let tool = inventory.mining_tool();
        stack.count += 1;
        inventory.hotbar[0] = Some(stack);
        assert_eq!(inventory.mining_tool(), tool);
        inventory.offhand = None;
        assert_eq!(inventory.mining_tool(), tool);

        inventory.hotbar[1] = Some(stack);
        inventory.selected = 1;
        assert_ne!(inventory.mining_tool(), tool);
        inventory.selected = 0;
        stack.item = ItemId(2);
        inventory.hotbar[0] = Some(stack);
        assert_ne!(inventory.mining_tool(), tool);
        stack.durability = Some(10);
        inventory.hotbar[0] = Some(stack);
        let unworn = inventory.mining_tool();
        stack.durability = Some(9);
        inventory.hotbar[0] = Some(stack);
        assert_ne!(inventory.mining_tool(), unworn);
    }
}
