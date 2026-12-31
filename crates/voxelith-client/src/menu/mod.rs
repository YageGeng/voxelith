//! Window-owned menus share a single action path for mouse and keyboard.
mod create;
mod dialogs;
mod pause;
mod settings;
mod title;
mod widgets;
mod worlds;

use bevy::{
    ecs::system::SystemParam,
    input_focus::tab_navigation::TabNavigationPlugin,
    prelude::*,
    text::EditableText,
    ui::{Checked, InteractionDisabled},
    ui_widgets::{Activate, SliderValue},
};

use crate::{
    AppState, ClientState, DataDir, HostedWorld, MenuScreen, Paused,
    SessionRequest, Settings,
    i18n::Locale,
    input::{Action, Input},
    ui::{Style, UiFont},
};
use widgets::{Field, LanguagePick, Pick, SliderKind, Toggle};
use worlds::Worlds;

pub struct MenuPlugin;

impl Plugin for MenuPlugin {
    /// Build only the active page and let state-scoped roots own all of its children.
    fn build(&self, app: &mut App) {
        app.add_plugins(TabNavigationPlugin)
            .init_resource::<UiFont>()
            .init_resource::<Worlds>()
            .add_systems(OnEnter(MenuScreen::Title), MenuScreen::title)
            .add_systems(OnEnter(MenuScreen::Worlds), Worlds::show)
            .add_systems(OnEnter(MenuScreen::Create), MenuScreen::create)
            .add_systems(OnEnter(MenuScreen::Settings), MenuScreen::settings)
            .add_systems(
                OnExit(MenuScreen::Settings),
                MenuScreen::save_settings,
            )
            .add_systems(
                OnEnter(MenuScreen::Connecting),
                MenuScreen::connecting,
            )
            .add_systems(OnEnter(MenuScreen::Pause), MenuScreen::pause)
            .add_systems(OnEnter(MenuScreen::Saving), MenuScreen::saving)
            .add_systems(OnEnter(MenuScreen::Failed), MenuScreen::failed)
            // Offline catalog errors never pass through session teardown.
            .add_systems(OnExit(MenuScreen::Failed), MenuScreen::clear_failure)
            .add_systems(OnEnter(MenuScreen::Rename), Worlds::rename)
            .add_systems(
                OnEnter(MenuScreen::ConfirmDelete),
                Worlds::confirm_delete,
            )
            .add_observer(MenuAction::activate)
            .add_observer(SliderKind::change)
            .add_observer(Toggle::change)
            .add_observer(LanguagePick::change)
            .add_observer(Pick::change)
            .add_systems(
                Update,
                (
                    SliderKind::release,
                    MenuAction::confirm,
                    Toggle::sync_fullscreen
                        .run_if(in_state(MenuScreen::Settings))
                        .run_if(resource_changed::<Settings>),
                ),
            );
    }
}

#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuAction {
    Singleplayer,
    Settings,
    Quit,
    Select(usize),
    Enter,
    New,
    Rename,
    Delete,
    Back,
    Create,
    Done,
    Resume,
    SaveAndQuit,
    ConfirmDelete,
    ConfirmRename,
    ResetHints,
}

/// Read session state consistently for pointer and keyboard navigation.
#[derive(SystemParam)]
pub(crate) struct MenuContext<'w> {
    pub(crate) current: Res<'w, State<MenuScreen>>,
    client: Option<Res<'w, State<ClientState>>>,
    host: Option<Res<'w, HostedWorld>>,
}

/// Bind snapshot selection, double-click timing and disk operations to the same catalog.
#[derive(SystemParam)]
struct WorldActions<'w> {
    worlds: ResMut<'w, Worlds>,
    time: Res<'w, Time<Real>>,
    data: Res<'w, DataDir>,
}

/// Collect navigation writes so all entry paths publish the request before switching.
#[derive(SystemParam)]
pub(crate) struct Navigation<'w, 's> {
    commands: Commands<'w, 's>,
    screen: ResMut<'w, NextState<MenuScreen>>,
    app: ResMut<'w, NextState<AppState>>,
}

impl Navigation<'_, '_> {
    /// Only a dismissed session failure exits the session. Catalog errors stay offline.
    pub(crate) fn go_back(&mut self, context: &MenuContext<'_>) {
        let client = context.client.as_deref().map(|state| **state);
        if let Some(target) =
            context.current.back(client, context.host.is_some())
        {
            if **context.current == MenuScreen::Failed
                && target == MenuScreen::Title
            {
                self.app.set_if_different(AppState::MainMenu);
            }
            self.screen.set(target);
        }
    }

    /// Change the page at the same transition that starts the host.
    fn enter(&mut self, request: SessionRequest) {
        self.commands.insert_resource(request);
        self.screen.set(MenuScreen::Connecting);
        self.app.set(AppState::Session);
    }
}

/// Read the active form directly from its widgets when the user confirms.
#[derive(SystemParam)]
struct Form<'w, 's> {
    fields: Query<'w, 's, (&'static Field, &'static EditableText)>,
    toggles: Query<'w, 's, (&'static Toggle, Has<Checked>)>,
    sliders: Query<'w, 's, (&'static SliderKind, &'static SliderValue)>,
    // The actions restyle their own buttons while the form is read.
    picks: Query<'w, 's, (&'static Pick, &'static Style), Without<MenuAction>>,
    /// A blank name falls back to the default in the current language.
    locale: Locale<'w>,
}

impl MenuScreen {
    /// Bind Enter only on pages with an unambiguous confirmation action.
    fn primary(self) -> Option<MenuAction> {
        match self {
            Self::ConfirmDelete => Some(MenuAction::ConfirmDelete),
            Self::Rename => Some(MenuAction::ConfirmRename),
            Self::Create => Some(MenuAction::Create),
            Self::Failed => Some(MenuAction::Back),
            _ => None,
        }
    }
}

impl MenuAction {
    /// Activate the visible primary action of the page.
    fn confirm(
        input: Res<'_, Input>,
        screen: Res<'_, State<MenuScreen>>,
        buttons: Query<'_, '_, (Entity, &Self)>,
        mut commands: Commands<'_, '_>,
    ) {
        // The press that opened a page must not also confirm it, unseen.
        if screen.is_changed() || !input.just_pressed(Action::Confirm) {
            return;
        }
        let Some(target) = screen.primary() else {
            return;
        };
        if let Some((entity, _)) =
            buttons.iter().find(|(_, action)| **action == target)
        {
            commands.trigger(Activate { entity });
        }
    }

    /// Route only active menu controls, including keyboard-generated activations.
    fn activate(
        event: On<'_, '_, Activate>,
        mut nav: Navigation<'_, '_>,
        mut buttons: Query<
            '_,
            '_,
            (Entity, &Self, &mut Style, Has<InteractionDisabled>),
        >,
        context: MenuContext<'_>,
        mut saves: WorldActions<'_>,
        form: Form<'_, '_>,
    ) {
        let Ok((_, &action, _, false)) = buttons.get(event.entity) else {
            return;
        };
        // Never replace a live host or mutate its directory through a queued activation.
        if let Some(host) = context.host.as_deref()
            && (matches!(action, Self::Enter | Self::Create)
                || saves.worlds.locked(action, host))
        {
            return;
        }
        let next = match action {
            Self::Singleplayer => MenuScreen::Worlds,
            Self::Settings => MenuScreen::Settings,
            Self::Quit => {
                nav.commands.write_message(AppExit::Success);
                return;
            },
            Self::New => MenuScreen::Create,
            Self::Rename => MenuScreen::Rename,
            Self::Delete => MenuScreen::ConfirmDelete,
            Self::Back | Self::Done | Self::Resume => {
                nav.go_back(&context);
                return;
            },
            Self::SaveAndQuit => MenuScreen::Saving,
            Self::Select(index) => {
                if saves.worlds.select(
                    index,
                    saves.time.elapsed(),
                    &mut buttons,
                    &mut nav.commands,
                ) && context.host.is_none()
                {
                    saves.worlds.enter(&mut nav);
                }
                return;
            },
            Self::Enter => {
                saves.worlds.enter(&mut nav);
                return;
            },
            Self::ResetHints => {
                // The form reads the same settings for its language.
                nav.commands.queue(|world: &mut World| {
                    let mut settings = world.resource_mut::<Settings>();
                    tracing::info!("forgot {} hints", settings.learned.len());
                    settings.learned.clear();
                });
                // Leaving the page saves the change. The gray button confirms it at once.
                nav.commands
                    .entity(event.entity)
                    .insert((InteractionDisabled, Style::Disabled));
                return;
            },
            Self::Create => {
                nav.enter(form.request(&saves.worlds, &saves.data.catalog()));
                return;
            },
            Self::ConfirmDelete | Self::ConfirmRename => {
                let Some(result) = saves.confirm(action, &form) else {
                    return;
                };
                if let Err(err) = result {
                    tracing::warn!("cannot update selected world: {err}");
                    nav.commands
                        .insert_resource(crate::Failure(err.to_string()));
                    MenuScreen::Failed
                } else {
                    MenuScreen::Worlds
                }
            },
        };
        nav.screen.set(next);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientSession, GameplayPlugin, SessionPlugin, tests::Harness};
    use bevy::ui_widgets::ValueChange;
    use std::fs;
    use tempfile::TempDir;
    use voxelith_climate::StartSeason;
    use voxelith_core::{Abundance, GameMode, MapRule};
    use voxelith_protocol::{Hello, LocalTransport, PROTOCOL_VERSION, Pause};
    use voxelith_server::{DeathPenalty, WorldRules};

    struct Menus(App, TempDir);

    impl Menus {
        /// Drive the same screen transitions without a renderer or a native input loop.
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let mut app = Harness::stores();
            app.insert_resource(DataDir(root.path().into()))
                .add_plugins((SessionPlugin, MenuPlugin));
            Self(app, root)
        }

        /// Publish a current world header without starting the integrated host.
        fn save(&self, name: &str) {
            let dir = self.1.path().join("saves/world");
            fs::create_dir_all(&dir).unwrap();
            // Keep the menu fixture consistent with the server's rule defaults.
            let meta = serde_json::json!({
                "format_version": voxelith_core::Chunk::SAVE_FORMAT,
                "last_played": 1, "total_hours": 870.0,
                "rules": WorldRules::builder().name(name.into()).border(100).build()
            });
            fs::write(dir.join("world.json"), meta.to_string()).unwrap();
        }

        /// Locate the actual widget by its action or control binding.
        fn find<T: Component + PartialEq>(&mut self, target: T) -> Entity {
            let w = self.0.world_mut();
            w.query::<(Entity, &T)>()
                .iter(w)
                .find(|(_, v)| **v == target)
                .expect("missing control")
                .0
        }

        /// Activate the real button and let Bevy run its requested transition.
        fn click(&mut self, action: MenuAction) {
            let entity = self.find(action);
            self.0.world_mut().trigger(Activate { entity });
            self.0.update();
        }

        /// Send the same value event as a pointer drag or checkbox click.
        fn change<T: Component + PartialEq, V: Send + Sync + 'static>(
            &mut self,
            target: T,
            value: V,
            is_final: bool,
        ) {
            let source = self.find(target);
            self.0.world_mut().trigger(ValueChange {
                source,
                value,
                is_final,
            });
            self.0.world_mut().flush();
        }

        /// Check the applied screen independently of pending navigation.
        fn screen(&self) -> MenuScreen {
            **self.0.world().resource::<State<MenuScreen>>()
        }

        /// Replace field contents without requiring an OS keyboard in CI.
        fn type_in(&mut self, field: Field, value: &str) {
            let entity = self.find(field);
            self.0
                .world_mut()
                .entity_mut(entity)
                .insert(EditableText::new(value));
        }

        /// Click on one of the seasons.
        fn pick(&mut self, start: StartSeason) {
            self.choose(Pick::Season(start));
        }

        /// Click on one answer to a question about a new world.
        fn choose(&mut self, pick: Pick) {
            let entity = self.find(pick);
            self.0.world_mut().trigger(Activate { entity });
            self.0.update();
        }

        /// Inspect creation choices before the session consumes the request.
        fn create(&mut self) -> SessionRequest {
            let entity = self.find(MenuAction::Create);
            self.0.world_mut().trigger(Activate { entity });
            self.0.world_mut().flush();
            self.0.world_mut().remove_resource().unwrap()
        }
    }

    /// Check actual page, HUD, stack, tooltip and death entities, including editable fields.
    #[test]
    fn ui_font_uses_system_families() {
        use bevy::text::FontSource;
        use voxelith_core::{DamageCause, ItemStack, Vitals};
        use voxelith_protocol::{PlayerName, ReplicatedVitals};

        let expected = FontSource::families(UiFont::FAMILIES.join(", "));
        let check = |app: &mut App| {
            let world = app.world_mut();
            let mut fonts = world.query::<&TextFont>();
            assert!(fonts.iter(world).next().is_some());
            for font in fonts.iter(world) {
                assert_eq!(font.font, expected);
            }
            // The same tour covers every label, so a mistyped key cannot reach a player.
            let mut labels = world.query::<&crate::i18n::LocalizedText>();
            let lang = world.resource::<crate::i18n::Lang>();
            assert!(labels.iter(world).all(|label| label.resolves(lang)));
        };
        let mut ui = Menus::new();
        ui.save("测试世界");
        ui.0.update();
        check(&mut ui.0);
        for action in [
            MenuAction::Settings,
            MenuAction::Done,
            MenuAction::Singleplayer,
            MenuAction::Select(0),
            MenuAction::Rename,
            MenuAction::Back,
            MenuAction::Select(0),
            MenuAction::Delete,
            MenuAction::Back,
            MenuAction::New,
        ] {
            ui.click(action);
            check(&mut ui.0);
        }
        ui.0.insert_resource(crate::Failure("失败".into()));
        for screen in
            [MenuScreen::Pause, MenuScreen::Saving, MenuScreen::Failed]
        {
            ui.0.world_mut()
                .resource_mut::<NextState<MenuScreen>>()
                .set(screen);
            ui.0.update();
            check(&mut ui.0);
        }

        let mut game = Harness::bundled(None);
        let world = game.0.world_mut();
        let content = &world.resource::<crate::ClientContent>().0;
        let stack = ItemStack::fresh(
            content.items.id("base:blueberry").unwrap(),
            2,
            content,
        )
        .unwrap();
        world
            .resource_mut::<crate::ClientInventory>()
            .inventory
            .hotbar[0] = Some(stack);
        game.0.update();
        check(&mut game.0);
        let mut dead = Vitals::fresh();
        dead.health = 0.;
        dead.dead = Some(DamageCause::Fire);
        game.0
            .world_mut()
            .spawn((PlayerName("Player".into()), ReplicatedVitals(dead)));
        game.0.update();
        check(&mut game.0);
    }

    /// Follow all three title actions, including the application exit event.
    #[test]
    fn title_buttons_navigate() {
        let mut ui = Menus::new();
        ui.0.update();
        ui.click(MenuAction::Singleplayer);
        assert_eq!(ui.screen(), MenuScreen::Worlds);
        ui.click(MenuAction::Back);
        ui.click(MenuAction::Settings);
        assert_eq!(ui.screen(), MenuScreen::Settings);
        ui.click(MenuAction::Done);
        ui.click(MenuAction::Quit);
        assert!(!ui.0.world().resource::<Messages<AppExit>>().is_empty());
    }

    /// Unreadable saves remain deletable but cannot be played or edited.
    #[test]
    fn worlds_actions_require_selection() {
        let mut ui = Menus::new();
        ui.save("test");
        fs::create_dir(ui.1.path().join("saves/corrupt")).unwrap();
        ui.0.update();
        ui.click(MenuAction::Singleplayer);
        for (selection, expected) in [
            (None, [true, true, true]),
            (Some(1), [true, true, false]),
            (Some(0), [false, false, false]),
        ] {
            if let Some(row) = selection {
                ui.click(MenuAction::Select(row));
            }
            let disabled =
                [MenuAction::Enter, MenuAction::Rename, MenuAction::Delete]
                    .map(|a| {
                        let id = ui.find(a);
                        ui.0.world().get::<InteractionDisabled>(id).is_some()
                    });
            assert_eq!(disabled, expected);
        }
        // A second activation opens the readable row without supplying creation rules.
        let entity = ui.find(MenuAction::Select(0));
        ui.0.world_mut().trigger(Activate { entity });
        ui.0.world_mut().flush();
        let request = ui.0.world().resource::<SessionRequest>();
        assert_eq!(request.dir, ui.1.path().join("saves/world"));
        assert!(request.creation.is_none());
    }

    /// A save with a foreign calendar stays in the list, next to the rule that it breaks.
    #[test]
    fn unreadable_worlds_tell_why() {
        let mut ui = Menus::new();
        ui.save("test");
        let path = ui.1.path().join("saves/world/world.json");
        let mut meta: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        meta["rules"]["calendar"]["minutes_per_day"] = 1e14.into();
        fs::write(&path, meta.to_string()).unwrap();
        ui.0.update();
        ui.click(MenuAction::Singleplayer);
        let w = ui.0.world_mut();
        let mut texts = w.query::<&Text>();
        let told = texts.iter(w).any(|text| {
            text.0.contains("无法读取")
                && text.0.contains("a day takes 10 to 120 minutes")
        });
        assert!(told);
    }

    /// Use the next available display name and the shared server defaults.
    #[test]
    fn create_defaults_and_unique_name() {
        for (existing, expected) in
            [(false, "新的世界"), (true, "新的世界 (2)")]
        {
            let mut ui = Menus::new();
            if existing {
                ui.save("新的世界");
            }
            ui.0.update();
            ui.click(MenuAction::Singleplayer);
            ui.click(MenuAction::New);
            if existing {
                ui.type_in(Field::Seed, "海岸");
            }
            let c = ui.create().creation.unwrap();
            if existing {
                // Pin the UTF-8 seed mapping independently of the numeric path.
                assert_eq!(c.seed, 2_559_755_999_775_406_190);
            }
            assert_eq!(c.name, expected);
            assert_eq!(c.calendar, default());
            assert_eq!(c.start_season, StartSeason::LateSummer);
            assert_eq!(c.game_mode, GameMode::Survival);
            assert_eq!(c.death_penalty, DeathPenalty::Drop);
            assert!(c.pvp);
            assert_eq!((c.map, c.panning, c.ore), default());
        }
    }

    /// Both default and edited names use the list snapshot, even if a header disappears.
    #[test]
    fn creation_reuses_listed_names() {
        let mut ui = Menus::new();
        let base = "新的世界";
        ui.save(base);
        ui.0.update();
        ui.click(MenuAction::Singleplayer);
        fs::remove_file(ui.1.path().join("saves/world/world.json")).unwrap();
        ui.click(MenuAction::New);
        let field = ui.find(Field::Name);
        let expected = format!("{base} (2)");
        assert_eq!(
            ui.0.world()
                .get::<EditableText>(field)
                .unwrap()
                .value()
                .to_string(),
            expected
        );
        ui.type_in(Field::Name, base);
        assert_eq!(ui.create().creation.unwrap().name, expected);
    }

    /// Exercise Bevy's focus dispatch before Enter submits the creation form.
    #[test]
    fn enter_after_mode_click_preserves_creative() {
        use bevy::{
            camera::RenderTarget,
            input::{
                ButtonState, InputPlugin,
                keyboard::{Key, KeyboardInput},
            },
            input_focus::{InputDispatchPlugin, InputFocusPlugin},
            picking::{
                backend::HitData,
                events::{Pointer, PointerClick, PointerPress, PointerRelease},
                pointer::{Location, PointerButton, PointerId},
            },
            ui_widgets::CheckboxPlugin,
            window::PrimaryWindow,
        };
        let mut ui = Menus::new();
        ui.0.add_plugins((
            InputPlugin,
            InputFocusPlugin,
            InputDispatchPlugin,
            CheckboxPlugin,
        ));
        let world = ui.0.world_mut();
        let window = world
            .query_filtered::<Entity, With<Window>>()
            .single(world)
            .unwrap();
        world.entity_mut(window).insert(PrimaryWindow);
        ui.0.update();
        ui.click(MenuAction::Singleplayer);
        ui.click(MenuAction::New);
        let entity = ui.find(Toggle::Creative);
        let pointer = Pointer::new(
            PointerId::Mouse,
            Location {
                target: RenderTarget::default()
                    .normalize(Some(window))
                    .unwrap(),
                position: Vec2::ZERO,
            },
        );
        let button = PointerButton::Primary;
        let hit = HitData::new(window, 0., None, None);
        let world = ui.0.world_mut();
        world.trigger(PointerPress {
            entity,
            pointer: pointer.clone(),
            button,
            hit: hit.clone(),
            count: 1,
        });
        world.trigger(PointerRelease {
            entity,
            pointer: pointer.clone(),
            button,
            hit: hit.clone(),
        });
        world.trigger(PointerClick {
            entity,
            pointer,
            button,
            hit,
            duration: default(),
            count: 1,
        });
        ui.0.update();
        assert!(ui.0.world().get::<Checked>(entity).is_some());
        let enter = KeyboardInput {
            window,
            key_code: KeyCode::Enter,
            logical_key: Key::Enter,
            state: ButtonState::Pressed,
            text: None,
            repeat: false,
        };
        // The window reports each key to focused widgets and to the bindings.
        let world = ui.0.world_mut();
        world.write_message(bevy::window::WindowEvent::from(enter.clone()));
        world.write_message(enter);
        ui.0.update();
        let request = ui.0.world().resource::<SessionRequest>();
        assert_eq!(
            request.creation.as_ref().unwrap().game_mode,
            GameMode::Creative
        );
    }

    /// Keep the drag coordinate system stable until release, including track clicks.
    #[test]
    fn scale_previews_without_resizing_during_drag() {
        let mut ui = Menus::new();
        ui.0.update();
        ui.click(MenuAction::Settings);
        let id = ui.find(SliderKind::Scale);
        ui.change(SliderKind::Scale, 6.0_f32, false);
        ui.0.update();
        let world = ui.0.world();
        assert_eq!(
            world.get::<SliderValue>(id).unwrap().0.to_bits(),
            6_f32.to_bits()
        );
        assert_eq!(world.resource::<UiScale>().0.to_bits(), 1_f32.to_bits());
        assert_eq!(
            world.resource::<Settings>().ui_scale.to_bits(),
            1_f32.to_bits()
        );
        ui.change(SliderKind::Scale, 6.0_f32, true);
        ui.0.update();
        assert_eq!(
            ui.0.world().resource::<UiScale>().0.to_bits(),
            1.5_f32.to_bits()
        );
        ui.0.world_mut().entity_mut(id).insert(bevy::ui::Pressed);
        ui.change(SliderKind::Scale, 5.0_f32, false);
        ui.0.update();
        ui.0.world_mut()
            .entity_mut(id)
            .remove::<bevy::ui::Pressed>();
        ui.0.update();
        assert_eq!(
            ui.0.world().resource::<Settings>().ui_scale.to_bits(),
            1.25_f32.to_bits()
        );
    }

    /// Neither a blank rename nor a failed write may discard the user's context.
    #[test]
    fn rename_requires_text_and_offline_errors_return_to_worlds() {
        let mut ui = Menus::new();
        ui.save("old");
        ui.0.update();
        ui.click(MenuAction::Singleplayer);
        ui.click(MenuAction::Select(0));
        ui.click(MenuAction::Rename);
        ui.type_in(Field::Name, "   ");
        ui.click(MenuAction::ConfirmRename);
        assert_eq!(ui.screen(), MenuScreen::Rename);
        ui.type_in(Field::Name, "new");
        fs::remove_file(ui.1.path().join("saves/world/world.json")).unwrap();
        ui.click(MenuAction::ConfirmRename);
        assert_eq!(ui.screen(), MenuScreen::Failed);
        crate::tests::Harness::press_key(&mut ui.0, KeyCode::Enter);
        ui.0.update();
        assert!(matches!(
            *ui.0.world().resource::<NextState<AppState>>(),
            NextState::Unchanged
        ));
        ui.0.update();
        assert_eq!(ui.screen(), MenuScreen::Worlds);
        assert!(!ui.0.world().contains_resource::<crate::Failure>());
    }

    /// Carry all edited controls and a safe folder into the next session.
    #[test]
    fn create_enters_session_with_request() {
        let mut ui = Menus::new();
        ui.0.update();
        ui.click(MenuAction::Singleplayer);
        ui.click(MenuAction::New);
        ui.type_in(Field::Name, "春/天");
        ui.type_in(Field::Seed, "-123");
        ui.change(Toggle::Creative, true, true);
        ui.change(Toggle::Keep, true, true);
        ui.change(Toggle::Pvp, false, true);
        ui.change(Toggle::Nodes, false, true);
        ui.change(Toggle::Wear, false, true);
        ui.change(SliderKind::Day, 120.0_f32, true);
        ui.change(SliderKind::Month, 3.0_f32, true);
        ui.pick(StartSeason::Spring);
        // Each answer leaves the other questions alone.
        ui.choose(Pick::Map(MapRule::Off));
        ui.choose(Pick::Map(MapRule::Plain));
        ui.choose(Pick::Panning(Abundance::Rich));
        ui.choose(Pick::Ore(Abundance::Scarce));
        let request = ui.create();
        assert_eq!(request.dir, ui.1.path().join("saves/春_天"));
        let c = request.creation.unwrap();
        assert_eq!((c.name.as_str(), c.seed), ("春/天", -123));
        assert_eq!(c.game_mode, GameMode::Creative);
        assert_eq!(c.death_penalty, DeathPenalty::Keep);
        assert!(!c.pvp && !c.nodes && !c.wear);
        assert_eq!(c.calendar.days_per_month, 3);
        assert_eq!(c.calendar.minutes_per_day as i32, 120);
        assert_eq!(c.start_season, StartSeason::Spring);
        assert_eq!(
            (c.map, c.panning, c.ore),
            (MapRule::Plain, Abundance::Rich, Abundance::Scarce)
        );
        assert!(matches!(
            *ui.0.world().resource::<NextState<AppState>>(),
            NextState::Pending(AppState::Session)
        ));
    }

    /// The buttons and the line below them agree with the calendar in every language.
    #[test]
    fn seasons_tell_what_they_offer() {
        for (language, months) in
            [("zh_cn", ["8 月", "5 月"]), ("en_us", ["Aug", "May"])]
        {
            let mut ui = Menus::new();
            ui.0.world_mut().resource_mut::<Settings>().language =
                language.into();
            ui.0.update();
            ui.click(MenuAction::Singleplayer);
            ui.click(MenuAction::New);
            // The first choice is the default, and a second look at it changes nothing.
            for (start, name) in [
                (None, months[0]),
                (Some(StartSeason::Spring), months[1]),
                (Some(StartSeason::Spring), months[1]),
                (Some(StartSeason::LateSummer), months[0]),
            ] {
                if let Some(start) = start {
                    ui.pick(start);
                }
                let start = start.unwrap_or_default();
                let world = ui.0.world_mut();
                let mut picks = world.query::<(&Pick, &Style)>();
                let chosen: Vec<_> = picks
                    .iter(world)
                    .filter(|(_, style)| **style == Style::Selected)
                    .filter_map(|(pick, _)| match pick {
                        Pick::Season(start) => Some(*start),
                        _ => None,
                    })
                    .collect();
                assert_eq!(chosen, [start]);
                let lang = &world.resource::<crate::i18n::Lang>().0;
                let text = |key: &str| lang.get(language, key).expect("a text");
                // A button may shorten the name of the month.
                let month = text(&format!("month.{}", start.month()));
                assert!(month.starts_with(name));
                assert!(text(Pick::Season(start).label()).contains(name));
                let mut notes =
                    world.query_filtered::<&Text, With<widgets::SeasonNote>>();
                let note = &notes.single(world).unwrap().0;
                let winter = start.months_to_winter().to_string();
                assert!(note.contains(&winter), "{note}");
            }
        }
    }

    /// Opening and cancelling the confirmation must leave the folder untouched.
    #[test]
    fn delete_requires_confirmation() {
        let mut ui = Menus::new();
        ui.save("delete");
        ui.0.update();
        ui.click(MenuAction::Singleplayer);
        for confirm in [false, true] {
            ui.click(MenuAction::Select(0));
            ui.click(MenuAction::Delete);
            assert_eq!(ui.screen(), MenuScreen::ConfirmDelete);
            assert!(ui.1.path().join("saves/world").is_dir());
            ui.click(if confirm {
                MenuAction::ConfirmDelete
            } else {
                MenuAction::Back
            });
        }
        assert!(!ui.1.path().join("saves/world").exists());
    }

    /// Enter in the frame that opens the dialog belongs to the previous page.
    #[test]
    fn enter_cannot_confirm_a_dialog_opened_in_the_same_frame() {
        let mut ui = Menus::new();
        ui.save("delete");
        ui.0.update();
        ui.click(MenuAction::Singleplayer);
        ui.click(MenuAction::Select(0));
        crate::tests::Harness::press_key(&mut ui.0, KeyCode::Enter);
        ui.click(MenuAction::Delete);
        assert_eq!(ui.screen(), MenuScreen::ConfirmDelete);
        assert!(ui.1.path().join("saves/world").is_dir());
    }

    /// The refreshed list reads the renamed header in the original folder.
    #[test]
    fn rename_updates_list() {
        let mut ui = Menus::new();
        ui.save("old");
        ui.0.update();
        ui.click(MenuAction::Singleplayer);
        ui.click(MenuAction::Select(0));
        ui.click(MenuAction::Rename);
        ui.type_in(Field::Name, "海岸");
        // Exercise keyboard confirmation through the same observer as the button.
        crate::tests::Harness::press_key(&mut ui.0, KeyCode::Enter);
        ui.0.update();
        ui.0.update();
        assert_eq!(ui.screen(), MenuScreen::Worlds);
        let w = ui.0.world_mut();
        assert!(
            w.query::<&Text>()
                .iter(w)
                .any(|text| text.0.contains("海岸"))
        );
        assert!(ui.1.path().join("saves/world/world.json").is_file());
    }

    /// Live changes persist only when leaving settings.
    #[test]
    fn settings_returns_to_source_and_saves() {
        let mut ui = Menus::new();
        ui.0.update();
        ui.click(MenuAction::Settings);
        ui.change(SliderKind::Fov, 95.0_f32, false);
        ui.change(Toggle::Invert, true, true);
        let path = ui.1.path().join("settings.json");
        assert!(!path.exists());
        assert_eq!(ui.0.world().resource::<Settings>().fov as i32, 95);
        ui.click(MenuAction::Done);
        assert_eq!(ui.screen(), MenuScreen::Title);
        let saved = Settings::load(&path);
        assert!(saved.invert_y);
        assert_eq!(saved.fov as i32, 95);
    }

    /// Players can bring back the hints that they have used up, or turn all of them off.
    #[test]
    fn hints_reset_once_and_switch_off() {
        let mut ui = Menus::new();
        ui.0.update();
        ui.click(MenuAction::Settings);
        let disabled = |ui: &mut Menus| {
            let button = ui.find(MenuAction::ResetHints);
            ui.0.world().get::<InteractionDisabled>(button).is_some()
        };
        // There is nothing to forget yet.
        assert!(disabled(&mut ui));
        ui.click(MenuAction::Done);
        let mut settings = ui.0.world_mut().resource_mut::<Settings>();
        settings.learned.insert("hint.knap".into());
        ui.click(MenuAction::Settings);
        assert!(!disabled(&mut ui));
        ui.click(MenuAction::ResetHints);
        assert!(disabled(&mut ui));
        ui.change(Toggle::Hints, false, true);
        ui.click(MenuAction::Done);
        let saved = Settings::load(&ui.1.path().join("settings.json"));
        assert!(!saved.hints && saved.learned.is_empty());
    }

    /// Each click steps the language, relabels the open page and is saved on exit.
    #[test]
    fn language_button_cycles_and_saves() {
        let mut ui = Menus::new();
        ui.0.update();
        ui.click(MenuAction::Settings);
        let button = ui.find(LanguagePick);
        for (code, own_name) in [
            ("", None),
            ("en_us", Some("English")),
            ("zh_cn", Some("简体中文")),
        ] {
            ui.0.world_mut().trigger(Activate { entity: button });
            ui.0.update();
            let world = ui.0.world_mut();
            assert_eq!(world.resource::<Settings>().language, code);
            let Some(own_name) = own_name else {
                continue;
            };
            let texts: Vec<_> =
                world.query::<&Text>().iter(world).map(|t| &t.0).collect();
            let done = if code == "en_us" { "Done" } else { "完成" };
            assert!(texts.iter().any(|text| *text == own_name));
            assert!(texts.iter().any(|text| *text == done));
        }
        ui.click(MenuAction::Done);
        let saved = Settings::load(&ui.1.path().join("settings.json"));
        assert_eq!(saved.language, "zh_cn");
    }

    /// Intermediate thumb positions must never reach the view subscription.
    #[test]
    fn view_slider_applies_on_release_only() {
        let mut ui = Menus::new();
        ui.0.update();
        ui.click(MenuAction::Settings);
        ui.change(SliderKind::View, 15.0_f32, false);
        ui.0.update();
        assert_eq!(ui.0.world().resource::<Settings>().view_distance, 8);
        ui.change(SliderKind::View, 14.0_f32, true);
        assert_eq!(ui.0.world().resource::<Settings>().view_distance, 14);
        // A simple track click has no DragEnd event.
        let id = ui.find(SliderKind::View);
        ui.0.world_mut().entity_mut(id).insert(bevy::ui::Pressed);
        ui.change(SliderKind::View, 11.0_f32, false);
        ui.0.update();
        assert_eq!(ui.0.world().resource::<Settings>().view_distance, 14);
        ui.0.world_mut()
            .entity_mut(id)
            .remove::<bevy::ui::Pressed>();
        ui.0.update();
        assert_eq!(ui.0.world().resource::<Settings>().view_distance, 11);
    }

    /// Exercise the real pause protocol with a controlled local peer.
    #[test]
    fn pause_overlay_buttons() {
        let mut ui = Menus::new();
        let (server, client) = LocalTransport::pair();
        let content = Harness::layer_content();
        let welcome = Harness::welcome(&content.blocks);
        ClientSession::new(
            content.into(),
            Hello {
                protocol_version: PROTOCOL_VERSION,
                player_name: "Player".into(),
                view_radius: 1,
            },
        )
        .unwrap()
        .connect(&mut ui.0, client);
        ui.0.add_plugins(GameplayPlugin);
        ui.0.finish();
        ui.0.cleanup();
        ui.0.update();
        ui.0.world_mut().write_message(welcome);
        ui.0.update();
        ui.0.update();
        for action in [MenuAction::Resume, MenuAction::SaveAndQuit] {
            ui.0.world_mut()
                .resource_mut::<NextState<MenuScreen>>()
                .set(MenuScreen::Pause);
            ui.0.update();
            ui.click(MenuAction::Settings);
            ui.click(MenuAction::Done);
            assert_eq!(ui.screen(), MenuScreen::Pause);
            assert!(ui.0.world().resource::<Paused>().0);
            ui.click(action);
            if action == MenuAction::Resume {
                assert!(
                    ui.0.world()
                        .resource::<Messages<Pause>>()
                        .iter_current_update_messages()
                        .any(|p| !p.0)
                );
            } else {
                assert_eq!(ui.screen(), MenuScreen::Saving);
            }
        }
        drop(server);
    }
}
