//! Resolve instant actions serially so the next request sees every previous transfer.
use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{
    BlockPos, Content, FireState, Furniture, HeldSlot, ItemStack, Lighter,
    PitAction, Rack,
};
use voxelith_protocol::{Interact, PlayerPose};

use crate::{
    DropSpawn, Edits, PlayerInventory, deeds::Record, session::Session,
    sleep::Beds, world::Half,
};

/// Share the terrain edit gate and the drop stream between picking and fire actions.
#[derive(SystemParam)]
pub(crate) struct Interactions<'w, 's> {
    edits: Edits<'w, 's>,
    beds: Beds<'w, 's>,
    rng: Local<'s, fastrand::Rng>,
    // What the tools have changed in this tick, where a second one comes too late.
    worked: Local<'s, Vec<BlockPos>>,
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

    /// Pick ripe bushes before inspecting the hand, then handle only beds, doors,
    /// fire pits, pots, soil for a tool and kilns.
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
        // Validate each click against the live selection, even for target-only actions.
        if !player.inventory.wields(slot) {
            return;
        }
        // An earlier swap in this tick must not turn fuel into a rack transfer or vice versa.
        if player.inventory.held(slot).map(|stack| stack.item) != expected_item
        {
            player.queue_snapshot();
            return;
        }
        let block = self.edits.target(id, pos);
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

        let blocks = self.edits.terrain.fires.blocks;
        let def = self.edits.content().blocks.def(block);
        let toggles = def.is_some_and(|def| def.toggles().is_some());
        let bed =
            def.is_some_and(|def| def.furniture() == Some(Furniture::Bed));
        let pot = def.is_some_and(|def| def.soil().is_some());
        let workable = def.is_some_and(|def| !def.worked().is_empty());
        if bed {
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
        } else if blocks.pit_lit(block).is_some() {
            self.pit(id, pos, player, pose, slot);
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

    /// Select one pit action from the live hand, preserving fuel priority even at the cap.
    fn pit(
        &mut self,
        id: Entity,
        pos: BlockPos,
        player: &mut PlayerInventory,
        pose: &PlayerPose,
        slot: HeldSlot,
    ) {
        let terrain = &mut self.edits.terrain;
        let blocks = terrain.fires.blocks;
        let lit = terrain.block(pos) == Some(blocks.lit);
        let Some((FireState::Pit { fuel_hours, rack }, dirty)) =
            terrain.chunks.fire_mut(pos)
        else {
            return;
        };
        let content = &terrain.registry.0;
        // Re-evaluate each click against the live rack, even within one server tick.
        match blocks.choose(
            lit,
            *fuel_hours,
            rack.as_ref().map(|r| &r.stack),
            player.inventory.held(slot),
            &content.items,
        ) {
            Some(PitAction::AddFuel(hours)) => {
                // Reserve the click at the cap without consuming a partial unit.
                if *fuel_hours + hours > FireState::MAX_FUEL_HOURS {
                    let reason = "the fire pit is full";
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
                if !player.fill_rack(slot, rack, stack) {
                    return;
                }
            },
            Some(PitAction::TakeRack) => {
                // Only an empty main hand can retrieve food from a rack.
                if slot == HeldSlot::Offhand || !player.take_rack(rack, content)
                {
                    return;
                }
            },
            Some(PitAction::Light(Lighter::Torch)) => {
                return self.edits.light(id, pos);
            },
            // Ignition requires a timed HoldUse, never a single Interact.
            Some(PitAction::Light(Lighter::Drill(_))) | None => return,
        }
        // The replica is published from this same chunk after all requests settle.
        *dirty = true;
        player.queue_snapshot();
    }
}

impl PlayerInventory {
    /// Transfer raw units without losing the batch's cooking progress or weighted age.
    fn fill_rack(
        &mut self,
        slot: HeldSlot,
        rack: &mut Option<Rack>,
        mut stack: ItemStack,
    ) -> bool {
        let moved = if let Some(batch) = rack {
            batch.stack.merge_from(stack, FireState::RACK_MAX)
        } else {
            stack.count = stack.count.min(FireState::RACK_MAX);
            *rack = Some(Rack {
                stack,
                cooked_hours: 0.,
            });
            stack.count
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
        rack: &mut Option<Rack>,
        content: &Content,
    ) -> bool {
        let Some(batch) = rack else { return false };
        if let Some(rest) = self.inventory.insert(batch.stack, content) {
            if rest.count == batch.stack.count {
                return false;
            }
            batch.stack = rest;
        } else {
            *rack = None;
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
        let mut rack = Some(Rack {
            stack: ItemStack::fresh(item, 4, &content).unwrap(),
            cooked_hours: 0.125,
        });
        assert!(player.take_rack(&mut rack, &content));
        assert_eq!(player.inventory.hotbar[0], full);
        assert!(!player.take_rack(&mut rack, &content));
        assert_eq!(rack.unwrap().stack.count, 3);
        assert_eq!(rack.unwrap().cooked_hours.to_bits(), 0.125f32.to_bits());
    }
}
