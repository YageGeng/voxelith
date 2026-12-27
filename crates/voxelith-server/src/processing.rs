//! What players make at querns, presses, bins and pans.
use bevy::prelude::*;
use voxelith_core::{BlockPos, HeldSlot, Process};
use voxelith_protocol::PlayerPose;

use crate::{DropSpawn, Edits, PlayerInventory};

impl Edits<'_, '_> {
    /// The only refusal that players hear about, because they cannot see it coming.
    pub(crate) const CROWDED: &str = "somebody is in the way";

    /// Find what this hand can do at a station in reach, with enough material for a batch.
    pub(crate) fn batch(
        &self,
        player: Entity,
        pos: BlockPos,
        slot: HeldSlot,
        inventory: &PlayerInventory,
    ) -> Result<&Process, &'static str> {
        let station = self.target(player, pos)?;
        self.unhidden(pos)?;
        let content = self.content();
        // Nor does anybody reach through a wall for eggs or honey, or into a trough.
        let bees = content.bees.as_ref();
        if content.traps.of(station).is_some()
            || bees.is_some_and(|bees| bees.stage(station).is_some())
            || content.stables.at(station).next().is_some()
        {
            self.exposed(player, pos)?;
        }
        let held = inventory.inventory.held(slot);
        let process = content
            .processing
            .find(station, held, &content.items)
            .ok_or("the hand holds nothing for this station")?;
        // A full bin has a lid, which must not close on somebody inside.
        if process
            .becomes
            .is_some_and(|next| self.overlaps_player(pos, next, station))
        {
            return Err(Self::CROWDED);
        }
        let needed = process.input.map_or(0, |input| input.count);
        if held.map_or(0, |stack| stack.count) < needed {
            return Err("too little in the hand for one batch");
        }
        Ok(process)
    }

    /// Turn one batch out of the hand into its products, which never get lost: what finds
    /// no room falls to the feet.
    pub(crate) fn process(
        &mut self,
        player: Entity,
        pose: &PlayerPose,
        pos: BlockPos,
        slot: HeldSlot,
        inventory: &mut PlayerInventory,
    ) {
        let process = match self.batch(player, pos, slot, inventory) {
            Ok(process) => process,
            Err(reason) => {
                self.refuse(player, "process", Some(pos), reason);
                return;
            },
        };
        let content = self.content();
        let (becomes, station) = (process.becomes, process.station);
        let products =
            process.products(inventory.inventory.held(slot), content);
        tracing::debug!("{player} made {products:?} at {pos:?}");
        if let Some(input) = process.input {
            inventory.inventory.take_held_count(slot, input.count);
        }
        let rest: Vec<_> = products
            .into_iter()
            .filter_map(|made| inventory.inventory.insert(made, content))
            .collect();
        inventory.queue_snapshot();
        if let Some(becomes) = becomes {
            let blocks = &content.blocks;
            let ripens = blocks
                .def(becomes)
                .is_some_and(|def| def.regrows().is_some());
            self.apply(pos, becomes.into());
            if ripens {
                self.tend(pos);
            }
        }
        self.stir(player, pos, station);
        for stack in rest {
            self.overflow(player, DropSpawn::at_feet(pose, stack));
        }
    }
}
