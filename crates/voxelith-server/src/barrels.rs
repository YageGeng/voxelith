//! What a click does to a barrel, and what the hours do to an open one.
use bevy::prelude::*;
use voxelith_core::{
    Barrel, BarrelAction, BarrelClick, BarrelStop, BlockDef, BlockPos,
    CellNote, Feat, GameMode, HeldSlot, ItemStack,
};
use voxelith_protocol::{Noise, PlayerPose};

use crate::reports::Why;
use crate::{
    ChunkMap, Edits, PlayerInventory, luck::Luck, terrain::TerrainWriter,
};

impl ChunkMap {
    /// Look into the barrel in a cell. Without an entry it is empty.
    pub(crate) fn barrel(&self, pos: BlockPos) -> Barrel {
        let chunk = self.0.get(&pos.chunk());
        let known = chunk.and_then(|it| it.barrel(pos.local()));
        known.copied().unwrap_or_default()
    }
}

impl TerrainWriter<'_, '_> {
    /// Tell how many liters the block in a cell holds, if it is a barrel.
    pub(crate) fn barrel_holds(&self, pos: BlockPos) -> Option<u16> {
        self.registry.0.blocks.def(self.block(pos)?)?.barrel()
    }

    /// Change what is in a barrel, whose block stays the same. The clients hear of it at the
    /// end of the tick.
    pub(crate) fn set_barrel(&mut self, pos: BlockPos, barrel: Barrel) {
        self.ducts.stir(pos);
        let note = (!barrel.is_empty()).then_some(CellNote::Barrel(barrel));
        self.amend(pos, None, |chunk, index| chunk.set_note(index, note));
    }
}

impl Edits<'_, '_> {
    /// Pour, draw, soak, seal or open, and name the sound of it.
    pub(crate) fn barrel(
        &mut self,
        (id, pose): (Entity, &PlayerPose),
        pos: BlockPos,
        player: &mut PlayerInventory,
        (slot, careful): (HeldSlot, bool),
        luck: &mut Luck,
    ) -> Result<Noise, Why> {
        let block = self.terrain.block(pos).ok_or(Why::NotLoaded)?;
        let holds = self.content().blocks.def(block);
        let holds = holds.and_then(BlockDef::barrel).ok_or(Why::Idle)?;
        let mut barrel = self.terrain.chunks.barrel(pos);
        let hours = self.clock.time().total_hours;
        let held = player.inventory.held(slot).copied();
        let click = BarrelClick {
            held: held.as_ref(),
            careful,
            hours,
        };
        let content = &self.terrain.registry.0;
        let action = barrel.work(holds, click, content);
        tracing::debug!("{id} at the barrel {pos:?}: {action:?}");
        let action = action.ok_or(Why::Idle)?.map_err(BarrelStop::key)?;
        if held.is_none() && slot == HeldSlot::Offhand {
            return Err(Why::Rule("only the main hand handles a barrel"));
        }
        // The water is still there afterwards.
        if let BarrelAction::Quench(dip) = action {
            return self.quench((id, pose), slot, player, dip, luck);
        }
        let pays = player.mode == GameMode::Survival;
        let mut rest: Vec<ItemStack> = Vec::new();
        let noise = match (action, held) {
            (BarrelAction::Pour(vessel), Some(full)) => {
                let empty = ItemStack::fresh(vessel.empty, 1, content);
                let poured = vessel.poured(&full, content);
                let (poured, empty) = poured.zip(empty).ok_or(Why::Idle)?;
                // Creative players still hold the full one, so they get no empty one either.
                if pays {
                    rest.extend(player.exchange(slot, empty, content)?);
                }
                barrel.fill(poured, holds);
                Noise::Pour
            },
            (BarrelAction::Draw(vessel), Some(_)) => {
                let liquid = barrel.liquid.ok_or(Why::Idle)?;
                let full = vessel.filled(&liquid, content);
                let full = full.ok_or(Why::Idle)?;
                rest.extend(player.exchange(slot, full, content)?);
                barrel.drain(vessel.liters);
                Noise::Draw
            },
            (BarrelAction::Put(count), Some(goods)) => {
                player.spend(slot, count);
                barrel.add(ItemStack { count, ..goods });
                Noise::Draw
            },
            (BarrelAction::Take, None) => {
                let goods = barrel.goods.take().ok_or(Why::Idle)?;
                let stacks = goods.in_stacks(goods.count.into(), content);
                let bags = &mut player.inventory;
                rest.extend(stacks.filter_map(|it| bags.insert(it, content)));
                Noise::Draw
            },
            (BarrelAction::Seal, None) => {
                barrel.seal(hours);
                Noise::Lid
            },
            (BarrelAction::Open, None) => {
                if barrel.open(hours, content) {
                    self.reports.did(id, Feat::Seal);
                }
                Noise::Lid
            },
            _ => return Err(Why::Idle),
        };
        barrel.stir(content);
        player.queue_snapshot();
        self.terrain.set_barrel(pos, barrel);
        self.no_room(id, pose, rest);
        Ok(noise)
    }
}
