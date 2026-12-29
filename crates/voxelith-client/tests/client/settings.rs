use super::harness::Harness;
use bevy::{
    input::mouse::AccumulatedMouseMotion,
    prelude::*,
    window::{
        CursorGrabMode, CursorOptions, MonitorSelection, PresentMode,
        PrimaryWindow, WindowMode,
    },
};
use std::fs;
use tempfile::tempdir;
use voxelith_client::{DataDir, Motion, Settings, WorldCamera};

/// Persist every setting, creating the data directory on first use.
#[test]
fn settings_roundtrip() {
    let root = tempdir().unwrap();
    let data = DataDir(root.path().join("game"));
    let settings = Settings::builder()
        .view_distance(12)
        .fov(84.)
        .brightness(0.2)
        .fullscreen(true)
        .vsync(false)
        .ui_scale(1.25)
        .sensitivity(1.7)
        .invert_y(true)
        .volume(0.35)
        .language("zh_cn")
        .hints(false)
        .learned(["hint.knap".into()].into())
        .build();
    settings.save(&data.settings()).unwrap();
    assert_eq!(Settings::load(&data.settings()), settings);
    assert_eq!(data.saves(), root.path().join("game/saves"));
    let window = settings.window();
    assert_eq!(window.title, "Voxelith");
    assert_eq!(
        window.mode,
        WindowMode::BorderlessFullscreen(MonitorSelection::Current)
    );
    assert_eq!(window.present_mode, PresentMode::AutoNoVsync);
}

/// Recover from both absent and unreadable JSON without overwriting the file.
#[test]
fn settings_missing_file_defaults() {
    let root = tempdir().unwrap();
    let path = root.path().join("settings.json");
    assert_eq!(Settings::load(&path), Settings::default());
    assert!(!path.exists());
    fs::write(&path, "{").unwrap();
    assert_eq!(Settings::load(&path), Settings::default());
    assert_eq!(fs::read_to_string(&path).unwrap(), "{");
    // The next change replaces the file, but not the copy of what was in there.
    Settings::default().save(&path).unwrap();
    let copy = root.path().join("settings.json.damaged");
    assert_eq!(fs::read_to_string(copy).unwrap(), "{");
}

/// Nobody writes through a link that has taken the place of the copy, not even in a directory
/// where the link has to stay.
#[cfg(unix)]
#[test]
fn a_copy_of_damaged_settings_follows_no_link() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    for mode in [0o755, 0o555] {
        let root = tempdir().unwrap();
        let other = root.path().join("other.txt");
        fs::write(&other, "mine").unwrap();
        let data = root.path().join("data");
        fs::create_dir(&data).unwrap();
        let path = data.join("settings.json");
        fs::write(&path, "{").unwrap();
        let copy = data.join("settings.json.damaged");
        symlink(&other, &copy).unwrap();
        fs::set_permissions(&data, fs::Permissions::from_mode(mode)).unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        // The directory has to be empty before it can go away.
        fs::set_permissions(&data, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(fs::read_to_string(&other).unwrap(), "mine", "{mode:o}");
        assert_eq!(copy.is_symlink(), mode == 0o555);
    }
}

/// A number that no setting can hold costs only that setting.
#[test]
fn an_infinite_setting_leaves_the_others_alone() {
    let root = tempdir().unwrap();
    let path = root.path().join("settings.json");
    let text = r#"{"brightness":1e100,"learned":["hint.knap"],"volume":0.35}"#;
    fs::write(&path, text).unwrap();
    let read = Settings::load(&path);
    assert_eq!(read.brightness, Settings::default().brightness);
    assert_eq!(read.volume, 0.35);
    assert_eq!(read, Settings::load(&path));
    read.save(&path).unwrap();
    let saved = fs::read_to_string(&path).unwrap();
    assert!(saved.contains("hint.knap"), "{saved}");
}

/// Whatever stops a write, the last complete file is still there.
#[test]
fn a_failed_write_keeps_the_old_settings() {
    let root = tempdir().unwrap();
    let path = root.path().join("settings.json");
    let old = Settings::builder().fov(84.).build();
    old.save(&path).unwrap();
    let blocked = format!("settings.json.{}.tmp", std::process::id());
    let blocked = root.path().join(blocked);
    fs::create_dir(&blocked).unwrap();
    let new = Settings::builder().fov(95.).build();
    new.save(&path).unwrap_err();
    assert_eq!(Settings::load(&path), old);
    fs::remove_dir(&blocked).unwrap();
    new.save(&path).unwrap();
    assert_eq!(Settings::load(&path), new);
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
}

/// Every field that a file can hold also comes back from there, without a list of them.
#[test]
fn each_field_is_read_on_its_own() {
    let root = tempdir().unwrap();
    let path = root.path().join("settings.json");
    let changed = Settings::builder()
        .view_distance(12)
        .fov(84.)
        .brightness(0.2)
        .fullscreen(true)
        .vsync(true)
        .ui_scale(1.25)
        .sensitivity(1.7)
        .invert_y(true)
        .volume(0.35)
        .language("zh_cn")
        .hints(false)
        .minimap(false)
        .learned(["hint.knap".into()].into())
        .build();
    let changed = serde_json::to_value(changed).unwrap();
    let default = serde_json::to_value(Settings::default()).unwrap();
    for (name, value) in changed.as_object().unwrap() {
        assert_ne!(value, &default[name], "{name}");
        let mut one = serde_json::Map::new();
        one.insert(name.clone(), value.clone());
        fs::write(&path, serde_json::to_vec(&one).unwrap()).unwrap();
        let loaded = serde_json::to_value(Settings::load(&path)).unwrap();
        let mut expected = default.clone();
        expected[name] = value.clone();
        assert_eq!(loaded, expected, "{name}");
    }
    // A file of another version is not a damaged one.
    assert!(!root.path().join("settings.json.damaged").exists());
    fs::write(&path, r#"{"fov": "wide", "volume": 0.5, "later": 1}"#).unwrap();
    assert_eq!(
        Settings::load(&path),
        Settings::builder().volume(0.5).build()
    );
    assert!(root.path().join("settings.json.damaged").exists());
}

/// Preserve valid siblings even if a different value fails deserialization.
#[test]
fn settings_clamp_and_fallback_per_field() {
    let root = tempdir().unwrap();
    let path = root.path().join("settings.json");
    fs::write(
        &path,
        r#"{"fov":500,"view_distance":99,"brightness":"x","vsync":false}"#,
    )
    .unwrap();
    assert_eq!(
        Settings::load(&path),
        Settings::builder()
            .fov(110.)
            .view_distance(16)
            .vsync(false)
            .build()
    );
    fs::write(&path, r#"{"view_distance":-1,"ui_scale":1.4,"sensitivity":0,"brightness":2,"volume":7,"invert_y":true}"#).unwrap();
    assert_eq!(
        Settings::load(&path),
        Settings::builder()
            .view_distance(2)
            .ui_scale(1.5)
            .sensitivity(0.1)
            .brightness(1.)
            .volume(1.)
            .invert_y(true)
            .build()
    );
}

/// Check real mouse sampling and camera updates without recreating the session.
#[test]
fn fov_and_sensitivity_apply_live() {
    let Harness(mut app, _peer) = Harness::new();
    let world = app.world_mut();
    world
        .query::<&mut CursorOptions>()
        .single_mut(world)
        .unwrap()
        .grab_mode = CursorGrabMode::Locked;
    world.resource_mut::<AccumulatedMouseMotion>().delta = Vec2::splat(10.);
    app.update();
    let before = app.world().resource::<Motion>().pose;
    assert!((before.yaw + 0.02).abs() < 1e-6);
    assert!((before.pitch + 0.02).abs() < 1e-6);
    app.insert_resource(
        Settings::builder()
            .fov(95.)
            .sensitivity(2.)
            .invert_y(true)
            .build(),
    );
    app.update();
    let world = app.world_mut();
    let after = world.resource::<Motion>().pose;
    assert!((after.yaw - before.yaw + 0.04).abs() < 1e-6);
    assert!((after.pitch - before.pitch - 0.04).abs() < 1e-6);
    // A live FOV change targets only the terrain view.
    let Projection::Perspective(camera) = world
        .query_filtered::<&Projection, With<WorldCamera>>()
        .single(world)
        .unwrap()
    else {
        panic!("expected perspective camera");
    };
    assert!((camera.fov - 95_f32.to_radians()).abs() < 1e-6);
    // A live edit unrelated to FOV must leave the camera change tick untouched.
    let mut projections =
        world.query_filtered::<Ref<'_, Projection>, With<WorldCamera>>();
    let tick = projections.single(world).unwrap().last_changed();
    world.resource_mut::<Settings>().invert_y = false;
    app.update();
    assert_eq!(
        projections.single(app.world()).unwrap().last_changed(),
        tick
    );
}

/// Apply display changes even outside gameplay, and persist F11 immediately.
#[test]
fn ui_scale_applies() {
    let root = tempdir().unwrap();
    let data = DataDir(root.path().into());
    let path = data.settings();
    let Harness(mut app, _) = Harness::base();
    app.insert_resource(data);
    // Leave room for the requested 1.75x while testing unrelated display modes.
    let mut window = Window::default();
    window.resolution.set(1920., 1080.);
    let window = app.world_mut().spawn((window, PrimaryWindow)).id();
    app.update();
    app.insert_resource(
        Settings::builder().ui_scale(1.75).vsync(false).build(),
    );
    Harness::press_key(&mut app, KeyCode::F11);
    app.update();
    assert!((app.world().resource::<UiScale>().0 - 1.75).abs() < 1e-6);
    let current = app.world().get::<Window>(window).unwrap();
    assert_eq!(
        current.mode,
        WindowMode::BorderlessFullscreen(MonitorSelection::Current)
    );
    assert_eq!(current.present_mode, PresentMode::AutoNoVsync);
    assert!(Settings::load(&path).fullscreen);
    // A second key press restores windowed mode and persists the reverse transition.
    Harness::press_key(&mut app, KeyCode::F11);
    app.world_mut().resource_mut::<Settings>().vsync = true;
    app.update();
    let current = app.world().get::<Window>(window).unwrap();
    assert_eq!(current.mode, WindowMode::Windowed);
    assert_eq!(current.present_mode, PresentMode::AutoVsync);
    assert_eq!(Settings::load(&path), *app.world().resource::<Settings>());
}

/// Fit both axes in logical pixels without changing the preference or dirtying an equal scale.
#[test]
fn ui_scale_fits_the_window() {
    let Harness(mut app, _) = Harness::base();
    app.insert_resource(Settings::builder().ui_scale(2.).build());
    let window = app
        .world_mut()
        .spawn((Window::default(), PrimaryWindow))
        .id();
    for (width, height, dpi, expected) in [
        (1280, 720, 1., 1280. / 880.),
        (1920, 1080, 1., 2.),
        (1920, 1080, 2., 960. / 880.),
        (1920, 720, 1., 720. / 480.),
        (0, 720, 1., 1.5),
        (1280, 0, 1., 1.5),
        (1920, 1080, 1., 2.),
    ] {
        let mut w = app.world_mut().get_mut::<Window>(window).unwrap();
        w.resolution.set_physical_resolution(width, height);
        w.resolution.set_scale_factor(dpi);
        app.update();
        let scale = app.world().resource::<UiScale>().0;
        assert!(
            (scale - expected).abs() < 1e-5,
            "{width}x{height} at {dpi}: {scale}"
        );
        assert_eq!(
            app.world().resource::<Settings>().ui_scale.to_bits(),
            2_f32.to_bits()
        );
    }
    let tick = app.world().resource_ref::<UiScale>().last_changed();
    // A resize with the same effective scale must not reapply display preferences.
    let mut w = app.world_mut().get_mut::<Window>(window).unwrap();
    w.present_mode = PresentMode::AutoVsync;
    w.resolution.set(2000., 1200.);
    app.update();
    app.update();
    assert_eq!(app.world().resource_ref::<UiScale>().last_changed(), tick);
    assert_eq!(
        app.world().get::<Window>(window).unwrap().present_mode,
        PresentMode::AutoVsync
    );
}
