use std::{path::PathBuf, sync::Arc};

use bevy::{
    platform::collections::HashMap,
    prelude::*,
    tasks::{IoTaskPool, Task, block_on, futures::check_ready},
};
use typed_builder::TypedBuilder;
use voxelith_climate::GameTime;
use voxelith_core::{BlockRegistry, Chunk, ChunkPos};
use voxelith_protocol::{PlayerName, PlayerPose};

use super::WorldSave;
use crate::{ChunkMap, ServerError, WorldClock, world::Registry};

/// Freeze offsets with the cells so reloading an outstanding edit restores both.
#[derive(Default, Clone)]
struct Snapshots {
    // Only changed instants need a metadata write. Failed writes return no acknowledgement.
    time: Option<GameTime>,
    chunks: HashMap<ChunkPos, Arc<Chunk>>,
    players: HashMap<PathBuf, PlayerPose>,
}

impl Snapshots {
    /// Check whether a save request still has work after older acknowledgements.
    fn is_empty(&self) -> bool {
        self.time.is_none() && self.chunks.is_empty() && self.players.is_empty()
    }

    /// Attempt every file and retain only successful writes as acknowledgements.
    fn write(
        &mut self,
        save: &WorldSave,
        registry: &BlockRegistry,
    ) -> Result<(), ServerError> {
        let mut result = Ok(());
        if let Some(time) = self.time
            && let Err(err) = save.save_time(time)
        {
            // Never advance saved_time on a failed metadata replacement.
            self.time = None;
            result = Err(err);
        }
        self.chunks.retain(|&pos, chunk| {
            if let Err(err) = save.save_chunk(pos, chunk, registry) {
                result = Err(err);
                return false;
            }
            true
        });
        self.players.retain(|path, pose| {
            if let Err(err) = WorldSave::write_json(path, pose) {
                result = Err(err);
                return false;
            }
            true
        });
        tracing::info!(
            "save finished (chunks={}, players={})",
            self.chunks.len(),
            self.players.len()
        );
        result
    }
}

/// One writer serializes atomic replacements; the map always exposes the newest version.
#[derive(Resource, TypedBuilder)]
pub(crate) struct SaveQueue {
    save: WorldSave,
    saved_time: GameTime,
    registry: Arc<BlockRegistry>,
    #[builder(default, setter(skip))]
    latest: Snapshots,
    #[builder(default, setter(skip))]
    writer: Option<Task<Snapshots>>,
    #[builder(default, setter(skip))]
    ready: bool,
}

impl FromWorld for SaveQueue {
    /// Bind all queued writes and reconnects to the same validated world.
    fn from_world(world: &mut World) -> Self {
        Self::builder()
            // The clock starts at the instant already persisted by open_or_create.
            .saved_time(world.resource::<WorldClock>().time())
            .save(world.resource::<WorldSave>().clone())
            .registry(Arc::clone(&world.resource::<Registry>().0))
            .build()
    }
}

impl SaveQueue {
    /// Freeze the request time even if another batch delays dispatch.
    fn schedule(&mut self, time: GameTime) {
        self.latest.time = (time != self.saved_time).then_some(time);
        self.ready = !self.latest.is_empty();
    }

    /// Freeze edited storage before eviction or further simulation.
    pub fn enqueue(&mut self, pos: ChunkPos, chunk: &Chunk, time: GameTime) {
        if chunk.dirty {
            self.latest.chunks.insert(pos, Arc::new(chunk.clone()));
            self.schedule(time);
        }
    }

    /// Keep the latest edit alive across writer acknowledgements without copying cells.
    pub fn pinned(&self, pos: ChunkPos) -> Option<Arc<Chunk>> {
        self.latest.chunks.get(&pos).map(Arc::clone)
    }

    /// Only unacknowledged snapshots need another save after reloading.
    pub fn is_pending(&self, pos: ChunkPos) -> bool {
        self.latest.chunks.contains_key(&pos)
    }

    /// Reconnect from memory while a departure or autosave is outstanding.
    pub fn resume(
        &self,
        name: &str,
    ) -> Result<Option<PlayerPose>, ServerError> {
        match self.latest.players.get(&self.save.player_path(name)?) {
            Some(&pose) => Ok(Some(pose)),
            None => self.save.load_player(name),
        }
    }

    /// Coalesce saves by the sanitized path so aliases cannot race each other.
    pub fn player(
        &mut self,
        name: &str,
        pose: &PlayerPose,
        time: GameTime,
    ) -> Result<(), ServerError> {
        self.latest
            .players
            .insert(self.save.player_path(name)?, *pose);
        self.schedule(time);
        Ok(())
    }

    /// Include current players and live edits as well as previously failed writes.
    fn capture(
        &mut self,
        chunks: &ChunkMap,
        players: &Query<'_, '_, (&PlayerName, &PlayerPose)>,
        time: GameTime,
    ) -> Result<(), ServerError> {
        for (&pos, chunk) in &chunks.0 {
            self.enqueue(pos, chunk, time);
        }
        let mut result = Ok(());
        for (name, pose) in players {
            if let Err(err) = self.player(&name.0, pose, time) {
                result = Err(err);
            }
        }
        // Include clock-only changes and failed writes, but skip idle minutes.
        self.schedule(time);
        result
    }

    /// Snapshot at the minute boundary without waiting for disk access.
    pub fn autosave(
        clock: Res<'_, WorldClock>,
        mut queue: ResMut<'_, Self>,
        chunks: Res<'_, ChunkMap>,
        players: Query<'_, '_, (&PlayerName, &PlayerPose)>,
    ) {
        if let Err(err) = queue.capture(&chunks, &players, clock.time()) {
            tracing::error!("cannot queue autosave: {err}");
        }
    }

    /// An older completion cannot clear a replacement or a subsequently edited chunk.
    fn confirm(&mut self, saved: Snapshots, chunks: &mut ChunkMap) {
        if let Some(time) = saved.time {
            self.saved_time = time;
            if self.latest.time == Some(time) {
                self.latest.time = None;
            }
        }
        for (pos, snapshot) in saved.chunks {
            if self
                .latest
                .chunks
                .get(&pos)
                .is_some_and(|latest| Arc::ptr_eq(latest, &snapshot))
            {
                self.latest.chunks.remove(&pos);
                if let Some(chunk) = chunks.0.get_mut(&pos)
                    // A removal can change only offsets between matching snapshots.
                    && chunk.storage == snapshot.storage
                    && chunk.env_offsets == snapshot.env_offsets
                {
                    chunk.dirty = false;
                }
            }
        }
        for (path, pose) in saved.players {
            if self.latest.players.get(&path) == Some(&pose) {
                self.latest.players.remove(&path);
            }
        }
        // A save requested during the write may now be fully acknowledged.
        self.ready &= !self.latest.is_empty();
    }

    /// Poll once per tick and dispatch any replacements after the prior batch.
    pub fn update(
        mut queue: ResMut<'_, Self>,
        mut chunks: ResMut<'_, ChunkMap>,
    ) {
        if let Some(writer) = &mut queue.writer {
            let Some(saved) = check_ready(writer) else {
                return;
            };
            queue.writer = None;
            queue.confirm(saved, &mut chunks);
        }
        if !std::mem::take(&mut queue.ready) {
            return;
        }
        let mut batch = queue.latest.clone();
        let save = queue.save.clone();
        let registry = Arc::clone(&queue.registry);
        queue.writer = Some(IoTaskPool::get().spawn(async move {
            // The writer logs each failed path. Leave it queued until the next
            // save request instead of retrying a broken disk every tick.
            let _ = batch.write(&save, &registry);
            batch
        }));
    }

    /// Join the worker before synchronously retrying failures and final edits.
    pub fn flush(
        clock: Res<'_, WorldClock>,
        mut queue: ResMut<'_, Self>,
        mut chunks: ResMut<'_, ChunkMap>,
        players: Query<'_, '_, (&PlayerName, &PlayerPose)>,
    ) -> Result<(), ServerError> {
        if let Some(writer) = queue.writer.take() {
            queue.confirm(block_on(writer), &mut chunks);
        }
        let captured = queue.capture(&chunks, &players, clock.time());
        // Joining the previous writer may have left nothing to flush.
        if !std::mem::take(&mut queue.ready) {
            return captured;
        }
        let mut batch = queue.latest.clone();
        let result = batch.write(&queue.save, &queue.registry);
        queue.confirm(batch, &mut chunks);
        captured.and(result)
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use bevy::ecs::system::RunSystemOnce;
    use voxelith_core::BlockId;

    use super::*;

    impl WorldSave {
        /// Read the persisted instant independently of the live clock or generator.
        fn persisted_time(&self) -> GameTime {
            let bytes = fs::read(self.dir.join("world.json")).unwrap();
            let meta: crate::save::Metadata =
                serde_json::from_slice(&bytes).unwrap();
            GameTime {
                total_hours: meta.total_hours,
            }
        }
    }

    /// Own an isolated queue and its private save directory for each writer test.
    struct Harness {
        app: App,
        dir: PathBuf,
    }

    impl Harness {
        /// Load the queue from the same initial instant as the paused clock.
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("voxelith-{name}-{}", std::process::id()));
            fs::create_dir(&dir).expect("private test world");

            let registry = Arc::new(
                BlockRegistry::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
                    .unwrap(),
            );
            // Use production pack validation for the saved generator.
            let config = crate::ServerConfig::builder()
                .world_dir(dir.clone())
                .content_root(BlockRegistry::BUNDLED_CONTENT.into())
                .border(32)
                .build();
            let (save, time) =
                WorldSave::open_or_create(&config, &registry).unwrap();
            let mut app = App::new();
            app.add_plugins(MinimalPlugins)
                .insert_resource(
                    WorldClock::builder()
                        .calendar(save.calendar())
                        .time(time)
                        .build(),
                )
                .insert_resource(save)
                .insert_resource(Registry(registry))
                .init_resource::<SaveQueue>()
                .init_resource::<ChunkMap>();
            Self { app, dir }
        }
    }

    impl Drop for Harness {
        /// Remove only the directory created by this test.
        fn drop(&mut self) {
            fs::remove_dir_all(&self.dir).expect("clean test world");
        }
    }

    /// An unchanged paused clock must not dispatch a batch or log a save.
    #[test]
    fn idle_autosave_writes_nothing() {
        let mut h = Harness::new("idle");
        let world = h.app.world_mut();
        assert!(world.resource::<WorldClock>().paused());
        world.run_system_once(SaveQueue::autosave).unwrap();
        assert!(!world.resource::<SaveQueue>().ready);
        world.run_system_once(SaveQueue::update).unwrap();
        assert!(world.resource::<SaveQueue>().writer.is_none());
    }

    /// Dispatch the captured instant without consulting the live clock again.
    #[test]
    fn time_change_alone_triggers_save() {
        let mut h = Harness::new("time");
        let world = h.app.world_mut();
        let calendar = world.resource::<WorldClock>().calendar();
        let time = GameTime::NEW_WORLD.advanced(120., &calendar);
        world.insert_resource(
            WorldClock::builder().calendar(calendar).time(time).build(),
        );
        world.run_system_once(SaveQueue::autosave).unwrap();
        let clock = world.remove_resource::<WorldClock>().unwrap();
        world.run_system_once(SaveQueue::update).unwrap();
        // Inspect the first write before any additional capture could mask an error.
        let mut queue = world.resource_mut::<SaveQueue>();
        let saved = block_on(queue.writer.take().expect("clock-only write"));
        assert_eq!(queue.save.persisted_time(), time);
        queue.confirm(saved, &mut ChunkMap::default());
        assert_eq!(queue.saved_time, time);
        world.insert_resource(clock);
        world.run_system_once(SaveQueue::autosave).unwrap();
        assert!(!world.resource::<SaveQueue>().ready);
    }

    /// A failed metadata replacement must remain eligible for a clock-only retry.
    #[test]
    fn failed_time_write_retries_while_paused() {
        let mut h = Harness::new("retry-time");
        let blocked = h.dir.join("world.json.tmp");
        fs::create_dir(&blocked).expect("block metadata replacement");
        let world = h.app.world_mut();
        let calendar = world.resource::<WorldClock>().calendar();
        let time = GameTime::NEW_WORLD.advanced(120., &calendar);
        world.insert_resource(
            WorldClock::builder().calendar(calendar).time(time).build(),
        );
        assert!(world.run_system_once(SaveQueue::flush).unwrap().is_err());
        assert_eq!(
            world.resource::<SaveQueue>().saved_time,
            GameTime::NEW_WORLD
        );
        fs::remove_dir(blocked).expect("restore writes");
        world.run_system_once(SaveQueue::autosave).unwrap();
        assert!(world.resource::<SaveQueue>().ready);
        world.run_system_once(SaveQueue::flush).unwrap().unwrap();
        assert_eq!(world.resource::<WorldSave>().persisted_time(), time);
    }

    /// The shutdown system must join a pending writer before committing newer edits.
    #[test]
    fn shutdown_waits_for_inflight_saves() {
        let mut h = Harness::new("flush");
        let world = h.app.world_mut();
        let time = world.resource::<WorldClock>().time();
        let pos = ChunkPos(IVec3::ZERO);
        let cell = pos.origin().local();
        let mut chunk = Chunk::uniform(BlockId::AIR);
        chunk.set_edited(cell, BlockId(1));
        world.resource_mut::<SaveQueue>().enqueue(pos, &chunk, time);
        world.run_system_once(SaveQueue::update).unwrap();
        assert!(world.resource::<SaveQueue>().writer.is_some());

        // Do not poll the old task. Its completion cannot acknowledge the new edit.
        chunk.set_edited(cell, BlockId(2));
        world.resource_mut::<ChunkMap>().0.insert(pos, chunk);
        world.run_system_once(SaveQueue::flush).unwrap().unwrap();
        let queue = world.resource::<SaveQueue>();
        assert!(queue.writer.is_none());
        assert!(queue.latest.chunks.is_empty());
        assert!(!world.resource::<ChunkMap>().0[&pos].dirty);
        assert_eq!(
            queue
                .save
                .load_chunk(pos, &queue.registry)
                .unwrap()
                .unwrap()
                .get(cell),
            BlockId(2)
        );
    }
}
