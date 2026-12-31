//! Dip glowing iron and steel into water, which hardens it or cracks it.
use bevy::prelude::*;
use voxelith_core::{BlockPos, Feat, HeldSlot, ItemStack, Quench, QuenchStop};
use voxelith_protocol::{Noise, PlayerPose};

use crate::reports::Why;
use crate::{Edits, PlayerInventory, luck::Luck};

impl Edits<'_, '_> {
    /// Tell whether there is water in a cell, fresh or salt.
    pub(crate) fn is_water(&self, pos: BlockPos) -> bool {
        let block = self.terrain.block(pos);
        block.is_some_and(|block| self.content().blocks.is_fluid(block))
    }

    /// Ask the rule that the clients share what water does to the piece in this hand.
    pub(crate) fn dip(
        &self,
        slot: HeldSlot,
        player: &PlayerInventory,
    ) -> Option<Result<Quench, Why>> {
        let held = player.inventory.held(slot)?;
        let hours = self.clock.time().total_hours;
        let dip = self.content().quench(held, hours)?;
        Some(dip.map_err(|stop| QuenchStop::key(stop).into()))
    }

    /// Dip everything in this hand. Each piece takes its own chance, and whatever cracks leaves
    /// half of its metal. Returns what that sounds like.
    pub(crate) fn quench(
        &mut self,
        (id, pose): (Entity, &PlayerPose),
        slot: HeldSlot,
        player: &mut PlayerInventory,
        dip: Quench,
        luck: &mut Luck,
    ) -> Result<Noise, Why> {
        let held = player.inventory.held(slot).copied();
        let held = held.ok_or(Why::Idle)?;
        let risk = f32::from(dip.risk) / 100.;
        let rolls = (0..held.count).filter(|_| luck.f32() < risk);
        let cracked = rolls.count() as u16;
        let whole = held.count - cracked;
        tracing::debug!("{id} quenched {held:?}, and {cracked} cracked");
        player.inventory.take_held_count(slot, cracked);
        let done = ItemStack {
            count: whole,
            quality: dip.quality,
            hot: None,
            ..held
        };
        player.inventory.swap_held(slot, done);
        let content = &self.terrain.registry.0;
        let lost = ItemStack {
            count: cracked,
            ..held
        };
        let shards = content.shards(&lost);
        let rest = shards.and_then(|it| player.inventory.insert(it, content));
        player.queue_snapshot();
        self.no_room(id, pose, rest);
        if whole > 0 {
            self.reports.did(id, Feat::Quench);
        }
        Ok(if cracked > 0 {
            Noise::Crack
        } else {
            Noise::Quench
        })
    }
}
