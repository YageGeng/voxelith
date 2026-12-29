//! Named actions behind every key, mouse button and wheel notch.
//!
//! Systems ask for an [`Action`], and the [`Keymap`] decides which key triggers it under which
//! conditions. Mouse look, touch scrolling of lists and clicks on widgets stay direct.
mod context;
mod keymap;

use bevy::{input::mouse::MouseScrollUnit, prelude::*, window::WindowEvent};
use serde::Deserialize;

// Only input processing needs to construct a full set of facts.
pub(crate) use context::Fact;
use context::Facts;
pub(crate) use keymap::{Key, Keymap, Modifiers};

/// Something the player can do with a key. Keymap files use the snake case names.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Action {
    MoveForward,
    MoveBack,
    MoveLeft,
    MoveRight,
    /// Also climbs while flying or swimming.
    Jump,
    Descend,
    Sprint,
    ToggleFly,
    /// Cycle the local view without changing movement or aim.
    TogglePerspective,
    Attack,
    Use,
    /// Use the held item without opening the chest it points at.
    UseItem,
    /// Put the basket from the back down where the crosshair points.
    PlaceBasket,
    /// Go on to the next way to use the tool in the hand, such as a hammer on hot metal.
    SwitchMode,
    /// Select this slot, or exchange it with the hovered cell. Written `hotbar_1` to `hotbar_10`.
    #[serde(skip)]
    Hotbar(u8),
    HotbarPrevious,
    HotbarNext,
    /// Exchange the selected or hovered cell with the off-hand when the cursor is empty.
    SwapOffhand,
    /// Throw one item from the hand or the hovered cell.
    Drop,
    DropStack,
    ToggleInventory,
    /// Look up what the crosshair or the pointer is on. It also closes the handbook.
    OpenHandbook,
    /// Look at the whole map. It also closes the map.
    OpenMap,
    /// Show the small map in the corner, or hide it.
    ToggleMinimap,
    /// Take, put down or split over the cells of a drag.
    SlotPrimary,
    /// Take half or put down single items.
    SlotSecondary,
    SlotQuickMove,
    SlotPush,
    SlotPull,
    Back,
    Confirm,
    ToggleDebug,
    /// Outline the room around the player, or mark where the wind gets in.
    ToggleRooms,
    ToggleFullscreen,
}

/// Collect wheel motion until it adds up to whole notches.
#[derive(Default)]
pub(crate) struct Wheel(f32);

impl Wheel {
    /// Touchpad motion that counts as one notch.
    const PIXELS: f32 = 44.;

    /// Turn motion into a wheel key and its number of notches.
    #[expect(
        clippy::cast_sign_loss,
        reason = "an absolute value has no sign to lose"
    )]
    pub(crate) fn turn(
        &mut self,
        unit: MouseScrollUnit,
        delta: f32,
    ) -> Option<(Key, u8)> {
        // Reversing must not first work off motion in the old direction.
        if self.0 * delta < 0. {
            self.0 = 0.;
        }
        self.0 += match unit {
            MouseScrollUnit::Line => delta,
            MouseScrollUnit::Pixel => delta / Self::PIXELS,
        };
        let notches = self.0.trunc();
        self.0 -= notches;
        let key = if notches > 0. {
            Key::WheelUp
        } else {
            Key::WheelDown
        };
        // Casting saturates, and no stack needs more steps.
        (notches != 0.).then_some((key, notches.abs() as u8))
    }
}

/// One window event of this frame, with the modifiers held at that moment.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Signal {
    Press(Key, Modifiers),
    Release(Key),
    Wheel {
        unit: MouseScrollUnit,
        delta: f32,
        modifiers: Modifiers,
    },
    Moved(Vec2),
    /// The pointer or the layout under it is gone, so no gesture can go on.
    Cancel,
}

/// The actions triggered by the player in this frame.
///
/// This is the only reader of key and button events. An open container replays the signals,
/// because its bindings depend on the cell under the pointer at each of them.
#[derive(Resource, Default)]
pub(crate) struct Input {
    /// Conditions sampled before any system of the frame changed them.
    pub(crate) facts: Facts,
    pub(crate) signals: Vec<Signal>,
    /// Every key that is down. It keeps the action of its press, or the lack of one, until the
    /// facts change, so holding Use survives Shift.
    held: Vec<(Key, Option<Action>)>,
    /// Keep the triggering key so two bindings for one action have independent releases.
    started: Vec<(Action, Key, u8)>,
    released: Vec<Key>,
    /// Another window took all keys away in this frame, so none of them really went up.
    lost: bool,
    wheel: Wheel,
}

impl Input {
    /// Report an action that started in this frame.
    pub(crate) fn just_pressed(&self, action: Action) -> bool {
        self.just_pressed_key(action).is_some()
    }

    /// Identify the first physical press of this action, even for a same-frame tap.
    pub(crate) fn just_pressed_key(&self, action: Action) -> Option<Key> {
        self.started
            .iter()
            .find_map(|&(started, key, _)| (started == action).then_some(key))
    }

    /// Test the original key without allowing another binding to keep a hold alive.
    pub(crate) fn key_down(&self, key: Key) -> bool {
        self.held.iter().any(|(held, _)| *held == key)
    }

    /// Report an action whose key is down.
    pub(crate) fn pressed(&self, action: Action) -> bool {
        self.held.iter().any(|(_, held)| *held == Some(action))
    }

    /// Detect an interrupted press even when this key went down again in the same frame.
    pub(crate) fn just_released(&self, key: Key) -> bool {
        self.released.contains(&key)
    }

    /// Tell whether the keys of this frame went to another window instead of going up.
    pub(crate) fn lost_keys(&self) -> bool {
        self.lost
    }

    /// Visit the actions that started in this frame, with their wheel notches.
    pub(crate) fn started(&self) -> impl Iterator<Item = (Action, u8)> {
        self.started
            .iter()
            .map(|&(action, _, notches)| (action, notches))
    }

    /// Resolve every event once and in order, before menus and gameplay read them.
    pub(crate) fn update(
        mut input: ResMut<'_, Self>,
        keymap: Res<'_, Keymap>,
        now: context::Situation<'_, '_>,
        mut events: MessageReader<'_, '_, WindowEvent>,
    ) {
        let input = &mut *input;
        input.signals.clear();
        input.started.clear();
        input.released.clear();
        input.lost = false;
        let facts = Facts::from(now);
        // A key held across a screen change follows its new context without a new press.
        if facts != input.facts {
            input.facts = facts;
            input.wheel = Wheel::default();
            let modifiers = input.modifiers();
            for (key, action) in &mut input.held {
                *action = keymap.resolve(*key, modifiers, facts);
            }
        }
        for event in events.read() {
            match event {
                WindowEvent::KeyboardInput(e) if !e.repeat => {
                    input.key(&keymap, e.key_code.into(), e.state.is_pressed());
                },
                WindowEvent::MouseButtonInput(e) => {
                    input.key(&keymap, e.button.into(), e.state.is_pressed());
                },
                WindowEvent::MouseWheel(e) => {
                    let modifiers = input.modifiers();
                    input.signals.push(Signal::Wheel {
                        unit: e.unit,
                        delta: e.y,
                        modifiers,
                    });
                    if let Some((key, notches)) = input.wheel.turn(e.unit, e.y)
                        && let Some(action) = input.resolve(&keymap, key)
                    {
                        input.started.push((action, key, notches));
                    }
                },
                WindowEvent::CursorMoved(e) => {
                    input.signals.push(Signal::Moved(e.position));
                },
                WindowEvent::CursorLeft(_) | WindowEvent::WindowResized(_) => {
                    input.signals.push(Signal::Cancel);
                },
                // Another window receives the releases.
                WindowEvent::WindowFocused(e) if !e.focused => {
                    input.signals.push(Signal::Cancel);
                    input.lost = true;
                    // Every physical key loses ownership, even across immediate refocus.
                    input
                        .released
                        .extend(input.held.drain(..).map(|(key, _)| key));
                },
                _ => {},
            }
        }
    }

    /// Track one key and record what it triggers.
    fn key(&mut self, keymap: &Keymap, key: Key, pressed: bool) {
        // A press can repeat after its release got lost.
        if let Some(index) = self.held.iter().position(|(held, _)| *held == key)
        {
            self.held.swap_remove(index);
            if !pressed {
                self.released.push(key);
            }
        }
        if !pressed {
            self.signals.push(Signal::Release(key));
            return;
        }
        // The key itself can be a modifier.
        self.held.push((key, None));
        self.signals.push(Signal::Press(key, self.modifiers()));
        let action = self.resolve(keymap, key);
        if let Some((_, held)) = self.held.last_mut() {
            *held = action;
        }
        self.started.extend(action.map(|action| (action, key, 1)));
    }

    /// Collect the modifiers held at this point of the frame.
    fn modifiers(&self) -> Modifiers {
        self.held.iter().map(|(key, _)| *key).collect()
    }

    /// Look up a key, unless an earlier event of this frame hands the keys to another screen.
    fn resolve(&self, keymap: &Keymap, key: Key) -> Option<Action> {
        let leaving =
            [Action::ToggleInventory, Action::OpenHandbook, Action::Back]
                .into_iter()
                .any(|action| self.just_pressed(action));
        if leaving {
            return None;
        }
        keymap.resolve(key, self.modifiers(), self.facts)
    }
}

/// Resolve bindings for menus and gameplay alike.
pub(crate) struct InputPlugin;

impl Plugin for InputPlugin {
    /// Work without a window too, where nothing else registers its events.
    fn build(&self, app: &mut App) {
        app.add_message::<WindowEvent>()
            .init_resource::<Keymap>()
            .init_resource::<Input>()
            .add_systems(PreUpdate, Input::update);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientState, InventoryScreen, tests::Harness};
    use bevy::{
        input::{
            ButtonState,
            mouse::{MouseButtonInput, MouseWheel},
            touch::TouchPhase,
        },
        state::app::StatesPlugin,
    };

    impl Input {
        /// Resolve input in a played world without any other gameplay.
        fn app() -> App {
            let mut app = App::new();
            app.add_plugins((StatesPlugin, InputPlugin))
                .insert_state(ClientState::Playing)
                .init_resource::<InventoryScreen>();
            app.update();
            app
        }

        /// Replace the shipped bindings.
        pub(crate) fn bind(app: &mut App, json: &str) {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join("keymap.json");
            std::fs::write(&path, json).unwrap();
            app.insert_resource(Keymap::load(&path));
        }

        /// Queue a real edge of the right button for binding and pointer tests.
        pub(crate) fn right(app: &mut App, state: ButtonState) {
            Self::mouse(app, MouseButton::Right, state);
        }

        /// Queue a real edge of any button.
        pub(crate) fn mouse(
            app: &mut App,
            button: MouseButton,
            state: ButtonState,
        ) {
            app.world_mut().write_message(WindowEvent::from(
                MouseButtonInput {
                    button,
                    state,
                    window: Entity::PLACEHOLDER,
                },
            ));
        }
    }

    impl Harness {
        /// Turn the wheel by whole notches, away from the player when positive.
        pub(crate) fn turn_wheel(app: &mut App, notches: f32) {
            app.world_mut().write_message(WindowEvent::from(MouseWheel {
                unit: MouseScrollUnit::Line,
                x: 0.,
                y: notches,
                window: Entity::PLACEHOLDER,
                phase: TouchPhase::Moved,
            }));
        }
    }

    /// A held key keeps its action while modifiers change, then follows a new context.
    #[test]
    fn held_keys_keep_their_action() {
        let mut app = Input::app();
        Input::right(&mut app, ButtonState::Pressed);
        app.update();
        assert!(app.world().resource::<Input>().just_pressed(Action::Use));
        Harness::press_key(&mut app, KeyCode::ShiftRight);
        app.update();
        let input = app.world().resource::<Input>();
        assert!(input.pressed(Action::Use) && !input.pressed(Action::UseItem));
        assert!(input.just_pressed(Action::Descend));
        assert!(!input.just_pressed(Action::Use));
        // An open container takes the button over without a new press.
        *app.world_mut().resource_mut::<InventoryScreen>() =
            InventoryScreen::Backpack;
        app.update();
        let input = app.world().resource::<Input>();
        assert!(!input.pressed(Action::Use));
        assert!(input.pressed(Action::SlotSecondary));
        assert_eq!(input.started().count(), 0);
        Input::right(&mut app, ButtonState::Released);
        app.update();
        let input = app.world().resource::<Input>();
        assert!(input.just_released(MouseButton::Right.into()));
        assert!(!input.pressed(Action::SlotSecondary));
    }

    /// Each press uses the modifiers of its own moment, and an unbound press stays unbound.
    #[test]
    fn modifiers_apply_in_event_order() {
        let mut app = Input::app();
        Input::bind(
            &mut app,
            r#"[{"context": "world", "bindings": {"ctrl-p": "jump"}}]"#,
        );
        Harness::press_key(&mut app, KeyCode::KeyQ);
        Harness::press_key(&mut app, KeyCode::KeyP);
        Harness::press_key(&mut app, KeyCode::ControlLeft);
        app.update();
        let input = app.world().resource::<Input>();
        assert_eq!(
            input.started().collect::<Vec<_>>(),
            [(Action::Drop, 1), (Action::Sprint, 1)]
        );
        app.update();
        assert!(!app.world().resource::<Input>().pressed(Action::Jump));
        Harness::release_key(&mut app, KeyCode::KeyP);
        Harness::press_key(&mut app, KeyCode::KeyP);
        app.update();
        assert!(app.world().resource::<Input>().pressed(Action::Jump));
    }

    /// Keys after the one that opens a screen no longer belong to the world.
    #[test]
    fn keys_after_a_screen_change_are_ignored() {
        let mut app = Input::app();
        for key in [KeyCode::Digit3, KeyCode::KeyE, KeyCode::KeyQ] {
            Harness::press_key(&mut app, key);
        }
        app.update();
        let input = app.world().resource::<Input>();
        assert_eq!(
            input.started().collect::<Vec<_>>(),
            [(Action::Hotbar(2), 1), (Action::ToggleInventory, 1)]
        );
    }

    /// Releases that go to another window must not leave a key stuck.
    #[test]
    fn focus_loss_releases_everything() {
        let mut app = Input::app();
        Harness::press_key(&mut app, KeyCode::KeyW);
        app.update();
        assert!(app.world().resource::<Input>().pressed(Action::MoveForward));
        app.world_mut().write_message(WindowEvent::from(
            bevy::window::WindowFocused {
                window: Entity::PLACEHOLDER,
                focused: false,
            },
        ));
        app.update();
        let input = app.world().resource::<Input>();
        assert!(!input.pressed(Action::MoveForward));
        assert!(input.just_released(KeyCode::KeyW.into()));
    }

    /// Fractions add up to notches, and reversing starts from zero.
    #[test]
    fn wheel_counts_whole_notches() {
        let mut wheel = Wheel::default();
        let line = MouseScrollUnit::Line;
        assert_eq!(wheel.turn(line, 0.6), None);
        assert_eq!(wheel.turn(line, 0.6), Some((Key::WheelUp, 1)));
        assert_eq!(wheel.turn(line, -0.9), None);
        assert_eq!(wheel.turn(line, -2.2), Some((Key::WheelDown, 3)));
        assert_eq!(
            Wheel::default().turn(MouseScrollUnit::Pixel, 2. * Wheel::PIXELS),
            Some((Key::WheelUp, 2))
        );
    }
}
