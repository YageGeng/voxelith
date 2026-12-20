//! Isolate tracing callsite registration from concurrent headless client launches.
use bevy::{prelude::*, state::app::StatesPlugin, text::FontCx};
use std::fs;
use voxelith_client::{
    ClientSchedule, GameplayPlugin, MenuAction, MenuPlugin, SessionPlugin,
    SettingsPlugin, UiFont,
};

/// Both plugins request the shared font, but an empty database should warn only once.
#[test]
fn missing_cjk_font_warns_once() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("startup.log");
    let subscriber = bevy::log::tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(fs::File::create(&path).unwrap())
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        let mut app = App::new();
        // An absent FontCx bypasses family_by_name, and clear() keeps system fonts.
        let mut fonts = FontCx::default();
        fonts.collection =
            fontique::Collection::new(fontique::CollectionOptions {
                system_fonts: false,
                ..default()
            });
        app.insert_resource(fonts)
            .add_plugins((
                MinimalPlugins,
                StatesPlugin,
                ClientSchedule,
                SettingsPlugin,
                SessionPlugin,
                GameplayPlugin,
                MenuPlugin,
            ))
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>();
        app.world_mut().spawn(Window::default());
        app.update();
        app.update();
        let world = app.world_mut();
        assert!(
            world
                .query::<&MenuAction>()
                .iter(world)
                .any(|a| *a == MenuAction::Singleplayer)
        );
    });
    let log = fs::read_to_string(path).unwrap();
    let warnings: Vec<_> = log
        .lines()
        .filter(|line| line.contains("WARN") && line.contains("CJK"))
        .collect();
    assert_eq!(warnings.len(), 1, "{log}");
    assert!(warnings[0].contains(&UiFont::FAMILIES.join(", ")));
}
