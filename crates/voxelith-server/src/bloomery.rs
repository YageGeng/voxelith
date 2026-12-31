//! What a click does to a furnace and to the ore in it.
use bevy::prelude::*;
use voxelith_core::{
    BlockPos, Bloomery, BloomeryAction, BloomeryStop, BloomeryView, Feat,
    FireState, HeldSlot, ItemStack, Lighter,
};
use voxelith_protocol::PlayerPose;

use crate::reports::Why;
use crate::{Edits, PlayerInventory};

impl Edits<'_, '_> {
    /// Ask the rule that the clients share what this hand does at a furnace.
    pub(crate) fn bloomery_action(
        &self,
        pos: BlockPos,
        held: Option<&ItemStack>,
        tongs: bool,
    ) -> Option<Result<BloomeryAction, BloomeryStop>> {
        let blocks = &self.terrain.fires.blocks;
        let (_, lit) = blocks.hearth(self.terrain.block(pos)?)?;
        let Some(FireState::Bloomery(inside)) = self.terrain.chunks.fire(pos)
        else {
            return None;
        };
        let hours = self.clock.time().total_hours;
        let view = BloomeryView::builder()
            .lit(lit)
            .chimney(self.terrain.has_chimney(pos))
            .inside(inside)
            .degrees(inside.degrees(blocks.bloomery.as_ref()?, hours))
            .build();
        blocks.work_bloomery(view, held, tongs, self.content())
    }

    /// Load or empty a furnace, or light it with a flame.
    pub(crate) fn bloomery(
        &mut self,
        id: Entity,
        pos: BlockPos,
        player: &mut PlayerInventory,
        pose: &PlayerPose,
        slot: HeldSlot,
    ) -> Result<(), Why> {
        let held = player.inventory.held(slot).copied();
        let tongs = player.inventory.has_tongs(&self.content().items);
        let action = self.bloomery_action(pos, held.as_ref(), tongs);
        tracing::debug!("{id} at the furnace {pos:?}: {action:?}");
        let action = action.ok_or(Why::Idle)?.map_err(BloomeryStop::key)?;
        let def = self.terrain.fires.blocks.bloomery.ok_or(Why::Idle)?;
        // Ignition by hand takes a timed HoldUse, and only the main hand takes things out.
        match action {
            BloomeryAction::Light(Lighter::Torch) => {
                self.light(id, pos);
                return Ok(());
            },
            BloomeryAction::Light(Lighter::Drill(_)) => return Ok(()),
            BloomeryAction::Take | BloomeryAction::Unload
                if slot == HeldSlot::Offhand =>
            {
                return Err(Why::Rule("only the main hand takes things out"));
            },
            _ => {},
        }
        let Some((FireState::Bloomery(inside), dirty)) =
            self.terrain.chunks.fire_mut(pos)
        else {
            return Err(Why::Idle);
        };
        *dirty = true;
        let content = &self.terrain.registry.0;
        let rest: Vec<_> = match (action, held) {
            (BloomeryAction::AddOre(count), Some(held)) => {
                player.spend(slot, count);
                Self::load(&mut inside.ore, ItemStack { count, ..held });
                Vec::new()
            },
            (BloomeryAction::AddCoal(count), Some(held)) => {
                player.spend(slot, count);
                Self::load(&mut inside.coal, ItemStack { count, ..held });
                Vec::new()
            },
            (BloomeryAction::Take, _) => {
                let blooms = inside.take(&def);
                self.reports.did(id, Feat::Bloom);
                let bags = &mut player.inventory;
                let rest =
                    blooms.and_then(|it| bags.put_back(slot, it, content));
                rest.into_iter().collect()
            },
            (BloomeryAction::Unload, _) => {
                let bags = &mut player.inventory;
                let left = Bloomery::unload(inside);
                left.filter_map(|it| bags.insert(it, content)).collect()
            },
            _ => Vec::new(),
        };
        player.queue_snapshot();
        self.no_room(id, pose, rest);
        Ok(())
    }

    /// Add pieces to those of the same kind that are inside already.
    pub(crate) fn load(inside: &mut Option<ItemStack>, more: ItemStack) {
        match inside {
            Some(there) => there.count += more.count,
            None => *inside = Some(more),
        }
    }
}
