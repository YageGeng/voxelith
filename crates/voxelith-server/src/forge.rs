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
        (slot, careful): (HeldSlot, bool),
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
                self.light(id, pos);
                return;
            },
            (Some(Ok(ForgeAction::AddFuel(hours))), _) => {
                forge.fuel_hours += hours;
                player.spend(slot, 1);
                None
            },
            (Some(Ok(ForgeAction::Put(count))), Some(held)) => {
                match forge.put(ItemStack { count, ..held }, lit, hours) {
                    Ok(()) => {
                        player.spend(slot, count);
                        None
                    },
                    Err(stop) => Some(stop.key()),
                }
            },
            (Some(Ok(ForgeAction::Fill(count))), Some(held)) => {
                // Whoever crouches measures an alloy out piece by piece.
                let count = if careful { 1 } else { count };
                let known = content.metals.smelting(held.item);
                let filled = known.map(|(metal, each)| {
                    let (metal, units) = (metal.ingot, each * count);
                    forge.fill(Melt { metal, units }, lit, hours)
                });
                // The hand keeps whatever has not found its way into the crucible.
                match filled {
                    Some(Ok(())) => {
                        player.spend(slot, count);
                        None
                    },
                    Some(Err(stop)) => Some(stop.key()),
                    None => Some("no metal in the hand"),
                }
            },
            // Only an empty main hand takes anything out.
            (Some(Ok(ForgeAction::Take)), None)
                if slot != HeldSlot::Offhand =>
            {
                let metal = careful
                    .then(|| forge.unload(lit, hours, content))
                    .flatten();
                let taken = metal.unwrap_or_else(|| {
                    forge.settle(lit, hours);
                    forge.take().into_iter().collect()
                });
                let rest = taken.into_iter().filter_map(|stack| {
                    player.inventory.put_back(slot, stack, content)
                });
                let rest: Vec<_> = rest.collect();
                player.queue_snapshot();
                *dirty = true;
                for rest in rest {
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
