//! Key bindings loaded from the shipped keymap and the player's own file.
use std::{fs, io, path::Path, str::FromStr};

use bevy::prelude::*;
use serde::{Deserialize, de::IntoDeserializer};
use serde_json::{Map, Value};

use super::{
    Action,
    context::{Condition, Fact, Facts},
};
use crate::i18n::Locale;

/// Anything that can trigger a binding. A wheel notch is a press without a release.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    Keyboard(KeyCode),
    Mouse(MouseButton),
    WheelUp,
    WheelDown,
}

impl From<KeyCode> for Key {
    /// Keep both sides of a modifier apart, since each has its own release.
    fn from(code: KeyCode) -> Self {
        Self::Keyboard(code)
    }
}

impl From<MouseButton> for Key {
    /// Buttons need no translation.
    fn from(button: MouseButton) -> Self {
        Self::Mouse(button)
    }
}

impl Key {
    /// Names used in keymap files, by physical position on a US keyboard.
    const NAMES: &[(&str, Self)] = &[
        ("mouse_left", Self::Mouse(MouseButton::Left)),
        ("mouse_right", Self::Mouse(MouseButton::Right)),
        ("mouse_middle", Self::Mouse(MouseButton::Middle)),
        ("mouse_back", Self::Mouse(MouseButton::Back)),
        ("mouse_forward", Self::Mouse(MouseButton::Forward)),
        ("wheel_up", Self::WheelUp),
        ("wheel_down", Self::WheelDown),
        ("shift", Self::Keyboard(KeyCode::ShiftLeft)),
        ("ctrl", Self::Keyboard(KeyCode::ControlLeft)),
        ("alt", Self::Keyboard(KeyCode::AltLeft)),
        ("super", Self::Keyboard(KeyCode::SuperLeft)),
        ("space", Self::Keyboard(KeyCode::Space)),
        ("enter", Self::Keyboard(KeyCode::Enter)),
        ("numpad_enter", Self::Keyboard(KeyCode::NumpadEnter)),
        ("escape", Self::Keyboard(KeyCode::Escape)),
        ("tab", Self::Keyboard(KeyCode::Tab)),
        ("backspace", Self::Keyboard(KeyCode::Backspace)),
        ("delete", Self::Keyboard(KeyCode::Delete)),
        ("insert", Self::Keyboard(KeyCode::Insert)),
        ("home", Self::Keyboard(KeyCode::Home)),
        ("end", Self::Keyboard(KeyCode::End)),
        ("page_up", Self::Keyboard(KeyCode::PageUp)),
        ("page_down", Self::Keyboard(KeyCode::PageDown)),
        ("up", Self::Keyboard(KeyCode::ArrowUp)),
        ("down", Self::Keyboard(KeyCode::ArrowDown)),
        ("left", Self::Keyboard(KeyCode::ArrowLeft)),
        ("right", Self::Keyboard(KeyCode::ArrowRight)),
        ("caps_lock", Self::Keyboard(KeyCode::CapsLock)),
        ("minus", Self::Keyboard(KeyCode::Minus)),
        ("equal", Self::Keyboard(KeyCode::Equal)),
        ("comma", Self::Keyboard(KeyCode::Comma)),
        ("period", Self::Keyboard(KeyCode::Period)),
        ("slash", Self::Keyboard(KeyCode::Slash)),
        ("semicolon", Self::Keyboard(KeyCode::Semicolon)),
        ("quote", Self::Keyboard(KeyCode::Quote)),
        ("backquote", Self::Keyboard(KeyCode::Backquote)),
        ("backslash", Self::Keyboard(KeyCode::Backslash)),
        ("bracket_left", Self::Keyboard(KeyCode::BracketLeft)),
        ("bracket_right", Self::Keyboard(KeyCode::BracketRight)),
        ("a", Self::Keyboard(KeyCode::KeyA)),
        ("b", Self::Keyboard(KeyCode::KeyB)),
        ("c", Self::Keyboard(KeyCode::KeyC)),
        ("d", Self::Keyboard(KeyCode::KeyD)),
        ("e", Self::Keyboard(KeyCode::KeyE)),
        ("f", Self::Keyboard(KeyCode::KeyF)),
        ("g", Self::Keyboard(KeyCode::KeyG)),
        ("h", Self::Keyboard(KeyCode::KeyH)),
        ("i", Self::Keyboard(KeyCode::KeyI)),
        ("j", Self::Keyboard(KeyCode::KeyJ)),
        ("k", Self::Keyboard(KeyCode::KeyK)),
        ("l", Self::Keyboard(KeyCode::KeyL)),
        ("m", Self::Keyboard(KeyCode::KeyM)),
        ("n", Self::Keyboard(KeyCode::KeyN)),
        ("o", Self::Keyboard(KeyCode::KeyO)),
        ("p", Self::Keyboard(KeyCode::KeyP)),
        ("q", Self::Keyboard(KeyCode::KeyQ)),
        ("r", Self::Keyboard(KeyCode::KeyR)),
        ("s", Self::Keyboard(KeyCode::KeyS)),
        ("t", Self::Keyboard(KeyCode::KeyT)),
        ("u", Self::Keyboard(KeyCode::KeyU)),
        ("v", Self::Keyboard(KeyCode::KeyV)),
        ("w", Self::Keyboard(KeyCode::KeyW)),
        ("x", Self::Keyboard(KeyCode::KeyX)),
        ("y", Self::Keyboard(KeyCode::KeyY)),
        ("z", Self::Keyboard(KeyCode::KeyZ)),
        ("0", Self::Keyboard(KeyCode::Digit0)),
        ("1", Self::Keyboard(KeyCode::Digit1)),
        ("2", Self::Keyboard(KeyCode::Digit2)),
        ("3", Self::Keyboard(KeyCode::Digit3)),
        ("4", Self::Keyboard(KeyCode::Digit4)),
        ("5", Self::Keyboard(KeyCode::Digit5)),
        ("6", Self::Keyboard(KeyCode::Digit6)),
        ("7", Self::Keyboard(KeyCode::Digit7)),
        ("8", Self::Keyboard(KeyCode::Digit8)),
        ("9", Self::Keyboard(KeyCode::Digit9)),
        ("f1", Self::Keyboard(KeyCode::F1)),
        ("f2", Self::Keyboard(KeyCode::F2)),
        ("f3", Self::Keyboard(KeyCode::F3)),
        ("f4", Self::Keyboard(KeyCode::F4)),
        ("f5", Self::Keyboard(KeyCode::F5)),
        ("f6", Self::Keyboard(KeyCode::F6)),
        ("f7", Self::Keyboard(KeyCode::F7)),
        ("f8", Self::Keyboard(KeyCode::F8)),
        ("f9", Self::Keyboard(KeyCode::F9)),
        ("f10", Self::Keyboard(KeyCode::F10)),
        ("f11", Self::Keyboard(KeyCode::F11)),
        ("f12", Self::Keyboard(KeyCode::F12)),
    ];

    /// Treat both sides of a modifier as the left one, which bindings name.
    fn unified(self) -> Self {
        match self {
            Self::Keyboard(KeyCode::ShiftRight) => KeyCode::ShiftLeft.into(),
            Self::Keyboard(KeyCode::ControlRight) => {
                KeyCode::ControlLeft.into()
            },
            Self::Keyboard(KeyCode::AltRight) => KeyCode::AltLeft.into(),
            Self::Keyboard(KeyCode::SuperRight) => KeyCode::SuperLeft.into(),
            key => key,
        }
    }

    /// Name the key as it is printed on a keyboard, or as players call the button.
    fn label(self, locale: &Locale<'_>) -> String {
        let name = Self::NAMES.iter().find(|(_, key)| *key == self);
        let name = name.map_or("", |(name, _)| name);
        let digits = |rest: &str| rest.bytes().all(|b| b.is_ascii_digit());
        if name.len() == 1 || name.strip_prefix('f').is_some_and(digits) {
            name.to_ascii_uppercase()
        } else {
            locale.text(&format!("key.{name}")).to_owned()
        }
    }

    /// Report a wheel notch, which is over as soon as it starts.
    pub(crate) fn is_wheel(self) -> bool {
        matches!(self, Self::WheelUp | Self::WheelDown)
    }
}

/// Held modifiers as a bit set in the order of [`Self::KEYS`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Modifiers(u8);

impl Modifiers {
    const KEYS: [(&str, KeyCode); 4] = [
        ("ctrl", KeyCode::ControlLeft),
        ("shift", KeyCode::ShiftLeft),
        ("alt", KeyCode::AltLeft),
        ("super", KeyCode::SuperLeft),
    ];
}

impl FromIterator<Key> for Modifiers {
    /// Pick the modifiers out of all held keys.
    fn from_iter<T: IntoIterator<Item = Key>>(keys: T) -> Self {
        Self(keys.into_iter().map(Key::unified).fold(0, |held, key| {
            let index = Self::KEYS
                .iter()
                .position(|(_, code)| key == Key::Keyboard(*code));
            held | index.map_or(0, |index| 1 << index)
        }))
    }
}

/// A key with its modifiers, written like `ctrl-q`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Chord {
    key: Key,
    modifiers: Modifiers,
}

impl FromStr for Chord {
    type Err = String;

    /// Read any modifiers in front of the key.
    fn from_str(source: &str) -> Result<Self, String> {
        let mut parts = source.split('-');
        let name = parts.next_back().unwrap_or_default();
        let &(_, key) = Key::NAMES
            .iter()
            .find(|(known, _)| *known == name)
            .ok_or_else(|| format!("unknown key `{name}`"))?;
        let mut modifiers = Modifiers::default();
        for part in parts {
            let index = Modifiers::KEYS
                .iter()
                .position(|(known, _)| *known == part)
                .ok_or_else(|| format!("unknown modifier `{part}`"))?;
            modifiers.0 |= 1 << index;
        }
        Ok(Self { key, modifiers })
    }
}

/// A parsed binding without an action hides earlier rules for the same key.
struct Binding {
    chord: Chord,
    condition: Option<Condition>,
    action: Option<Action>,
}

/// One group in a keymap file, whose bindings keep the order of the file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Section {
    context: Option<String>,
    bindings: Map<String, Value>,
}

/// Every rule in file order. The player's rules follow the shipped ones and win over them.
#[derive(Resource)]
pub(crate) struct Keymap(Vec<Binding>);

impl Default for Keymap {
    /// Load the shipped bindings.
    fn default() -> Self {
        let mut keymap = Self(Vec::new());
        let problems = keymap
            .extend(include_str!("../../../../assets/keymap.json"))
            .expect("the embedded keymap is valid JSON");
        debug_assert!(problems.is_empty(), "{problems:?}");
        keymap
    }
}

impl Keymap {
    /// Overlay the player's file, if there is one, on the shipped bindings.
    pub(crate) fn load(path: &Path) -> Self {
        let mut keymap = Self::default();
        let shipped = keymap.0.len();
        let source = match fs::read_to_string(path) {
            Ok(source) => source,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return keymap,
            Err(err) => {
                tracing::warn!(
                    "cannot read {}: {err}, using the default keys",
                    path.display()
                );
                return keymap;
            },
        };
        match keymap.extend(&source) {
            Ok(problems) => {
                for problem in problems {
                    tracing::warn!("ignored {problem} in {}", path.display());
                }
                tracing::info!(
                    "loaded {} key bindings from {}",
                    keymap.0.len() - shipped,
                    path.display()
                );
            },
            Err(err) => tracing::warn!(
                "cannot parse {}: {err}, using the default keys",
                path.display()
            ),
        }
        keymap
    }

    /// Append the valid rules of a file and describe the others.
    fn extend(&mut self, json: &str) -> serde_json::Result<Vec<String>> {
        let mut problems = Vec::new();
        for section in serde_json::from_str::<Vec<Value>>(json)? {
            let Section { context, bindings } =
                match Section::deserialize(section) {
                    Ok(section) => section,
                    Err(err) => {
                        problems.push(format!("section ({err})"));
                        continue;
                    },
                };
            let condition =
                match context.as_deref().map(Condition::from_str).transpose() {
                    Ok(condition) => condition,
                    Err(err) => {
                        let context = context.unwrap_or_default();
                        problems.push(format!("context `{context}` ({err})"));
                        continue;
                    },
                };
            for (keys, action) in bindings {
                let action = match &action {
                    Value::Null => Ok(None),
                    Value::String(name) => {
                        Action::from_str(name.as_str()).map(Some)
                    },
                    other => {
                        Err(format!("`{other}` is neither an action nor null"))
                    },
                };
                match Chord::from_str(keys.as_str())
                    .and_then(|chord| Ok((chord, action?)))
                {
                    // Only diagnostics need the original spelling of a chord.
                    Ok((chord, action)) => self.0.push(Binding {
                        chord,
                        condition: condition.clone(),
                        action,
                    }),
                    Err(err) => {
                        problems.push(format!("binding `{keys}` ({err})"));
                    },
                }
            }
        }
        Ok(problems)
    }

    /// Name the key that triggers an action, preferring the one that works in the world.
    pub(crate) fn label(&self, action: Action, locale: &Locale<'_>) -> String {
        let places: [&[Fact]; 3] = [
            &[Fact::World],
            &[Fact::Inventory, Fact::Slot],
            &[Fact::Menu, Fact::Handbook],
        ];
        let chord = places.into_iter().find_map(|place| {
            let mut facts = Facts::default();
            for &fact in place {
                facts.set(fact, true);
            }
            // A later rule of the player can have taken the key away.
            let mut chords = self.0.iter().map(|binding| binding.chord);
            chords.find(|chord| {
                self.resolve(chord.key, chord.modifiers, facts) == Some(action)
            })
        });
        let Some(Chord { key, modifiers }) = chord else {
            return locale.text("key.unbound").to_owned();
        };
        let mut label = String::new();
        for (index, (_, code)) in Modifiers::KEYS.into_iter().enumerate() {
            if modifiers.0 & (1 << index) != 0 {
                label.push_str(&Key::from(code).label(locale));
                label.push_str(" + ");
            }
        }
        label.push_str(&key.label(locale));
        label
    }

    /// Find what a key does now.
    ///
    /// Extra modifiers are allowed, since sprinting must not disable walking. The rule that
    /// names the most held modifiers wins, and then the last one.
    pub(crate) fn resolve(
        &self,
        key: Key,
        held: Modifiers,
        facts: Facts,
    ) -> Option<Action> {
        let key = key.unified();
        self.0
            .iter()
            .filter(|binding| {
                let Chord { key: k, modifiers } = binding.chord;
                k == key
                    && modifiers.0 & held.0 == modifiers.0
                    && binding
                        .condition
                        .as_ref()
                        .is_none_or(|condition| condition.holds(facts))
            })
            .max_by_key(|binding| binding.chord.modifiers.0.count_ones())?
            .action
    }
}

impl FromStr for Action {
    type Err = String;

    /// Read the snake case name, counting hotbar slots from one.
    fn from_str(name: &str) -> Result<Self, String> {
        if let Some(slot) = name.strip_prefix("hotbar_")
            && let Ok(slot @ 1..=10) = slot.parse::<u8>()
        {
            return Ok(Self::Hotbar(slot - 1));
        }
        Self::deserialize(name.into_deserializer())
            .map_err(|err: serde::de::value::Error| err.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::{super::context::Fact, *};

    impl Keymap {
        /// Resolve a key written as in a keymap file.
        fn action(&self, keys: &str, facts: &[Fact]) -> Option<Action> {
            let Chord { key, modifiers } = Chord::from_str(keys).unwrap();
            let mut now = Facts::default();
            for &fact in facts {
                now.set(fact, true);
            }
            self.resolve(key, modifiers, now)
        }
    }

    /// The same key serves whoever owns the input.
    #[test]
    fn shipped_keys_follow_the_context() {
        use Action::*;
        use Fact::*;
        let keymap = Keymap::default();
        // Swapping must remain a named action without displacing either view control.
        let swap = Action::from_str("swap_offhand").unwrap();
        for (keys, facts, expected) in [
            ("x", &[World][..], Some(swap)),
            ("x", &[Inventory, Slot], Some(swap)),
            ("x", &[Inventory, Slot, Carrying], None),
            ("x", &[Inventory], None),
            ("x", &[Menu], None),
            ("f", &[World], Some(ToggleFly)),
            ("b", &[World], Some(PlaceBasket)),
            ("b", &[Inventory, Slot], None),
            ("f5", &[World], Some(TogglePerspective)),
            ("5", &[World][..], Some(Hotbar(4))),
            ("5", &[Inventory], None),
            ("5", &[Inventory, Slot], Some(Hotbar(4))),
            ("5", &[Inventory, Slot, Carrying], None),
            ("5", &[Menu], None),
            ("wheel_down", &[World], Some(HotbarNext)),
            ("wheel_down", &[Inventory, Slot], Some(SlotPush)),
            ("wheel_down", &[Inventory], None),
            ("q", &[World], Some(Drop)),
            ("ctrl-q", &[World], Some(DropStack)),
            ("ctrl-w", &[World], Some(MoveForward)),
            ("shift-mouse_right", &[World], Some(UseItem)),
            ("shift-mouse_right", &[Inventory], Some(SlotSecondary)),
            ("ctrl-shift-mouse_left", &[Inventory], Some(SlotQuickMove)),
            ("escape", &[World], Some(Back)),
            ("escape", &[Inventory], Some(ToggleInventory)),
            ("escape", &[Menu], Some(Back)),
            ("escape", &[Menu, Composing], None),
            ("enter", &[Menu], Some(Confirm)),
            ("enter", &[Menu, Composing], None),
            ("f3", &[Menu], None),
            ("f11", &[Menu], Some(ToggleFullscreen)),
            ("h", &[World], Some(OpenHandbook)),
            ("h", &[Inventory, Chest, Slot, Carrying], Some(OpenHandbook)),
            ("h", &[Menu], None),
            ("h", &[Menu, Handbook], Some(OpenHandbook)),
            ("e", &[Menu, Handbook], Some(Back)),
            ("h", &[Menu, Handbook, Typing], None),
            ("e", &[Menu, Handbook, Typing], None),
            ("escape", &[Menu, Handbook, Typing], Some(Back)),
        ] {
            let found = keymap.action(keys, facts);
            assert_eq!(found, expected, "{keys} {facts:?}");
        }
    }

    /// The guides name the keys that work now, in the language of the game.
    #[test]
    fn labels_follow_the_bindings() {
        use crate::{Settings, i18n::Lang};
        use bevy::ecs::system::RunSystemOnce;
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("keymap.json");
        let mut world = World::new();
        world.init_resource::<Lang>();
        world.insert_resource(Settings::builder().language("zh_cn").build());
        let mut label = |rules: &str, action: Action| {
            fs::write(&path, rules).unwrap();
            let keymap = Keymap::load(&path);
            world
                .run_system_once(move |locale: Locale<'_>| {
                    keymap.label(action, &locale)
                })
                .unwrap()
        };
        let free = r#"{"context": "world || inventory || handbook",
            "bindings": {"h": null}}"#;
        let moved = r#"{"context": "world",
            "bindings": {"ctrl-j": "open_handbook"}}"#;
        for (rules, action, expected) in [
            ("[]".to_owned(), Action::OpenHandbook, "H"),
            ("[]".to_owned(), Action::Attack, "左键"),
            (
                format!("[{free}, {moved}]"),
                Action::OpenHandbook,
                "Ctrl + J",
            ),
            (format!("[{free}]"), Action::OpenHandbook, "未设置"),
        ] {
            assert_eq!(label(&rules, action), expected, "{rules}");
        }
        // Every key that a player can choose has a name of its own.
        let names = world
            .run_system_once(|locale: Locale<'_>| {
                Key::NAMES
                    .iter()
                    .map(|(_, key)| key.label(&locale))
                    .collect::<Vec<_>>()
            })
            .unwrap();

        assert!(
            !names.iter().any(|name| name.starts_with("key.")),
            "{names:?}"
        );
    }

    /// Player rules replace, add and remove keys, and one mistake spares the others.
    #[test]
    fn player_rules_override_shipped_ones() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("keymap.json");
        fs::write(
            &path,
            r#"[
                {"context": "world", "bindings": {
                    "q": null, "g": "drop", "hyper-x": "jump", "j": "fly_away"
                }},
                {"context": "world && flying", "bindings": {"w": "sprint"}},
                {"context": "nowhere", "bindings": {"e": null}}
            ]"#,
        )
        .unwrap();
        let keymap = Keymap::load(&path);
        let world = [Fact::World];
        assert_eq!(keymap.action("q", &world), None);
        assert_eq!(keymap.action("ctrl-q", &world), Some(Action::DropStack));
        assert_eq!(keymap.action("g", &world), Some(Action::Drop));
        assert_eq!(keymap.action("j", &world), None);
        assert_eq!(keymap.action("w", &world), Some(Action::MoveForward));
        assert_eq!(
            keymap.action("w", &[Fact::World, Fact::Flying]),
            Some(Action::Sprint)
        );
        assert_eq!(keymap.action("e", &world), Some(Action::ToggleInventory));
        // A world-only override leaves Q active over a slot; a global unbind removes it.
        let slot = [Fact::Inventory, Fact::Slot];
        assert_eq!(keymap.action("q", &slot), Some(Action::Drop));
        assert_eq!(keymap.action("g", &slot), None);
        fs::write(&path, r#"[{"bindings": {"q": null}}]"#).unwrap();
        let keymap = Keymap::load(&path);
        assert_eq!(keymap.action("q", &slot), None);
        assert_eq!(keymap.action("q", &world), None);
        assert_eq!(keymap.action("ctrl-q", &slot), Some(Action::DropStack));
        // A broken file leaves every shipped key in place.
        fs::write(&path, "[{").unwrap();
        let keymap = Keymap::load(&path);
        assert_eq!(keymap.action("q", &world), Some(Action::Drop));
        assert_eq!(keymap.0.len(), Keymap::default().0.len());
    }

    /// Rules of one section keep their order, and a wrong type spoils only its own rule.
    #[test]
    fn file_order_and_wrong_types() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("keymap.json");
        fs::write(
            &path,
            r#"[
                {"bindings": {
                    "shift-x": "drop_stack", "ctrl-x": "drop",
                    "y": false, "q": null
                }},
                {"context": 5, "bindings": {"e": null}},
                {"bindings": ["f"]},
                7
            ]"#,
        )
        .unwrap();
        let keymap = Keymap::load(&path);
        let world = [Fact::World];
        assert_eq!(keymap.action("ctrl-shift-x", &world), Some(Action::Drop));
        assert_eq!(keymap.action("q", &world), None);
        assert_eq!(keymap.action("e", &world), Some(Action::ToggleInventory));
    }
}
