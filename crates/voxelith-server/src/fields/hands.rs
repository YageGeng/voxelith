//! What players do to farmland and its crops by hand.
use bevy::{math::IVec3, prelude::Entity};
use voxelith_core::{
    BlockId, BlockPos, BlockRole, Crop, Farm, Feat, GameMode, Glut, HeldSlot,
    ItemStack, ToolKind,
};
use voxelith_protocol::PlayerPose;

use crate::{
    ChunkMap, Edits, PlayerInventory, terrain::TerrainWriter, world::Half,
};

/// What a sickle cuts with one stroke. It never touches a crop that still grows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Swath {
    /// Grass and reeds, which only a blade makes anything of.
    Grass,
    /// Ripe crops, on farmland as well as in the wild.
    Ripe,
}

impl Edits<'_, '_> {
    /// Start a crop over on the farmland below a seed that has just been placed.
    pub(crate) fn sow(
        &mut self,
        player: Entity,
        pos: BlockPos,
        block: BlockId,
    ) {
        let Some(crop) = self.content().blocks.crop(block) else {
            return;
        };
        if crop.stage(block) != Some(0) {
            return;
        }
        tracing::debug!("{player} sowed {} at {pos:?}", crop.code);
        let soil = BlockPos(pos.0 - IVec3::Y);
        if self.rotates(soil, crop) {
            self.reports.did(player, Feat::Rotate);
        }
        let temperature = self.temperature(soil);
        self.terrain.edit_farms([soil], |farm, crop| {
            if let Some(crop) = crop {
                farm.sow(crop, temperature);
            }
        });
        self.reports.did(player, Feat::Sow);
    }

    /// Tell whether a crop leaves the scarcest nutrients of used soil alone, and finds
    /// enough of the others.
    fn rotates(&self, soil: BlockPos, crop: &Crop) -> bool {
        let used = self.environment.worked_soil;
        let fertility = self
            .terrain
            .block(soil)
            .and_then(|id| self.content().blocks.def(id)?.fertility());
        let farm = self.terrain.chunks.farm(soil);
        fertility.zip(farm).is_some_and(|(fertility, farm)| {
            // New soil is full up to here, whatever ash adds to the limit.
            let missing =
                farm.nutrients.map(|level| fertility.nutrients() - level);
            let most = missing.into_iter().fold(0., f32::max);
            // Thin soil gives less, so crops take less out of it.
            most + Farm::SLACK >= used * fertility.output()
                && missing
                    .iter()
                    .zip(crop.needs)
                    .all(|(&gap, need)| gap + Farm::SLACK < most || need <= 0.)
                && Farm::lacks(crop, farm.nutrients).is_none()
        })
    }

    /// Spread the fertilizer in the hand on a field, and tell whether it was for that.
    pub(crate) fn fertilize(
        &mut self,
        player: Entity,
        pos: BlockPos,
        slot: HeldSlot,
        inventory: &mut PlayerInventory,
    ) -> bool {
        let content = self.content();
        let held = inventory.inventory.held(slot);
        let def = held.and_then(|stack| content.items.def(stack.item));
        let Some((fertilizer, soil)) = def
            .and_then(|def| def.fertilizer)
            .zip(content.blocks.watered(pos, |at| self.terrain.cell(at)))
        else {
            return false;
        };
        let farm = self.terrain.chunks.farm(soil);
        let glut = farm.map(|farm| fertilizer.glut(farm.feed, farm.ash));
        let reason = match glut {
            Some(None) => None,
            Some(Some(Glut::Feed)) => {
                Some("the last fertilizer still lies there")
            },
            Some(Some(Glut::Ash)) => Some("the soil takes no more ash"),
            None => Some("no record of the farmland"),
        };
        if let Some(reason) = reason {
            self.reports.refuse(player, "fertilize", Some(pos), reason);
            return true;
        }
        // A job in flight still holds the poorer soil.
        self.environment.edited(soil.column());
        self.terrain.edit_farms([soil], |farm, _| {
            farm.feed(&fertilizer);
        });
        inventory.spend(slot, 1);
        tracing::debug!("{player} spread {fertilizer:?} on {soil:?}");
        self.reports.did(player, Feat::Feed);
        true
    }

    /// Tick off a ripe crop that somebody has taken off the farmland below this cell.
    pub(crate) fn harvested(&mut self, player: Entity, crop: BlockPos) {
        self.reports.did(player, Feat::Harvest);
        let soil = BlockPos(crop.0 - IVec3::Y);
        // The roof of this moment counts, and the last one that was seen only if part of the room
        // is not there.
        let TerrainWriter {
            rooms,
            chunks,
            registry,
            ..
        } = &mut self.terrain;
        let known = chunks.farm(soil).map_or(0., |farm| farm.glass);
        let glass = rooms.glass_above(crop, chunks, &registry.0.blocks);
        if glass.unwrap_or(known) > 0. {
            self.reports.did(player, Feat::Glass);
        }
    }

    /// Read the weather that a crop feels at this moment.
    fn temperature(&self, pos: BlockPos) -> f32 {
        let model = &self.environment.simulation.model;
        model.temperature(pos, self.clock.time())
    }

    /// Harvest a crop by hand that the caller knows to be ripe.
    ///
    /// A wild plant stays and becomes a young one. Only a crop that somebody sowed counts
    /// as a harvest for the handbook.
    pub(crate) fn reap(
        &mut self,
        player: Entity,
        pos: BlockPos,
        block: BlockId,
    ) {
        let Some(crop) = self.content().blocks.crop(block) else {
            return;
        };
        // The caller has brought both kinds up to this hour.
        let wild = crop.wild.filter(|wild| wild.ripe == block);
        tracing::debug!("{player} harvested {} at {pos:?}", crop.code);
        let left = wild.map_or(BlockId::AIR, |wild| wild.young);
        self.terrain.spill(pos, left.into(), pos, None, false);
        self.apply(pos, left.into());
        if wild.is_some() {
            self.tend(pos);
        } else {
            self.harvested(player, pos);
        }
    }

    /// Harvest a crop that the caller knows to be ripe, and with a sickle whatever else is
    /// ripe around it.
    pub(crate) fn harvest(
        &mut self,
        player: Entity,
        pos: BlockPos,
        block: BlockId,
        slot: HeldSlot,
        inventory: &mut PlayerInventory,
    ) {
        if self.sickle(slot, inventory).is_none() {
            self.reap(player, pos, block);
            return;
        }
        let stroke = (pos, Swath::Ripe);
        self.mow(slot, stroke, inventory, |edits, at, block, _| {
            edits.reap(player, at, block);
        });
    }

    /// Tell how many cells the sickle in this hand reaches in a row, if there is one.
    pub(crate) fn sickle(
        &self,
        slot: HeldSlot,
        inventory: &PlayerInventory,
    ) -> Option<u8> {
        let items = &self.content().items;
        let held = inventory.inventory.held(slot)?;
        held.usable_tool(items)
            .filter(|&tool| tool == ToolKind::Sickle)?;
        Some(items.def(held.item)?.tool.as_ref()?.sweep)
    }

    /// Tell what a sickle takes the plant in a cell for, and where its lower half stands.
    pub(crate) fn swath(&self, pos: BlockPos) -> Option<(BlockPos, Swath)> {
        let content = self.content();
        let block = content.blocks.target(self.terrain.cell(pos)?);
        if content.role(block) == BlockRole::Harvest {
            return Some((pos, Swath::Ripe));
        }
        let (root, block) = match self.terrain.half(pos, block) {
            Some(Half::Found(at, half)) if at.0.y < pos.0.y => {
                (at, content.blocks.target(half))
            },
            _ => (pos, block),
        };
        let mining = &content.blocks.def(block)?.mining;
        let mut drops = mining.drops.iter();
        let grass = mining.hardness == 0.
            && drops.any(|it| it.tool == Some(ToolKind::Knife));
        grass.then_some((root, Swath::Grass))
    }

    /// Cut a plant with the sickle in the hand, and then all plants of the same swath around
    /// it for as long as the sickle lasts. Each of them wears it down by one, and yields
    /// what it would have yielded alone.
    pub(crate) fn mow(
        &mut self,
        slot: HeldSlot,
        (root, swath): (BlockPos, Swath),
        inventory: &mut PlayerInventory,
        cut: impl Fn(&mut Self, BlockPos, BlockId, &mut PlayerInventory),
    ) {
        let Some(edge) = self.sickle(slot, inventory) else {
            return;
        };
        let reach = i32::from(edge) / 2;
        let mut cells: Vec<_> = (-reach..=reach)
            .flat_map(|x| (-reach..=reach).map(move |z| IVec3::new(x, 0, z)))
            .collect();
        // The plant that the player has aimed at comes first.
        cells.sort_by_key(|it| it.length_squared());
        for at in cells.into_iter().map(|step| BlockPos(root.0 + step)) {
            if !self.reach().is_free(at) {
                continue;
            }
            self.catch_up(at);
            let Some(cell) = self.terrain.cell(at) else {
                continue;
            };
            if self.swath(at) != Some((at, swath)) {
                continue;
            }
            let block = self.content().blocks.target(cell);
            cut(self, at, block, inventory);
            inventory.wear(slot, self.content());
            if self.sickle(slot, inventory).is_none() {
                break;
            }
        }
    }

    /// Use the pot or the bucket in the hand on water or on a field, and tell whether it was
    /// for either.
    pub(crate) fn pour(
        &mut self,
        player: Entity,
        pose: &PlayerPose,
        pos: BlockPos,
        slot: HeldSlot,
        inventory: &mut PlayerInventory,
    ) -> bool {
        let held = inventory.inventory.held(slot).map(|stack| stack.item);
        let Some((held, block)) = held.zip(self.terrain.block(pos)) else {
            return false;
        };
        let content = self.content();
        let liquids = &content.liquids;
        let pot = self.terrain.fires.blocks.pot;
        let brine = pot.filter(|pot| pot.empty == held);
        let brine = brine.and_then(|pot| pot.brine);
        let mut field = None;
        let after = if let Some(vessel) = liquids.dipped(held, block) {
            vessel.full
        } else if liquids.is_dipped(held) {
            if !content.blocks.is_fluid(block) {
                return false;
            }
            let Some(brine) = brine else {
                let reason = "only fresh water goes into this vessel";
                self.reports.refuse(player, "fill", Some(pos), reason);
                return true;
            };
            brine.pot
        } else if let Some(vessel) = liquids.full(held)
            // Nothing but plain water does a field any good.
            && vessel.waters
        {
            let cell = |at| self.terrain.cell(at);
            field = content.blocks.watered(pos, cell);
            if field.is_none() {
                return false;
            }
            vessel.empty
        } else {
            return false;
        };
        let content = self.content();
        let vessel = ItemStack::fresh(after, 1, content).expect("known pot");
        // A creative player still holds the water, so no empty pot is left either.
        let rest = if field.is_some() && inventory.mode == GameMode::Creative {
            Ok(None)
        } else {
            inventory.exchange(slot, vessel, content)
        };
        let rest = match rest {
            Ok(rest) => rest,
            Err(reason) => {
                self.reports.refuse(player, "water", Some(pos), reason);
                return true;
            },
        };
        if let Some(soil) = field {
            self.water(soil);
            tracing::debug!("{player} watered the field around {soil:?}");
        } else {
            tracing::debug!("{player} filled a vessel at {pos:?}");
        }
        self.no_room(player, pose, rest);
        true
    }

    /// Soak the farmland around this one, whatever has water already.
    fn water(&mut self, center: BlockPos) {
        let temperature = self.temperature(center);
        let radius = Farm::SOAKED / 2;
        let side = i32::from(Farm::SOAKED);
        let corner = center.0 - IVec3::new(side / 2, 0, side / 2);
        let cells: [_; (Farm::SOAKED as usize).pow(2)] =
            std::array::from_fn(|i| {
                let i = i as i32;
                BlockPos(corner + IVec3::new(i % side, 0, i / side))
            });
        for column in ChunkMap::columns_around(center, radius) {
            // The hours before this one saw the dry soil.
            self.environment.catch_up(column, &mut self.terrain);
            // A job in flight still holds it.
            self.environment.edited(column);
        }
        let ours = cells.map(|at| self.reach().unclaimed(at).is_ok());
        let cells = cells.into_iter().zip(ours);
        let cells = cells.filter_map(|(at, ours)| ours.then_some(at));
        self.terrain
            .edit_farms(cells, |farm, crop| farm.soak(crop, temperature));
    }
}
