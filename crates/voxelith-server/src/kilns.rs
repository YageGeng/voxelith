//! Cover raw pottery in its pit, and light the finished kiln.
use bevy::prelude::*;
use voxelith_core::{
    BlockPos, CellState, FireState, GameMode, HeldSlot, ItemStack, KilnAction,
    KilnStage, PitAction,
};

use crate::{Edits, PlayerInventory};

impl Edits<'_, '_> {
    /// Decide by the rules of the client what a stack does to a raw piece or its kiln.
    fn kiln_action(
        &self,
        pos: BlockPos,
        held: Option<&ItemStack>,
    ) -> Option<KilnAction> {
        let content = self.content();
        let kiln = content.kiln.as_ref()?;
        let step =
            kiln.step(pos, &content.blocks, |pos| self.terrain.cell(pos))?;
        step.choose(held, content)
    }

    /// Do what one click can do to a raw piece or its kiln, which the caller has targeted.
    pub(crate) fn tend_kiln(
        &mut self,
        player: Entity,
        pos: BlockPos,
        slot: HeldSlot,
        inventory: &mut PlayerInventory,
    ) {
        let held = inventory.inventory.held(slot);
        match self.kiln_action(pos, held) {
            Some(KilnAction::Cover(stage)) => {
                match self.cover(pos, stage, slot, inventory) {
                    Ok(used) => {
                        let def = self.content().items.def(used.item);
                        tracing::debug!(
                            "{player} covered the kiln at {pos:?} with {} {}",
                            used.count,
                            def.expect("held item").code
                        );
                    },
                    Err(reason) => tracing::debug!(
                        "{player} cannot cover the kiln at {pos:?}: {reason}"
                    ),
                }
            },
            Some(KilnAction::Light) => self.light(player, pos),
            // Rubbing takes a timed HoldUse, and too little material waits for more.
            Some(KilnAction::Ignite(_) | KilnAction::TooFew) | None => {},
        }
    }

    /// Lay the next material over a raw piece and take all of it out of one hand.
    ///
    /// Returns what the kiln now contains of this material.
    fn cover(
        &mut self,
        pos: BlockPos,
        stage: KilnStage,
        slot: HeldSlot,
        inventory: &mut PlayerInventory,
    ) -> Result<ItemStack, &'static str> {
        let cell = self.terrain.cell(pos).ok_or("chunk not loaded")?;
        // Every cover is higher than the last one and would hold the feet of a player.
        if self.overlaps_player(pos, stage.block) {
            return Err("player overlap");
        }
        let held = *inventory.inventory.held(slot).ok_or("empty hand")?;
        let used = ItemStack {
            count: stage.count,
            ..held
        };
        if inventory.mode == GameMode::Survival {
            inventory.inventory.take_held_count(slot, stage.count);
            inventory.queue_snapshot();
        }
        let covered = CellState {
            block: stage.block,
            inner: Some(cell.occupant()),
        };
        self.apply(pos, Some(covered));
        // The block shows some logs. Only the clock of the kiln knows which ones they are.
        if let Some((FireState::Kiln { logs, .. }, _)) =
            self.terrain.chunks.fire_mut(pos)
        {
            *logs = Some(used);
        }
        Ok(used)
    }

    /// Check whether a drill would light the target at this moment.
    pub(crate) fn can_ignite(
        &self,
        player: Entity,
        pos: BlockPos,
        drill: &ItemStack,
    ) -> bool {
        let Ok(block) = self.target(player, pos) else {
            return false;
        };
        let blocks = self.terrain.fires.blocks;
        if let Some(lit) = blocks.pit_lit(block) {
            let fire = self.terrain.chunks.fire(pos);
            let fuel = fire.map_or(0., FireState::hours_left);
            // The hold channel must still win the shared priority rule at completion.
            let items = &self.content().items;
            let action = blocks.choose(lit, fuel, None, Some(drill), items);
            return matches!(action, Some(PitAction::Ignite(_)));
        }
        let action = self.kiln_action(pos, Some(drill));
        matches!(action, Some(KilnAction::Ignite(_)))
    }

    /// Light a pit or a kiln, whose fuel and stage the caller has checked.
    pub(crate) fn light(&mut self, player: Entity, pos: BlockPos) {
        let blocks = self.terrain.fires.blocks;
        let cell = self.terrain.cell(pos);
        if let Some(lit) = cell.and_then(|cell| blocks.kindled(cell)) {
            tracing::debug!("{player} lit the fire at {pos:?}");
            self.apply(pos, Some(lit));
        }
    }
}
