use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use bevy::{
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};
use voxelith_core::{
    BlockId, BlockRegistry, CHUNK_SIZE, Chunk, ChunkPos, ContentError,
    LocalIndex,
};

use crate::{ServerError, WorldSave, save::SaveQueue, streaming::Interest};

#[derive(Resource)]
pub(crate) struct Registry(pub Arc<BlockRegistry>);

/// Only completed chunks are visible to simulation and subscribers.
#[derive(Resource, Default)]
pub struct ChunkMap(pub HashMap<ChunkPos, Chunk>);

impl ChunkMap {
    /// Drop unused jobs and evict chunks only after the last subscriber leaves.
    pub(crate) fn unload(
        mut chunks: ResMut<'_, Self>,
        mut jobs: ResMut<'_, Generation>,
        clients: Query<'_, '_, Ref<'_, Interest>>,
        mut departed: RemovedComponents<'_, '_, Interest>,
        mut queue: ResMut<'_, SaveQueue>,
    ) {
        // Stable subscriptions cannot orphan chunks. Avoid scanning the entire
        // map on every tick while players stay within their current chunks.
        if departed.read().count() == 0
            && !clients.iter().any(|interest| interest.is_changed())
        {
            return;
        }
        // Include each client's own unsent demand and retained outer ring.
        let needed =
            |pos: ChunkPos| clients.iter().any(|interest| interest.covers(pos));
        jobs.tasks.retain(|&pos, _| needed(pos));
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

/// Resolve terrain codes once so generation never looks up individual cells.
#[derive(Clone, Copy)]
pub(crate) struct FlatGenerator {
    stone: BlockId,
    dirt: BlockId,
    grass: BlockId,
}

impl TryFrom<&BlockRegistry> for FlatGenerator {
    type Error = ContentError;

    /// Fail during startup if the installed packs cannot generate flat terrain.
    fn try_from(registry: &BlockRegistry) -> Result<Self, Self::Error> {
        let required = |code: &str| {
            registry
                .id(code)
                .ok_or_else(|| ContentError::MissingBlocks(vec![code.into()]))
        };
        Ok(Self {
            stone: required("base:stone")?,
            dirt: required("base:dirt")?,
            grass: required("base:grass")?,
        })
    }
}

impl FlatGenerator {
    // Keep the feet position tied to the same surface as terrain generation.
    const SURFACE: i32 = 63;

    /// Start at the centre of the origin column, directly above the grass.
    pub fn spawn(&self) -> Vec3 {
        Vec3::new(0.5, (Self::SURFACE + 1) as f32, 0.5)
    }

    /// Sample pristine terrain only during generation.
    fn block_at(self, y: i32) -> BlockId {
        match y {
            0..60 => self.stone,
            Self::SURFACE => self.grass,
            60..Self::SURFACE => self.dirt,
            _ => BlockId::AIR,
        }
    }

    /// Fill only the four non-stone surface rows, keeping generated chunks clean.
    fn generate(self, pos: ChunkPos) -> Chunk {
        let base = pos.0.y * CHUNK_SIZE;
        let mut chunk = Chunk::uniform(self.block_at(base));
        if pos.0.y == 1 {
            for y in 28..32 {
                let block = self.block_at(base + i32::from(y));
                for z in 0..32 {
                    for x in 0..32 {
                        chunk.storage.set(LocalIndex::new(x, y, z), block);
                    }
                }
            }
        }
        chunk
    }
}

/// Workers share immutable inputs and never retain an ECS borrow.
struct ChunkSource {
    generator: FlatGenerator,
    save: WorldSave,
    registry: Arc<BlockRegistry>,
}

impl ChunkSource {
    /// Generate only when the file is absent, never after an I/O or codec error.
    fn load(&self, pos: ChunkPos) -> Result<Chunk, ServerError> {
        match self.save.load_chunk(pos, &self.registry)? {
            Some(storage) => Ok(Chunk {
                storage,
                dirty: false,
            }),
            None => Ok(self.generator.generate(pos)),
        }
    }
}

/// Deduplicate in-flight work across all interested clients.
#[derive(Resource)]
pub(crate) struct Generation {
    source: Arc<ChunkSource>,
    tasks: HashMap<ChunkPos, Task<Result<Chunk, ServerError>>>,
    pub failed: HashSet<ChunkPos>,
}

impl Generation {
    /// Ask the active generator where new players enter this world.
    pub fn spawn(&self) -> Vec3 {
        self.source.generator.spawn()
    }

    /// Share the active save and registry across the background jobs.
    pub fn new(
        generator: FlatGenerator,
        save: WorldSave,
        registry: Arc<BlockRegistry>,
    ) -> Self {
        Self {
            source: Arc::new(ChunkSource {
                generator,
                save,
                registry,
            }),
            tasks: default(),
            failed: default(),
        }
    }

    /// Start one background job per missing position, shared by all clients.
    pub fn request(
        &mut self,
        pos: ChunkPos,
        queue: &SaveQueue,
        chunks: &mut ChunkMap,
    ) {
        // Restore immediately so a write acknowledgement sees the live copy.
        if let Some(chunk) = queue.restore(pos) {
            chunks.0.insert(pos, chunk);
            return;
        }
        if self.failed.contains(&pos) {
            return;
        }
        self.tasks.entry(pos).or_insert_with(|| {
            let source = Arc::clone(&self.source);
            AsyncComputeTaskPool::get().spawn(async move { source.load(pos) })
        });
    }

    /// Publish only successful loads and quarantine failures until interest lapses.
    pub fn poll(mut jobs: ResMut<'_, Self>, mut chunks: ResMut<'_, ChunkMap>) {
        let Self { tasks, failed, .. } = &mut *jobs;
        tasks.retain(|&pos, task| {
            match check_ready(task) {
                None => return true,
                Some(Ok(chunk)) => {
                    chunks.0.insert(pos, chunk);
                },
                Some(Err(err)) => {
                    // No map entry means no edits, snapshots or overwrites of bad data.
                    tracing::error!("cannot load chunk {pos:?}: {err}");
                    failed.insert(pos);
                },
            }
            false
        });
    }
}
