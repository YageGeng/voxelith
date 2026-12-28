//! Bind a sustained bite, ignition, throw or batch of work to its original press, item and hand.
use std::time::Duration;

use bevy::{ecs::system::SystemParam, prelude::*};
use voxelith_core::{BowDef, Gear, HeldSlot, Inventory, ItemStack, UseAction};
use voxelith_protocol::{Hold, HoldUse};
use voxelith_server::ServerPlugin;

use super::Interaction;
use crate::{ClientContent, ClientInventory, avatar::Side, input::Key};

/// One press of a use key, bound to the hand and the stack it started with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct UsePress {
    pub(super) slot: HeldSlot,
    pub(super) action: UseAction,
    // Two keys may share one action, but only the key that started the hold can end it.
    pub(super) key: Key,
}

impl From<UsePress> for Hold {
    /// Send only the hand and optional target so the server validates its own stack.
    fn from(press: UsePress) -> Self {
        Self {
            slot: press.slot,
            target: match press.action {
                // The server looks for the arrow and the animal itself.
                UseAction::Eat(_)
                | UseAction::Throw(_)
                | UseAction::Draw(_)
                | UseAction::Butcher(_)
                | UseAction::Tether(_)
                | UseAction::Milk(_)
                | UseAction::Fish(_) => None,
                UseAction::Ignite { pos, .. }
                | UseAction::Process { pos, .. } => Some(pos),
            },
        }
    }
}

/// Track only the locally predicted hold, never consume a stack before the server does.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum UseProgress {
    #[default]
    Idle,
    /// The server has yet to acknowledge the edits that filled this hand.
    Waiting(UsePress),
    /// The start is sent. The number counts seconds since then, within one bite.
    Running(UsePress, f32),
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
        if let UseProgress::Waiting(press) = *self.progress
            && !player.awaiting_stack(press.slot)
        {
            *self.progress = UseProgress::Running(press, 0.);
            self.requests.write(HoldUse::Start(press.into()));
        }
    }

    /// Stop once, even when a swap, loss of focus and button release coincide. Only a real
    /// release may shoot, so everything else has to be a cancellation.
    pub(super) fn stop(&mut self, end: HoldUse) {
        // A release while inventory edits are pending needs no network message.
        if matches!(*self.progress, UseProgress::Running(..)) {
            self.requests.write(end);
        }
        self.progress.set_if_neq(UseProgress::Idle);
    }

    /// Match the server's original hand after every edit, including two swaps in one frame.
    pub(crate) fn check_hand(&mut self, inventory: &Inventory) {
        if let Some(press) = self.progress.press()
            && !inventory.still_holds(press.slot, press.action)
        {
            self.stop(HoldUse::Cancel);
        }
    }

    /// Keep a bow drawn that was quicker in the hand again than the news of its last shot,
    /// which has worn it down by one use, and a rod likewise after a catch. Nothing else that
    /// wears them down counts.
    pub(crate) fn follow_shot(&mut self, player: &mut ClientInventory) {
        let Some((from, before)) = player.shot else {
            return;
        };
        let Some(held) = player.inventory.held(from).filter(|held| {
            // The mark of the shot is one use less on the very same thing.
            let worn = before.durability.and_then(|left| left.checked_sub(1));
            **held
                == ItemStack {
                    durability: worn,
                    ..before
                }
        }) else {
            return;
        };
        player.shot = None;
        if let UseProgress::Waiting(press) | UseProgress::Running(press, _) =
            &mut *self.progress
            && press.slot == from
            && let UseAction::Draw(tool) | UseAction::Fish(tool) =
                &mut press.action
            && *tool == before
        {
            *tool = *held;
        }
    }

    /// Preserve an intermediate change even when the hotbar coalesces multiple wheel events.
    pub(crate) fn check_selection(&mut self, selected: u8) {
        if let Some(press) = self.progress.press()
            && let HeldSlot::Hotbar(original) = press.slot
            && selected != original
        {
            self.stop(HoldUse::Cancel);
        }
    }
}

#[derive(Component)]
pub(super) struct UseRing;

impl UseProgress {
    /// Keep the same key and hand bound while waiting for inventory edits and during use.
    pub(super) fn press(&self) -> Option<UsePress> {
        match *self {
            Self::Idle => None,
            Self::Waiting(press) | Self::Running(press, _) => Some(press),
        }
    }

    /// Tell whether this hand has put its item away to pull a string.
    pub(crate) fn hides(&self, side: Side) -> bool {
        matches!(self, Self::Running(press, _)
            if matches!(press.action, UseAction::Draw(_))
                && side == Side::from(press.slot).other())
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
        content: Res<'_, ClientContent>,
        ring: Single<'_, '_, (&mut Node, &mut BorderGradient), With<UseRing>>,
    ) {
        use crate::ui::Slot;
        let (mut ring, mut border) = ring.into_inner();
        let Self::Running(press, elapsed) = *progress else {
            if ring.display != Display::None {
                ring.display = Display::None;
            }
            return;
        };
        // Anchor the ring to the hand that began the hold, independent of selection.
        let left = px(match press.slot {
            HeldSlot::Hotbar(index) => f32::from(index) * Slot::PITCH,
            // Nobody can hold on to the basket on the back.
            HeldSlot::Offhand | HeldSlot::Basket => {
                crate::hud::Hud::OFFHAND_LEFT
            },
        });
        if ring.display != Display::Flex || ring.left != left {
            ring.display = Display::Flex;
            ring.left = left;
        }
        // A bow is ready once it is fully drawn, however long it stays so.
        let share = match press.action {
            UseAction::Draw(bow) => match bow.usable_gear(&content.0.items) {
                Some(Gear::Bow { bow, .. }) => {
                    bow.power(Duration::from_secs_f32(elapsed))
                },
                _ => 0.,
            },
            action => elapsed / action.duration().as_secs_f32(),
        };
        let angle = std::f32::consts::TAU * share;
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
    /// Permit eating before the first vitals packet reaches the client.
    pub(super) fn can_eat(&self) -> bool {
        self.local
            .meters
            .as_ref()
            .is_none_or(|vitals| vitals.can_eat(self.player.mode))
    }

    /// Stop at this end or on invalid input, and cycle the ring only for repeated bites and
    /// batches.
    pub(super) fn hold(&mut self, end: Option<HoldUse>) {
        for stop in self.pressed.stops.read() {
            if stop.crowded {
                self.notice.say("station.crowded");
            }
            // shortcut: a new press with the same hand at the same place ends as well, if it
            // overtakes the news. Number the presses once servers are far away.
            if let UseProgress::Running(press, _) =
                *self.pressed.active.progress
                && Hold::from(press) == stop.hold
            {
                self.pressed.active.stop(HoldUse::Cancel);
            }
        }
        // Revalidate the original slot on corrections as well as local predictions.
        self.pressed.active.check_hand(&self.player.inventory);
        let Some(press) = self.pressed.active.progress.press() else {
            return;
        };
        let valid = match press.action {
            UseAction::Eat(_) => self.can_eat(),
            // Only the server knows whether the line still holds.
            UseAction::Throw(_) | UseAction::Fish(_) => true,
            // The last arrow can be on its way when the string is already back in the hand.
            action @ UseAction::Draw(_) => {
                let items = &self.target.content.0.items;
                self.player.inventory.feeds(action, items)
            },
            // A carcass goes away once it is cut up, and that ends the work.
            action @ (UseAction::Butcher(_)
            | UseAction::Tether(_)
            | UseAction::Milk(_)) => {
                let animal = self.target.aim.subject(action);
                // Another one takes the whole time again, as for the server.
                if *self.pressed.animal != animal
                    && let UseProgress::Running(_, elapsed) =
                        &mut *self.pressed.active.progress
                {
                    *elapsed = 0.;
                }
                *self.pressed.animal = animal;
                animal.is_some()
            },
            UseAction::Ignite { pos, drill } => {
                self.target.can_ignite(pos, &drill)
            },
            UseAction::Process { pos, process, .. } => {
                let held = self.player.inventory.held(press.slot);
                held.is_some_and(|held| {
                    self.target.can_process(pos, process, held)
                })
            },
        };
        let end = end.or((!valid).then_some(HoldUse::Cancel));
        if let Some(end) = end {
            if end == HoldUse::Release
                && let UseProgress::Running(press, held) =
                    *self.pressed.active.progress
            {
                // The server shoots nothing off a string that has hardly moved. It counts
                // whole ticks, so it can have seen one more of them than this frame.
                let held = Duration::from_secs_f32(held)
                    + self.time.delta()
                    + ServerPlugin::TICK;
                match press.action {
                    UseAction::Draw(bow) if held >= BowDef::SHORTEST => {
                        self.player.shot = Some((press.slot, bow));
                    },
                    // Only the server knows whether there is a fish on the line.
                    UseAction::Fish(rod) => {
                        self.player.shot = Some((press.slot, rod));
                    },
                    _ => {},
                }
            }
            self.pressed.active.stop(end);
        } else if let UseProgress::Running(_, elapsed) =
            *self.pressed.active.progress
        {
            let next = elapsed + self.time.delta_secs();
            let duration = press.action.duration().as_secs_f32();
            // Ignition is a single action even if the server response is delayed.
            let elapsed = match press.action {
                UseAction::Eat(_) | UseAction::Process { .. } => {
                    next % duration
                },
                UseAction::Ignite { .. }
                | UseAction::Throw(_)
                | UseAction::Draw(_)
                | UseAction::Butcher(_)
                | UseAction::Tether(_)
                | UseAction::Milk(_)
                | UseAction::Fish(_) => next.min(duration),
            };
            *self.pressed.active.progress =
                UseProgress::Running(press, elapsed);
        } else {
            // Validate the original target and button before a late acknowledgement starts use.
            self.pressed.active.start_when_ready(&self.player);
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
        tests::Harness,
    };
    use bevy::ecs::system::{RunSystemOnce, SystemState};
    use voxelith_core::{
        BlockPos, Face, FireState, FoodDef, GameMode, HeldSlot::Hotbar, ItemId,
        RayHit, Vitals,
    };
    use voxelith_protocol::{InventoryRequest, InventorySnapshot};

    impl UseProgress {
        /// Draw a new bow in the main hand.
        pub(crate) fn drawn(session: &Harness) -> Self {
            let content = &session.0.world().resource::<ClientContent>().0;
            let bow = content.items.id("base:simple-bow").unwrap();
            let bow = ItemStack::fresh(bow, 1, content).unwrap();
            let press = UsePress {
                slot: Hotbar(0),
                action: UseAction::Draw(bow),
                key: MouseButton::Right.into(),
            };
            Self::Running(press, 0.2)
        }
    }

    impl crate::tests::Harness {
        /// Deliver two selections and a held press before a single server tick.
        fn rapid_selection(slot: HeldSlot, ignite: bool, release: bool) {
            use bevy::input::ButtonState;
            use voxelith_server::{ChunkMap, PlayerInventory, PlayerVitals};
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
            life.vitals = Vitals::fresh().respawned();
            let mut local = app.world_mut().resource_mut::<ClientInventory>();
            local.inventory = inventory;
            local.mode = GameMode::Survival;
            app.world_mut()
                .resource_mut::<crate::vitals::LocalVitals>()
                .meters = Some(Vitals::fresh().respawned());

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
                    assert!(
                        life.vitals.satiety
                            > Vitals::fresh().respawned().satiety
                    );
                }
                assert_eq!(early, usize::from(slot == HeldSlot::Offhand));
                assert_eq!(
                    sent,
                    [HoldUse::Start(Hold {
                        slot,
                        target: ignite.then_some(pos)
                    })]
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
                    &Harness::pose(),
                    &terrain,
                    Action::Use,
                    Some(MouseButton::Right.into()),
                );
                let hold = Hold { slot, target };
                let press = UsePress {
                    slot,
                    action: match target {
                        Some(pos) => UseAction::Ignite { pos, drill: stack },
                        None => UseAction::Eat(stack.item),
                    },
                    key: MouseButton::Right.into(),
                };
                assert_eq!(input.pressed.active.progress.press(), Some(press));
                // Give the other hand an equally useful item. Do not restart or migrate.
                if slot == Offhand {
                    input.player.inventory.selected = 1;
                } else {
                    input.player.inventory.offhand = Some(stack);
                }
                input.hold(None);
                assert_eq!(input.pressed.active.progress.press(), Some(press));
                if slot == Offhand {
                    let held = input.player.inventory.offhand.as_mut().unwrap();
                    if target.is_none() {
                        held.count += 1;
                        held.spoil = Some(2);
                        input.hold(None);
                        assert_eq!(
                            input.pressed.active.progress.press(),
                            Some(press)
                        );
                        input.player.inventory.offhand = None;
                    } else {
                        held.durability = Some(2);
                    }
                } else {
                    input.player.inventory.selected = 1;
                }
                input.hold(None);
                input.hold(None);
                assert_eq!(*input.pressed.active.progress, UseProgress::Idle);
                assert_eq!(
                    world
                        .resource_mut::<Messages<HoldUse>>()
                        .drain()
                        .collect::<Vec<_>>(),
                    [HoldUse::Start(hold), HoldUse::Cancel]
                );
            }
        }
    }

    /// A hold immediately after X must start once, against the stack the server will see.
    #[test]
    fn hold_waits_for_the_equipping_swap() {
        use voxelith_core::{Face, HeldSlot::Offhand};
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
                &Harness::pose(),
                &terrain,
                Action::Use,
                Some(MouseButton::Right.into()),
            );
            input.hold(release.then_some(HoldUse::Release));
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
                    .build(),
            );
            session.0.update();
            let world = session.0.world_mut();
            let (mut input, _) = state.get_mut(world).unwrap();
            input.hold(None);
            input.hold(None);
            input.hold(Some(HoldUse::Release));
            let sent = world
                .resource_mut::<Messages<HoldUse>>()
                .drain()
                .collect::<Vec<_>>();
            if release || reject {
                assert!(sent.is_empty());
            } else {
                assert_eq!(
                    sent,
                    [HoldUse::Start(Hold { slot, target }), HoldUse::Release]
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
        let start = HoldUse::Start(Hold {
            slot: Hotbar(0),
            target: None,
        });
        let stop = HoldUse::Release;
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
        assert_eq!(frame(app), [HoldUse::Cancel]);
    }

    /// Menus, other windows, views and items relax a string. Only the button shoots.
    #[test]
    fn only_a_released_button_shoots() {
        use bevy::{
            input::ButtonState,
            window::{WindowEvent, WindowFocused},
        };
        let tap = |app: &mut App, key| {
            Harness::press_key(app, key);
            Harness::release_key(app, key);
        };
        for cause in ["button", "bag", "view", "window", "slots", "drop"] {
            let mut session = Harness::aiming_with("base:simple-bow");
            let app = &mut session.0;
            let world = app.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let arrow = content.items.id("base:arrow").unwrap();
            let arrows = ItemStack::fresh(arrow, 4, content);
            let mut player = world.resource_mut::<ClientInventory>();
            player.inventory.backpack[0] = arrows;
            // The pointer may only act on the presses of its own frame.
            let frame = |app: &mut App| {
                app.update();
                app.world_mut().run_system_once(Pointer::interact).unwrap();
                app.world_mut()
                    .resource_mut::<Messages<HoldUse>>()
                    .drain()
                    .collect::<Vec<_>>()
            };
            let slot = Hotbar(0);
            let start = HoldUse::Start(Hold { slot, target: None });
            assert_eq!(frame(app), [start], "{cause}");
            assert!(frame(app).is_empty(), "{cause}");
            match cause {
                "button" => Input::right(app, ButtonState::Released),
                "bag" => tap(app, KeyCode::KeyE),
                // Back first, which keeps the string, and front afterwards.
                "view" => {
                    tap(app, KeyCode::F5);
                    assert!(frame(app).is_empty());
                    tap(app, KeyCode::F5);
                },
                "window" => {
                    app.world_mut().write_message(WindowEvent::from(
                        WindowFocused {
                            window: Entity::PLACEHOLDER,
                            focused: false,
                        },
                    ));
                },
                "slots" => {
                    tap(app, KeyCode::Digit2);
                    tap(app, KeyCode::Digit1);
                },
                _ => tap(app, KeyCode::KeyQ),
            }
            let end = if cause == "button" {
                HoldUse::Release
            } else {
                HoldUse::Cancel
            };
            assert_eq!(frame(app), [end], "{cause}");
        }
    }

    /// The news of the last shot changes the bow, and a quick next draw goes on with it.
    /// Another bow ends the draw.
    #[test]
    fn a_quick_draw_outlasts_the_last_shot() {
        for (worn, shot, arrows, goes_on) in [
            (0, true, 1, true),
            (1, true, 1, true),
            (2, true, 1, false),
            // Another bow of the same kind is no bow after a shot.
            (1, false, 1, false),
            // The shot has taken the last arrow.
            (1, true, 0, false),
        ] {
            let mut session = Harness::aiming_with("base:simple-bow");
            let world = session.0.world_mut();
            let bow = world.resource::<ClientInventory>().inventory.hotbar[0];
            *world.resource_mut::<UseProgress>() = UseProgress::Running(
                UsePress {
                    slot: Hotbar(0),
                    action: UseAction::Draw(bow.unwrap()),
                    key: MouseButton::Right.into(),
                },
                0.2,
            );
            let content = &world.resource::<ClientContent>().0;
            let arrow = content.items.id("base:arrow").unwrap();
            let arrows =
                ItemStack::fresh(arrow, arrows, content).filter(|_| arrows > 0);
            let mut player = world.resource_mut::<ClientInventory>();
            player.shot = bow.filter(|_| shot).map(|bow| (Hotbar(0), bow));
            let mut inventory = player.inventory.clone();
            inventory.backpack[0] = arrows;
            let left = &mut inventory.hotbar[0].as_mut().unwrap().durability;
            *left = left.map(|left| left - worn);
            let bow = inventory.hotbar[0].unwrap();
            world.write_message(
                InventorySnapshot::builder()
                    .ack(0)
                    .inventory(inventory)
                    .mode(GameMode::Survival)
                    .build(),
            );
            session.0.update();
            // The missing arrow shows when the hand looks into the bags. The other cases do
            // not go that far, for the pressed button would start another draw.
            if arrows.is_none() {
                let world = session.0.world_mut();
                world.run_system_once(Pointer::interact).unwrap();
            }
            let progress = *session.0.world().resource::<UseProgress>();
            let action = progress.press().map(|press| press.action);
            let expected = goes_on.then_some(UseAction::Draw(bow));
            assert_eq!(action, expected, "worn by {worn}, {shot}");
        }
    }

    /// The next cast can be quicker than the news of the last catch, which has worn the rod.
    #[test]
    fn a_quick_cast_outlasts_the_last_catch() {
        let mut session = Harness::aiming_with("base:fishing-rod");
        let world = session.0.world_mut();
        let rod = world.resource::<ClientInventory>().inventory.hotbar[0];
        let rod = rod.unwrap();
        let running = |rod| {
            let press = UsePress {
                slot: Hotbar(0),
                action: UseAction::Fish(rod),
                key: MouseButton::Right.into(),
            };
            UseProgress::Running(press, 0.2)
        };
        *world.resource_mut::<UseProgress>() = running(rod);
        world
            .run_system_once(|mut input: Interaction<'_, '_>| {
                input.hold(Some(HoldUse::Release));
            })
            .unwrap();
        *world.resource_mut::<UseProgress>() = running(rod);
        let player = world.resource::<ClientInventory>();
        let mut inventory = player.inventory.clone();
        let worn = ItemStack {
            durability: rod.durability.map(|left| left - 1),
            ..rod
        };
        inventory.hotbar[0] = Some(worn);
        world.write_message(
            InventorySnapshot::builder()
                .ack(0)
                .inventory(inventory)
                .mode(GameMode::Survival)
                .build(),
        );
        session.0.update();
        let progress = *session.0.world().resource::<UseProgress>();
        let action = progress.press().map(|press| press.action);
        assert_eq!(action, Some(UseAction::Fish(worn)));
    }

    /// A string that has hardly moved shoots nothing, so no news of a shot will come.
    #[test]
    fn only_a_real_draw_waits_for_its_shot() {
        for (held, shoots) in [(0.2, false), (0.26, true), (0.4, true)] {
            let mut session = Harness::aiming_with("base:simple-bow");
            let world = session.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let arrow = content.items.id("base:arrow").unwrap();
            let arrows = ItemStack::fresh(arrow, 4, content);
            let mut player = world.resource_mut::<ClientInventory>();
            player.inventory.backpack[0] = arrows;
            let bow = player.inventory.hotbar[0].unwrap();
            let press = UsePress {
                slot: Hotbar(0),
                action: UseAction::Draw(bow),
                key: MouseButton::Right.into(),
            };
            *world.resource_mut::<UseProgress>() =
                UseProgress::Running(press, held);
            world
                .run_system_once(|mut input: Interaction<'_, '_>| {
                    input.hold(Some(HoldUse::Release));
                })
                .unwrap();
            let shot = world.resource::<ClientInventory>().shot;
            assert_eq!(shot, shoots.then_some((Hotbar(0), bow)), "{held}");
        }
    }

    /// A knife that moves on to another carcass starts from the beginning.
    #[test]
    fn another_carcass_takes_the_whole_time() {
        use voxelith_core::Sex;
        use voxelith_protocol::{AnimalAct, AnimalLook, AnimalPose};
        let mut session = Harness::aiming_with("base:stone-knife");
        session.0.update();
        let world = session.0.world_mut();
        // In front of the eye, one to the south and one a little to the east of it.
        let carcasses = [9.5, 11.].map(|x| {
            let look = AnimalLook {
                species: "base:rabbit".into(),
                sex: Sex::Male,
                grown: true,
            };
            let position = bevy::math::DVec3::new(x, 4.4, 9.5);
            let pose = AnimalPose { position, yaw: 0. };
            world.spawn((look, pose, AnimalAct::Dead)).id()
        });
        let time = |world: &World| match *world.resource::<UseProgress>() {
            UseProgress::Running(_, elapsed) => Some(elapsed),
            _ => None,
        };
        let aim = |world: &mut World, yaw: f32| {
            world
                .resource_mut::<Time>()
                .advance_by(Duration::from_secs(1));
            world.resource_mut::<crate::Motion>().pose.yaw = yaw;
            world.run_system_cached(Pointer::interact).unwrap();
            world.resource::<Aim>().sighted().map(|it| it.entity)
        };
        assert_eq!(aim(world, 0.), Some(carcasses[0]));
        assert_eq!(time(world), Some(0.));
        aim(world, 0.);
        assert_eq!(time(world), Some(1.));
        assert_eq!(aim(world, -0.644), Some(carcasses[1]));
        assert_eq!(time(world), Some(1.));
        // Without any carcass the work ends.
        assert_eq!(aim(world, 1.5), None);
        assert_eq!(time(world), None);
    }

    /// A second use binding must not transfer a running bite to a newly usable main hand.
    #[test]
    fn another_use_binding_cannot_take_over_the_hold() {
        use crate::{input::Keymap, tests::Harness};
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
        let initial = world.resource::<UseProgress>().press().unwrap();
        assert_eq!(initial.slot, HeldSlot::Offhand);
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
            assert_eq!(world.resource::<UseProgress>().press(), Some(initial));
            assert!(world.resource::<Messages<HoldUse>>().is_empty());
        }
    }

    /// Two authoritative replies in a slow frame cannot conceal the removal of the food.
    #[test]
    fn an_intermediate_snapshot_ends_the_offhand_hold() {
        let mut session = Harness::aiming_with("base:blueberry");
        let inventory = &mut session
            .0
            .world_mut()
            .resource_mut::<ClientInventory>()
            .inventory;
        inventory.offhand = inventory.hotbar[0].take();
        // Eating binds the item ID, so keep the full stack for the restoring snapshot.
        let food = inventory.offhand.unwrap();
        session.0.update();
        let world = session.0.world_mut();
        world.run_system_once(Pointer::interact).unwrap();
        let press = world.resource::<UseProgress>().press().unwrap();
        assert_eq!(press.slot, HeldSlot::Offhand);
        assert_eq!(press.action, UseAction::Eat(food.item));
        world.resource_mut::<Messages<HoldUse>>().clear();
        // Equal acknowledgements can still carry distinct hand states in order.
        for stack in [None, Some(food)] {
            world.write_message(
                InventorySnapshot::builder()
                    .inventory(Inventory::builder().offhand(stack).build())
                    .mode(GameMode::Survival)
                    .ack(0)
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
        assert_eq!(*world.resource::<UseProgress>(), UseProgress::Idle);
        assert_eq!(
            world
                .resource_mut::<Messages<HoldUse>>()
                .drain()
                .collect::<Vec<_>>(),
            [HoldUse::Cancel]
        );
    }

    /// Intermediate changes during one input frame must end a bite even after restoration.
    #[test]
    fn two_swaps_in_one_frame_interrupt_the_hold() {
        for keys in [[KeyCode::KeyX; 2], [KeyCode::Digit2, KeyCode::Digit1]] {
            let mut session = Harness::aiming_with("base:blueberry");
            session.0.update();
            let world = session.0.world_mut();
            world.run_system_once(Pointer::interact).unwrap();
            assert!(world.resource::<UseProgress>().press().is_some());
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
            assert_eq!(*world.resource::<UseProgress>(), UseProgress::Idle);
            assert_eq!(
                world
                    .resource_mut::<Messages<HoldUse>>()
                    .drain()
                    .collect::<Vec<_>>(),
                [HoldUse::Cancel]
            );
        }
    }

    /// A delayed block update must neither wrap the ignition ring nor resend the start.
    #[test]
    fn ignite_hold_sends_once() {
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
            &Harness::pose(),
            &terrain,
            Action::Use,
            Some(MouseButton::Right.into()),
        );
        for second in 1..=4u8 {
            input.hold(None);
            assert!(matches!(
                *input.pressed.active.progress,
                UseProgress::Running(_, elapsed)
                    if (elapsed - f32::from(second.min(3))).abs() < f32::EPSILON
            ));
        }
        input.hold(Some(HoldUse::Release));
        input.hold(Some(HoldUse::Release));
        assert_eq!(*input.pressed.active.progress, UseProgress::Idle);
        assert_eq!(
            world
                .resource_mut::<Messages<HoldUse>>()
                .drain()
                .collect::<Vec<_>>(),
            [
                HoldUse::Start(Hold {
                    slot: Hotbar(0),
                    target: Some(pos)
                }),
                HoldUse::Release
            ]
        );
    }

    /// Stop the hold once when the ray, drill, fuel or server block changes.
    #[test]
    fn ignition_cancels_without_a_release() {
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
            &Harness::pose(),
            &terrain,
            Action::Use,
            Some(MouseButton::Right.into()),
        );
        assert_eq!(*input.pressed.active.progress, UseProgress::Idle);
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
                &Harness::pose(),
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
            input.hold(None);
            input.hold(None);
            assert_eq!(*input.pressed.active.progress, UseProgress::Idle);
            assert_eq!(
                world
                    .resource_mut::<Messages<HoldUse>>()
                    .drain()
                    .collect::<Vec<_>>(),
                [
                    HoldUse::Start(Hold {
                        slot: Hotbar(0),
                        target: Some(pos)
                    }),
                    HoldUse::Cancel
                ]
            );
        }
    }

    /// A drill on a finished kiln starts once and stops as soon as it cannot light it.
    #[test]
    fn kiln_ignition_ends_with_its_kiln() {
        use voxelith_core::KilnStep;
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        let at = |x| {
            Some(RayHit {
                pos: BlockPos(IVec3::new(x, 4, 5)),
                face: Face::Up,
            })
        };
        // The aim stays, moves to a pit or another kiln, or meets a kiln that burns by now.
        for (next, lit, stops) in [
            (21, false, false),
            (4, false, true),
            (23, false, true),
            (21, true, true),
        ] {
            let (mut input, terrain) = state.get_mut(world).unwrap();
            let content = &input.target.content.0;
            let drill = content.items.id("base:bow-drill").unwrap();
            let drill = ItemStack::fresh(drill, 1, content);
            input.player.inventory.hotbar[0] = drill;
            input.target.update(at(21), &terrain);
            input.right_click(
                at(21),
                &Harness::pose(),
                &terrain,
                Action::Use,
                Some(MouseButton::Right.into()),
            );
            input.hold(None);
            input.target.update(at(next), &terrain);
            if lit && let Aim::Kiln { step, .. } = &mut *input.target.aim {
                *step = KilnStep::Wait;
            }
            input.hold(None);
            input.hold(None);
            assert_eq!(
                *input.pressed.active.progress == UseProgress::Idle,
                stops,
                "x={next}, lit={lit}"
            );
            input.pressed.active.stop(HoldUse::Cancel);
            let mut sent = world.resource_mut::<Messages<HoldUse>>();
            let start = Hold {
                slot: Hotbar(0),
                target: at(21).map(|hit| hit.pos),
            };
            assert_eq!(
                sent.drain().collect::<Vec<_>>(),
                [HoldUse::Start(start), HoldUse::Cancel]
            );
        }
    }

    /// Grinding goes on batch by batch, and stops once with the last whole batch or when
    /// the crosshair leaves.
    #[test]
    fn work_ends_with_its_batches() {
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        let at = |x| {
            Some(RayHit {
                pos: BlockPos(IVec3::new(x, 4, 5)),
                face: Face::Up,
            })
        };
        for (next, left, stops) in
            [(31, 4, false), (31, 2, false), (31, 1, true), (9, 4, true)]
        {
            let (mut input, terrain) = state.get_mut(world).unwrap();
            let content = &input.target.content.0;
            let grain = content.items.id("base:grain").unwrap();
            let grain = |count| ItemStack::fresh(grain, count, content);
            let (start, after) = (grain(4), grain(left));
            input.player.inventory.hotbar[0] = start;
            input.target.update(at(31), &terrain);
            input.right_click(
                at(31),
                &Harness::pose(),
                &terrain,
                Action::Use,
                Some(MouseButton::Right.into()),
            );
            input.hold(None);
            input.player.inventory.hotbar[0] = after;
            input.target.update(at(next), &terrain);
            input.hold(None);
            input.hold(None);
            assert_eq!(
                *input.pressed.active.progress == UseProgress::Idle,
                stops,
                "x={next}, left={left}"
            );
            input.pressed.active.stop(HoldUse::Cancel);
            let mut sent = world.resource_mut::<Messages<HoldUse>>();
            let start = Hold {
                slot: Hotbar(0),
                target: at(31).map(|hit| hit.pos),
            };
            assert_eq!(
                sent.drain().collect::<Vec<_>>(),
                [HoldUse::Start(start), HoldUse::Cancel]
            );
        }
    }

    /// Repeated bites advance only the local ring until a single release stops the server.
    #[test]
    fn continuous_eating_sends_only_edges() {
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
            &Harness::pose(),
            &terrain,
            Action::Use,
            Some(MouseButton::Right.into()),
        );
        for frame in 1..=13u8 {
            input.hold(None);
            let expected = FoodDef::BITE_DURATION.as_secs_f32()
                * f32::from(frame % 4)
                / 4.;
            assert!(matches!(
                *input.pressed.active.progress,
                UseProgress::Running(_, elapsed)
                    if (elapsed - expected).abs() < f32::EPSILON
            ));
        }
        input.hold(Some(HoldUse::Release));
        input.hold(Some(HoldUse::Release));
        assert_eq!(
            world
                .resource_mut::<Messages<HoldUse>>()
                .drain()
                .collect::<Vec<_>>(),
            [
                HoldUse::Start(Hold {
                    slot: Hotbar(0),
                    target: None
                }),
                HoldUse::Release
            ]
        );
    }

    /// Advancing a bite should repaint the gradient without invalidating slot layout.
    #[test]
    fn eating_animation_keeps_layout_clean() {
        let mut world = World::new();
        let ring = world
            .spawn((UseRing, Node::default(), UseProgress::gradient()))
            .id();
        let press = UsePress {
            slot: Hotbar(2),
            action: UseAction::Eat(ItemId(1)),
            // The same ring follows either binding.
            key: MouseButton::Right.into(),
        };
        world.insert_resource(UseProgress::Running(press, 0.));
        world.insert_resource(ClientContent(Harness::layer_content()));
        world.run_system_once(UseProgress::show).unwrap();
        assert_eq!(world.get::<Node>(ring).unwrap().display, Display::Flex);
        world.clear_trackers();
        *world.resource_mut::<UseProgress>() = UseProgress::Running(press, 0.5);
        world.run_system_once(UseProgress::show).unwrap();
        let ring = world.entity(ring);
        assert!(!ring.get_ref::<Node>().unwrap().is_changed());
        assert!(ring.get_ref::<BorderGradient>().unwrap().is_changed());
    }
}
