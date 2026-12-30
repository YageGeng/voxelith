//! Resolve instant actions serially so the next request sees every previous transfer.
use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{
    BlockDef, BlockId, BlockPos, BlockRole, Feat, Hearth, HeldSlot, ItemStack,
    Trap,
};
use voxelith_protocol::{Interact, PlayerPose};

use crate::{
    DropSpawn, Edits, PlayerInventory,
    budget::{Request, Requests},
    deeds::Record,
    edits::Reach,
    luck::Luck,
    sleep::Beds,
    trading::Market,
    wildlife::{Hands, Lifting},
    world::Half,
};

/// Share the terrain edit gate and the drop stream between picking and fire actions.
#[derive(SystemParam)]
pub(crate) struct Interactions<'w, 's> {
    edits: Edits<'w, 's>,
    beds: Beds<'w, 's>,
    lifting: Lifting<'w, 's>,
    market: Market<'w>,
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
        mut players: Query<
            '_,
            '_,
            (&PlayerPose, &mut PlayerInventory, &mut Record),
        >,
        mut requests: Requests<'_, '_, Interact>,
    ) {
        actions.worked.clear();
        actions.laden.clear();
        for Request {
            client,
            player: id,
            message,
        } in requests.read()
        {
            let Ok((pose, mut player, mut record)) = players.get_mut(id) else {
                continue;
            };
            // Even a click that the rules forbid is one out of bed.
            actions.beds.stir(id);
            actions.interact(client, id, pose, &mut player, *message);
            // The next click can already put it back on the rack.
            record.discover(&player, actions.edits.content());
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
            careful,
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
        let block = self.edits.reach().touch(id, pos).and_then(|_| {
            self.edits.catch_up(pos);
            self.edits.reach().touch(id, pos)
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
        let role = content.role(block);
        // Everybody may go in and out, sleep and trade where other people live. Their water
        // is their own.
        let gate = content.blocks.def(block).and_then(BlockDef::flow);
        let welcome = match role {
            BlockRole::Door => gate.is_none(),
            BlockRole::Bed | BlockRole::Trader => true,
            _ => false,
        };
        if !welcome && let Err(reason) = self.edits.reach().unclaimed(pos) {
            self.edits.reports.refuse(id, "click", Some(pos), reason);
            return;
        }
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
        // Nobody reaches into the coals, a pile or a mould through a wall.
        let hot = matches!(
            role,
            BlockRole::Hearth(Hearth::Forge, _)
                | BlockRole::Pile
                | BlockRole::Mould
        );
        if hot && let Err(reason) = self.edits.reach().exposed(id, pos) {
            self.edits.reports.refuse(id, "click", Some(pos), reason);
            return;
        }
        match role {
            BlockRole::Berries if main => self.pick(pos, block),
            BlockRole::Harvest if main => {
                self.edits.harvest(id, pos, block, slot, player);
            },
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
            BlockRole::Trader => {
                let by = (client, id);
                let shown = self.market.greet(by, pos, &self.edits);
                if let Err(reason) = shown {
                    self.edits.reports.refuse(id, "trade", Some(pos), reason);
                }
            },
            BlockRole::Door => {
                if let Err(reason) = self.edits.toggle(pos) {
                    self.edits.reports.refuse(id, "toggle", Some(pos), reason);
                }
            },
            BlockRole::Hearth(Hearth::Forge, _) => {
                self.edits.forge(id, pos, player, pose, (slot, careful));
            },
            BlockRole::Pile => self.edits.tend_pile(id, pos, slot, player),
            BlockRole::Mould => {
                // Pouring takes a timed HoldUse. A click only takes the piece out.
                if main && player.inventory.held(slot).is_none() {
                    self.edits.take_cast(id, pose, pos, player);
                }
            },
            BlockRole::Hearth(..) => {
                self.edits.hearth(id, pos, player, pose, slot);
            },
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
                } else {
                    let done = &mut self.worked;
                    self.edits.work(id, pos, slot, player, done);
                }
            },
            BlockRole::Kiln => self.edits.tend_kiln(id, pos, slot, player),
            BlockRole::Anvil => self.edits.tend_anvil(id, pos, slot, player),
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
            | BlockRole::Rope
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
        match self.lifting.lift(id, pos) {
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
}
