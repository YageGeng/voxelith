//! Resolve instant actions serially so the next request sees every previous transfer.
use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{
    BlockPos, FireState, HeldSlot, ItemContext, ItemId, ItemStack, PitAction,
    Rack,
};
use voxelith_protocol::{Interact, PlayerPose};

use crate::{
    DropSpawn, Edits, Interest, PlayerInventory, harvest::BlueberryBush,
    session::Session,
};

/// Share the terrain edit gate and the drop stream between picking and fire actions.
#[derive(SystemParam)]
pub(crate) struct Interactions<'w, 's> {
    edits: Edits<'w, 's>,
    rng: Local<'s, fastrand::Rng>,
}

impl Interactions<'_, '_> {
    /// Process every click independently, including competing clicks within one tick.
    pub(crate) fn receive(
        mut actions: Interactions<'_, '_>,
        sessions: Query<'_, '_, &Session, With<Interest>>,
        mut players: Query<'_, '_, (&PlayerPose, &mut PlayerInventory)>,
        mut requests: MessageReader<'_, '_, FromClient<Interact>>,
    ) {
        for request in requests.read() {
            if let ClientId::Client(client) = request.client_id
                && let Ok(session) = sessions.get(client)
                && let Ok((pose, mut player)) = players.get_mut(session.player)
            {
                actions.interact(
                    session.player,
                    pose,
                    &mut player,
                    request.message,
                );
            }
        }
    }

    /// Pick ripe bushes before inspecting the hand, then handle only the two pit variants.
    fn interact(
        &mut self,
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
        let Ok(block) = self.edits.target(id, pos) else {
            return;
        };
        // Harvest is always a main-hand action, independent of its contents.
        if matches!(slot, HeldSlot::Hotbar(_))
            && let Some(fruit) = self.edits.harvest(pos, block)
        {
            let stack = ItemStack::fresh(
                fruit,
                self.rng.u16(BlueberryBush::YIELD),
                self.edits.content(),
            )
            .expect("registered blueberry");
            // Harvest and passive block rewards originate from the same cell center.
            self.edits
                .terrain
                .drops
                .writer
                .write(DropSpawn::at_block(pos, stack));
            return;
        }

        let blocks = self.edits.terrain.fires.blocks;
        if let Some(lit) = blocks.pit_lit(block) {
            self.pit(pos, lit, player, pose, slot);
        }
    }

    /// Select one pit action from the live hand, preserving fuel priority even at the cap.
    fn pit(
        &mut self,
        pos: BlockPos,
        lit: bool,
        player: &mut PlayerInventory,
        pose: &PlayerPose,
        slot: HeldSlot,
    ) {
        let terrain = &mut self.edits.terrain;
        let blocks = terrain.fires.blocks;
        let Some((FireState::Pit { fuel_hours, rack }, dirty)) =
            terrain.chunks.fire_mut(pos)
        else {
            return;
        };
        let ctx = ItemContext {
            content: &terrain.registry.0,
            mode: player.mode,
        };
        // Re-evaluate each click against the live rack, even within one server tick.
        match blocks.choose(
            lit,
            *fuel_hours,
            rack.as_ref().map(|r| &r.stack),
            player.inventory.held(slot),
            &ctx.content.items,
        ) {
            Some(PitAction::AddFuel(hours)) => {
                // Reserve the click at the cap without consuming a partial unit.
                if *fuel_hours + hours > FireState::MAX_FUEL_HOURS {
                    return;
                }
                *fuel_hours += hours;
                player.inventory.take_held(slot);
            },
            Some(PitAction::LightTorch) => {
                player.light_torch(
                    slot,
                    blocks.torch_item,
                    &ctx,
                    pose,
                    &mut terrain.drops.writer,
                );
                return;
            },
            Some(PitAction::PutRack(stack)) => {
                if !player.fill_rack(slot, rack, stack) {
                    return;
                }
            },
            Some(PitAction::TakeRack) => {
                // Only an empty main hand can retrieve food from a rack.
                if slot == HeldSlot::Offhand || !player.take_rack(rack, &ctx) {
                    return;
                }
            },
            // Ignition requires a timed HoldUse, never a single Interact.
            Some(PitAction::Ignite(_)) | None => return,
        }
        // The replica is published from this same chunk after all requests settle.
        *dirty = true;
        player.queue_snapshot();
    }
}

impl PlayerInventory {
    /// Spend the named input first, then store the torch outside the off-hand.
    fn light_torch(
        &mut self,
        slot: HeldSlot,
        item: ItemId,
        ctx: &ItemContext<'_>,
        pose: &PlayerPose,
        drops: &mut MessageWriter<'_, DropSpawn>,
    ) {
        // Startup validation guarantees the torch output is registered.
        let torch = ItemStack::fresh(item, 1, ctx.content)
            .expect("resolved torch item");
        self.inventory.take_held(slot);
        if let Some(overflow) = self.inventory.insert(torch, ctx) {
            drops.write(
                DropSpawn::builder()
                    .pos(pose.position)
                    .stack(overflow)
                    .velocity(Vec3::ZERO)
                    .build(),
            );
        }
        self.queue_snapshot();
    }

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
        ctx: &ItemContext<'_>,
    ) -> bool {
        let Some(batch) = rack else { return false };
        if let Some(rest) = self.inventory.insert(batch.stack, ctx) {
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
    use voxelith_core::{BlockRegistry, Content, GameMode, Inventory};

    /// Exercise partial storage directly because the default empty hand fits an entire rack.
    #[test]
    fn rack_retains_unstored_food() {
        let content =
            Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
        let ctx = ItemContext {
            content: &content,
            mode: GameMode::Survival,
        };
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
            .mode(ctx.mode)
            .build();
        let mut rack = Some(Rack {
            stack: ItemStack::fresh(item, 4, &content).unwrap(),
            cooked_hours: 0.125,
        });
        assert!(player.take_rack(&mut rack, &ctx));
        assert_eq!(player.inventory.hotbar[0], full);
        assert!(!player.take_rack(&mut rack, &ctx));
        assert_eq!(rack.unwrap().stack.count, 3);
        assert_eq!(rack.unwrap().cooked_hours.to_bits(), 0.125f32.to_bits());
    }
}
