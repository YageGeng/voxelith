//! Resolve instant actions serially so the next request sees every previous transfer.
use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, BlockRole, Content, Feat, FireContent, FireState,
    HeldSlot, ItemStack, Lighter, PitAction, PitTop, Pot, Rack, Trap,
};
use voxelith_protocol::{Interact, PlayerPose};

use crate::{
    DropSpawn, Edits, PlayerInventory,
    deeds::Record,
    edits::Reach,
    luck::Luck,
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
    rng: Local<'s, Luck>,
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

    /// Pick ripe bushes and crops before inspecting the hand. Then compost and pots of water
    /// come before whatever else the block is there for.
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
            self.edits
                .reports
                .refuse(id, "click", Some(pos), Reach::LADEN);
            return;
        }
        // Validate each click against the live selection, even for target-only actions.
        if !player.inventory.wields(slot) {
            let reason = "the slot is not in the hand any more";
            self.edits.reports.refuse(id, "click", Some(pos), reason);
            return;
        }
        // An earlier swap in this tick must not turn fuel into a rack transfer or vice versa.
        if player.inventory.held(slot).map(|stack| stack.item) != expected_item
        {
            player.queue_snapshot();
            let reason = "the hand holds another item than the click names";
            self.edits.reports.refuse(id, "click", Some(pos), reason);
            return;
        }
        // A crop can be ripe or dead since the last job, but only a valid click may ask.
        let block = self.edits.reach().target(id, pos).and_then(|_| {
            self.edits.catch_up(pos);
            self.edits.reach().target(id, pos)
        });
        let whole = self.edits.reach().unhidden(pos);
        let block = match whole.and(block) {
            Ok(block) => block,
            Err(reason) => {
                self.edits.reports.refuse(id, "click", Some(pos), reason);
                return;
            },
        };
        let content = self.edits.content();
        let role = content.role(block, &self.edits.terrain.fires.blocks);
        // Harvest is always a main-hand action, independent of its contents.
        let main = matches!(slot, HeldSlot::Hotbar(_));
        let ripe = matches!(role, BlockRole::Berries | BlockRole::Harvest);
        // The main hand harvests what is ripe. Otherwise compost and water come first, also on
        // farmland, which is there for the hammer as well.
        if !(main && ripe)
            && (self.edits.fertilize(id, pos, slot, player)
                || self.edits.pour(id, pose, pos, slot, player))
        {
            return;
        }
        match role {
            BlockRole::Berries if main => self.pick(pos, block),
            BlockRole::Harvest if main => self.edits.reap(id, pos, block),
            BlockRole::Trap(trap) => {
                self.open_trap(id, pos, slot, player, &trap);
            },
            BlockRole::Bed => {
                if self.edits.terrain.half(pos, block) == Some(Half::Missing) {
                    let reason = "the other half of the bed is missing";
                    self.edits.reports.refuse(id, "sleep", Some(pos), reason);
                } else {
                    self.beds.lie_down(client, id, pose, pos);
                }
            },
            BlockRole::Door => {
                if let Err(reason) = self.edits.toggle(pos) {
                    self.edits.reports.refuse(id, "toggle", Some(pos), reason);
                }
            },
            BlockRole::Hearth(..) => self.hearth(id, pos, player, pose, slot),
            BlockRole::Station => {
                // Work on something takes a timed HoldUse. A click only takes things out.
                if main && player.inventory.held(slot).is_none() {
                    self.edits.process(id, pose, pos, slot, player);
                }
            },
            BlockRole::Pot => self.edits.plant(id, pos, slot, player),
            BlockRole::Field | BlockRole::Ground => {
                if self.worked.contains(&pos) {
                    let reason = "another tool has just worked on it";
                    self.edits.reports.refuse(id, "work", Some(pos), reason);
                } else if self.edits.work(id, pos, slot, player) {
                    self.worked.push(pos);
                }
            },
            BlockRole::Kiln => self.edits.tend_kiln(id, pos, slot, player),
            // Slots, texts and shapes have requests of their own. The rest is only there
            // for the mouse to point at.
            BlockRole::Berries
            | BlockRole::Harvest
            | BlockRole::Container
            | BlockRole::Sign
            | BlockRole::Blank
            | BlockRole::Hive
            | BlockRole::Cutting
            | BlockRole::Column
            | BlockRole::Plain => {
                tracing::debug!("{id} clicked in vain at {pos:?}: {role:?}");
            },
        }
    }

    /// Pick a ripe bush, and drop its berries beside it.
    fn pick(&mut self, pos: BlockPos, block: BlockId) {
        let Some(berry) = self.edits.pick(pos, block) else {
            return;
        };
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
        if !player.inventory.is_empty_handed() || slot == HeldSlot::Offhand {
            let reason = "it takes both hands to lift an animal";
            self.edits.reports.refuse(id, "lift", Some(pos), reason);
            return;
        }
        if let Err(reason) = self.edits.reach().exposed(id, pos) {
            self.edits.reports.refuse(id, "lift", Some(pos), reason);
            return;
        }
        match self.catch.lift(id, pos) {
            Hands::Full => {
                self.laden.push(id);
                self.edits.reports.did(id, Feat::Capture);
            },
            // Something else has taken the animal, such as a spear before the last save.
            Hands::Empty => {
                tracing::debug!("{id} opened the empty trap at {pos:?}");
            },
            Hands::Refused(reason) => {
                self.edits.reports.refuse(id, "lift", Some(pos), reason);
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
                    self.edits.overflow(id, DropSpawn::at_feet(pose, stack));
                }
                return;
            },
            Some(PitAction::Light(Lighter::Torch)) => {
                return self.edits.light(id, pos);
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
                self.edits.reports.refuse(id, action, Some(pos), reason);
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
            self.edits.overflow(id, DropSpawn::at_feet(pose, stack));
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
