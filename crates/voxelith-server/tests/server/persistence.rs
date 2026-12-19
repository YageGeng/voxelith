use std::{
    fs, thread,
    time::{Duration, Instant},
};

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, ChunkPos, Content, GameMode, Inventory, ItemId,
    ItemStack,
};
use voxelith_protocol::*;
use voxelith_server::{
    ChunkMap, PlayerSave, ServerError, ServerHandle, ServerPlugin, WorldSave,
};

use super::harness::{Harness, Inbox, TestWorld};

impl Harness {
    /// Wait for an acknowledged edit before triggering a save boundary.
    fn edit_spawn(&mut self) {
        let pos = Self::target(self.spawn);
        // The target can contain leaves even when the body is clear.
        self.stamp(pos, BlockId::AIR);
        self.equip(0, BlockId(1));
        self.send(0, PlaceBlock { pos, slot: 0 });
        self.pump(2);
        assert_eq!(
            self.received::<BlockChanged>(0),
            [BlockChanged {
                pos,
                block: BlockId(1)
            }]
        );
    }

    /// Disconnect the last player, discard memory and join the same world.
    fn restart(mut self) -> Self {
        let edited = !self.received::<BlockChanged>(0).is_empty();
        self.clients.clear();
        // The manual harness has no ServerHandle to join the departure batch.
        let player = self.save.0.world_dir.join("players/Player0.json");
        let chunk = self.save.chunk_path(Self::target(self.spawn).chunk());
        self.pump_until(
            |_| player.is_file() && (!edited || chunk.is_file()),
            300,
        );
        drop(self.server);
        let mut h = Self::open(self.save, 1);
        h.hello(0, PROTOCOL_VERSION);
        let expected = Self::chunks_for(h.save.0.view_radius);
        h.pump_until(|h| h.received::<ChunkData>(0).len() == expected, 300);
        h
    }

    /// Drive a real client while the server ticks independently of this test.
    fn threaded_edit(
        save: &TestWorld,
    ) -> (ServerHandle, App, std::path::PathBuf) {
        let (server, client) = LocalTransport::pair();
        // Seed the threaded player through the same v5 file used at admission.
        let content = Content::load(&save.0.content_root).expect("base pack");
        let registry = &content.blocks;
        let (disk, _) = WorldSave::open_or_create(&save.0, registry)
            .expect("threaded world");
        let mut inventory = Inventory::default();
        inventory.hotbar[0] = Some(ItemStack {
            item: ItemId(1),
            count: 1,
            durability: None,
        });
        let player = PlayerSave {
            pose: PlayerPose {
                position: disk.spawn(),
                yaw: 0.,
                pitch: 0.,
            },
            game_mode: Some(GameMode::Creative),
            inventory: (&inventory, &content).into(),
        };
        let player_path = save.0.world_dir.join("players/Ada.json");
        fs::write(
            &player_path,
            serde_json::to_vec(&player).expect("encode player"),
        )
        .expect("seed player");
        let handle =
            ServerHandle::spawn(save.0.clone(), server).expect("spawn");
        let mut client = Self::client(client);
        let start = Instant::now();
        let mut sent = false;
        loop {
            client.update();
            assert!(start.elapsed() < Duration::from_secs(15), "no edit reply");
            if let Some(welcome) =
                client.world().resource::<Inbox<Welcome>>().0.first()
            {
                // Use the same coordinate as the manual harness on the live server.
                let pos = Self::target(welcome.pose.position);
                if !client
                    .world()
                    .resource::<Inbox<BlockChanged>>()
                    .0
                    .is_empty()
                {
                    let path = save.chunk_path(pos.chunk());
                    // The shutdown tests use the next player write as their barrier.
                    fs::remove_file(&player_path)
                        .expect("remove initial player");
                    return (handle, client, path);
                }
                if !sent
                    && let Some(chunk) = client
                        .world()
                        .resource::<Inbox<ChunkData>>()
                        .0
                        .iter()
                        .find(|c| c.pos == pos.chunk())
                {
                    // The threaded app owns its map, so choose a valid edit from its snapshot.
                    let current = chunk.storage.get(pos.local());
                    if current == BlockId::AIR
                        || registry
                            .def(current)
                            .expect("registered block")
                            .fluid
                    {
                        client
                            .world_mut()
                            .write_message(PlaceBlock { pos, slot: 0 });
                    } else {
                        client
                            .world_mut()
                            .write_message(MiningTarget(Some(pos)));
                    }
                    sent = true;
                }
            } else {
                // Authorization happens on the other thread before game sessions.
                client.world_mut().write_message(Hello {
                    protocol_version: PROTOCOL_VERSION,
                    player_name: "Ada".into(),
                    view_radius: 8,
                });
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// A cleanly unloaded edit must replace generated air in the next snapshot.
#[test]
fn edit_persists_across_restart() {
    let mut h = Harness::playing(1);
    h.edit_spawn();
    let h = h.restart();
    let pos = Harness::target(h.spawn);
    let data = h
        .received::<ChunkData>(0)
        .iter()
        .find(|c| c.pos == pos.chunk())
        .expect("spawn");
    assert_eq!(data.storage.get(pos.local()), BlockId(1));
    assert!(!h.server.world().resource::<ChunkMap>().0[&pos.chunk()].dirty);
}

/// Neither generation nor loading may leave extra chunk files behind.
#[test]
fn unedited_chunks_not_written() {
    let mut h = Harness::playing(1);
    h.edit_spawn();
    let h = h.restart();
    let files: Vec<_> = fs::read_dir(h.save.0.world_dir.join("chunks"))
        .expect("chunks")
        .map(|entry| entry.expect("file").file_name())
        .collect();
    assert_eq!(
        files,
        [h.save
            .chunk_path(Harness::target(h.spawn).chunk())
            .file_name()
            .unwrap()]
    );
}

/// Disconnect must persist the whole pose and update the next welcome.
#[test]
fn welcome_carries_saved_orientation() {
    let mut h = Harness::playing(1);
    // This offset would disappear if the wire or save rounded to f32.
    let position = h.spawn + DVec3::X * 0.000_000_01;
    h.move_to(position);
    let mut h = h.restart();
    // The handshake must match the replicated pose, including both angles.
    let expected = PlayerPose {
        position,
        yaw: 0.25,
        pitch: -0.5,
    };
    assert_eq!(h.received::<Welcome>(0)[0].pose, expected);
    let world = h.server.world_mut();
    assert_eq!(
        *world.query::<&PlayerPose>().single(world).expect("player"),
        expected
    );
}

/// New worlds persist the calendar and start at 06:00 on May 1.
#[test]
fn world_json_format_5() {
    let h = Harness::connected(1);
    assert_eq!(
        h.save.metadata(),
        serde_json::json!({
            "format_version": 5,
            "game_mode": "survival",
            "seed": h.save.0.seed,
            "border": voxelith_core::WorldBorder::DEFAULT_RADIUS,
            "calendar": {"minutes_per_day": 48.0, "days_per_month": 9},
            "total_hours": 870.0
        })
    );
}

/// Reopening must restore the exact departure snapshot before the next tick.
#[test]
fn total_hours_persist_across_restart() {
    let h = Harness::playing(1);
    let time = h
        .server
        .world()
        .resource::<voxelith_server::WorldClock>()
        .time();
    assert!(
        time.total_hours > voxelith_climate::GameTime::NEW_WORLD.total_hours
    );
    let h = h.restart();
    Harness::assert_hours(
        h.received::<Welcome>(0)[0].time.total_hours,
        time.total_hours,
    );
}

/// A manually chosen date and rate must drive both admission and subsequent ticks.
#[test]
fn saved_calendar_controls_clock_and_welcome() {
    use voxelith_climate::{CalendarConfig, GameTime};
    use voxelith_server::WorldClock;

    let save = TestWorld::new();
    let calendar = CalendarConfig {
        minutes_per_day: 24.,
        days_per_month: 12,
    };
    let time = GameTime { total_hours: 42.5 };
    let metadata = serde_json::json!({
        "format_version": 5, "seed": save.0.seed, "border": save.0.border,
        "calendar": calendar, "total_hours": time.total_hours
    });
    save.write_metadata(&metadata);
    let mut h = Harness::open(save, 1);
    h.hello(0, PROTOCOL_VERSION);
    h.pump(2);
    let welcome = &h.received::<Welcome>(0)[0];
    assert_eq!(welcome.calendar, calendar);
    assert_eq!(welcome.time, time);
    assert_eq!(
        h.server.world().resource::<WorldClock>().time(),
        time.advanced(ServerPlugin::TICK.as_secs_f64(), &calendar)
    );
}

/// Opening an existing save must override both requested generation parameters.
#[test]
fn existing_world_keeps_border_and_seed() {
    let dir = TestWorld::new();
    // Open with different creation defaults to exercise the saved identity.
    let mut initial = dir.0.clone();
    initial.seed = -42;
    initial.border = 90;
    let registry = Content::load(&initial.content_root).unwrap().blocks;
    WorldSave::open_or_create(&initial, &registry).expect("create");
    let h = Harness::open(dir, 1);
    let world = h.server.world().resource::<WorldSave>();
    let config = h.server.world().resource::<voxelith_server::ServerConfig>();
    assert_eq!((world.seed(), world.border()), (-42, 90));
    assert_eq!(
        (config.seed, config.border),
        (h.save.0.seed, h.save.0.border)
    );
    assert_eq!(world.spawn(), h.generator().spawn_point());
}

/// A bad header must surface during threaded startup, before any ticks.
#[test]
fn bad_world_json_errors() {
    let dir = TestWorld::new();
    let path = dir.0.world_dir.join("world.json");
    fs::write(&path, b"garbage").expect("fixture");
    let (server, _client) = LocalTransport::pair();
    assert!(matches!(ServerHandle::spawn(dir.0.clone(), server),
        Err(ServerError::World(msg)) if msg.contains("world.json")));
    assert_eq!(fs::read(path).expect("unchanged"), b"garbage");
}

/// Check the version before decoding fields that can vary between formats.
#[test]
fn format_version_mismatch_errors() {
    let dir = TestWorld::new();
    let registry = Content::load(&dir.0.content_root).unwrap().blocks;
    for metadata in [
        serde_json::json!({"format_version":1,"generator":{"kind":"flat","version":1},"seed":0}),
        serde_json::json!({"format_version":2,"border":32,"seed":0}),
        serde_json::json!({"format_version":3,"border":32,"seed":0}),
        serde_json::json!({"format_version":4,"border":32,"seed":0}),
    ] {
        dir.write_metadata(&metadata);
        assert!(matches!(WorldSave::open_or_create(&dir.0, &registry),
            Err(ServerError::World(msg)) if msg.contains("unsupported format_version")));
    }
}

/// A corrupt first chunk must neither block its neighbours nor be regenerated.
#[test]
fn unknown_block_code_in_save_errors() {
    let mut h = Harness::connected(1);
    let pos = BlockPos(h.spawn.floor().as_ivec3()).chunk();
    let path = h.save.chunk_path(pos);
    // Version five needs empty offset and item lists after the unknown code.
    let bytes = b"\x00\x06x:gone\x00\x00";
    fs::write(&path, bytes).expect("fixture");
    let save = h.server.world().resource::<WorldSave>();
    assert!(
        matches!(save.load_chunk(pos, &h.content), Err(ServerError::World(msg)) if msg.contains("x:gone"))
    );
    h.hello(0, PROTOCOL_VERSION);
    let expected = Harness::chunks_for(h.save.0.view_radius) - 1;
    h.pump_until(|h| h.received::<ChunkData>(0).len() >= expected, 300);
    assert!(!h.received::<ChunkData>(0).iter().any(|c| c.pos == pos));
    assert!(!h.server.world().resource::<ChunkMap>().0.contains_key(&pos));
    h.clients.clear();
    h.pump(3);
    assert_eq!(fs::read(path).expect("unchanged"), bytes);
}

/// The final save runs with the player still connected and generation pending.
#[test]
fn shutdown_saves_and_returns() {
    let mut dir = TestWorld::new();
    dir.0.view_radius = 8;
    let (server, _client, path) = Harness::threaded_edit(&dir);
    assert!(!path.exists());
    server
        .shutdown(Duration::from_secs(10))
        .expect("final save");
    assert!(path.is_file());
    assert!(dir.0.world_dir.join("players/Ada.json").is_file());
    // No autosave has run yet, so only the final flush can advance the file.
    let metadata = dir.metadata();
    assert!(
        metadata["total_hours"].as_f64().unwrap()
            > voxelith_climate::GameTime::NEW_WORLD.total_hours
    );
}

/// A failed atomic replacement must reach the caller without skipping players.
#[test]
fn shutdown_reports_save_failure() {
    let dir = TestWorld::new();
    let (server, _client, path) = Harness::threaded_edit(&dir);
    fs::create_dir(path.with_added_extension("tmp")).expect("block write");
    assert!(
        matches!(server.shutdown(Duration::from_secs(10)), Err(ServerError::World(msg)) if msg.contains(&path.display().to_string()))
    );
    assert!(dir.0.world_dir.join("players/Ada.json").is_file());
}

/// Both reading and writing must stay inside the players directory.
#[test]
fn player_name_sanitized() {
    let mut h = Harness::connected(2);
    for (i, name) in ["../evil", "../!"].into_iter().enumerate() {
        h.send(
            i,
            Hello {
                protocol_version: PROTOCOL_VERSION,
                player_name: name.into(),
                view_radius: 0,
            },
        );
    }
    h.pump(4);
    assert_eq!(h.received::<Welcome>(0)[0].view_radius, 1);
    assert_eq!(h.received::<Rejected>(1).len(), 1);
    h.clients.clear();
    // Wait for the background rename before reading the sanitized path.
    h.pump_until(
        |h| h.save.0.world_dir.join("players/evil.json").is_file(),
        300,
    );
    let dir = &h.save.0.world_dir;
    assert!(!dir.join("evil.json").exists());
    let data = fs::read(dir.join("players/evil.json")).expect("safe name");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&data).expect("json"),
        serde_json::json!({"pose":{"position":h.spawn.to_array(),"yaw":0.0,"pitch":0.0}, "inventory": Inventory::default(), "game_mode":null})
    );
    assert!(
        h.server
            .world()
            .resource::<WorldSave>()
            .load_player("../evil")
            .expect("load")
            .is_some()
    );
}

/// The fixed clock must flush players and edits at the first minute boundary.
#[test]
fn autosave_after_sixty_seconds() {
    let mut h = Harness::playing(1);
    h.edit_spawn();
    let pos = Harness::target(h.spawn).chunk();
    let path = h.save.chunk_path(pos);
    let elapsed = h.server.world().resource::<Time<Fixed>>().elapsed();
    // Stop one tick before the timer fires regardless of generation latency.
    let remaining = ServerPlugin::AUTOSAVE
        .checked_sub(elapsed)
        .expect("before first autosave");
    h.pump(Harness::ticks(remaining) - 1);
    assert!(!path.exists());
    h.pump(1);
    // Check the saved instant against the snapshot tick, not the later acknowledgement.
    let time = h
        .server
        .world()
        .resource::<voxelith_server::WorldClock>()
        .time();
    // A queued snapshot stays dirty until the tick that observes success.
    assert!(h.server.world().resource::<ChunkMap>().0[&pos].dirty);
    h.pump_until(
        |h| !h.server.world().resource::<ChunkMap>().0[&pos].dirty,
        300,
    );
    assert!(path.is_file());
    assert!(h.save.0.world_dir.join("players/Player0.json").is_file());
    let metadata = h.save.metadata();
    Harness::assert_hours(
        metadata["total_hours"].as_f64().unwrap(),
        time.total_hours,
    );
}

/// Transient write failures must not lose departing players or orphan edits.
#[test]
fn autosave_retries_failed_departure() {
    let mut h = Harness::playing(1);
    h.edit_spawn();
    let position = h.spawn + DVec3::X * 0.1;
    h.move_to(position);
    let player = h.save.0.world_dir.join("players/Player0.json");
    let chunk = h.save.chunk_path(Harness::target(h.spawn).chunk());
    for path in [&player, &chunk] {
        fs::create_dir(path.with_added_extension("tmp")).expect("block writes");
    }
    h.clients.clear();
    h.pump(3);
    // Evicted data belongs to the retry queue, not the simulation.
    assert!(h.server.world().resource::<ChunkMap>().0.is_empty());
    for path in [&player, &chunk] {
        assert!(!path.exists());
        fs::remove_dir(path.with_added_extension("tmp"))
            .expect("restore writes");
    }
    h.pump(Harness::ticks(ServerPlugin::AUTOSAVE));
    h.pump_until(|_| player.is_file() && chunk.is_file(), 300);
    assert!(player.is_file());
    assert_eq!(
        h.server
            .world()
            .resource::<WorldSave>()
            .load_player("Player0")
            .expect("load")
            .expect("player")
            .pose
            .position,
        position
    );
    assert!(chunk.is_file());
    assert!(h.server.world().resource::<ChunkMap>().0.is_empty());
}

/// Returning to an evicted column must use the pending edit even with no readable file.
#[test]
fn reload_during_pending_save_keeps_edit() {
    let mut h = Harness::playing(1);
    h.edit_spawn();
    let target = Harness::target(h.spawn);
    let path = h.save.chunk_path(target.chunk());
    let blocked = path.with_added_extension("tmp");
    fs::create_dir(&blocked).expect("hold the edit in memory");
    h.round_trip();
    let reloaded = &h.server.world().resource::<ChunkMap>().0[&target.chunk()];
    assert_eq!(reloaded.get(target.local()), BlockId(1));
    assert!(reloaded.dirty);
    assert!(!path.exists());
    fs::remove_dir(blocked).expect("restore writes");
    // A newer snapshot must supersede the pending one on the next eviction.
    // Use instant mining to replace the pending snapshot in one tick.
    h.player(0).mode = GameMode::Creative;
    h.send(0, MiningTarget(Some(target)));
    h.pump(2);
    assert_eq!(
        h.received::<BlockChanged>(0).last().unwrap().block,
        BlockId::AIR
    );
    let h = h.restart();
    assert_eq!(
        h.server.world().resource::<ChunkMap>().0[&target.chunk()]
            .get(target.local()),
        BlockId::AIR
    );
}

/// A failed eviction must be retried even when no player or live chunk remains.
#[test]
fn failed_async_save_is_retried() {
    let mut h = Harness::playing(1);
    h.edit_spawn();
    let path = h.save.chunk_path(Harness::target(h.spawn).chunk());
    let blocked = path.with_added_extension("tmp");
    fs::create_dir(&blocked).expect("force rename failure");
    h.clients.clear();
    // The batch writes players after chunks, proving the blocked write ran.
    h.pump_until(
        |h| h.save.0.world_dir.join("players/Player0.json").is_file(),
        300,
    );
    assert!(!path.exists());
    assert!(h.server.world().resource::<ChunkMap>().0.is_empty());
    fs::remove_dir(blocked).expect("restore writes");
    // Advance the fixed clock directly to the next retry before waiting on disk.
    h.pump(Harness::ticks(ServerPlugin::AUTOSAVE));
    h.pump_until(|_| path.is_file(), 300);
    let saved = h
        .server
        .world()
        .resource::<WorldSave>()
        .load_chunk(Harness::target(h.spawn).chunk(), &h.content)
        .unwrap()
        .unwrap();
    assert_eq!(saved.get(Harness::target(h.spawn).local()), BlockId(1));
}

/// A caller with no wait budget still requests the final save before detaching.
#[test]
fn shutdown_timeout_still_requests_save() {
    let dir = TestWorld::new();
    let (server, _client, path) = Harness::threaded_edit(&dir);
    assert!(matches!(server.shutdown(Duration::ZERO),
        Err(ServerError::World(msg)) if msg.contains("timed out")));
    // Wait for both renames before allowing the test world to be removed.
    let start = Instant::now();
    while !dir.0.world_dir.join("players/Ada.json").is_file() {
        assert!(start.elapsed() < Duration::from_secs(10), "no final save");
        thread::sleep(Duration::from_millis(10));
    }
    assert!(path.is_file());
}

/// An edited layer overrides generation while its clean siblings regenerate.
#[test]
fn edits_survive_regeneration() {
    let mut h = Harness::playing(1);
    h.edit_spawn();
    let target = Harness::target(h.spawn);
    let column = target.chunk().0.xz();
    h.round_trip();
    let chunks = &h.server.world().resource::<ChunkMap>().0;
    for (pos, storage) in ChunkPos::column_layers(column)
        .zip(h.generator().generate_column(column))
    {
        let chunk = &chunks[&pos];
        if pos == target.chunk() {
            // Compare cells rather than palette history after stamping and editing.
            let mut expected = storage;
            expected.set(target.local(), BlockId(1));
            assert_eq!(chunk.storage.to_cells(), expected.to_cells());
        } else {
            // Compare the shared server snapshot with the generated palette.
            assert_eq!(*chunk.storage, storage);
            assert!(!chunk.dirty);
        }
    }
}

/// Load an older item order through real admission and keep surviving slots in place.
#[test]
fn player_inventory_survives_content_reorder() {
    let mut h = Harness::connected(1);
    let blocks = h.content.blocks.codes();
    let mut items = h.content.items.codes();
    items[blocks.len() - 1..].reverse();
    let previous = h.content.reordered(&blocks, &items).unwrap();
    let old_id = previous.items.id("base:stone-pickaxe").unwrap();
    let current_id = h.content.items.id("base:stone-pickaxe").unwrap();
    assert_ne!(old_id, current_id);

    let mut inventory = Inventory::builder().selected(3).build();
    let pick = ItemStack {
        item: old_id,
        count: 1,
        durability: Some(23),
    };
    inventory.hotbar[3] = Some(pick);
    inventory.cursor = Some(pick);
    let player = PlayerSave {
        pose: PlayerPose {
            position: h.spawn,
            yaw: 0.,
            pitch: 0.,
        },
        game_mode: None,
        inventory: (&inventory, &previous).into(),
    };
    let mut json = serde_json::to_value(player).unwrap();
    assert_eq!(json["inventory"]["hotbar"][3]["item"], "base:stone-pickaxe");
    // A removed cursor item must not displace or invalidate the held tool.
    json["inventory"]["cursor"]["item"] = "old:removed".into();
    fs::write(
        h.save.0.world_dir.join("players/Player0.json"),
        json.to_string(),
    )
    .unwrap();
    h.hello(0, PROTOCOL_VERSION);
    h.pump(3);
    inventory.hotbar[3] = Some(ItemStack {
        item: current_id,
        ..pick
    });
    inventory.cursor = None;
    assert_eq!(h.received::<InventorySnapshot>(0)[0].inventory, inventory);
}

/// Preserve every storage area and distinguish inheritance from explicit overrides.
#[test]
fn inventory_persists_in_player_save() {
    let mut h = Harness::playing(1);
    let mut inventory = Inventory::builder().selected(2).build();
    let stack = Some(ItemStack {
        item: h.content.items.id("base:stone-pickaxe").unwrap(),
        count: 1,
        durability: Some(27),
    });
    inventory.hotbar[2] = stack;
    inventory.backpack[29] = stack;
    inventory.craft[8] = stack;
    inventory.cursor = stack;
    h.player(0).inventory = inventory.clone();
    let h = h.restart();
    let saved = h
        .server
        .world()
        .resource::<WorldSave>()
        .load_player("Player0")
        .unwrap()
        .unwrap();
    assert_eq!(saved.inventory, (&inventory, &h.content).into());
    assert_eq!(saved.game_mode, None);
    assert_eq!(h.received::<InventorySnapshot>(0)[0].inventory, inventory);

    // An explicit survival override must survive a creative world default.
    drop(h.server);
    let mut meta = h.save.metadata();
    meta["game_mode"] = "creative".into();
    h.save.write_metadata(&meta);
    let path = h.save.0.world_dir.join("players/Player0.json");
    let player = PlayerSave {
        game_mode: Some(GameMode::Survival),
        ..saved
    };
    fs::write(&path, serde_json::to_vec(&player).unwrap()).unwrap();
    let mut h = Harness::open(h.save, 2);
    h.hello(0, PROTOCOL_VERSION);
    h.hello(1, PROTOCOL_VERSION);
    h.pump(3);
    assert_eq!(h.received::<Welcome>(0)[0].game_mode, GameMode::Survival);
    assert_eq!(h.received::<Welcome>(1)[0].game_mode, GameMode::Creative);
    assert_eq!(
        h.received::<InventorySnapshot>(1)[0].mode,
        GameMode::Creative
    );

    // Wait for the departure batch and check both explicit and inherited modes.
    fs::remove_file(&path).unwrap();
    h.clients.clear();
    let inherited = h.save.0.world_dir.join("players/Player1.json");
    h.pump_until(|_| path.exists() && inherited.exists(), 300);
    let disk = h.server.world().resource::<WorldSave>();
    assert_eq!(disk.load_player("Player0").unwrap().unwrap(), player);
    assert_eq!(
        disk.load_player("Player1").unwrap().unwrap().game_mode,
        None
    );
    assert_eq!(h.save.metadata()["game_mode"], "creative");
}
