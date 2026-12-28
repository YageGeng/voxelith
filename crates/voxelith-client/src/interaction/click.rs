//! Choose one hand and dispatch one action for each right click.
use bevy::math::IVec3;
use typed_builder::TypedBuilder;
use voxelith_core::{
    Angling, BlockDef, BlockId, BlockPos, BlockRole, Content, Face, Furniture,
    HeldSlot, Individual, InventoryAction, ItemDef, ItemId, KilnAction,
    Lighter, PitAction, PitTop, Pot, RayHit, UseAction,
};
use voxelith_protocol::{
    FirePit, Interact, LineRequest, Pat, PlaceBlock, PlayerPose,
};

use super::{Aim, Interaction, Pointer, UseProgress, held_use::UsePress};
use crate::{
    chunks::TerrainQuery,
    input::{Action, Key},
    ui::OpenScreen,
};

/// The one effect of a new right click, decided before anything is sent.
enum RightClick {
    Interact(Interact),
    // Ignition, eating, butchering and aiming continue until the button or the stack changes.
    Hold(HeldSlot, UseAction),
    // Resolve the adjacent cell only after committing to a hand.
    Place {
        hit: RayHit,
        slot: HeldSlot,
    },
    OpenChest(BlockPos),
    /// Stroke the animal right ahead, or lift it.
    Pat,
    /// Throw the line of the rod in the main hand, or pull it in.
    Cast,
    Reel,
    /// Ask for the shapes of a blank or the text of a sign.
    Open(BlockPos),
    /// End the click without any effect, also for the other hand.
    Ignore,
    /// The same, but tell the player that the hand holds too little for a batch.
    TooLittle,
    /// The same for a bow without anything to shoot.
    NoArrows,
}

/// A button that has sown a seed and goes on doing so until it comes up.
#[derive(Clone, Copy, TypedBuilder)]
pub(super) struct Sowing {
    key: Key,
    slot: HeldSlot,
    seed: ItemId,
    /// What the main hand had selected, which can be another slot than that of the seed.
    main: HeldSlot,
    /// Where the last seed went.
    last: BlockPos,
}

impl Interaction<'_, '_> {
    /// Resolve target-only actions first and give each hand at most one chance.
    ///
    /// `water` is the surface under the crosshair, which no other target cares about.
    fn decide(
        &self,
        hit: Option<RayHit>,
        water: Option<BlockPos>,
        using: Action,
    ) -> Option<RightClick> {
        let inventory = &self.player.inventory;
        let main = inventory.main_hand();
        // Whoever waits for a bite cannot look for a free spot to click on first.
        let items = &self.target.content.0.items;
        if self.line.0.is_some() && inventory.rod(items).is_some() {
            return Some(RightClick::Reel);
        }
        // These need no item, so an empty main hand can do them as well.
        let interact = |pos| {
            Some(RightClick::Interact(Interact {
                pos,
                slot: main,
                expected_item: inventory.held(main).map(|stack| stack.item),
            }))
        };
        // An animal right ahead comes before whatever is behind it.
        if let Some(animal) = self.target.aim.sighted() {
            let mut hands = inventory.hands().into_iter();
            let work = hands.find_map(|slot| self.handle(slot));
            let tame = animal
                .care
                .is_some_and(|care| care.generation >= Individual::STROKED);
            let pat = !animal.dead && inventory.is_empty_handed() && tame;
            if let Some(action) = work.or(pat.then_some(RightClick::Pat)) {
                return Some(action);
            }
        }
        // Shift-use bypasses chests, doors, beds and signs, not a harvest or a fire pit.
        let plain = using != Action::UseItem;
        // Whatever ends in the last arm leaves the click to the hands. No wildcard here, so
        // that a new kind of target has to choose.
        match *self.target.aim {
            Aim::Ripe(pos)
            | Aim::Wild {
                pos, ripe: true, ..
            } => return interact(pos),
            // Aiming at the soil itself still waters what is ripe already.
            Aim::Field {
                pos, soil, above, ..
            } if pos != soil
                && self.target.role(above.occupant()) == BlockRole::Harvest =>
            {
                return interact(pos);
            },
            Aim::Fixture(pos) if plain => return interact(pos),
            // It takes both hands to lift the animal out. The label tells as much.
            Aim::Trap { pos, .. } if plain => {
                return if inventory.is_empty_handed() {
                    interact(pos)
                } else {
                    Some(RightClick::Ignore)
                };
            },
            Aim::Container { pos, .. } if plain => {
                return Some(RightClick::OpenChest(pos));
            },
            Aim::Sign { pos, .. } if plain => {
                return Some(RightClick::Open(pos));
            },
            // Fuel, fire and bowls go to the pit first. Anything else opens the pot.
            Aim::Pit {
                pos,
                replica:
                    Some(FirePit {
                        top: Some(PitTop::Pot(pot)),
                        ..
                    }),
                ..
            } if plain => {
                let empty = |slot| inventory.held(slot).is_none();
                // There is nothing to arrange in what boils down or has done so.
                let closed = matches!(pot, Pot::Brine { .. } | Pot::Dry(_));
                let takes = matches!(pot, Pot::Dry(_)) && empty(main);
                let hands = inventory.hands().into_iter();
                return hands
                    .filter(|&slot| !empty(slot) || takes && slot == main)
                    .find_map(|slot| self.use_pit(slot))
                    .or(Some(if closed {
                        RightClick::Ignore
                    } else {
                        RightClick::OpenChest(pos)
                    }));
            },
            // A blank keeps the click to itself even when its shape is settled.
            Aim::Blank { pos, live } if plain => {
                return live
                    .is_open(&self.target.content.0)
                    .then_some(RightClick::Open(pos));
            },
            Aim::Other
            | Aim::Wild { .. }
            | Aim::Field { .. }
            | Aim::Fixture(_)
            | Aim::Trap { .. }
            | Aim::Container { .. }
            | Aim::Sign { .. }
            | Aim::Pit { .. }
            | Aim::Blank { .. }
            | Aim::Kiln { .. }
            | Aim::Station { .. }
            | Aim::Pot { .. }
            | Aim::Workable { .. }
            | Aim::Cutting { .. }
            | Aim::Hive { .. }
            | Aim::Column(_)
            | Aim::Animal { .. } => {},
        }
        // An animal hides the block and the water behind it, also where no arm reaches it.
        let (hit, water) = if matches!(*self.target.aim, Aim::Animal { .. }) {
            (None, None)
        } else {
            (hit, water)
        };
        let mut hands = inventory.hands().into_iter();
        hands.find_map(|slot| self.use_hand(slot, hit, water))
    }

    /// Cut up, tie or milk the aimed animal if this hand has something for it.
    fn handle(&self, slot: HeldSlot) -> Option<RightClick> {
        let content = &self.target.content.0;
        let held = self.player.inventory.held(slot)?;
        let action = UseAction::handling(held, content)?;
        let species = self.target.aim.sighted()?.species;
        let def = content.animals.def(species)?;
        if !def.takes(action) {
            return None;
        }
        self.target.aim.subject(action)?;
        Some(RightClick::Hold(slot, action))
    }

    /// Tend the aimed pit with this hand, if its stack is good for anything there.
    fn use_pit(&self, slot: HeldSlot) -> Option<RightClick> {
        let stack = self.player.inventory.held(slot);
        let (pos, action) = self.target.pit_action(stack)?;
        Some(match action {
            PitAction::Light(Lighter::Drill(drill)) => {
                RightClick::Hold(slot, UseAction::Ignite { pos, drill })
            },
            // A withdrawal explicitly names the empty hand used for this click.
            _ => RightClick::Interact(Interact {
                pos,
                slot,
                expected_item: stack.map(|s| s.item),
            }),
        })
    }

    /// Do to the aimed block what this hand is good for there, or leave the hand to its
    /// other uses.
    fn use_block(&self, slot: HeldSlot) -> Option<RightClick> {
        let stack = self.player.inventory.held(slot);
        let Content { items, blocks, .. } = &self.target.content.0;
        let interact = |pos| {
            RightClick::Interact(Interact {
                pos,
                slot,
                expected_item: stack.map(|s| s.item),
            })
        };
        // Tools change farmland and other ground alike, unlike the plant above it.
        let work = |pos, block, above| {
            let tool = stack?.usable_tool(items)?;
            blocks.worked(block, tool, above)?;
            Some(interact(pos))
        };
        match *self.target.aim {
            Aim::Pit { .. } => self.use_pit(slot),
            Aim::Kiln { .. } => {
                let (pos, action) = self.target.kiln_action(stack)?;
                Some(match action {
                    KilnAction::Light(Lighter::Drill(drill)) => {
                        RightClick::Hold(slot, UseAction::Ignite { pos, drill })
                    },
                    KilnAction::Cover(_)
                    | KilnAction::Light(Lighter::Torch) => interact(pos),
                    // Three logs must not land on the kiln as a block.
                    KilnAction::TooFew => RightClick::Ignore,
                })
            },
            Aim::Station { .. } => {
                let (pos, process) = self.target.process(stack)?;
                Some(match stack {
                    None => interact(pos),
                    Some(stack) if process.is_fed_by(Some(stack)) => {
                        RightClick::Hold(slot, process.hold(pos, stack.item))
                    },
                    Some(_) => RightClick::TooLittle,
                })
            },
            Aim::Field {
                pos,
                soil,
                block,
                above,
                watered,
            } => {
                let item = stack?.item;
                let pot = self.target.pot();
                let spreads = items.def(item)?.fertilizer.is_some()
                    || pot.is_some_and(|pot| pot.filled == item);
                if spreads && watered {
                    return Some(interact(pos));
                }
                // Farmland is still something to work on.
                (pos == soil).then(|| work(pos, block, above)).flatten()
            },
            Aim::Workable { pos, block, above } => work(pos, block, above),
            Aim::Pot { pos, cell } => {
                let plant = items.def(stack?.item)?.block?;
                if !blocks.def(plant)?.is_potted() {
                    return None;
                }
                // A second plant must not end up beside the pot that is already taken.
                let fits = blocks.planted(cell, plant).is_some();
                Some(if fits {
                    interact(pos)
                } else {
                    RightClick::Ignore
                })
            },
            // Shift-use gets here with what else a click would have opened.
            Aim::Other
            | Aim::Ripe(_)
            | Aim::Wild { .. }
            | Aim::Fixture(_)
            | Aim::Trap { .. }
            | Aim::Container { .. }
            | Aim::Sign { .. }
            | Aim::Blank { .. }
            | Aim::Cutting { .. }
            | Aim::Hive { .. }
            | Aim::Column(_)
            | Aim::Animal { .. } => None,
        }
    }

    /// Let either hand serve the aimed block first, then look for water, a place for its
    /// block, and at last for what it does anywhere.
    fn use_hand(
        &self,
        slot: HeldSlot,
        hit: Option<RayHit>,
        water: Option<BlockPos>,
    ) -> Option<RightClick> {
        let stack = self.player.inventory.held(slot);
        // Only an empty main hand may take food from a rack.
        if slot == HeldSlot::Offhand && stack.is_none() {
            return None;
        }
        if let Some(action) = self.use_block(slot) {
            return Some(action);
        }
        let stack = stack?;
        let content = &self.target.content.0;
        // The server tells fresh water from the sea.
        if let Some(pos) = water
            && self.target.pot().is_some_and(|pot| pot.empty == stack.item)
        {
            return Some(RightClick::Interact(Interact {
                pos,
                slot,
                expected_item: Some(stack.item),
            }));
        }
        if let Some(hit) = hit
            && content.items.def(stack.item)?.placed().is_some()
        {
            return Some(RightClick::Place { hit, slot });
        }
        if let Some(rod) = self.player.inventory.rod(&content.items) {
            // Without water in sight a rod is no good for anything.
            if rod == stack && slot != HeldSlot::Offhand {
                return water.map(|_| RightClick::Cast);
            }
            // Whoever misses the water does not mean to eat the bait.
            if content.items.def(stack.item)?.bait.is_some() {
                return None;
            }
        }
        let action = UseAction::bare(stack, self.can_eat(), content)?;
        // Any animal in reach has had its turn.
        if action.needs_animal() {
            return None;
        }
        // The server draws no empty string either.
        Some(if self.player.inventory.feeds(action, &content.items) {
            RightClick::Hold(slot, action)
        } else {
            RightClick::NoArrows
        })
    }

    /// Send the decision and predict only a reachable placement.
    pub(super) fn right_click(
        &mut self,
        hit: Option<RayHit>,
        pose: &PlayerPose,
        terrain: &TerrainQuery<'_>,
        using: Action,
        held: Option<Key>,
    ) {
        // Only an empty pot and a rod in the main hand look for water, and only at the moment
        // of the click.
        let Content { items, blocks, .. } = &self.target.content.0;
        let pot = self.target.pot().map(|pot| pot.empty);
        let inventory = &self.player.inventory;
        let water = inventory
            .hands()
            .into_iter()
            .filter_map(|slot| inventory.held(slot))
            .find_map(|stack| {
                if Some(stack.item) == pot {
                    return Pointer::water(pose, terrain);
                }
                inventory.rod(items).filter(|&rod| rod == stack)?;
                let sight = pose.ray(pose.look());
                Angling::aim(sight, blocks, |at| Some(terrain.cell(at)?.block))
            });
        let Some(action) = self.decide(hit, water, using) else {
            return;
        };
        match action {
            RightClick::Interact(request) => {
                self.requests.interactions.write(request);
            },
            RightClick::OpenChest(pos) => {
                // The screen waits for the snapshot that carries the contents.
                let request = self.player.act(
                    InventoryAction::OpenChest(pos),
                    &self.target.content.0,
                );
                self.requests.inventory.write(request);
            },
            RightClick::Cast => {
                let bags = &self.player.inventory;
                let items = &self.target.content.0.items;
                let Some(&rod) = bags.rod(items) else {
                    return;
                };
                let cast = LineRequest::Cast {
                    yaw: pose.yaw,
                    pitch: pose.pitch,
                    slot: bags.main_hand(),
                    rod,
                    bait: bags.bait(items),
                };
                self.requests.lines.write(cast);
            },
            RightClick::Reel => {
                self.requests.lines.write(LineRequest::Reel);
            },
            RightClick::Pat => {
                let PlayerPose { yaw, pitch, .. } = *pose;
                self.requests.pats.write(Pat { yaw, pitch });
            },
            RightClick::Open(pos) => {
                self.requests.screens.write(OpenScreen(pos));
            },
            RightClick::Ignore => {},
            RightClick::NoArrows => self.notice.say("bow.no_arrows"),
            RightClick::TooLittle => self.notice.say("station.too_little"),
            RightClick::Hold(slot, action) => {
                // A tap released within this frame cannot become a click with the other hand.
                if let Some(key) = held {
                    *self.pressed.active.progress =
                        UseProgress::Waiting(UsePress { slot, action, key });
                    self.pressed.active.start_when_ready(&self.player);
                }
            },
            RightClick::Place { hit, slot } => {
                let main = self.player.inventory.main_hand();
                let seed = self.player.inventory.held(slot);
                let seed = seed.map(|stack| stack.item);
                let placed = self.place(hit, slot, pose, terrain);
                let blocks = &self.target.content.0.blocks;
                if let Some((last, block)) = placed
                    && blocks.sows(block)
                    && let Some((key, seed)) = held.zip(seed)
                {
                    *self.pressed.sowing = Some(
                        Sowing::builder()
                            .key(key)
                            .slot(slot)
                            .seed(seed)
                            .main(main)
                            .last(last)
                            .build(),
                    );
                }
                let is_sign = |id| {
                    let used = blocks.def(id).and_then(BlockDef::furniture);
                    used == Some(Furniture::Sign)
                };
                // Shift leaves a new sign empty. A click beside a sign can name its cell.
                if using != Action::UseItem
                    && let Some((pos, block)) = placed
                    && is_sign(block)
                    && !terrain.target(pos).is_some_and(is_sign)
                {
                    self.requests.screens.write(OpenScreen(pos));
                }
            },
        }
    }

    /// Go on sowing while the button that sowed the first seed stays down.
    ///
    /// Each piece of empty farmland under the crosshair gets one seed by the way of every
    /// other block, so the server judges each of them.
    pub(super) fn sweep(
        &mut self,
        down: impl FnOnce(Key) -> bool,
        pose: &PlayerPose,
        terrain: &TerrainQuery<'_>,
    ) {
        let Some(sowing) = *self.pressed.sowing else {
            return;
        };
        let inventory = &self.player.inventory;
        let held = inventory.held(sowing.slot).map(|stack| stack.item);
        // Nobody goes on with a hand that holds something else by now.
        if !down(sowing.key)
            || inventory.main_hand() != sowing.main
            || held != Some(sowing.seed)
        {
            *self.pressed.sowing = None;
            return;
        }
        let Aim::Field { soil, above, .. } = *self.target.aim else {
            return;
        };
        // The answer to the last seed is still on its way.
        if sowing.last == BlockPos(soil.0 + IVec3::Y)
            || !self.target.content.0.blocks.makes_room(above)
        {
            return;
        }
        let hit = RayHit {
            pos: soil,
            face: Face::Up,
        };
        if let Some((last, _)) = self.place(hit, sowing.slot, pose, terrain) {
            *self.pressed.sowing = Some(Sowing { last, ..sowing });
        }
    }

    /// Put down what this slot holds, on the aimed cell or beside it.
    ///
    /// A failed reach, support or occupancy check never retries with another slot. Returns
    /// what the server was asked for.
    pub(super) fn place(
        &mut self,
        hit: RayHit,
        slot: HeldSlot,
        pose: &PlayerPose,
        terrain: &TerrainQuery<'_>,
    ) -> Option<(BlockPos, BlockId)> {
        let content = &self.target.content.0;
        // Remember the item before prediction can spend the last unit.
        let item = self.player.inventory.held(slot).map(|stack| stack.item);
        let block = item
            .and_then(|item| content.items.def(item))
            .and_then(ItemDef::placed);
        let (item, block) = item.zip(block)?;
        let blocks = &content.blocks;
        // A click on a column names the column, not the cell beside it.
        let extends = terrain.target(hit.pos) == Some(block)
            && blocks.def(block).is_some_and(BlockDef::stacks);
        let pos = if extends || terrain.replaceable(hit.pos) {
            Some(hit.pos)
        } else {
            hit.pos.0.checked_add(hit.face.normal()).map(BlockPos)
        };
        let pos = pos
            .and_then(|pos| blocks.landing(block, pos, |at| terrain.cell(at)));
        let Some(pos) = pos else {
            tracing::debug!("no room for {block:?} at {:?}", hit.pos);
            return None;
        };
        if !pose.can_reach(pos) || !self.player.predict_place(slot, content) {
            return None;
        }
        self.requests.edits.write(PlaceBlock {
            pos,
            slot,
            expected_item: Some(item),
        });
        let def = content.items.def(item);
        // A click beside a blank can name its cell. That one is no news.
        if def.and_then(|def| content.becomes_blank(def)).is_some()
            && self.target.blanks.get(pos).is_none()
        {
            self.requests.screens.write(OpenScreen(pos));
        }
        Some((pos, block))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Interaction, MiningProgress};
    use super::*;
    use crate::{ClientContent, ClientInventory, input::Input, tests::Harness};
    use bevy::{ecs::system::SystemState, math::DVec3, prelude::*};
    use voxelith_core::{
        BlockId, Face, FireState, GameMode, HeldSlot::Hotbar, Inventory,
        ItemId, ItemStack, Pot, ToolKind, Vitals,
    };
    use voxelith_protocol::{FirePit, Hold, HoldUse, InventoryRequest};

    /// Include the hand in the observed effect so the priority tables also reject double sends.
    #[derive(Debug, PartialEq)]
    enum ClickEffect {
        Instant(HeldSlot),
        Place(HeldSlot),
        Eat(HeldSlot),
        Ignite(HeldSlot),
        Work(HeldSlot),
        Throw(HeldSlot),
        Open,
        Shape,
    }

    impl crate::tests::Harness {
        /// Aim at one fixture cell and inspect every output channel for this press.
        fn click_effects(
            &mut self,
            x: i32,
            [right, left]: [&str; 2],
            action: Action,
            full: bool,
        ) -> Vec<ClickEffect> {
            use crate::vitals::LocalVitals;
            use ClickEffect::*;
            let world = self.0.world_mut();
            let mut state = SystemState::<(
                Interaction<'_, '_>,
                TerrainQuery<'_>,
            )>::new(world);
            world.resource_mut::<LocalVitals>().meters = Some(if full {
                Vitals::fresh()
            } else {
                Vitals::fresh().respawned()
            });
            let pos = BlockPos(IVec3::new(x, 4, 5));
            let hit = (x != 0).then_some(RayHit {
                pos,
                face: Face::Up,
            });
            let mut pose = Self::pose();
            pose.position = pos.0.as_dvec3() + DVec3::Z * 3.;
            let (mut input, terrain) = state.get_mut(world).unwrap();
            input.player.mode = GameMode::Survival;
            let content = &input.target.content.0;
            // One unit, unless a number stands before the name.
            let stack = |name: &str| {
                if name.is_empty() {
                    return None;
                }
                let (count, name) = name.split_once(' ').unwrap_or(("1", name));
                let item = content.items.id(&format!("base:{name}")).unwrap();
                ItemStack::fresh(item, count.parse().unwrap(), content)
            };
            input.player.inventory.selected = 2;
            input.player.inventory.hotbar[2] = stack(right);
            input.player.inventory.offhand = stack(left);
            *input.pressed.active.progress = UseProgress::Idle;
            input.target.update(hit, &terrain);
            input.right_click(
                hit,
                &pose,
                &terrain,
                action,
                Some(MouseButton::Right.into()),
            );
            let aimed =
                input.pressed.active.progress.press().map(|it| it.action);

            let mut effects = Vec::new();
            for request in world.resource_mut::<Messages<Interact>>().drain() {
                assert_eq!(request.pos, pos);
                effects.push(Instant(request.slot));
            }
            for request in world.resource_mut::<Messages<PlaceBlock>>().drain()
            {
                assert_eq!(request.pos, BlockPos(pos.0 + IVec3::Y));
                effects.push(Place(request.slot));
            }
            for request in world.resource_mut::<Messages<HoldUse>>().drain() {
                let HoldUse::Start(hold) = request else {
                    panic!("{request:?} without a hold");
                };
                let throws = matches!(aimed, Some(UseAction::Throw(_)));
                let works = matches!(aimed, Some(UseAction::Process { .. }));
                effects.push(if let Some(target) = hold.target {
                    assert_eq!(target, pos);
                    if works {
                        Work(hold.slot)
                    } else {
                        Ignite(hold.slot)
                    }
                } else if throws {
                    Throw(hold.slot)
                } else {
                    Eat(hold.slot)
                });
            }
            for request in
                world.resource_mut::<Messages<InventoryRequest>>().drain()
            {
                assert_eq!(request.action, InventoryAction::OpenChest(pos));
                effects.push(Open);
            }
            for offer in world.resource_mut::<Messages<OpenScreen>>().drain() {
                // A stone that was laid down in this very click has its offer as well.
                if effects.is_empty() {
                    assert_eq!(offer, OpenScreen(pos));
                    effects.push(Shape);
                } else {
                    assert_eq!(offer.0, BlockPos(pos.0 + IVec3::Y));
                }
            }
            effects
        }
    }

    /// A pot opens for everything that is of no use to the fire or to its meal.
    #[test]
    fn a_pot_takes_the_click() {
        use ClickEffect::*;
        let main = Hotbar(2);
        let both = HeldSlot::Offhand;
        let mut session = crate::tests::Harness::click_scene();
        let content = session.0.world().resource::<ClientContent>().0.clone();
        let meal = ItemStack::builder()
            .item(content.items.id("base:meal-stew").unwrap())
            .count(2)
            .build();
        let salt = content.items.id("base:salt").unwrap();
        let salt = ItemStack::builder().item(salt).count(2).build();
        let (brine, dry) = (Pot::Brine { cooked_hours: 1. }, Pot::Dry(salt));
        for (pot, hands, action, expected) in [
            (Pot::WATER, ["", ""], Action::Use, Some(Open)),
            (Pot::WATER, ["carrot", ""], Action::Use, Some(Open)),
            (Pot::WATER, ["bolete", ""], Action::Use, Some(Open)),
            (Pot::WATER, ["bowl", ""], Action::Use, Some(Open)),
            (Pot::WATER, ["granite", ""], Action::Use, Some(Open)),
            // The fire comes first, from either hand.
            (Pot::WATER, ["planks", ""], Action::Use, Some(Instant(main))),
            (
                Pot::WATER,
                ["bow-drill", ""],
                Action::Use,
                Some(Ignite(main)),
            ),
            (Pot::WATER, ["", "planks"], Action::Use, Some(Instant(both))),
            (
                Pot::Meal(meal),
                ["bowl", ""],
                Action::Use,
                Some(Instant(main)),
            ),
            (
                Pot::Meal(meal),
                ["carrot", "bowl"],
                Action::Use,
                Some(Instant(both)),
            ),
            (Pot::Meal(meal), ["", ""], Action::Use, Some(Open)),
            (Pot::Empty, ["bowl", ""], Action::Use, Some(Open)),
            // There is nothing to arrange while water boils down, or in what is left of it.
            (brine, ["", ""], Action::Use, None),
            (brine, ["carrot", ""], Action::Use, None),
            (brine, ["planks", ""], Action::Use, Some(Instant(main))),
            (dry, ["", ""], Action::Use, Some(Instant(main))),
            (dry, ["carrot", ""], Action::Use, None),
            // Shift goes past the screen, to take the pot or to use the stack.
            (Pot::WATER, ["", ""], Action::UseItem, Some(Instant(main))),
            (
                Pot::WATER,
                ["granite", ""],
                Action::UseItem,
                Some(Place(main)),
            ),
        ] {
            let world = session.0.world_mut();
            let mut pits = world.query::<&mut FirePit>();
            // The cold pit at 4 has fuel in it.
            let mut pit = pits
                .iter_mut(world)
                .find(|pit| pit.pos.0.x == 4)
                .expect("pit");
            pit.top = Some(PitTop::Pot(pot));
            let effects = session.click_effects(4, hands, action, false);
            assert_eq!(
                effects,
                Vec::from_iter(expected),
                "{pot:?} {hands:?} {action:?}"
            );
        }
    }

    /// Preserve the full single-hand priority table through the shared dispatch path.
    #[test]
    fn right_click_routes_by_priority() {
        use ClickEffect::*;
        let main = Hotbar(2);
        let mut session = crate::tests::Harness::click_scene();
        // The notice stays on the screen for a while.
        let mut told = false;
        // X coordinates index the adjacent targets in click_scene.
        for (x, code, expected) in [
            (3, "", Some(Instant(main))),
            (3, "planks", Some(Instant(main))),
            (3, "blueberry", Some(Instant(main))),
            (4, "bow-drill", Some(Ignite(main))),
            (5, "bow-drill", None),
            (6, "bow-drill", None),
            (4, "planks", Some(Instant(main))),
            (5, "log-oak", Some(Instant(main))),
            (5, "stick", Some(Instant(main))),
            (5, "torch-out", Some(Instant(main))),
            (4, "stick", None),
            (4, "bolete", Some(Instant(main))),
            (5, "bolete", Some(Instant(main))),
            (7, "bolete", Some(Eat(main))),
            (8, "bolete", Some(Eat(main))),
            (5, "", Some(Instant(main))),
            (4, "", None),
            (4, "torch-out", Some(Place(main))),
            (9, "planks", Some(Place(main))),
            (4, "blueberry", Some(Eat(main))),
            (9, "blueberry", Some(Eat(main))),
            // Grain waits for a pot, however hungry the player is.
            (9, "grain", None),
            (9, "flax-seeds", Some(Place(main))),
            (4, "cooking-pot-water", Some(Instant(main))),
            (5, "cooking-pot-water", Some(Place(main))),
            (9, "", None),
            (10, "", Some(Open)),
            (10, "planks", Some(Open)),
            (10, "blueberry", Some(Open)),
            // A stone lies down on anything but a blank, which takes the click itself.
            (9, "stone", Some(Place(main))),
            (10, "stone", Some(Open)),
            (11, "", Some(Shape)),
            (11, "stone", Some(Shape)),
            (11, "planks", Some(Shape)),
            (11, "blueberry", Some(Shape)),
            (12, "", None),
            (12, "stone", None),
            (12, "planks", None),
            (12, "blueberry", None),
            // So does a piece of clay with the lumps at 13 and 14.
            (9, "clay", Some(Place(main))),
            (10, "clay", Some(Open)),
            (11, "clay", Some(Shape)),
            (13, "", Some(Shape)),
            (13, "clay", Some(Shape)),
            (13, "stone", Some(Shape)),
            (13, "planks", Some(Shape)),
            (14, "", None),
            (14, "clay", None),
            (14, "blueberry", None),
            // A door opens whatever the hand holds.
            (26, "", Some(Instant(main))),
            (26, "planks", Some(Instant(main))),
            (26, "blueberry", Some(Instant(main))),
            (26, "stone", Some(Instant(main))),
            // So does either half of a bed.
            (27, "planks", Some(Instant(main))),
            // Tools work the soil as long as whatever grows on it can stay.
            (28, "stone-hoe", Some(Instant(main))),
            (28, "stone-hammer", Some(Instant(main))),
            (28, "stone-shovel", None),
            (28, "planks", Some(Place(main))),
            (29, "stone-hoe", Some(Instant(main))),
            (29, "stone-hammer", None),
            (9, "stone-hoe", None),
            // A spear flies unless the click opens something.
            (0, "stone-spear", Some(Throw(main))),
            (9, "stone-spear", Some(Throw(main))),
            (28, "stone-spear", Some(Throw(main))),
            (10, "stone-spear", Some(Open)),
            (26, "stone-spear", Some(Instant(main))),
            // A sign asks for its text.
            (30, "", Some(Shape)),
            (30, "planks", Some(Shape)),
            (30, "sign", Some(Shape)),
            (30, "stone-spear", Some(Shape)),
            (30, "blueberry", Some(Shape)),
            // A quern grinds whole batches and takes nothing else.
            (31, "", None),
            (31, "2 grain", Some(Work(main))),
            (31, "grain", None),
            (31, "planks", Some(Place(main))),
            (31, "blueberry", Some(Eat(main))),
        ] {
            let effects =
                session.click_effects(x, [code, ""], Action::Use, false);
            assert_eq!(effects, expected.as_slice(), "x={x}, hand={code}");
            // Only a batch that is too small says why nothing happens.
            let notice =
                session.0.world().resource::<crate::hud::Notice>().key();
            let small = (x, code) == (31, "grain");
            assert_eq!(notice.is_some(), small || told, "x={x}, hand={code}");
            told |= small;
        }
    }

    /// Work ends when the server says so, but only at the station that it means.
    #[test]
    fn the_server_ends_work_at_a_station() {
        use voxelith_protocol::WorkStopped;
        let mut session = crate::tests::Harness::click_scene();
        let effects =
            session.click_effects(31, ["2 grain", ""], Action::Use, false);
        assert_eq!(effects, [ClickEffect::Work(Hotbar(2))]);
        let world = session.0.world_mut();
        let mut state = SystemState::<Interaction<'_, '_>>::new(world);
        // News of another place or another hand comes too late to mean this press.
        for (x, slot, crowded) in
            [(30, 2, false), (31, 1, false), (31, 2, true)]
        {
            let hold = Hold {
                slot: Hotbar(slot),
                target: Some(BlockPos(IVec3::new(x, 4, 5))),
            };
            world.write_message(WorkStopped { hold, crowded });
            state.get_mut(world).unwrap().hold(None);
            let working = world.resource::<UseProgress>().press().is_some();
            assert_eq!(working, !crowded, "x={x}, slot={slot}");
        }
        let notice = world.resource::<crate::hud::Notice>().key();
        assert_eq!(notice, Some("station.crowded"));
    }

    /// Check the single outgoing action, including a miss, full hunger and shift-use.
    #[test]
    fn right_click_falls_back_to_the_offhand() {
        use Action::{Use, UseItem};
        use ClickEffect::*;
        use voxelith_core::HeldSlot::Offhand;
        let main = Hotbar(2);
        let mut session = crate::tests::Harness::click_scene();
        // Zero misses. Other x coordinates name the real targets and racks in click_scene.
        for (x, right, left, action, full, expected) in [
            (3, "", "torch", Use, false, Some(Instant(main))),
            (3, "planks", "bolete", UseItem, false, Some(Instant(main))),
            (10, "torch", "bolete", Use, false, Some(Open)),
            (
                10,
                "stone-axe",
                "torch",
                UseItem,
                false,
                Some(Place(Offhand)),
            ),
            // Keep the original shift-click case with an empty off-hand alongside dual wielding.
            (10, "planks", "", UseItem, false, Some(Place(main))),
            (10, "planks", "torch", UseItem, false, Some(Place(main))),
            (5, "", "stick", Use, false, Some(Instant(main))),
            (5, "stone-axe", "", Use, false, None),
            (5, "stick", "planks", Use, false, Some(Instant(main))),
            (4, "bow-drill", "torch", Use, false, Some(Ignite(main))),
            (4, "", "bow-drill", Use, false, Some(Ignite(Offhand))),
            (4, "stone-axe", "planks", Use, false, Some(Instant(Offhand))),
            (5, "stone-axe", "stick", Use, false, Some(Instant(Offhand))),
            (4, "", "bolete", Use, true, Some(Instant(Offhand))),
            (7, "stone-axe", "bolete", Use, false, Some(Eat(Offhand))),
            (6, "bow-drill", "torch", Use, false, Some(Place(Offhand))),
            (9, "", "granite", Use, false, Some(Place(Offhand))),
            (9, "torch", "granite", Use, false, Some(Place(main))),
            (9, "blueberry", "torch", Use, false, Some(Eat(main))),
            (9, "blueberry", "torch", Use, true, Some(Place(Offhand))),
            (9, "stone-axe", "bolete", Use, true, None),
            (0, "torch", "bolete", Use, false, Some(Eat(Offhand))),
            (0, "torch", "granite", Use, false, None),
            // Shift passes the blank like a chest.
            (11, "planks", "", UseItem, false, Some(Place(main))),
            (12, "blueberry", "", UseItem, false, Some(Eat(main))),
            (12, "", "bolete", UseItem, false, Some(Eat(Offhand))),
            (13, "clay", "", UseItem, false, Some(Place(main))),
            (14, "planks", "", UseItem, false, Some(Place(main))),
            (14, "", "bolete", UseItem, false, Some(Eat(Offhand))),
            (26, "planks", "", UseItem, false, Some(Place(main))),
            (26, "", "bolete", UseItem, false, Some(Eat(Offhand))),
            (26, "", "torch", Use, false, Some(Instant(main))),
            (9, "stone-axe", "stone", Use, false, Some(Place(Offhand))),
            (28, "stick", "stone-hoe", Use, false, Some(Instant(Offhand))),
            (0, "", "stone-spear", Use, false, Some(Throw(Offhand))),
            (0, "stone-spear", "bolete", Use, false, Some(Throw(main))),
            // Shift leaves the text of a sign alone.
            (30, "planks", "", UseItem, false, Some(Place(main))),
            (30, "", "", UseItem, false, None),
            (30, "", "bolete", UseItem, false, Some(Eat(Offhand))),
            (0, "", "", Use, false, None),
        ] {
            let effects = session.click_effects(x, [right, left], action, full);
            assert_eq!(
                effects,
                expected.as_slice(),
                "{x} {right}/{left} {action:?} full={full}"
            );
        }
    }

    /// Each step of a kiln takes its own material, and nothing else changes its meaning.
    #[test]
    fn right_click_builds_and_lights_kilns() {
        use Action::{Use, UseItem};
        use ClickEffect::*;
        use voxelith_core::HeldSlot::Offhand;
        let main = Hotbar(2);
        let mut session = crate::tests::Harness::click_scene();
        for (x, right, left, action, expected) in [
            // The pot at 15 lies in the open, so its material does nothing yet.
            (15, "8 dry-grass", "", Use, None),
            (15, "4 log-oak", "", Use, Some(Place(main))),
            (15, "torch", "", Use, Some(Place(main))),
            (17, "8 dry-grass", "", Use, Some(Instant(main))),
            (17, "64 dry-grass", "", UseItem, Some(Instant(main))),
            (17, "", "8 dry-grass", Use, Some(Instant(Offhand))),
            (17, "stone-axe", "8 dry-grass", Use, Some(Instant(Offhand))),
            // Too little ends the click, whatever the other hand could do.
            (17, "7 dry-grass", "torch", Use, None),
            (17, "7 dry-grass", "8 dry-grass", Use, None),
            // Later materials keep their usual meaning until it is their turn.
            (17, "8 stick", "", Use, None),
            (17, "4 log-oak", "", Use, Some(Place(main))),
            (19, "8 dry-grass", "", Use, None),
            (19, "8 stick", "", Use, Some(Instant(main))),
            (19, "7 stick", "planks", Use, None),
            (19, "torch", "", Use, Some(Place(main))),
            (20, "4 log-oak", "", Use, Some(Instant(main))),
            (20, "4 log-birch", "", UseItem, Some(Instant(main))),
            (20, "3 log-oak", "", Use, None),
            (20, "3 log-oak", "torch", Use, None),
            (20, "4 planks", "", Use, Some(Place(main))),
            (21, "torch", "", Use, Some(Instant(main))),
            (21, "4 log-oak", "torch", Use, Some(Place(main))),
            (21, "stone-axe", "torch", Use, Some(Instant(Offhand))),
            (21, "torch-out", "", Use, Some(Place(main))),
            (21, "bow-drill", "", Use, Some(Ignite(main))),
            (21, "", "bow-drill", Use, Some(Ignite(Offhand))),
            (21, "", "", Use, None),
            (22, "bow-drill", "", Use, None),
            (22, "torch", "", Use, Some(Place(main))),
            (22, "8 stick", "", Use, None),
            (22, "blueberry", "", Use, Some(Eat(main))),
            // A torch lights a pit with fuel and stands beside an empty one.
            (4, "torch", "", Use, Some(Instant(main))),
            (7, "stone-axe", "torch", Use, Some(Instant(Offhand))),
            (6, "torch", "", Use, Some(Place(main))),
        ] {
            let effects =
                session.click_effects(x, [right, left], action, false);
            assert_eq!(
                effects,
                expected.as_slice(),
                "{x} {right}/{left} {action:?}"
            );
        }
    }

    /// A pot takes one plant for it, and a second one ends up nowhere.
    #[test]
    fn right_click_plants_into_pots() {
        use Action::{Use, UseItem};
        use ClickEffect::*;
        use voxelith_core::HeldSlot::Offhand;
        let main = Hotbar(2);
        let mut session = crate::tests::Harness::click_scene();
        for (x, right, left, action, expected) in [
            (24, "flower-poppy", "", Use, Some(Instant(main))),
            (24, "fern", "", UseItem, Some(Instant(main))),
            (24, "", "flower-daisy", Use, Some(Instant(Offhand))),
            (24, "stone-axe", "fern", Use, Some(Instant(Offhand))),
            (24, "fern", "flower-daisy", Use, Some(Instant(main))),
            // Everything else keeps its usual meaning.
            (24, "planks", "fern", Use, Some(Place(main))),
            (24, "bolete", "", Use, Some(Eat(main))),
            (24, "", "", Use, None),
            (25, "flower-daisy", "", Use, None),
            (25, "", "fern", Use, None),
            (25, "fern", "planks", Use, None),
            (25, "planks", "fern", Use, Some(Place(main))),
            // Other blocks let a flower stand on them.
            (9, "fern", "", Use, Some(Place(main))),
        ] {
            let effects =
                session.click_effects(x, [right, left], action, false);
            assert_eq!(
                effects,
                expected.as_slice(),
                "{x} {right}/{left} {action:?}"
            );
        }
    }

    /// A scaffold grows at its top, whichever part the player clicks, or not at all.
    #[test]
    fn right_click_builds_scaffolds_higher() {
        let mut session = Harness::click_scene();
        let content = session.0.world().resource::<ClientContent>().0.clone();
        let at = |x, y| BlockPos(IVec3::new(x, y, 9));
        let id = |code: &str| content.blocks.id(&format!("base:{code}"));
        // The second column is under a roof, and the third one out of reach at the top.
        let parts = [(3, 4..=6), (6, 4..=6), (9, 4..=16)];
        for (x, heights) in parts {
            for y in heights {
                let part = id("scaffold").unwrap();
                let edit = Harness::edit(at(x, y), part);
                session.0.world_mut().write_message(edit);
            }
        }
        let roof = id("granite").unwrap();
        let roof = Harness::edit(at(6, 7), roof);
        session.0.world_mut().write_message(roof);
        session.0.update();
        let world = session.0.world_mut();
        world.resource_mut::<Messages<PlaceBlock>>().clear();
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        for (code, x, y, face, lands) in [
            ("scaffold", 3, 4, Face::South, Some(at(3, 7))),
            ("scaffold", 3, 6, Face::Up, Some(at(3, 7))),
            // The cell beside this click belongs to the column as well.
            ("scaffold", 2, 5, Face::East, Some(at(3, 7))),
            ("scaffold", 6, 4, Face::South, None),
            ("scaffold", 9, 4, Face::South, None),
            // Other blocks go beside the part as usual.
            ("granite", 3, 5, Face::West, Some(at(2, 5))),
        ] {
            let item = content.items.id(&format!("base:{code}")).unwrap();
            let stack = ItemStack::fresh(item, 3, &content);
            let (mut input, terrain) = state.get_mut(world).unwrap();
            input.player.mode = GameMode::Survival;
            input.player.inventory.hotbar[2] = stack;
            let hit = RayHit {
                pos: at(x, y),
                face,
            };
            let mut pose = Harness::pose();
            pose.position = at(x, 4).0.as_dvec3() + DVec3::Z * 3.;
            input.place(hit, Hotbar(2), &pose, &terrain);
            let left = input.player.inventory.hotbar[2].unwrap().count;
            let sent = world.resource_mut::<Messages<PlaceBlock>>();
            let sent: Vec<_> =
                sent.into_inner().drain().map(|sent| sent.pos).collect();
            assert_eq!(sent, Vec::from_iter(lands), "{code} at {x} {y}");
            assert_eq!(left, 3 - sent.len() as u16, "{code} at {x} {y}");
        }
    }

    /// Whoever puts a sign down writes on it at once, unless they hold Shift.
    #[test]
    fn a_new_sign_asks_for_its_text() {
        let mut session = Harness::click_scene();
        let content = session.0.world().resource::<ClientContent>().0.clone();
        let world = session.0.world_mut();
        world.resource_mut::<ClientInventory>().mode = GameMode::Survival;
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        for (code, action, x, face, opens) in [
            ("sign", Action::Use, 9, Face::Up, true),
            ("sign", Action::UseItem, 9, Face::Up, false),
            ("planks", Action::Use, 9, Face::Up, false),
            // The next cell has a sign already, which nobody clicked.
            ("sign", Action::Use, 29, Face::East, false),
        ] {
            let ground = BlockPos(IVec3::new(x, 4, 5));
            let above = BlockPos(ground.0 + IVec3::Y);
            let item = content.items.id(&format!("base:{code}")).unwrap();
            let (mut input, terrain) = state.get_mut(world).unwrap();
            let stack = ItemStack::fresh(item, 2, &content);
            input.player.inventory.selected = 2;
            input.player.inventory.hotbar[2] = stack;
            let hit = Some(RayHit { pos: ground, face });
            let mut pose = Harness::pose();
            pose.position = ground.0.as_dvec3() + DVec3::Z * 3.;
            input.target.update(hit, &terrain);
            let key = Some(MouseButton::Right.into());
            input.right_click(hit, &pose, &terrain, action, key);
            let opened = world.resource_mut::<Messages<OpenScreen>>();
            let opened: Vec<_> = opened.into_inner().drain().collect();
            let expected = opens.then_some(OpenScreen(above));
            assert_eq!(opened, Vec::from_iter(expected), "{code} {action:?}");
        }
    }

    /// Cover a pot and light it with real clicks, until both sides show the same fire.
    #[test]
    fn a_kiln_grows_on_a_real_server() {
        use crate::{ClientChunks, player::Motion};
        use bevy::{input::ButtonState, time::TimeUpdateStrategy};
        use std::time::Duration;
        use voxelith_core::{CellState, KilnStep};
        use voxelith_server::{ChunkMap, PlayerInventory};
        for (lighter, worn) in
            [("base:torch", None), ("base:bow-drill", Some(9))]
        {
            let dir = tempfile::tempdir().unwrap();
            let (mut app, mut server, pos) =
                Harness::action_scene(dir.path(), None);
            app.insert_resource(TimeUpdateStrategy::ManualDuration(
                Duration::from_millis(50),
            ));
            let content = app.world().resource::<ClientContent>().0.clone();
            let block = |code: &str| content.blocks.id(code).unwrap();
            let raw = block("base:flowerpot-raw");
            for side in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
                let wall = BlockPos(pos.0 + side);
                let granite = block("base:granite");
                assert!(ChunkMap::set_block(server.world_mut(), wall, granite));
            }
            assert!(ChunkMap::set_block(server.world_mut(), pos, raw));
            // The new world starts in the rain, which a roof far above keeps off.
            let roof = BlockPos(pos.0 + IVec3::Y * 9);
            let granite = block("base:granite");
            assert!(ChunkMap::set_block(server.world_mut(), roof, granite));
            let mut inventory = Inventory::default();
            for (slot, (code, count)) in [
                ("base:dry-grass", 8),
                ("base:stick", 8),
                ("base:log-willow", 5),
                (lighter, 1),
            ]
            .into_iter()
            .enumerate()
            {
                let item = content.items.id(code).unwrap();
                inventory.hotbar[slot] =
                    ItemStack::fresh(item, count, &content);
            }
            let mut players =
                server.world_mut().query::<&mut PlayerInventory>();
            let mut owner = players.single_mut(server.world_mut()).unwrap();
            owner.mode = GameMode::Survival;
            owner.inventory = inventory.clone();
            let mut local = app.world_mut().resource_mut::<ClientInventory>();
            local.mode = GameMode::Survival;
            local.inventory = inventory;

            // Hover over the pit, because nobody may stand where a stage goes.
            let pose = PlayerPose::builder()
                .position(pos.0.as_dvec3() + DVec3::new(0.5, 1., 0.5))
                .yaw(0.)
                .pitch(-std::f32::consts::FRAC_PI_2)
                .build();
            let step = |app: &mut App, server: &mut App| {
                app.world_mut().resource_mut::<Motion>().pose = pose;
                let world = server.world_mut();
                *world.query::<&mut PlayerPose>().single_mut(world).unwrap() =
                    pose;
                app.update();
                server.update();
            };
            let stages = ["grass", "sticks", "logs", "lit"];
            let keys = [
                KeyCode::Digit1,
                KeyCode::Digit2,
                KeyCode::Digit3,
                KeyCode::Digit4,
            ];
            for (stage, key) in stages.into_iter().zip(keys) {
                Harness::press_key(&mut app, key);
                step(&mut app, &mut server);
                Harness::release_key(&mut app, key);
                Input::right(&mut app, ButtonState::Pressed);
                // Only the drill needs the button for three seconds.
                for _ in 0..70 {
                    step(&mut app, &mut server);
                }
                Input::right(&mut app, ButtonState::Released);
                step(&mut app, &mut server);
                let cell = CellState {
                    block: block(&format!("base:kiln-{stage}")),
                    inner: Some(raw),
                };
                let chunks = server.world().resource::<ChunkMap>();
                assert_eq!(chunks.cell(pos), Some(cell), "{stage}");
                let chunks = app.world().resource::<ClientChunks>();
                let cells = chunks.snapshot(pos.chunk()).unwrap();
                assert_eq!(cells.cell(pos.local()), cell, "{stage}");
            }
            let mut left = Inventory::default();
            let logs = content.items.id("base:log-willow").unwrap();
            let tool = content.items.id(lighter).unwrap();
            left.selected = 3;
            left.hotbar[2] = ItemStack::fresh(logs, 1, &content);
            left.hotbar[3] = ItemStack::fresh(tool, 1, &content);
            if let Some(worn) = worn {
                left.hotbar[3].as_mut().unwrap().durability = Some(worn);
            }
            for inventory in [
                &players.single(server.world()).unwrap().inventory,
                &app.world().resource::<ClientInventory>().inventory,
            ] {
                assert_eq!(*inventory, left);
            }
            // The burning kiln now tells how long it takes.
            let aim = *app.world().resource::<Aim>();
            let step = KilnStep::Wait;
            assert!(matches!(aim, Aim::Kiln { step: at, .. } if at == step));
            let world = app.world_mut();
            let mut fires = world.query::<&FirePit>();
            let fire = fires.single(world).unwrap();
            assert!((479..=480).contains(&fire.fuel_minutes));
            assert_eq!(fire.top, None);
        }
    }

    /// The key puts the basket down in one press, and only where it can stand.
    #[test]
    fn baskets_go_down_with_their_own_key() {
        use voxelith_server::{ChunkMap, PlayerInventory};
        let dir = tempfile::tempdir().unwrap();
        let (mut app, mut server, pos) =
            Harness::action_scene(dir.path(), None);
        let content = app.world().resource::<ClientContent>().0.clone();
        let stack = |code: &str| {
            let item = content.items.id(code).unwrap();
            ItemStack::fresh(item, 1, &content)
        };
        let mut packed =
            Inventory::builder().basket(stack("base:basket")).build();
        packed.hotbar[0] = stack("base:planks");
        packed.bag[3] = stack("base:stone");
        let mut players = server.world_mut().query::<&mut PlayerInventory>();
        let mut owner = players.single_mut(server.world_mut()).unwrap();
        owner.mode = GameMode::Survival;
        owner.inventory = packed.clone();
        let mut local = app.world_mut().resource_mut::<ClientInventory>();
        local.mode = GameMode::Survival;
        local.inventory = packed;
        Harness::press_key(&mut app, KeyCode::KeyB);
        app.update();
        // The contents leave with the key, and the hand keeps what it holds.
        let mut left = Inventory::default();
        left.hotbar[0] = stack("base:planks");
        let local = app.world().resource::<ClientInventory>();
        assert_eq!(local.inventory, left);
        for _ in 0..3 {
            server.update();
            app.update();
        }
        let owner = players.single(server.world()).unwrap();
        assert_eq!(owner.inventory, left);
        assert_eq!(app.world().resource::<ClientInventory>().inventory, left);
        let chunks = server.world().resource::<ChunkMap>();
        let basket = content.blocks.id("base:basket").unwrap();
        assert_eq!(chunks.cell(pos), Some(basket.into()));
        let chest = chunks.0[&pos.chunk()].chests[&pos.local()];
        assert_eq!(chest.0[3], stack("base:stone"));
        // Without a basket the key does nothing.
        Harness::release_key(&mut app, KeyCode::KeyB);
        app.update();
        app.world_mut()
            .resource_mut::<Messages<PlaceBlock>>()
            .clear();
        Harness::press_key(&mut app, KeyCode::KeyB);
        app.update();
        assert!(app.world().resource::<Messages<PlaceBlock>>().is_empty());
    }

    impl crate::tests::Harness {
        /// Check both tick boundaries with a real click in one frame and X in the next.
        fn swap_after_click(pit: bool) {
            use crate::ClientChunks;
            use bevy::input::ButtonState;
            use voxelith_server::{ChunkMap, PlayerInventory};
            for separate in [true, false] {
                let dir = tempfile::tempdir().unwrap();
                let (mut app, mut server, pos) =
                    Self::action_scene(dir.path(), pit.then_some(0.));
                let content = &app.world().resource::<ClientContent>().0;
                let [main, other] = if pit {
                    ["base:log-oak", "base:bolete"]
                } else {
                    ["base:planks", "base:granite"]
                }
                .map(|code| {
                    ItemStack::fresh(
                        content.items.id(code).unwrap(),
                        2,
                        content,
                    )
                    .unwrap()
                });
                let block = if pit {
                    content.blocks.id("base:fire-pit").unwrap()
                } else if separate {
                    content.blocks.id("base:planks").unwrap()
                } else {
                    BlockId::AIR
                };
                let mut inventory =
                    Inventory::builder().offhand(Some(other)).build();
                inventory.hotbar[0] = Some(main);
                let mut players =
                    server.world_mut().query::<&mut PlayerInventory>();
                let mut owner = players.single_mut(server.world_mut()).unwrap();
                owner.inventory = inventory.clone();
                owner.mode = GameMode::Survival;
                let mut local =
                    app.world_mut().resource_mut::<ClientInventory>();
                local.inventory = inventory;
                local.mode = GameMode::Survival;

                Input::right(&mut app, ButtonState::Pressed);
                app.update();
                // Only placement predicts spending a unit before the server replies.
                assert_eq!(
                    app.world().resource::<ClientInventory>().inventory.hotbar
                        [0]
                    .unwrap()
                    .count,
                    if pit { 2 } else { 1 }
                );
                if separate {
                    server.update();
                }
                Input::right(&mut app, ButtonState::Released);
                Self::press_key(&mut app, KeyCode::KeyX);
                app.update();
                server.update();
                app.update();

                let chunks = server.world().resource::<ChunkMap>();
                assert_eq!(chunks.block(pos), Some(block));
                assert_eq!(
                    app.world()
                        .resource::<ClientChunks>()
                        .snapshot(pos.chunk())
                        .unwrap()
                        .get(pos.local()),
                    block
                );
                if pit {
                    assert_eq!(
                        chunks.0[&pos.chunk()].fires[&pos.local()],
                        FireState::Pit {
                            ash: 0.,
                            fuel_hours: if separate { 3. } else { 0. },
                            top: None,
                        }
                    );
                    let world = app.world_mut();
                    let replica = world
                        .query::<&FirePit>()
                        .iter(world)
                        .find(|p| p.pos == pos)
                        .unwrap();
                    assert_eq!(
                        (replica.fuel_minutes, replica.top),
                        (if separate { 180 } else { 0 }, None)
                    );
                }
                let mut expected = main;
                expected.count = if separate { 1 } else { 2 };
                for actual in [
                    &players.single(server.world()).unwrap().inventory,
                    &app.world().resource::<ClientInventory>().inventory,
                ] {
                    assert_eq!(actual.hotbar[0], Some(other));
                    assert_eq!(actual.offhand, Some(expected));
                }
            }
        }
    }

    /// Swapping granite into the clicked slot cannot replace a pending plank placement.
    #[test]
    fn placement_before_swap_respects_the_clicked_item() {
        crate::tests::Harness::swap_after_click(false);
    }

    /// Swapping food into the clicked slot cannot turn a fuel click into a rack transfer.
    #[test]
    fn fuel_before_swap_respects_the_clicked_item() {
        crate::tests::Harness::swap_after_click(true);
    }

    /// Send real clicks to a local server and compare both hands before and after its reply.
    #[test]
    fn offhand_prediction_matches_the_server() {
        use crate::{ClientChunks, tests::Harness};
        use voxelith_core::{Face, HeldSlot::Offhand};
        use voxelith_server::{ChunkMap, PlayerInventory, WorldSave};
        let dir = tempfile::tempdir().unwrap();
        let (mut app, mut server, pos) = Harness::placement_scene(dir.path());
        let position = server.world().resource::<WorldSave>().spawn();
        let support = BlockPos(pos.0 - IVec3::Y);
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(
                app.world_mut(),
            );
        let mut players = server.world_mut().query::<&mut PlayerInventory>();
        let content = &app.world().resource::<ClientContent>().0;
        let stack = |code| {
            ItemStack::fresh(content.items.id(code).unwrap(), 2, content)
        };
        let torch = stack("base:torch");
        let granite = stack("base:granite");
        let solid = content.blocks.id("base:granite").unwrap();
        let lit = content.blocks.id("base:torch").unwrap();
        let mut pose = Harness::pose();
        pose.position = position;
        let hit = Some(RayHit {
            pos: support,
            face: Face::Up,
        });
        // Test rejection against solid granite before lighting the final torch. Replacing
        // a live torch through the fixture would bypass the server's active fire index.
        for (mode, hand, occupied) in [
            (GameMode::Survival, Offhand, false),
            (GameMode::Survival, Offhand, true),
            (GameMode::Creative, Offhand, false),
            (GameMode::Survival, Hotbar(2), true),
            (GameMode::Survival, Hotbar(2), false),
        ] {
            let mut inventory =
                Inventory::builder().selected(2).offhand(granite).build();
            inventory.hotbar[2] = if hand == Offhand { None } else { torch };
            let mut owner = players.single_mut(server.world_mut()).unwrap();
            owner.inventory = inventory.clone();
            owner.mode = mode;
            let mut chunks = server.world_mut().resource_mut::<ChunkMap>();
            let old = if occupied { solid } else { BlockId::AIR };
            for (cell, block) in [(support, solid), (pos, old)] {
                chunks
                    .0
                    .get_mut(&cell.chunk())
                    .unwrap()
                    .set_environment(cell.local(), block);
            }
            // Use the same solid hit on both peers, even if the spawn contains snow.
            let world = app.world_mut();
            let mut chunks = world.resource_mut::<ClientChunks>();
            let cells = chunks.0.get_mut(&support.chunk()).unwrap();
            cells.set(support.local(), solid.into());
            // Replicon retains earlier sends. Observe this press without draining the transport.
            let mut sent = world
                .resource::<Messages<PlaceBlock>>()
                .get_cursor_current();
            let (mut input, terrain) = state.get_mut(world).unwrap();
            input.player.mode = mode;
            input.player.inventory = inventory.clone();
            input.target.update(hit, &terrain);
            input.right_click(
                hit,
                &pose,
                &terrain,
                Action::Use,
                Some(MouseButton::Right.into()),
            );
            let mut predicted = inventory.clone();
            if mode == GameMode::Survival {
                predicted.take_held(hand).unwrap();
            }
            assert_eq!(input.player.inventory, predicted);
            assert_eq!(
                sent.read(world.resource::<Messages<PlaceBlock>>())
                    .copied()
                    .collect::<Vec<_>>(),
                [PlaceBlock {
                    pos,
                    slot: hand,
                    expected_item: inventory.held(hand).map(|s| s.item)
                }]
            );
            // Select another slot after prediction, but before the server processes the edit.
            Harness::press_key(&mut app, KeyCode::Digit1);
            Harness::release_key(&mut app, KeyCode::Digit1);
            app.update();
            server.update();
            app.update();
            let mut expected = if occupied { inventory } else { predicted };
            expected.selected = 0;
            assert_eq!(
                players.single(server.world()).unwrap().inventory,
                expected
            );
            assert_eq!(
                app.world().resource::<ClientInventory>().inventory,
                expected
            );
            let actual = server.world().resource::<ChunkMap>().0[&pos.chunk()]
                .get(pos.local());
            assert_eq!(
                actual,
                if hand == Offhand || occupied {
                    solid
                } else {
                    lit
                }
            );
        }
    }

    /// Route a single press once, then cancel food on slot changes and releases.
    #[test]
    fn right_click_priority() {
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        let (mut input, terrain) = state.get_mut(world).unwrap();
        let pos = BlockPos(IVec3::new(3, 4, 5));
        let pose = PlayerPose::builder()
            .position(pos.0.as_dvec3() + DVec3::Z * 3.)
            .yaw(0.)
            .pitch(0.)
            .build();
        let bush = RayHit {
            pos,
            face: Face::Up,
        };
        let other = RayHit {
            pos: BlockPos(pos.0 + 6 * IVec3::X),
            face: Face::Up,
        };
        for (index, code) in ["base:planks", "base:blueberry", "base:blueberry"]
            .into_iter()
            .enumerate()
        {
            let item = input.target.content.0.items.id(code).unwrap();
            input.player.inventory.hotbar[index] =
                Some(ItemStack::builder().item(item).count(2).build());
        }
        let planks = input.target.content.0.items.id("base:planks");
        let berries = input.target.content.0.items.id("base:blueberry");
        input.target.update(Some(bush), &terrain);
        input.right_click(Some(bush), &pose, &terrain, Action::Use, None);
        input.target.update(Some(other), &terrain);
        input.right_click(Some(other), &pose, &terrain, Action::Use, None);
        input.player.inventory.selected = 1;
        input.target.update(Some(bush), &terrain);
        input.right_click(
            Some(bush),
            &pose,
            &terrain,
            Action::Use,
            Some(MouseButton::Right.into()),
        );
        input.target.update(Some(other), &terrain);
        input.right_click(Some(other), &pose, &terrain, Action::Use, None);
        assert_eq!(*input.pressed.active.progress, UseProgress::Idle);
        input.target.update(Some(other), &terrain);
        input.right_click(
            Some(other),
            &pose,
            &terrain,
            Action::Use,
            Some(MouseButton::Right.into()),
        );
        input.player.inventory.selected = 2;
        input.hold(None);
        input.target.update(None, &terrain);
        input.right_click(
            None,
            &pose,
            &terrain,
            Action::Use,
            Some(MouseButton::Right.into()),
        );
        input.hold(Some(HoldUse::Release));
        assert_eq!(
            world
                .resource_mut::<Messages<Interact>>()
                .drain()
                .collect::<Vec<_>>(),
            [
                Interact {
                    pos,
                    slot: Hotbar(0),
                    expected_item: planks,
                },
                Interact {
                    pos,
                    slot: Hotbar(1),
                    expected_item: berries,
                }
            ]
        );
        assert_eq!(
            world
                .resource_mut::<Messages<PlaceBlock>>()
                .drain()
                .collect::<Vec<_>>(),
            [PlaceBlock {
                pos: BlockPos(other.pos.0 + IVec3::Y),
                slot: Hotbar(0),
                expected_item: planks,
            }]
        );
        assert_eq!(
            world
                .resource_mut::<Messages<HoldUse>>()
                .drain()
                .collect::<Vec<_>>(),
            [
                HoldUse::Start(Hold {
                    slot: Hotbar(1),
                    target: None
                }),
                HoldUse::Cancel,
                HoldUse::Start(Hold {
                    slot: Hotbar(2),
                    target: None
                }),
                HoldUse::Release
            ]
        );
    }

    /// Tie the request to the slot charged even if the player immediately switches away.
    #[test]
    fn placement_uses_predicted_slot() {
        use bevy::ecs::system::RunSystemOnce;
        use voxelith_core::{ChunkPos, Face};
        let mut session = Harness::new();
        session.block(ChunkPos(IVec3::ZERO), BlockId(1));
        session.0.update();
        let world = session.0.world_mut();
        world.init_resource::<Aim>();
        world.init_resource::<MiningProgress>();
        world.init_resource::<UseProgress>();
        let pos = BlockPos(IVec3::new(3, 4, 5));
        world
            .run_system_once(
                move |mut input: Interaction<'_, '_>,
                      terrain: TerrainQuery<'_>| {
                    let stack = Some(
                        ItemStack::builder().item(ItemId(1)).count(1).build(),
                    );
                    input.player.inventory.hotbar[0] = stack;
                    input.player.inventory.hotbar[4] = stack;
                    input.player.inventory.selected = 4;
                    let pose = PlayerPose::builder()
                        .position(pos.0.as_dvec3() + DVec3::Z * 3.)
                        .yaw(0.)
                        .pitch(0.)
                        .build();
                    let hit = RayHit {
                        pos,
                        face: Face::Up,
                    };
                    input.right_click(
                        Some(hit),
                        &pose,
                        &terrain,
                        Action::Use,
                        Some(MouseButton::Right.into()),
                    );
                    input.player.inventory.selected = 0;
                    assert_eq!(input.player.inventory.hotbar[0], stack);
                    assert_eq!(input.player.inventory.hotbar[4], None);
                },
            )
            .unwrap();
        let requests: Vec<_> = world
            .resource_mut::<Messages<PlaceBlock>>()
            .drain()
            .collect();
        assert_eq!(
            requests,
            [PlaceBlock {
                pos: BlockPos(pos.0 + IVec3::Y),
                slot: Hotbar(4),
                expected_item: Some(ItemId(1)),
            }]
        );
    }

    /// What the clicks of one gesture on a field have asked the server for.
    #[derive(Debug, PartialEq)]
    enum FieldEffect {
        Use(IVec3),
        Put(IVec3),
        /// A line goes out, or comes back.
        Line(LineRequest),
    }

    impl Harness {
        const FIELD: IVec3 = IVec3::new(4, 4, 5);

        /// Lay out farmland in a row, some of it with crops, and a pond at the end.
        fn field_scene(item: &str) -> Self {
            use voxelith_core::{CellState, ChunkPos, LocalIndex};
            use voxelith_protocol::{BlockBatch, TerrainEvent};
            let mut session = Self::bundled(None);
            let chunk = ChunkPos(IVec3::ZERO);
            session.block(chunk, BlockId::AIR);
            Self::capture(&mut session.0);
            let world = session.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let id = |code| content.blocks.id(&format!("base:{code}")).unwrap();
            let changes = [
                ((4, 4, 5), "farmland-low"),
                ((5, 4, 5), "farmland-low"),
                ((6, 4, 5), "farmland-low"),
                ((6, 5, 5), "crop-carrot-3"),
                ((7, 4, 5), "farmland-low"),
                ((7, 5, 5), "crop-carrot-6"),
                ((8, 4, 5), "granite"),
                ((8, 5, 5), "wild-carrot"),
                ((9, 4, 5), "granite"),
                ((9, 5, 5), "wild-carrot-young"),
                ((10, 3, 5), "granite"),
                ((10, 4, 5), "water-fresh"),
                ((11, 4, 5), "farmland-low"),
                ((12, 3, 5), "granite"),
                ((12, 4, 5), "water-salt"),
                ((13, 4, 5), "farmland-low"),
                ((13, 5, 5), "crop-dead"),
            ];
            let changes = changes.map(|((x, y, z), code)| {
                (LocalIndex::new(x, y, z), CellState::from(id(code)))
            });
            let changes = changes.to_vec();
            let item = content.items.id(&format!("base:{item}")).unwrap();
            // A pot does not stack.
            let count = content.items.def(item).unwrap().max_stack.min(8);
            let stack = ItemStack::fresh(item, count, content);
            world.resource_mut::<ClientInventory>().inventory.hotbar[0] = stack;
            let batch = BlockBatch { chunk, changes };
            world.write_message(TerrainEvent::Batch(batch));
            session.0.update();
            session
                .0
                .init_resource::<Aim>()
                .init_resource::<MiningProgress>()
                .init_resource::<UseProgress>();
            session
        }

        /// Do the same as [`Self::frame_above`] close over the cell.
        fn field_frame(
            &mut self,
            button: Option<bool>,
            target: IVec3,
        ) -> Vec<FieldEffect> {
            // Straight above the middle of the cell.
            let eye = target.as_dvec3() + DVec3::new(0.5, 1.5, 0.5);
            self.frame_above(button, eye)
        }

        /// Look straight down from some place, see [`Self::field_look`].
        fn frame_above(
            &mut self,
            button: Option<bool>,
            place: DVec3,
        ) -> Vec<FieldEffect> {
            let down = -std::f32::consts::FRAC_PI_2;
            let pose = PlayerPose::builder().position(place);
            self.field_look(button, pose.yaw(0.).pitch(down).build())
        }

        /// Change the right button, look along this pose, and collect the requests.
        fn field_look(
            &mut self,
            button: Option<bool>,
            pose: PlayerPose,
        ) -> Vec<FieldEffect> {
            use crate::player::Motion;
            use bevy::{
                input::{ButtonState, mouse::MouseButtonInput},
                window::WindowEvent,
            };
            let world = self.0.world_mut();
            if let Some(down) = button {
                world.write_message(WindowEvent::from(MouseButtonInput {
                    button: MouseButton::Right,
                    state: if down {
                        ButtonState::Pressed
                    } else {
                        ButtonState::Released
                    },
                    window: Entity::PLACEHOLDER,
                }));
            }
            self.0.update();
            let world = self.0.world_mut();
            world.resource_mut::<Motion>().pose = pose;
            world
                .run_system_cached(super::super::Pointer::interact)
                .unwrap();
            let mut effects = Vec::new();
            for request in world.resource_mut::<Messages<Interact>>().drain() {
                assert_eq!(request.slot, Hotbar(0));
                effects.push(FieldEffect::Use(request.pos.0));
            }
            for request in world.resource_mut::<Messages<PlaceBlock>>().drain()
            {
                assert_eq!(request.slot, Hotbar(0));
                effects.push(FieldEffect::Put(request.pos.0));
            }
            for request in world.resource_mut::<Messages<LineRequest>>().drain()
            {
                effects.push(FieldEffect::Line(request));
            }
            effects
        }
    }

    /// Harvesting needs nothing in the hand. Pots know water and fields from everything else.
    #[test]
    fn clicks_on_fields_find_their_target() {
        use FieldEffect::{Put, Use};
        let at = |x, y| IVec3::new(x, y, 5);
        for (item, target, expected) in [
            ("stick", at(6, 5), None),
            ("stick", at(7, 5), Some(Use(at(7, 5)))),
            ("stick", at(8, 5), Some(Use(at(8, 5)))),
            ("stick", at(9, 5), None),
            ("stick", at(10, 4), None),
            ("cooking-pot", at(10, 4), Some(Use(at(10, 4)))),
            // Salt water is good for salt.
            ("cooking-pot", at(12, 4), Some(Use(at(12, 4)))),
            // It is low enough to stand on the field below the player.
            ("cooking-pot", at(4, 4), Some(Put(at(4, 5)))),
            ("cooking-pot-water", at(10, 4), Some(Put(at(10, 4)))),
            ("cooking-pot-water", at(4, 4), Some(Use(at(4, 4)))),
            ("cooking-pot-water", at(6, 5), Some(Use(at(6, 5)))),
            // A wild plant is no field, so the pot takes its place as on any grass.
            ("cooking-pot-water", at(9, 5), Some(Put(at(9, 5)))),
            // Neither is what the crop has left behind. The pot takes its place, too.
            ("cooking-pot-water", at(13, 5), Some(Put(at(13, 5)))),
            // The hammer still takes farmland for ground.
            ("stone-hammer", at(4, 4), Some(Use(at(4, 4)))),
            ("stone-hammer", at(6, 5), None),
            // Fertilizer goes onto the field, also past the crop, but nowhere else.
            ("compost", at(4, 4), Some(Use(at(4, 4)))),
            ("compost", at(6, 5), Some(Use(at(6, 5)))),
            ("ash", at(4, 4), Some(Use(at(4, 4)))),
            ("compost", at(9, 5), None),
        ] {
            let mut session = Harness::field_scene(item);
            let found = session.field_frame(Some(true), target);
            assert_eq!(found, Vec::from_iter(expected), "{item} at {target}");
        }
    }

    /// One press sows every empty field that it passes, each of them once.
    #[test]
    fn a_held_button_sows_a_row() {
        use FieldEffect::Put;
        let mut session = Harness::field_scene("carrot-seeds");
        let field = |x: i32| Harness::FIELD + IVec3::X * x;
        for (button, target, expected) in [
            (None, field(0), None),
            (Some(true), field(0), Some(field(0))),
            // The answer has not come yet, and this seed is on its way.
            (None, field(0), None),
            (None, field(1), Some(field(1))),
            (None, field(1), None),
            // Another crop, stone and water are no place for a seed.
            (None, field(2) + IVec3::Y, None),
            (None, field(4) + IVec3::Y, None),
            (None, field(6), None),
            (None, field(7), Some(field(7))),
            (Some(false), field(0), None),
            (None, field(1), None),
        ] {
            let found = session.field_frame(button, target);
            let expected = expected.map(|soil| Put(soil + IVec3::Y));
            assert_eq!(found, Vec::from_iter(expected), "{target}");
        }
        let world = session.0.world();
        let left = world.resource::<ClientInventory>().inventory.hotbar[0];
        assert_eq!(left.unwrap().count, 5);
        // Another block in the hand must not go on where the seeds stopped.
        let mut session = Harness::field_scene("carrot-seeds");
        session.field_frame(Some(true), field(0));
        let world = session.0.world_mut();
        let content = &world.resource::<ClientContent>().0;
        let stone = content.items.id("base:granite").unwrap();
        let stone = ItemStack::fresh(stone, 8, content);
        world.resource_mut::<ClientInventory>().inventory.hotbar[0] = stone;
        assert_eq!(session.field_frame(None, field(1)), []);
        // Another slot ends it as well, even one with the same seeds or none, and coming
        // back needs a new click.
        for same in [true, false] {
            let mut session = Harness::field_scene("carrot-seeds");
            session.field_frame(Some(true), field(0));
            {
                let world = session.0.world_mut();
                let mut player = world.resource_mut::<ClientInventory>();
                let inventory = &mut player.inventory;
                if same {
                    inventory.hotbar[1] = inventory.hotbar[0];
                }
                inventory.selected = 1;
            }
            assert_eq!(session.field_frame(None, field(1)), []);
            let world = session.0.world_mut();
            world.resource_mut::<ClientInventory>().inventory.selected = 0;
            assert_eq!(session.field_frame(None, field(1)), []);
        }
    }

    /// A bow needs an arrow, a knife a carcass, and arms with an animal only put it down.
    #[test]
    fn hunters_use_their_hands() {
        use crate::{animals::Arms, hud::Notice, inventory::Actions};
        use bevy::ecs::system::SystemState;
        use voxelith_core::Sex;
        use voxelith_protocol::{
            AnimalAct, AnimalLook, AnimalPose, Carrying, HoldUse,
            InventoryRequest, SetDown,
        };
        let look = AnimalLook {
            species: "base:rabbit".into(),
            sex: Sex::Male,
            grown: true,
        };
        // The dead rabbit lies on the granite, and grass grows nowhere around.
        let ground = IVec3::new(4, 4, 5);
        for (item, arrows, act, starts, notice) in [
            ("simple-bow", 0, AnimalAct::Idle, false, true),
            ("simple-bow", 1, AnimalAct::Idle, true, false),
            ("stone-knife", 0, AnimalAct::Dead, true, false),
            ("stone-knife", 0, AnimalAct::Idle, false, false),
            ("planks", 0, AnimalAct::Dead, false, false),
        ] {
            let mut session = crate::tests::Harness::field_scene(item);
            let world = session.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let arrow = content.items.id("base:arrow").unwrap();
            let arrow = ItemStack::fresh(arrow, 1, content);
            if arrows > 0 {
                let mut player = world.resource_mut::<ClientInventory>();
                player.inventory.backpack[0] = arrow;
            }
            let position = ground.as_dvec3() + DVec3::new(0.5, 1., 0.5);
            let pose = AnimalPose { position, yaw: 0. };
            world.spawn((look.clone(), pose, act));
            session.field_frame(Some(true), ground + IVec3::Y);
            let world = session.0.world_mut();
            let sent: Vec<_> =
                world.resource_mut::<Messages<HoldUse>>().drain().collect();
            let started = sent.iter().any(|it| matches!(it, HoldUse::Start(_)));
            assert_eq!(started, starts, "{item} at {act:?}");
            let told = world.resource::<Notice>().key().is_some();
            assert_eq!(told, notice, "{item} at {act:?}");
        }
        let mut session = crate::tests::Harness::field_scene("simple-bow");
        session
            .0
            .insert_resource(Arms(Some(Carrying { look, seconds: 9 })));
        assert_eq!(session.field_frame(Some(true), ground), []);
        assert_eq!(session.field_frame(None, ground), []);
        let world = session.0.world_mut();
        // Holding the button asks only once.
        assert_eq!(
            world.resource_mut::<Messages<SetDown>>().drain().count(),
            1
        );
        assert_eq!(
            world.resource_mut::<Messages<HoldUse>>().drain().count(),
            0
        );
        // The pack stays shut for both arms, but another slot may be chosen.
        let mut state = SystemState::<Actions<'_>>::new(world);
        let mut actions = state.get_mut(world).unwrap();
        actions.send(InventoryAction::Drop { all: true });
        actions.send(InventoryAction::Select(3));
        let player = world.resource::<ClientInventory>();
        assert!(player.inventory.hotbar[0].is_some());
        assert_eq!(player.inventory.selected, 3);
        let mut sent = world.resource_mut::<Messages<InventoryRequest>>();
        assert_eq!(sent.drain().count(), 1);
    }

    /// An animal under the crosshair hides all blocks and water behind it from both hands,
    /// also where no arm reaches the animal. Food, bows and spears need none of them.
    #[test]
    fn an_animal_hides_what_is_behind_it() {
        use voxelith_core::{CellState, ChunkPos, LocalIndex, Sex};
        use voxelith_protocol::{
            AnimalAct, AnimalLook, AnimalPose, BlockBatch, TerrainEvent,
        };
        let field = Harness::FIELD;
        // The block under the crosshair, the hand, and whether that needs the block.
        for (block, target, item, needs_block) in [
            ("chest", field, "planks", true),
            ("chest", field, "", true),
            ("door-east", field, "planks", true),
            ("door-east", field, "", true),
            ("hay-bed-head", field, "", true),
            ("trough", field, "dry-grass", true),
            ("granite", field, "planks", true),
            ("fire-pit", field, "log-willow", true),
            ("", IVec3::new(7, 5, 5), "", true),
            ("", IVec3::new(4, 4, 5), "carrot-seeds", true),
            ("", IVec3::new(4, 4, 5), "compost", true),
            ("", IVec3::new(4, 4, 5), "cooking-pot-water", true),
            ("", IVec3::new(10, 4, 5), "cooking-pot", true),
            ("", IVec3::new(10, 4, 5), "fishing-rod", true),
            ("granite", field, "blueberry", false),
            ("granite", field, "simple-bow", false),
            ("granite", field, "stone-spear", false),
        ] {
            // Without an animal, and with one within and beyond the reach of an arm.
            for (height, animal) in [(1.5, false), (1.5, true), (4., true)] {
                let hand = if item.is_empty() { "stick" } else { item };
                let mut session = Harness::field_scene(hand);
                let world = session.0.world_mut();
                let content = world.resource::<ClientContent>().0.clone();
                // A door fills only one side of its cell.
                let mut spot = target.as_dvec3() + DVec3::new(0.5, 0., 0.5);
                if !block.is_empty() {
                    let code = format!("base:{block}");
                    let block = content.blocks.id(&code).unwrap();
                    let shape = &content.blocks.def(block).unwrap().shape;
                    let part = shape.collision_boxes().next().unwrap();
                    let part = part.to_aabb(BlockPos(target));
                    spot = ((part.min + part.max) / 2.).with_y(spot.y);
                    let at = LocalIndex::new(4, 4, 5);
                    let chunk = ChunkPos(IVec3::ZERO);
                    let changes = vec![(at, CellState::from(block))];
                    let batch = BlockBatch { chunk, changes };
                    world.write_message(TerrainEvent::Batch(batch));
                }
                let mut player = world.resource_mut::<ClientInventory>();
                if item.is_empty() {
                    player.inventory.hotbar[0] = None;
                }
                let arrow = content.items.id("base:arrow").unwrap();
                let arrow = ItemStack::fresh(arrow, 1, &content);
                player.inventory.backpack[0] = arrow;
                if animal {
                    let look = AnimalLook {
                        species: "base:chicken".into(),
                        sex: Sex::Female,
                        grown: true,
                    };
                    let position = spot + DVec3::Y;
                    let pose = AnimalPose { position, yaw: 0. };
                    world.spawn((look, pose, AnimalAct::Idle));
                }
                let eye = spot + DVec3::Y * height;
                let asked = session.frame_above(Some(true), eye).len();
                let world = session.0.world_mut();
                let opened = world
                    .resource_mut::<Messages<InventoryRequest>>()
                    .drain()
                    .count();
                let started = world
                    .resource_mut::<Messages<HoldUse>>()
                    .drain()
                    .filter(|it| matches!(it, HoldUse::Start(_)))
                    .count();
                let case = format!("{item} at {block} {target}, {height} up");
                let aim = *world.resource::<Aim>();
                assert_eq!(
                    matches!(aim, Aim::Animal { .. }),
                    animal,
                    "{case}: {:?}",
                    aim.sighted()
                );
                assert_eq!(aim.sighted().is_some(), animal && height < 2.);
                assert_eq!(
                    asked + opened + started > 0,
                    !animal || !needs_block,
                    "{case}, animal: {animal}"
                );
            }
        }
    }

    /// A rod throws its line only at water. Once that is out, every click pulls it in, whatever
    /// is under the crosshair, and only the rod does either.
    #[test]
    fn a_rod_casts_and_reels_by_clicks() {
        use voxelith_core::Plenty;
        use voxelith_protocol::{Angler, Hook, PlayerName};
        let water = IVec3::new(10, 4, 5);
        let ripe = IVec3::new(7, 5, 5);
        let mut session = Harness::field_scene("fishing-rod");
        let world = session.0.world_mut();
        let content = &world.resource::<ClientContent>().0;
        let dough = content.items.id("base:dough").unwrap();
        let stack = ItemStack::fresh(dough, 2, content);
        let mut player = world.resource_mut::<ClientInventory>();
        player.inventory.offhand = stack;
        let held = player.inventory.hotbar[0];
        let click = |session: &mut Harness, at: IVec3| {
            let sent = session.field_frame(Some(true), at);
            assert_eq!(session.field_frame(None, at), [], "one per click");
            session.field_frame(Some(false), at);
            sent
        };
        let sent = click(&mut session, water);
        let cast = LineRequest::Cast {
            yaw: 0.,
            pitch: -std::f32::consts::FRAC_PI_2,
            slot: Hotbar(0),
            rod: held.unwrap(),
            bait: Some(dough),
        };
        assert_eq!(sent, [FieldEffect::Line(cast)]);
        let world = session.0.world_mut();
        world.resource_mut::<ClientInventory>().inventory.offhand = None;
        assert_eq!(click(&mut session, Harness::FIELD), []);
        let line = Angler::builder()
            .float(water.as_dvec3())
            .plenty(Plenty::Many)
            .hook(Hook::Bare)
            .build();
        let own = PlayerName("Player".into());
        let own = session.0.world_mut().spawn((own, line)).id();
        for at in [water, Harness::FIELD, ripe] {
            let reel = FieldEffect::Line(LineRequest::Reel);
            assert_eq!(click(&mut session, at), [reel], "{at}");
        }
        // Something else in the hand has nothing to do with the line.
        let world = session.0.world_mut();
        let mut player = world.resource_mut::<ClientInventory>();
        let rod = player.inventory.hotbar[0].take();
        assert_eq!(click(&mut session, ripe), [FieldEffect::Use(ripe)]);
        // Neither has a rod in the other hand.
        let world = session.0.world_mut();
        world.despawn(own);
        let mut player = world.resource_mut::<ClientInventory>();
        player.inventory.offhand = rod;
        assert_eq!(click(&mut session, water), []);
    }

    /// Whoever misses the water with a rod does not eat the raw meat on the way to the hook.
    #[test]
    fn nobody_eats_the_bait_beside_a_rod() {
        for (main, eats) in [("fishing-rod", false), ("stick", true)] {
            let mut session = Harness::field_scene(main);
            let world = session.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let meat = content.items.id("base:raw-meat").unwrap();
            let meat = ItemStack::fresh(meat, 2, content);
            let mut player = world.resource_mut::<ClientInventory>();
            player.inventory.offhand = meat;
            player.mode = GameMode::Survival;
            session.field_frame(Some(true), Harness::FIELD);
            let world = session.0.world_mut();
            let mut sent = world.resource_mut::<Messages<HoldUse>>();
            let bites = sent
                .drain()
                .filter(|it| matches!(it, HoldUse::Start(_)))
                .count();
            assert_eq!(bites, usize::from(eats), "{main}");
        }
    }

    /// Whatever is nearer than the animal and there for a click still gets it. Grass and
    /// growing crops leave the animal to the hands, and what is behind it stays hidden.
    #[test]
    fn an_animal_hides_nothing_in_front_of_it() {
        use voxelith_core::{CellState, ChunkPos, LocalIndex, Sex};
        use voxelith_protocol::{
            AnimalAct, AnimalLook, AnimalPose, BlockBatch, TerrainEvent,
        };
        // The block in the field, the hand, and whether the block takes the click.
        for (block, item, takes) in [
            ("crop-carrot-6", "", true),
            ("crop-carrot-6", "stone-spear", true),
            ("wild-carrot", "", true),
            ("berry-bush-blueberry-ripe", "", true),
            ("door", "", true),
            ("sign", "", true),
            ("crop-carrot-3", "", false),
            ("wild-carrot-young", "", false),
            ("grass-short", "", false),
        ] {
            // Behind the block, in front of it, and nowhere.
            for z in [Some(4.), Some(6.4), None] {
                let mut session = Harness::field_scene("stick");
                let world = session.0.world_mut();
                let content = world.resource::<ClientContent>().0.clone();
                let block = content.blocks.id(&format!("base:{block}"));
                let batch = BlockBatch {
                    chunk: ChunkPos(IVec3::ZERO),
                    changes: vec![(
                        LocalIndex::new(7, 5, 5),
                        CellState::from(block.unwrap()),
                    )],
                };
                world.write_message(TerrainEvent::Batch(batch));
                let item = content.items.id(&format!("base:{item}"));
                let stack =
                    item.and_then(|item| ItemStack::fresh(item, 1, &content));
                world.resource_mut::<ClientInventory>().inventory.hotbar[0] =
                    stack;
                if let Some(z) = z {
                    let look = AnimalLook {
                        species: "base:chicken".into(),
                        sex: Sex::Female,
                        grown: true,
                    };
                    let position = DVec3::new(7.5, 5., z);
                    let pose = AnimalPose { position, yaw: 0. };
                    world.spawn((look, pose, AnimalAct::Idle));
                }
                // Look level through the middle of the plant.
                let eye = DVec3::new(7.5, 5.3, 7.3);
                let pose = PlayerPose::builder()
                    .position(eye - DVec3::Y * PlayerPose::EYE_HEIGHT)
                    .yaw(0.)
                    .pitch(0.)
                    .build();
                let asked = session.field_look(Some(true), pose);
                let world = session.0.world_mut();
                let opened = world.resource_mut::<Messages<OpenScreen>>();
                let used = asked.len() + opened.len();
                let aim = *world.resource::<Aim>();
                let case = format!("{block:?}, {stack:?}, animal at {z:?}");
                let first = takes && z.is_none_or(|z| z < 5.);
                assert_eq!(used > 0, first, "{case}");
                assert_eq!(
                    matches!(aim, Aim::Animal { .. }),
                    z.is_some() && !first,
                    "{case}"
                );
            }
        }
    }

    /// Everything that a click at a block could change on the server.
    type Traces = (Vec<Option<BlockId>>, Inventory);

    impl Harness {
        /// Read what a click at this cell could change.
        fn traces(server: &mut App, pos: BlockPos) -> Traces {
            use voxelith_server::{ChunkMap, PlayerInventory};
            let world = server.world_mut();
            let mut players = world.query::<&PlayerInventory>();
            let mut inventory =
                players.single(world).unwrap().inventory.clone();
            // Food ages all the time.
            for stack in inventory.hotbar.iter_mut().flatten() {
                stack.spoil = None;
            }
            let chunks = world.resource::<ChunkMap>();
            let cells = [IVec3::ZERO, IVec3::Y, IVec3::NEG_Y];
            let cells = cells.map(|side| chunks.block(BlockPos(pos.0 + side)));
            (cells.into(), inventory)
        }

        /// Put one block and one stack in place on the server, and wait for the client.
        fn stage(
            (app, server): (&mut App, &mut App),
            pos: BlockPos,
            block: BlockId,
            held: Option<ItemStack>,
        ) {
            use voxelith_core::CellState;
            use voxelith_server::{
                ChunkMap, ItemBody, PlayerInventory, PlayerVitals,
            };
            let content = app.world().resource::<ClientContent>().0.clone();
            let blocks = &content.blocks;
            let id = |code: &str| blocks.id(&format!("base:{code}")).unwrap();
            let def = blocks.def(block).unwrap();
            let raw = content.kiln.is_some()
                && def.craft.as_ref().is_some_and(|it| it.fires_into.is_some());
            let world = server.world_mut();
            let mut bodies = world.query_filtered::<Entity, With<ItemBody>>();
            let bodies: Vec<_> = bodies.iter(world).collect();
            for body in bodies {
                world.despawn(body);
            }
            // Nothing but air first, so that no fire and no farm remembers the last case.
            let side = if raw { id("granite") } else { BlockId::AIR };
            let sides = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];
            let support = if def.shape.is_plant() {
                id("farmland-low")
            } else {
                id("granite")
            };
            let half = def.partner();
            let cell = CellState {
                block,
                inner: def.is_kiln().then(|| id("flowerpot-raw")),
            };
            let cells = [IVec3::Y, IVec3::ZERO, IVec3::NEG_Y]
                .map(|at| (at, BlockId::AIR.into()))
                .into_iter()
                .chain(sides.map(|at| (at, side.into())))
                .chain([(IVec3::NEG_Y, support.into()), (IVec3::ZERO, cell)])
                .chain(half.map(|it| (it.side.normal(), it.block.into())));
            // A roof, because the rain would put the fires out in the middle of a case.
            let roof = (IVec3::Y * 5, id("granite").into());
            for (at, cell) in cells.chain([roof]) {
                let at = BlockPos(pos.0 + at);
                assert!(ChunkMap::set_block(world, at, cell));
            }
            // Every fire has fuel, so that a cold one can be lit.
            let mut chunks = world.resource_mut::<ChunkMap>();
            let chunk = chunks.0.get_mut(&pos.chunk()).unwrap();
            if let Some(
                FireState::Pit { fuel_hours, .. }
                | FireState::Oven { fuel_hours, .. },
            ) = chunk.fires.get_mut(&pos.local())
            {
                *fuel_hours = 3.;
            }
            let mut inventory = Inventory::default();
            inventory.hotbar[0] = held;
            let mut players =
                world.query::<(&mut PlayerInventory, &mut PlayerVitals)>();
            let (mut owner, mut life) = players.single_mut(world).unwrap();
            owner.mode = GameMode::Survival;
            owner.inventory = inventory.clone();
            life.vitals = Vitals::fresh();
            server.update();
            app.update();
            let mut local = app.world_mut().resource_mut::<ClientInventory>();
            local.mode = GameMode::Survival;
            local.inventory = inventory;
        }
    }

    /// Click with every kind of thing at every kind of block. The server has to do what the
    /// client asks for, and must not have anything to do that the client leaves out.
    #[test]
    fn both_ends_agree_on_every_kind_of_block() {
        use std::collections::BTreeMap;
        use voxelith_core::{BlockDef, FireContent, Ingredient, WaterUse};
        use voxelith_protocol::BedNotice;
        use voxelith_server::ServerPlugin;
        let dir = tempfile::tempdir().unwrap();
        let (mut app, mut server, pos) = Harness::placement_scene(dir.path());
        let content = app.world().resource::<ClientContent>().0.clone();
        let fires = FireContent::try_from(&content).unwrap();
        // One block for each role, and for each station and each stage with other rules.
        let form = |id, def: &BlockDef| {
            if def.is_kiln() || def.fluid {
                return def.code.clone();
            }
            let grows = def.crop().map(|crop| crop.stage(id).is_some());
            format!("{} {grows:?}", def.shape.is_plant())
        };
        let mut kinds = BTreeMap::new();
        for (id, def) in content.blocks.iter().skip(1) {
            if def.water == WaterUse::Needs {
                continue;
            }
            let works = content.processing.at(id).map(|it| it.id);
            let works: Vec<_> = works.collect();
            let role = content.role(id, &fires);
            let kind = format!("{role:?} {works:?} {}", form(id, def));
            kinds.entry(kind).or_insert(id);
        }
        let items = [
            "",
            "4 stick",
            "32 stick",
            "torch",
            "bow-drill",
            "compost",
            "ash",
            "cooking-pot",
            "cooking-pot-water",
            "stone-hammer",
            "stone-hoe",
            "stone-knife",
            "1 dry-grass",
            "32 dry-grass",
            "1 grain",
            "32 grain",
            "flower-poppy",
            "16 log-willow",
            "planks",
            "4 bolete",
            "honeycomb",
            "bowl",
        ];
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(
                app.world_mut(),
            );
        let slot = Hotbar(0);
        let key = Some(MouseButton::Right.into());
        // Straight above the cell.
        let pose = PlayerPose::builder()
            .position(pos.0.as_dvec3() + DVec3::new(0.5, 0.5, 0.5))
            .yaw(0.)
            .pitch(-std::f32::consts::FRAC_PI_2)
            .build();
        let mut odd = Vec::new();
        let (mut clicks, mut holds) = (0, 0);
        for (kind, &block) in &kinds {
            let def = content.blocks.def(block).unwrap();
            for name in items {
                let (count, code) = name.split_once(' ').unwrap_or(("1", name));
                let item = content.items.id(&format!("base:{code}"));
                assert_eq!(item.is_none(), name.is_empty(), "{name}");
                let held = item.and_then(|item| {
                    ItemStack::fresh(item, count.parse().unwrap(), &content)
                });
                Harness::stage((&mut app, &mut server), pos, block, held);
                let world = app.world_mut();
                // The request of the last case can still be there.
                world.resource_mut::<Messages<Interact>>().clear();
                let (mut input, terrain) = state.get_mut(world).unwrap();
                let face = Face::Up;
                let hit = (!def.fluid).then_some(RayHit { pos, face });
                *input.pressed.active.progress = UseProgress::Idle;
                input.target.update(hit, &terrain);
                input.right_click(hit, &pose, &terrain, Action::Use, key);
                let press = input.pressed.active.progress.press();
                let hold = press.is_some_and(|press| {
                    let target = Hold::from(press).target;
                    assert!(target.is_none_or(|at| at == pos));
                    target.is_some()
                });
                *input.pressed.active.progress = UseProgress::Idle;
                let sent: Vec<_> = world
                    .resource_mut::<Messages<Interact>>()
                    .drain()
                    .collect();
                assert!(sent.iter().all(|it| it.pos == pos && it.slot == slot));
                let click = !sent.is_empty();
                // Placing, opening and biting are other requests.
                world.resource_mut::<Messages<PlaceBlock>>().clear();
                world.resource_mut::<Messages<InventoryRequest>>().clear();
                world.resource_mut::<Messages<HoldUse>>().clear();
                world.resource_mut::<Messages<BedNotice>>().clear();
                // Ask the server for the click whether or not the client would.
                let before = Harness::traces(&mut server, pos);
                world.write_message(Interact {
                    pos,
                    slot,
                    expected_item: item,
                });
                app.update();
                server.update();
                app.update();
                // By day a bed only answers.
                let mut told =
                    app.world_mut().resource_mut::<Messages<BedNotice>>();
                let told = told.drain().count() > 0;
                let done = told || Harness::traces(&mut server, pos) != before;
                let case = format!("{name:?} at {} ({kind})", def.code);
                if done != click {
                    odd.push(format!("click: client {click}, {case}"));
                }
                clicks += usize::from(click && done);
                // Only these have anything to go on with at a block.
                let feeds = held.is_some_and(|held| {
                    held.usable_tool(&content.items)
                        == Some(ToolKind::Firestarter)
                        || content.processing.at(block).any(|it| {
                            it.input.is_some_and(|input| {
                                let input: Ingredient = input.item;
                                input.accepts(held, &content.items)
                            })
                        })
                });
                assert!(feeds || !hold, "{case}");
                if !feeds {
                    continue;
                }
                Harness::stage((&mut app, &mut server), pos, block, held);
                let before = Harness::traces(&mut server, pos);
                let target = Some(pos);
                let start = HoldUse::Start(Hold { slot, target });
                app.world_mut().write_message(start);
                app.update();
                let longest = content.processing.all().iter();
                let longest = longest.map(|it| it.duration);
                let longest =
                    longest.max().unwrap().max(FireState::IGNITE_DURATION);
                let ticks = longest.as_nanos() / ServerPlugin::TICK.as_nanos();
                let done = (0..ticks + 2).any(|_| {
                    server.update();
                    Harness::traces(&mut server, pos) != before
                });
                app.world_mut().write_message(HoldUse::Cancel);
                if done != hold {
                    odd.push(format!("hold: client {hold}, {case}"));
                }
                holds += usize::from(hold && done);
            }
        }
        assert!(odd.is_empty(), "{odd:#?}");
        // The table is no proof if nothing of it has happened.
        assert!(kinds.len() >= 40, "{}", kinds.len());
        assert!(clicks >= 60 && holds >= 10, "{clicks} and {holds}");
    }
}
