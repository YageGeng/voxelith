use std::{
    collections::BTreeMap,
    fs, thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use bevy::{math::DVec3, prelude::*};
use serde::Deserialize;
use voxelith_climate::{CalendarConfig, StartSeason};
use voxelith_core::{
    Abundance, BlockId, BlockPos, CHUNK_SIZE, Chunk, ChunkPos, ColumnPos,
    Content, GameMode,
    HeldSlot::{self, Hotbar},
    Inventory, ItemStack, Vitals,
};
use voxelith_protocol::*;
use voxelith_server::{
    Catalog, ChunkMap, DeathPenalty, PlayerSave, ServerConfig, ServerError,
    ServerHandle, ServerPlugin, WorldClock, WorldRules, WorldSave,
};

use super::harness::{Damaged, Harness, TestWorld};

impl Harness {
    /// Wait for an acknowledged edit before triggering a save boundary.
    fn edit_spawn(&mut self) {
        let pos = Self::target(self.spawn);
        // The target can contain leaves even when the body is clear.
        self.stamp(pos, BlockId::AIR);
        let slot = self.equip(0, self.id("base:andesite"));
        self.place(0, pos, slot);
        self.pump(2);
        assert_eq!(
            self.received::<BlockChanged>(0),
            [BlockChanged {
                pos,
                cell: self.id("base:andesite").into()
            }]
        );
    }
}

/// A restart brings back the edited layer from the only file, and generates the others.
#[test]
fn restart_restores_only_the_edit() {
    let mut h = Harness::playing(1);
    h.edit_spawn();
    let h = h.restart();
    let pos = Harness::target(h.spawn);
    let data = h
        .received::<ChunkData>(0)
        .iter()
        .find(|c| c.pos == pos.chunk())
        .expect("spawn");
    assert_eq!(data.cells.get(pos.local()), h.id("base:andesite"));
    assert!(!h.layer(pos).dirty);
    let files: Vec<_> = fs::read_dir(h.save.0.world_dir.join("chunks"))
        .expect("chunks")
        .map(|entry| entry.expect("file").path())
        .collect();
    assert_eq!(files, [h.save.chunk_path(pos.chunk())]);
}

/// Everything that a camp of this age consists of is still there after the world was closed.
#[test]
fn a_whole_camp_survives_a_restart() {
    let (mut h, bed) = Harness::bed_on_seam();
    let door = h.door_on_seam();
    let home = h.spawn;
    h.face(0, home, 0.);
    let feet = home.floor().as_ivec3();
    let near = |x, z| BlockPos(feet + IVec3::new(x, 0, z));

    let (basket, sign, soil, scaffold) =
        (near(3, 3), near(-3, 0), near(-3, 3), near(3, -3));
    h.pack_basket(0);
    h.place(0, basket, HeldSlot::Basket);
    h.pump(2);
    // A second one, with other contents, goes along on the back.
    h.pack_basket(0);
    h.player(0).inventory.bag[5] = Some(h.stack("base:stone", 7));
    h.in_hand(0, "base:sign", 1);
    h.place(0, sign, Hotbar(0));
    h.pump(2);
    h.write_on(0, sign, "营地 →\n别挖！");
    h.stamp(soil, h.id("base:soil-medium"));
    h.in_hand(0, "base:stone-hoe", 1);
    h.interact(0, soil, Hotbar(0));
    h.pump(2);
    h.in_hand(0, "base:scaffold", 4);
    for _ in 0..4 {
        h.place(0, scaffold, Hotbar(0));
    }
    h.pump(2);
    // Throw the spear into the ground, too far away to pick it up at once.
    h.in_hand(0, "base:stone-spear", 1);
    h.move_to(home);
    let (slot, target) = (Hotbar(0), None);
    h.send(
        0,
        HoldUse::Start(Hold {
            slot,
            target,
            press: 1,
        }),
    );
    h.pump(40);
    h.in_hand(0, "base:planks", 9);

    let mut cells: Vec<_> = bed.into_iter().chain(door).collect();
    cells.extend([basket, sign, soil]);
    cells.extend((0..5).map(|y| BlockPos(scaffold.0 + IVec3::Y * y)));
    let camp = |h: &mut Harness| {
        let looks: Vec<_> = cells.iter().map(|&at| h.cell(at)).collect();
        let layer = h.layer(basket).chests.get(&basket.local()).copied();
        let text = h.layer(sign).sign(sign.local()).cloned();
        let lying = h.ground_items().into_iter();
        let lying: Vec<_> = lying.map(|(at, stack, _)| (at, stack)).collect();
        (looks, layer, text, lying, h.player(0).inventory.clone())
    };
    let before = camp(&mut h);
    // Nothing of it is missing from the start.
    let codes: Vec<_> = cells.iter().map(|&at| h.code(at)).collect();
    assert_eq!(
        codes,
        [
            "hay-bed",
            "hay-bed-head",
            "door",
            "door-upper",
            "basket",
            "sign",
            "farmland-medium",
            "scaffold",
            "scaffold",
            "scaffold",
            "scaffold",
            "air",
        ]
    );
    let slots = before.1.expect("contents of the basket").0;
    assert_eq!(slots.iter().flatten().count(), 2);
    assert_eq!(before.4.bag.iter().flatten().count(), 3);
    assert_eq!(before.2.as_ref().unwrap().as_str(), "营地 →\n别挖！");
    let [(_, spear)] = before.3[..] else {
        panic!("one spear on the ground, not {:?}", before.3);
    };
    assert_eq!(
        (spear.item, spear.durability),
        (h.item("base:stone-spear"), Some(79))
    );

    let mut h = h.restart();
    assert_eq!(camp(&mut h), before);
    assert_eq!(h.drops().len(), 0);
    let top = bed[0].0.as_dvec3() + DVec3::new(0.5, 5. / 16., 0.5);
    assert_eq!(h.die(), top);
}

/// Disconnect must persist the place and both angles, and update the next welcome. Whoever
/// lies flat still does so, because there may be no room to stand.
#[test]
fn welcome_carries_saved_orientation() {
    let mut h = Harness::playing(1);
    // This offset would disappear if the wire or save rounded to f32.
    let position = h.spawn + DVec3::X * 0.000_000_01;
    h.move_to(position);
    h.pose(0).posture = voxelith_protocol::Posture::Swimming;
    let mut h = h.restart();
    // The handshake must match the replicated pose, including both angles.
    let expected = PlayerPose::builder()
        .position(position)
        .yaw(0.25)
        .pitch(-0.5)
        .posture(voxelith_protocol::Posture::Swimming)
        .build();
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
            "format_version": 42,
            "stalls": [],
            "last_played": h.save.metadata()["last_played"].as_u64().unwrap(),
            "total_hours": 1518.0,
            "rules": {
                "name": h.save.0.world_dir.file_name().unwrap().to_string_lossy(),
                "game_mode": "survival",
                "death_penalty": "drop",
                "pvp": true,
                "seed": 0,
                "border": voxelith_core::WorldBorder::DEFAULT_RADIUS,
                "calendar": {"minutes_per_day": 48.0, "days_per_month": 9},
                "start_season": "late-summer",
                "map": "full",
                "panning": "standard",
                "ore": "standard",
                "nodes": true,
                "wear": true
            }
        })
    );
}

/// An off-hand stack must survive the departure journal, JSON and first snapshot.
#[test]
fn player_save_round_trips_offhand() {
    let mut h = Harness::playing(1);
    let mut drill = h.stack("base:bow-drill", 1);
    drill.durability = Some(4);
    h.player(0).inventory.offhand = Some(drill);
    let h = h.restart();
    assert_eq!(h.save.metadata()["format_version"], Chunk::SAVE_FORMAT);
    let json: serde_json::Value = serde_json::from_slice(
        &fs::read(h.save.player_path("Player0")).unwrap(),
    )
    .unwrap();
    assert_eq!(json["inventory"]["offhand"]["item"], "base:bow-drill");
    assert_eq!(json["inventory"]["offhand"]["durability"], 4);
    assert_eq!(
        h.received::<InventorySnapshot>(0)[0].inventory.offhand,
        Some(drill)
    );
}

/// Worlds of the format before and of a later one stay as they are to the last byte, even
/// after a crash of their own version, and the list says what is wrong with them.
#[test]
fn incompatible_world_files_remain_untouched() {
    let h = Harness::playing(1).restart();
    let save = h.save;
    drop(h.server);
    save.wait_for_writer();
    // A complete header alone cannot guarantee that all chunk tables are present.
    fs::write(save.chunk_path(ChunkPos(IVec3::ZERO)), b"old chunk").unwrap();
    assert_eq!(Chunk::SAVE_FORMAT, 42);
    let dir = &save.0.world_dir;
    let files = || -> BTreeMap<_, _> {
        let dirs = [dir.clone(), dir.join("chunks"), dir.join("players")];
        dirs.iter()
            .flat_map(|dir| fs::read_dir(dir).unwrap())
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.is_file())
            .map(|path| (path.clone(), fs::read(path).unwrap()))
            .collect()
    };
    let mut meta = save.metadata();
    for version in [Chunk::SAVE_FORMAT - 1, Chunk::SAVE_FORMAT + 1] {
        meta["format_version"] = version.into();
        save.write_metadata(&meta);
        for crashed in [false, true] {
            if crashed {
                let header = serde_json::to_vec(&meta).unwrap();
                let batch = [
                    ("chunks/0_0_0.bin", b"newer chunk".to_vec()),
                    ("world.json", header),
                ];
                fs::write(save.journal(), TestWorld::batch(&batch)).unwrap();
            }
            let before = files();
            assert!(before.len() >= 4, "{:?}", before.keys());
            let reason = format!("unsupported format_version {version}");
            assert!(matches!(save.files(),
                Err(ServerError::World(msg)) if msg.ends_with(&reason)));
            let list = Catalog::new(dir.parent().unwrap().to_owned()).list();
            let entry = list.into_iter().find(|entry| entry.dir == *dir);
            let shown = entry.expect("still in the list").summary.unwrap_err();
            assert!(shown.ends_with(&reason), "{shown}");
            assert!(files() == before, "{version}, crashed: {crashed}");
        }
        fs::remove_file(save.journal()).unwrap();
    }
}

/// Reopening must restore the exact departure snapshot before the next tick.
#[test]
fn total_hours_persist_across_restart() {
    let h = Harness::playing(1);
    let clock = h.server.world().resource::<WorldClock>();
    let time = clock.time();
    // The harness lets one more tick pass before everybody leaves.
    let tick = ServerPlugin::TICK.as_secs_f64()
        * clock.calendar().game_hours_per_real_second();
    assert!(
        time.total_hours
            > CalendarConfig::default()
                .new_world_in(Default::default())
                .total_hours
    );
    let h = h.restart();
    Harness::assert_hours(
        h.received::<Welcome>(0)[0].time.total_hours,
        time.total_hours + tick,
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
            "game_mode": "survival", "death_penalty": "drop", "pvp": true,
            "calendar": calendar,
            "start_season": "spring", "map": "full", "panning": "standard",
            "ore": "rich", "nodes": false, "wear": false
        }
    });
    save.write_metadata(&metadata);
    let mut h = Harness::open(save, 1);
    h.hello(0, PROTOCOL_VERSION);
    h.pump(2);
    let welcome = &h.received::<Welcome>(0)[0];
    assert_eq!(welcome.calendar, calendar);
    assert_eq!(welcome.time, time);
    assert_eq!((welcome.ore, welcome.nodes), (Abundance::Rich, false));
    assert_eq!(
        h.server.world().resource::<WorldClock>().time(),
        time.advanced(ServerPlugin::TICK.as_secs_f64(), &calendar)
    );
}

/// Opening without a creation request must restore both generation parameters.
#[test]
fn existing_world_keeps_border_and_seed() {
    let mut dir = TestWorld::new();
    dir.0.creation = Some(
        WorldRules::builder()
            .name("original".into())
            .border(90)
            .seed(-42)
            .build(),
    );
    dir.files().expect("create");
    // Open without creation defaults to exercise the saved identity.
    dir.0.creation = None;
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

/// Both seasons survive a restart with their date and their spawn, and nothing changes them.
#[test]
fn worlds_keep_the_season_they_began_in() {
    use StartSeason::{LateSummer, Spring};
    let mut spawns = Vec::new();
    for (start, other, name, month) in [
        (LateSummer, Spring, "late-summer", 8),
        (Spring, LateSummer, "spring", 5),
    ] {
        let mut save = TestWorld::new();
        // This seed has too little to eat in May where a world of August begins.
        save.0.creation.as_mut().unwrap().seed = 84;
        // The request for the other season comes too late for the second visit.
        let mut visits = Vec::new();
        for asked in [start, other] {
            save.0.creation.as_mut().unwrap().start_season = asked;
            let h = Harness::open(save, 1);
            assert_eq!(h.save.metadata()["rules"]["start_season"], name);
            let world = h.server.world();
            assert_eq!(world.resource::<WorldRules>().start_season, start);
            let time = world.resource::<WorldClock>().time();
            let date = time.date(&CalendarConfig::default());
            assert_eq!((date.month, date.day, date.hour), (month, 1, 6));
            assert_eq!(h.spawn, h.generator().spawn_point());
            visits.push(h.spawn);
            drop(h.server);
            save = h.save;
            save.wait_for_writer();
        }
        assert_eq!(visits[0], visits[1]);
        spawns.push(visits[0]);
    }
    // The search looks for what is ripe on the first day of this world.
    assert_ne!(spawns[0], spawns[1]);
}

/// A world with much ore has more of it in its rock, also after a restart.
#[test]
fn worlds_keep_their_ore() {
    let mut save = TestWorld::new();
    save.0.creation.as_mut().unwrap().ore = Abundance::Rich;
    save.0.view_radius = 4;
    let usual = Harness::open(TestWorld::new(), 1);
    let mut h = Harness::enter(save, 1);
    for _ in 0..2 {
        assert_eq!(h.save.metadata()["rules"]["ore"], "rich");
        let mut other = 0;
        // Snow and ripe berries change the ground, but nothing reaches the rock down there.
        let deep = h.received::<ChunkData>(0).iter();
        for chunk in deep.filter(|chunk| chunk.pos.0.y == 2) {
            let column = ColumnPos::new(chunk.pos.0.x, chunk.pos.0.z);
            let [rich, usual] = [&h, &usual]
                .map(|h| h.generator().generate_column(column)[2].clone());
            assert!(chunk.cells == rich);
            other += usize::from(rich != usual);
        }
        assert!(other > 0);
        h = h.restart();
    }
}

/// A world stays without combat between players when it is opened again.
#[test]
fn peace_lasts() {
    let mut save = TestWorld::new();
    save.0.creation.as_mut().unwrap().pvp = false;
    let mut h = Harness::enter(save, 1);
    // What is asked for on the second visit comes too late.
    h.save.0.creation.as_mut().unwrap().pvp = true;
    let h = h.restart();
    assert_eq!(h.save.metadata()["rules"]["pvp"], false);
    assert!(!h.server.world().resource::<WorldRules>().pvp);
}

/// A season that nobody knows makes a world unreadable, and so does none at all.
#[test]
fn unknown_seasons_are_rejected() {
    let save = TestWorld::new();
    save.files().unwrap();
    let mut meta = save.metadata();
    meta["rules"]["start_season"] = "winter".into();
    save.write_metadata(&meta);
    assert!(save.files().is_err());
    meta["rules"]
        .as_object_mut()
        .unwrap()
        .remove("start_season");
    save.write_metadata(&meta);
    assert!(save.files().is_err());
    assert_eq!(save.metadata(), meta);
}

/// A directory that belongs to somebody else stays as it is, even what is damaged in there.
#[test]
fn a_locked_folder_keeps_its_damaged_drops() {
    let save = TestWorld::new();
    let dir = &save.0.world_dir;
    fs::create_dir_all(dir).unwrap();
    let drops = dir.join("drops.bin");
    fs::write(&drops, b"damaged").unwrap();
    let lock = fs::File::create(dir.join("session.lock")).unwrap();
    lock.lock().unwrap();
    let (server, _client) = LocalTransport::pair();
    let error = save.0.clone().build_app(server).expect_err("a lock");
    assert!(error.to_string().contains("in use"), "{error}");
    assert_eq!(fs::read(&drops).unwrap(), b"damaged");
    assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
}

/// Damage behind a link that has taken the place of a directory is nobody's to tidy up.
#[cfg(unix)]
#[test]
fn damage_behind_a_link_stays_as_it_is() {
    let mut h = Harness::playing(1);
    // Another world lends the place for them.
    let other = TestWorld::new();
    let outside = other.0.world_dir.join("outside");
    fs::create_dir_all(&outside).unwrap();
    let far = BlockPos::from(h.spawn).column() + IVec2::new(20, 0);
    for step in -2..=2 {
        for side in -2..=2 {
            let at = far + IVec2::new(step, side);
            let file = outside.join(format!("{}_{}.bin", at.x, at.y));
            fs::write(file, b"damaged").unwrap();
        }
    }
    let wildlife = h.save.0.world_dir.join("wildlife");
    fs::rename(&wildlife, h.save.0.world_dir.join("kept")).unwrap();
    std::os::unix::fs::symlink(&outside, &wildlife).unwrap();
    h.move_player(h.spawn + DVec3::X * f64::from(CHUNK_SIZE * 20));
    let there = ChunkPos(IVec3::new(far.x, 5, far.y));
    h.pump_until(
        |h| {
            h.server
                .world()
                .resource::<ChunkMap>()
                .0
                .contains_key(&there)
        },
        400,
    );
    h.pump(5);
    let files = fs::read_dir(&outside).unwrap();
    let names: Vec<_> = files.map(|it| it.unwrap().file_name()).collect();
    assert_eq!(names.len(), 25);
    assert!(
        names
            .iter()
            .all(|it| !it.to_string_lossy().contains("damaged"))
    );
}

/// A world selected from the catalog must never be regenerated after losing its header.
#[test]
fn missing_world_header_is_open_only() {
    let mut save = TestWorld::new();
    save.files().unwrap();
    let dir = &save.0.world_dir;
    fs::remove_file(dir.join("world.json")).unwrap();
    for empty in ["maps", "players", "wildlife"] {
        fs::remove_dir(dir.join(empty)).unwrap();
    }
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
    // The start returns at once, and the end of the thread tells the reason.
    let end = ServerHandle::spawn(dir.0.clone(), server).unwrap().join();
    assert!(matches!(end,
        Err(ServerError::World(msg)) if msg.contains("world.json")));
    assert_eq!(fs::read(path).expect("unchanged"), b"garbage");
}

/// Check the version before decoding fields that can vary between formats.
#[test]
fn format_version_mismatch_errors() {
    let dir = TestWorld::new();
    for version in 1..Chunk::SAVE_FORMAT {
        dir.write_metadata(&serde_json::json!({
            "format_version": version, "border": 32, "seed": 0
        }));
        let expected = format!("unsupported format_version {version}");
        assert!(
            matches!(dir.files(),
                Err(ServerError::World(msg)) if msg.ends_with(&expected)),
            "expected {expected}"
        );
    }
}

/// A corrupt chunk must neither block its neighbours nor be regenerated.
#[test]
fn unknown_block_code_in_save_errors() {
    let mut h = Harness::connected(1);
    let spawn = BlockPos::from(h.spawn).chunk();
    let pos = ChunkPos(spawn.0 + IVec3::X);
    let path = h.save.chunk_path(pos);
    // Only the name of the block is wrong.
    let (known, gone) = (b"base:granite", b"base:missing");
    let granite = Chunk::uniform(h.id("base:granite"));
    let mut bytes = granite.to_saved_bytes(&h.content);
    let name = bytes.windows(known.len()).position(|part| part == known);
    let start = name.expect("saved name");
    bytes[start..start + known.len()].copy_from_slice(gone);
    let end = bytes.len() - 4;
    let sum = crc32fast::hash(&bytes[..end]);
    bytes[end..].copy_from_slice(&sum.to_le_bytes());
    fs::write(&path, &bytes).expect("fixture");
    let save = h.server.world().resource::<WorldSave>();
    assert!(
        matches!(save.load_chunk(pos, &h.content), Err(ServerError::World(msg)) if msg.contains("base:missing"))
    );
    h.hello(0, PROTOCOL_VERSION);
    let expected = Harness::chunks_for(h.save.0.view_radius) - 1;
    h.pump_until(|h| h.received::<ChunkData>(0).len() >= expected, 300);
    assert!(!h.received::<ChunkData>(0).iter().any(|c| c.pos == pos));
    assert!(!h.server.world().resource::<ChunkMap>().0.contains_key(&pos));
    assert_eq!(h.received::<Damaged>(0), [Damaged(pos)]);
    assert!(h.received::<Rejected>(0).is_empty());
    // A player inside the damaged chunk could never move, so say why and leave.
    h.move_player(pos.origin().0.as_dvec3());
    h.pump(4);
    let rejected = h.received::<Rejected>(0);
    assert_eq!(rejected[0].reason, "failed.damaged_chunk");
    assert_eq!(rejected.len(), 1);
    assert!(h.clients[0].world().get_resource::<LocalClient>().is_none());
    // The forced disconnect saves the player before the test directory can be removed.
    let player = h.save.player_path("Player0");
    let journal = h.save.journal();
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
    // Its guides may go along, because a pack does not need any.
    let base = save.0.content_root.join("base");
    fs::remove_dir_all(base.join("hearths")).unwrap();
    fs::remove_dir_all(base.join("handbook")).unwrap();
    Content::load(&save.0.content_root).expect("a loadable pack without fires");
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
    assert!(dir.player_path("Ada").is_file());
    // No autosave has run yet, so only the final flush can advance the file.
    let metadata = dir.metadata();
    assert!(
        metadata["total_hours"].as_f64().unwrap()
            > CalendarConfig::default()
                .new_world_in(Default::default())
                .total_hours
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
    let player = dir.player_path("Ada");
    let journal = dir.journal();
    assert!(!player.exists() && journal.is_file());
    fs::remove_dir(path.with_added_extension("tmp")).expect("restore writes");
    // Renaming first must not let the journal bring back the old name.
    Catalog::new(dir.0.world_dir.parent().unwrap().into())
        .rename(&dir.0.world_dir, "renamed")
        .unwrap();
    assert!(path.is_file() && player.is_file() && !journal.exists());
    dir.files().unwrap();
    assert_eq!(dir.metadata()["rules"]["name"], "renamed");
}

/// Reject a bad journal header before replacing any part of a valid world.
#[test]
fn incompatible_journal_is_not_replayed() {
    let dir = TestWorld::new();
    dir.files().unwrap();
    let original = dir.metadata();
    let journal = dir.journal();
    for (field, value, error) in [
        ("/format_version", 12, "unsupported format_version 12"),
        ("/rules/border", 0, "the world border leaves no room"),
        ("/total_hours", -1, "impossible world time"),
        (
            "/total_hours",
            2_000_000_000_000_i64,
            "impossible world time",
        ),
    ] {
        // Only the journal is damaged. Its first entry must stay unapplied.
        let mut meta = original.clone();
        *meta.pointer_mut(field).unwrap() = value.into();
        let files = [
            ("chunks/0_0_0.bin", b"pending chunk".to_vec()),
            ("world.json", serde_json::to_vec(&meta).unwrap()),
        ];
        let bytes = TestWorld::batch(&files);
        fs::write(&journal, &bytes).unwrap();
        let result = dir.files();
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
    dir.files().unwrap();
    let mut metadata = dir.metadata();
    metadata["total_hours"] = 1234.5.into();
    // The running session must adopt the journal's identity before it starts.
    metadata["rules"]["name"] = "recovered".into();
    let journal = dir.journal();
    let files = [
        ("chunks/0_0_0.bin", b"chunk".to_vec()),
        ("wildlife/0_0.bin", b"herds".to_vec()),
        ("world.json", serde_json::to_vec(&metadata).unwrap()),
    ];
    fs::write(&journal, TestWorld::batch(&files)).unwrap();
    let h = Harness::open(dir, 1);
    let world = h.server.world();
    assert_eq!(world.resource::<WorldRules>().name, "recovered");
    Harness::assert_hours(
        world.resource::<WorldClock>().time().total_hours,
        1234.5,
    );
    assert_eq!(h.save.metadata(), metadata);
    for (name, bytes) in &files[..2] {
        assert_eq!(fs::read(h.save.0.world_dir.join(name)).unwrap(), *bytes);
    }
    assert!(!journal.exists());
}

/// A shared world must not write outside its directory or lose a damaged journal.
#[test]
fn invalid_journal_refuses_to_open() {
    let dir = TestWorld::new();
    dir.files().unwrap();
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
        journals.push(TestWorld::batch(&files));
    }
    let journal = dir.journal();
    for bytes in journals {
        fs::write(&journal, &bytes).unwrap();
        assert!(matches!(
            dir.files(),
            Err(ServerError::World(msg)) if msg.contains("save journal")
        ));
        assert_eq!(fs::read(&journal).unwrap(), bytes);
        assert_eq!(dir.metadata(), before);
    }
}

/// A damaged entry must not replace a sound file, and the message names it.
#[test]
fn a_damaged_journal_entry_is_named() {
    let dir = TestWorld::new();
    dir.files().unwrap();
    let files = [
        ("chunks/0_0_0.bin", b"a chunk".to_vec()),
        ("chunks/0_1_0.bin", b"another".to_vec()),
    ];
    let mut bytes = TestWorld::batch(&files);
    let at = bytes.windows(7).position(|it| it == b"another").unwrap();
    bytes[at] ^= 1;
    fs::write(dir.journal(), &bytes).unwrap();
    assert!(matches!(
        dir.files(),
        Err(ServerError::World(msg)) if msg.contains("chunks/0_1_0.bin")
    ));
    assert!(!dir.0.world_dir.join("chunks/0_0_0.bin").exists());
    assert_eq!(fs::read(dir.journal()).unwrap(), bytes);
}

/// Damage in a file of a layer or of the animals gets noticed, and the message names it.
#[test]
fn damaged_files_are_named() {
    let dir = TestWorld::new();
    let save = dir.files().unwrap();
    let content = dir.content();
    let pos = ChunkPos(IVec3::new(1, 2, -3));
    let rock = content.blocks.id("base:granite").unwrap();
    dir.write_chunk(pos, &Chunk::uniform(rock), &content);
    save.load_chunk(pos, &content).unwrap().unwrap();
    let path = dir.chunk_path(pos);
    let mut bytes = fs::read(&path).unwrap();
    // Another letter in the code would only be another block that nobody knows.
    bytes[3] ^= 1;
    fs::write(&path, bytes).unwrap();
    let err = save.load_chunk(pos, &content).unwrap_err().to_string();
    assert!(
        err.contains("1_2_-3.bin") && err.contains("checksum"),
        "{err}"
    );
}

/// Something else in the place of the maps costs the maps, but neither the world nor what an
/// interrupted save still has to bring to the disk.
#[test]
fn a_file_in_the_place_of_the_maps_stops_nothing() {
    let dir = TestWorld::new();
    dir.files().unwrap();
    let maps = dir.0.world_dir.join("maps");
    fs::remove_dir(&maps).unwrap();
    fs::write(&maps, "no directory").unwrap();
    let files = [("chunks/0_0_0.bin", b"chunk".to_vec())];
    fs::write(dir.journal(), TestWorld::batch(&files)).unwrap();
    dir.files().unwrap();
    assert!(!dir.journal().exists());
    let chunk = dir.0.world_dir.join("chunks/0_0_0.bin");
    assert_eq!(fs::read(chunk).unwrap(), b"chunk");
    assert_eq!(fs::read(&maps).unwrap(), b"no directory");
}

/// Nothing that the server writes may leave the world through a link.
#[cfg(unix)]
#[test]
fn links_out_of_the_world_are_refused() {
    use std::os::unix::fs::symlink;

    let outside = TestWorld::new();
    let outside = &outside.0.world_dir;
    for name in ["chunks", "maps", "players", "wildlife"] {
        // A new world would adopt what lies there already.
        let fresh = TestWorld::new();
        symlink(outside, fresh.0.world_dir.join(name)).unwrap();
        assert!(fresh.files().is_err());
        assert!(!fresh.0.world_dir.join("world.json").exists());

        let dir = TestWorld::new();
        dir.files().unwrap();
        let world = &dir.0.world_dir;
        fs::remove_dir(world.join(name)).unwrap();
        symlink(outside, world.join(name)).unwrap();
        // The journal must survive until the link is gone.
        let files = [("chunks/0_0_0.bin", b"chunk".to_vec())];
        fs::write(dir.journal(), TestWorld::batch(&files)).unwrap();
        let before = dir.metadata();
        let catalog = Catalog::new(world.parent().unwrap().into());
        for result in [dir.files().map(drop), catalog.rename(world, "other")] {
            let err = result.unwrap_err().to_string();
            assert!(err.contains(name) && err.contains("real"), "{err}");
        }
        assert_eq!(dir.metadata(), before);
        assert!(dir.journal().is_file());
        assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
        fs::remove_file(world.join(name)).unwrap();
        dir.files().unwrap();
        assert!(!dir.journal().exists());
    }

    // The check also covers a world that is already open.
    let mut h = Harness::playing(1);
    let players = h.save.0.world_dir.join("players");
    let notes = h.save.0.world_dir.join("playlog");
    for dir in [&players, &notes] {
        let _ = fs::remove_dir_all(dir);
        symlink(outside, dir).unwrap();
    }
    h.server.world_mut().resource_mut::<ServerConfig>().pausable = true;
    h.send(0, Pause(true));
    h.pump(5);
    let journal = h.save.journal();
    drop(h.server);
    h.save.wait_for_writer();
    assert!(!journal.exists());
    assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
    for dir in [&players, &notes] {
        fs::remove_file(dir).unwrap();
    }
}

impl Harness {
    /// Greet the server under any name.
    fn call_oneself(&mut self, client: usize, name: &str) {
        self.send(
            client,
            Hello {
                protocol_version: PROTOCOL_VERSION,
                player_name: name.into(),
                view_radius: 0,
            },
        );
    }
}

/// Whoever leaves and comes back with larger letters is the same player, even while the save
/// is still on its way to the disk.
#[test]
fn the_case_of_a_name_makes_no_new_player() {
    let mut h = Harness::connected(2);
    h.call_oneself(0, "Bob");
    h.pump_until(|h| !h.received::<Welcome>(0).is_empty(), 60);
    let there = h.spawn + DVec3::Y * 40.;
    h.move_player(there);
    // The journal cannot be written, so only the memory knows the new place.
    let journal = h.save.journal();
    let blocked = journal.with_added_extension("tmp");
    let _ = fs::remove_file(&blocked);
    fs::create_dir(&blocked).unwrap();
    drop(h.clients.remove(0));
    h.pump(4);
    h.call_oneself(0, "BOB");
    h.pump_until(|h| !h.received::<Welcome>(0).is_empty(), 60);
    let place = h.received::<Welcome>(0)[0].pose.position;
    assert!(place.y > h.spawn.y + 30., "{place}");
    fs::remove_dir(&blocked).unwrap();
    h.clients.clear();
    let players = h.save.0.world_dir.join("players");
    // The journal goes when everything has its own file.
    let saved = players.join("bob.json");
    h.pump_until(|_| saved.is_file() && !journal.exists(), 300);
    assert_eq!(fs::read_dir(&players).unwrap().count(), 1);
}

/// Only a name that is a file name as it is gets in, so that no two of them share a file.
#[test]
fn player_names_are_file_names() {
    let long = "a".repeat(33);
    let names = [
        "../evil",
        "../!",
        "",
        "Bob Ross",
        "Bob.",
        "J\u{f6}rg",
        &long,
        "Bob",
    ];
    let mut h = Harness::connected(names.len() + 1);
    for (client, name) in names.into_iter().enumerate() {
        h.call_oneself(client, name);
    }
    // Some disks make no difference between the two.
    h.call_oneself(names.len(), "bOB");
    h.pump(4);
    let last = names.len() - 1;
    for client in 0..=names.len() {
        let welcome = h.received::<Welcome>(client);
        assert_eq!(welcome.len(), usize::from(client == last), "{client}");
        let refused = h.received::<Rejected>(client);
        assert_eq!(refused.len(), usize::from(client != last), "{client}");
    }
    assert_eq!(h.received::<Welcome>(last)[0].view_radius, 1);
    // Capture the live meters before departure stops the online clock.
    let world = h.server.world_mut();
    let vitals = world
        .query::<&voxelith_server::PlayerVitals>()
        .single(world)
        .unwrap()
        .vitals
        .clone();
    h.clients.clear();
    h.pump_until(|h| h.save.player_path("Bob").is_file(), 300);
    let data = fs::read(h.save.player_path("Bob")).expect("safe name");
    let saved: PlayerSave = serde_json::from_slice(&data).expect("json");
    let now = h.server.world().resource::<WorldClock>().time();
    // The life of a newcomer begins on arrival.
    let arrival = now.total_hours - 1. ..now.total_hours;
    assert!(arrival.contains(&saved.born), "{}", saved.born);
    // Compare the decoded f32 values rather than their shortened JSON decimals.
    assert_eq!(
        saved,
        PlayerSave::builder()
            .pose(
                PlayerPose::builder()
                    .position(h.spawn)
                    .yaw(0.)
                    .pitch(0.)
                    .build()
            )
            .inventory(default())
            .born(saved.born)
            .last_spoil_hour(now.whole_hours())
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
    let save = h.server.world().resource::<WorldSave>();
    assert!(save.load_player("Bob").expect("load").is_some());
    save.load_player("../Bob").unwrap_err();
}

/// A player file that leads nowhere is refused with its name and its flaw, and stays as it
/// is. Whoever flies high above the land or touches the wall is fine.
#[test]
fn damaged_players_do_not_get_in() {
    let mut world = TestWorld::new();
    world.0.creation.as_mut().unwrap().border = 100;
    let save = world.files().unwrap();
    let stack = serde_json::json!({
        "item": "base:stick", "count": 0, "durability": null, "spoil": null,
        "meal": null, "quality": "plain", "hot": null, "load": null,
        "mends": 0
    });
    let base = PlayerSave::builder()
        .pose(
            PlayerPose::builder()
                .position(DVec3::new(0.5, 300., 0.5))
                .yaw(0.)
                .pitch(0.)
                .build(),
        )
        .inventory(default())
        .born(3000.)
        .last_spoil_hour(3000)
        .build();
    let base = serde_json::to_value(base).unwrap();
    let wall = 100. - PlayerPose::HALF_WIDTH;
    let place = |x: f64, y: f64| serde_json::json!([x, y, -x]);
    let cases = [
        ("/pose/position", place(wall, 300.), None),
        ("/pose/position", place(-wall, 100_000.), None),
        ("/pose/position", place(wall + 0.01, 300.), Some("position")),
        ("/pose/position", place(31e6, 120.), Some("position")),
        ("/pose/position", place(0., 1e300), Some("position")),
        ("/vitals/frost", 1e300.into(), Some("vitals")),
        ("/vitals/health", 0.into(), Some("vitals")),
        ("/born", 1e300.into(), Some("time")),
        ("/winter", (-1.).into(), Some("time")),
        ("/last_spoil_hour", i64::MIN.into(), Some("time")),
        ("/bed", serde_json::json!([4000, 100, 0]), Some("bed")),
        ("/inventory/hotbar/3", stack, Some("inventory")),
        ("/inventory/selected", 10.into(), Some("inventory")),
    ];
    drop(save);
    let mut h = Harness::open(world, cases.len());
    for (client, (field, value, flaw)) in cases.into_iter().enumerate() {
        let mut player = base.clone();
        *player.pointer_mut(field).expect(field) = value;
        let bytes = player.to_string();
        let path = h.save.player_path(&format!("Player{client}"));
        fs::write(&path, &bytes).unwrap();
        h.hello(client, PROTOCOL_VERSION);
        h.pump(3);
        let welcome = h.received::<Welcome>(client).len();
        assert_eq!(welcome, usize::from(flaw.is_none()), "{field} {client}");
        if let Some(flaw) = flaw {
            let [Rejected { reason }] = h.received(client) else {
                panic!("one reason for {field}");
            };
            let file = format!("player{client}.json");
            assert!(
                reason.contains(&file) && reason.contains(flaw),
                "{reason}"
            );
            // Nobody else learns where the world lies.
            assert!(!reason.contains(std::env::temp_dir().to_str().unwrap()));
            assert_eq!(fs::read_to_string(&path).unwrap(), bytes);
        }
    }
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
    let journal = h.save.journal();
    h.pump_until(|_| path.is_file() && !journal.exists(), 300);
    assert!(h.save.player_path("Player0").is_file());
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
    let player = h.save.player_path("Player0");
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
    let reloaded = h.layer(target);
    assert_eq!(reloaded.get(target.local()), h.id("base:andesite"));
    assert!(!path.exists());
    fs::remove_dir(blocked).expect("restore writes");
    // A newer snapshot must supersede the pending one on the next eviction.
    // Use instant mining to replace the pending snapshot in one tick.
    h.player(0).mode = GameMode::Creative;
    h.send(0, MiningTarget::from(Some(target)));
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
    assert_eq!(h.block(target), BlockId::AIR);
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
    let journal = h.save.journal();
    h.pump_until(|_| journal.is_file(), 300);
    // Another batch can start only after the first one has failed.
    h.pump(Harness::ticks(ServerPlugin::AUTOSAVE));
    assert!(!h.save.player_path("Player0").exists());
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
    assert_eq!(
        saved.get(Harness::target(h.spawn).local()),
        h.id("base:andesite")
    );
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
    assert!(dir.player_path("Ada").is_file());
}

/// An edited layer overrides generation while its clean siblings regenerate.
#[test]
fn edits_survive_regeneration() {
    let mut h = Harness::playing(1);
    h.edit_spawn();
    let target = Harness::target(h.spawn);
    let column = target.column();
    h.round_trip();
    let chunks = &h.server.world().resource::<ChunkMap>().0;
    for (pos, generated) in ChunkPos::column_layers(column)
        .zip(h.generator().generate_column(column))
    {
        let chunk = &chunks[&pos];
        if pos == target.chunk() {
            // Compare cells rather than palette history after stamping and editing.
            let mut expected = generated;
            expected.set(target.local(), h.id("base:andesite").into());
            assert_eq!(
                h.as_generated(&chunk.cells),
                expected.storage.to_cells()
            );
        } else {
            let cells = h.as_generated(&chunk.cells);
            assert_eq!(cells, generated.storage.to_cells());
            assert_eq!(chunk.cells.inner, generated.inner);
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
    let current_id = h.item("base:stone-pickaxe");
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
        .pose(
            PlayerPose::builder()
                .position(h.spawn)
                .yaw(0.)
                .pitch(0.)
                .build(),
        )
        .born(0.)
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
    fs::write(h.save.player_path("Player0"), json.to_string()).unwrap();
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
            .item(h.item("base:stone-pickaxe"))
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
    assert_eq!(saved.inventory, (&inventory, &*h.content).into());
    assert_eq!(saved.game_mode, None);
    assert_eq!(h.received::<InventorySnapshot>(0)[0].inventory, inventory);

    // An explicit survival override must survive a creative world default.
    drop(h.server);
    h.save.set_metadata("/rules/game_mode", "creative");
    let path = h.save.player_path("Player0");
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
    let inherited = h.save.player_path("Player1");
    h.pump_until(|_| path.exists() && inherited.exists(), 300);
    let disk = h.server.world().resource::<WorldSave>();
    // The survival override drains satiety while the creative default does not.
    let departed = disk.load_player("Player0").unwrap().unwrap();
    assert!(departed.vitals.satiety < player.vitals.satiety);
    player.vitals = departed.vitals.clone();
    // Creative mode has not counted the tool, but survival does.
    player.deeds.items.insert("base:stone-pickaxe".into());
    assert_eq!(departed, player);
    assert_eq!(
        disk.load_player("Player1").unwrap().unwrap().game_mode,
        None
    );
    assert_eq!(h.save.metadata()["rules"]["game_mode"], "creative");
}

/// Both slider endpoints are valid, but invalid creation inputs must leave no files.
#[test]
fn creation_validates_calendar_and_border_before_writing() {
    let mut save = TestWorld::new();
    for (minutes_per_day, days_per_month, border, valid) in [
        (10., 3, 1, true),
        (48., 9, 0, false),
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
            assert!(save.files().is_err());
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
    save.files().unwrap();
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
    save.files().unwrap();
    let mut meta = save.metadata();
    meta["last_played"] = 1.into();
    // The final write must retain the loaded rules, even with different creation defaults.
    meta["rules"]["name"] = "renamed".into();
    meta["rules"]["game_mode"] = "creative".into();
    meta["rules"]["calendar"]["minutes_per_day"] = 100.0.into();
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

/// Everybody who copies the rules out of the manual gets a world that opens.
#[test]
fn the_manual_shows_valid_rules() {
    let readme = include_str!("../../../../README.md");
    let (_, rest) = readme.split_once("\"rules\": ").expect("example");
    let mut values = serde_json::Deserializer::from_str(rest);
    let rules = WorldRules::deserialize(&mut values).expect("valid rules");
    assert_eq!(rules.ore, Abundance::Standard);
}
