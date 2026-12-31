//! Cover raw pottery in its pit, until only fire is missing.
use bevy::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, CellState, FireState, HeldSlot, ItemStack, KilnAction,
    KilnStage, Lighter,
};

use crate::{Edits, PlayerInventory};

impl Edits<'_, '_> {
    /// Decide by the rules of the client what a stack does to a raw piece or its kiln.
    pub(crate) fn kiln_action(
        &self,
        pos: BlockPos,
        held: Option<&ItemStack>,
    ) -> Option<KilnAction> {
        let content = self.content();
        let kiln = content.kiln.as_ref()?;
        let step =
            kiln.step(pos, &content.blocks, |pos| self.terrain.cell(pos))?;
        step.choose(held, &self.terrain.fires.blocks, &content.items)
    }

    /// Do what one click can do to a raw piece or its kiln, which the caller has targeted.
    pub(crate) fn tend_kiln(
        &mut self,
        player: Entity,
        pos: BlockPos,
        slot: HeldSlot,
        inventory: &mut PlayerInventory,
    ) {
        // The next look at a walled kiln turns this piece into what has become of it.
        let raw = self.terrain.block(pos).unwrap_or(BlockId::AIR);
        if self.settled(pos, raw).is_err() {
            tracing::debug!("{player} waits for the kiln around {pos:?}");
            return;
        }
        match self.kiln_action(pos, inventory.inventory.held(slot)) {
            // Every cover is higher than the last one and would hold the feet of a player.
            Some(KilnAction::Cover(stage))
                if self.reach().overlaps_player(
                    pos,
                    stage.block,
                    BlockId::AIR,
                ) =>
            {
                tracing::debug!(
                    "{player} cannot cover the kiln at {pos:?}: player overlap"
                );
            },
            Some(KilnAction::Cover(stage)) => {
                self.cover(player, pos, stage, slot, inventory);
            },
            Some(KilnAction::Light(Lighter::Torch)) => {
                self.light(player, pos);
            },
            // Rubbing takes a timed HoldUse, and too little material waits for more.
            Some(KilnAction::Light(Lighter::Drill(_)) | KilnAction::TooFew)
            | None => {},
        }
    }

    /// Lay the next material over a raw piece and take all of it out of one hand.
    fn cover(
        &mut self,
        player: Entity,
        pos: BlockPos,
        stage: KilnStage,
        slot: HeldSlot,
        inventory: &mut PlayerInventory,
    ) {
        let cell = self.terrain.cell(pos).expect("kiln cell");
        let held = *inventory.inventory.held(slot).expect("kiln material");
        let used = ItemStack {
            count: stage.count,
            ..held
        };
        inventory.spend(slot, stage.count);
        let covered = CellState {
            block: stage.block,
            inner: Some(cell.occupant()),
        };
        self.apply(pos, covered);
        // The block shows some logs. Only the clock of the kiln knows which ones they are.
        if let Some((FireState::Kiln { logs, .. }, _)) =
            self.terrain.chunks.fire_mut(pos)
        {
            *logs = Some(used);
        }
        let def = self.content().items.def(used.item);
        tracing::debug!(
            "{player} covered the kiln at {pos:?} with {} {}",
            used.count,
            def.expect("held item").code
        );
    }
}
