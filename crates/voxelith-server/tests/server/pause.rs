use super::harness::{Harness, Inbox, TestWorld};
use bevy::{
    math::DVec3,
    prelude::{Fixed, Time},
};
use std::{
    thread,
    time::{Duration, Instant},
};
use voxelith_core::BlockId;
use voxelith_protocol::{Correction, Pause, TimeSync};
use voxelith_server::{
    ChunkMap, ServerConfig, ServerPlugin, WorldClock, WorldSave,
};

/// The pause boundary must include the last action received on the same tick.
#[test]
fn pause_keeps_same_tick_placement() {
    let mut h = Harness::playing(1);
    h.server.world_mut().resource_mut::<ServerConfig>().pausable = true;
    let pos = Harness::target(h.spawn);
    h.stamp(pos, BlockId::AIR);
    let block = h.content.blocks.id("base:granite").unwrap();
    // Capture the hand before the pause and placement cross channels.
    let slot = h.equip(0, block);
    h.place(0, pos, slot);
    h.send(0, Pause(true));
    h.pump(2);
    assert!(h.received::<TimeSync>(0).last().unwrap().paused);
    let chunk = &h.server.world().resource::<ChunkMap>().0[&pos.chunk()];
    assert_eq!(chunk.get(pos.local()), block);
    // Confirm the pause snapshot itself includes the edit, before any shutdown flush.
    // The player file follows all chunk replacements in the pause batch.
    h.pump_until(
        |h| h.save.0.world_dir.join("players/Player0.json").is_file(),
        300,
    );
    let disk = h.server.world().resource::<WorldSave>();
    let saved = disk.load_chunk(pos.chunk(), &h.content).unwrap().unwrap();
    assert_eq!(saved.get(pos.local()), block);
}

/// Only the integrated server can stop gameplay, including the autosave timer.
#[test]
fn pause_freezes_world_and_resumes() {
    let (mut h, pit) = Harness::pit_scene(true, 3., false);
    let time = |h: &Harness| h.server.world().resource::<WorldClock>().time();
    let before = time(&h);
    h.send(0, Pause(true));
    h.pump(3);
    assert!(time(&h).total_hours > before.total_hours);
    assert!(!h.received::<TimeSync>(0).last().unwrap().paused);

    h.server.world_mut().resource_mut::<ServerConfig>().pausable = true;
    // Record a sample so the next speed check spans the whole pause.
    h.move_to(h.spawn);
    h.send(0, Pause(true));
    h.pump(2);
    let active = h.server.world().resource::<Time<Fixed>>().elapsed();
    let stopped = time(&h);
    let fuel = h.pit(pit).0;
    let sync = h.received::<TimeSync>(0).last().unwrap();
    assert!(sync.paused);
    assert_eq!(sync.time, stopped);
    let player = h.save.0.world_dir.join("players/Player0.json");
    // The journal covers the metadata replacement that follows the player file.
    let journal = h.save.0.world_dir.join("journal.bin");
    h.pump_until(|_| player.is_file() && !journal.exists(), 300);
    Harness::assert_hours(
        h.save.metadata()["total_hours"].as_f64().unwrap(),
        stopped.total_hours,
    );
    // A duplicate pause request and a full idle minute must not save again.
    std::fs::remove_file(&player).unwrap();
    h.send(0, Pause(true));
    h.pump(Harness::ticks(ServerPlugin::AUTOSAVE) + 5);
    assert_eq!(time(&h), stopped);
    assert_eq!(h.pit(pit).0.to_bits(), fuel.to_bits());
    assert!(!player.exists());

    h.send(0, Pause(false));
    h.pump(2);
    assert!(!h.received::<TimeSync>(0).last().unwrap().paused);
    assert!(time(&h).total_hours > stopped.total_hours);
    assert!(h.pit(pit).0 < fuel);
    h.move_to(h.spawn + 12. * DVec3::X);
    assert_eq!(h.received::<Correction>(0).len(), 1);
    // One resume tick and two movement ticks have elapsed since the frozen instant.
    h.pump(
        Harness::ticks(ServerPlugin::AUTOSAVE.checked_sub(active).unwrap()) - 4,
    );
    assert!(!player.exists());
    h.pump(1);
    h.pump_until(|_| player.is_file(), 300);
}

/// A shutdown must flush even if the pause snapshot is still in flight.
#[test]
fn shutdown_saves_while_paused() {
    let mut save = TestWorld::new();
    save.0.pausable = true;
    let (handle, mut client, chunk) = Harness::threaded_edit(&save);
    client.world_mut().write_message(Pause(true));
    let start = Instant::now();
    let stopped = loop {
        client.update();
        if let Some(sync) =
            client.world().resource::<Inbox<TimeSync>>().0.last()
            && sync.paused
        {
            break sync.time;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(10));
    };
    // Join the worker before checking the final pause snapshot.
    handle.request_stop();
    handle.join().unwrap();
    assert!(chunk.is_file());
    assert!(save.0.world_dir.join("players/Ada.json").is_file());
    Harness::assert_hours(
        save.metadata()["total_hours"].as_f64().unwrap(),
        stopped.total_hours,
    );
}
