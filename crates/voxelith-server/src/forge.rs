//! What a click does to a forge and to the metal in its coals.
use bevy::prelude::*;
use voxelith_core::{
    BlockPos, FireState, ForgeAction, HeldSlot, ItemStack, Lighter, Melt,
};
use voxelith_protocol::PlayerPose;

use crate::{DropSpawn, Edits, PlayerInventory};

impl Edits<'_, '_> {
    /// Stoke a forge, or move metal between the hand and the coals, by the rule that the
    /// clients share.
    pub(crate) fn forge(
        &mut self,
        id: Entity,
        pos: BlockPos,
        player: &mut PlayerInventory,
        pose: &PlayerPose,
        slot: HeldSlot,
    ) {
        let hours = self.clock.time().total_hours;
        let terrain = &mut self.terrain;
        let blocks = terrain.fires.blocks;
        let lit = terrain
            .chunks
            .block(pos)
            .and_then(|block| Some(blocks.hearth(block)?.1));
        let Some((lit, (FireState::Forge(forge), dirty))) =
            lit.zip(terrain.chunks.fire_mut(pos))
        else {
            return;
        };
        let content = &terrain.registry.0;
        let held = player.inventory.held(slot).copied();
        let tongs = player.inventory.has_tongs(&content.items);
        let view = forge.view(lit, hours, content);
        let action = blocks.work_forge(view, held.as_ref(), tongs, content);
        tracing::debug!("{id} at the forge {pos:?} with {view:?}: {action:?}");
        let refused = match (action, held) {
            // Ignition by hand requires a timed HoldUse, never a single Interact.
            (Some(Ok(ForgeAction::Light(Lighter::Drill(_)))), _) => return,
            (Some(Ok(ForgeAction::Light(Lighter::Torch))), _) => {
                return self.light(id, pos);
            },
            (Some(Ok(ForgeAction::AddFuel(hours))), _) => {
                forge.fuel_hours += hours;
                player.spend(slot, 1);
                None
            },
            (Some(Ok(ForgeAction::Put(count))), Some(held)) => {
                forge.put(ItemStack { count, ..held }, lit, hours);
                player.spend(slot, count);
                None
            },
            (Some(Ok(ForgeAction::Fill(count))), Some(held)) => {
                if let Some((metal, each)) = content.metals.smelting(held.item)
                {
                    let (metal, units) = (metal.ingot, each * count);
                    forge.fill(Melt { metal, units }, lit, hours);
                    player.spend(slot, count);
                }
                None
            },
            // Only an empty main hand takes anything out.
            (Some(Ok(ForgeAction::Take)), None)
                if slot != HeldSlot::Offhand =>
            {
                forge.settle(lit, hours);
                let work = forge.take();
                let rest = work.and_then(|work| {
                    player.inventory.put_back(slot, work, content)
                });
                player.queue_snapshot();
                *dirty = true;
                if let Some(rest) = rest {
                    self.overflow(id, DropSpawn::at_feet(pose, rest));
                }
                return;
            },
            (Some(Err(stop)), _) => Some(stop.key()),
            _ => Some("nothing to do with this in the hand"),
        };
        match refused {
            Some(reason) => {
                self.reports.refuse(id, "forge", Some(pos), reason);
            },
            // The replica is published from this same chunk after all requests settle.
            None => *dirty = true,
        }
    }
}
