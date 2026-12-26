//! Write on a sign: one field on the color of its board, and two buttons.
use bevy::{
    ecs::system::SystemParam,
    input_focus::{
        FocusCause, InputFocus,
        tab_navigation::{TabGroup, TabIndex},
    },
    prelude::*,
    text::{EditableText, LineHeight, TextCursorStyle, TextEditChange},
    ui_widgets::Activate,
};
use voxelith_core::{BlockPos, SignText};
use voxelith_protocol::WriteSign;

use super::{InventoryScreen, InventoryView};
use crate::{
    Paused,
    i18n::LocalizedText,
    input::{Action, Fact, Input},
    interaction::Pointer,
    signs::Signs,
    ui::{Style, UiFont, palette},
};

/// The whole editor, which exists only while its sign is open.
#[derive(Component)]
pub(super) struct SignEditor(BlockPos);

/// The field with the last text that fits on a sign, including the caret.
#[derive(Component)]
pub(super) struct SignField(EditableText);

/// Tells what the empty field is for.
#[derive(Component)]
struct Placeholder;

/// Shows how much of the sign is left.
#[derive(Component)]
struct Counter;

/// Everything that leaving the editor touches.
#[derive(SystemParam)]
pub(super) struct Leaving<'w, 's> {
    view: InventoryView<'w, 's>,
    pointer: Pointer<'w, 's>,
    field: Option<Single<'w, 's, &'static SignField>>,
    signs: Res<'w, Signs>,
    requests: MessageWriter<'w, WriteSign>,
}

impl Leaving<'_, '_> {
    /// Close the editor, and send the text if the player wants to keep it.
    fn close(&mut self, keep: bool) {
        let InventoryScreen::Sign(pos) = *self.view.screen else {
            return;
        };
        if keep && let Some(field) = &self.field {
            let old = self.signs.get(pos).cloned().unwrap_or_default();
            match SignText::try_from(field.0.value().to_string()) {
                Ok(text) if text == old => {},
                Ok(text) => {
                    self.requests.write(WriteSign { pos, text });
                },
                Err(error) => {
                    tracing::warn!(
                        "kept the sign at {pos:?} as it is: {error}"
                    );
                },
            }
        }
        let closed = InventoryScreen::JustClosed;
        self.view.show(closed, &mut self.pointer);
    }
}

impl SignEditor {
    // The board and the ink of a sign in the world.
    const BOARD: Color = Color::srgb_u8(0xe0, 0xcb, 0xa8);
    const INK: Color = Color::srgb_u8(0x26, 0x1b, 0x12);
    const HINT: Color = Color::srgb_u8(0x8a, 0x75, 0x59);
    const EDGE: Color = Color::srgb_u8(0x80, 0x60, 0x3e);
    const FOCUSED: Color = Color::srgb_u8(0xb5, 0x8d, 0x5a);
    const PADDING: UiRect = UiRect::axes(Val::Px(20.), Val::Px(16.));

    /// Leave with a key, as with either button.
    pub(super) fn keys(input: Res<'_, Input>, mut leaving: Leaving<'_, '_>) {
        if !input.facts.has(Fact::Sign) {
            return;
        }
        if input.just_pressed(Action::ToggleInventory) {
            leaving.close(false);
        } else if input.just_pressed(Action::Confirm) {
            leaving.close(true);
        }
    }

    /// Bring the editor on the screen with its sign, and take it away with it.
    ///
    /// Death, a lost sign and the way out of the world only change the screen.
    pub(super) fn show(
        mut commands: Commands<'_, '_>,
        (screen, signs, font, paused): (
            Res<'_, InventoryScreen>,
            Res<'_, Signs>,
            Res<'_, UiFont>,
            Res<'_, Paused>,
        ),
        focus: Option<ResMut<'_, InputFocus>>,
        editor: Option<Single<'_, '_, (Entity, &Self)>>,
        parents: Query<'_, '_, &ChildOf>,
        field: Option<
            Single<'_, '_, (Entity, &mut BorderColor), With<SignField>>,
        >,
    ) {
        let open = match *screen {
            InventoryScreen::Sign(pos) => Some(pos),
            _ => None,
        };
        let (root, shown) = editor.map(|editor| (editor.0, editor.1.0)).unzip();
        if shown != open {
            if let Some(root) = root {
                commands.entity(root).despawn();
            }
            if let Some(pos) = open {
                let text = signs.get(pos).map_or("", SignText::as_str);
                Self::spawn(&mut commands, &font, pos, text);
            }
            return;
        }
        let (Some(field), Some(mut focus)) = (field, focus) else {
            return;
        };
        let (field, mut edge) = field.into_inner();
        // The window itself has the focus at first, and again after a click beside the field.
        let inside = focus.get().is_some_and(|focused| {
            parents
                .iter_ancestors(focused)
                .any(|above| Some(above) == root)
        });
        if !inside && !paused.0 {
            focus.set(field, FocusCause::Navigated);
        }
        edge.set_if_neq(BorderColor::all(if focus.get() == Some(field) {
            Self::FOCUSED
        } else {
            Self::EDGE
        }));
    }

    /// Take back whatever would not fit on a sign, and tell how much is left.
    ///
    /// This covers typing, pasting and input methods with the rule of the server.
    fn check(
        change: On<'_, '_, TextEditChange>,
        mut fields: Query<'_, '_, (&mut EditableText, &mut SignField)>,
        mut hint: Single<'_, '_, &mut Visibility, With<Placeholder>>,
        counter: Single<
            '_,
            '_,
            (&mut LocalizedText, &mut TextColor),
            With<Counter>,
        >,
    ) {
        let Ok((mut text, mut field)) = fields.get_mut(change.event_target())
        else {
            return;
        };
        let value = text.value().to_string();
        let value = if SignText::try_from(value.clone()).is_ok() {
            field.0 = text.clone();
            value
        } else {
            *text = field.0.clone();
            text.value().to_string()
        };
        // The letters of an input method take the place of the hint before they count.
        hint.set_if_neq(if value.is_empty() && !text.is_composing() {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
        let (mut label, mut color) = counter.into_inner();
        let (words, tone) = Self::count(&value);
        *label = words;
        color.set_if_neq(TextColor(tone));
    }

    /// Word the counter, which lights up as soon as either limit is reached.
    fn count(text: &str) -> (LocalizedText, Color) {
        let (chars, lines) = SignText::size(text);
        let full = chars >= SignText::MAX_CHARS || lines >= SignText::MAX_LINES;
        let label = LocalizedText::from("sign.count")
            .with("chars", chars.to_string())
            .with("max_chars", SignText::MAX_CHARS.to_string())
            .with("lines", lines.to_string())
            .with("max_lines", SignText::MAX_LINES.to_string());
        (label, if full { palette::GOLD } else { palette::MUTED })
    }

    /// Lay the editor out above the world.
    fn spawn(
        commands: &mut Commands<'_, '_>,
        font: &UiFont,
        pos: BlockPos,
        text: &str,
    ) {
        commands
            .spawn((
                Self(pos),
                DespawnOnExit(crate::AppState::Session),
                TabGroup::default(),
                Node {
                    width: percent(100),
                    height: percent(100),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                BackgroundColor(palette::OVERLAY),
            ))
            .with_children(|root| {
                root.spawn((
                    Node {
                        width: percent(88),
                        max_width: px(460),
                        flex_direction: FlexDirection::Column,
                        row_gap: px(12),
                        padding: UiRect::all(px(20)),
                        border: UiRect::all(px(2)),
                        ..default()
                    },
                    BorderColor::all(palette::GOLD),
                    BackgroundColor(palette::PANEL),
                ))
                .with_children(|panel| {
                    panel.spawn((
                        LocalizedText::from("sign.title"),
                        font.at(22.),
                        TextColor(palette::GOLD),
                    ));
                    Self::field(panel, font, text);
                    Self::notes(panel, font, text);
                    Self::buttons(panel, font);
                });
            });
    }

    /// Add the field, which looks like the board of the sign.
    fn field(panel: &mut ChildSpawnerCommands<'_>, font: &UiFont, text: &str) {
        const SIZE: f32 = 24.;
        let value = EditableText {
            allow_newlines: true,
            visible_lines: None,
            ..EditableText::new(text)
        };
        let frame = Node {
            flex_shrink: 0.,
            ..default()
        };
        panel.spawn(frame).with_children(|frame| {
            let node = Node::default();
            frame
                .spawn((
                    SignField(value.clone()),
                    TabIndex(0),
                    font.editor("", SIZE, node),
                ))
                // The menus write on a single dark line instead.
                .insert((
                    value,
                    TextLayout::default(),
                    LineHeight::RelativeToFont(1.4),
                    TextColor(Self::INK),
                    TextCursorStyle {
                        color: Self::INK,
                        selection_color: Self::FOCUSED,
                        ..default()
                    },
                    BackgroundColor(Self::BOARD),
                    BorderColor::all(Self::FOCUSED),
                    Node {
                        width: percent(100),
                        height: px(184),
                        padding: Self::PADDING,
                        border: UiRect::all(px(2)),
                        overflow: Overflow::clip(),
                        ..default()
                    },
                ))
                .observe(Self::check);
            frame.spawn((
                Placeholder,
                Pickable::IGNORE,
                LocalizedText::from("sign.hint"),
                font.at(SIZE),
                LineHeight::RelativeToFont(1.4),
                TextColor(Self::HINT),
                if text.is_empty() {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                },
                Node {
                    position_type: PositionType::Absolute,
                    // Right behind the caret, inside the border of the field.
                    left: px(26),
                    top: px(18),
                    ..default()
                },
            ));
        });
    }

    /// Tell the keys and how much of the sign is left.
    fn notes(panel: &mut ChildSpawnerCommands<'_>, font: &UiFont, text: &str) {
        let row = Node {
            justify_content: JustifyContent::SpaceBetween,
            ..default()
        };
        panel.spawn(row).with_children(|row| {
            row.spawn((
                LocalizedText::from("sign.keys"),
                font.at(UiFont::DETAIL),
                TextColor(palette::MUTED),
            ));
            let (label, color) = Self::count(text);
            row.spawn((
                Counter,
                label,
                font.at(UiFont::DETAIL),
                TextColor(color),
            ));
        });
    }

    /// Add the buttons to keep the text and to forget it.
    fn buttons(panel: &mut ChildSpawnerCommands<'_>, font: &UiFont) {
        let row = Node {
            column_gap: px(8),
            ..default()
        };
        panel.spawn(row).with_children(|row| {
            for (label, keep) in [("menu.done", true), ("menu.cancel", false)] {
                let node = Node {
                    height: px(42),
                    flex_grow: 1.,
                    flex_basis: px(0),
                    border: UiRect::all(px(2)),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                };
                Style::button(row, TabIndex(0), true, node, |button| {
                    button.spawn((
                        LocalizedText::from(label),
                        font.at(UiFont::ACTION),
                        Pickable::IGNORE,
                    ));
                })
                .observe(
                    move |_: On<'_, '_, Activate>,
                          mut leaving: Leaving<'_, '_>| {
                        leaving.close(keep);
                    },
                );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{super::OpenScreen, *};
    use crate::{AppState, ClientContent, MenuScreen, Motion, tests::Harness};
    use bevy::{
        text::TextEdit,
        window::{Ime, WindowEvent},
    };
    use voxelith_core::{BlockId, ChunkStorage, DamageCause, Vitals};
    use voxelith_protocol::{
        PlayerName, ReplicatedVitals, SignChanged, TerrainEvent,
    };

    /// A player with a keyboard next to one cell for a sign.
    struct Study(Harness);

    impl Study {
        const SIGN: BlockPos = BlockPos(IVec3::new(-2, 169, 33));

        /// Stand in front of an empty cell.
        fn empty() -> Self {
            let mut study = Self(Harness::with_keyboard());
            // The window has the focus as soon as the game runs.
            study.focus_window();
            let air = ChunkStorage::Uniform(BlockId::AIR);
            study.0.send_layer(Self::SIGN.chunk(), air);
            study.0.0.update();
            study
        }

        /// Give the focus to the window, as a click on nothing does.
        fn focus_window(&mut self) {
            let window = self.0.window();
            let mut focus = self.0.0.world_mut().resource_mut::<InputFocus>();
            focus.set(window, FocusCause::Pressed);
        }

        /// Open the editor of a sign that already says this.
        fn new(text: &str) -> Self {
            let mut study = Self::empty();
            study.put("base:sign");
            let world = study.0.0.world_mut();
            world.write_message(TerrainEvent::Sign(SignChanged {
                pos: Self::SIGN,
                text: SignText::try_from(text.to_owned()).unwrap(),
            }));
            study.ask();
            assert_eq!(study.screen(), InventoryScreen::Sign(Self::SIGN));
            study.0.0.update();
            study
        }

        /// Put another block into the cell.
        fn put(&mut self, code: &str) {
            let world = self.0.0.world_mut();
            let blocks = &world.resource::<ClientContent>().0.blocks;
            let edit = Harness::edit(Self::SIGN, blocks.id(code).unwrap());
            world.write_message(edit);
            self.0.0.update();
        }

        /// Ask for the editor, as a right click does.
        fn ask(&mut self) {
            self.0.0.world_mut().write_message(OpenScreen(Self::SIGN));
            self.0.0.update();
        }

        /// Read the current screen.
        fn screen(&self) -> InventoryScreen {
            *self.0.0.world().resource::<InventoryScreen>()
        }

        /// Read the field, unless the editor is closed.
        fn text(&mut self) -> Option<String> {
            let world = self.0.0.world_mut();
            let mut fields =
                world.query_filtered::<&EditableText, With<SignField>>();
            let field = fields.single(world).ok()?;
            Some(field.value().to_string())
        }

        /// Insert a text at the caret, as an input method or the clipboard does.
        fn insert(&mut self, text: &str) {
            let world = self.0.0.world_mut();
            let mut fields =
                world.query_filtered::<&mut EditableText, With<SignField>>();
            let mut field = fields.single_mut(world).unwrap();
            field.queue_edit(TextEdit::Insert(text.into()));
            self.0.0.update();
            // The counter gets its words in the next frame.
            self.0.0.update();
        }

        /// Read the counter and whether the hint is in sight.
        fn notes(&mut self) -> (String, bool) {
            let world = self.0.0.world_mut();
            let mut counter = world.query_filtered::<&Text, With<Counter>>();
            let mut hint =
                world.query_filtered::<&Visibility, With<Placeholder>>();
            (
                counter.single(world).unwrap().0.clone(),
                hint.single(world).unwrap() != Visibility::Hidden,
            )
        }

        /// Collect the texts that the server was asked for.
        fn sent(&mut self) -> Vec<String> {
            let world = self.0.0.world_mut();
            let mut requests = world.resource_mut::<Messages<WriteSign>>();
            let requests = requests.drain().map(|request| {
                assert_eq!(request.pos, Self::SIGN);
                request.text.as_str().to_owned()
            });
            requests.collect()
        }

        /// Report what an input method does.
        fn compose(&mut self, value: &str) {
            let window = self.0.window();
            let ime = Ime::Preedit {
                window,
                value: value.into(),
                cursor: None,
            };
            self.0.0.world_mut().write_message(ime.clone());
            self.0.event(WindowEvent::Ime(ime));
            self.0.0.update();
        }
    }

    /// The editor waits for a new sign, and a refused one never brings it up.
    #[test]
    fn a_new_sign_opens_as_soon_as_it_stands() {
        let mut study = Study::empty();
        study.ask();
        study.0.0.update();
        assert_eq!(study.screen(), InventoryScreen::Closed);
        study.put("base:sign-east");
        assert_eq!(study.screen(), InventoryScreen::Sign(Study::SIGN));
        study.0.0.update();
        assert_eq!(study.text().as_deref(), Some(""));
        assert_eq!(study.notes(), ("0/48 · 1/4 行".into(), true));

        let mut study = Study::empty();
        study.ask();
        let world = study.0.0.world_mut();
        world.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(200),
        ));
        for _ in 0..20 {
            study.0.0.update();
        }
        study.put("base:sign-east");
        study.0.0.update();
        assert_eq!(study.screen(), InventoryScreen::Closed);
    }

    /// The field takes letters and line breaks at once, but never more than a sign.
    #[test]
    fn the_field_keeps_the_limits() {
        let mut study = Study::new("a");
        study.0.write(KeyCode::KeyW, "w");
        study.0.write(KeyCode::Enter, "\n");
        study.0.write(KeyCode::KeyE, "e");
        assert_eq!(study.text().as_deref(), Some("aw\ne"));
        study.0.0.update();
        assert_eq!(study.notes(), ("4/48 · 2/4 行".into(), false));
        study.insert("\n\n窑");
        assert_eq!(study.notes(), ("7/48 · 4/4 行".into(), false));
        let kept = study.text();
        // One line, one tab and a long passage too much.
        for refused in ["\n", "\t", &"长".repeat(42)] {
            study.insert(refused);
            assert_eq!(study.text(), kept, "{refused:?}");
            assert_eq!(study.notes().0, "7/48 · 4/4 行");
        }
        // The caret is still behind the last letter.
        study.insert(&"长".repeat(41));
        let full = format!("aw\ne\n\n窑{}", "长".repeat(41));
        assert_eq!(study.text(), Some(full.clone()));
        study.0.write(KeyCode::KeyX, "x");
        assert_eq!(study.text(), Some(full));
        assert_eq!(study.notes().0, "48/48 · 4/4 行");
        assert_eq!(study.screen(), InventoryScreen::Sign(Study::SIGN));
    }

    /// Two ways keep the text and two forget it. None of them opens the pause page.
    #[test]
    fn leaving_keeps_or_forgets_the_text() {
        for (way, more, expected) in [
            ("ctrl-enter", "b", Some("ab")),
            ("ctrl-enter", "", None),
            ("完成", "b", Some("ab")),
            ("escape", "b", None),
            ("取消", "b", None),
        ] {
            let mut study = Study::new("a");
            study.insert(more);
            match way {
                "ctrl-enter" => {
                    study.0.hold(KeyCode::ControlLeft, true);
                    study.0.tap(KeyCode::Enter);
                },
                "escape" => study.0.tap(KeyCode::Escape),
                label => {
                    let world = study.0.0.world_mut();
                    let mut labels = world.query::<(&Text, &ChildOf)>();
                    let mut labels = labels.iter(world);
                    let label = labels.find(|(text, _)| text.0 == label);
                    let entity = label.unwrap().1.parent();
                    world.trigger(Activate { entity });
                    study.0.0.update();
                },
            }
            let expected: Vec<_> = expected.into_iter().collect();
            assert_eq!(study.sent(), expected, "{way}");
            study.0.0.update();
            assert_eq!(study.screen(), InventoryScreen::Closed, "{way}");
            assert_eq!(study.text(), None, "{way}");
            let world = study.0.0.world();
            assert!(!world.resource::<Paused>().0, "{way}");
            assert_eq!(
                **world.resource::<State<MenuScreen>>(),
                MenuScreen::None
            );
        }
    }

    /// Escape belongs to the input method first, and its letters take the place of the hint.
    #[test]
    fn an_input_method_comes_first() {
        let mut study = Study::new("");
        study.compose("yao");
        assert!(!study.notes().1);
        study.0.tap(KeyCode::Escape);
        assert_eq!(study.screen(), InventoryScreen::Sign(Study::SIGN));
        study.compose("");
        study.insert("窑");
        assert_eq!(study.text().as_deref(), Some("窑"));
        study.0.tap(KeyCode::Escape);
        study.0.0.update();
        assert_eq!(study.screen(), InventoryScreen::Closed);
    }

    /// A click beside the field cannot end the writing.
    #[test]
    fn the_field_keeps_the_focus() {
        let mut study = Study::new("a");
        study.0.write(KeyCode::KeyW, "w");
        study.focus_window();
        study.0.0.update();
        study.0.write(KeyCode::KeyW, "w");
        let world = study.0.0.world_mut();
        world.resource_mut::<InputFocus>().clear();
        study.0.0.update();
        study.0.write(KeyCode::KeyW, "w");
        assert_eq!(study.text().as_deref(), Some("awww"));
        // The buttons may keep it, so that the keyboard reaches them.
        let world = study.0.0.world_mut();
        let mut buttons = world.query_filtered::<Entity, With<Style>>();
        let button = buttons.iter(world).next().unwrap();
        let mut focus = world.resource_mut::<InputFocus>();
        focus.set(button, FocusCause::Navigated);
        study.0.0.update();
        let focus = study.0.0.world().resource::<InputFocus>();
        assert_eq!(focus.get(), Some(button));
    }

    /// Nothing is left to write on once the sign is gone, out of reach or the player dead.
    #[test]
    fn the_editor_closes_with_its_sign() {
        for event in ["mined", "moved", "dead", "left"] {
            let mut study = Study::new("a");
            study.insert("b");
            let world = study.0.0.world_mut();
            match event {
                "mined" => study.put("core:air"),
                "moved" => {
                    let mut motion = world.resource_mut::<Motion>();
                    motion.pose.position.x += 30.;
                },
                "dead" => {
                    let mut vitals = Vitals::fresh();
                    vitals.health = 0.;
                    vitals.dead = Some(DamageCause::Fall);
                    world.spawn((
                        PlayerName("Player".into()),
                        ReplicatedVitals(vitals),
                    ));
                },
                _ => {
                    let mut next = world.resource_mut::<NextState<AppState>>();
                    next.set(AppState::MainMenu);
                },
            }
            for _ in 0..3 {
                study.0.0.update();
            }
            assert_eq!(study.text(), None, "{event}");
            let world = study.0.0.world_mut();
            let mut editors = world.query::<&SignEditor>();
            assert_eq!(editors.iter(world).count(), 0, "{event}");
            if event != "left" {
                assert_eq!(study.screen(), InventoryScreen::Closed, "{event}");
                assert!(study.sent().is_empty(), "{event}");
            }
        }
    }
}
