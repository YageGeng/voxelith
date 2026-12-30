//! Sample one-shot strokes and sustained hand actions for the avatar.
use bevy::{ecs::system::SystemParam, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{
    Gear, HeldSlot, InventoryAction, ItemStack, ToolKind, UseAction, Work,
};
use voxelith_protocol::{
    Craft, CraftAction, HoldUse, Interact, InventoryRequest, LineRequest,
    PlaceBlock, Stab,
};

use super::{MiningProgress, UseProgress, held_use::UsePress};
use crate::{
    ClientClock, ClientContent, ClientInventory, Motion,
    animals::Arms,
    avatar::{Grasp, HandInput, Side, Tackling},
    fishing::OwnLine,
    items::ItemLook,
};

/// A blow that hits nothing, which only shows.
#[derive(Message)]
pub(super) struct Whiff;

/// Read the actions actually sent this frame, including key remaps and predicted placements.
#[derive(SystemParam)]
pub(crate) struct HandActions<'w, 's> {
    player: Res<'w, ClientInventory>,
    mining: Res<'w, MiningProgress>,
    using: Res<'w, UseProgress>,
    placed: MessageReader<'w, 's, PlaceBlock>,
    interacted: MessageReader<'w, 's, Interact>,
    holds: MessageReader<'w, 's, HoldUse>,
    inventory: MessageReader<'w, 's, InventoryRequest>,
    crafts: MessageReader<'w, 's, Craft>,
    stabs: MessageReader<'w, 's, Stab>,
    whiffs: MessageReader<'w, 's, Whiff>,
    lines: MessageReader<'w, 's, LineRequest>,
    content: Res<'w, ClientContent>,
    arms: Res<'w, Arms>,
    line: Res<'w, OwnLine>,
    motion: Res<'w, Motion>,
    clock: Res<'w, ClientClock>,
}

/// Each hand keeps its own one-shot clock on the session's avatar.
#[derive(Default, TypedBuilder)]
#[builder(field_defaults(default))]
pub(crate) struct Swing {
    remaining: [f32; 2],
    /// The weapon has left the hand, although its hold goes on until the server says so.
    thrown: bool,
    /// Whether the last request about a line was a cast, the seconds since then and the rod.
    line: Option<(bool, f32, Rod)>,
    /// The seconds since the hands took a pan, however many stretches that has been.
    pan: f32,
}

/// A fishing rod in its place.
type Rod = (HeldSlot, ItemStack);

impl Swing {
    pub(super) const STROKE: f32 = 0.3;
    /// The whole body needs longer for a cast and for pulling in.
    const CAST: f32 = 0.7;
    const REEL: f32 = 0.6;

    /// Restart just the hand that performed the action.
    fn start(&mut self, side: Side) {
        *side.select(self.remaining.each_mut()) = Self::STROKE;
    }

    /// Tell what the arm does with a line, which may be in the water by now.
    fn tackling(&self, out: bool) -> Option<Tackling> {
        match self.line {
            Some((true, time, _)) if time < Self::CAST => {
                Some(Tackling::Cast(time / Self::CAST))
            },
            Some((false, time, _)) if time < Self::REEL => {
                Some(Tackling::Reel(time / Self::REEL))
            },
            _ => out.then_some(Tackling::Wait),
        }
    }
}

impl HandActions<'_, '_> {
    /// Tell whether the player crouches behind a shield on this side, which has to be the
    /// left one to stop anything.
    fn guards(&self, side: Side) -> bool {
        let items = &self.content.0.items;
        let held = self.player.inventory.offhand;
        let tool = held.and_then(|stack| stack.usable_tool(items));
        side == Side::Left
            && tool == Some(ToolKind::Shield)
            && self.motion.is_sneaking()
    }

    /// Find the fishing rod in the main hand.
    fn rod(&self) -> Option<Rod> {
        let inventory = &self.player.inventory;
        let rod = *inventory.rod(&self.content.0.items)?;
        Some((inventory.main_hand(), rod))
    }

    /// Keep mining on the break clock while one-shot actions and bites remain independent.
    pub(crate) fn sample(
        &mut self,
        swing: &mut Swing,
        dt: f32,
    ) -> [HandInput; 2] {
        // Tick before dispatch so a newly started stroke begins at its neutral endpoint.
        for remaining in &mut swing.remaining {
            *remaining = (*remaining - dt).max(0.);
        }
        // A cast ends with the rod, and does not go on with the next one. Pulling in a fish
        // wears the rod down, though.
        if let Some((cast, time, (slot, rod))) = &mut swing.line {
            *time += dt;
            let same = self.rod().is_some_and(|(place, held)| {
                place == *slot
                    && if *cast {
                        held == *rod
                    } else {
                        held.item == rod.item
                    }
            });
            if !same {
                swing.line = None;
                *Side::Right.select(swing.remaining.each_mut()) = 0.;
            }
        }
        self.start_strokes(swing);
        let using = match *self.using {
            UseProgress::Running(press, elapsed) => Some((press, elapsed)),
            _ => None,
        };
        // The server throws as soon as the aim is full, without another request.
        let thrown = using.filter(|(press, elapsed)| {
            matches!(press.action, UseAction::Throw(_))
                && *elapsed >= press.action.duration().as_secs_f32()
        });
        if let Some((press, _)) = thrown.filter(|_| !swing.thrown) {
            swing.start(press.slot.into());
        }
        swing.thrown = thrown.is_some();
        let pans = using.is_some_and(|(press, _)| {
            matches!(press.action, UseAction::Pan { .. })
        });
        swing.pan = if pans { swing.pan + dt } else { 0. };
        let mut hands = self.rest(swing);
        if let Some((press, elapsed)) = using {
            self.pose(&mut hands, press, elapsed, swing);
        }
        hands
    }

    /// Begin a stroke for everything that a hand has just done.
    fn start_strokes(&mut self, swing: &mut Swing) {
        // A placement may already have consumed the last item, so use its wire identity.
        let ignitions =
            self.holds.read().filter_map(|request| match *request {
                HoldUse::Start(hold) => hold.target.map(|_| hold.slot),
                _ => None,
            });
        for slot in self
            .placed
            .read()
            .map(|p| p.slot)
            .chain(self.interacted.read().map(|i| i.slot))
            .chain(ignitions)
        {
            swing.start(slot.into());
        }
        // One stroke for each strike, so a steady hold swings without a pause. Dabs of clay
        // follow each other faster than that, so the arm ends its stroke before the next.
        let dabs = self.player.inventory.can_work(&self.content.0, Work::Clay);
        for step in self.crafts.read() {
            let hits = matches!(
                step.action,
                CraftAction::Shape(..) | CraftAction::Strike(_)
            );
            if hits && !(dabs && Side::Right.select(swing.remaining) > 0.) {
                swing.start(Side::Right);
            }
        }
        // The line flies out and comes back with one stroke each.
        let line = self.lines.read().last();
        let line = line.map(|it| matches!(it, LineRequest::Cast { .. }));
        if let Some(cast) = line {
            swing.line = self.rod().map(|rod| (cast, 0., rod));
        }
        let strokes = self.stabs.read().count() + self.whiffs.read().count();
        if strokes > 0 || line.is_some() {
            swing.start(Side::Right);
        }
        // Only a throw from the hovered off-hand cell overrides the normal Q hand.
        for request in self.inventory.read() {
            match request.action {
                InventoryAction::Throw {
                    slot: voxelith_core::SlotRef::Offhand,
                    ..
                } => swing.start(Side::Left),
                InventoryAction::Drop { .. }
                | InventoryAction::DropCursor { .. }
                | InventoryAction::Throw { .. }
                | InventoryAction::OpenChest(_) => swing.start(Side::Right),
                _ => {},
            }
        }
    }

    /// Show what both hands hold and where their strokes are.
    fn rest(&self, swing: &Swing) -> [HandInput; 2] {
        // Keep each wrist's item and action clocks together for both camera projections.
        let mut hands = Side::ALL.map(|side| {
            // Both arms are full with an animal, whatever the slots hold.
            if self.arms.0.is_some() {
                return HandInput::builder().grasp(Some(Grasp::Carry)).build();
            }
            let remaining = side.select(swing.remaining);
            let stroke = if remaining > 0. {
                1. - remaining / Swing::STROKE
            } else {
                0.
            };
            // Lines hang from the rod in the main hand.
            let line = match side {
                Side::Right if self.rod().is_some() => {
                    swing.tackling(self.line.0.is_some())
                },
                _ => None,
            };
            // Hot metal changes its look while it cools down in the hand.
            let item = side.stack(&self.player.inventory).map(|stack| {
                let hours = self.clock.now().total_hours;
                ItemLook::of(stack, stack.degrees(hours), &self.content.0)
            });
            HandInput::builder()
                .swing(stroke)
                .grasp(self.guards(side).then_some(Grasp::Guard))
                .item(item)
                .line(line)
                .build()
        });
        // Mining repeats only on the main hand and stops as soon as the target is lost.
        if self.mining.previous.is_some() {
            Side::Right.select(hands.each_mut()).swing =
                (self.mining.elapsed / Swing::STROKE).fract();
        }
        hands
    }

    /// Move the hand that holds the use key. Only its own swing gives way to that.
    fn pose(
        &self,
        hands: &mut [HandInput; 2],
        press: UsePress,
        elapsed: f32,
        swing: &Swing,
    ) {
        let items = &self.content.0.items;
        let side = Side::from(press.slot);
        let share = press.share(elapsed, items);
        let hand = side.select(hands.each_mut());
        match press.action {
            UseAction::Eat(_) => hand.grasp = Some(Grasp::Bite(share)),
            UseAction::Butcher(_)
            | UseAction::Tether(_)
            | UseAction::Milk(_)
            | UseAction::Shear(_)
            | UseAction::Hang(_) => {
                hand.swing = (elapsed / Swing::STROKE).fract();
            },
            // The hand is empty for the rest of the hold.
            UseAction::Throw(_) if !swing.thrown => {
                hand.grasp = Some(Grasp::Throw(share));
            },
            UseAction::Draw(stack) => {
                let models = match stack.usable_gear(items) {
                    Some(Gear::Bow { drawn, .. }) => drawn.len(),
                    _ => 0,
                };
                hand.item = Some(ItemLook::drawn(stack.item, models, share));
                let grasp = |string| Grasp::Draw {
                    seconds: elapsed,
                    power: share,
                    string,
                };
                hand.grasp = Some(grasp(false));
                // The free hand puts away whatever it held.
                *side.other().select(hands.each_mut()) =
                    HandInput::builder().grasp(Some(grasp(true))).build();
            },
            UseAction::Pan { pan, .. } => {
                hand.item = Some(ItemLook::panning(pan.item));
                hand.grasp = Some(Grasp::Pan(swing.pan));
                // The free hand puts away whatever it held, and takes the rim.
                *side.other().select(hands.each_mut()) =
                    HandInput::builder().build();
            },
            _ => {},
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{held_use::UseRing, mining::MiningInput};
    use super::*;
    use crate::{ClientContent, tests::Harness};
    use bevy::ecs::system::SystemState;
    use voxelith_core::{
        BlockId, BlockPos, HeldSlot::Hotbar, Inventory, ItemId, ItemStack,
    };
    use voxelith_protocol::Hold;

    /// Match the body pose when a previous stroke is still playing at the start of a bite.
    #[test]
    fn eating_takes_priority_over_a_stroke() {
        use crate::tests::Harness;
        let mut session = Harness::bundled(None);
        session.equip("base:bolete");
        session.0.insert_resource(Harness::skin()).update();
        let arm = session.view_arm();
        let pose = |app: &App| *app.world().get::<Transform>(arm).unwrap();
        let rest = pose(&session.0);
        let stack = session
            .0
            .world()
            .resource::<ClientInventory>()
            .inventory
            .hotbar[0]
            .unwrap();
        let press = UsePress {
            slot: Hotbar(0),
            action: UseAction::Eat(stack.item),
            key: MouseButton::Right.into(),
        };
        session
            .0
            .insert_resource(UseProgress::Running(press, 0.65))
            .update();
        let eating = pose(&session.0);
        assert!(eating.translation.y > rest.translation.y);
        let mut mine = MiningProgress::builder().elapsed(0.15).build();
        mine.previous = Some(
            MiningInput::builder()
                .pos(BlockPos(IVec3::ZERO))
                .block(BlockId(1))
                .tool(Inventory::default().mining_tool())
                .build(),
        );
        session.0.insert_resource(mine).update();
        assert_eq!(pose(&session.0), eating);
    }

    /// Observe two consecutive mining strokes and a single placement on the rendered arm.
    #[test]
    fn mining_loops_the_swing_and_placing_swings_once() {
        use crate::tests::Harness;
        use bevy::time::TimeUpdateStrategy;
        use std::time::Duration;
        let mut session = Harness::new();
        session
            .0
            .insert_resource(Harness::skin())
            .init_resource::<MiningProgress>()
            .update();
        let arm = session.view_arm();
        let sample = |app: &App| *app.world().get::<Transform>(arm).unwrap();
        let rest = sample(&session.0);
        for (elapsed, at_rest) in [(0.15, false), (0.30, true), (0.45, false)] {
            let mut mine =
                session.0.world_mut().resource_mut::<MiningProgress>();
            mine.previous = Some(
                MiningInput::builder()
                    .pos(BlockPos(IVec3::ZERO))
                    .block(BlockId(1))
                    .tool(Inventory::default().mining_tool())
                    .build(),
            );
            mine.elapsed = elapsed;
            session.0.update();
            assert_eq!(
                sample(&session.0)
                    .translation
                    .abs_diff_eq(rest.translation, 0.001),
                at_rest
            );
        }
        session
            .0
            .world_mut()
            .resource_mut::<MiningProgress>()
            .previous = None;
        session.0.world_mut().write_message(
            PlaceBlock::builder()
                .pos(BlockPos(IVec3::ZERO))
                .face(voxelith_core::Face::Up)
                .slot(Hotbar(0))
                .expected_item(Some(ItemId(1)))
                .build(),
        );
        session.0.update();
        session
            .0
            .insert_resource(TimeUpdateStrategy::ManualDuration(
                Duration::from_millis(150),
            ));
        for at_rest in [false, true, true] {
            session.0.update();
            assert_eq!(
                sample(&session.0)
                    .translation
                    .abs_diff_eq(rest.translation, 0.001),
                at_rest
            );
        }
    }

    /// Each strike is one stroke of the right arm, while a choice needs none.
    #[test]
    fn strikes_swing_the_right_hand() {
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        let mut state = SystemState::<HandActions<'_, '_>>::new(world);
        let mut swing = Swing::default();
        let pos = BlockPos(IVec3::new(12, 4, 5));
        for (action, expected) in [
            (CraftAction::Choose(ItemId(1)), [0., 0.]),
            (CraftAction::Shape(3, 3), [0.5, 0.]),
            // The next strike of a hold starts over without a pause.
            (CraftAction::Shape(4, 3), [0.5, 0.]),
        ] {
            world.write_message(Craft { pos, action });
            let mut actions = state.get_mut(world).unwrap();
            actions.sample(&mut swing, 0.15);
            let hands = actions.sample(&mut swing, 0.15);
            assert_eq!(hands.map(|h| h.swing), expected, "{action:?}");
        }
    }

    /// A stab moves the arm of the weapon just once.
    #[test]
    fn stabs_swing_the_right_hand() {
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        let mut state = SystemState::<HandActions<'_, '_>>::new(world);
        let mut swing = Swing::default();
        world.write_message(Stab);
        for expected in [[0., 0.], [0.5, 0.], [0., 0.]] {
            let mut actions = state.get_mut(world).unwrap();
            let hands = actions.sample(&mut swing, 0.15);
            assert_eq!(hands.map(|hand| hand.swing), expected);
        }
    }

    /// The line goes out with one stroke of the right arm, and comes back with another one.
    #[test]
    fn lines_swing_the_right_arm_once() {
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        let mut state = SystemState::<HandActions<'_, '_>>::new(world);
        let mut swing = Swing::default();
        let cast = LineRequest::Cast {
            yaw: 0.,
            pitch: -0.5,
            slot: Hotbar(0),
            rod: ItemStack::builder().item(ItemId(1)).count(1).build(),
            bait: None,
        };
        for sent in [cast, LineRequest::Reel] {
            world.write_message(sent);
            for expected in [[0., 0.], [0.5, 0.], [0., 0.], [0., 0.]] {
                let mut actions = state.get_mut(world).unwrap();
                let hands = actions.sample(&mut swing, 0.15);
                assert_eq!(hands.map(|hand| hand.swing), expected, "{sent:?}");
            }
        }
    }

    /// The body casts, waits and pulls in with the rod, and drops all of it along with the rod.
    #[test]
    fn casts_end_with_the_rod() {
        use crate::fishing::OwnLine;
        use voxelith_core::Plenty;
        use voxelith_protocol::{Angler, Hook};
        let mut session = Harness::bundled(None);
        session.equip("base:fishing-rod");
        let world = session.0.world_mut();
        let rod = world.resource::<ClientInventory>().inventory.hotbar[0];
        let mut state = SystemState::<HandActions<'_, '_>>::new(world);
        let mut swing = Swing::default();
        let cast = LineRequest::Cast {
            yaw: 0.,
            pitch: -0.5,
            slot: Hotbar(0),
            rod: rod.unwrap(),
            bait: None,
        };
        let mut line = |world: &mut World, dt| {
            let mut actions = state.get_mut(world).unwrap();
            actions.sample(&mut swing, dt)[0].line
        };
        assert_eq!(line(world, 0.1), None);
        world.write_message(cast);
        assert_eq!(line(world, 0.1), Some(Tackling::Cast(0.)));
        let angler = Angler::builder()
            .float(default())
            .plenty(Plenty::Many)
            .hook(Hook::Bare)
            .build();
        world.resource_mut::<OwnLine>().0 = Some(angler);
        assert_eq!(line(world, 0.35), Some(Tackling::Cast(0.5)));
        // A pause passes no time.
        assert_eq!(line(world, 0.), Some(Tackling::Cast(0.5)));
        assert_eq!(line(world, 0.5), Some(Tackling::Wait));
        world.write_message(cast);
        assert_eq!(line(world, 0.1), Some(Tackling::Cast(0.)));
        world.resource_mut::<ClientInventory>().inventory.hotbar[0] = None;
        assert_eq!(line(world, 0.1), None);
        world.resource_mut::<ClientInventory>().inventory.hotbar[0] = rod;
        assert_eq!(line(world, 0.1), Some(Tackling::Wait));
        // Another rod of the same kind has not been cast.
        world.write_message(cast);
        assert_eq!(line(world, 0.1), Some(Tackling::Cast(0.)));
        let inventory = &mut world.resource_mut::<ClientInventory>().inventory;
        inventory.hotbar[1] = rod;
        inventory.selected = 1;
        assert_eq!(line(world, 0.1), Some(Tackling::Wait));
        // Neither has a worn one that takes its place, but pulling in wears the same rod.
        let cast = LineRequest::Cast {
            yaw: 0.,
            pitch: -0.5,
            slot: Hotbar(1),
            rod: rod.unwrap(),
            bait: None,
        };
        for (sent, begun, expected) in [
            (cast, Tackling::Cast(0.), Tackling::Wait),
            (
                LineRequest::Reel,
                Tackling::Reel(0.),
                Tackling::Reel(0.1 / 0.6),
            ),
        ] {
            world.write_message(sent);
            assert_eq!(line(world, 0.1), Some(begun));
            let inventory =
                &mut world.resource_mut::<ClientInventory>().inventory;
            let rod = inventory.hotbar[1].as_mut().unwrap();
            rod.durability = rod.durability.map(|left| left - 1);
            assert_eq!(line(world, 0.1), Some(expected), "{sent:?}");
        }
    }

    /// Both hands take the pan, and go round without a pause from one stretch to the next.
    #[test]
    fn a_pan_takes_both_hands() {
        let mut session = Harness::click_scene();
        session.equip("base:wooden-pan-sand");
        let world = session.0.world_mut();
        let mut state = SystemState::<HandActions<'_, '_>>::new(world);
        let mut player = world.resource_mut::<ClientInventory>();
        let pan = player.inventory.hotbar[0].unwrap();
        player.inventory.offhand = Some(pan);
        let stretch = std::time::Duration::from_secs(1);
        let press = UsePress {
            slot: Hotbar(0),
            action: UseAction::Pan { pan, stretch },
            key: MouseButton::Right.into(),
        };
        let mut swing = Swing::default();
        for (elapsed, seconds) in [(0.4, 0.4), (0.8, 0.8), (0.2, 1.2)] {
            world.insert_resource(UseProgress::Running(press, elapsed));
            let mut actions = state.get_mut(world).unwrap();
            let [right, left] = actions.sample(&mut swing, 0.4);
            let Some(Grasp::Pan(washed)) = right.grasp else {
                panic!("{right:?}");
            };
            assert!((washed - seconds).abs() < 1e-6, "{washed}");
            assert_eq!(right.item, Some(ItemLook::panning(pan.item)));
            assert_eq!(left, HandInput::default());
        }
        world.insert_resource(UseProgress::Idle);
        let mut actions = state.get_mut(world).unwrap();
        let hands = actions.sample(&mut swing, 0.4);
        assert_eq!(swing.pan, 0.);
        assert!(hands.iter().all(|it| it.grasp.is_none()));
        let look = Some(ItemLook::from(pan.item));
        assert_eq!(hands.map(|it| it.item), [look; 2]);
    }

    /// Dabs come faster than the arm moves, so they must not hold it at the start of a stroke.
    #[test]
    fn dabs_let_the_arm_finish() {
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        let mut state = SystemState::<HandActions<'_, '_>>::new(world);
        let pos = BlockPos(IVec3::new(14, 4, 5));
        for (code, expected) in [
            ("base:clay", [0., 0.4, 0.8, 0., 0.4]),
            // A click with a stone counts at once.
            ("base:stone", [0.; 5]),
        ] {
            let mut swing = Swing::default();
            for expected in expected {
                let content = &world.resource::<ClientContent>().0;
                let item = content.items.id(code).unwrap();
                let stack = ItemStack::fresh(item, 1, content);
                world.resource_mut::<ClientInventory>().inventory.hotbar[0] =
                    stack;
                let action = CraftAction::Shape(7, 7);
                world.write_message(Craft { pos, action });
                let mut actions = state.get_mut(world).unwrap();
                let [right, left] = actions.sample(&mut swing, 0.12);
                assert!((right.swing - expected).abs() < 1e-5, "{code}");
                assert_eq!(left.swing, 0.);
            }
        }
    }

    /// Route one-shot actions and a sustained bite to the left wrist and its own HUD ring.
    #[test]
    fn offhand_actions_move_only_the_left_hand() {
        use bevy::ecs::system::RunSystemOnce;
        use voxelith_core::HeldSlot::Offhand;
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        let mut state = SystemState::<HandActions<'_, '_>>::new(world);
        let mut swing = Swing::default();
        let pos = BlockPos(IVec3::new(4, 4, 5));
        let slot = Offhand;
        for kind in 0..4 {
            match kind {
                0 => {
                    world.write_message(
                        PlaceBlock::builder()
                            .pos(pos)
                            .face(voxelith_core::Face::Up)
                            .slot(slot)
                            .expected_item(Some(ItemId(1)))
                            .build(),
                    );
                },
                1 => {
                    world.write_message(
                        Interact::builder()
                            .pos(pos)
                            .slot(slot)
                            .expected_item(None)
                            .build(),
                    );
                },
                2 => {
                    world.write_message(HoldUse::Start(Hold {
                        slot,
                        target: Some(pos),
                        press: 1,
                    }));
                },
                _ => {
                    // A hovered throw names its cell, unlike Q in the world.
                    world.write_message(InventoryRequest {
                        seq: 1,
                        action: InventoryAction::Throw {
                            slot: voxelith_core::SlotRef::Offhand,
                            all: false,
                        },
                        chest: None,
                    });
                },
            }
            let mut actions = state.get_mut(world).unwrap();
            actions.sample(&mut swing, 0.);
            let hands = actions.sample(&mut swing, 0.15);
            assert_eq!(hands.map(|h| h.swing), [0., 0.5]);
            assert_eq!(hands.map(|h| h.grasp), [None, None]);
            assert_eq!(
                actions.sample(&mut swing, 0.15).map(|h| h.swing),
                [0., 0.]
            );
        }
        let content = &world.resource::<ClientContent>().0;
        let food = ItemStack::fresh(
            content.items.id("base:bolete").unwrap(),
            1,
            content,
        )
        .unwrap();
        *world.resource_mut::<UseProgress>() = UseProgress::Running(
            UsePress {
                slot,
                action: UseAction::Eat(food.item),
                key: MouseButton::Right.into(),
            },
            0.75,
        );
        let hands = state.get_mut(world).unwrap().sample(&mut swing, 0.);
        assert_eq!(hands.map(|h| h.grasp), [None, Some(Grasp::Bite(0.5))]);
        world.run_system_once(UseProgress::show).unwrap();
        let ring = world
            .query_filtered::<&Node, With<UseRing>>()
            .single(world)
            .unwrap();
        assert_eq!(ring.display, Display::Flex);
        assert!(matches!(ring.left, Val::Px(x) if x < -crate::ui::Slot::SIZE));
    }
}
