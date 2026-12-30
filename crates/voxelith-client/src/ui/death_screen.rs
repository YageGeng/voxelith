//! Modal death prompt driven exclusively by replicated life transitions.
use std::borrow::Cow;

use bevy::{
    prelude::*,
    ui_widgets::{Activate, ActivateOnPress},
};
use voxelith_core::{DamageCause, Translations};
use voxelith_protocol::Respawn;

use super::{InventoryScreen, Style, UiFont, inventory_screen::InventoryView};
use crate::{
    i18n::{ItemNames, LocalizedText},
    interaction::Pointer,
    vitals::LocalVitals,
};

#[derive(Component)]
pub(super) struct DeathScreen;

impl DeathScreen {
    /// Cancel inventory presentation without predicting a close or disturbing kept stacks.
    pub(super) fn sync(
        mut commands: Commands<'_, '_>,
        (local, names, mut player): (
            Res<'_, LocalVitals>,
            ItemNames<'_>,
            ResMut<'_, crate::ClientInventory>,
        ),
        mut pointer: Pointer<'_, '_>,
        screen: Query<'_, '_, Entity, With<Self>>,
        mut view: InventoryView<'_, '_>,
        font: Res<'_, UiFont>,
    ) {
        let Some(cause) = local.dead() else {
            if let Ok(id) = screen.single() {
                commands.entity(id).despawn();
                // Leave capture to the next fresh click so a held respawn press cannot mine.
                view.present(true);
            }
            return;
        };
        pointer.set_capture(false);
        if !screen.is_empty() {
            return;
        }
        // Death dismisses the overlay without a close key to consume.
        *view.screen = InventoryScreen::Closed;
        // The server closes the chest of a dead player on its own.
        player.chest = None;
        view.present(false);
        let cause = Self::cause(cause, &names);
        let mut prompt = commands.spawn((
            Self,
            // Keep this root scoped to its world, including the saving screen.
            DespawnOnExit(crate::AppState::Session),
            GlobalZIndex(5),
            Node {
                width: percent(100),
                height: percent(100),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                row_gap: px(12),
                ..default()
            },
            BackgroundColor(Color::srgba(0., 0., 0., 0.66)),
        ));
        prompt.with_children(|root| {
            root.spawn((
                LocalizedText::from("death.title"),
                font.at(48.),
                TextShadow::default(),
            ));
            root.spawn((
                cause,
                font.at(24.),
                TextColor(Color::srgb(1., 0.78, 0.66)),
                TextShadow::default(),
            ));
            Style::button(
                root,
                ActivateOnPress,
                true,
                Node {
                    width: px(184),
                    height: px(50),
                    margin: UiRect::top(px(22)),
                    border: UiRect::all(px(2)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                |button| {
                    button.spawn((
                        LocalizedText::from("death.respawn"),
                        font.at(21.),
                        Pickable::IGNORE,
                    ));
                },
            )
            .observe(Self::respawn);
        });
    }

    /// Tell what the player died of. The pack may have advice about its own animals, and any
    /// other one is only called by its name.
    fn cause(
        cause: &DamageCause,
        ItemNames { content, locale }: &ItemNames<'_>,
    ) -> LocalizedText {
        LocalizedText::from(match cause {
            DamageCause::Fall => "death.fall",
            DamageCause::Drowning => "death.drowning",
            DamageCause::Starvation => "death.starvation",
            // Display the same cause for every lethal burn.
            DamageCause::Fire => "death.fire",
            DamageCause::Spear => "death.spear",
            DamageCause::Cold => "death.cold",
            DamageCause::Poison => "death.poison",
            DamageCause::Kick => "death.kick",
            DamageCause::Bees => "death.bees",
            DamageCause::Bite(species) => {
                let advice = Translations::key("death", species);
                if locale.text(&advice) != advice {
                    return Cow::<str>::Owned(advice).into();
                }
                let animals = &content.0.animals;
                let def = animals.id(species).and_then(|id| animals.def(id));
                // shortcut: the name stays in the language of the moment of death, bind keys
                // to placeholders once more texts need that.
                let name = def.map_or_else(
                    || species.to_string(),
                    |def| locale.text(&def.name_key()).to_owned(),
                );
                return LocalizedText::from("death.bite").with("animal", name);
            },
        })
    }

    /// Send one request per press and leave the modal up until the owner is alive.
    fn respawn(
        _: On<'_, '_, Activate>,
        mut requests: MessageWriter<'_, Respawn>,
    ) {
        requests.write(Respawn);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientInventory, tests::Harness};
    use bevy::window::{CursorGrabMode, CursorOptions};
    use voxelith_core::Vitals;
    use voxelith_protocol::{PlayerName, ReplicatedVitals};

    /// Present the replicated burn cause using the same label as other lethal hits.
    #[test]
    fn fire_death_shows_burns() {
        let mut session = Harness::new();
        let mut dead = Vitals::fresh();
        dead.health = 0.;
        dead.dead = Some(DamageCause::Fire);
        session
            .0
            .world_mut()
            .spawn((PlayerName("Player".into()), ReplicatedVitals(dead)));
        session.0.update();
        let world = session.0.world_mut();
        assert!(
            world
                .query::<&Text>()
                .iter(world)
                .any(|text| text.0 == "烧伤")
        );
    }

    /// The pack tells more about its own predators, and any other animal has at least a name.
    #[test]
    fn bites_name_the_species() {
        for (code, expected) in [
            ("base:wolf", "被狼咬死。"),
            ("base:cow", "被牛咬死"),
            ("other:tiger", "被other:tiger咬死"),
        ] {
            let mut session = Harness::bundled(None);
            let mut dead = Vitals::fresh();
            dead.health = 0.;
            dead.dead = Some(DamageCause::Bite(code.into()));
            let world = session.0.world_mut();
            world.insert_resource(crate::i18n::Lang::bundled());
            world.resource_mut::<crate::Settings>().language = "zh_cn".into();
            world.spawn((PlayerName("Player".into()), ReplicatedVitals(dead)));
            session.0.update();
            let world = session.0.world_mut();
            let mut texts = world.query::<&Text>();
            let texts: Vec<_> = texts.iter(world).map(|it| &it.0).collect();
            assert!(
                texts.iter().any(|it| it.starts_with(expected)),
                "{code}: {texts:?}"
            );
        }
    }

    /// The real pointer reaches the button on the press, and an open pause page covers it.
    #[test]
    fn respawn_button_takes_the_pointer_unless_paused() {
        use crate::{DataDir, MenuPlugin, MenuScreen};
        use bevy::ui::UiGlobalTransform;
        let root = tempfile::tempdir().unwrap();
        let mut app = Harness::stores();
        app.insert_resource(DataDir(root.path().into()))
            .add_plugins(MenuPlugin);
        let mut session = Harness::with_ui(app);
        let mut dead = Vitals::fresh();
        dead.health = 0.;
        dead.dead = Some(DamageCause::Fall);
        session
            .0
            .world_mut()
            .spawn((PlayerName("Player".into()), ReplicatedVitals(dead)));
        session.resize(1280, 720);
        let world = session.0.world_mut();
        let button = world
            .query_filtered::<Entity, With<ActivateOnPress>>()
            .single(world)
            .unwrap();
        let at = world.get::<UiGlobalTransform>(button).unwrap().translation;
        let sent = |session: &mut Harness| {
            let world = session.0.world_mut();
            world.resource_mut::<Messages<Respawn>>().drain().count()
        };
        session.press(MouseButton::Left, at);
        assert_eq!(sent(&mut session), 1);
        session.release(MouseButton::Left);
        assert_eq!(sent(&mut session), 0);
        session
            .0
            .world_mut()
            .resource_mut::<NextState<MenuScreen>>()
            .set(MenuScreen::Pause);
        session.0.update();
        session.press(MouseButton::Left, at);
        assert_eq!(sent(&mut session), 0);
    }

    /// Only an owner death may interrupt gameplay, even with another player present.
    #[test]
    fn death_screen_releases_cursor() {
        let mut session = Harness::new();
        let world = session.0.world_mut();
        let mut cursor = world.query::<&mut CursorOptions>();
        cursor.single_mut(world).unwrap().grab_mode = CursorGrabMode::Locked;
        cursor.single_mut(world).unwrap().visible = false;
        let mut dead = Vitals::fresh();
        dead.dead = Some(DamageCause::Drowning);
        dead.health = 0.;
        world.spawn((
            PlayerName("Other".into()),
            ReplicatedVitals(dead.clone()),
        ));
        let owner = world
            .spawn((
                PlayerName("Player".into()),
                ReplicatedVitals(Vitals::fresh()),
            ))
            .id();
        session.0.update();
        assert!(!cursor.single(session.0.world()).unwrap().visible);
        let world = session.0.world_mut();
        world.entity_mut(owner).insert(ReplicatedVitals(dead));
        Harness::press_key(&mut session.0, KeyCode::Digit2);
        session.0.update();
        let world = session.0.world_mut();
        assert!(cursor.single(world).unwrap().visible);
        assert_eq!(
            cursor.single(world).unwrap().grab_mode,
            CursorGrabMode::None
        );
        assert_eq!(world.resource::<ClientInventory>().inventory.selected, 0);
        assert!(world.query::<&Text>().iter(world).any(|t| t.0 == "溺水"));
        let entity = world
            .query_filtered::<Entity, With<ActivateOnPress>>()
            .single(world)
            .unwrap();
        world
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        world.trigger(Activate { entity });
        session.0.update();
        let world = session.0.world_mut();
        assert_eq!(world.resource::<Messages<Respawn>>().len(), 1);
        let mut screen = world.query::<&DeathScreen>();
        screen.single(world).unwrap();
        // The respawn press remains down when a local server responds immediately.
        world.resource_mut::<ButtonInput<MouseButton>>().clear();
        world
            .entity_mut(owner)
            .insert(ReplicatedVitals(Vitals::fresh().respawned()));
        session.0.update();
        let world = session.0.world();
        assert!(screen.iter(world).next().is_none());
        assert!(
            world
                .resource::<ButtonInput<MouseButton>>()
                .pressed(MouseButton::Left)
        );
        assert!(cursor.single(world).unwrap().visible);
        assert_eq!(
            cursor.single(world).unwrap().grab_mode,
            CursorGrabMode::None
        );
    }
}
