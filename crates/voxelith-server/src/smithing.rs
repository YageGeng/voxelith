//! Put metal on anvils, hammer it into shape, and take it off again.
use std::sync::Arc;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    AnvilAction, AnvilStop, AnvilView, Bar, BlockPos, Content, Feat, GameMode,
    HammerBlow, HammerMode, HeldSlot, Hot, ItemId, ItemStack, Load, Mending,
    Metal, Quality, Smithing, Workpiece,
};

use voxelith_protocol::Noise;

use crate::reports::Why;
use crate::{DropSpawn, Edits, PlayerInventory, budget::Cooldown};

/// When the arm of a player is ready for another blow.
#[derive(Component, Default)]
pub(crate) struct HammerArm(Cooldown);

impl Edits<'_, '_> {
    /// Look at an anvil that a player reaches, together with what lies on it.
    fn anvil<'a>(
        &self,
        player: Entity,
        pos: BlockPos,
        content: &'a Content,
    ) -> Result<AnvilView<'a>, Why> {
        let block = self.reach().station(player, pos)?;
        let metal = self.terrain.chunks.anvil(pos).copied();
        content.anvil(block, metal).ok_or(Why::Rule("not an anvil"))
    }

    /// Choose what becomes of the metal on an anvil, which is open until the first blow.
    pub(crate) fn begin_forging(
        &mut self,
        player: Entity,
        pos: BlockPos,
        output: ItemId,
    ) -> Result<(), Why> {
        let content = Arc::clone(&self.terrain.registry.0);
        let anvil = self.anvil(player, pos, &content)?;
        let piece = anvil.piece().map_err(AnvilStop::key)?;
        if !piece.is_open() {
            return Err(Why::Rule("already in work"));
        }
        let shape = content.smithing.get(piece.metal.ingot, output);
        let shape = shape.ok_or("not a shape of this metal")?;
        let code = &content.items.def(output).expect("known item").code;
        tracing::debug!("{player} chose {code} for the metal at {pos:?}");
        // A changed pack can have lost the shape of several ingots that have joined. All of
        // them go into the new one, or come back.
        let joined = anvil.metal.and_then(|stack| match stack.load? {
            Load::Billet(old) => Some(old.voxels() / Bar::INGOT),
            Load::Melt(_) => None,
        });
        let mut left = joined.unwrap_or(1).saturating_sub(1) as u16;
        let mut billet = shape.start();
        while left > 0
            && let Some(more) = shape.weld(&billet)
        {
            billet = more;
            left -= 1;
        }
        let stack = anvil.metal.map(|stack| ItemStack {
            item: piece.billet,
            load: Some(Load::Billet(billet)),
            ..stack
        });
        self.terrain.set_anvil(pos, stack);
        if left > 0
            && let Some(ingots) =
                ItemStack::fresh(piece.metal.ingot, left, &content)
        {
            self.drop_above(player, pos, ingots);
        }
        Ok(())
    }

    /// Do one blow with the hammer in the main hand, and hand over whatever that finishes.
    /// Returns where the hammer has met the metal, and what that sounds like.
    pub(crate) fn hammer(
        &mut self,
        player: Entity,
        pos: BlockPos,
        blow: HammerBlow,
        inventory: &mut PlayerInventory,
        arm: &mut HammerArm,
    ) -> Result<(Noise, DVec3), Why> {
        let content = Arc::clone(&self.terrain.registry.0);
        // Whoever sends too many blows gets none of them worked out.
        let now = self.clock.elapsed;
        if arm.0.due(now).is_none() {
            return Err(Why::Rule("too soon after the last one"));
        }
        let anvil = self.anvil(player, pos, &content)?;
        let hours = self.clock.time().total_hours;
        let work = anvil.struck_by(&inventory.inventory, hours);
        let (metal, shape, mut billet) = work.map_err(AnvilStop::key)?;
        let bar = shape.strike(billet.bar, blow);
        let bar = bar.ok_or("nothing to do at this voxel")?;
        // Only metal can be hit, so the column has a voxel.
        let height = billet.bar.height(blow.at);
        let hit = Bar::voxel(anvil.face, blow.at, height).to_aabb(pos);
        arm.0.rest(now, HammerBlow::INTERVAL);
        inventory.wear(inventory.inventory.main_hand(), &content);
        billet.split += (billet.bar.count() - bar.count()) as u8;
        billet.bar = bar;
        billet.struck = true;
        if bar == shape.goal {
            let done = (metal, shape, billet.split);
            self.finish_forging(player, pos, done, inventory);
        } else {
            let stack = anvil.metal.map(|stack| ItemStack {
                load: Some(Load::Billet(billet)),
                ..stack
            });
            self.terrain.set_anvil(pos, stack);
        }
        // Slag is brittle.
        let cuts = shape.refines && blow.mode == HammerMode::Split;
        let noise = if cuts { Noise::Slag } else { Noise::Hammer };
        Ok((noise, (hit.min + hit.max) / 2.))
    }

    /// Clear the anvil, and give the finished pieces and the bits of all voxels that came off
    /// to whoever did the last blow.
    fn finish_forging(
        &mut self,
        player: Entity,
        pos: BlockPos,
        (metal, shape, split): (&Metal, &Smithing, u8),
        inventory: &mut PlayerInventory,
    ) {
        let content = Arc::clone(&self.terrain.registry.0);
        // Slag is no metal.
        let scrap = if shape.refines { 0 } else { metal.scrap(split) };
        let scrap = (scrap > 0)
            .then(|| ItemStack::fresh(metal.bits, scrap, &content))
            .flatten();
        let made =
            ItemStack::fresh(shape.output, shape.count, &content).map(|made| {
                // An ingot is only the beginning of something.
                let quality = if shape.refines {
                    Quality::Plain
                } else {
                    Quality::Forged
                };
                made.of_quality(quality, &content)
            });
        let code = content.items.def(shape.output).map(|def| &*def.code);
        tracing::debug!(
            "{player} forged {} at {pos:?}",
            code.unwrap_or_default()
        );
        self.terrain.set_anvil(pos, None);
        for stack in [made, scrap].into_iter().flatten() {
            if let Some(rest) = inventory.inventory.insert(stack, &content) {
                self.drop_above(player, pos, rest);
            }
        }
        inventory.queue_snapshot();
        self.reports.did(
            player,
            match shape.refines {
                true if metal.is_baked() => Feat::Steel,
                true => Feat::Refine,
                false => Feat::Forge,
            },
        );
    }

    /// Decide whether a player can repair what is in the main hand on this anvil.
    pub(crate) fn can_mend(
        &self,
        player: Entity,
        pos: BlockPos,
        inventory: &PlayerInventory,
    ) -> Result<Mending<'_>, Why> {
        let content = self.content();
        let AnvilView { tier, metal, .. } = self.anvil(player, pos, content)?;
        let anvil = (tier, metal.is_some());
        let mending = inventory.inventory.mending(anvil, content);
        mending
            .ok_or("nothing to repair in the main hand")?
            .map_err(|stop| stop.key().into())
    }

    /// Repair what is in the main hand for some metal out of the bags and one use of the
    /// hammer in the other hand.
    pub(crate) fn mend(
        &mut self,
        player: Entity,
        pos: BlockPos,
        inventory: &mut PlayerInventory,
    ) {
        let Ok(mending) = self.can_mend(player, pos, inventory) else {
            return;
        };
        let pays = inventory.mode == GameMode::Survival;
        tracing::debug!("{player} repairs {:?} at {pos:?}", mending.mended);
        inventory.inventory.mend(&mending, pays);
        inventory.queue_snapshot();
        inventory.wear(HeldSlot::Offhand, self.content());
        self.reports.did(player, Feat::Mend);
    }

    /// Move one piece of metal between the main hand and an anvil.
    pub(crate) fn swap_anvil(
        &mut self,
        player: Entity,
        pos: BlockPos,
        slot: HeldSlot,
        inventory: &mut PlayerInventory,
    ) -> Result<(), Why> {
        if slot != inventory.inventory.main_hand() {
            return Err(Why::Rule("only the main hand reaches the anvil"));
        }
        let content = Arc::clone(&self.terrain.registry.0);
        let anvil = self.anvil(player, pos, &content)?;
        let hours = self.clock.time().total_hours;
        let used = anvil.used_by(&inventory.inventory, hours);
        let used =
            used.ok_or("neither the hand nor the anvil has any metal")?;
        match used.map_err(AnvilStop::key)? {
            AnvilAction::Lay(_) => {
                let stack = inventory.spend(slot, 1).ok_or("empty hand")?;
                tracing::debug!("{player} put metal on the anvil at {pos:?}");
                self.terrain.set_anvil(pos, Some(stack));
            },
            AnvilAction::Weld(billet) => {
                let held = inventory.spend(slot, 1).ok_or("empty hand")?;
                tracing::debug!("{player} joined two ingots at {pos:?}");
                // No blow would help any more if everything has its place by now.
                if let Ok(Workpiece {
                    metal,
                    shape: Some((shape, _)),
                    ..
                }) = anvil.piece()
                    && billet.bar == shape.goal
                {
                    let done = (metal, shape, billet.split);
                    self.finish_forging(player, pos, done, inventory);
                    return Ok(());
                }
                let stack = anvil.metal.map(|metal| {
                    // All of the ingots share their heat.
                    let there = billet.voxels() / Bar::INGOT;
                    let parts = f64::from(there.max(1));
                    let old = metal.degrees(hours) * (parts - 1.);
                    let heat = (old + held.degrees(hours)) / parts;
                    ItemStack {
                        load: Some(Load::Billet(billet)),
                        hot: Some(Hot::rounded(heat, hours)),
                        ..metal
                    }
                });
                self.terrain.set_anvil(pos, stack);
            },
            AnvilAction::Take => {
                tracing::debug!("{player} took metal off the anvil at {pos:?}");
                self.terrain.set_anvil(pos, None);
                let bags = &mut inventory.inventory;
                let rest = anvil
                    .metal
                    .and_then(|stack| bags.put_back(slot, stack, &content));
                if let Some(rest) = rest {
                    self.drop_above(player, pos, rest);
                }
                inventory.queue_snapshot();
            },
        }
        Ok(())
    }

    /// Drop what a player has no room for on top of an anvil, which fills its own cell.
    fn drop_above(&mut self, player: Entity, pos: BlockPos, stack: ItemStack) {
        let above = BlockPos(pos.0 + IVec3::Y);
        self.overflow(player, DropSpawn::at_block(above, stack));
    }
}
