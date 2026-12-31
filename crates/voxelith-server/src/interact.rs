//! Resolve instant actions serially so the next request sees every previous transfer.
use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{
    BlockDef, BlockId, BlockPos, BlockRole, Feat, Hearth, HeldSlot, ItemStack,
    RetortSpot, Trap,
};
use voxelith_protocol::{Interact, Noise, PlayerPose};

use crate::reports::Why;
use crate::{
    DropSpawn, Edits, PlayerInventory,
    budget::{Request, Requests},
    deeds::Record,
    luck::Luck,
    retort::RetortClick,
    sleep::Beds,
    trading::Market,
    wildlife::{Hands, Lifting, Voices},
    world::Half,
};

/// Share the terrain edit gate and the drop stream between picking and fire actions.
#[derive(SystemParam)]
pub(crate) struct Interactions<'w, 's> {
    edits: Edits<'w, 's>,
    beds: Beds<'w, 's>,
    lifting: Lifting<'w, 's>,
    market: Market<'w>,
    voices: Voices<'w, 's>,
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
            let done =
                actions.interact((client, id), pose, &mut player, message);
            if let Err((action, reason)) = done {
                let pos = Some(message.pos);
                actions.edits.reports.refuse(id, action, pos, reason);
            }
            // The next click can already put it back on the rack.
            record.discover(&player, actions.edits.content());
        }
    }

    /// Check a click against the live world, and return the block that it is about.
    fn authorize(
        &mut self,
        id: Entity,
        player: &mut PlayerInventory,
        &Interact {
            pos,
            slot,
            expected_item,
            ..
        }: &Interact,
    ) -> Result<BlockId, Why> {
        if self.laden.contains(&id) {
            return Err(Why::Laden);
        }
        // Validate each click against the live selection, even for target-only actions.
        if !player.inventory.wields(slot) {
            return Err(Why::Rule("the slot is not in the hand any more"));
        }
        // An earlier swap in this tick must not turn fuel into a rack transfer or vice versa.
        if player.inventory.held(slot).map(|stack| stack.item) != expected_item
        {
            player.queue_snapshot();
            return Err(Why::Rule(
                "the hand holds another item than the click names",
            ));
        }
        // A crop can be ripe or dead since the last job, but only a valid click may ask.
        self.edits.reach().touch(id, pos)?;
        self.edits.catch_up(pos);
        let block = self.edits.reach().touch(id, pos)?;
        self.edits.reach().unhidden(pos)?;
        let content = self.edits.content();
        // Everybody may go in and out, sleep and trade where other people live. Their water
        // is their own.
        let gate = content.blocks.def(block).and_then(BlockDef::flow);
        let welcome = match content.role(block) {
            BlockRole::Door => gate.is_none(),
            BlockRole::Bed | BlockRole::Trader => true,
            _ => false,
        };
        if !welcome {
            self.edits.reach().unclaimed(pos)?;
        }
        Ok(block)
    }

    /// Pick ripe bushes and crops before inspecting the hand. Then compost and pots of water
    /// come before whatever else the block is there for. A refusal names what the click was
    /// about, and why nothing came of it.
    fn interact(
        &mut self,
        (client, id): (ClientId, Entity),
        pose: &PlayerPose,
        player: &mut PlayerInventory,
        click: &Interact,
    ) -> Result<(), (&'static str, Why)> {
        let &Interact {
            pos, slot, careful, ..
        } = click;
        let block = self
            .authorize(id, player, click)
            .map_err(|reason| ("click", reason))?;
        let role = self.edits.content().role(block);
        // Whatever has gone cold since the last minute counts as cold for this click.
        if player.inventory.cool(self.edits.clock.time().total_hours) {
            player.queue_snapshot();
        }
        // Harvest is always a main-hand action, independent of its contents.
        let main = matches!(slot, HeldSlot::Hotbar(_));
        let ripe = matches!(role, BlockRole::Berries | BlockRole::Harvest);
        // Whoever holds glowing steel over water means the water.
        if self.edits.is_water(pos)
            && let Some(dip) = self.edits.dip(slot, player)
        {
            let sight = self.edits.reach().exposed(id, pos);
            sight.map_err(|reason| ("quench", reason))?;
            let done = dip.and_then(|dip| {
                self.edits
                    .quench((id, pose), slot, player, dip, &mut self.rng)
            });
            let noise = done.map_err(|reason| ("quench", reason))?;
            self.voices.noise(noise, pos.0.as_dvec3() + 0.5);
            return Ok(());
        }
        // The main hand harvests what is ripe. Otherwise compost and water come first, also on
        // farmland, which is there for the hammer as well.
        if !(main && ripe)
            && (self.edits.fertilize(id, pos, slot, player)
                || self.edits.pour(id, pose, pos, slot, player))
        {
            return Ok(());
        }
        if role.needs_sight() {
            let sight = self.edits.reach().exposed(id, pos);
            sight.map_err(|reason| ("click", reason))?;
        }
        match role {
            BlockRole::Berries if main => self.pick(pos, block),
            BlockRole::Harvest if main => {
                self.edits.harvest(id, pos, block, slot, player);
            },
            BlockRole::Trap(trap) => {
                let opened = self.open_trap(id, pos, slot, player, &trap);
                opened.map_err(|reason| ("lift", reason))?;
            },
            BlockRole::Bed => {
                if self.edits.terrain.half(pos, block) == Some(Half::Missing) {
                    return Err((
                        "sleep",
                        Why::Rule("the other half of the bed is missing"),
                    ));
                }
                self.beds.lie_down(client, id, pose, pos);
            },
            BlockRole::Trader => {
                let by = (client, id);
                let shown = self.market.greet(by, pos, &self.edits);
                shown.map_err(|reason| ("trade", reason))?;
            },
            BlockRole::Door => {
                let moved = self.edits.toggle(pos);
                moved.map_err(|reason| ("toggle", reason))?;
            },
            BlockRole::Hearth(Hearth::Forge, _) => {
                self.edits.forge(id, pos, player, pose, (slot, careful));
            },
            BlockRole::Hearth(Hearth::Bloomery, _) => {
                let done = self.edits.bloomery(id, pos, player, pose, slot);
                done.map_err(|reason| ("bloomery", reason))?;
            },
            BlockRole::Hearth(Hearth::Retort, _) | BlockRole::Casket => {
                let spot = if role == BlockRole::Casket {
                    RetortSpot::Casket
                } else {
                    RetortSpot::Grate
                };
                let hand = RetortClick {
                    spot,
                    slot,
                    careful,
                };
                let done = self.edits.retort(id, pos, player, pose, hand);
                done.map_err(|reason| ("retort", reason))?;
            },
            BlockRole::Hearth(Hearth::Dome, _) => {
                let done = self.edits.dome(id, pos, player, slot);
                done.map_err(|reason| ("dome", reason))?;
            },
            BlockRole::Bellows => {
                let blown = self.edits.blow(id, pos);
                let forge = blown.map_err(|reason| ("blow", reason))?;
                // Sparks fly out of the coals on top.
                let at = forge.0.as_dvec3() + DVec3::new(0.5, 1., 0.5);
                self.voices.noise(Noise::Bellows, at);
            },
            BlockRole::Barrel => {
                let hand = (slot, careful);
                let luck = &mut self.rng;
                let done =
                    self.edits.barrel((id, pose), pos, player, hand, luck);
                let noise = done.map_err(|reason| ("barrel", reason))?;
                // Whoever hears of a crack looks for the barrel there.
                self.voices.noise(noise, pos.0.as_dvec3() + 0.5);
            },
            BlockRole::Lever => {
                let moved = self.edits.shift(pos);
                moved.map_err(|reason| ("shift", reason))?;
                self.voices.noise(Noise::Shift, pos.0.as_dvec3() + 0.5);
            },
            BlockRole::Pulley => {
                let done = self.edits.strap(id, pos, player, pose, slot);
                done.map_err(|reason| ("strap", reason))?;
                self.voices.noise(Noise::Shift, pos.0.as_dvec3() + 0.5);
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
                    return Err((
                        "work",
                        Why::Rule("another tool has just worked on it"),
                    ));
                }
                let done = &mut self.worked;
                self.edits.work(id, pos, slot, player, done);
            },
            BlockRole::Kiln => self.edits.tend_kiln(id, pos, slot, player),
            BlockRole::Anvil => {
                let moved = self.edits.swap_anvil(id, pos, slot, player);
                moved.map_err(|reason| ("anvil", reason))?;
            },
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
        Ok(())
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
    ) -> Result<(), Why> {
        if !player.inventory.is_empty_handed() || slot == HeldSlot::Offhand {
            return Err(Why::Rule("it takes both hands to lift an animal"));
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
            Hands::Refused(reason) => return Err(reason.into()),
        }
        self.edits.apply(pos, trap.empty.into());
        Ok(())
    }
}
