//! Exercise real local connections across multiple lifetimes of one client app.
use super::harness::Harness;
use bevy::{
    prelude::*,
    time::TimeUpdateStrategy,
    window::{CursorGrabMode, CursorOptions},
};
use clap::Parser;
use std::{
    fs,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use voxelith_client::{
    AppState, BootPlugin, Cli, ClientAssets, ClientChunks, ClientClock,
    ClientInventory, ClientLight, ClientState, DataDir, Failure,
    GameplayPlugin, HostedWorld, MenuPlugin, MenuScreen, Motion, Paused,
    SessionRequest, SkyViewPlugin, TerrainMaterial,
};
use voxelith_core::{
    BlockId, BlockRegistry, ChunkPos, Content, GameMode, InventoryAction,
};
use voxelith_protocol::{
    InventoryRequest, InventorySnapshot, PlayerMove, TimeSync,
};
use voxelith_server::{ServerConfig, ServerHandle, WorldCreation};

struct Game {
    client: Harness,
    root: TempDir,
}

impl Game {
    /// Boot the actual CLI plugin without creating a native window or renderer.
    fn new(direct: bool) -> Self {
        let root = tempfile::tempdir().expect("create data directory");
        let dir = root.path().join("saves/test");
        let mut args = vec![
            "voxelith",
            "--data-dir",
            root.path().to_str().expect("UTF-8 data directory"),
            "--content",
            BlockRegistry::BUNDLED_CONTENT,
            "--view-radius",
            "2",
        ];
        if direct {
            args.extend([
                "--seed",
                "-81",
                "--world",
                dir.to_str().expect("UTF-8 world path"),
            ]);
        }
        let cli = Cli::parse_from(args);
        let mut app = Harness::stores();
        // Include the real eye, dome and celestial lifetimes without a GPU.
        app.register_required_components::<Mesh3d, Visibility>()
            .insert_resource(DataDir::from(&cli))
            .add_plugins((
                SkyViewPlugin,
                BootPlugin(cli),
                GameplayPlugin,
                MenuPlugin,
            ));
        app.finish();
        app.cleanup();
        app.update();
        Self {
            client: Harness(app, None),
            root,
        }
    }

    /// Use a creative world so the real server can grant a nonempty inventory.
    fn creative() -> WorldCreation {
        WorldCreation::builder()
            .name("Test".into())
            .game_mode(GameMode::Creative)
            .calendar(default())
            .death_penalty(default())
            .build()
    }

    /// Resolve the same save for CLI and menu entry.
    fn dir(&self) -> PathBuf {
        self.root.path().join("saves/test")
    }

    /// Pump frames until a server acknowledgement or a client transition arrives.
    fn until(&mut self, ready: impl Fn(&World) -> bool) {
        let start = Instant::now();
        loop {
            self.client.0.update();
            let world = self.client.0.world();
            if ready(world) {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "session stalled at {:?}: {:?}",
                world.get_resource::<State<ClientState>>(),
                world.get_resource::<Failure>().map(|err| &err.0)
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Submit a request without assuming admission will succeed.
    fn request(&mut self, creation: Option<WorldCreation>) {
        let dir = self.dir();
        let world = self.client.0.world_mut();
        world.insert_resource(SessionRequest { dir, creation });
        world
            .resource_mut::<NextState<AppState>>()
            .set(AppState::Session);
    }

    /// Enter from the world list and wait for the first playing frame.
    fn enter(&mut self, creation: Option<WorldCreation>) {
        self.request(creation);
        self.until(|w| {
            w.get_resource::<State<ClientState>>()
                .is_some_and(|s| **s == ClientState::Playing)
        });
        assert_eq!(self.screen(), MenuScreen::None);
    }

    /// Read the current page rather than an unapplied transition request.
    fn screen(&self) -> MenuScreen {
        **self.client.0.world().resource::<State<MenuScreen>>()
    }

    /// Press one key for one frame without a platform input plugin.
    fn tap(&mut self, key: KeyCode) {
        self.client
            .0
            .world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(key);
        self.client.0.update();
        self.client
            .0
            .world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
    }

    /// Use the same transition as the pause menu button and wait for the join.
    fn quit(&mut self) {
        self.client
            .0
            .world_mut()
            .resource_mut::<NextState<MenuScreen>>()
            .set(MenuScreen::Saving);
        self.client.0.update();
        assert_eq!(self.screen(), MenuScreen::Saving);
        self.until(|w| **w.resource::<State<AppState>>() == AppState::MainMenu);
        assert_eq!(self.screen(), MenuScreen::Worlds);
    }

    /// Count scene entities separately from Bevy's permanent resource storage slots.
    fn baseline(&mut self) -> (usize, Vec<std::any::TypeId>) {
        let world = self.client.0.world_mut();
        let entities = world
            .query_filtered::<Entity, Without<bevy::ecs::resource::IsResource>>(
            )
            .iter(world)
            .count();
        // Bevy keeps transition history independently of the session's resources.
        use std::any::TypeId;
        let history = [
            TypeId::of::<PreviousState<AppState>>(),
            TypeId::of::<PreviousState<ClientState>>(),
            TypeId::of::<PreviousState<MenuScreen>>(),
            TypeId::of::<PreviousState<bevy_replicon::prelude::ClientState>>(),
        ];
        let mut resources: Vec<_> = world
            .iter_resources()
            .map(|(_, info, _)| info.type_id().expect("typed Bevy resource"))
            .filter(|id| !history.contains(id))
            .collect();
        resources.sort();
        (entities, resources)
    }

    /// Read only fully published metadata from the temporary world.
    fn metadata(&self) -> serde_json::Value {
        serde_json::from_slice(
            &fs::read(self.dir().join("world.json"))
                .expect("read world metadata"),
        )
        .expect("decode world metadata")
    }
}

/// Reuse the same assets but restore the server's saved inventory and orientation.
#[test]
fn enter_exit_twice_leaves_no_residue() {
    let mut game = Game::new(false);
    assert_eq!(game.screen(), MenuScreen::Title);
    assert!(game.client.0.world().contains_resource::<ClientAssets>());
    let baseline = game.baseline();
    game.enter(Some(Game::creative()));
    let mut pose = game.client.0.world().resource::<Motion>().pose;
    pose.yaw = 1.2;
    game.client.0.world_mut().write_message(PlayerMove(pose));
    let world = game.client.0.world_mut();
    let stick = world
        .resource::<voxelith_client::ClientContent>()
        .0
        .items
        .id("base:stick")
        .unwrap();
    // Close puts the picked stack into the backpack before the final acknowledgement.
    for (seq, action) in [
        (1, InventoryAction::CreativePick(stick)),
        (2, InventoryAction::Close),
        (3, InventoryAction::Select(3)),
    ] {
        world.write_message(InventoryRequest { seq, action });
    }
    game.until(|w| {
        w.resource::<Messages<InventorySnapshot>>()
            .iter_current_update_messages()
            .any(|m| m.inventory.selected == 3)
    });
    let inventory = game
        .client
        .0
        .world()
        .resource::<ClientInventory>()
        .inventory
        .clone();
    assert!(
        inventory
            .backpack
            .iter()
            .flatten()
            .any(|stack| stack.item == stick)
    );
    game.quit();
    // Compare the same UI roots on both sides of teardown.
    game.tap(KeyCode::Escape);
    assert_eq!(game.baseline(), baseline);
    game.enter(None);
    game.until(|w| w.resource::<ClientInventory>().inventory.selected == 3);
    assert_eq!(game.client.0.world().resource::<Motion>().pose, pose);
    assert_eq!(
        game.client
            .0
            .world()
            .resource::<ClientInventory>()
            .inventory,
        inventory
    );
    game.quit();
    // Compare the same UI roots on both sides of teardown.
    game.tap(KeyCode::Escape);
    assert_eq!(game.baseline(), baseline);
}

/// Submit isolated columns faster than the lighting budget and leave before mesh polling.
#[test]
fn late_worker_results_dropped_after_exit() {
    let mut game = Game::new(false);
    game.enter(Some(WorldCreation::for_directory(&game.dir(), 0)));
    let positions: Vec<_> = (0..16)
        .map(|i| ChunkPos(IVec3::new(1000 + 3 * i, 0, 0)))
        .collect();
    for &pos in &positions {
        game.client.block(pos, BlockId(1));
        game.client.send_climate(pos.0.xz());
    }
    let lit = |w: &World| {
        positions
            .iter()
            .filter(|pos| {
                w.resource::<ClientLight>().levels().is_lit(pos.0.xz())
            })
            .count()
    };
    game.until(|w| lit(w) > 0);
    assert!(lit(game.client.0.world()) < positions.len());
    game.quit();
    assert!(!game.client.0.world().contains_resource::<ClientChunks>());
    game.enter(None);
    for _ in 0..8 {
        game.client.0.update();
    }
    let world = game.client.0.world_mut();
    assert_eq!(lit(world), 0);
    assert!(
        positions.iter().all(|&pos| world
            .resource::<ClientChunks>()
            .snapshot(pos)
            .is_none())
    );
    let mut terrain = world
        .query_filtered::<&Transform, With<MeshMaterial3d<TerrainMaterial>>>();
    assert!(terrain.iter(world).all(|t| t.translation.x.abs() < 20000.));
    game.quit();
}

/// Save a newly configured world while paused, then inspect the completed write.
#[test]
fn save_and_quit_persists_and_updates_last_played() {
    let mut game = Game::new(false);
    // Creation keeps the seed and rules together.
    let mut creation = Game::creative();
    creation.seed = -42;
    game.enter(Some(creation));
    let meta = game.metadata();
    assert_eq!(meta["name"], "Test");
    assert_eq!(meta["seed"], -42);
    let first = meta["last_played"].as_u64().unwrap();
    game.tap(KeyCode::Escape);
    game.until(|w| {
        w.resource::<Messages<TimeSync>>()
            .iter_current_update_messages()
            .any(|m| m.paused)
    });
    thread::sleep(Duration::from_millis(1050));
    game.quit();
    assert!(game.metadata()["last_played"].as_u64().unwrap() > first);
    assert!(game.dir().join("players/Player.json").is_file());
}

/// A dead transport must allow dismissal without terminating the application.
#[test]
fn failure_returns_to_menu() {
    // Keep the handle outside the app to terminate a real server mid-session.
    let root = tempfile::tempdir().unwrap();
    let config = ServerConfig::builder()
        .creation(Some(WorldCreation::for_directory(
            &root.path().join("saves/test"),
            0,
        )))
        .world_dir(root.path().join("saves/test"))
        .content_root(BlockRegistry::BUNDLED_CONTENT.into())
        .build();
    let client = Harness::connect(Content::load(&config.content_root).unwrap());
    let mut game = Game { client, root };
    let server =
        ServerHandle::spawn(config, game.client.1.take().unwrap()).unwrap();
    game.until(|w| {
        w.get_resource::<State<ClientState>>()
            .is_some_and(|s| **s == ClientState::Playing)
    });
    server.shutdown(Duration::from_secs(10)).unwrap();
    game.until(|w| **w.resource::<State<MenuScreen>>() == MenuScreen::Failed);
    let app = &mut game.client.0;
    assert_eq!(
        **app.world().resource::<State<ClientState>>(),
        ClientState::Failed
    );
    assert!(
        app.world()
            .resource::<Failure>()
            .0
            .contains("failed.disconnected")
    );
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Escape);
    app.update();
    assert_eq!(
        **app.world().resource::<State<AppState>>(),
        AppState::MainMenu
    );
    assert_eq!(
        **app.world().resource::<State<MenuScreen>>(),
        MenuScreen::Title
    );
    assert!(app.should_exit().is_none());
    assert!(!app.world().contains_resource::<Failure>());
}

/// Verify the server's pause acknowledgement and both fixed and frame input gates.
#[test]
fn pause_sends_and_gates_input() {
    let mut game = Game::new(false);
    game.enter(Some(WorldCreation::for_directory(&game.dir(), 0)));
    game.tap(KeyCode::Escape);
    assert_eq!(game.screen(), MenuScreen::Pause);
    assert!(game.client.0.world().resource::<Paused>().0);
    game.until(|w| {
        w.resource::<Messages<TimeSync>>()
            .iter_current_update_messages()
            .any(|m| m.paused)
    });
    let world = game.client.0.world_mut();
    let pose = world.resource::<Motion>().pose;
    let clock = world.resource::<ClientClock>().now();
    world.insert_resource(TimeUpdateStrategy::ManualDuration(
        Duration::from_millis(100),
    ));
    world
        .resource_mut::<NextState<MenuScreen>>()
        .set(MenuScreen::Settings);
    world
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::KeyW);
    game.tap(KeyCode::Digit4);
    assert_eq!(
        game.client
            .0
            .world()
            .resource::<ClientInventory>()
            .inventory
            .selected,
        0
    );
    assert_eq!(game.client.0.world().resource::<Motion>().pose, pose);
    assert_eq!(game.client.0.world().resource::<ClientClock>().now(), clock);
    game.tap(KeyCode::Escape);
    assert_eq!(game.screen(), MenuScreen::Pause);
    game.tap(KeyCode::Escape);
    assert!(!game.client.0.world().resource::<Paused>().0);
    game.until(|w| {
        w.resource::<Messages<TimeSync>>()
            .iter_current_update_messages()
            .any(|m| !m.paused)
    });
    game.quit();
}

/// An open inventory consumes Escape before the pause transition.
#[test]
fn esc_closes_inventory_before_pausing() {
    let mut game = Game::new(false);
    game.enter(Some(WorldCreation::for_directory(&game.dir(), 0)));
    game.tap(KeyCode::KeyE);
    game.tap(KeyCode::Escape);
    assert_eq!(game.screen(), MenuScreen::None);
    let world = game.client.0.world_mut();
    assert_eq!(
        world
            .query::<&CursorOptions>()
            .single(world)
            .unwrap()
            .grab_mode,
        CursorGrabMode::Locked
    );
    game.tap(KeyCode::Escape);
    assert_eq!(game.screen(), MenuScreen::Pause);
    let world = game.client.0.world_mut();
    assert!(
        world
            .query::<&CursorOptions>()
            .single(world)
            .unwrap()
            .visible
    );
    game.quit();
}

/// Losing window focus needs no mouse event or prior pointer capture.
#[test]
fn focus_loss_pauses() {
    let mut game = Game::new(false);
    game.enter(Some(WorldCreation::for_directory(&game.dir(), 0)));
    let world = game.client.0.world_mut();
    world
        .query::<&mut Window>()
        .single_mut(world)
        .unwrap()
        .focused = false;
    game.client.0.update();
    assert_eq!(game.screen(), MenuScreen::Pause);
    assert!(game.client.0.world().resource::<Paused>().0);
    game.quit();
}

/// The startup request is consumed once and cannot force a reconnect after saving.
#[test]
fn cli_world_enters_directly_and_quits_to_menu() {
    let mut game = Game::new(true);
    game.until(|w| {
        w.get_resource::<State<ClientState>>()
            .is_some_and(|s| **s == ClientState::Playing)
    });
    // The CLI folder and seed are persisted together on first launch.
    assert_eq!(game.metadata()["seed"], -81);
    assert_eq!(game.metadata()["name"], "test");
    assert!(!game.client.0.world().contains_resource::<SessionRequest>());
    game.quit();
    game.client.0.update();
    assert_eq!(game.screen(), MenuScreen::Worlds);
    assert!(game.dir().join("world.json").is_file());
}

/// A final flush error must survive later frames and the real failure page's exit hook.
#[test]
fn failed_save_and_quit_shows_one_dismissible_failure() {
    let mut game = Game::new(false);
    game.enter(Some(Game::creative()));
    // A directory at the atomic replacement path blocks writes even as root.
    fs::create_dir(game.dir().join("world.json.tmp")).unwrap();
    game.tap(KeyCode::Escape);
    game.client
        .0
        .world_mut()
        .resource_mut::<NextState<MenuScreen>>()
        .set(MenuScreen::Saving);
    game.until(|w| **w.resource::<State<MenuScreen>>() == MenuScreen::Failed);
    for _ in 0..3 {
        game.client.0.update();
        assert_eq!(game.screen(), MenuScreen::Failed);
        assert!(
            game.client
                .0
                .world()
                .resource::<Failure>()
                .0
                .contains("world.json")
        );
    }
    assert!(!game.client.0.world().contains_resource::<HostedWorld>());
    game.tap(KeyCode::Escape);
    assert_eq!(game.screen(), MenuScreen::Title);
    assert_eq!(
        **game.client.0.world().resource::<State<AppState>>(),
        AppState::MainMenu
    );
    assert!(!game.client.0.world().contains_resource::<Failure>());
}

/// A damaged chunk under the player must lead to a readable, dismissible failure.
#[test]
fn damaged_spawn_chunk_is_reported() {
    let mut game = Game::new(false);
    game.enter(Some(Game::creative()));
    let pose = game
        .client
        .0
        .world()
        .resource::<voxelith_client::Motion>()
        .pose;
    game.quit();
    let [x, y, z] = pose.position.floor().as_ivec3().to_array().map(|v| v >> 5);
    let chunk = game.dir().join(format!("chunks/{x}_{y}_{z}.bin"));
    fs::write(&chunk, b"damaged").unwrap();
    game.request(None);
    game.until(|w| **w.resource::<State<MenuScreen>>() == MenuScreen::Failed);
    assert_eq!(
        game.client.0.world().resource::<Failure>().0,
        "failed.damaged_chunk"
    );
    game.tap(KeyCode::Escape);
    game.until(|w| **w.resource::<State<AppState>>() == AppState::MainMenu);
    assert_eq!(fs::read(chunk).unwrap(), b"damaged");
}

/// Hold a real server inside player loading while the client dismisses a rejection.
#[cfg(unix)]
#[test]
fn slow_shutdown_keeps_world_locked_until_join() {
    use std::{process::Command, sync::mpsc};
    use voxelith_protocol::Rejected;

    let mut game = Game::new(false);
    let players = game.dir().join("players");
    fs::create_dir_all(&players).unwrap();
    let fifo = players.join("Player.json");
    assert!(
        Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    // Rendezvous with the server read, then withhold EOF until the client has kept
    // drawing several frames. Bound the wait so a blocking join fails the test.
    let (opened, ready) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let writer = thread::spawn(move || {
        let _file = fs::OpenOptions::new().write(true).open(fifo).unwrap();
        opened.send(()).unwrap();
        gate.recv_timeout(Duration::from_secs(5)).unwrap();
    });
    game.request(Some(Game::creative()));
    game.until(|_| ready.try_recv().is_ok());
    game.client.0.world_mut().write_message(Rejected {
        reason: "admission failed".into(),
    });
    game.until(|w| **w.resource::<State<MenuScreen>>() == MenuScreen::Failed);
    // Enter activates the actual return button, exercising the mouse route too.
    game.tap(KeyCode::Enter);
    for _ in 0..5 {
        game.client.0.update();
        assert_eq!(game.screen(), MenuScreen::Saving);
        let world = game.client.0.world();
        assert_eq!(world.resource::<HostedWorld>().dir, game.dir());
        assert_eq!(**world.resource::<State<AppState>>(), AppState::Session);
    }
    release.send(()).unwrap();
    writer.join().unwrap();
    game.until(|w| **w.resource::<State<AppState>>() == AppState::MainMenu);
    assert_eq!(game.screen(), MenuScreen::Title);
    assert!(!game.client.0.world().contains_resource::<HostedWorld>());
}

/// A list rebuilt before the host joins must not expose its save to offline actions.
#[test]
fn hosted_row_stays_disabled_until_join() {
    use bevy::{ui::InteractionDisabled, ui_widgets::Activate};
    use voxelith_client::MenuAction;

    let mut game = Game::new(false);
    game.enter(Some(Game::creative()));
    // Exercise the lock independently of the saving page that normally hides the list.
    game.client
        .0
        .world_mut()
        .resource_mut::<NextState<MenuScreen>>()
        .set(MenuScreen::Worlds);
    game.client.0.update();
    let world = game.client.0.world_mut();
    let mut actions = world.query::<(Entity, &MenuAction)>();
    for action in [
        MenuAction::Select(0),
        MenuAction::Enter,
        MenuAction::Rename,
        MenuAction::Delete,
    ] {
        let (entity, _) =
            actions.iter(world).find(|(_, a)| **a == action).unwrap();
        assert!(world.get::<InteractionDisabled>(entity).is_some());
        world.trigger(Activate { entity });
        world.flush();
    }
    assert!(!world.contains_resource::<SessionRequest>());
    assert!(matches!(
        *world.resource::<NextState<MenuScreen>>(),
        NextState::Unchanged
    ));
    game.quit();
    let world = game.client.0.world_mut();
    let (row, _) = actions
        .iter(world)
        .find(|(_, a)| **a == MenuAction::Select(0))
        .unwrap();
    assert!(world.get::<InteractionDisabled>(row).is_none());
}
