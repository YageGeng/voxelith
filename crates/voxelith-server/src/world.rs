use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use bevy::{
    math::DVec3,
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockRegistry, CHUNK_LAYERS, Chunk, ChunkPos, ChunkStorage,
};
use voxelith_worldgen::Generator;

use crate::{ServerError, WorldSave, save::SaveQueue, streaming::Interest};

#[derive(Resource)]
pub(crate) struct Registry(pub Arc<BlockRegistry>);

/// Only completed chunks are visible to simulation and subscribers.
#[derive(Resource, Default)]
pub struct ChunkMap(pub HashMap<ChunkPos, Chunk>);

impl ChunkMap {
    /// Drop unused jobs and evict chunks only after the last subscriber leaves.
    pub(crate) fn unload(
        In(resubscribed): In<bool>,
        mut chunks: ResMut<'_, Self>,
        mut jobs: ResMut<'_, ColumnLoader>,
        clients: Query<'_, '_, &Interest>,
        mut departed: RemovedComponents<'_, '_, Interest>,
        mut queue: ResMut<'_, SaveQueue>,
    ) {
        // Stable subscriptions cannot orphan chunks. Avoid scanning the entire
        // map on every tick while players stay within their current chunks.
        if departed.read().count() == 0 && !resubscribed {
            return;
        }
        // Include each client's own unsent demand and retained outer ring.
        let needed =
            |pos: ChunkPos| clients.iter().any(|interest| interest.covers(pos));
        // A retained outer ring owns only previously sent layers. Never publish
        // an entire new column for that ring after the player moves away.
        jobs.tasks.retain(|&column, _| {
            clients.iter().any(|interest| interest.wants_column(column))
        });
        jobs.failed.retain(|&pos| needed(pos));
        // Transfer responsibility for dirty data before removing the live copy.
        chunks.0.retain(|&pos, chunk| {
            if needed(pos) {
                return true;
            }
            queue.enqueue(pos, chunk);
            false
        });
    }
}

/// Capture which layers can be read before the worker races a save acknowledgement.
enum LayerSource {
    Skip,
    Pinned(Arc<ChunkStorage>),
    Disk,
}

/// A skipped layer has no result, while a corrupt file fails only its own layer.
type ColumnResults =
    [Option<Result<ChunkStorage, ServerError>>; CHUNK_LAYERS as usize];

/// Share one terrain cache and one bounded set of column jobs across all clients.
#[derive(Resource, TypedBuilder)]
#[builder(builder_method(vis = "pub(crate)"), builder_type(vis = "pub(crate)"))]
pub struct ColumnLoader {
    generator: Arc<Generator>,
    spawn: DVec3,
    save: WorldSave,
    registry: Arc<BlockRegistry>,
    #[builder(default)]
    tasks: HashMap<IVec2, Task<ColumnResults>>,
    #[builder(default)]
    failed: HashSet<ChunkPos>,
}

impl ColumnLoader {
    // Allow one queued column per busy worker to absorb uneven generation times.
    const JOBS_PER_THREAD: usize = 2;

    /// Return the world spawn chosen during server initialization.
    pub fn spawn(&self) -> DVec3 {
        self.spawn
    }

    /// Use the generator's saved world extent for interest clipping.
    pub(crate) fn border(&self) -> i32 {
        self.save.border()
    }

    /// Let subscribers skip a failed layer without exposing the failure set.
    pub(crate) fn is_failed(&self, pos: ChunkPos) -> bool {
        self.failed.contains(&pos)
    }

    /// Submit one column for all missing layers, leaving excess demand in Interest.
    pub(crate) fn request(
        &mut self,
        pos: ChunkPos,
        chunks: &ChunkMap,
        queue: &SaveQueue,
    ) {
        // Bevy initializes the pool after the loader is built and can reserve
        // some of the host's threads for other pools.
        let pool = AsyncComputeTaskPool::get();
        if self.tasks.len() >= pool.thread_num() * Self::JOBS_PER_THREAD
            || self.is_failed(pos)
            || chunks.0.contains_key(&pos)
        {
            return;
        }
        let column = pos.0.xz();
        let std::collections::hash_map::Entry::Vacant(entry) =
            self.tasks.entry(column)
        else {
            return;
        };
        // Retained siblings and known failures must never trigger disk reads.
        let mut positions = ChunkPos::column_layers(column);
        let layers: [_; CHUNK_LAYERS as usize] = std::array::from_fn(|_| {
            let pos = positions.next().expect("one position per layer");
            let source =
                if chunks.0.contains_key(&pos) || self.failed.contains(&pos) {
                    LayerSource::Skip
                } else if let Some(storage) = queue.pinned(pos) {
                    LayerSource::Pinned(storage)
                } else {
                    LayerSource::Disk
                };
            (pos, source)
        });
        let generator = Arc::clone(&self.generator);
        let registry = Arc::clone(&self.registry);
        let save = self.save.clone();
        entry.insert(pool.spawn(async move {
            // Generate the column together, keeping terrain only for missing files.
            let mut results = generator
                .generate_column(column)
                .map(|storage| Some(Ok(storage)));
            for (result, (pos, source)) in results.iter_mut().zip(layers) {
                *result = match source {
                    LayerSource::Skip => None,
                    LayerSource::Pinned(storage) => {
                        Some(Ok(Arc::unwrap_or_clone(storage)))
                    },
                    LayerSource::Disk => {
                        match save.load_chunk(pos, &registry) {
                            Ok(None) => continue,
                            saved => saved.transpose(),
                        }
                    },
                };
            }
            results
        }));
    }

    /// Publish a ready column without overwriting live edits or corrupt files.
    pub(crate) fn poll(
        mut jobs: ResMut<'_, Self>,
        mut chunks: ResMut<'_, ChunkMap>,
        queue: Res<'_, SaveQueue>,
    ) {
        let Self { tasks, failed, .. } = &mut *jobs;
        tasks.retain(|&column, task| {
            let Some(results) = check_ready(task) else {
                return true;
            };
            for (pos, result) in ChunkPos::column_layers(column).zip(results) {
                // Only live chunks can be edited or queued. This is the sole job
                // for this column and it skipped all live layers, so a pin can
                // be acknowledged while loading but cannot acquire a newer edit.
                match result {
                    None => {},
                    Some(Ok(storage)) => {
                        chunks.0.insert(
                            pos,
                            Chunk {
                                storage,
                                dirty: queue.is_pending(pos),
                            },
                        );
                    },
                    Some(Err(err)) => {
                        tracing::error!("cannot load chunk {pos:?}: {err}");
                        failed.insert(pos);
                    },
                }
            }
            false
        });
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use bevy::tasks::block_on;
    use voxelith_core::BlockId;
    use voxelith_protocol::LocalTransport;

    use super::*;
    use crate::ServerConfig;

    /// Inspect worker results before publication can hide a redundant sibling load.
    #[test]
    fn mixed_column_skips_live_and_failed_layers_and_prefers_pins() {
        let dir = std::env::temp_dir()
            .join(format!("voxelith-column-{}", std::process::id()));
        fs::create_dir(&dir).expect("private test world");
        let (server, _client) = LocalTransport::pair();
        let mut app = ServerConfig::builder()
            .world_dir(dir.clone())
            .content_root(BlockRegistry::BUNDLED_CONTENT.into())
            .build()
            .build_app(server)
            .unwrap();
        let world = app.world_mut();
        let mut loader = world.remove_resource::<ColumnLoader>().unwrap();
        let mut layers = ChunkPos::column_layers(IVec2::ZERO);
        let live = layers.next().unwrap();
        let failed = layers.next().unwrap();
        let pinned = layers.next().unwrap();
        let disk = layers.next().unwrap();

        // Give all four layers a readable file so any unwanted fallback is visible.
        let saved = ChunkStorage::Uniform(BlockId(1));
        for pos in [live, failed, pinned, disk] {
            loader
                .save
                .save_chunk(pos, &saved, &loader.registry)
                .unwrap();
        }
        let mut chunks = ChunkMap::default();
        chunks.0.insert(live, Chunk::uniform(BlockId::AIR));
        loader.failed.insert(failed);
        let mut edit = Chunk::uniform(BlockId::AIR);
        edit.set_edited(pinned.origin().local(), BlockId(2));
        let mut queue = world.resource_mut::<SaveQueue>();
        queue.enqueue(pinned, &edit);
        loader.request(disk, &chunks, &queue);

        let task = loader.tasks.remove(&IVec2::ZERO).unwrap();
        let [live, failed, pinned, disk, ..] = block_on(task);
        assert!(live.is_none() && failed.is_none());
        assert_eq!(pinned.unwrap().unwrap(), edit.storage);
        assert_eq!(disk.unwrap().unwrap(), saved);
        fs::remove_dir_all(dir).expect("clean test world");
    }
}
