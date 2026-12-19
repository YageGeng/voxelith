use std::{collections::HashMap, sync::Arc};

use bevy::{
    ecs::system::SystemParam,
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockPos, CHUNK_SIZE, ChunkPos, ChunkStorage, Face};
use voxelith_mesh::{ChunkMeshData, MeshInput};
use voxelith_protocol::{BlockChanged, ChunkData, ChunkUnload};

use crate::{
    atlas::BlockTables,
    boot::{ClientState, Registry},
    render::Terrain,
};

pub struct ChunksPlugin;

impl Plugin for ChunksPlugin {
    /// Apply validated network changes before other systems consume terrain.
    fn build(&self, app: &mut App) {
        app.init_resource::<ClientChunks>().add_systems(
            Update,
            ClientChunks::apply_messages.run_if(in_state(ClientState::Playing)),
        );
    }
}

/// Share immutable versions between the mirror and concurrent mesh jobs.
#[derive(Resource, Default)]
pub struct ClientChunks(pub HashMap<ChunkPos, Arc<ChunkStorage>>);

/// Physics and targeting must agree on negotiated block solidity.
#[derive(SystemParam)]
pub struct TerrainQuery<'w> {
    pub chunks: Res<'w, ClientChunks>,
    registry: Res<'w, Registry>,
}

impl TerrainQuery<'_> {
    /// Read a voxel without generating terrain for missing snapshots.
    pub fn solid(&self, pos: BlockPos) -> bool {
        self.chunks
            .0
            .get(&pos.chunk())
            .and_then(|storage| self.registry.0.def(storage.get(pos.local())))
            .is_some_and(|def| def.solid)
    }
}

#[derive(SystemParam)]
pub struct ChunkMessages<'w, 's> {
    data: MessageReader<'w, 's, ChunkData>,
    changes: MessageReader<'w, 's, BlockChanged>,
    unloads: MessageReader<'w, 's, ChunkUnload>,
}

impl ClientChunks {
    /// Restrict border edits to face neighbors that have arrived.
    fn remesh_targets(&self, pos: BlockPos) -> Vec<ChunkPos> {
        pos.touching_chunks()
            .into_iter()
            .filter(|p| self.0.contains_key(p))
            .collect()
    }

    /// Validate snapshots and edits before making them visible to any worker.
    pub fn apply_messages(
        mut commands: Commands<'_, '_>,
        mut chunks: ResMut<'_, Self>,
        registry: Res<'_, Registry>,
        mut messages: ChunkMessages<'_, '_>,
        mut queue: ResMut<'_, MeshQueue>,
    ) {
        for data in messages.data.read() {
            let pos = data.pos;
            if let Err(err) = data.storage.validate(registry.0.len()) {
                tracing::error!("invalid chunk {pos:?}: {err}");
                continue;
            }
            // The origin and every cell must fit in signed block coordinates.
            if !pos.in_world()
                || pos.0.checked_mul(IVec3::splat(CHUNK_SIZE)).is_none()
            {
                tracing::error!("invalid chunk position {pos:?}");
                continue;
            }
            let previous = chunks.0.insert(pos, Arc::new(data.storage.clone()));
            queue.invalidate(pos);
            // An absent neighbour already exposes every face. A replacement
            // may uncover previously hidden faces even when it is all air.
            if previous.is_none()
                && let ChunkStorage::Uniform(id) = data.storage
                && registry.0.def(id).is_some_and(|def| !def.solid)
            {
                continue;
            }
            for face in Face::ALL {
                let neighbor = ChunkPos(pos.0 + face.normal());
                if chunks.0.contains_key(&neighbor) {
                    queue.invalidate(neighbor);
                }
            }
        }
        for change in messages.changes.read() {
            let pos = change.pos;
            if registry.0.def(change.block).is_none() {
                tracing::debug!(
                    "ignored unknown block {:?} at {pos:?}",
                    change.block
                );
                continue;
            }
            let Some(storage) = chunks.0.get_mut(&pos.chunk()) else {
                tracing::debug!("ignored edit at {pos:?} in unloaded chunk");
                continue;
            };
            // Preserve any version still being read by a worker.
            Arc::make_mut(storage).set(pos.local(), change.block);
            for target in chunks.remesh_targets(pos) {
                queue.invalidate(target);
            }
        }
        for unload in messages.unloads.read() {
            chunks.0.remove(&unload.pos);
            // Drop the job with its result so a later reload starts independently.
            queue.pending.remove(&unload.pos);
            if let Some(entity) = queue.entities.remove(&unload.pos) {
                commands.entity(entity).despawn();
            }
        }
    }

    /// Move immutable snapshots into a worker without retaining ECS borrows.
    fn mesh(
        &self,
        pos: ChunkPos,
        tables: Arc<BlockTables>,
        revision: u64,
    ) -> Task<(u64, ChunkMeshData)> {
        let center =
            Arc::clone(self.0.get(&pos).expect("queued chunk is loaded"));
        let neighbors = Face::ALL.map(|face| {
            self.0.get(&ChunkPos(pos.0 + face.normal())).map(Arc::clone)
        });
        AsyncComputeTaskPool::get().spawn(async move {
            let data = MeshInput::builder()
                .center(&center)
                .neighbors(neighbors.each_ref().map(Option::as_deref))
                .solid(&tables.solid)
                .uvs(&tables.uvs)
                .build()
                .build();
            (revision, data)
        })
    }
}

#[derive(Default)]
pub(crate) struct PendingMesh {
    revision: u64,
    task: Option<Task<(u64, ChunkMeshData)>>,
}

impl PendingMesh {
    /// Release completed tasks but publish only the current snapshot.
    fn poll(&mut self) -> Option<ChunkMeshData> {
        let (revision, data) = check_ready(self.task.as_mut()?)?;
        self.task = None;
        (revision == self.revision).then_some(data)
    }
}

#[derive(Resource, TypedBuilder)]
pub(crate) struct MeshQueue {
    tables: Arc<BlockTables>,
    #[builder(default)]
    pending: HashMap<ChunkPos, PendingMesh>,
    #[builder(default)]
    entities: HashMap<ChunkPos, Entity>,
    #[builder(default, setter(strip_option))]
    initial_count: Option<usize>,
}

impl MeshQueue {
    /// Coalesce repeated invalidations until the current worker finishes.
    fn invalidate(&mut self, pos: ChunkPos) {
        self.pending.entry(pos).or_default().revision += 1;
    }

    /// Poll only outstanding jobs and publish meshes from the latest revision.
    pub fn update(
        mut commands: Commands<'_, '_>,
        chunks: Res<'_, ClientChunks>,
        mut queue: ResMut<'_, Self>,
        terrain: Res<'_, Terrain>,
        mut meshes: ResMut<'_, Assets<Mesh>>,
    ) {
        let Self {
            tables,
            pending,
            entities,
            initial_count,
        } = &mut *queue;
        pending.retain(|&pos, job| {
            let Some(data) = job.poll() else {
                // New work and stale completions both need the newest snapshot.
                if job.task.is_none() {
                    job.task = Some(chunks.mesh(
                        pos,
                        Arc::clone(tables),
                        job.revision,
                    ));
                }
                return true;
            };
            // Empty chunks need no entity, including after a last-block edit.
            if data.indices.is_empty() {
                if let Some(entity) = entities.remove(&pos) {
                    commands.entity(entity).despawn();
                }
            } else {
                let mesh = Mesh3d(meshes.add(Terrain::mesh(data)));
                if let Some(&entity) = entities.get(&pos) {
                    commands.entity(entity).insert(mesh);
                } else {
                    entities
                        .insert(pos, terrain.spawn(&mut commands, pos, mesh));
                }
            }
            false
        });
        if pending.is_empty()
            && initial_count.is_some_and(|n| chunks.0.len() >= n)
        {
            tracing::info!(
                "loaded {} chunks ({} nonempty meshes)",
                chunks.0.len(),
                entities.len()
            );
            *initial_count = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atlas::Atlas;
    use std::{
        path::Path,
        time::{Duration, Instant},
    };
    use voxelith_core::{BlockId, BlockRegistry};

    /// Exercise the real message and task systems without a graphics device.
    struct Mirror(App);

    impl Mirror {
        /// Install CPU-side mesh assets so entity changes are observable.
        fn new() -> Self {
            let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
            let registry = BlockRegistry::load(root).unwrap();
            let tables = Atlas::from(&registry).tables(&registry);
            let mut app = App::new();
            app.add_plugins(MinimalPlugins)
                .init_resource::<ClientChunks>()
                .init_resource::<Assets<Mesh>>()
                .init_resource::<Assets<Image>>()
                .init_resource::<Assets<StandardMaterial>>()
                .insert_resource(Registry(registry))
                .insert_resource(
                    MeshQueue::builder().tables(Arc::new(tables)).build(),
                )
                .add_message::<ChunkData>()
                .add_message::<BlockChanged>()
                .add_message::<ChunkUnload>()
                .add_systems(
                    Update,
                    (ClientChunks::apply_messages, MeshQueue::update).chain(),
                );
            Terrain::install(&mut app, Image::default());
            Self(app)
        }

        /// Bound the wait for worker completion without assuming a frame count.
        fn settle(&mut self) {
            let start = Instant::now();
            loop {
                self.0.update();
                if self.0.world().resource::<MeshQueue>().pending.is_empty() {
                    return;
                }
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::yield_now();
            }
        }
    }

    /// A fresh air snapshot leaves adjacent meshes alone, but a replacement invalidates them.
    #[test]
    fn fresh_air_chunk_does_not_remesh_neighbors() {
        let mut mirror = Mirror::new();
        let center = ChunkPos(IVec3::ZERO);
        mirror.0.world_mut().write_message(ChunkData {
            pos: center,
            storage: ChunkStorage::Uniform(BlockId(1)),
        });
        mirror.settle();
        for replacing in [false, true] {
            mirror.0.world_mut().write_message(ChunkData {
                pos: ChunkPos(IVec3::X),
                storage: ChunkStorage::Uniform(BlockId::AIR),
            });
            mirror.0.update();
            let queue = mirror.0.world().resource::<MeshQueue>();
            assert_eq!(queue.pending.contains_key(&center), replacing);
            mirror.settle();
        }
    }

    /// An edit must not mutate an earlier version still held by a mesh worker.
    #[test]
    fn edits_preserve_shared_snapshots() {
        let Mirror(mut app) = Mirror::new();
        let pos = ChunkPos(IVec3::ZERO);
        let old = Arc::new(ChunkStorage::Uniform(BlockId::AIR));
        app.world_mut()
            .resource_mut::<ClientChunks>()
            .0
            .insert(pos, Arc::clone(&old));
        app.world_mut().write_message(BlockChanged {
            pos: pos.origin(),
            block: BlockId(1),
        });
        app.update();
        let cell = pos.origin().local();
        assert_eq!(old.get(cell), BlockId::AIR);
        assert_eq!(
            app.world().resource::<ClientChunks>().0[&pos].get(cell),
            BlockId(1)
        );
    }

    /// A corner touches an unloaded face, a loaded face and no diagonal.
    #[test]
    fn remesh_targets_for_border_edit() {
        let mut chunks = ClientChunks::default();
        let own = ChunkPos(IVec3::ZERO);
        let west = ChunkPos(IVec3::NEG_X);
        for pos in [own, west, ChunkPos(IVec3::new(-1, 0, 1))] {
            chunks
                .0
                .insert(pos, Arc::new(ChunkStorage::Uniform(BlockId::AIR)));
        }
        assert_eq!(
            chunks.remesh_targets(BlockPos(IVec3::new(0, 5, 31))),
            [own, west]
        );
        assert_eq!(chunks.remesh_targets(BlockPos(IVec3::new(1, 5, 1))), [own]);
    }

    /// Bad snapshots and unknown edits must not reach the mesher or replace good data.
    #[test]
    fn invalid_messages_leave_the_mirror_intact() {
        let Mirror(mut app) = Mirror::new();
        let pos = ChunkPos(IVec3::ZERO);
        let world = app.world_mut();
        world
            .resource_mut::<ClientChunks>()
            .0
            .insert(pos, Arc::new(ChunkStorage::Uniform(BlockId::AIR)));
        world.write_message(ChunkData {
            pos,
            storage: ChunkStorage::Paletted {
                palette: vec![BlockId::AIR],
                bits: 4,
                words: vec![],
            },
        });
        world.write_message(BlockChanged {
            pos: pos.origin(),
            block: BlockId(999),
        });
        world.write_message(BlockChanged {
            pos: ChunkPos(IVec3::X).origin(),
            block: BlockId(1),
        });
        app.update();
        let chunks = app.world().resource::<ClientChunks>();
        assert_eq!(chunks.0.len(), 1);
        assert_eq!(*chunks.0[&pos], ChunkStorage::Uniform(BlockId::AIR));
        assert!(app.world().resource::<MeshQueue>().pending.is_empty());
    }

    /// Replacing a snapshot before polling must discard its mesh, even if already ready.
    #[test]
    fn stale_mesh_is_discarded_and_unload_retires_the_entity() {
        let mut mirror = Mirror::new();
        let pos = ChunkPos(IVec3::ZERO);
        mirror.0.world_mut().write_message(ChunkData {
            pos,
            storage: ChunkStorage::Uniform(BlockId(1)),
        });
        mirror.0.update();
        mirror.0.world_mut().write_message(ChunkData {
            pos,
            storage: ChunkStorage::Uniform(BlockId::AIR),
        });
        mirror.settle();
        assert!(mirror.0.world().resource::<MeshQueue>().entities.is_empty());

        mirror.0.world_mut().write_message(BlockChanged {
            pos: pos.origin(),
            block: BlockId(1),
        });
        mirror.settle();
        let entity = mirror.0.world().resource::<MeshQueue>().entities[&pos];
        assert!(mirror.0.world().get::<Mesh3d>(entity).is_some());
        mirror.0.world_mut().write_message(ChunkUnload { pos });
        mirror.0.update();
        assert!(mirror.0.world().get_entity(entity).is_err());
        assert!(mirror.0.world().resource::<ClientChunks>().0.is_empty());
        assert!(mirror.0.world().resource::<MeshQueue>().entities.is_empty());
    }
}
