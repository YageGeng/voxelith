//! What players make at querns, presses, bins and pans.
use bevy::prelude::*;
use voxelith_core::{BlockPos, BlockRole, HeldSlot, Process};
use voxelith_protocol::PlayerPose;

use crate::reports::Why;
use crate::{Edits, PlayerInventory};

impl Edits<'_, '_> {
    /// Find what this hand can do at a station in reach, with enough material for a batch.
    pub(crate) fn batch(
        &self,
        player: Entity,
        pos: BlockPos,
        slot: HeldSlot,
        inventory: &PlayerInventory,
    ) -> Result<&Process, Why> {
        let station = self.reach().station(player, pos)?;
        let content = self.content();
        if content.role(station) != BlockRole::Station {
            return Err(Why::Rule("hands have no work to do there"));
        }
        let held = inventory.inventory.held(slot);
        let process = content
            .processing
            .find(station, held, &content.items)
            .ok_or("the hand holds nothing for this station")?;
        // Only some of the work at a station needs this, as its file says.
        if process.exposed {
            self.reach().exposed(player, pos)?;
        }
        // A full bin has a lid, which must not close on somebody inside.
        let next = process.next(station, &content.blocks);
        if next.is_none() && process.becomes.is_some() {
            return Err(Why::Rule("this station has no such next look"));
        }
        if next.is_some_and(|next| {
            self.reach().overlaps_player(pos, next, station)
        }) {
            return Err(Why::Crowded);
        }
        // Neither a flame nor anything else that water takes no part in comes about in it.
        let cell = self.terrain.cell(pos).ok_or(Why::NotLoaded)?;
        if next.is_some_and(|next| content.blocks.placed(cell, next).is_none())
        {
            return Err(Why::Rule("the station is under water"));
        }
        let other = inventory.inventory.other_hand(slot);
        let tool = inventory.inventory.held(other);
        if !process.is_wielded(tool, &content.items) {
            return Err(Why::Rule("the other hand lacks the tool"));
        }
        if !process.is_fed_by(held) {
            return Err(Why::Rule("too little in the hand for one batch"));
        }
        Ok(process)
    }

    /// Turn one batch out of the hand into its products, which never get lost: what finds
    /// no room falls to the feet. Tell whether ore has gone to pieces.
    pub(crate) fn process(
        &mut self,
        player: Entity,
        pose: &PlayerPose,
        pos: BlockPos,
        slot: HeldSlot,
        inventory: &mut PlayerInventory,
    ) -> bool {
        let process = match self.batch(player, pos, slot, inventory) {
            Ok(process) => process,
            Err(reason) => {
                self.reports.refuse(player, "process", Some(pos), reason);
                return false;
            },
        };
        let content = self.content();
        let (block, station) = (self.terrain.block(pos), process.station);
        let becomes =
            block.and_then(|block| process.next(block, &content.blocks));
        let (wears, crushes) = (process.tool.is_some(), process.crushes);
        let products =
            process.products(inventory.inventory.held(slot), content);
        tracing::debug!("{player} made {products:?} at {pos:?}");
        if let Some(input) = process.input {
            inventory.spend(slot, input.count);
        }
        let mut rest: Vec<_> = products
            .into_iter()
            .filter_map(|made| inventory.inventory.insert(made, content))
            .collect();
        if wears {
            let other = inventory.inventory.other_hand(slot);
            rest.extend(inventory.wear_one(other, content));
        }
        inventory.queue_snapshot();
        if let Some(becomes) = becomes {
            let blocks = &content.blocks;
            let ripens =
                blocks.def(becomes).is_some_and(|def| def.timed().is_some());
            self.apply(pos, becomes.into());
            if ripens {
                self.tend(pos);
            }
        }
        self.stir(player, pos, station);
        self.no_room(player, pose, rest);
        crushes
    }
}
