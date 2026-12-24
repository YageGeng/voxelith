//! Replay the input of a frame over the open panel.
use bevy::{
    ecs::system::SystemParam,
    input::mouse::MouseScrollUnit,
    prelude::*,
    ui::{CalculatedClip, RelativeCursorPosition, UiGlobalTransform},
    ui_widgets::Scrollbar,
};
use voxelith_core::{
    BlockPos, ClickButton, GameMode, HeldSlot, InventoryAction, ItemId, SlotRef,
};

use super::{
    Catalog, Panel, Slot, SpreadPreview,
    gesture::{Cells, MenuMouse, Pointed},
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
    paused: Option<Res<'w, Paused>>,
    // Double clicks follow the wall clock even while the game time is scaled.
    time: Res<'w, Time<Real>>,
    panel: Single<
        'w,
        's,
        (&'static ComputedNode, &'static UiGlobalTransform),
        With<Panel>,
    >,
    scrollbar: Single<
        'w,
        's,
        (
            &'static ComputedNode,
            &'static UiGlobalTransform,
            &'static Visibility,
        ),
        With<Scrollbar>,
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
    /// The chest under the current gesture.
    chest: Local<'s, Option<BlockPos>>,
}

impl ScreenInput<'_, '_> {
    /// Report whether this frame's input was meant for the open container.
    pub(super) fn is_owner(&self) -> bool {
        self.input.facts.has(Fact::Inventory)
            && !self.paused.as_ref().is_some_and(|paused| paused.0)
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
            _ if self.panel.0.contains_point(*self.panel.1, point) => {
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
                MouseScrollUnit::Line => Slot::SIZE + Slot::GAP,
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
            // A press on this part of the frame belongs to Bevy until release.
            // Starting even an empty spread here would place items on the way out.
            if self.position.is_some_and(|pos| self.over_scrollbar(pos)) {
                self.mouse.cancel();
                return None;
            }
            let now = self.time.elapsed();
            let cells = Cells::from(&*actions);
            for action in self.mouse.press(&cells, button, pointed, quick, now)
            {
                actions.send(action);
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
