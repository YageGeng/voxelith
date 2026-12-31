//! What players make at querns, presses, bins and pans.
use bevy::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, BlockRole, Feat, GameMode, HeldSlot, Ingredient,
    ItemStack, PartKind, PowerPart, Process, ToolKind, Tub,
};
use voxelith_protocol::{Noise, PlayerPose};

use crate::power::Yard;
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
        if process.is_wet(&content.items)
            && self.tub(pos, process, held).is_none()
        {
            return Err("press.tub".into());
        }
        if !process.is_fed_by(held) {
            return Err(Why::Rule("too little in the hand for one batch"));
        }
        Ok(process)
    }

    /// Let everything liquid in one batch run into the barrel below a station, if there is room
    /// for all of it.
    fn tub(
        &self,
        pos: BlockPos,
        process: &Process,
        held: Option<&ItemStack>,
    ) -> Option<Tub> {
        let below = BlockPos(pos.0 - IVec3::Y);
        let tub = Tub {
            holds: self.terrain.barrel_holds(below)?,
            barrel: self.terrain.chunks.barrel(below),
        };
        process.runs_into(tub, held, self.content())
    }

    /// Turn one batch out of the hand into its products, which never get lost: what finds
    /// no room falls to the feet. Name the sound that the work of a tool makes.
    pub(crate) fn process(
        &mut self,
        player: Entity,
        pose: &PlayerPose,
        pos: BlockPos,
        slot: HeldSlot,
        inventory: &mut PlayerInventory,
    ) -> Option<Noise> {
        let process = match self.batch(player, pos, slot, inventory) {
            Ok(process) => process,
            Err(reason) => {
                self.reports.refuse(player, "process", Some(pos), reason);
                return None;
            },
        };
        let content = self.content();
        let (block, station) = (self.terrain.block(pos), process.station);
        let becomes =
            block.and_then(|block| process.next(block, &content.blocks));
        let wears = process.tool.is_some();
        let power = &content.power;
        let tends = block.is_some_and(|it| {
            power.mended(it).is_some() && power.mended(it) == becomes
        });
        let part = block.and_then(|it| power.part(it));
        // Whatever stays on a hub is as old as before, whether somebody sweeps the snow off it or
        // changes some of its sails. Only a new sail makes worn ones good again.
        let sails = |block: Option<BlockId>| {
            let part = block.and_then(|it| power.part(it));
            part.is_some_and(|it| it.kind.sails() > 0)
        };
        let sweeps = block.is_some_and(|it| power.is_snowy(it));
        let stays = sails(block) && sails(becomes) && (sweeps || !tends);
        let age = stays.then(|| self.terrain.tended(pos)).flatten();
        let greases =
            tends && part.is_some_and(|it| it.kind == PartKind::Bearing);
        let wet = process.is_wet(&content.items);
        let tub =
            wet.then(|| self.tub(pos, process, inventory.inventory.held(slot)));
        let noise = match process.tool {
            _ if process.crushes => Some(Noise::Crushing),
            _ if greases => Some(Noise::Grease),
            Some(Ingredient::Tool(ToolKind::Hammer, _)) => {
                Some(Noise::Crushing)
            },
            Some(Ingredient::Tool(ToolKind::Knife, _)) => Some(Noise::Scrape),
            _ => None,
        };
        let mut products =
            process.products(inventory.inventory.held(slot), content);
        // A creative player still holds the full vessel, so no empty one is left either.
        let held = inventory.inventory.held(slot);
        let full = held.filter(|_| inventory.mode == GameMode::Creative);
        let left = full.and_then(|full| content.emptied(full.item));
        products.retain(|made| {
            Some(made.item) != left && !content.items.is_liquid(made.item)
        });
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
        if let Some(tub) = tub.flatten() {
            let below = BlockPos(pos.0 - IVec3::Y);
            self.terrain.set_barrel(below, tub.barrel);
        }
        if let Some(hour) = age {
            self.terrain.tend(pos, hour);
        } else if tends {
            self.tend(pos);
        }
        if tends {
            self.reports.did(player, Feat::Tend);
        }
        if greases {
            self.grease(pos);
        }
        self.stir(player, pos, station);
        self.no_room(player, pose, rest);
        noise
    }

    /// Go on with the same lump of grease to the nearest dry bearings of the network.
    fn grease(&mut self, first: BlockPos) {
        let yard = Yard {
            chunks: &self.terrain.chunks,
            content: self.content(),
        };
        let dry = self.terrain.machinery.dry_around(first, &yard);
        let fresh = |&pos: &BlockPos| {
            let block = yard.chunks.block(pos)?;
            Some((pos, yard.content.power.mended(block)?))
        };
        let others = dry.iter().filter(|it| **it != first).filter_map(fresh);
        let cells: Vec<_> = others
            .take(PowerPart::GREASED - 1)
            .map(|(pos, it)| (pos, it.into()))
            .collect();
        self.apply_all(&cells);
        for (pos, _) in cells {
            self.tend(pos);
        }
    }
}
