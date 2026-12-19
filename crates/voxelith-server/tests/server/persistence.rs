use std::{
    fs, thread,
    time::{Duration, Instant},
};

use bevy::prelude::*;
use voxelith_core::{BlockId, BlockPos, ChunkPos};
use voxelith_protocol::*;
use voxelith_server::{ChunkMap, ServerError, ServerHandle, WorldSave};

use super::harness::{Harness, Inbox, TestWorld};

impl Harness {
    const TARGET: BlockPos = BlockPos(IVec3::new(2, 64, 0));

    /// Wait for an acknowledged edit before triggering a save boundary.
    fn edit_spawn(&mut self) {
        self.send(
            0,
            EditBlock {
                pos: Self::TARGET,
                action: EditAction::Place(BlockId(1)),
            },
        );
        self.pump(2);
        assert_eq!(
            self.received::<BlockChanged>(0),
            [BlockChanged {
                pos: Self::TARGET,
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
        let chunk = self.save.0.world_dir.join("chunks/0_2_0.bin");
        self.pump_until(
            |_| player.is_file() && (!edited || chunk.is_file()),
            300,
        );
        drop(self.server);
        let mut h = Self::open(self.save, 1);
        h.hello(0, PROTOCOL_VERSION);
        h.pump_until(|h| h.received::<ChunkData>(0).len() == 108, 300);
        h
    }

    /// Drive a real client while the server ticks independently of this test.
    fn threaded_edit(save: &TestWorld) -> (ServerHandle, App) {
        let (server, client) = LocalTransport::pair();
        let handle =
            ServerHandle::spawn(save.0.clone(), server).expect("spawn");
        let mut client = Self::client(client);
        let start = Instant::now();
        let mut sent = false;
        loop {
            client.update();
            if !client
                .world()
                .resource::<Inbox<BlockChanged>>()
                .0
                .is_empty()
            {
                return (handle, client);
            }
            assert!(start.elapsed() < Duration::from_secs(10), "no edit reply");
            if client
                .world()
                .resource::<Inbox<ChunkData>>()
                .0
                .iter()
                .any(|c| c.pos == Self::TARGET.chunk())
            {
                if !sent {
                    client.world_mut().write_message(EditBlock {
                        pos: Self::TARGET,
                        action: EditAction::Place(BlockId(1)),
                    });
                    sent = true;
                }
            } else if client.world().resource::<Inbox<Welcome>>().0.is_empty() {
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
    let pos = Harness::TARGET;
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
    assert_eq!(files, ["0_2_0.bin"]);
}

/// Disconnect must persist the whole pose and update the next welcome.
#[test]
fn player_position_restored() {
    let mut h = Harness::playing(1);
    let position = Harness::SPAWN + Vec3::X;
    h.move_to(position);
    let mut h = h.restart();
    assert_eq!(h.received::<Welcome>(0)[0].spawn, position);
    let world = h.server.world_mut();
    assert_eq!(
        *world.query::<&PlayerPose>().single(world).expect("player"),
        PlayerPose {
            position,
            yaw: 0.25,
            pitch: -0.5
        }
    );
}

/// A new seed applies only at creation, even for negative values.
#[test]
fn existing_world_keeps_seed() {
    let dir = TestWorld::new();
    WorldSave::open_or_create(&dir.0.world_dir, -42).expect("create");
    let world = WorldSave::open_or_create(&dir.0.world_dir, 7).expect("reopen");
    assert_eq!(world.seed(), -42);
    let bytes = fs::read(dir.0.world_dir.join("world.json")).expect("metadata");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&bytes).expect("json"),
        serde_json::json!({"format_version":1,"generator":{"kind":"flat","version":1},"seed":-42})
    );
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

/// Foreign generator or format versions must never be silently upgraded.
#[test]
fn generator_version_mismatch_errors() {
    let dir = TestWorld::new();
    for (format, kind, version) in
        [(1, "flat", 2), (2, "flat", 1), (1, "other", 1)]
    {
        let metadata = serde_json::json!({"format_version":format,"generator":{"kind":kind,"version":version},"seed":0});
        fs::write(dir.0.world_dir.join("world.json"), metadata.to_string())
            .expect("fixture");
        assert!(matches!(WorldSave::open_or_create(&dir.0.world_dir, 0),
            Err(ServerError::World(msg)) if msg.contains("world.json")));
    }
}

/// A corrupt first chunk must neither block its neighbours nor be regenerated.
#[test]
fn unknown_block_code_in_save_errors() {
    let mut h = Harness::connected(1);
    let pos = ChunkPos(IVec3::new(0, 2, 0));
    let path = h.save.0.world_dir.join("chunks/0_2_0.bin");
    // Postcard: one six-byte code, then Uniform with palette index zero.
    let bytes = b"\x01\x06x:gone\x00\x00";
    fs::write(&path, bytes).expect("fixture");
    let save = h.server.world().resource::<WorldSave>();
    assert!(
        matches!(save.load_chunk(pos, &h.registry), Err(ServerError::World(msg)) if msg.contains("x:gone"))
    );
    h.hello(0, PROTOCOL_VERSION);
    h.pump_until(|h| h.received::<ChunkData>(0).len() >= 107, 300);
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
    let (server, _client) = Harness::threaded_edit(&dir);
    let path = dir.0.world_dir.join("chunks/0_2_0.bin");
    assert!(!path.exists());
    server
        .shutdown(Duration::from_secs(10))
        .expect("final save");
    assert!(path.is_file());
    assert!(dir.0.world_dir.join("players/Ada.json").is_file());
}

/// A failed atomic replacement must reach the caller without skipping players.
#[test]
fn shutdown_reports_save_failure() {
    let dir = TestWorld::new();
    let (server, _client) = Harness::threaded_edit(&dir);
    fs::create_dir(dir.0.world_dir.join("chunks/0_2_0.bin.tmp"))
        .expect("block write");
    assert!(
        matches!(server.shutdown(Duration::from_secs(10)), Err(ServerError::World(msg)) if msg.contains("0_2_0.bin"))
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
        serde_json::json!({"position":[0.5,64.0,0.5],"yaw":0.0,"pitch":0.0})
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
    let path = h.save.0.world_dir.join("chunks/0_2_0.bin");
    let elapsed = h.server.world().resource::<Time<Fixed>>().elapsed();
    h.pump(1199 - (elapsed.as_millis() / 50) as usize);
    assert!(!path.exists());
    h.pump(1);
    // A queued snapshot stays dirty until the tick that observes success.
    assert!(
        h.server.world().resource::<ChunkMap>().0[&Harness::TARGET.chunk()]
            .dirty
    );
    h.pump_until(
        |h| {
            !h.server.world().resource::<ChunkMap>().0[&Harness::TARGET.chunk()]
                .dirty
        },
        300,
    );
    assert!(path.is_file());
    assert!(h.save.0.world_dir.join("players/Player0.json").is_file());
    assert!(
        !h.server.world().resource::<ChunkMap>().0[&Harness::TARGET.chunk()]
            .dirty
    );
}

/// Transient write failures must not lose departing players or orphan edits.
#[test]
fn autosave_retries_failed_departure() {
    let mut h = Harness::playing(1);
    h.edit_spawn();
    let position = Harness::SPAWN + Vec3::X;
    h.move_to(position);
    let player = h.save.0.world_dir.join("players/Player0.json");
    let chunk = h.save.0.world_dir.join("chunks/0_2_0.bin");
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
    h.pump(1200);
    h.pump_until(|_| player.is_file() && chunk.is_file(), 300);
    assert!(player.is_file());
    assert_eq!(
        h.server
            .world()
            .resource::<WorldSave>()
            .load_player("Player0")
            .expect("load")
            .expect("pose")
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
    let target = Harness::TARGET;
    let path = h.save.0.world_dir.join("chunks/0_2_0.bin");
    let blocked = path.with_added_extension("tmp");
    fs::create_dir(&blocked).expect("hold the edit in memory");
    // Cross the retention ring along Z to avoid colliding with the edited block.
    for step in 1..=48 {
        h.move_to(Harness::SPAWN + Vec3::Z * (2 * step) as f32);
    }
    assert!(
        !h.server
            .world()
            .resource::<ChunkMap>()
            .0
            .contains_key(&target.chunk())
    );
    for step in (0..48).rev() {
        h.move_to(Harness::SPAWN + Vec3::Z * (2 * step) as f32);
    }
    h.pump_until(
        |h| {
            h.received::<ChunkData>(0)
                .iter()
                .filter(|c| c.pos == target.chunk())
                .count()
                == 2
        },
        300,
    );
    let reloaded = &h.server.world().resource::<ChunkMap>().0[&target.chunk()];
    assert_eq!(reloaded.get(target.local()), BlockId(1));
    assert!(reloaded.dirty);
    assert!(!path.exists());
    fs::remove_dir(blocked).expect("restore writes");
    // A newer snapshot must supersede the pending one on the next eviction.
    h.send(
        0,
        EditBlock {
            pos: target,
            action: EditAction::Break,
        },
    );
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
    let path = h.save.0.world_dir.join("chunks/0_2_0.bin");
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
    h.pump_until(|_| path.is_file(), 1500);
    let saved = h
        .server
        .world()
        .resource::<WorldSave>()
        .load_chunk(Harness::TARGET.chunk(), &h.registry)
        .unwrap()
        .unwrap();
    assert_eq!(saved.get(Harness::TARGET.local()), BlockId(1));
}

/// A caller with no wait budget still requests the final save before detaching.
#[test]
fn shutdown_timeout_still_requests_save() {
    let dir = TestWorld::new();
    let (server, _client) = Harness::threaded_edit(&dir);
    assert!(matches!(server.shutdown(Duration::ZERO),
        Err(ServerError::World(msg)) if msg.contains("timed out")));
    // Wait for both renames before allowing the test world to be removed.
    let start = Instant::now();
    while !dir.0.world_dir.join("players/Ada.json").is_file() {
        assert!(start.elapsed() < Duration::from_secs(10), "no final save");
        thread::sleep(Duration::from_millis(10));
    }
    assert!(dir.0.world_dir.join("chunks/0_2_0.bin").is_file());
}
