use std::{collections::HashMap, path::PathBuf, sync::Arc};

use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, block_on, futures::check_ready},
};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockRegistry, Chunk, ChunkPos, ChunkStorage};
use voxelith_protocol::{PlayerName, PlayerPose};

use super::WorldSave;
use crate::{ChunkMap, ServerError, world::Registry};

/// Cloning a batch shares the frozen storage, independent of live edits.
#[derive(Default, Clone)]
struct Snapshots {
    chunks: HashMap<ChunkPos, Arc<ChunkStorage>>,
    players: HashMap<PathBuf, PlayerPose>,
}

impl Snapshots {
    /// Attempt every file and retain only successful writes as acknowledgements.
    fn write(
        &mut self,
        save: &WorldSave,
        registry: &BlockRegistry,
    ) -> Result<(), ServerError> {
        let mut result = Ok(());
        self.chunks.retain(|&pos, storage| {
            if let Err(err) = save.save_chunk(pos, storage, registry) {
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
            .save(world.resource::<WorldSave>().clone())
            .registry(Arc::clone(&world.resource::<Registry>().0))
            .build()
    }
}

impl SaveQueue {
    /// Freeze edited storage before eviction or further simulation.
    pub fn enqueue(&mut self, pos: ChunkPos, chunk: &Chunk) {
        if chunk.dirty {
            self.latest
                .chunks
                .insert(pos, Arc::new(chunk.storage.clone()));
            self.ready = true;
        }
    }

    /// Keep the latest edit alive across writer acknowledgements without copying cells.
    pub fn pinned(&self, pos: ChunkPos) -> Option<Arc<ChunkStorage>> {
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
    ) -> Result<(), ServerError> {
        self.latest
            .players
            .insert(self.save.player_path(name)?, *pose);
        self.ready = true;
        Ok(())
    }

    /// Include current players and live edits as well as previously failed writes.
    fn capture(
        &mut self,
        chunks: &ChunkMap,
        players: &Query<'_, '_, (&PlayerName, &PlayerPose)>,
    ) -> Result<(), ServerError> {
        for (&pos, chunk) in &chunks.0 {
            self.enqueue(pos, chunk);
        }
        let mut result = Ok(());
        for (name, pose) in players {
            if let Err(err) = self.player(&name.0, pose) {
                result = Err(err);
            }
        }
        // Retry even if every subscriber has left since the failure.
        self.ready =
            !self.latest.chunks.is_empty() || !self.latest.players.is_empty();
        result
    }

    /// Snapshot at the minute boundary without waiting for disk access.
    pub fn autosave(
        mut queue: ResMut<'_, Self>,
        chunks: Res<'_, ChunkMap>,
        players: Query<'_, '_, (&PlayerName, &PlayerPose)>,
    ) {
        if let Err(err) = queue.capture(&chunks, &players) {
            tracing::error!("cannot queue autosave: {err}");
        }
    }

    /// An older completion cannot clear a replacement or a subsequently edited chunk.
    fn confirm(&mut self, saved: Snapshots, chunks: &mut ChunkMap) {
        for (pos, storage) in saved.chunks {
            if self
                .latest
                .chunks
                .get(&pos)
                .is_some_and(|latest| Arc::ptr_eq(latest, &storage))
            {
                self.latest.chunks.remove(&pos);
                if let Some(chunk) = chunks.0.get_mut(&pos)
                    && chunk.storage == *storage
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
        mut queue: ResMut<'_, Self>,
        mut chunks: ResMut<'_, ChunkMap>,
        players: Query<'_, '_, (&PlayerName, &PlayerPose)>,
    ) -> Result<(), ServerError> {
        if let Some(writer) = queue.writer.take() {
            queue.confirm(block_on(writer), &mut chunks);
        }
        let captured = queue.capture(&chunks, &players);
        let mut batch = queue.latest.clone();
        let result = batch.write(&queue.save, &queue.registry);
        queue.ready = false;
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

    /// The shutdown system must join a pending writer before committing newer edits.
    #[test]
    fn shutdown_waits_for_inflight_saves() {
        let dir = std::env::temp_dir()
            .join(format!("voxelith-flush-{}", std::process::id()));
        fs::create_dir(&dir).expect("private test world");
        // Supply the extent required by format 2 for this isolated world.
        let save = WorldSave::open_or_create(&dir, 0, 32).unwrap();
        let registry = Arc::new(
            BlockRegistry::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
                .unwrap(),
        );
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(save.clone())
            .insert_resource(Registry(Arc::clone(&registry)))
            .init_resource::<SaveQueue>()
            .init_resource::<ChunkMap>();
        let world = app.world_mut();
        let pos = ChunkPos(IVec3::ZERO);
        let cell = pos.origin().local();
        let mut chunk = Chunk::uniform(BlockId::AIR);
        chunk.set_edited(cell, BlockId(1));
        world.resource_mut::<SaveQueue>().enqueue(pos, &chunk);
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
            save.load_chunk(pos, &registry).unwrap().unwrap().get(cell),
            BlockId(2)
        );
        fs::remove_dir_all(dir).expect("clean test world");
    }
}
