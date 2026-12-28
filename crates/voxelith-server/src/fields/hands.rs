//! What players do to farmland and its crops by hand.
use bevy::{math::IVec3, prelude::Entity};
use voxelith_core::{
    BlockId, BlockPos, Crop, Farm, Feat, GameMode, Glut, HeldSlot, ItemStack,
};
use voxelith_protocol::PlayerPose;

use crate::{ChunkMap, DropSpawn, Edits, PlayerInventory};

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
        // Two thirds of what the most modest crop takes from medium soil. So much has to be
        // missing that somebody must have farmed here.
        let defs = self.content().blocks.iter();
        let used = defs
            .filter_map(|(_, def)| {
                Some(def.crop()?.needs.into_iter().fold(0., f32::max))
            })
            .filter(|&need| need > 0.)
            .fold(f32::INFINITY, f32::min)
            * (2. / 3.);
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
            self.reports.did(player, Feat::Harvest);
        }
    }

    /// Use the pot in the hand on water or on a field, and tell whether it was for either.
    pub(crate) fn pour(
        &mut self,
        player: Entity,
        pose: &PlayerPose,
        pos: BlockPos,
        slot: HeldSlot,
        inventory: &mut PlayerInventory,
    ) -> bool {
        let held = inventory.inventory.held(slot).map(|stack| stack.item);
        let Some((pot, held)) = self.terrain.fires.blocks.pot.zip(held) else {
            return false;
        };
        let content = self.content();
        let block = self.terrain.block(pos);
        let mut field = None;
        let after = if held == pot.empty {
            if !block.is_some_and(|id| content.blocks.is_fluid(id)) {
                return false;
            }
            if block == Some(pot.water) {
                pot.filled
            } else if let Some(brine) = pot.brine {
                brine.pot
            } else {
                let reason = "only fresh water goes into a pot";
                self.reports.refuse(player, "fill", Some(pos), reason);
                return true;
            }
        } else if held == pot.filled {
            let cell = |at| self.terrain.cell(at);
            field = content.blocks.watered(pos, cell);
            if field.is_none() {
                return false;
            }
            pot.empty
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
                self.reports.refuse(player, "pour", Some(pos), reason);
                return true;
            },
        };
        if let Some(soil) = field {
            self.water(soil);
            tracing::debug!("{player} watered the field around {soil:?}");
        } else {
            tracing::debug!("{player} filled a pot at {pos:?}");
        }
        if let Some(rest) = rest {
            self.overflow(player, DropSpawn::at_feet(pose, rest));
        }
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
        self.terrain
            .edit_farms(cells, |farm, crop| farm.soak(crop, temperature));
    }
}
