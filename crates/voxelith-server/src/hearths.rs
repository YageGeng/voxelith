//! What a click does to a fire pit or an oven, and to the pot or the rack on it.
use bevy::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockPos, Content, FireContent, FireState, HeldSlot, ItemStack, Lighter,
    PitAction, PitTop, Pot, Rack,
};
use voxelith_protocol::PlayerPose;

use crate::{DropSpawn, Edits, PlayerInventory};

impl Edits<'_, '_> {
    /// Select one action at a fire pit or an oven from the live hand, preserving fuel
    /// priority even at the cap.
    pub(crate) fn hearth(
        &mut self,
        id: Entity,
        pos: BlockPos,
        player: &mut PlayerInventory,
        pose: &PlayerPose,
        slot: HeldSlot,
    ) {
        let terrain = &mut self.terrain;
        let blocks = terrain.fires.blocks;
        let hearth = terrain.block(pos).and_then(|id| blocks.hearth(id));
        let Some(((kind, lit), (fire, dirty))) =
            hearth.zip(terrain.chunks.fire_mut(pos))
        else {
            return;
        };
        let content = &terrain.registry.0;
        let Some((view, def)) = fire.view(lit, &blocks).zip(blocks.def(kind))
        else {
            return;
        };
        // Re-evaluate each click against the live pit, even within one server tick.
        let action =
            blocks.choose(view, player.inventory.held(slot), &content.items);
        tracing::debug!("{id} at the fire {pos:?} with {view:?}: {action:?}");
        let portions = view.ash;
        let (FireState::Pit {
            fuel_hours,
            top,
            ash,
        }
        | FireState::Oven {
            fuel_hours,
            top,
            ash,
            ..
        }) = fire
        else {
            return;
        };
        let action = match action {
            Some(PitAction::LightTorch) => {
                // Spend the named input first, then store the torch outside the off-hand.
                player.spend(slot, 1);
                if let Some(stack) = player.give(blocks.torch.item, content) {
                    self.overflow(id, DropSpawn::at_feet(pose, stack));
                }
                return;
            },
            Some(PitAction::Light(Lighter::Torch)) => {
                self.light(id, pos);
                return;
            },
            // Ignition requires a timed HoldUse, never a single Interact.
            Some(PitAction::Light(Lighter::Drill(_))) => return,
            action => action,
        };
        let stoked = Stoking::builder()
            .batch(def.batch)
            .fuel_hours(fuel_hours)
            .top(top)
            .ash(ash)
            .portions(portions)
            .player(&mut *player)
            .slot(slot)
            .blocks(blocks)
            .content(content)
            .build()
            .stoke(action);
        let rest = match stoked {
            Ok(rest) => rest,
            Err(Idle::Useless) => return,
            Err(Idle::Refused(action, reason)) => {
                self.reports.refuse(id, action, Some(pos), reason);
                return;
            },
        };
        // The replica is published from this same chunk after all requests settle.
        *dirty = true;
        if matches!(action, Some(PitAction::TakePot)) {
            // Nobody can look into it any more.
            terrain.lost.0.push(pos);
        }
        player.queue_snapshot();
        for stack in rest {
            self.overflow(id, DropSpawn::at_feet(pose, stack));
        }
    }
}

/// Why a click on a fire has changed nothing.
enum Idle {
    /// The rules forbid this action, for this reason.
    Refused(&'static str, &'static str),
    /// Nothing would have moved.
    Useless,
}

/// What a click on a fire has done. Each hand-over ends with what found no room in the bags.
type Stoked = Result<Vec<ItemStack>, Idle>;

/// One click on a fire pit or an oven, with everything that it can move.
#[derive(TypedBuilder)]
struct Stoking<'a> {
    /// The most that lies on the rack at once.
    batch: u16,
    fuel_hours: &'a mut f32,
    top: &'a mut Option<PitTop>,
    ash: &'a mut f64,
    /// How much of the ash can be taken.
    portions: u8,
    player: &'a mut PlayerInventory,
    slot: HeldSlot,
    blocks: FireContent,
    content: &'a Content,
}

impl Stoking<'_> {
    /// Move whatever the action is about between the hand, the bags and the fire.
    fn stoke(self, action: Option<PitAction>) -> Stoked {
        match action {
            Some(PitAction::AddFuel(hours)) => self.add_fuel(hours),
            Some(PitAction::PutRack(stack)) => self.put_rack(stack),
            // Only an empty main hand can take anything off a pit.
            Some(
                PitAction::TakeRack | PitAction::TakePot | PitAction::TakeAsh,
            ) if self.slot == HeldSlot::Offhand => Err(Idle::Refused(
                "fire pit",
                "only the main hand takes things off a fire",
            )),
            Some(PitAction::TakeRack) => self
                .player
                .take_rack(self.top, self.content)
                .then(Vec::new)
                .ok_or(Idle::Useless),
            Some(PitAction::PutPot(pot)) => {
                self.player.spend(self.slot, 1);
                *self.top = Some(PitTop::Pot(pot));
                Ok(Vec::new())
            },
            Some(PitAction::TakeAsh) => self.take_ash(),
            Some(PitAction::TakePot) => self.take_pot(),
            Some(PitAction::Serve) => self.serve(),
            // Whoever lights something never gets here.
            Some(PitAction::Light(_) | PitAction::LightTorch) => {
                Err(Idle::Useless)
            },
            None => Err(Idle::Refused(
                "fire pit",
                "nothing to do with this in the hand",
            )),
        }
    }

    /// Lay fuel on the fire. The click counts even at the cap, without using a part of it.
    fn add_fuel(self, hours: f32) -> Stoked {
        if *self.fuel_hours + hours > self.blocks.fuel_hours {
            return Err(Idle::Refused(
                "fuel",
                "there is no room for more fuel",
            ));
        }
        *self.fuel_hours += hours;
        self.player.spend(self.slot, 1);
        Ok(Vec::new())
    }

    /// Transfer raw units, which share the progress of the batch and its age by weight.
    fn put_rack(self, mut stack: ItemStack) -> Stoked {
        let moved = match self.top {
            Some(PitTop::Rack(rack)) => rack.add(stack, self.batch),
            Some(PitTop::Pot(_)) => 0,
            None => {
                stack.count = stack.count.min(self.batch);
                *self.top = Some(PitTop::Rack(Rack {
                    stack,
                    cooked_hours: 0.,
                }));
                stack.count
            },
        };
        if moved == 0 {
            return Err(Idle::Useless);
        }
        // Withdraw only the units that fit, preserving the rest in the same hand.
        self.player.spend(self.slot, moved);
        Ok(Vec::new())
    }

    /// Scrape together all whole portions of ash.
    fn take_ash(self) -> Stoked {
        let item = self.blocks.ash.item.ok_or(Idle::Useless)?;
        // Less than a crumb can be missing after many short steps.
        *self.ash = (*self.ash - f64::from(self.portions)).max(0.);
        let portions = self.portions.into();
        let taken = ItemStack::fresh(item, portions, self.content);
        let bags = &mut self.player.inventory;
        let rest = taken.and_then(|it| bags.insert(it, self.content));
        Ok(Vec::from_iter(rest))
    }

    /// Take a pot off, with everything that comes out of it by itself.
    fn take_pot(self) -> Stoked {
        let (Some(PitTop::Pot(pot)), Some(vessels)) =
            (&*self.top, self.blocks.pot)
        else {
            return Err(Idle::Useless);
        };
        if matches!(pot, Pot::Meal(_)) {
            return Err(Idle::Refused(
                "take pot",
                "there is a meal in the pot",
            ));
        }
        let (vessel, loose) = (vessels.vessel(pot), pot.loose());
        *self.top = None;
        let bags = &mut self.player.inventory;
        let mut rest: Vec<_> = loose
            .filter_map(|it| bags.insert(it, self.content))
            .collect();
        rest.extend(self.player.give(vessel, self.content));
        Ok(rest)
    }

    /// Fill the bowl or the crock in the hand.
    fn serve(self) -> Stoked {
        let Some(PitTop::Pot(pot)) = self.top else {
            return Err(Idle::Useless);
        };
        let vessel = self.player.inventory.held(self.slot).map(|it| it.item);
        let meal = vessel.and_then(|it| pot.serve(it, self.content));
        let meal = meal.ok_or(Idle::Useless)?;
        self.player.spend(self.slot, 1);
        let rest = self.player.inventory.insert(meal, self.content);
        Ok(Vec::from_iter(rest))
    }
}

impl PlayerInventory {
    /// Keep both age and cooking time on the portion that did not fit.
    fn take_rack(
        &mut self,
        top: &mut Option<PitTop>,
        content: &Content,
    ) -> bool {
        let Some(PitTop::Rack(batch)) = top else {
            return false;
        };
        if let Some(rest) = self.inventory.insert(batch.stack, content) {
            if rest.count == batch.stack.count {
                return false;
            }
            batch.stack = rest;
        } else {
            *top = None;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use voxelith_core::{GameMode, Inventory};

    /// Exercise partial storage directly because the default empty hand fits an entire rack.
    #[test]
    fn rack_retains_unstored_food() {
        let content = crate::tests::Harness::pack();
        let item = content.items.id("base:bolete").unwrap();
        let full = ItemStack::fresh(
            item,
            content.items.def(item).unwrap().max_stack,
            &content,
        );
        let mut inventory = Inventory::default();
        inventory.hotbar.fill(full);
        inventory.backpack.fill(full);
        inventory.hotbar[0].as_mut().unwrap().count -= 1;
        let mut player = PlayerInventory::builder()
            .inventory(inventory)
            .mode(GameMode::Survival)
            .build();
        let mut rack = Rack {
            stack: ItemStack::fresh(item, 4, &content).unwrap(),
            cooked_hours: 0.125,
        };
        let mut top = Some(PitTop::Rack(rack));
        assert!(player.take_rack(&mut top, &content));
        assert_eq!(player.inventory.hotbar[0], full);
        assert!(!player.take_rack(&mut top, &content));
        rack.stack.count = 3;
        assert_eq!(top, Some(PitTop::Rack(rack)));
    }
}
