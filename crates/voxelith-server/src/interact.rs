//! Resolve instant actions serially so the next request sees every previous transfer.
use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{
    BlockPos, Content, Feat, FireState, Furniture, HearthView, HeldSlot,
    ItemStack, Lighter, PitAction, PitTop, Pot, Rack, Trap,
};
use voxelith_protocol::{Interact, PlayerPose};

use crate::{
    DropSpawn, Edits, PlayerInventory,
    deeds::Record,
    session::Session,
    sleep::Beds,
    wildlife::{Catch, Hands},
    world::Half,
};

/// Share the terrain edit gate and the drop stream between picking and fire actions.
#[derive(SystemParam)]
pub(crate) struct Interactions<'w, 's> {
    edits: Edits<'w, 's>,
    beds: Beds<'w, 's>,
    catch: Catch<'w, 's>,
    rng: Local<'s, fastrand::Rng>,
    // What the tools have changed in this tick, where a second one comes too late.
    worked: Local<'s, Vec<BlockPos>>,
    // Who has lifted an animal in this tick and has no hand left for the next click.
    laden: Local<'s, Vec<Entity>>,
}

impl Interactions<'_, '_> {
    /// Process every click independently, including competing clicks within one tick.
    pub(crate) fn receive(
        mut actions: Interactions<'_, '_>,
        sessions: Query<'_, '_, &Session>,
        mut players: Query<
            '_,
            '_,
            (&PlayerPose, &mut PlayerInventory, &mut Record),
        >,
        mut requests: MessageReader<'_, '_, FromClient<Interact>>,
    ) {
        actions.worked.clear();
        actions.laden.clear();
        for request in requests.read() {
            if let ClientId::Client(client) = request.client_id
                && let Ok(session) = sessions.get(client)
                && let Ok((pose, mut player, mut record)) =
                    players.get_mut(session.player)
            {
                // Even a click that the rules forbid is one out of bed.
                actions.beds.stir(session.player);
                actions.interact(
                    request.client_id,
                    session.player,
                    pose,
                    &mut player,
                    request.message,
                );
                // The next click can already put it back on the rack.
                record.discover(&player, actions.edits.content());
            }
        }
    }

    /// Pick ripe bushes and crops before inspecting the hand, then handle only a pot of
    /// water, beds, doors, fire pits, pots, soil for a tool and kilns.
    fn interact(
        &mut self,
        client: ClientId,
        id: Entity,
        pose: &PlayerPose,
        player: &mut PlayerInventory,
        Interact {
            pos,
            slot,
            expected_item,
        }: Interact,
    ) {
        if self.laden.contains(&id) {
            let reason = "both arms carry an animal";
            self.edits.refuse(id, "click", Some(pos), reason);
            return;
        }
        // Validate each click against the live selection, even for target-only actions.
        if !player.inventory.wields(slot) {
            let reason = "the slot is not in the hand any more";
            self.edits.refuse(id, "click", Some(pos), reason);
            return;
        }
        // An earlier swap in this tick must not turn fuel into a rack transfer or vice versa.
        if player.inventory.held(slot).map(|stack| stack.item) != expected_item
        {
            player.queue_snapshot();
            let reason = "the hand holds another item than the click names";
            self.edits.refuse(id, "click", Some(pos), reason);
            return;
        }
        // A crop can be ripe or dead since the last job, but only a valid click may ask.
        let block = self.edits.target(id, pos).and_then(|_| {
            self.edits.catch_up(pos);
            self.edits.target(id, pos)
        });
        let whole = self.edits.unhidden(pos);
        let block = match whole.and(block) {
            Ok(block) => block,
            Err(reason) => {
                self.edits.refuse(id, "click", Some(pos), reason);
                return;
            },
        };
        // Harvest is always a main-hand action, independent of its contents.
        if matches!(slot, HeldSlot::Hotbar(_))
            && let Some(berry) = self.edits.pick(pos, block)
        {
            let count = self.rng.u16(berry.count);
            let content = self.edits.content();
            let stack = ItemStack::fresh(berry.fruit, count, content)
                .expect("registered berry");
            // Harvest and passive block rewards originate from the same cell center.
            self.edits
                .terrain
                .drops
                .writer
                .write(DropSpawn::at_block(pos, stack));
            return;
        }
        if matches!(slot, HeldSlot::Hotbar(_))
            && self.edits.reap(id, pos, block)
        {
            return;
        }
        // Farmland is also there for the hammer, but never for a pot or for compost.
        if self.edits.fertilize(id, pos, slot, player)
            || self.edits.pour(id, pose, pos, slot, player)
        {
            return;
        }

        let blocks = self.edits.terrain.fires.blocks;
        let def = self.edits.content().blocks.def(block);
        let toggles = def.is_some_and(|def| def.toggles().is_some());
        let bed =
            def.is_some_and(|def| def.furniture() == Some(Furniture::Bed));
        let pot = def.is_some_and(|def| def.soil().is_some());
        let workable = def.is_some_and(|def| !def.worked().is_empty());
        let processing = &self.edits.content().processing;
        let station = processing.at(block).next().is_some();
        let trap = self.edits.content().traps.of(block);
        let trap = trap.filter(|trap| trap.shut == block).copied();
        if let Some(trap) = trap {
            self.open_trap(id, pos, slot, player, &trap);
        } else if bed {
            if self.edits.terrain.half(pos, block) == Some(Half::Missing) {
                let reason = "the other half of the bed is missing";
                self.edits.refuse(id, "sleep", Some(pos), reason);
            } else {
                self.beds.lie_down(client, id, pose, pos);
            }
        } else if toggles {
            if let Err(reason) = self.edits.toggle(pos) {
                self.edits.refuse(id, "toggle", Some(pos), reason);
            }
        } else if blocks.hearth(block).is_some() {
            self.hearth(id, pos, player, pose, slot);
        } else if station {
            // Work on something takes a timed HoldUse. A click only takes things out.
            if matches!(slot, HeldSlot::Hotbar(_))
                && player.inventory.held(slot).is_none()
            {
                self.edits.process(id, pose, pos, slot, player);
            }
        } else if pot {
            self.edits.plant(id, pos, slot, player);
        } else if workable {
            if self.worked.contains(&pos) {
                let reason = "another tool has just worked on it";
                self.edits.refuse(id, "work", Some(pos), reason);
            } else if self.edits.work(id, pos, slot, player) {
                self.worked.push(pos);
            }
        } else {
            self.edits.tend_kiln(id, pos, slot, player);
        }
    }

    /// Lift the animal out of a trap with both hands empty, and leave the trap open.
    fn open_trap(
        &mut self,
        id: Entity,
        pos: BlockPos,
        slot: HeldSlot,
        player: &PlayerInventory,
        trap: &Trap,
    ) {
        let hands = &player.inventory;
        let empty = [hands.main_hand(), HeldSlot::Offhand]
            .into_iter()
            .all(|hand| hands.held(hand).is_none());
        if !empty || slot == HeldSlot::Offhand {
            let reason = "it takes both hands to lift an animal";
            self.edits.refuse(id, "lift", Some(pos), reason);
            return;
        }
        if let Err(reason) = self.edits.exposed(id, pos) {
            self.edits.refuse(id, "lift", Some(pos), reason);
            return;
        }
        match self.catch.lift(id, pos) {
            Hands::Full => {
                self.laden.push(id);
                self.edits.did(id, Feat::Capture);
            },
            // Something else has taken the animal, such as a spear before the last save.
            Hands::Empty => {
                tracing::debug!("{id} opened the empty trap at {pos:?}");
            },
            Hands::Refused(reason) => {
                self.edits.refuse(id, "lift", Some(pos), reason);
                return;
            },
        }
        self.edits.apply(pos, trap.empty.into());
    }

    /// Select one action at a fire pit or an oven from the live hand, preserving fuel
    /// priority even at the cap.
    fn hearth(
        &mut self,
        id: Entity,
        pos: BlockPos,
        player: &mut PlayerInventory,
        pose: &PlayerPose,
        slot: HeldSlot,
    ) {
        let terrain = &mut self.edits.terrain;
        let blocks = terrain.fires.blocks;
        let hearth = terrain.block(pos).and_then(|id| blocks.hearth(id));
        let Some(((kind, lit), (fire, dirty))) =
            hearth.zip(terrain.chunks.fire_mut(pos))
        else {
            return;
        };
        let portions = fire.ash();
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
        let content = &terrain.registry.0;
        let view = HearthView::builder()
            .kind(kind)
            .lit(lit)
            .fuel(*fuel_hours)
            .top(top.as_ref())
            .ash(portions)
            .build();
        // Re-evaluate each click against the live pit, even within one server tick.
        let action =
            blocks.choose(view, player.inventory.held(slot), &content.items);
        // Each hand-over ends with what found no room in the bags.
        let mut rest = Vec::new();
        match action {
            Some(PitAction::AddFuel(hours)) => {
                // Reserve the click at the cap without consuming a partial unit.
                if *fuel_hours + hours > FireState::MAX_FUEL_HOURS {
                    let reason = "there is no room for more fuel";
                    self.edits.refuse(id, "fuel", Some(pos), reason);
                    return;
                }
                *fuel_hours += hours;
                player.inventory.take_held(slot);
            },
            Some(PitAction::LightTorch) => {
                // Spend the named input first, then store the torch outside the off-hand.
                player.inventory.take_held(slot);
                if let Some(stack) = player.give(blocks.torch_item, content) {
                    self.edits.overflow(id, DropSpawn::at_feet(pose, stack));
                }
                return;
            },
            Some(PitAction::PutRack(stack)) => {
                if !player.fill_rack(slot, top, stack, kind.batch()) {
                    return;
                }
            },
            // Only an empty main hand can take anything off a pit.
            Some(
                PitAction::TakeRack | PitAction::TakePot | PitAction::TakeAsh,
            ) if slot == HeldSlot::Offhand => {
                let reason = "only the main hand takes things off a fire";
                self.edits.refuse(id, "fire pit", Some(pos), reason);
                return;
            },
            Some(PitAction::TakeRack) => {
                if !player.take_rack(top, content) {
                    return;
                }
            },
            Some(PitAction::PutPot(pot)) => {
                tracing::debug!("{id} put {pot:?} over the fire at {pos:?}");
                player.inventory.take_held_count(slot, 1);
                *top = Some(PitTop::Pot(pot));
            },
            Some(PitAction::TakeAsh) => {
                let Some(item) = blocks.ash else { return };
                tracing::debug!("{id} took {portions} ash at {pos:?}");
                *ash -= f64::from(portions);
                // Less than a crumb can be missing after many short steps.
                *ash = ash.max(0.);
                let taken = ItemStack::fresh(item, portions.into(), content);
                rest.extend(
                    taken.and_then(|it| player.inventory.insert(it, content)),
                );
            },
            Some(PitAction::TakePot) => {
                let (Some(PitTop::Pot(pot)), Some(vessel)) =
                    (&*top, blocks.pot)
                else {
                    return;
                };
                if matches!(pot, Pot::Meal(_)) {
                    let reason = "there is a meal in the pot";
                    self.edits.refuse(id, "take pot", Some(pos), reason);
                    return;
                }
                tracing::debug!("{id} took {pot:?} at {pos:?}");
                let (vessel, loose) = (vessel.vessel(pot), pot.loose());
                *top = None;
                rest.extend(
                    loose.filter_map(|it| player.inventory.insert(it, content)),
                );
                rest.extend(player.give(vessel, content));
                // Nobody can look into it any more.
                terrain.lost.0.push(pos);
            },
            Some(PitAction::Serve) => {
                let Some(PitTop::Pot(pot)) = top else { return };
                let vessel = player.inventory.held(slot).map(|it| it.item);
                let Some(meal) = vessel.and_then(|it| pot.serve(it, content))
                else {
                    return;
                };
                tracing::debug!(
                    "{id} filled {vessel:?} with {meal:?} at {pos:?}"
                );
                player.inventory.take_held_count(slot, 1);
                rest.extend(player.inventory.insert(meal, content));
            },
            Some(PitAction::Light(Lighter::Torch)) => {
                return self.edits.light(id, pos);
            },
            // Ignition requires a timed HoldUse, never a single Interact.
            Some(PitAction::Light(Lighter::Drill(_))) => return,
            None => {
                let reason = "nothing to do with this in the hand";
                self.edits.refuse(id, "fire pit", Some(pos), reason);
                return;
            },
        }
        // The replica is published from this same chunk after all requests settle.
        *dirty = true;
        player.queue_snapshot();
        for stack in rest {
            self.edits.overflow(id, DropSpawn::at_feet(pose, stack));
        }
    }
}

impl PlayerInventory {
    /// Transfer raw units without losing the batch's cooking progress or weighted age.
    fn fill_rack(
        &mut self,
        slot: HeldSlot,
        top: &mut Option<PitTop>,
        mut stack: ItemStack,
        batch: u16,
    ) -> bool {
        let moved = match top {
            Some(PitTop::Rack(rack)) => rack.stack.merge_from(stack, batch),
            Some(PitTop::Pot(_)) => 0,
            None => {
                stack.count = stack.count.min(batch);
                *top = Some(PitTop::Rack(Rack {
                    stack,
                    cooked_hours: 0.,
                }));
                stack.count
            },
        };
        if moved == 0 {
            return false;
        }
        // Withdraw only the units that fit, preserving the rest in the same hand.
        self.inventory.take_held_count(slot, moved);
        true
    }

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
    use std::path::Path;
    use voxelith_core::{BlockRegistry, GameMode, Inventory};

    /// Exercise partial storage directly because the default empty hand fits an entire rack.
    #[test]
    fn rack_retains_unstored_food() {
        let content =
            Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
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
