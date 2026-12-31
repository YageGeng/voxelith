//! What a click does to a forge and to the metal in its coals.
use bevy::prelude::*;
use voxelith_core::{
    BlockDef, BlockPos, Face, Feat, FireState, ForgeAction, Hearth, HeldSlot,
    ItemStack, Lighter, Melt,
};
use voxelith_protocol::PlayerPose;

use crate::reports::Why;
use crate::{Edits, PlayerInventory, terrain::TerrainWriter};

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
        forge.ease(lit, hours);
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
            (Some(Ok(ForgeAction::AddFuel(coal))), _) => {
                forge.stoke(coal);
                player.spend(slot, 1);
                None
            },
            (Some(Ok(ForgeAction::Put(count))), Some(held)) => {
                match forge.put(ItemStack { count, ..held }, lit, hours) {
                    Ok(()) => {
                        player.spend(slot, count);
                        None
                    },
                    Err(stop) => Some(Why::from(stop.key())),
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
                    Some(Err(stop)) => Some(Why::from(stop.key())),
                    None => Some(Why::Rule("no metal in the hand")),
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
                    let mut work = forge.take();
                    if let Some(work) = &mut work {
                        work.cool(hours);
                    }
                    work.into_iter().collect()
                });
                let rest = taken.into_iter().filter_map(|stack| {
                    player.inventory.put_back(slot, stack, content)
                });
                let rest: Vec<_> = rest.collect();
                player.queue_snapshot();
                *dirty = true;
                self.no_room(id, pose, rest);
                return;
            },
            (Some(Err(stop)), _) => Some(Why::from(stop.key())),
            _ => Some(Why::Idle),
        };
        match refused {
            Some(reason) => {
                self.reports.refuse(id, "forge", Some(pos), reason);
            },
            // The replica is published from this same chunk after all requests settle.
            None => *dirty = true,
        }
    }

    /// Push bellows down once, and blow into the burning forge in front of them. Returns where
    /// the air goes.
    pub(crate) fn blow(
        &mut self,
        id: Entity,
        pos: BlockPos,
    ) -> Result<BlockPos, Why> {
        let hours = self.clock.time().total_hours;
        let terrain = &mut self.terrain;
        let blocks = &terrain.registry.0.blocks;
        let bellows = terrain.block(pos).and_then(|id| blocks.def(id));
        let bellows = bellows.and_then(BlockDef::bellows).ok_or(Why::Idle)?;
        let forge = terrain.bellowed(pos).ok_or("bellows.stray")?;
        let lit = terrain.block(forge);
        let lit = lit.and_then(|block| terrain.fires.blocks.hearth(block));
        if !lit.is_some_and(|(_, lit)| lit) {
            return Err("bellows.cold".into());
        }
        if let Some((FireState::Forge(coals), dirty)) =
            terrain.chunks.fire_mut(forge)
        {
            coals.blow(bellows, hours);
            *dirty = true;
        }
        self.reports.did(id, Feat::Blow);
        Ok(forge)
    }
}

impl TerrainWriter<'_, '_> {
    /// Find the forge at which the nozzle of some bellows points.
    fn bellowed(&self, pos: BlockPos) -> Option<BlockPos> {
        let blocks = &self.registry.0.blocks;
        let ahead = blocks.def(self.block(pos)?)?.facing()?;
        let forge = BlockPos(pos.0 + Face::from(ahead).normal());
        let kind = self.fires.blocks.hearth(self.block(forge)?)?;
        (kind.0 == Hearth::Forge).then_some(forge)
    }
}
