//! Choose one hand and dispatch one action for each right click.
use voxelith_core::{
    BlockDef, BlockId, BlockPos, Content, Furniture, HeldSlot, InventoryAction,
    ItemDef, KilnAction, Lighter, PitAction, RayHit, UseAction,
};
use voxelith_protocol::{Interact, PlaceBlock, PlayerPose};

use super::{Aim, Interaction, UseProgress, held_use::UsePress};
use crate::{
    chunks::TerrainQuery,
    input::{Action, Key},
    ui::OpenScreen,
};

/// The one effect of a new right click, decided before anything is sent.
enum RightClick {
    Interact(Interact),
    // Ignition, eating and aiming a throw continue until the button or the stack changes.
    Hold(HeldSlot, UseAction),
    // Resolve the adjacent cell only after committing to a hand.
    Place {
        hit: RayHit,
        slot: HeldSlot,
    },
    OpenChest(BlockPos),
    /// Ask for the shapes of a blank or the text of a sign.
    Open(BlockPos),
    /// End the click without any effect, also for the other hand.
    Ignore,
}

impl Interaction<'_, '_> {
    /// Resolve target-only actions first and give each hand at most one chance.
    fn decide(&self, hit: Option<RayHit>, using: Action) -> Option<RightClick> {
        let main = self.player.inventory.main_hand();
        // These need no item, so an empty main hand can do them as well.
        let interact = |pos| {
            let held = self.player.inventory.held(main);
            Some(RightClick::Interact(Interact {
                pos,
                slot: main,
                expected_item: held.map(|stack| stack.item),
            }))
        };
        match *self.target.aim {
            Aim::Ripe(pos) => return interact(pos),
            // Shift-use bypasses chests, doors, beds and signs, not a harvest or a fire pit.
            Aim::Fixture(pos) if using != Action::UseItem => {
                return interact(pos);
            },
            Aim::Chest(pos) if using != Action::UseItem => {
                return Some(RightClick::OpenChest(pos));
            },
            Aim::Sign { pos, .. } if using != Action::UseItem => {
                return Some(RightClick::Open(pos));
            },
            // A blank keeps the click to itself even when its shape is settled.
            Aim::Blank { pos, live } if using != Action::UseItem => {
                return live
                    .is_open(&self.target.content.0)
                    .then_some(RightClick::Open(pos));
            },
            _ => {},
        }
        for slot in [main, HeldSlot::Offhand] {
            if let Some(action) = self.use_hand(slot, hit) {
                return Some(action);
            }
        }
        None
    }

    /// Apply pit, kiln, pot, soil, placement, eating and throwing priority identically to
    /// either equipped stack.
    fn use_hand(
        &self,
        slot: HeldSlot,
        hit: Option<RayHit>,
    ) -> Option<RightClick> {
        let stack = self.player.inventory.held(slot);
        // Only an empty main hand may take food from a rack.
        if slot == HeldSlot::Offhand && stack.is_none() {
            return None;
        }
        // A rack withdrawal explicitly names the empty hand used for this click.
        let interact = |pos| {
            RightClick::Interact(Interact {
                pos,
                slot,
                expected_item: stack.map(|s| s.item),
            })
        };
        let ignite = |pos, drill| {
            RightClick::Hold(slot, UseAction::Ignite { pos, drill })
        };
        if let Some((pos, action)) = self.target.pit_action(stack) {
            return Some(match action {
                PitAction::Light(Lighter::Drill(drill)) => ignite(pos, drill),
                _ => interact(pos),
            });
        }
        if let Some((pos, action)) = self.target.kiln_action(stack) {
            return Some(match action {
                KilnAction::Light(Lighter::Drill(drill)) => ignite(pos, drill),
                KilnAction::Cover(_) | KilnAction::Light(Lighter::Torch) => {
                    interact(pos)
                },
                // Three logs must not land on the kiln as a block.
                KilnAction::TooFew => RightClick::Ignore,
            });
        }
        let stack = stack?;
        let Content { items, blocks, .. } = &self.target.content.0;
        let def = items.def(stack.item)?;
        if let Aim::Pot { pos, cell } = *self.target.aim
            && let Some(plant) = def.block
            && blocks.def(plant)?.is_potted()
        {
            // A second plant must not end up beside the pot that is already taken.
            let fits = blocks.planted(cell, plant).is_some();
            return Some(if fits {
                interact(pos)
            } else {
                RightClick::Ignore
            });
        }
        if let Aim::Workable { pos, block, above } = *self.target.aim
            && let Some(tool) = stack.usable_tool(items)
            && blocks.worked(block, tool, above).is_some()
        {
            return Some(interact(pos));
        }
        if let Some(hit) = hit
            && def.placed().is_some()
        {
            return Some(RightClick::Place { hit, slot });
        }
        let action = if def.food.is_some() && self.can_eat() {
            UseAction::Eat(stack.item)
        } else {
            stack.usable_weapon(items)?;
            UseAction::Throw(*stack)
        };
        Some(RightClick::Hold(slot, action))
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
        let Some(action) = self.decide(hit, using) else {
            return;
        };
        match action {
            RightClick::Interact(request) => {
                self.interactions.write(request);
            },
            RightClick::OpenChest(pos) => {
                // The screen waits for the snapshot that carries the contents.
                let request = self.player.act(
                    InventoryAction::OpenChest(pos),
                    &self.target.content.0,
                );
                self.requests.write(request);
            },
            RightClick::Open(pos) => {
                self.choices.write(OpenScreen(pos));
            },
            RightClick::Ignore => {},
            RightClick::Hold(slot, action) => {
                // A tap released within this frame cannot become a click with the other hand.
                if let Some(key) = held {
                    *self.active.progress =
                        UseProgress::Waiting(UsePress { slot, action, key });
                    self.active.start_when_ready(&self.player);
                }
            },
            RightClick::Place { hit, slot } => {
                let placed = self.place(hit, slot, pose, terrain);
                let blocks = &self.target.content.0.blocks;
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
                    self.choices.write(OpenScreen(pos));
                }
            },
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
        self.edits.write(PlaceBlock {
            pos,
            slot,
            expected_item: Some(item),
        });
        let def = content.items.def(item);
        // A click beside a blank can name its cell. That one is no news.
        if def.and_then(|def| content.becomes_blank(def)).is_some()
            && self.target.blanks.get(pos).is_none()
        {
            self.choices.write(OpenScreen(pos));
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
        ItemId, ItemStack, Vitals,
    };
    use voxelith_protocol::{FirePit, Hold, HoldUse, InventoryRequest};

    /// Include the hand in the observed effect so the priority tables also reject double sends.
    #[derive(Debug, PartialEq)]
    enum ClickEffect {
        Instant(HeldSlot),
        Place(HeldSlot),
        Eat(HeldSlot),
        Ignite(HeldSlot),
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
                Vitals::respawned()
            });
            let pos = BlockPos(IVec3::new(x, 4, 5));
            let hit = (x != 0).then_some(RayHit {
                pos,
                face: Face::Up,
            });
            let pose = PlayerPose {
                position: pos.0.as_dvec3() + DVec3::Z * 3.,
                ..Self::POSE
            };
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
            *input.active.progress = UseProgress::Idle;
            input.target.update(hit, &terrain);
            input.right_click(
                hit,
                &pose,
                &terrain,
                action,
                Some(MouseButton::Right.into()),
            );
            let aimed = input.active.progress.press().map(|it| it.action);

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
                let hold = request.0.unwrap();
                let throws = matches!(aimed, Some(UseAction::Throw(_)));
                effects.push(if let Some(target) = hold.target {
                    assert_eq!(target, pos);
                    Ignite(hold.slot)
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

    /// Preserve the full single-hand priority table through the shared dispatch path.
    #[test]
    fn right_click_routes_by_priority() {
        use ClickEffect::*;
        let main = Hotbar(2);
        let mut session = crate::tests::Harness::click_scene();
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
        ] {
            let effects =
                session.click_effects(x, [code, ""], Action::Use, false);
            assert_eq!(effects, expected.as_slice(), "x={x}, hand={code}");
        }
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
            let pose = PlayerPose {
                position: at(x, 4).0.as_dvec3() + DVec3::Z * 3.,
                ..Harness::POSE
            };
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
            let pose = PlayerPose {
                position: ground.0.as_dvec3() + DVec3::Z * 3.,
                ..Harness::POSE
            };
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
            let pose = PlayerPose {
                position: pos.0.as_dvec3() + DVec3::new(0.5, 1., 0.5),
                yaw: 0.,
                pitch: -std::f32::consts::FRAC_PI_2,
            };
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
            assert!(matches!(
                aim,
                Aim::Kiln {
                    step: KilnStep::Wait,
                    replica: Some(FirePit {
                        fuel_minutes: 479..=480,
                        rack: None,
                        ..
                    }),
                    ..
                }
            ));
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
                            fuel_hours: if separate { 3. } else { 0. },
                            rack: None,
                        }
                    );
                    let world = app.world_mut();
                    let replica = world
                        .query::<&FirePit>()
                        .iter(world)
                        .find(|p| p.pos == pos)
                        .unwrap();
                    assert_eq!(
                        (replica.fuel_minutes, replica.rack),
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
        let pose = PlayerPose {
            position,
            ..Harness::POSE
        };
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
        let pose = PlayerPose {
            position: pos.0.as_dvec3() + DVec3::Z * 3.,
            yaw: 0.,
            pitch: 0.,
        };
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
        assert_eq!(*input.active.progress, UseProgress::Idle);
        input.target.update(Some(other), &terrain);
        input.right_click(
            Some(other),
            &pose,
            &terrain,
            Action::Use,
            Some(MouseButton::Right.into()),
        );
        input.player.inventory.selected = 2;
        input.hold(false);
        input.target.update(None, &terrain);
        input.right_click(
            None,
            &pose,
            &terrain,
            Action::Use,
            Some(MouseButton::Right.into()),
        );
        input.hold(true);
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
                .map(|m| m.0)
                .collect::<Vec<_>>(),
            [
                Some(Hold {
                    slot: Hotbar(1),
                    target: None
                }),
                None,
                Some(Hold {
                    slot: Hotbar(2),
                    target: None
                }),
                None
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
                    let pose = PlayerPose {
                        position: pos.0.as_dvec3() + DVec3::Z * 3.,
                        yaw: 0.,
                        pitch: 0.,
                    };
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
}
