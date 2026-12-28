//! Count the items around a save, wherever the player has thrown them.
use std::fs;

use bevy::math::DVec3;
use voxelith_core::{BlockPos, CHUNK_SIZE, InventoryAction};
use voxelith_protocol::{DroppedItem, InventoryRequest, Pause};
use voxelith_server::{ChunkMap, ServerConfig, ServerPlugin};

use super::harness::Harness;

impl Harness {
    const STONES: u16 = 3;

    /// Save a player with a few stones in the hand, and move on to land that is not there.
    fn with_stones() -> Self {
        let mut h = Self::playing(1);
        h.server.world_mut().resource_mut::<ServerConfig>().pausable = true;
        h.in_hand(0, "base:stone", Self::STONES);
        h.pause();
        let journal = h.save.journal();
        let player = h.save.player_path("Player0");
        h.pump_until(|_| player.is_file() && !journal.exists(), 300);
        h.send(0, Pause(false));
        h.pump(3);
        h
    }

    /// Stop the clock, which saves everything first.
    fn pause(&mut self) {
        self.send(0, Pause(true));
        self.pump(2);
    }

    /// Throw all stones away in a column that nobody has loaded, stop the clock in the same
    /// tick, and tell where they are.
    fn throw_afar(&mut self) -> DVec3 {
        let far =
            self.spawn.with_y(300.) + DVec3::X * f64::from(CHUNK_SIZE * 40);
        self.move_player(far);
        self.send(
            0,
            InventoryRequest {
                seq: 1,
                action: InventoryAction::Drop { all: true },
                chest: None,
            },
        );
        self.pause();
        assert!(!self.is_there(far));
        assert_eq!(self.stones(), [0, Self::STONES]);
        far
    }

    /// Tell whether the land at some place is in memory.
    fn is_there(&self, at: DVec3) -> bool {
        let chunks = &self.server.world().resource::<ChunkMap>().0;
        chunks.contains_key(&BlockPos::from(at).chunk())
    }

    /// Count the stones that the player carries, and those on the ground.
    fn stones(&mut self) -> [u16; 2] {
        let stone = self.item("base:stone");
        let carried = self.player(0).inventory.clone();
        let carried = carried.stacks().filter(|it| it.item == stone);
        let carried = carried.map(|it| it.count).sum();
        let world = self.server.world_mut();
        let mut ground = world.query::<&DroppedItem>();
        let ground = ground.iter(world);
        let ground = ground.filter(|it| it.stack.item == stone);
        [carried, ground.map(|it| it.stack.count).sum()]
    }

    /// Lose everything in memory, as if somebody had pulled the plug.
    fn pull_the_plug(self) -> Self {
        drop(self.server);
        self.save.wait_for_writer();
        Self::enter(self.save, 1)
    }
}

/// A pause saves both ends of a throw, even if the land there takes longer to load.
#[test]
fn a_throw_into_the_unknown_survives_a_crash() {
    let mut h = Harness::with_stones();
    let drops = h.save.0.world_dir.join("drops.bin");
    let far = h.throw_afar();
    let journal = h.save.journal();
    // An earlier save may still be on its way, which knows nothing of the throw.
    let content = h.save.content();
    let empty = voxelith_core::SavedItem::to_saved_bytes(&[], &content);
    let thrown = || fs::read(&drops).is_ok_and(|bytes| bytes != empty);
    h.pump_until(|_| thrown() && !journal.exists(), 300);

    let mut h = h.pull_the_plug();
    // By now their land is there, and takes them over with the next save.
    assert!(h.is_there(far));
    h.server.world_mut().resource_mut::<ServerConfig>().pausable = true;
    h.pump(3);
    let client = h.clients[0].world_mut();
    let seen = client.query::<&DroppedItem>().iter(client).count();
    // They hang right beside the player, who picks them up if the land takes long enough.
    let [carried, ground] = h.stones();
    assert_eq!(carried + ground, Harness::STONES);
    assert_eq!(seen, usize::from(ground > 0));
    h.pause();
    h.pump_until(|_| fs::read(&drops).unwrap() == empty, 300);
    let mut h = h.pull_the_plug();
    let [carried, ground] = h.stones();
    assert_eq!(carried + ground, Harness::STONES);
}

/// Whatever part of a save fails, the next one or the next start finishes all of it.
#[test]
fn a_failed_save_loses_no_throw() {
    for (blocked, retry) in [
        // Nothing of the batch is on the disk, so the stones are still in the hand there.
        ("journal.bin.tmp", false),
        ("journal.bin.tmp", true),
        // All of it is, and only has to get to its place.
        ("drops.bin.tmp", false),
        ("drops.bin.tmp", true),
        ("players/player0.json.tmp", false),
        ("players/player0.json.tmp", true),
    ] {
        let mut h = Harness::with_stones();
        let blocked = h.save.0.world_dir.join(blocked);
        fs::create_dir(&blocked).unwrap();
        h.throw_afar();
        // The writer takes only a moment, and a later batch waits for its end.
        h.send(0, Pause(false));
        h.pump(5);
        h.pause();
        if retry {
            fs::remove_dir(&blocked).unwrap();
            h.send(0, Pause(false));
            h.pump(Harness::ticks(ServerPlugin::AUTOSAVE));
            h.pause();
            let journal = h.save.journal();
            let drops = h.save.0.world_dir.join("drops.bin");
            h.pump_until(|_| drops.is_file() && !journal.exists(), 300);
        }
        drop(h.server);
        h.save.wait_for_writer();
        let _ = fs::remove_dir(&blocked);
        let mut h = Harness::enter(h.save, 1);
        let [carried, ground] = h.stones();
        assert_eq!(carried + ground, Harness::STONES, "{blocked:?} {retry}");
    }
}

/// Drops that nobody can read do not keep the world shut, and their file stays.
#[test]
fn damaged_drops_are_put_aside() {
    let h = Harness::with_stones();
    let path = h.save.0.world_dir.join("drops.bin");
    drop(h.server);
    h.save.wait_for_writer();
    fs::write(&path, b"scratched").unwrap();
    let h = Harness::enter(h.save, 1);
    assert!(!path.exists());
    let kept = fs::read_dir(&h.save.0.world_dir).unwrap().find_map(|it| {
        let path = it.unwrap().path();
        let name = path.file_name()?.to_string_lossy().into_owned();
        name.starts_with("drops.bin.damaged-").then_some(path)
    });
    assert_eq!(fs::read(kept.expect("a copy")).unwrap(), b"scratched");
}
