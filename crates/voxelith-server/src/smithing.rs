//! Put metal on anvils, hammer it into shape, and take it off again.
use std::{sync::Arc, time::Duration};

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    Bar, BlockDef, BlockPos, Content, Feat, GameMode, HammerBlow, HeldSlot,
    ItemId, ItemStack, Load, MendStop, Mending, Quality, Smithing, Workpiece,
};

use crate::{DropSpawn, Edits, PlayerInventory, ServerPlugin};

/// When the arm of a player is ready for another blow, by the clock that stops with the
/// world.
#[derive(Component, Default)]
pub(crate) struct HammerArm {
    ready: Duration,
}

impl HammerArm {
    /// Messages that a client sends at its pace can still arrive a little closer together.
    const JITTER: Duration = ServerPlugin::TICK.saturating_mul(2);

    /// Tell whether the last blow is long enough ago.
    fn is_ready(&self, now: Duration) -> bool {
        now + Self::JITTER >= self.ready
    }

    /// Begin the pause after a blow. Early blows make it longer, so they win nothing.
    fn rest(&mut self, now: Duration) {
        self.ready = self.ready.max(now) + HammerBlow::INTERVAL;
    }
}

/// The metal on a loaded anvil, checked for whoever wants to work on it.
struct Anvil<'a> {
    stack: ItemStack,
    piece: Workpiece<'a>,
    /// How high its working face is, in pixels.
    face: u8,
}

impl Edits<'_, '_> {
    /// Look at the metal on an anvil that a player reaches and that can take its blows.
    fn anvil<'a>(
        &self,
        player: Entity,
        pos: BlockPos,
        content: &'a Content,
    ) -> Result<Anvil<'a>, &'static str> {
        let block = self.reach().target(player, pos)?;
        self.reach().unhidden(pos)?;
        self.reach().exposed(player, pos)?;
        let def = content.blocks.def(block);
        let anvil =
            def.and_then(|def| Some((def.anvil()?, def.working_face())));
        let (tier, face) = anvil.ok_or("not an anvil")?;
        let stack = *self.terrain.chunks.anvil(pos).ok_or("an empty anvil")?;
        let piece = content.workpiece(&stack).ok_or("no metal to forge")?;
        if tier < piece.metal.anvil {
            return Err("the anvil is too soft for this metal");
        }
        Ok(Anvil { stack, piece, face })
    }

    /// Choose what becomes of the metal on an anvil, which is open until the first blow.
    pub(crate) fn begin_forging(
        &mut self,
        player: Entity,
        pos: BlockPos,
        output: ItemId,
    ) -> Result<(), &'static str> {
        let content = Arc::clone(&self.terrain.registry.0);
        let Anvil { stack, piece, .. } = self.anvil(player, pos, &content)?;
        if !piece.is_open() {
            return Err("already in work");
        }
        let shape = content.smithing.get(piece.metal.ingot, output);
        let shape = shape.ok_or("not a shape of this metal")?;
        let code = &content.items.def(output).expect("known item").code;
        tracing::debug!("{player} chose {code} for the metal at {pos:?}");
        let billet = ItemStack {
            item: piece.billet,
            load: Some(Load::Billet(shape.start())),
            ..stack
        };
        self.terrain.set_anvil(pos, Some(billet));
        Ok(())
    }

    /// Do one blow with the hammer in the main hand, and hand over whatever that finishes.
    /// Returns where the hammer has met the metal.
    pub(crate) fn hammer(
        &mut self,
        player: Entity,
        pos: BlockPos,
        blow: HammerBlow,
        inventory: &mut PlayerInventory,
        arm: &mut HammerArm,
    ) -> Result<DVec3, &'static str> {
        let content = Arc::clone(&self.terrain.registry.0);
        let Anvil { stack, piece, face } = self.anvil(player, pos, &content)?;
        let (shape, mut billet) = piece.shape.ok_or("no shape chosen")?;
        let main = inventory.inventory.main_hand();
        if !inventory.inventory.can_forge(main, &content, piece.metal) {
            return Err("no hammer that is hard enough in the main hand");
        }
        let hours = self.clock.time().total_hours;
        if !piece.metal.is_soft(&stack, hours) {
            return Err("too cold");
        }
        let bar = shape.strike(billet.bar, blow);
        let bar = bar.ok_or("nothing to do at this voxel")?;
        // Only metal can be hit, so the column has a voxel.
        let hit = Bar::voxel(face, blow.at, billet.bar.height(blow.at));
        let hit = hit.to_aabb(pos);
        let now = self.clock.elapsed;
        if !arm.is_ready(now) {
            return Err("too soon after the last one");
        }
        arm.rest(now);
        inventory.wear(inventory.inventory.main_hand(), &content);
        billet.split += (billet.bar.count() - bar.count()) as u8;
        billet.bar = bar;
        billet.struck = true;
        if bar == shape.goal {
            let scrap = piece.metal.scrap(billet.split);
            let scrap = ItemStack::fresh(piece.metal.bits, scrap, &content);
            self.finish_forging(player, pos, shape, scrap, inventory);
        } else {
            let stack = ItemStack {
                load: Some(Load::Billet(billet)),
                ..stack
            };
            self.terrain.set_anvil(pos, Some(stack));
        }
        Ok((hit.min + hit.max) / 2.)
    }

    /// Clear the anvil, and give the finished pieces and the scrap to whoever did the last
    /// blow.
    fn finish_forging(
        &mut self,
        player: Entity,
        pos: BlockPos,
        shape: &Smithing,
        scrap: Option<ItemStack>,
        inventory: &mut PlayerInventory,
    ) {
        let content = Arc::clone(&self.terrain.registry.0);
        let made = ItemStack::fresh(shape.output, shape.count, &content)
            .map(|made| made.of_quality(Quality::Forged, &content));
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
        self.reports.did(player, Feat::Forge);
    }

    /// Decide whether a player can repair what is in the main hand on this anvil.
    pub(crate) fn can_mend(
        &self,
        player: Entity,
        pos: BlockPos,
        inventory: &PlayerInventory,
    ) -> Result<Mending<'_>, &'static str> {
        let block = self.reach().target(player, pos)?;
        self.reach().unhidden(pos)?;
        self.reach().exposed(player, pos)?;
        let content = self.content();
        let def = content.blocks.def(block);
        let tier = def.and_then(BlockDef::anvil).ok_or("not an anvil")?;
        let taken = self.terrain.chunks.anvil(pos).is_some();
        let mending = inventory.inventory.mending((tier, taken), content);
        mending
            .ok_or("nothing to repair in the main hand")?
            .map_err(MendStop::key)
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

    /// Put metal from the main hand on an empty anvil, or take it off with an empty one.
    pub(crate) fn tend_anvil(
        &mut self,
        player: Entity,
        pos: BlockPos,
        slot: HeldSlot,
        inventory: &mut PlayerInventory,
    ) {
        if let Err(reason) = self.swap_anvil(player, pos, slot, inventory) {
            self.reports.refuse(player, "anvil", Some(pos), reason);
        }
    }

    /// Move one piece of metal between the caller's hand and the anvil that it has targeted.
    fn swap_anvil(
        &mut self,
        player: Entity,
        pos: BlockPos,
        slot: HeldSlot,
        inventory: &mut PlayerInventory,
    ) -> Result<(), &'static str> {
        const BARE: &str = "it takes tongs to hold something so hot";
        if slot != inventory.inventory.main_hand() {
            return Err("only the main hand reaches the anvil");
        }
        self.reach().exposed(player, pos)?;
        let content = Arc::clone(&self.terrain.registry.0);
        let hours = self.clock.time().total_hours;
        let held = inventory.inventory.held(slot).copied();
        let on_anvil = self.terrain.chunks.anvil(pos).copied();
        match (held, on_anvil) {
            (Some(held), None) => {
                let piece = content.workpiece(&held);
                let piece = piece.ok_or("nothing to forge in the hand")?;
                let block = self.reach().target(player, pos)?;
                let def = content.blocks.def(block);
                if def.and_then(BlockDef::anvil) < Some(piece.metal.anvil) {
                    return Err("the anvil is too soft for this metal");
                }
                if !inventory.inventory.can_touch(&held, hours, &content.items)
                {
                    return Err(BARE);
                }
                let stack = inventory.spend(slot, 1).ok_or("empty hand")?;
                tracing::debug!("{player} put metal on the anvil at {pos:?}");
                self.terrain.set_anvil(pos, Some(stack));
            },
            (None, Some(stack)) => {
                if !inventory.inventory.can_touch(&stack, hours, &content.items)
                {
                    return Err(BARE);
                }
                tracing::debug!("{player} took metal off the anvil at {pos:?}");
                self.terrain.set_anvil(pos, None);
                let bags = &mut inventory.inventory;
                let rest = bags.put_back(slot, stack, &content);
                if let Some(rest) = rest {
                    self.drop_above(player, pos, rest);
                }
                inventory.queue_snapshot();
            },
            (Some(_), Some(_)) => return Err("there is metal on it already"),
            (None, None) => {
                return Err("neither the hand nor the anvil has any");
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
