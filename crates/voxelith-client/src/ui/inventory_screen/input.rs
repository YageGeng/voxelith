//! Replay the input of a frame over the open panel.
use std::num::NonZeroU16;

use bevy::{
    ecs::system::SystemParam,
    input::mouse::MouseScrollUnit,
    prelude::*,
    ui::{CalculatedClip, RelativeCursorPosition, UiGlobalTransform},
};
use voxelith_core::{
    Bargain, BlockPos, ClickButton, GameMode, HeldSlot, InventoryAction,
    ItemId, SlotRef,
};

use voxelith_protocol::TradeRequest;

use super::{
    Catalog, Frame, Slot, SpreadPreview,
    catalog::CatalogBar,
    gesture::{Cells, MenuMouse, Pointed},
    trade::{Desk, OnOffer},
};
use crate::{
    Paused,
    input::{Action, Fact, Input, Key, Keymap, Modifiers, Signal, Wheel},
    inventory::Actions,
};

/// How the player leaves the open screen.
pub(super) enum Ending {
    Closed,
    /// With a click on this shape.
    Chosen(ItemId),
}

/// Pointer input over the open panel, with the geometry it lands on.
#[derive(SystemParam)]
pub(super) struct ScreenInput<'w, 's> {
    window: Single<'w, 's, &'static Window>,
    keymap: Res<'w, Keymap>,
    input: Res<'w, Input>,
    paused: Res<'w, Paused>,
    // Double clicks follow the wall clock even while the game time is scaled.
    time: Res<'w, Time<Real>>,
    panels: Query<
        'w,
        's,
        (&'static ComputedNode, &'static UiGlobalTransform),
        With<Frame>,
    >,
    scrollbar: Single<
        'w,
        's,
        (
            &'static ComputedNode,
            &'static UiGlobalTransform,
            &'static Visibility,
        ),
        With<CatalogBar>,
    >,
    catalog: Single<
        'w,
        's,
        (
            &'static mut ScrollPosition,
            &'static ComputedNode,
            &'static UiGlobalTransform,
        ),
        With<Catalog>,
    >,
    slots: Query<
        'w,
        's,
        (
            &'static Slot,
            &'static ComputedNode,
            &'static UiGlobalTransform,
            Option<&'static CalculatedClip>,
        ),
        // The hotbar outside the panel has no pointer hit testing.
        With<RelativeCursorPosition>,
    >,
    preview: ResMut<'w, SpreadPreview>,
    /// The number of cells in the current preview.
    shown: Local<'s, usize>,
    mouse: Local<'s, MenuMouse>,
    position: Local<'s, Option<Vec2>>,
    /// The key that owns the pointer until its release, and the shape under its press.
    held: Local<'s, Option<(Key, Option<ItemId>)>>,
    wheel: Local<'s, Wheel>,
    /// Where the wheel turned last, since a part of a notch belongs to one place.
    turned: Local<'s, Option<Pointed>>,
    /// Bargains go to the trader on the screen instead of the inventory.
    desk: Desk<'w>,
    goods: Res<'w, OnOffer>,
    trades: MessageWriter<'w, TradeRequest>,
    /// The chest under the current gesture.
    chest: Local<'s, Option<BlockPos>>,
}

impl ScreenInput<'_, '_> {
    /// Report whether this frame's input was meant for the open container.
    pub(super) fn is_owner(&self) -> bool {
        self.input.facts.has(Fact::Inventory) && !self.paused.0
    }

    /// Hold no gesture while the input belongs to someone else.
    pub(super) fn idle(&mut self, actions: &Actions<'_>) {
        self.reset();
        *self.chest = actions.player.viewed();
    }

    /// Forget the gesture and start over from the live pointer position.
    fn reset(&mut self) {
        self.mouse.cancel();
        *self.position = self.window.cursor_position();
        *self.held = None;
        *self.wheel = Wheel::default();
        *self.shown = 0;
        if self.preview.0.is_some() {
            self.preview.0 = None;
        }
    }

    /// Hit test a logical window position against the last layout.
    fn pointed(&self, position: Vec2) -> Pointed {
        let point = position * self.window.scale_factor();
        let hit = self.slots.iter().find(|(_, node, transform, clip)| {
            node.contains_point(**transform, point)
                && clip.is_none_or(|clip| clip.contains_point(point))
        });
        match hit {
            Some((&Slot::Cell(slot), ..)) => Pointed::Cell(slot),
            Some((&Slot::Creative(item), ..)) => Pointed::Creative(item),
            Some((&Slot::Shape(item), ..)) => Pointed::Shape(item),
            Some((&Slot::Offer { side, item, .. }, ..)) => {
                Pointed::Offer(side, item)
            },
            _ if self
                .panels
                .iter()
                .any(|(node, at)| node.contains_point(*at, point)) =>
            {
                Pointed::Frame
            },
            _ => Pointed::Outside,
        }
    }

    /// Check the track at the event position, even if the pointer has since reached a slot.
    fn over_scrollbar(&self, position: Vec2) -> bool {
        let (node, transform, visibility) = *self.scrollbar;
        *visibility != Visibility::Hidden
            && node.contains_point(
                *transform,
                position * self.window.scale_factor(),
            )
    }

    /// Replay the frame in arrival order until something ends the screen, which is reported.
    pub(super) fn replay(
        &mut self,
        actions: &mut Actions<'_>,
    ) -> Option<Ending> {
        let chest = actions.player.viewed();
        if *self.chest != chest {
            // Input aimed at one chest must not reach the next one.
            *self.chest = chest;
            self.reset();
            return None;
        }
        let input = Res::clone(&self.input);
        for signal in &input.signals {
            let ending = match *signal {
                Signal::Press(key, modifiers) => {
                    self.start(actions, key, modifiers, 1)
                },
                Signal::Wheel {
                    unit,
                    delta,
                    modifiers,
                } => self.turn(actions, unit, delta, modifiers),
                Signal::Release(key) => self.finish(actions, key),
                Signal::Moved(position) => {
                    *self.position = Some(position);
                    if !self.mouse.is_idle() {
                        let slot = self.pointed(position).cell();
                        for action in
                            self.mouse.moved(&Cells::from(&*actions), slot)
                        {
                            actions.send(action);
                        }
                    }
                    None
                },
                Signal::Cancel => {
                    self.reset();
                    None
                },
            };
            if ending.is_some() {
                return ending;
            }
        }
        self.show_split(actions);
        None
    }

    /// Scroll the creative list under the pointer, or resolve whole notches like keys.
    fn turn(
        &mut self,
        actions: &mut Actions<'_>,
        unit: MouseScrollUnit,
        delta: f32,
        modifiers: Modifiers,
    ) -> Option<Ending> {
        let position = (*self.position)?;
        let point = position * self.window.scale_factor();
        // Keep one wheel handler for both the grid and its track.
        let over_bar = self.over_scrollbar(position);
        let (scroll, node, transform) = &mut *self.catalog;
        if actions.player.mode == GameMode::Creative
            && (over_bar || node.contains_point(**transform, point))
        {
            let step = match unit {
                MouseScrollUnit::Line => Slot::PITCH,
                MouseScrollUnit::Pixel => 1.,
            };
            // Stop at both ends, so scrolling back answers at once.
            let end = (node.content_size().y - node.size().y).max(0.)
                * node.inverse_scale_factor();
            scroll.0.y = (scroll.0.y - delta * step).clamp(0., end);
            return None;
        }
        let pointed = Some(self.pointed(position));
        if std::mem::replace(&mut *self.turned, pointed) != pointed {
            *self.wheel = Wheel::default();
        }
        let (key, notches) = self.wheel.turn(unit, delta)?;
        self.start(actions, key, modifiers, notches)
    }

    /// Finish a gesture with the key that began it, which can choose a shape.
    ///
    /// Waiting for the release keeps the click out of the world behind the panel.
    fn finish(
        &mut self,
        actions: &mut Actions<'_>,
        key: Key,
    ) -> Option<Ending> {
        let (_, shape) = self.held.take_if(|(held, _)| *held == key)?;
        let pointed = self.pointed((*self.position)?);
        if let Some(action) = self.mouse.release(pointed) {
            actions.send(action);
        }
        // Only a release in the same place completes the click.
        shape
            .filter(|&shape| pointed == Pointed::Shape(shape))
            .map(Ending::Chosen)
    }

    /// Resolve a key against the cell and the stack under the pointer at this very moment.
    ///
    /// Report how it ends the screen, if it does.
    fn start(
        &mut self,
        actions: &mut Actions<'_>,
        key: Key,
        modifiers: Modifiers,
        notches: u8,
    ) -> Option<Ending> {
        let pointed = self.position.map(|position| self.pointed(position));
        let slot = pointed.and_then(Pointed::cell);
        let mut facts = self.input.facts;
        facts.set(Fact::Slot, slot.is_some());
        facts.set(Fact::Carrying, actions.player.inventory.cursor.is_some());
        let action = self.keymap.resolve(key, modifiers, facts)?;
        if action == Action::ToggleInventory {
            return Some(Ending::Closed);
        }
        // Everything else waits until no other key owns the pointer.
        let pointed = pointed.filter(|_| self.held.is_none())?;
        let click = match action {
            Action::SlotPrimary => Some((ClickButton::Left, false)),
            Action::SlotSecondary => Some((ClickButton::Right, false)),
            Action::SlotQuickMove => Some((ClickButton::Left, true)),
            _ => None,
        };
        if let Some((button, quick)) = click {
            let shape = match (pointed, button) {
                (Pointed::Shape(shape), ClickButton::Left) => Some(shape),
                _ => None,
            };
            *self.held = Some((key, shape));
            if let Pointed::Offer(side, item) = pointed {
                // The label only promises something for the left button.
                if button == ClickButton::Left {
                    // Each notch of the wheel is a click of its own.
                    let clicks = NonZeroU16::new(notches.into());
                    let most = if quick {
                        NonZeroU16::MAX
                    } else {
                        clicks.unwrap_or(NonZeroU16::MIN)
                    };
                    let bargain = Bargain { side, item, most };
                    let bags = &actions.player.inventory;
                    let request = self.desk.request(bargain, &self.goods, bags);
                    self.trades.write_batch(request);
                }
            } else if self.position.is_some_and(|pos| self.over_scrollbar(pos))
            {
                // A press on this part of the frame belongs to Bevy until release.
                // Starting even an empty spread here would place items on the way out.
                self.mouse.cancel();
                return None;
            } else {
                let now = self.time.elapsed();
                let cells = Cells::from(&*actions);
                for action in
                    self.mouse.press(&cells, button, pointed, quick, now)
                {
                    actions.send(action);
                }
            }
            // A notch has no release of its own.
            if key.is_wheel() {
                return self.finish(actions, key);
            }
            return None;
        }
        let slot = slot?;
        let steps = i8::try_from(notches).unwrap_or(i8::MAX);
        let request = match action {
            // Number keys keep targeting their specific hotbar slot.
            Action::Hotbar(hotbar) => InventoryAction::Swap {
                slot,
                with: HeldSlot::Hotbar(hotbar),
            },
            // Enforce the empty cursor even when a remap omits the carrying condition.
            Action::SwapOffhand if !facts.has(Fact::Carrying) => {
                InventoryAction::Swap {
                    slot,
                    with: HeldSlot::Offhand,
                }
            },
            Action::Drop => InventoryAction::Throw { slot, all: false },
            Action::DropStack => InventoryAction::Throw { slot, all: true },
            // The crafting output has nothing to push or pull one by one.
            Action::SlotPush if slot != SlotRef::CraftOutput => {
                InventoryAction::Scroll { slot, steps }
            },
            Action::SlotPull if slot != SlotRef::CraftOutput => {
                InventoryAction::Scroll {
                    slot,
                    steps: -steps,
                }
            },
            _ => return None,
        };
        actions.send(request);
        None
    }

    /// Preview a running split, and only when its cells or the inventory changed.
    fn show_split(&mut self, actions: &Actions<'_>) {
        let slots = self.mouse.painted();
        let count = slots.map_or(0, <[_]>::len);
        if count == *self.shown && !actions.player.is_changed() {
            return;
        }
        // Run the split on a copy, so the preview cannot disagree with the release.
        let next = slots.map(|slots| {
            actions.player.predicted(
                &InventoryAction::Spread(slots.to_vec()),
                &actions.content.0,
            )
        });
        *self.shown = count;
        if next.is_some() || self.preview.0.is_some() {
            self.preview.0 = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{
        ClientContent, ClientInventory, InventoryScreen, tests::Harness,
        ui::Displayed,
    };
    use bevy::{
        input::{ButtonState, mouse::MouseButtonInput},
        math::Affine2,
        window::WindowEvent,
    };
    use voxelith_core::{ContainerMenu, Inventory};
    use voxelith_protocol::InventoryRequest;

    /// An outside click predicted against a full cursor may arrive after the cursor emptied.
    #[test]
    fn outside_click_never_drops_hotbar() {
        let mut session = Harness::with_layout();
        let stack = session.stack("base:stone", 5);
        let mut player = session.player();
        player.inventory.hotbar[0] = stack;
        let mut authoritative = player.inventory.clone();
        player.inventory.cursor = stack;
        session.press(MouseButton::Left, Harness::OUTSIDE);
        assert!(session.actions().is_empty());
        session.release(MouseButton::Left);
        let actions = session.actions();
        assert_eq!(actions, [InventoryAction::DropCursor { all: true }]);
        let world = session.0.world();
        let player = world.resource::<ClientInventory>();
        assert_eq!(player.inventory, authoritative);
        // The server receives this click with an empty cursor and no open chest.
        ContainerMenu::builder()
            .inventory(&mut authoritative)
            .content(&world.resource::<ClientContent>().0)
            .build()
            .apply(&actions[0], player.mode)
            .unwrap();
        assert_eq!(authoritative.hotbar[0], stack);
    }

    /// The right button throws one item, and a drag that ends outside throws nothing.
    #[test]
    fn throws_need_a_whole_click_outside() {
        let mut session = Harness::with_layout();
        let stack = session.stack("base:stone", 5);
        session.player().inventory.cursor = stack;
        session.press(MouseButton::Right, Harness::OUTSIDE);
        session.release(MouseButton::Right);
        assert_eq!(
            session.actions(),
            [InventoryAction::DropCursor { all: false }]
        );
        session.press(MouseButton::Left, Harness::FRAME);
        session.drag(Harness::OUTSIDE);
        session.release(MouseButton::Left);
        // Leaving the window cancels the gesture instead of throwing.
        session.press(MouseButton::Left, Harness::OUTSIDE);
        let window = session.window();
        session.event(WindowEvent::CursorLeft(CursorLeft { window }));
        session.release(MouseButton::Left);
        assert!(session.actions().is_empty());
        assert_eq!(session.player().inventory.cursor.unwrap().count, 4);
    }

    /// Drive actual slot components through every button/modifier pair and a creative pick.
    #[test]
    fn slot_click_maps_to_action() {
        let mut session = Harness::with_layout();
        for slot in [
            SlotRef::Hotbar(9),
            SlotRef::Backpack(29),
            SlotRef::Craft(8),
            SlotRef::CraftOutput,
            // The off-hand is a normal hit target, including modified clicks.
            SlotRef::Offhand,
        ] {
            for (mouse, button) in [
                (MouseButton::Left, ClickButton::Left),
                (MouseButton::Right, ClickButton::Right),
            ] {
                for shift in [false, true] {
                    session.hold(KeyCode::ShiftRight, shift);
                    session.press(mouse, Harness::at(Slot::Cell(slot)));
                    session.release(mouse);
                    // The right button has no quick move.
                    let shift = shift && button == ClickButton::Left;
                    assert_eq!(
                        session.actions(),
                        [InventoryAction::Click {
                            slot,
                            button,
                            shift
                        }]
                    );
                }
            }
        }
        session.hold(KeyCode::ShiftRight, false);
        let block = session.stack("base:bricks", 1).unwrap().item;
        session.player().mode = GameMode::Creative;
        // The mode switch creates slots outside the initial synthetic layout.
        session.0.update();
        session.layout_inventory();
        session.press(MouseButton::Left, Harness::at(Slot::Creative(block)));
        session.release(MouseButton::Left);
        assert_eq!(session.actions(), [InventoryAction::CreativePick(block)]);
        assert_eq!(session.player().inventory.cursor.unwrap().item, block);
    }

    /// A left drag previews its split on the cells and sends it once on release.
    #[test]
    fn left_drag_previews_and_spreads() {
        let mut session = Harness::with_layout();
        let stack = session.stack("base:stone", 7);
        session.player().inventory.cursor = stack;
        let stack = session.stack("base:stick", 1);
        session.player().inventory.hotbar[1] = stack;
        let cells = [0, 1, 2, 3].map(SlotRef::Hotbar);
        session.press(MouseButton::Left, Harness::at(Slot::Cell(cells[0])));
        for cell in &cells[1..] {
            session.drag(Harness::at(Slot::Cell(*cell)));
        }
        assert!(session.actions().is_empty());
        let world = session.0.world_mut();
        let mut shown = world
            .query_filtered::<(&Slot, &Displayed), With<RelativeCursorPosition>>();
        let counts = cells.map(|cell| {
            let (_, shown) = shown
                .iter(world)
                .find(|(slot, _)| **slot == Slot::Cell(cell))
                .unwrap();
            shown.0.map(|stack| stack.count)
        });
        // The stick between them takes no share, and the live cells stay empty.
        assert_eq!(counts, [Some(2), Some(1), Some(2), Some(2)]);
        assert_eq!(session.player().inventory.hotbar[0], None);
        session.release(MouseButton::Left);
        assert_eq!(
            session.actions(),
            [InventoryAction::Spread(vec![cells[0], cells[2], cells[3]])]
        );
        let player = session.player();
        assert_eq!(player.inventory.cursor.unwrap().count, 1);
        assert_eq!(player.inventory.hotbar[3].unwrap().count, 2);
        assert!(session.0.world().resource::<SpreadPreview>().0.is_none());
    }

    /// Right drags drip one item per entry, starting with the cell they leave.
    #[test]
    fn right_drag_drips_single_items() {
        let mut session = Harness::with_layout();
        let stack = session.stack("base:stone", 9);
        session.player().inventory.cursor = stack;
        let stack = session.stack("base:stick", 1);
        session.player().inventory.hotbar[1] = stack;
        let at = |i| Harness::at(Slot::Cell(SlotRef::Hotbar(i)));
        session.press(MouseButton::Right, at(0));
        // The other button cannot interrupt a held drag.
        session.press(MouseButton::Left, at(0));
        assert!(session.actions().is_empty());
        for i in [1, 2, 0] {
            session.drag(at(i));
        }
        session.release(MouseButton::Right);
        let counts = session
            .player()
            .inventory
            .hotbar
            .map(|slot| slot.map_or(0, |stack| stack.count));
        assert_eq!(counts[..4], [2, 1, 1, 0]);
        assert_eq!(session.player().inventory.cursor.unwrap().count, 6);
        assert_eq!(session.actions().len(), 3);
    }

    /// An empty-handed left drag gathers its own kind, or quick-moves everything with Shift.
    #[test]
    fn left_sweep_gathers_or_moves() {
        let at = |i| Harness::at(Slot::Cell(SlotRef::Hotbar(i)));
        for shift in [false, true] {
            let mut session = Harness::with_layout();
            for (i, code) in ["base:stone", "base:stick", "base:stone"]
                .into_iter()
                .enumerate()
            {
                let stack = session.stack(code, 5);
                session.player().inventory.hotbar[i] = stack;
            }
            session.hold(KeyCode::ShiftLeft, shift);
            session.press(MouseButton::Left, at(0));
            session.drag(at(1));
            session.drag(at(2));
            session.release(MouseButton::Left);
            let inventory = session.player().inventory.clone();
            if shift {
                assert_eq!(inventory.hotbar, [None; 10]);
                assert_eq!(inventory.backpack[0].unwrap().count, 10);
            } else {
                assert_eq!(inventory.cursor.unwrap().count, 10);
                assert_eq!(inventory.hotbar[1].unwrap().count, 5);
            }
        }
    }

    /// Two quick presses collect or move all, while two slow ones stay single clicks.
    #[test]
    fn double_clicks_depend_on_time() {
        let at = |i| Harness::at(Slot::Cell(SlotRef::Hotbar(i)));
        for (shift, delay, expected) in [
            (false, 100, Some(InventoryAction::Collect)),
            (true, 100, None),
            (false, 300, None),
        ] {
            let mut session = Harness::with_layout();
            let stone = session.stack("base:stone", 5);
            session.player().inventory.hotbar[0] = stone;
            session.player().inventory.hotbar[7] = stone;
            session.hold(KeyCode::ShiftLeft, shift);
            session.press(MouseButton::Left, at(0));
            session.release(MouseButton::Left);
            session.wait(delay);
            session.press(MouseButton::Left, at(0));
            session.release(MouseButton::Left);
            let click = |shift| InventoryAction::Click {
                slot: SlotRef::Hotbar(0),
                button: ClickButton::Left,
                shift,
            };
            let second = match expected {
                Some(action) => action,
                None if shift => InventoryAction::QuickMoveAll {
                    slot: SlotRef::Hotbar(0),
                    item: stone.unwrap().item,
                },
                None => click(false),
            };
            assert_eq!(session.actions(), [click(shift), second]);
        }
    }

    /// With a stack in hand, a Shift sweep moves its kind away and keeps the hand as it is.
    #[test]
    fn quick_sweep_keeps_the_carried_stack() {
        let mut session = Harness::with_layout();
        let stone = session.stack("base:stone", 4);
        let stick = session.stack("base:stick", 1);
        let mut player = session.player();
        player.inventory.cursor = stone;
        player.inventory.hotbar[..3].copy_from_slice(&[stone, stick, stone]);
        let at = |i| Harness::at(Slot::Cell(SlotRef::Hotbar(i)));
        session.hold(KeyCode::ShiftLeft, true);
        session.press(MouseButton::Left, at(0));
        session.drag(at(1));
        session.drag(at(2));
        session.release(MouseButton::Left);
        let inventory = &session.player().inventory;
        assert_eq!(inventory.cursor, stone);
        assert_eq!(inventory.hotbar[..3], [None, stick, None]);
        assert_eq!(inventory.backpack[0].unwrap().count, 8);
    }

    /// Placing a stack with a double click takes it back together with its kind.
    #[test]
    fn double_click_on_an_empty_cell_collects() {
        let at = |i| Harness::at(Slot::Cell(SlotRef::Hotbar(i)));
        for (dragged, count) in [(false, 11), (true, 5)] {
            let mut session = Harness::with_layout();
            session.player().inventory.cursor = session.stack("base:stone", 5);
            session.player().inventory.hotbar[7] =
                session.stack("base:stone", 6);
            session.press(MouseButton::Left, at(0));
            if dragged {
                session.drag(Harness::FRAME);
            }
            session.release(MouseButton::Left);
            session.wait(100);
            session.press(MouseButton::Left, at(0));
            session.release(MouseButton::Left);
            let inventory = &session.player().inventory;
            assert_eq!(inventory.cursor.unwrap().count, count);
            assert_eq!(inventory.hotbar[0], None);
        }
    }

    /// One held button owns the pointer even after its click already happened.
    #[test]
    fn held_button_blocks_everything_else() {
        let mut session = Harness::with_layout();
        session.player().inventory.hotbar[0] = session.stack("base:stone", 8);
        let at = Harness::at(Slot::Cell(SlotRef::Hotbar(0)));
        session.press(MouseButton::Right, at);
        assert_eq!(session.actions().len(), 1);
        session.press(MouseButton::Left, at);
        session.release(MouseButton::Left);
        session.scroll(-1.);
        assert!(session.actions().is_empty());
        session.release(MouseButton::Right);
        session.press(MouseButton::Left, at);
        session.release(MouseButton::Left);
        assert_eq!(session.player().inventory.hotbar[0].unwrap().count, 8);
    }

    /// Bindings follow the conditions of the moment, for the close key and for the wheel too.
    #[test]
    fn container_bindings_follow_the_cell() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("keymap.json");
        std::fs::write(
            &path,
            r#"[
                {"context": "inventory && slot", "bindings": {
                    "r": "toggle_inventory", "e": null,
                    "wheel_down": "slot_primary"
                }}
            ]"#,
        )
        .unwrap();
        let mut session = Harness::with_layout();
        let world = session.0.world_mut();
        world.insert_resource(crate::input::Keymap::load(&path));
        session.player().inventory.cursor = session.stack("base:stone", 3);
        let slot = SlotRef::Hotbar(0);
        session.drag(Harness::at(Slot::Cell(slot)));
        // A notch is a whole click, so the next one starts afresh.
        session.scroll(-1.);
        session.wait(300);
        session.scroll(-1.);
        let click = InventoryAction::Click {
            slot,
            button: ClickButton::Left,
            shift: false,
        };
        assert_eq!(session.actions(), [click.clone(), click]);
        session.tap(KeyCode::KeyE);
        assert!(session.actions().is_empty());
        session.tap(KeyCode::KeyR);
        assert_eq!(session.actions(), [InventoryAction::Close]);
    }

    /// Every event of a slow frame counts once, in order, and for one screen only.
    #[test]
    fn slow_frames_keep_event_order() {
        let mut session = Harness::with_layout();
        session.player().inventory.hotbar[0] = session.stack("base:stone", 9);
        let slot = SlotRef::Hotbar(0);
        session.drag(Harness::at(Slot::Cell(slot)));
        for key in [KeyCode::KeyQ, KeyCode::ControlLeft, KeyCode::KeyE] {
            Harness::press_key(&mut session.0, key);
        }
        // This throw comes after the close, so it reaches neither screen.
        session.tap(KeyCode::KeyG);
        session.hold(KeyCode::ControlLeft, false);
        assert_eq!(
            session.actions(),
            [
                InventoryAction::Throw { slot, all: false },
                InventoryAction::Close
            ]
        );
        // The click that opens a screen must not go through to it.
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("keymap.json");
        std::fs::write(
            &path,
            r#"[{"context": "world", "bindings": {"mouse_left": "toggle_inventory"}}]"#,
        )
        .unwrap();
        let world = session.0.world_mut();
        world.insert_resource(crate::input::Keymap::load(&path));
        session.player().inventory.cursor = session.stack("base:stone", 3);
        let window = session.window();
        for state in [ButtonState::Pressed, ButtonState::Released] {
            session.0.world_mut().write_message(WindowEvent::from(
                MouseButtonInput {
                    button: MouseButton::Left,
                    state,
                    window,
                },
            ));
        }
        session.0.update();
        session.0.update();
        assert!(session.0.world().resource::<InventoryScreen>().is_open());
        assert!(session.actions().is_empty());
    }

    /// A pause ends the drag, and clicks on the pause page stay there.
    #[test]
    fn pause_cancels_the_gesture() {
        let mut session = Harness::with_layout();
        session.player().inventory.cursor = session.stack("base:stone", 8);
        let at = |i| Harness::at(Slot::Cell(SlotRef::Hotbar(i)));
        session.press(MouseButton::Left, at(0));
        session.drag(at(1));
        let split = |session: &Harness| {
            session.0.world().resource::<SpreadPreview>().0.is_some()
        };
        assert!(split(&session));
        session.0.insert_resource(crate::Paused(true));
        session.0.update();
        assert!(!split(&session));
        session.release(MouseButton::Left);
        session.button(MouseButton::Left, ButtonState::Pressed);
        // The page closes in the frame of another click.
        session.0.insert_resource(crate::Paused(false));
        session.0.update();
        session.drag(at(2));
        session.release(MouseButton::Left);
        assert!(session.actions().is_empty());
        assert_eq!(session.player().inventory.cursor.unwrap().count, 8);
    }

    /// A drag that rests on its cells must not redraw them in every frame.
    #[test]
    fn resting_drag_keeps_its_preview() {
        let mut session = Harness::with_layout();
        session.player().inventory.cursor = session.stack("base:stone", 8);
        let at = |i| Harness::at(Slot::Cell(SlotRef::Hotbar(i)));
        session.press(MouseButton::Left, at(0));
        session.drag(at(1));
        session.0.update();
        let tick = |session: &Harness| {
            let world = session.0.world();
            world.resource_ref::<SpreadPreview>().last_changed()
        };
        let before = tick(&session);
        session.0.update();
        assert_eq!(tick(&session), before);
        session.drag(at(2));
        assert_ne!(tick(&session), before);
    }

    /// Each wheel event serves the place it happened over, and partial notches stay there.
    #[test]
    fn wheel_belongs_to_the_place_under_it() {
        let mut session = Harness::with_layout();
        session.player().mode = GameMode::Creative;
        session.player().inventory.hotbar[0] = session.stack("base:stone", 9);
        let world = session.0.world_mut();
        let mut catalog = world.query_filtered::<(
            &mut ComputedNode,
            &mut UiGlobalTransform,
        ), With<Catalog>>();
        let (mut node, mut transform) = catalog.single_mut(world).unwrap();
        node.size = Vec2::splat(100.);
        node.content_size = Vec2::new(100., 170.);
        *transform = Affine2::from_translation(Vec2::splat(3000.)).into();
        let slot = SlotRef::Hotbar(0);
        let cell = Harness::at(Slot::Cell(slot));
        session.drag(Harness::FRAME);
        session.scroll(-0.8);
        session.drag(cell);
        session.scroll(-0.3);
        assert!(session.actions().is_empty());
        // The notch and the move to the list share a frame.
        Harness::turn_wheel(&mut session.0, -1.);
        session.drag(Vec2::splat(3000.));
        assert_eq!(
            session.actions(),
            [InventoryAction::Scroll { slot, steps: 1 }]
        );
        let offset = |session: &mut Harness| {
            let world = session.0.world_mut();
            world
                .query_filtered::<&ScrollPosition, With<Catalog>>()
                .single(world)
                .unwrap()
                .0
                .y
        };
        assert!(offset(&mut session).abs() < 1e-3);
        session.scroll(-1.);
        assert!((offset(&mut session) - 44.).abs() < 1e-3);
        // Scrolling past the end leaves nothing to work off on the way back.
        session.scroll(-5.);
        session.scroll(1.);
        assert!((offset(&mut session) - 26.).abs() < 1e-3);
        assert!(session.actions().is_empty());
    }

    /// Another chest under the pointer ends the gesture that began over the first one.
    #[test]
    fn chest_switch_cancels_the_gesture() {
        let mut session = Harness::with_layout();
        let [first, second, third] =
            [1, 2, 3].map(|x| session.chest_view("base:chest", x));
        session.player().inventory.cursor = session.stack("base:stone", 8);
        session.player().chest = first;
        // One frame opens the section, and the next one belongs to it.
        session.0.update();
        session.0.update();
        let at = |i| Harness::at(Slot::Cell(SlotRef::Chest(i)));
        session.press(MouseButton::Left, at(0));
        session.drag(at(1));
        session.player().chest = second;
        session.release(MouseButton::Left);
        assert!(session.actions().is_empty());
        session.press(MouseButton::Left, at(0));
        session.release(MouseButton::Left);
        let mut requests = session
            .0
            .world_mut()
            .resource_mut::<Messages<InventoryRequest>>();
        let request = requests.drain().next().unwrap();
        assert_eq!(request.chest, second.map(|view| view.pos));
        // An answer that shows a third chest must not predict that click into it.
        let snapshot = voxelith_protocol::InventorySnapshot::builder()
            .ack(0)
            .inventory(
                Inventory::builder()
                    .cursor(session.stack("base:stone", 8))
                    .build(),
            )
            .mode(GameMode::Survival)
            .chest(third)
            .build();
        session.0.world_mut().write_message(snapshot);
        session.0.update();
        let player = session.player();
        assert_eq!(player.chest, third);
        assert_eq!(player.inventory.cursor.unwrap().count, 8);
    }

    /// The slots behind the last one of a vessel neither show nor take anything.
    #[test]
    fn vessels_hide_their_other_slots() {
        let mut session = Harness::with_layout();
        let stone = session.stack("base:stone", 8);
        let mut view = session.chest_view("base:storage-vessel", 1).unwrap();
        view.slots.0[11] = stone;
        view.slots.0[12] = stone;
        session.player().chest = Some(view);
        session.0.update();
        session.0.update();
        let content = session.0.world().resource::<crate::ClientContent>();
        let content = Arc::clone(&content.0);
        let player = session.player();
        assert_eq!(player.stack(SlotRef::Chest(11), &content), stone);
        for index in [12, 26, 27] {
            assert_eq!(player.stack(SlotRef::Chest(index), &content), None);
        }
        // The prediction refuses the request, like the server will.
        let hidden = Slot::Cell(SlotRef::Chest(12));
        session.player().inventory.cursor = stone;
        session.press(MouseButton::Left, Harness::at(hidden));
        session.release(MouseButton::Left);
        let player = session.player();
        assert_eq!(player.inventory.cursor, stone);
        assert_eq!(player.chest, Some(view));
        // Twelve full slots leave the rest in the backpack.
        let full = session.stack("base:stone", 64);
        let mut player = session.player();
        player.inventory.cursor = None;
        player.inventory.backpack[..13].fill(full);
        let all = InventoryAction::QuickMoveAll {
            slot: SlotRef::Backpack(0),
            item: full.unwrap().item,
        };
        player.act(all, &content);
        let slots = player.chest.unwrap().slots.0;
        assert_eq!(slots[..12], [full; 12]);
        assert_eq!(slots[12], stone);
        assert!(slots[13..].iter().all(Option::is_none));
    }

    /// Send X through the real event stream, including an earlier selection in the same frame.
    #[test]
    fn x_swaps_in_world_and_over_slots() {
        use SlotRef::{Backpack, Chest, Craft, CraftOutput, Hotbar};
        let mut session = Harness::with_layout();
        let stone = session.stack("base:stone", 3);
        let sticks = session.stack("base:stick", 5);
        let swap = |slot| InventoryAction::Swap {
            slot,
            with: HeldSlot::Offhand,
        };
        session.player().inventory.offhand = sticks;
        session.player().inventory.hotbar[2] = stone;
        session.tap(KeyCode::KeyE);
        assert_eq!(session.actions(), [InventoryAction::Close]);
        Harness::press_key(&mut session.0, KeyCode::Digit3);
        Harness::release_key(&mut session.0, KeyCode::Digit3);
        session.tap(KeyCode::KeyX);
        assert_eq!(
            session.actions(),
            [InventoryAction::Select(2), swap(Hotbar(2))]
        );
        let player = session.player();
        assert_eq!(
            (player.inventory.hotbar[2], player.inventory.offhand),
            (sticks, stone)
        );
        session.tap(KeyCode::KeyE);
        session.drag(Harness::FRAME);
        session.tap(KeyCode::KeyX);
        assert!(session.actions().is_empty());
        for slot in [Backpack(3), Craft(8), Hotbar(5)] {
            session.drag(Harness::at(Slot::Cell(slot)));
            session.tap(KeyCode::KeyX);
            assert_eq!(session.actions(), [swap(slot)]);
            assert_eq!(session.player().inventory.offhand, None);
            session.tap(KeyCode::KeyX);
            assert_eq!(session.actions(), [swap(slot)]);
            assert_eq!(session.player().inventory.offhand, stone);
        }
        // A matching second batch cannot merge into the equipped stack.
        session.player().inventory.offhand = None;
        session.player().inventory.craft[0] = session.stack("base:log-oak", 2);
        session.player().inventory.craft[1] =
            session.stack("base:stone-axe", 1);
        session.drag(Harness::at(Slot::Cell(CraftOutput)));
        session.tap(KeyCode::KeyX);
        assert_eq!(session.actions(), [swap(CraftOutput)]);
        let crafted = session.player().inventory.clone();
        assert_eq!(crafted.offhand, session.stack("base:planks", 4));
        assert_eq!(crafted.craft[0], session.stack("base:log-oak", 1));
        session.tap(KeyCode::KeyX);
        assert_eq!(session.player().inventory, crafted);
        session.actions();
        let mut chest = session.chest_view("base:chest", 1).unwrap();
        chest.slots.0[26] = stone;
        session.player().chest = Some(chest);
        session.0.update();
        session.drag(Harness::at(Slot::Cell(Chest(26))));
        session.tap(KeyCode::KeyX);
        assert_eq!(session.actions(), [swap(Chest(26))]);
        let player = session.player();
        assert_eq!(player.inventory.selected, 2);
        assert_eq!(player.inventory.offhand, stone);
        assert_eq!(player.chest.unwrap().slots.0[26], crafted.offhand);
    }

    /// Even an unconditional player binding cannot swap a cell under a carried stack.
    #[test]
    fn x_does_nothing_while_carrying() {
        let mut session = Harness::with_layout();
        let slot = SlotRef::Backpack(2);
        let stone = session.stack("base:stone", 1);
        session.player().inventory.backpack[2] = stone;
        session.player().inventory.cursor = session.stack("base:stick", 3);
        session.drag(Harness::at(Slot::Cell(slot)));
        let before = session.player().inventory.clone();
        session.tap(KeyCode::KeyX);
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("keymap.json");
        std::fs::write(
            &path,
            r#"[{"bindings":{"x":null,"g":"swap_offhand"}}]"#,
        )
        .unwrap();
        session.0.insert_resource(crate::input::Keymap::load(&path));
        session.tap(KeyCode::KeyG);
        assert!(session.actions().is_empty());
        assert_eq!(session.player().inventory, before);
        session.player().inventory.cursor = None;
        session.tap(KeyCode::KeyX);
        assert!(session.actions().is_empty());
        session.tap(KeyCode::KeyG);
        assert_eq!(
            session.actions(),
            [InventoryAction::Swap {
                slot,
                with: HeldSlot::Offhand
            }]
        );
        assert_eq!(session.player().inventory.offhand, stone);
        session.tap(KeyCode::KeyE);
        session.actions();
        session.tap(KeyCode::KeyG);
        assert_eq!(session.player().inventory.hotbar[0], stone);
    }

    /// Exercise the same painted cells, clicks and wheel with both upper sections.
    #[test]
    fn offhand_slot_takes_all_gestures() {
        use MouseButton::{Left, Right};
        use SlotRef::{Backpack, Offhand};
        for chest in [false, true] {
            let mut session = Harness::with_layout();
            if chest {
                session.player().chest = session.chest_view("base:chest", 1);
                session.0.update();
            }
            let stone = session.stack("base:stone", 8);
            let offhand = Harness::at(Slot::Cell(Offhand));
            let other = Harness::at(Slot::Cell(Backpack(7)));
            session.player().inventory.cursor = stone;
            session.press(Left, other);
            session.drag(offhand);
            assert_eq!(
                session
                    .0
                    .world()
                    .resource::<SpreadPreview>()
                    .0
                    .as_ref()
                    .and_then(|preview| preview.inventory.offhand)
                    .map(|stack| stack.count),
                Some(4)
            );
            session.release(Left);
            assert_eq!(
                session.actions(),
                [InventoryAction::Spread(vec![Backpack(7), Offhand])]
            );
            assert_eq!(session.player().inventory.offhand.unwrap().count, 4);
            session.press(Right, offhand);
            session.release(Right);
            assert_eq!(session.player().inventory.cursor.unwrap().count, 2);
            session.press(Right, offhand);
            session.drag(other);
            session.release(Right);
            assert_eq!(session.player().inventory.offhand.unwrap().count, 3);
            assert_eq!(session.player().inventory.cursor, None);
            // Sweep into the off-hand, then place and double click to collect.
            session.press(Left, other);
            session.drag(offhand);
            session.release(Left);
            assert_eq!(session.player().inventory.cursor, stone);
            session.press(Left, offhand);
            session.release(Left);
            session.player().inventory.backpack[7] = stone;
            session.press(Left, offhand);
            session.release(Left);
            assert_eq!(session.player().inventory.cursor.unwrap().count, 16);
            session.wait(300);
            session.press(Left, offhand);
            session.release(Left);
            session.scroll(-2.);
            assert_eq!(session.player().inventory.offhand.unwrap().count, 14);
            session.scroll(1.);
            assert_eq!(session.player().inventory.offhand.unwrap().count, 15);
            session.tap(KeyCode::Digit4);
            assert_eq!(session.player().inventory.hotbar[3].unwrap().count, 15);
            session.tap(KeyCode::Digit4);
            session.tap(KeyCode::KeyQ);
            assert_eq!(session.player().inventory.offhand.unwrap().count, 14);
            session.wait(300);
            session.hold(KeyCode::ShiftLeft, true);
            session.press(Left, offhand);
            session.release(Left);
            let player = session.player();
            assert_eq!(player.inventory.offhand, None);
            let destination = if chest {
                player.chest.unwrap().slots.0[0]
            } else {
                player.inventory.backpack[0]
            };
            assert_eq!(destination.unwrap().count, 15);
            let source = if chest {
                SlotRef::Chest(0)
            } else {
                Backpack(0)
            };
            session.press(Left, Harness::at(Slot::Cell(source)));
            session.release(Left);
            assert_eq!(session.player().inventory.offhand, None);
            assert_eq!(session.player().inventory.hotbar[0].unwrap().count, 15);
        }
    }

    /// Hover keys and the wheel address the cell under the pointer, never the selection.
    #[test]
    fn hover_shortcuts_replace_hotbar_keys() {
        let mut session = Harness::with_layout();
        let stack = session.stack("base:stone", 9);
        session.player().inventory.backpack[3] = stack;
        let slot = SlotRef::Backpack(3);
        session.drag(Harness::at(Slot::Cell(slot)));
        session.tap(KeyCode::KeyQ);
        session.scroll(-2.);
        session.scroll(1.);
        session.tap(KeyCode::Digit5);
        assert_eq!(
            session.actions(),
            [
                InventoryAction::Throw { slot, all: false },
                InventoryAction::Scroll { slot, steps: 2 },
                InventoryAction::Scroll { slot, steps: -1 },
                InventoryAction::Swap {
                    slot,
                    with: HeldSlot::Hotbar(4)
                },
            ]
        );
        assert_eq!(session.player().inventory.selected, 0);
        // Beside the cells, and with a stack in hand, the shortcuts do nothing.
        session.drag(Harness::FRAME);
        session.tap(KeyCode::KeyQ);
        let stack = session.stack("base:stone", 1);
        session.player().inventory.cursor = stack;
        session.drag(Harness::at(Slot::Cell(slot)));
        session.tap(KeyCode::Digit1);
        session.scroll(-1.);
        assert!(session.actions().is_empty());
        // Closing hands the same keys back to the hotbar.
        session.tap(KeyCode::KeyE);
        session.tap(KeyCode::Digit5);
        session.tap(KeyCode::KeyQ);
        session.scroll(-1.);
        assert_eq!(
            session.actions(),
            [
                InventoryAction::Close,
                InventoryAction::Select(4),
                InventoryAction::Drop { all: false },
                InventoryAction::Select(5),
            ]
        );
    }
}
