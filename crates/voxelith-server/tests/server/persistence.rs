use std::{
    fs, thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use bevy::{math::DVec3, prelude::*};
use voxelith_climate::CalendarConfig;
use voxelith_core::{
    BlockId, BlockPos, Chunk, ChunkPos, Content, GameMode, HeldSlot::Hotbar,
    Inventory, ItemId, ItemStack, Vitals,
};
use voxelith_protocol::*;
use voxelith_server::{
    Catalog, ChunkMap, DeathPenalty, PlayerSave, ServerError, ServerHandle,
    ServerPlugin, WorldClock, WorldRules, WorldSave,
};

use super::harness::{Harness, Inbox, TestWorld};

impl Harness {
    /// Wait for an acknowledged edit before triggering a save boundary.
    fn edit_spawn(&mut self) {
        let pos = Self::target(self.spawn);
        // The target can contain leaves even when the body is clear.
        self.stamp(pos, BlockId::AIR);
        let slot = self.equip(0, BlockId(1));
        self.place(0, pos, slot);
        self.pump(2);
        assert_eq!(
            self.received::<BlockChanged>(0),
            [BlockChanged {
                pos,
                cell: BlockId(1).into()
            }]
        );
    }

    /// Disconnect the last player, discard memory and join the same world.
    pub(super) fn restart(mut self) -> Self {
        let edited = !self.received::<BlockChanged>(0).is_empty();
        self.clients.clear();
        // The manual harness has no ServerHandle to join the departure batch.
        let player = self.save.0.world_dir.join("players/Player0.json");
        let chunk = self.save.chunk_path(Self::target(self.spawn).chunk());
        let journal = self.save.0.world_dir.join("journal.bin");
        self.pump_until(
            |_| {
                player.is_file()
                    && (!edited || chunk.is_file())
                    && !journal.exists()
            },
            300,
        );
        drop(self.server);
        // The writer can outlive the server for a moment and still own the lock.
        self.save.wait_for_writer();
        let mut h = Self::open(self.save, 1);
        h.hello(0, PROTOCOL_VERSION);
        let expected = Self::chunks_for(h.save.0.view_radius);
        h.pump_until(|h| h.received::<ChunkData>(0).len() == expected, 300);
        h
    }

    /// Drive a real client while the server ticks independently of this test.
    pub(super) fn threaded_edit(
        save: &TestWorld,
    ) -> (ServerHandle, App, std::path::PathBuf) {
        let (server, client) = LocalTransport::pair();
        // Seed the threaded player through the same v6 file used at admission.
        let content = Content::load(&save.0.content_root).expect("base pack");
        let registry = &content.blocks;
        let (disk, time) = WorldSave::open_or_create(&save.0, registry)
            .expect("threaded world");
        let mut inventory = Inventory::default();
        // Use stack defaults so non-food fixtures carry no spoilage.
        inventory.hotbar[0] =
            Some(ItemStack::builder().item(ItemId(1)).count(1).build());
        let player = PlayerSave::builder()
            .pose(PlayerPose {
                position: disk.spawn(),
                yaw: 0.,
                pitch: 0.,
            })
            // Save the seed inventory at the actual world hour.
            .last_spoil_hour(time.whole_hours())
            .game_mode(Some(GameMode::Creative))
            .inventory((&inventory, &content).into())
            .build();
        let player_path = save.0.world_dir.join("players/Ada.json");
        fs::write(
            &player_path,
            serde_json::to_vec(&player).expect("encode player"),
        )
        .expect("seed player");
        // The server takes over the world lock.
        drop(disk);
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
                    let current = chunk.cells.get(pos.local());
                    if current == BlockId::AIR
                        || registry
                            .def(current)
                            .expect("registered block")
                            .fluid
                    {
                        client.world_mut().write_message(PlaceBlock {
                            pos,
                            slot: Hotbar(0),
                            // The threaded server reads this same stack from the seeded save.
                            expected_item: inventory.hotbar[0].map(|s| s.item),
                        });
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
    assert_eq!(data.cells.get(pos.local()), BlockId(1));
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

/// New worlds advertise the current save format and retain their calendar and rules.
#[test]
fn new_world_metadata_records_current_format() {
    let h = Harness::connected(1);
    // Only the clock and catalog timestamp live alongside the version and rules.
    assert_eq!(
        h.save.metadata(),
        serde_json::json!({
            "format_version": 15,
            "last_played": h.save.metadata()["last_played"].as_u64().unwrap(),
            "total_hours": 870.0,
            "rules": {
                "name": h.save.0.world_dir.file_name().unwrap().to_string_lossy(),
                "game_mode": "survival",
                "death_penalty": "drop",
                "seed": 0,
                "border": voxelith_core::WorldBorder::DEFAULT_RADIUS,
                "calendar": {"minutes_per_day": 48.0, "days_per_month": 9}
            }
        })
    );
}

/// An off-hand stack must survive the departure journal, JSON and first snapshot.
#[test]
fn player_save_round_trips_offhand() {
    let mut h = Harness::playing(1);
    let mut drill = ItemStack::fresh(
        h.content.items.id("base:bow-drill").unwrap(),
        1,
        &h.content,
    )
    .unwrap();
    drill.durability = Some(4);
    h.player(0).inventory.offhand = Some(drill);
    let h = h.restart();
    assert_eq!(h.save.metadata()["format_version"], Chunk::SAVE_FORMAT);
    let json: serde_json::Value = serde_json::from_slice(
        &fs::read(h.save.0.world_dir.join("players/Player0.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(json["inventory"]["offhand"]["item"], "base:bow-drill");
    assert_eq!(json["inventory"]["offhand"]["durability"], 4);
    assert_eq!(
        h.received::<InventorySnapshot>(0)[0].inventory.offhand,
        Some(drill)
    );
}

/// Reject well-formed mixed-layout and future worlds without changing their files.
#[test]
fn incompatible_world_files_remain_untouched() {
    let h = Harness::connected(1);
    let mut meta = h.save.metadata();
    drop(h.server);
    // A complete header alone cannot guarantee that all chunk tables are present.
    let chunk = h.save.chunk_path(ChunkPos(IVec3::ZERO));
    fs::write(&chunk, b"untouched chunk").unwrap();
    for version in [11, 12, Chunk::SAVE_FORMAT + 1] {
        meta["format_version"] = version.into();
        h.save.write_metadata(&meta);
        let expected = format!("unsupported format_version {version}");
        assert!(
            matches!(WorldSave::open_or_create(&h.save.0, &h.content.blocks),
                Err(ServerError::World(msg)) if msg.ends_with(&expected)),
            "expected {expected}"
        );
        assert_eq!(h.save.metadata(), meta);
        assert_eq!(fs::read(&chunk).unwrap(), b"untouched chunk");
    }
}

/// Reopening must restore the exact departure snapshot before the next tick.
#[test]
fn total_hours_persist_across_restart() {
    let h = Harness::playing(1);
    let time = h.server.world().resource::<WorldClock>().time();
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
    use voxelith_climate::GameTime;

    let save = TestWorld::new();
    let calendar = CalendarConfig {
        minutes_per_day: 24.,
        days_per_month: 12,
    };
    let time = GameTime { total_hours: 42.5 };
    // Load a custom calendar through the current world header.
    let metadata = serde_json::json!({
        "format_version": Chunk::SAVE_FORMAT, "last_played": 0,
        "total_hours": time.total_hours,
        "rules": {
            "name": "custom", "seed": 0, "border": voxelith_core::WorldBorder::DEFAULT_RADIUS,
            "game_mode": "survival", "death_penalty": "drop", "calendar": calendar
        }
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

/// Opening without a creation request must restore both generation parameters.
#[test]
fn existing_world_keeps_border_and_seed() {
    let mut dir = TestWorld::new();
    // Open without creation defaults to exercise the saved identity.
    let mut initial = dir.0.clone();
    initial.creation = Some(
        WorldRules::builder()
            .name("original".into())
            .border(90)
            .seed(-42)
            .build(),
    );
    dir.0.creation = None;
    let registry = Content::load(&initial.content_root).unwrap().blocks;
    WorldSave::open_or_create(&initial, &registry).expect("create");
    let h = Harness::open(dir, 1);
    let world = h.server.world();
    let rules = world.resource::<WorldRules>();
    let config = world.resource::<voxelith_server::ServerConfig>();
    assert_eq!((rules.seed, rules.border), (-42, 90));
    // Reopening needs no creation parameters.
    assert!(config.creation.is_none());
    assert_eq!(
        world.resource::<WorldSave>().spawn(),
        h.generator().spawn_point()
    );
}

/// A world selected from the catalog must never be regenerated after losing its header.
#[test]
fn missing_world_header_is_open_only() {
    let mut save = TestWorld::new();
    let registry = Content::load(&save.0.content_root).unwrap().blocks;
    WorldSave::open_or_create(&save.0, &registry).unwrap();
    let dir = &save.0.world_dir;
    fs::remove_file(dir.join("world.json")).unwrap();
    fs::remove_dir(dir.join("players")).unwrap();
    // A failed open must not even leave a new lock file behind.
    fs::remove_file(dir.join("session.lock")).unwrap();
    let marker = dir.join("chunks/keep.bin");
    fs::write(&marker, b"original").unwrap();
    save.0.creation = None;
    let (server, _client) = LocalTransport::pair();
    assert!(matches!(save.0.clone().build_app(server),
        Err(ServerError::World(msg)) if msg.contains("world.json")));
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    assert_eq!(fs::read(marker).unwrap(), b"original");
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
        // Pre-harvest saves cannot supply a per-cell year.
        serde_json::json!({"format_version":5,"border":32,"seed":0}),
        // Integer-hour saves have no sparse fire state.
        serde_json::json!({"format_version":6,"border":32,"seed":0}),
        // Version seven has no catalog fields and must never be migrated.
        serde_json::json!({"format_version":7,"border":32,"seed":0}),
        serde_json::json!({"format_version":8,"border":32,"seed":0}),
        serde_json::json!({"format_version":9,"border":32,"seed":0}),
        serde_json::json!({"format_version":10,"border":32,"seed":0}),
        serde_json::json!({"format_version":11,"border":32,"seed":0}),
        // Flat world headers must fail the version check before decoding rules.
        serde_json::json!({"format_version":12,"border":32,"seed":0}),
    ] {
        dir.write_metadata(&metadata);
        let version = &metadata["format_version"];
        let expected = format!("unsupported format_version {version}");
        assert!(
            matches!(WorldSave::open_or_create(&dir.0, &registry),
                Err(ServerError::World(msg)) if msg.ends_with(&expected)),
            "expected {expected}"
        );
    }
}

/// A corrupt chunk must neither block its neighbours nor be regenerated.
#[test]
fn unknown_block_code_in_save_errors() {
    let mut h = Harness::connected(1);
    let spawn = BlockPos(h.spawn.floor().as_ivec3()).chunk();
    let pos = ChunkPos(spawn.0 + IVec3::X);
    let path = h.save.chunk_path(pos);
    // Include every empty table so only the block code is invalid.
    let mut bytes = b"\x00\x06x:gone\x00\x00\x00\x00".to_vec();
    bytes.extend_from_slice(&0f64.to_le_bytes());
    bytes.extend_from_slice(&[0, 0, 0, 0]);
    fs::write(&path, &bytes).expect("fixture");
    let save = h.server.world().resource::<WorldSave>();
    assert!(
        matches!(save.load_chunk(pos, &h.content), Err(ServerError::World(msg)) if msg.contains("x:gone"))
    );
    h.hello(0, PROTOCOL_VERSION);
    let expected = Harness::chunks_for(h.save.0.view_radius) - 1;
    h.pump_until(|h| h.received::<ChunkData>(0).len() >= expected, 300);
    assert!(!h.received::<ChunkData>(0).iter().any(|c| c.pos == pos));
    assert!(!h.server.world().resource::<ChunkMap>().0.contains_key(&pos));
    assert!(h.received::<Rejected>(0).is_empty());
    // A player inside the damaged chunk could never move, so say why and leave.
    h.move_player(pos.origin().0.as_dvec3());
    h.pump(4);
    let rejected = h.received::<Rejected>(0);
    assert_eq!(rejected[0].reason, "failed.damaged_chunk");
    assert_eq!(rejected.len(), 1);
    assert!(h.clients[0].world().get_resource::<LocalClient>().is_none());
    // The forced disconnect saves the player before the test directory can be removed.
    let player = h.save.0.world_dir.join("players/Player0.json");
    let journal = h.save.0.world_dir.join("journal.bin");
    h.pump_until(|_| player.is_file() && !journal.exists(), 300);
    assert_eq!(fs::read(path).expect("unchanged"), bytes);
}

/// A second server must not touch a running world, and menus must leave it alone.
#[test]
fn running_world_is_exclusive() {
    let h = Harness::connected(1);
    let config = h.save.0.clone();
    let dir = &config.world_dir;
    let before = h.save.metadata();
    let catalog = Catalog::new(dir.parent().unwrap().into());
    let in_use = |result: Result<(), ServerError>| matches!(result, Err(ServerError::World(msg)) if msg.contains("in use"));
    let (server, _client) = LocalTransport::pair();
    assert!(in_use(config.clone().build_app(server).map(drop)));
    assert!(in_use(catalog.rename(dir, "stolen")));
    assert!(in_use(catalog.delete(dir)));
    assert_eq!(h.save.metadata(), before);
    // Dropping the server releases the world without any cleanup.
    drop(h.server);
    catalog.rename(dir, "free").unwrap();
    assert_eq!(h.save.metadata()["rules"]["name"], "free");
    let (server, _client) = LocalTransport::pair();
    drop(config.build_app(server).unwrap());
}

/// A content pack that fails late in startup must not leave a new world behind.
#[test]
fn invalid_content_creates_no_world() {
    let mut save = TestWorld::new();
    // Keep the damaged pack in a second fixture so the save directory must stay empty.
    let pack = TestWorld::with_private_content();
    save.0.content_root.clone_from(&pack.0.content_root);
    fs::remove_file(save.0.content_root.join("base/blocks/torch-out.json"))
        .unwrap();
    Content::load(&save.0.content_root)
        .expect("a loadable pack without spent torches");
    let (server, _client) = LocalTransport::pair();
    assert!(matches!(
        save.0.clone().build_app(server),
        Err(ServerError::Content(_))
    ));
    assert_eq!(fs::read_dir(&save.0.world_dir).unwrap().count(), 0);
}

/// The final save runs with the player still connected and generation pending.
#[test]
fn shutdown_saves_and_returns() {
    let mut dir = TestWorld::new();
    dir.0.view_radius = 8;
    let (server, _client, path) = Harness::threaded_edit(&dir);
    assert!(!path.exists());
    server.request_stop();
    server.join().expect("final save");
    assert!(path.is_file());
    assert!(dir.0.world_dir.join("players/Ada.json").is_file());
    // No autosave has run yet, so only the final flush can advance the file.
    let metadata = dir.metadata();
    assert!(
        metadata["total_hours"].as_f64().unwrap()
            > voxelith_climate::GameTime::NEW_WORLD.total_hours
    );
}

/// A failed replacement must reach the caller, and the next open must finish it.
#[test]
fn shutdown_reports_save_failure() {
    let dir = TestWorld::new();
    let (server, _client, path) = Harness::threaded_edit(&dir);
    fs::create_dir(path.with_added_extension("tmp")).expect("block write");
    // Only joining can report the worker's final write failure.
    server.request_stop();
    assert!(
        matches!(server.join(), Err(ServerError::World(msg)) if msg.contains(&path.display().to_string()))
    );
    // The player file comes later, so the disk still holds two instants.
    let player = dir.0.world_dir.join("players/Ada.json");
    let journal = dir.0.world_dir.join("journal.bin");
    assert!(!player.exists() && journal.is_file());
    fs::remove_dir(path.with_added_extension("tmp")).expect("restore writes");
    // Renaming first must not let the journal bring back the old name.
    Catalog::new(dir.0.world_dir.parent().unwrap().into())
        .rename(&dir.0.world_dir, "renamed")
        .unwrap();
    assert!(path.is_file() && player.is_file() && !journal.exists());
    let registry = Content::load(&dir.0.content_root).unwrap().blocks;
    WorldSave::open_or_create(&dir.0, &registry).unwrap();
    assert_eq!(dir.metadata()["rules"]["name"], "renamed");
}

/// Reject a bad journal header before replacing any part of a valid world.
#[test]
fn incompatible_journal_is_not_replayed() {
    let dir = TestWorld::new();
    let registry = Content::load(&dir.0.content_root).unwrap().blocks;
    drop(WorldSave::open_or_create(&dir.0, &registry).unwrap());
    let original = dir.metadata();
    let journal = dir.0.world_dir.join("journal.bin");
    for (field, value, error) in [
        ("/format_version", 12, "unsupported format_version 12"),
        ("/rules/border", -1, "negative world border"),
        ("/total_hours", -1, "negative world time"),
    ] {
        // Only the journal is damaged. Its first entry must stay unapplied.
        let mut meta = original.clone();
        *meta.pointer_mut(field).unwrap() = value.into();
        let files = [
            ("chunks/0_0_0.bin", b"pending chunk".to_vec()),
            ("world.json", serde_json::to_vec(&meta).unwrap()),
        ];
        let bytes = postcard::to_stdvec(files.as_slice()).unwrap();
        fs::write(&journal, &bytes).unwrap();
        let result = WorldSave::open_or_create(&dir.0, &registry);
        assert!(matches!(result, Err(ServerError::World(msg))
            if msg.ends_with(error)));
        assert!(!dir.0.world_dir.join(files[0].0).exists());
        assert_eq!(dir.metadata(), original);
        assert_eq!(fs::read(&journal).unwrap(), bytes);
    }
}

/// A crash after the commit but before any replacement must not lose the save.
#[test]
fn open_replays_a_committed_journal() {
    let dir = TestWorld::new();
    let registry = Content::load(&dir.0.content_root).unwrap().blocks;
    drop(WorldSave::open_or_create(&dir.0, &registry).unwrap());
    let mut metadata = dir.metadata();
    metadata["total_hours"] = 1234.5.into();
    // The running session must adopt the journal's identity before it starts.
    metadata["rules"]["name"] = "recovered".into();
    let journal = dir.0.world_dir.join("journal.bin");
    let files = [
        ("chunks/0_0_0.bin", b"chunk".to_vec()),
        ("world.json", serde_json::to_vec(&metadata).unwrap()),
    ];
    fs::write(&journal, postcard::to_stdvec(files.as_slice()).unwrap())
        .unwrap();
    let h = Harness::open(dir, 1);
    let world = h.server.world();
    assert_eq!(world.resource::<WorldRules>().name, "recovered");
    Harness::assert_hours(
        world.resource::<WorldClock>().time().total_hours,
        1234.5,
    );
    assert_eq!(h.save.metadata(), metadata);
    assert_eq!(
        fs::read(h.save.0.world_dir.join(files[0].0)).unwrap(),
        files[0].1
    );
    assert!(!journal.exists());
}

/// A shared world must not write outside its directory or lose a damaged journal.
#[test]
fn invalid_journal_refuses_to_open() {
    let dir = TestWorld::new();
    let registry = Content::load(&dir.0.content_root).unwrap().blocks;
    drop(WorldSave::open_or_create(&dir.0, &registry).unwrap());
    let before = dir.metadata();
    let absolute = dir.0.world_dir.join("chunks/x").display().to_string();
    let mut journals = vec![b"\xff\xff".to_vec()];
    for path in [
        "../evil",
        "chunks/../../evil",
        "players",
        "chunks/a/b",
        "session.lock",
        "",
        &absolute,
    ] {
        // The valid first entry must not be applied either.
        let files = [("world.json", b"{}".to_vec()), (path, b"evil".to_vec())];
        journals.push(postcard::to_stdvec(files.as_slice()).unwrap());
    }
    let journal = dir.0.world_dir.join("journal.bin");
    for bytes in journals {
        fs::write(&journal, &bytes).unwrap();
        assert!(matches!(
            WorldSave::open_or_create(&dir.0, &registry),
            Err(ServerError::World(msg)) if msg.contains("save journal")
        ));
        assert_eq!(fs::read(&journal).unwrap(), bytes);
        assert_eq!(dir.metadata(), before);
    }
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
    // Capture the live meters before departure stops the online clock.
    let world = h.server.world_mut();
    let vitals = world
        .query::<&voxelith_server::PlayerVitals>()
        .single(world)
        .unwrap()
        .vitals;
    h.clients.clear();
    // Wait for the background rename before reading the sanitized path.
    h.pump_until(
        |h| h.save.0.world_dir.join("players/evil.json").is_file(),
        300,
    );
    let dir = &h.save.0.world_dir;
    assert!(!dir.join("evil.json").exists());
    let data = fs::read(dir.join("players/evil.json")).expect("safe name");
    // Compare the decoded f32 values rather than their shortened JSON decimals.
    assert_eq!(
        serde_json::from_slice::<PlayerSave>(&data).expect("json"),
        PlayerSave::builder()
            .pose(PlayerPose {
                position: h.spawn,
                yaw: 0.,
                pitch: 0.
            })
            .inventory(default())
            .last_spoil_hour(h.server.world().resource::<WorldClock>().time().whole_hours())
            // Reload restores public meters and resets session-only timers.
            .vitals(
                Vitals::builder()
                    .health(vitals.health)
                    .satiety(vitals.satiety)
                    .air(vitals.air)
                    .dead(vitals.dead)
                    .build(),
            )
            .build()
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
    let time = h.server.world().resource::<WorldClock>().time();
    // The chunk is replaced before the player and metadata in the same journal.
    let journal = h.save.0.world_dir.join("journal.bin");
    h.pump_until(|_| path.is_file() && !journal.exists(), 300);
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
    assert!(!path.exists());
    fs::remove_dir(blocked).expect("restore writes");
    // A newer snapshot must supersede the pending one on the next eviction.
    // Use instant mining to replace the pending snapshot in one tick.
    h.player(0).mode = GameMode::Creative;
    h.send(0, MiningTarget(Some(target)));
    h.pump(2);
    assert_eq!(
        h.received::<BlockChanged>(0).last().unwrap().cell.block,
        BlockId::AIR
    );
    let h = h.restart();
    // Check the replacement on disk as well as the layer published on restart.
    let saved = h
        .server
        .world()
        .resource::<WorldSave>()
        .load_chunk(target.chunk(), &h.content)
        .unwrap()
        .expect("saved replacement");
    assert_eq!(saved.get(target.local()), BlockId::AIR);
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
    // The committed journal proves that the writer reached the blocked chunk.
    let journal = h.save.0.world_dir.join("journal.bin");
    h.pump_until(|_| journal.is_file(), 300);
    // Another batch can start only after the first one has failed.
    h.pump(Harness::ticks(ServerPlugin::AUTOSAVE));
    assert!(!h.save.0.world_dir.join("players/Player0.json").exists());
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

/// A menu can poll the same worker until it is safe to open the world again.
#[test]
fn request_stop_retains_worker_until_final_save() {
    let dir = TestWorld::new();
    let (server, _client, path) = Harness::threaded_edit(&dir);
    assert!(!server.is_finished());
    server.request_stop();
    let start = Instant::now();
    while !server.is_finished() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "worker did not stop"
        );
        thread::sleep(Duration::from_millis(10));
    }
    server.join().unwrap();
    assert!(path.is_file());
    assert!(dir.0.world_dir.join("players/Ada.json").is_file());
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
    for (pos, generated) in ChunkPos::column_layers(column)
        .zip(h.generator().generate_column(column))
    {
        let chunk = &chunks[&pos];
        if pos == target.chunk() {
            // Compare cells rather than palette history after stamping and editing.
            let mut expected = generated;
            expected.set(target.local(), BlockId(1).into());
            assert_eq!(
                chunk.cells.storage.to_cells(),
                expected.storage.to_cells()
            );
        } else {
            // Compare the shared server snapshot with the generated palette.
            assert_eq!(chunk.cells, generated);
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
    // The lit pit takes no item slot in the block prefix.
    let prefix = h
        .content
        .items
        .iter()
        .take_while(|(_, def)| def.block.is_some())
        .count();
    items[prefix..].reverse();
    let previous = h.content.reordered(&blocks, &items).unwrap();
    let old_id = previous.items.id("base:stone-pickaxe").unwrap();
    let current_id = h.content.items.id("base:stone-pickaxe").unwrap();
    assert_ne!(old_id, current_id);

    let mut inventory = Inventory::builder().selected(3).build();
    let pick = ItemStack::builder()
        .item(old_id)
        .count(1)
        .durability(Some(23))
        .build();
    inventory.hotbar[3] = Some(pick);
    // Reordering must also resolve the equipped off-hand by code.
    inventory.offhand = Some(pick);
    inventory.cursor = Some(pick);
    let player = PlayerSave::builder()
        .pose(PlayerPose {
            position: h.spawn,
            yaw: 0.,
            pitch: 0.,
        })
        .last_spoil_hour(
            h.server
                .world()
                .resource::<WorldClock>()
                .time()
                .whole_hours(),
        )
        .inventory((&inventory, &previous).into())
        .build();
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
    // Reordering changes only the runtime ID, preserving all stack metadata.
    let mut restored = pick;
    restored.item = current_id;
    inventory.hotbar[3] = Some(restored);
    inventory.offhand = Some(restored);
    inventory.cursor = None;
    assert_eq!(h.received::<InventorySnapshot>(0)[0].inventory, inventory);
}

/// Preserve every storage area and distinguish inheritance from explicit overrides.
#[test]
fn inventory_persists_in_player_save() {
    let mut h = Harness::playing(1);
    let mut inventory = Inventory::builder().selected(2).build();
    let stack = Some(
        ItemStack::builder()
            .item(h.content.items.id("base:stone-pickaxe").unwrap())
            .count(1)
            .durability(Some(27))
            .build(),
    );
    inventory.hotbar[2] = stack;
    inventory.backpack[29] = stack;
    inventory.craft[8] = stack;
    inventory.cursor = stack;
    // Include the additional equipped cell in both mode-override saves.
    inventory.offhand = stack;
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
    meta["rules"]["game_mode"] = "creative".into();
    h.save.write_metadata(&meta);
    let path = h.save.0.world_dir.join("players/Player0.json");
    // Reuse the complete v6 snapshot when changing only the override.
    let mut player = saved;
    player.game_mode = Some(GameMode::Survival);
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
    // The survival override drains satiety while the creative default does not.
    let departed = disk.load_player("Player0").unwrap().unwrap();
    assert!(departed.vitals.satiety < player.vitals.satiety);
    player.vitals = departed.vitals;
    assert_eq!(departed, player);
    assert_eq!(
        disk.load_player("Player1").unwrap().unwrap().game_mode,
        None
    );
    assert_eq!(h.save.metadata()["rules"]["game_mode"], "creative");
}

impl Harness {
    /// Publish a saved green bush in July of year two with all clients in reach.
    fn berry_patch(count: usize) -> (Self, BlockPos) {
        let world = TestWorld::new();
        let content = Content::load(&world.0.content_root).expect("base pack");
        let (save, _) = WorldSave::open_or_create(&world.0, &content.blocks)
            .expect("summer world");
        let mut meta = world.metadata();
        // A non-default calendar catches hard-coded nine-day months.
        *meta.pointer_mut("/rules/calendar").expect("world calendar") =
            serde_json::json!({"minutes_per_day": 1., "days_per_month": 4});
        *meta.get_mut("total_hours").expect("world time") =
            (18 * 4 * 24).into();
        world.write_metadata(&meta);
        let pos = Self::target(save.spawn());
        let mut chunk = voxelith_core::Chunk::uniform(BlockId::AIR);
        chunk.set_environment(
            pos.local(),
            content
                .blocks
                .id("base:berry-bush-blueberry")
                .expect("green bush"),
        );
        save.save_chunk(pos.chunk(), &chunk, &content)
            .expect("save green bush");
        drop(save);
        let mut h = Self::open(world, count);
        for client in 0..count {
            h.hello(client, PROTOCOL_VERSION);
        }
        h.pump_until(
            |h| {
                (0..count).all(|client| {
                    h.received::<ChunkData>(client).len() == Self::chunks_for(1)
                })
            },
            300,
        );
        let chunk = h
            .server
            .world()
            .resource::<ChunkMap>()
            .0
            .get(&pos.chunk())
            .expect("published bush layer");
        assert_eq!(
            chunk.get(pos.local()),
            h.content
                .blocks
                .id("base:berry-bush-blueberry-ripe")
                .expect("ripe bush")
        );
        assert!(!chunk.dirty);
        (h, pos)
    }
}

/// The first interaction row broadcasts one edit and pays only for a reachable ripe target.
#[test]
fn interact_harvests_ripe_bush() {
    let (mut h, pos) = Harness::berry_patch(1);
    let far = BlockPos(pos.0 + IVec3::X * 12);
    h.stamp(
        far,
        h.content
            .blocks
            .id("base:berry-bush-blueberry-ripe")
            .unwrap(),
    );
    h.interact(0, far, Hotbar(0));
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    let chunk = &h.server.world().resource::<ChunkMap>().0[&pos.chunk()];
    let block = h.content.blocks.id("base:berry-bush-blueberry").unwrap();
    assert_eq!(chunk.get(pos.local()), block);
    assert_eq!(chunk.harvested.get(&pos.local()), Some(&2));
    assert!(chunk.dirty);
    assert_eq!(
        h.received::<BlockChanged>(0),
        [BlockChanged {
            pos,
            cell: block.into()
        }]
    );
    assert_eq!(h.drops().len(), 1);
    let stack = h.drops()[0].stack;
    assert_eq!(stack.item, h.content.items.id("base:blueberry").unwrap());
    assert!((2..=4).contains(&stack.count));
    assert_eq!(stack.spoil, Some(0));
}

/// A removed bush must not leave a harvest restriction on its former cell.
#[test]
fn mining_a_picked_bush_clears_its_year() {
    let (mut h, pos) = Harness::berry_patch(1);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    let chunk = &h.server.world().resource::<ChunkMap>().0[&pos.chunk()];
    assert!(chunk.harvested.contains_key(&pos.local()));
    // Instant mining isolates the edit from automatic berry pickup changing the held item.
    h.player(0).mode = GameMode::Creative;
    h.send(0, MiningTarget(Some(pos)));
    h.pump(2);
    let chunk = &h.server.world().resource::<ChunkMap>().0[&pos.chunk()];
    assert_eq!(chunk.get(pos.local()), BlockId::AIR);
    assert!(!chunk.harvested.contains_key(&pos.local()));
}

/// Both clients flush before the next server tick, so only the first can win.
#[test]
fn two_players_harvest_same_bush_once() {
    let (mut h, pos) = Harness::berry_patch(2);
    h.interact(0, pos, Hotbar(0));
    h.interact(1, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.drops().len(), 1);
    for client in 0..2 {
        assert_eq!(h.received::<BlockChanged>(client).len(), 1);
    }
}

/// Reloading from disk during the same season must not regenerate the berries.
#[test]
fn harvested_map_persists() {
    let (mut h, pos) = Harness::berry_patch(1);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    let h = h.restart();
    let chunk = &h.server.world().resource::<ChunkMap>().0[&pos.chunk()];
    assert_eq!(chunk.harvested.get(&pos.local()), Some(&2));
    assert_eq!(
        chunk.get(pos.local()),
        h.content.blocks.id("base:berry-bush-blueberry").unwrap()
    );
    assert!(!chunk.dirty);
}

/// Hourly jobs publish a batch for a new bush while leaving a picked one green.
#[test]
fn hourly_bush_refresh_respects_harvest() {
    let (mut h, pos) = Harness::berry_patch(1);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    let other = BlockPos(pos.0 + IVec3::X);
    let green = h.content.blocks.id("base:berry-bush-blueberry").unwrap();
    let ripe = h
        .content
        .blocks
        .id("base:berry-bush-blueberry-ripe")
        .unwrap();
    h.stamp(other, green);
    h.pump_until(
        |h| {
            h.received::<BlockBatch>(0).iter().any(|batch| {
                batch.chunk == other.chunk()
                    // A ripe bush has no buried plant in its cell.
                    && batch.changes.contains(&(other.local(), ripe.into()))
            })
        },
        200,
    );
    let chunks = &h.server.world().resource::<ChunkMap>().0;
    assert_eq!(chunks[&pos.chunk()].get(pos.local()), green);
    assert_eq!(chunks[&other.chunk()].get(other.local()), ripe);
}

/// Both slider endpoints are valid, but invalid creation inputs must leave no files.
#[test]
fn creation_validates_calendar_and_border_before_writing() {
    let mut save = TestWorld::new();
    let registry = Content::load(&save.0.content_root).unwrap().blocks;
    for (minutes_per_day, days_per_month, border, valid) in [
        (10., 3, 0, true),
        (120., 30, 1, true),
        (9., 3, 1, false),
        (121., 30, 1, false),
        (f64::NAN, 9, 1, false),
        (48., 2, 1, false),
        (48., 31, 1, false),
        (48., 9, -1, false),
    ] {
        let creation = save.0.creation.as_mut().unwrap();
        creation.calendar = CalendarConfig {
            minutes_per_day,
            days_per_month,
        };
        creation.border = border;
        assert_eq!(creation.validate().is_ok(), valid);
        if !valid {
            assert!(WorldSave::open_or_create(&save.0, &registry).is_err());
            assert_eq!(fs::read_dir(&save.0.world_dir).unwrap().count(), 0);
        }
    }
}

/// Persist all menu choices and timestamp the first write in Unix seconds.
#[test]
fn create_world_writes_name_and_options() {
    let mut save = TestWorld::new();
    let calendar = CalendarConfig {
        minutes_per_day: 24.,
        days_per_month: 5,
    };
    save.0.creation = Some(
        WorldRules::builder()
            .name("测试世界".into())
            .game_mode(GameMode::Creative)
            .death_penalty(DeathPenalty::Keep)
            .calendar(calendar)
            .build(),
    );
    let now = || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
    };
    let start = now();
    let mut h = Harness::open(save, 1);
    let meta = h.save.metadata();
    // Creation and automatic saves must agree on the player format.
    assert_eq!(meta["format_version"], Chunk::SAVE_FORMAT);
    let rules = &meta["rules"];
    assert_eq!(rules["name"], "测试世界");
    assert_eq!(rules["game_mode"], "creative");
    assert_eq!(rules["death_penalty"], "keep");
    assert_eq!(rules["calendar"], serde_json::json!(calendar));
    assert!((start..=now()).contains(&meta["last_played"].as_u64().unwrap()));
    h.hello(0, PROTOCOL_VERSION);
    h.pump(2);
    assert_eq!(h.received::<Welcome>(0)[0].calendar, calendar);
    assert_eq!(h.player(0).mode, GameMode::Creative);
}

/// Reopening with a different creation request must preserve the original identity.
#[test]
fn existing_world_ignores_creation() {
    let mut save = TestWorld::new();
    let registry = Content::load(&save.0.content_root).unwrap().blocks;
    WorldSave::open_or_create(&save.0, &registry).unwrap();
    let original = save.metadata();
    save.0.creation = Some(
        WorldRules::builder()
            .name("ignored".into())
            .seed(77)
            // Even invalid creation inputs must be ignored on reopen.
            .border(-1)
            .game_mode(GameMode::Creative)
            .death_penalty(DeathPenalty::Keep)
            .calendar(CalendarConfig {
                minutes_per_day: 24.,
                days_per_month: 5,
            })
            .build(),
    );
    let mut h = Harness::open(save, 1);
    h.hello(0, PROTOCOL_VERSION);
    h.pump(2);
    assert_eq!(h.player(0).mode, GameMode::Survival);
    assert_eq!(
        h.received::<Welcome>(0)[0].calendar,
        CalendarConfig::default()
    );
    assert_eq!(h.save.metadata(), original);
}

/// Shutdown must refresh wall time even when game time has not advanced.
#[test]
fn last_played_updates_on_save() {
    let save = TestWorld::new();
    let registry = Content::load(&save.0.content_root).unwrap().blocks;
    WorldSave::open_or_create(&save.0, &registry).unwrap();
    let mut meta = save.metadata();
    meta["last_played"] = 1.into();
    // The final write must retain the loaded rules, even with different creation defaults.
    meta["rules"]["name"] = "renamed".into();
    meta["rules"]["game_mode"] = "creative".into();
    meta["rules"]["calendar"]["minutes_per_day"] = 1.0.into();
    save.write_metadata(&meta);
    let (end, _client) = LocalTransport::pair();
    let start = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let server = ServerHandle::spawn(save.0.clone(), end).unwrap();
    server.request_stop();
    server.join().unwrap();
    let updated = save.metadata();
    assert!(updated["last_played"].as_u64().unwrap() >= start);
    assert_eq!(updated["total_hours"], meta["total_hours"]);
    assert_eq!(updated["rules"], meta["rules"]);
}
