//! Bind a sustained bite or ignition to its original press, item and hand.
use bevy::{ecs::system::SystemParam, prelude::*};
use voxelith_core::{
    FireState, FoodDef, GameMode, HeldSlot, Inventory, ItemStack, PitAction,
    UseAction, Vitals,
};
use voxelith_protocol::{Hold, HoldUse};

use super::Interaction;
use crate::{ClientInventory, input::Key};

/// Track only the locally predicted hold, never consume a stack before the server does.
#[derive(Resource, Default)]
pub(crate) struct UseProgress {
    // Two physical keys may share one action, but only the initiating key owns the hold.
    pub(super) held: Option<(Hold, ItemStack, Key)>,
    // Keep the original press until the server acknowledges selection and stack changes.
    pub(super) waiting: bool,
    pub(super) elapsed: f32,
}

/// A predicted hold and its ordered release channel must always change together.
#[derive(SystemParam)]
pub(crate) struct ActiveUse<'w> {
    pub(super) progress: ResMut<'w, UseProgress>,
    requests: MessageWriter<'w, HoldUse>,
}

impl ActiveUse<'_> {
    /// Start exactly once after any inventory operation that equipped this item is acknowledged.
    pub(super) fn start_when_ready(&mut self, player: &ClientInventory) {
        if let Some((hold, ..)) = self.progress.held
            && self.progress.waiting
            && !player.awaiting_stack(hold.slot)
        {
            self.progress.waiting = false;
            self.requests.write(HoldUse(Some(hold)));
        }
    }

    /// Stop once, even when a swap, loss of focus and button release coincide.
    pub(super) fn stop(&mut self) {
        if self.progress.held.is_some() {
            // A release while inventory edits are pending needs no network message.
            if !self.progress.waiting {
                self.requests.write(HoldUse(None));
            }
            *self.progress = default();
        }
    }

    /// Match the server's original hand after every edit, including two swaps in one frame.
    pub(crate) fn check_hand(&mut self, inventory: &Inventory) {
        let Some((hold, original, _)) = self.progress.held else {
            return;
        };
        // Decode the same two action identities that the server captures on receipt.
        let action = match hold.target {
            Some(pos) => UseAction::Ignite {
                pos,
                drill: original,
            },
            None => UseAction::Eat(original.item),
        };
        if !inventory.still_holds(hold.slot, action) {
            self.stop();
        }
    }

    /// Preserve an intermediate change even when the hotbar coalesces multiple wheel events.
    pub(crate) fn check_selection(&mut self, selected: u8) {
        if let Some((hold, ..)) = self.progress.held
            && let HeldSlot::Hotbar(original) = hold.slot
            && selected != original
        {
            self.stop();
        }
    }
}

#[derive(Component)]
pub(super) struct UseRing;

impl UseProgress {
    /// Share the same start boundary between the wrist animation and the progress ring.
    pub(super) fn running(&self) -> Option<Hold> {
        self.held.filter(|_| !self.waiting).map(|(hold, ..)| hold)
    }

    /// Use the server's timing for the active kind of hold.
    pub(super) fn duration(hold: Hold) -> f32 {
        if hold.target.is_some() {
            FireState::IGNITE_DURATION.as_secs_f32()
        } else {
            FoodDef::BITE_DURATION.as_secs_f32()
        }
    }

    /// Allocate the four gradient stops once per HUD, then slide the middle pair.
    fn gradient() -> BorderGradient {
        let shade = Color::srgba(0., 0., 0., 0.6);
        ConicGradient::new(
            UiPosition::CENTER,
            vec![
                AngularColorStop::new(Color::WHITE, 0.),
                AngularColorStop::new(Color::WHITE, 0.),
                AngularColorStop::new(shade, 0.),
                AngularColorStop::new(shade, std::f32::consts::TAU),
            ],
        )
        .into()
    }

    /// Position the ring above slot children, which are rebuilt on inventory corrections.
    pub(crate) fn spawn(bar: &mut ChildSpawnerCommands<'_>) {
        bar.spawn((
            UseRing,
            ZIndex(1),
            Self::gradient(),
            Node {
                position_type: PositionType::Absolute,
                display: Display::None,
                width: px(crate::ui::Slot::SIZE),
                height: px(crate::ui::Slot::SIZE),
                border: UiRect::all(px(3)),
                border_radius: BorderRadius::MAX,
                ..default()
            },
        ));
    }

    /// Move a hard conic color stop clockwise as the held action progresses.
    pub(super) fn show(
        progress: Res<'_, Self>,
        ring: Single<'_, '_, (&mut Node, &mut BorderGradient), With<UseRing>>,
    ) {
        use crate::ui::Slot;
        let (mut ring, mut border) = ring.into_inner();
        let Some(hold) = progress.running() else {
            if ring.display != Display::None {
                ring.display = Display::None;
            }
            return;
        };
        // Anchor the ring to the hand that began the hold, independent of selection.
        let left = px(match hold.slot {
            HeldSlot::Hotbar(index) => {
                f32::from(index) * (Slot::SIZE + Slot::GAP)
            },
            HeldSlot::Offhand => crate::hud::Hud::OFFHAND_LEFT,
        });
        if ring.display != Display::Flex || ring.left != left {
            ring.display = Display::Flex;
            ring.left = left;
        }
        let angle =
            std::f32::consts::TAU * progress.elapsed / Self::duration(hold);
        // Reuse the stop buffer without touching layout or repainting a paused ring.
        if let [Gradient::Conic(gradient)] =
            border.bypass_change_detection().0.as_mut_slice()
            && let [_, white, shade, _] = gradient.stops.as_mut_slice()
            && white.angle != Some(angle)
        {
            white.angle = Some(angle);
            shade.angle = Some(angle);
            border.set_changed();
        }
    }
}

impl Interaction<'_, '_> {
    /// Suppress prediction for full survival players while still allowing creative eating.
    pub(super) fn can_eat(&self) -> bool {
        self.player.mode == GameMode::Creative
            || self
                .local
                .meters
                .is_none_or(|v| v.satiety < Vitals::MAX_SATIETY)
    }

    /// Stop on invalid input and cycle the ring only for repeated bites.
    pub(super) fn hold(&mut self, released: bool) {
        // Revalidate the original slot on corrections as well as local predictions.
        self.active.check_hand(&self.player.inventory);
        let Some((hold, original, _)) = self.active.progress.held else {
            return;
        };
        let valid = match hold.target {
            None => self.can_eat(),
            Some(target) => {
                matches!(self.target.pit_action(Some(&original)), Some((pos, PitAction::Ignite(_))) if pos == target)
            },
        };
        if released || !valid {
            self.active.stop();
        } else if self.active.progress.waiting {
            // Validate the original target and button before a late acknowledgement starts use.
            self.active.start_when_ready(&self.player);
        } else {
            let elapsed = self.active.progress.elapsed + self.time.delta_secs();
            let duration = UseProgress::duration(hold);
            // Ignition is a single action even if the server response is delayed.
            self.active.progress.elapsed = if hold.target.is_some() {
                elapsed.min(duration)
            } else {
                elapsed % duration
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Aim, MiningProgress, Pointer};
    use super::*;
    use crate::{
        ClientContent,
        chunks::TerrainQuery,
        input::{Action, Input},
    };
    use voxelith_core::{BlockPos, HeldSlot::Hotbar, ItemId, RayHit};
    use voxelith_protocol::InventoryRequest;

    impl crate::tests::Harness {
        /// Deliver two selections and a held press before a single server tick.
        fn rapid_selection(slot: HeldSlot, ignite: bool, release: bool) {
            use bevy::input::ButtonState;
            use voxelith_server::{
                ChunkMap, PlayerInventory, PlayerVitals, ServerPlugin,
            };
            let dir = tempfile::tempdir().unwrap();
            let (mut app, mut server, pos) =
                Self::action_scene(dir.path(), ignite.then_some(3.));
            let content = &app.world().resource::<ClientContent>().0;
            let lit = content.blocks.id("base:fire-pit-lit").unwrap();
            let code = if ignite {
                "base:bow-drill"
            } else {
                "base:blueberry"
            };
            let item = content.items.id(code).unwrap();
            let stack =
                ItemStack::fresh(item, if ignite { 1 } else { 2 }, content);
            let mut inventory = Inventory::default();
            if slot == HeldSlot::Offhand {
                inventory.offhand = stack;
            } else {
                inventory.hotbar[2] = stack;
            }
            let mut players = server
                .world_mut()
                .query::<(&mut PlayerInventory, &mut PlayerVitals)>();
            let (mut owner, mut life) =
                players.single_mut(server.world_mut()).unwrap();
            owner.mode = GameMode::Survival;
            owner.inventory = inventory.clone();
            life.vitals = Vitals::respawned();
            let mut local = app.world_mut().resource_mut::<ClientInventory>();
            local.inventory = inventory;
            local.mode = GameMode::Survival;
            app.world_mut()
                .resource_mut::<crate::vitals::LocalVitals>()
                .meters = Some(Vitals::respawned());

            let mut edges = app
                .world()
                .resource::<Messages<HoldUse>>()
                .get_cursor_current();
            let mut sent = Vec::new();
            Self::press_key(&mut app, KeyCode::Digit2);
            app.update();
            Self::press_key(&mut app, KeyCode::Digit3);
            Input::right(&mut app, ButtonState::Pressed);
            app.update();
            sent.extend(
                edges
                    .read(app.world().resource::<Messages<HoldUse>>())
                    .copied(),
            );
            let early = sent.len();
            if release {
                Input::right(&mut app, ButtonState::Released);
                app.update();
                sent.extend(
                    edges
                        .read(app.world().resource::<Messages<HoldUse>>())
                        .copied(),
                );
            }
            server.update();
            app.update();
            sent.extend(
                edges
                    .read(app.world().resource::<Messages<HoldUse>>())
                    .copied(),
            );
            let duration = if ignite {
                FireState::IGNITE_DURATION
            } else {
                FoodDef::BITE_DURATION
            };
            for _ in
                0..duration.as_nanos().div_ceil(ServerPlugin::TICK.as_nanos())
            {
                server.update();
            }
            app.update();
            let (owner, life) = players.single(server.world()).unwrap();
            assert_eq!(owner.inventory.selected, 2);
            assert_eq!(
                app.world().resource::<ClientInventory>().inventory,
                owner.inventory
            );
            let held = owner.inventory.held(slot).unwrap();
            if release {
                assert!(sent.is_empty(), "{sent:?}");
                assert_eq!(Some(*held), stack);
            } else {
                if ignite {
                    assert_eq!(
                        server.world().resource::<ChunkMap>().block(pos),
                        Some(lit)
                    );
                    assert_eq!(held.durability, Some(9));
                } else {
                    assert_eq!(held.count, 1);
                    assert!(life.vitals.satiety > Vitals::respawned().satiety);
                }
                assert_eq!(early, usize::from(slot == HeldSlot::Offhand));
                assert_eq!(
                    sent,
                    [HoldUse(Some(Hold {
                        slot,
                        target: ignite.then_some(pos)
                    }))]
                );
            }
        }
    }

    /// A bite must survive both selections being delivered with its initiating press.
    #[test]
    fn rapid_selections_allow_a_full_bite() {
        crate::tests::Harness::rapid_selection(Hotbar(2), false, false);
    }

    /// The final slot's drill must light the pit exactly once.
    #[test]
    fn rapid_selections_allow_ignition() {
        crate::tests::Harness::rapid_selection(Hotbar(2), true, false);
    }

    /// An early release cancels the queued press before either network edge exists.
    #[test]
    fn release_during_selection_wait_sends_nothing() {
        crate::tests::Harness::rapid_selection(Hotbar(2), false, true);
    }

    /// A pending main-hand selection never delays an off-hand action.
    #[test]
    fn offhand_ignores_pending_selections() {
        crate::tests::Harness::rapid_selection(HeldSlot::Offhand, false, false);
    }

    /// A new selection affects only a main-hand hold, even if both hands can now act.
    #[test]
    fn hold_follows_its_own_hand() {
        use crate::tests::Harness;
        use bevy::ecs::system::SystemState;
        use voxelith_core::{Face, HeldSlot::Offhand};
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        let pit = BlockPos(IVec3::new(4, 4, 5));
        for (code, target) in
            [("base:bolete", None), ("base:bow-drill", Some(pit))]
        {
            let hit = target.map(|pos| RayHit {
                pos,
                face: Face::Up,
            });
            for slot in [Offhand, Hotbar(0)] {
                let (mut input, terrain) = state.get_mut(world).unwrap();
                let content = &input.target.content.0;
                let stack = ItemStack::fresh(
                    content.items.id(code).unwrap(),
                    1,
                    content,
                )
                .unwrap();
                let inventory = &mut input.player.inventory;
                inventory.selected = 0;
                inventory.hotbar[0] = (slot == Hotbar(0)).then_some(stack);
                inventory.offhand = (slot == Offhand).then_some(stack);
                inventory.hotbar[1] = Some(stack);
                input.target.update(hit, &terrain);
                input.right_click(
                    hit,
                    &Harness::POSE,
                    &terrain,
                    Action::Use,
                    Some(MouseButton::Right.into()),
                );
                let hold = Hold { slot, target };
                assert_eq!(
                    input.active.progress.held,
                    Some((hold, stack, MouseButton::Right.into()))
                );
                // Give the other hand an equally useful item. Do not restart or migrate.
                if slot == Offhand {
                    input.player.inventory.selected = 1;
                } else {
                    input.player.inventory.offhand = Some(stack);
                }
                input.hold(false);
                assert_eq!(
                    input.active.progress.held,
                    Some((hold, stack, MouseButton::Right.into()))
                );
                if slot == Offhand {
                    let held = input.player.inventory.offhand.as_mut().unwrap();
                    if target.is_none() {
                        held.count += 1;
                        held.spoil = Some(2);
                        input.hold(false);
                        assert_eq!(
                            input.active.progress.held,
                            Some((hold, stack, MouseButton::Right.into()))
                        );
                        input.player.inventory.offhand = None;
                    } else {
                        held.durability = Some(2);
                    }
                } else {
                    input.player.inventory.selected = 1;
                }
                input.hold(false);
                input.hold(false);
                assert!(input.active.progress.held.is_none());
                assert_eq!(
                    world
                        .resource_mut::<Messages<HoldUse>>()
                        .drain()
                        .collect::<Vec<_>>(),
                    [HoldUse(Some(hold)), HoldUse(None)]
                );
            }
        }
    }

    /// A hold immediately after X must start once, against the stack the server will see.
    #[test]
    fn hold_waits_for_the_equipping_swap() {
        use crate::tests::Harness;
        use bevy::ecs::system::{RunSystemOnce, SystemState};
        use voxelith_core::{Face, HeldSlot::Offhand};
        use voxelith_protocol::InventorySnapshot;
        let pit = BlockPos(IVec3::new(4, 4, 5));
        for (slot, target, release, reject) in [
            (Offhand, None, false, false),
            (Hotbar(0), Some(pit), false, false),
            (Offhand, Some(pit), true, false),
            (Hotbar(0), None, false, true),
        ] {
            let mut session = Harness::click_scene();
            let world = session.0.world_mut();
            let mut state = SystemState::<(
                Interaction<'_, '_>,
                TerrainQuery<'_>,
            )>::new(world);
            let code = if target.is_some() {
                "base:bow-drill"
            } else {
                "base:bolete"
            };
            let content = &world.resource::<ClientContent>().0;
            let item =
                ItemStack::fresh(content.items.id(code).unwrap(), 1, content);
            let mut before = Inventory::default();
            if slot == Offhand {
                before.hotbar[0] = item;
            } else {
                before.offhand = item;
            }
            world.resource_mut::<ClientInventory>().inventory = before.clone();
            Harness::press_key(&mut session.0, KeyCode::KeyX);
            session.0.update();
            let world = session.0.world_mut();
            let swap = world
                .resource_mut::<Messages<InventoryRequest>>()
                .drain()
                .next()
                .unwrap();
            let after = world.resource::<ClientInventory>().inventory.clone();
            assert_eq!(after.held(slot).copied(), item);
            let hit = target.map(|pos| RayHit {
                pos,
                face: Face::Up,
            });
            let (mut input, terrain) = state.get_mut(world).unwrap();
            input.target.update(hit, &terrain);
            input.right_click(
                hit,
                &Harness::POSE,
                &terrain,
                Action::Use,
                Some(MouseButton::Right.into()),
            );
            input.hold(release);
            assert!(world.resource::<Messages<HoldUse>>().is_empty());
            world.run_system_once(UseProgress::show).unwrap();
            let ring = world
                .query_filtered::<&Node, With<UseRing>>()
                .single(world)
                .unwrap();
            assert_eq!(ring.display, Display::None);
            world.write_message(
                InventorySnapshot::builder()
                    .inventory(if reject { before } else { after })
                    .mode(GameMode::Survival)
                    .ack(swap.seq)
                    .revision(1)
                    .build(),
            );
            session.0.update();
            let world = session.0.world_mut();
            let (mut input, _) = state.get_mut(world).unwrap();
            input.hold(false);
            input.hold(false);
            input.hold(true);
            let sent = world
                .resource_mut::<Messages<HoldUse>>()
                .drain()
                .collect::<Vec<_>>();
            if release || reject {
                assert!(sent.is_empty());
            } else {
                assert_eq!(
                    sent,
                    [HoldUse(Some(Hold { slot, target })), HoldUse(None)]
                );
            }
        }
    }

    /// Two keys bound to Use cannot cancel or inherit one another's hold.
    #[test]
    fn only_the_initiating_use_key_can_release_a_hold() {
        use crate::{input::Keymap, tests::Harness};
        use bevy::{
            ecs::system::RunSystemOnce,
            input::ButtonState,
            window::{WindowEvent, WindowFocused},
        };
        let mut session = Harness::aiming_with("base:blueberry");
        let app = &mut session.0;
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("keymap.json");
        std::fs::write(
            &path,
            r#"[{"context":"world","bindings":{"g":"use"}}]"#,
        )
        .unwrap();
        app.insert_resource(Keymap::load(&path));
        let start = HoldUse(Some(Hold {
            slot: Hotbar(0),
            target: None,
        }));
        let stop = HoldUse(None);
        let frame = |app: &mut App| {
            app.update();
            app.world_mut().run_system_once(Pointer::interact).unwrap();
            app.world_mut()
                .resource_mut::<Messages<HoldUse>>()
                .drain()
                .collect::<Vec<_>>()
        };
        assert_eq!(frame(app), [start]);
        Harness::press_key(app, KeyCode::KeyG);
        assert!(frame(app).is_empty());
        Harness::release_key(app, KeyCode::KeyG);
        assert!(frame(app).is_empty());
        // Re-pressing the original button in one frame still resets the bite.
        Input::right(app, ButtonState::Released);
        Input::right(app, ButtonState::Pressed);
        assert_eq!(frame(app), [stop, start]);
        Harness::press_key(app, KeyCode::KeyG);
        assert!(frame(app).is_empty());
        Input::right(app, ButtonState::Released);
        assert_eq!(frame(app), [stop]);
        assert!(frame(app).is_empty());
        Harness::release_key(app, KeyCode::KeyG);
        Harness::press_key(app, KeyCode::KeyG);
        assert_eq!(frame(app), [start]);
        app.world_mut()
            .write_message(WindowEvent::from(WindowFocused {
                window: Entity::PLACEHOLDER,
                focused: false,
            }));
        assert_eq!(frame(app), [stop]);
    }

    /// A second use binding must not transfer a running bite to a newly usable main hand.
    #[test]
    fn another_use_binding_cannot_take_over_the_hold() {
        use crate::{input::Keymap, tests::Harness};
        use bevy::ecs::system::RunSystemOnce;
        let mut session = Harness::aiming_with("base:blueberry");
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("keymap.json");
        std::fs::write(
            &path,
            r#"[{"context":"world","bindings":{"g":"use_item"}}]"#,
        )
        .unwrap();
        session.0.insert_resource(Keymap::load(&path));
        let inventory = &mut session
            .0
            .world_mut()
            .resource_mut::<ClientInventory>()
            .inventory;
        inventory.offhand = inventory.hotbar[0].take();
        inventory.hotbar[1] = inventory.offhand;
        session.0.update();
        let world = session.0.world_mut();
        world.run_system_once(Pointer::interact).unwrap();
        let initial = world.resource::<UseProgress>().held.unwrap();
        assert_eq!(initial.0.slot, HeldSlot::Offhand);
        world.resource_mut::<Messages<HoldUse>>().clear();
        Harness::press_key(&mut session.0, KeyCode::Digit2);
        for pressed in [true, false] {
            if pressed {
                Harness::press_key(&mut session.0, KeyCode::KeyG);
            } else {
                Harness::release_key(&mut session.0, KeyCode::KeyG);
            }
            session.0.update();
            let world = session.0.world_mut();
            world.run_system_once(Pointer::interact).unwrap();
            assert_eq!(
                world.resource::<ClientInventory>().inventory.selected,
                1
            );
            assert_eq!(world.resource::<UseProgress>().held, Some(initial));
            assert!(world.resource::<Messages<HoldUse>>().is_empty());
        }
    }

    /// Two authoritative replies in a slow frame cannot conceal the removal of the food.
    #[test]
    fn an_intermediate_snapshot_ends_the_offhand_hold() {
        use crate::tests::Harness;
        use bevy::ecs::system::RunSystemOnce;
        use voxelith_protocol::InventorySnapshot;
        let mut session = Harness::aiming_with("base:blueberry");
        let inventory = &mut session
            .0
            .world_mut()
            .resource_mut::<ClientInventory>()
            .inventory;
        inventory.offhand = inventory.hotbar[0].take();
        session.0.update();
        let world = session.0.world_mut();
        world.run_system_once(Pointer::interact).unwrap();
        let (hold, food, _) = world.resource::<UseProgress>().held.unwrap();
        assert_eq!(hold.slot, HeldSlot::Offhand);
        world.resource_mut::<Messages<HoldUse>>().clear();
        for (revision, stack) in [(1, None), (2, Some(food))] {
            world.write_message(
                InventorySnapshot::builder()
                    .inventory(Inventory::builder().offhand(stack).build())
                    .mode(GameMode::Survival)
                    .ack(0)
                    .revision(revision)
                    .build(),
            );
        }
        session.0.update();
        let world = session.0.world_mut();
        world.run_system_once(Pointer::interact).unwrap();
        assert_eq!(
            world.resource::<ClientInventory>().inventory.offhand,
            Some(food)
        );
        assert!(world.resource::<UseProgress>().held.is_none());
        assert_eq!(
            world
                .resource_mut::<Messages<HoldUse>>()
                .drain()
                .collect::<Vec<_>>(),
            [HoldUse(None)]
        );
    }

    /// Intermediate changes during one input frame must end a bite even after restoration.
    #[test]
    fn two_swaps_in_one_frame_interrupt_the_hold() {
        use crate::tests::Harness;
        use bevy::ecs::system::RunSystemOnce;
        for keys in [[KeyCode::KeyX; 2], [KeyCode::Digit2, KeyCode::Digit1]] {
            let mut session = Harness::aiming_with("base:blueberry");
            session.0.update();
            let world = session.0.world_mut();
            world.run_system_once(Pointer::interact).unwrap();
            assert!(world.resource::<UseProgress>().held.is_some());
            world.resource_mut::<Messages<HoldUse>>().clear();
            for key in keys {
                Harness::press_key(&mut session.0, key);
                Harness::release_key(&mut session.0, key);
            }
            session.0.update();
            let world = session.0.world_mut();
            world.run_system_once(Pointer::interact).unwrap();
            assert!(
                world.resource::<ClientInventory>().inventory.hotbar[0]
                    .is_some()
            );
            assert!(world.resource::<UseProgress>().held.is_none());
            assert_eq!(
                world
                    .resource_mut::<Messages<HoldUse>>()
                    .drain()
                    .collect::<Vec<_>>(),
                [HoldUse(None)]
            );
        }
    }

    /// A delayed block update must neither wrap the ignition ring nor resend the start.
    #[test]
    fn ignite_hold_sends_once() {
        use crate::tests::Harness;
        use bevy::ecs::system::SystemState;
        use voxelith_core::Face;
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs(1));
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        let (mut input, terrain) = state.get_mut(world).unwrap();
        let pos = BlockPos(IVec3::new(4, 4, 5));
        let hit = Some(RayHit {
            pos,
            face: Face::Up,
        });
        let drill = input.target.content.0.items.id("base:bow-drill").unwrap();
        input.player.inventory.hotbar[0] =
            ItemStack::fresh(drill, 1, &input.target.content.0);
        input.target.update(hit, &terrain);
        input.right_click(
            hit,
            &Harness::POSE,
            &terrain,
            Action::Use,
            Some(MouseButton::Right.into()),
        );
        for second in 1..=4u8 {
            input.hold(false);
            assert!(
                (input.active.progress.elapsed - f32::from(second.min(3)))
                    .abs()
                    < f32::EPSILON
            );
        }
        input.hold(true);
        input.hold(true);
        assert!(input.active.progress.held.is_none());
        assert_eq!(
            world
                .resource_mut::<Messages<HoldUse>>()
                .drain()
                .collect::<Vec<_>>(),
            [
                HoldUse(Some(Hold {
                    slot: Hotbar(0),
                    target: Some(pos)
                })),
                HoldUse(None)
            ]
        );
    }

    /// Stop the hold once when the ray, drill, fuel or server block changes.
    #[test]
    fn ignition_cancels_without_a_release() {
        use crate::tests::Harness;
        use bevy::ecs::system::SystemState;
        use voxelith_core::Face;
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        let pos = BlockPos(IVec3::new(4, 4, 5));
        let hit = Some(RayHit {
            pos,
            face: Face::Up,
        });
        let content = &world.resource::<ClientContent>().0;
        let drill = ItemStack::fresh(
            content.items.id("base:bow-drill").unwrap(),
            1,
            content,
        )
        .unwrap();
        // An exhausted drill cannot begin a hold even on a fueled pit.
        let (mut input, terrain) = state.get_mut(world).unwrap();
        let mut exhausted = drill;
        exhausted.durability = Some(0);
        input.player.inventory.hotbar[0] = Some(exhausted);
        input.target.update(hit, &terrain);
        input.right_click(
            hit,
            &Harness::POSE,
            &terrain,
            Action::Use,
            Some(MouseButton::Right.into()),
        );
        assert!(input.active.progress.held.is_none());
        assert!(world.resource::<Messages<HoldUse>>().is_empty());
        for (target, durability, lit, fuel) in [
            (None, drill.durability, false, 120),
            (hit, Some(9), false, 120),
            (hit, drill.durability, true, 120),
            (hit, drill.durability, false, 0),
        ] {
            let (mut input, terrain) = state.get_mut(world).unwrap();
            input.player.inventory.hotbar[0] = Some(drill);
            input.target.update(hit, &terrain);
            input.right_click(
                hit,
                &Harness::POSE,
                &terrain,
                Action::Use,
                Some(MouseButton::Right.into()),
            );
            input.target.update(target, &terrain);
            if let Aim::Pit {
                lit: burning,
                replica: Some(pit),
                ..
            } = &mut *input.target.aim
            {
                *burning = lit;
                pit.fuel_minutes = fuel;
            }
            input.player.inventory.hotbar[0]
                .as_mut()
                .unwrap()
                .durability = durability;
            input.hold(false);
            input.hold(false);
            assert!(input.active.progress.held.is_none());
            assert_eq!(
                world
                    .resource_mut::<Messages<HoldUse>>()
                    .drain()
                    .collect::<Vec<_>>(),
                [
                    HoldUse(Some(Hold {
                        slot: Hotbar(0),
                        target: Some(pos)
                    })),
                    HoldUse(None)
                ]
            );
        }
    }

    /// Repeated bites advance only the local ring until a single release stops the server.
    #[test]
    fn continuous_eating_sends_only_edges() {
        use crate::tests::Harness;
        use bevy::ecs::system::SystemState;
        let mut session = Harness::bundled(None);
        session.0.update();
        let world = session.0.world_mut();
        world.init_resource::<Aim>();
        world.init_resource::<MiningProgress>();
        world.init_resource::<UseProgress>();
        world
            .resource_mut::<Time>()
            .advance_by(FoodDef::BITE_DURATION / 4);
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        let (mut input, terrain) = state.get_mut(world).unwrap();
        let item = input.target.content.0.items.id("base:blueberry").unwrap();
        input.player.inventory.hotbar[0] =
            ItemStack::fresh(item, 5, &input.target.content.0);
        input.right_click(
            None,
            &Harness::POSE,
            &terrain,
            Action::Use,
            Some(MouseButton::Right.into()),
        );
        for frame in 1..=13u8 {
            input.hold(false);
            let expected = FoodDef::BITE_DURATION.as_secs_f32()
                * f32::from(frame % 4)
                / 4.;
            assert!(
                (input.active.progress.elapsed - expected).abs() < f32::EPSILON
            );
        }
        input.hold(true);
        input.hold(true);
        assert_eq!(
            world
                .resource_mut::<Messages<HoldUse>>()
                .drain()
                .map(|m| m.0)
                .collect::<Vec<_>>(),
            [
                Some(Hold {
                    slot: Hotbar(0),
                    target: None
                }),
                None
            ]
        );
    }

    /// Advancing a bite should repaint the gradient without invalidating slot layout.
    #[test]
    fn eating_animation_keeps_layout_clean() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let ring = world
            .spawn((UseRing, Node::default(), UseProgress::gradient()))
            .id();
        world.insert_resource(UseProgress {
            held: Some((
                Hold {
                    slot: Hotbar(2),
                    target: None,
                },
                ItemStack::builder().item(ItemId(1)).count(1).build(),
                // The same ring follows either binding.
                MouseButton::Right.into(),
            )),
            // This fixture exercises an already acknowledged bite.
            waiting: false,
            elapsed: 0.,
        });
        world.run_system_once(UseProgress::show).unwrap();
        assert_eq!(world.get::<Node>(ring).unwrap().display, Display::Flex);
        world.clear_trackers();
        world.resource_mut::<UseProgress>().elapsed = 0.5;
        world.run_system_once(UseProgress::show).unwrap();
        let ring = world.entity(ring);
        assert!(!ring.get_ref::<Node>().unwrap().is_changed());
        assert!(ring.get_ref::<BorderGradient>().unwrap().is_changed());
    }
}
