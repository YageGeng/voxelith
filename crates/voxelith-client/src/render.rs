use std::sync::Arc;

use bevy::{
    asset::RenderAssetUsages,
    math::DVec3,
    mesh::Indices,
    platform::collections::HashMap,
    prelude::*,
    render::render_resource::{Face, PrimitiveTopology},
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};
use typed_builder::TypedBuilder;
use voxelith_core::{ChunkPos, Face as BlockFace, RenderLayer};
use voxelith_mesh::{ChunkMeshData, ChunkMeshes, MeshInput};

use crate::{
    atlas::BlockTables, boot::ClientState, chunks::ClientChunks, player::Motion,
};

pub struct RenderPlugin;

impl Plugin for RenderPlugin {
    /// Publish meshes only after the current frame's invalidations.
    fn build(&self, app: &mut App) {
        app.insert_resource(ClearColor(Color::srgb(0.51, 0.76, 0.97)))
            .init_resource::<ClientChunks>()
            .init_resource::<RenderOrigin>()
            .add_systems(
                Update,
                // Rebase before publishing jobs so even this frame's new layers agree.
                (
                    ClientChunks::apply_messages,
                    RenderOrigin::recenter,
                    MeshQueue::update,
                )
                    .chain()
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

/// The integer anchor shared by the camera, layer transforms and selection.
#[derive(Resource, Default)]
pub struct RenderOrigin(pub IVec3);

/// Retain the exact world position even when the render frame moves.
#[derive(Component)]
pub struct ChunkEntity(pub ChunkPos);

impl RenderOrigin {
    pub const RECENTER: f64 = 512.;

    /// Subtract in simulation precision before narrowing the small offset.
    pub fn relative(&self, world: DVec3) -> Vec3 {
        (world - self.0.as_dvec3()).as_vec3()
    }

    /// Shift only transforms when the eye leaves the local precision radius.
    pub fn recenter(
        mut origin: ResMut<'_, Self>,
        motion: Res<'_, Motion>,
        mut layers: Query<'_, '_, (&ChunkEntity, &mut Transform)>,
    ) {
        let eye = motion.pose.eye();
        if eye.distance_squared(origin.0.as_dvec3())
            <= Self::RECENTER * Self::RECENTER
        {
            return;
        }
        origin.0 = eye.floor().as_ivec3();
        for (chunk, mut transform) in &mut layers {
            transform.translation =
                origin.relative(chunk.0.origin().0.as_dvec3());
        }
    }
}

/// All chunks share one unlit material per alpha mode.
#[derive(Resource)]
pub struct Terrain {
    materials: [Handle<StandardMaterial>; 3],
}

impl Terrain {
    /// Share the atlas and preserve its alpha independently of vertex shading.
    pub fn install(app: &mut App, atlas: Image) {
        let texture =
            app.world_mut().resource_mut::<Assets<Image>>().add(atlas);
        let mut materials =
            app.world_mut().resource_mut::<Assets<StandardMaterial>>();
        // Use the same layer order for buffers, shared materials and entity slots.
        let materials = RenderLayer::ALL.map(|layer| {
            let alpha_mode = match layer {
                RenderLayer::Opaque => AlphaMode::Opaque,
                RenderLayer::Cutout => AlphaMode::Mask(0.5),
                // ponytail: Bevy sorts blended entities by distance, not faces within a chunk.
                RenderLayer::Translucent => AlphaMode::Blend,
            };
            materials.add(Self::material(
                &texture,
                alpha_mode,
                layer == RenderLayer::Translucent,
            ))
        });
        app.insert_resource(Self { materials });
    }

    /// Build one shared material, disabling culling when both sides are visible.
    fn material(
        texture: &Handle<Image>,
        alpha_mode: AlphaMode,
        double_sided: bool,
    ) -> StandardMaterial {
        StandardMaterial {
            base_color_texture: Some(texture.clone()),
            alpha_mode,
            unlit: true,
            double_sided,
            // The water top face only points upward, so from underwater we see
            // its back face and back-face culling would remove the surface.
            cull_mode: (!double_sided).then_some(Face::Back),
            ..default()
        }
    }

    /// Place each layer at the same chunk origin with its own alpha mode.
    pub fn spawn(
        &self,
        commands: &mut Commands<'_, '_>,
        origin: &RenderOrigin,
        pos: ChunkPos,
        layer: RenderLayer,
        mesh: Mesh3d,
    ) -> Entity {
        let material = self
            .materials
            .get(layer as usize)
            .expect("registered render layer");
        commands
            .spawn((
                mesh,
                MeshMaterial3d(material.clone()),
                // A worker may have started before the last origin change.
                ChunkEntity(pos),
                Transform::from_translation(
                    origin.relative(pos.origin().0.as_dvec3()),
                ),
            ))
            .id()
    }

    /// Transfer the mesher's buffers without retaining a second CPU copy.
    pub fn mesh(data: ChunkMeshData) -> Mesh {
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, data.positions)
        // Directional shade is baked into colors for every unlit layer.
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, data.uvs)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, data.colors)
        .with_inserted_indices(Indices::U32(data.indices))
    }
}

impl ClientChunks {
    /// Move immutable snapshots into a worker without retaining ECS borrows.
    fn mesh(
        &self,
        pos: ChunkPos,
        tables: Arc<BlockTables>,
        revision: u64,
    ) -> Task<(u64, ChunkMeshes)> {
        let center =
            Arc::clone(self.0.get(&pos).expect("queued chunk is loaded"));
        let neighbors = BlockFace::ALL.map(|face| {
            self.0.get(&ChunkPos(pos.0 + face.normal())).map(Arc::clone)
        });
        AsyncComputeTaskPool::get().spawn(async move {
            let data = MeshInput {
                center: &center,
                neighbors: neighbors.each_ref().map(Option::as_deref),
                blocks: &tables.blocks,
            }
            .build();
            (revision, data)
        })
    }
}

#[derive(Default)]
pub(crate) struct PendingMesh {
    revision: u64,
    // A revision covers all three layers so stale results are dropped together.
    task: Option<Task<(u64, ChunkMeshes)>>,
}

impl PendingMesh {
    /// Release completed tasks but publish only the current snapshot.
    fn poll(&mut self) -> Option<ChunkMeshes> {
        let (revision, data) = check_ready(self.task.as_mut()?)?;
        self.task = None;
        (revision == self.revision).then_some(data)
    }
}

/// Keep each mesh asset alive until its layer disappears or the chunk retires.
type LayerEntities = [Option<(Entity, Handle<Mesh>)>; 3];

#[derive(Resource, TypedBuilder)]
pub(crate) struct MeshQueue {
    tables: Arc<BlockTables>,
    #[builder(default)]
    pending: HashMap<ChunkPos, PendingMesh>,
    #[builder(default)]
    entities: HashMap<ChunkPos, LayerEntities>,
    #[builder(default, setter(strip_option))]
    initial_count: Option<usize>,
}

impl MeshQueue {
    /// Coalesce repeated invalidations until the current worker finishes.
    pub fn invalidate(&mut self, pos: ChunkPos) {
        self.pending.entry(pos).or_default().revision += 1;
    }

    /// Drop any stale job and release all visible layers on unload.
    pub fn retire(&mut self, pos: ChunkPos, commands: &mut Commands<'_, '_>) {
        self.pending.remove(&pos);
        if let Some(layers) = self.entities.remove(&pos) {
            for (entity, _) in layers.into_iter().flatten() {
                commands.entity(entity).despawn();
            }
        }
    }

    /// Poll only outstanding jobs and publish meshes from the latest revision.
    pub fn update(
        mut commands: Commands<'_, '_>,
        chunks: Res<'_, ClientChunks>,
        mut queue: ResMut<'_, Self>,
        terrain: Res<'_, Terrain>,
        origin: Res<'_, RenderOrigin>,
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
            // Empty chunks must not retain a map entry or allocate layer slots.
            if data.0.iter().all(|mesh| mesh.indices.is_empty()) {
                if let Some(layers) = entities.remove(&pos) {
                    for (entity, _) in layers.into_iter().flatten() {
                        commands.entity(entity).despawn();
                    }
                }
                return false;
            }
            let layers = entities.entry(pos).or_default();
            for ((layer, data), slot) in
                RenderLayer::ALL.into_iter().zip(data.0).zip(layers)
            {
                if data.indices.is_empty() {
                    if let Some((entity, _)) = slot.take() {
                        commands.entity(entity).despawn();
                    }
                } else if let Some((_, handle)) = slot {
                    // RENDER_WORLD may already have consumed the CPU copy. Reinsert
                    // by ID so Bevy updates the asset without replacing Mesh3d.
                    meshes
                        .insert(handle.id(), Terrain::mesh(data))
                        .expect("live mesh handle");
                } else {
                    let handle = meshes.add(Terrain::mesh(data));
                    let entity = terrain.spawn(
                        &mut commands,
                        &origin,
                        pos,
                        layer,
                        Mesh3d(handle.clone()),
                    );
                    *slot = Some((entity, handle));
                }
            }
            false
        });
        if pending.is_empty()
            && initial_count.is_some_and(|n| chunks.0.len() >= n)
        {
            tracing::info!(
                "loaded {} chunks ({} nonempty chunks)",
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
    use crate::{
        atlas::Atlas,
        boot::Registry,
        chunks::{TerrainQuery, WorldBounds},
    };
    use std::{
        path::Path,
        time::{Duration, Instant},
    };
    use voxelith_core::{BlockId, BlockRegistry, ChunkStorage, LocalIndex};
    use voxelith_protocol::{BlockChanged, ChunkData, ChunkUnload};

    /// Exercise the real message and task systems without a graphics device.
    struct Mirror(App);

    impl Mirror {
        /// Install CPU-side mesh assets so entity changes are observable.
        fn new() -> Self {
            // Exercise every material without relying on the shipped block set.
            let root = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../voxelith-core/tests/content/fixtures/layers");
            let registry = BlockRegistry::load(&root)
                .unwrap()
                .reordered(&[
                    "core:air".into(),
                    "test:rock".into(),
                    "test:leaves".into(),
                    "test:water".into(),
                ])
                .unwrap();
            let tables = Atlas::from(&registry).tables(&registry);
            let mut app = App::new();
            app.add_plugins(MinimalPlugins)
                .init_resource::<ClientChunks>()
                .init_resource::<RenderOrigin>()
                .insert_resource(Motion::from(DVec3::ZERO))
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
                    (
                        ClientChunks::apply_messages,
                        RenderOrigin::recenter,
                        MeshQueue::update,
                    )
                        .chain(),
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

    /// Preserve fractional eye offsets that would disappear in absolute f32 space.
    #[test]
    fn relative_is_exact_far_from_origin() {
        let origin = RenderOrigin(IVec3::new(29_000_000, 160, -29_000_000));
        let offset = DVec3::new(0.125, 0.75, -0.25);
        assert_eq!(
            origin.relative(origin.0.as_dvec3() + offset),
            offset.as_vec3()
        );
    }

    /// Moving the eye across the threshold must reposition every existing layer.
    #[test]
    fn recenter_moves_existing_chunks() {
        let mut mirror = Mirror::new();
        let pos = ChunkPos(IVec3::new(-17, 5, 1));
        let mut storage = ChunkStorage::Uniform(BlockId::AIR);
        for id in 1..=3 {
            storage.set(LocalIndex(id), BlockId(id));
        }
        mirror
            .0
            .world_mut()
            .write_message(ChunkData { pos, storage });
        mirror.settle();
        let world = mirror.0.world_mut();
        let layers = world.resource::<MeshQueue>().entities[&pos].clone();
        assert_eq!(layers.iter().flatten().count(), 3);
        world.resource_mut::<Motion>().pose.position =
            DVec3::new(-513.25, 160., 35.5);
        mirror.0.update();
        let world = mirror.0.world();
        assert_eq!(
            world.resource::<RenderOrigin>().0,
            IVec3::new(-514, 161, 35)
        );
        for (entity, _) in layers.iter().flatten() {
            assert_eq!(world.get::<ChunkEntity>(*entity).unwrap().0, pos);
            assert_eq!(
                world.get::<Transform>(*entity).unwrap().translation,
                Vec3::new(-30., -1., -3.)
            );
        }
    }

    /// A later worker completion must spawn directly in the already shifted frame.
    #[test]
    fn chunk_spawned_after_recentre_is_relative() {
        let mut mirror = Mirror::new();
        // Exercise the first camera frame before a single mesh is available.
        mirror
            .0
            .add_systems(Startup, Motion::spawn)
            .add_systems(Update, Motion::follow.after(RenderOrigin::recenter));
        mirror.0.world_mut().resource_mut::<Motion>().pose.position =
            DVec3::new(29_000_001.5, 160., -0.5);
        mirror.0.update();
        let world = mirror.0.world_mut();
        let camera = world
            .query_filtered::<&Transform, With<Camera3d>>()
            .single(world)
            .unwrap();
        assert!(
            camera
                .translation
                .abs_diff_eq(Vec3::new(0.5, 0.62, 0.5), 1e-6)
        );
        let pos = ChunkPos(IVec3::new(906_250, 5, -1));
        mirror.0.world_mut().write_message(ChunkData {
            pos,
            storage: ChunkStorage::Uniform(BlockId(1)),
        });
        mirror.settle();
        let world = mirror.0.world();
        let entity = world.resource::<MeshQueue>().entities[&pos]
            [RenderLayer::Opaque as usize]
            .as_ref()
            .unwrap()
            .0;
        assert_eq!(
            world.get::<Transform>(entity).unwrap().translation,
            Vec3::new(-1., -1., -31.)
        );
    }

    /// Rays pass through unloaded interior cells but stop just outside either limit.
    #[test]
    fn ray_stops_outside_border() {
        let Mirror(mut app) = Mirror::new();
        app.insert_resource(WorldBounds {
            border: voxelith_core::WorldBorder(10),
        });
        let world = app.world_mut();
        let mut state =
            bevy::ecs::system::SystemState::<TerrainQuery<'_>>::new(world);
        let terrain = state.get(world).unwrap();
        for (dir, cell) in [(DVec3::X, 10), (DVec3::NEG_Z, 11)] {
            let ray = voxelith_core::Ray {
                origin: DVec3::splat(0.5) + dir * 8.,
                dir,
                max_dist: 4.,
            };
            let hit = ray.cast(|pos| terrain.solid(pos)).unwrap();
            assert_eq!(hit.pos.0, dir.as_ivec3() * cell);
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

    /// A non-solid water neighbor hides a previously exposed boundary quad.
    #[test]
    fn uniform_water_remeshes_neighbors() {
        let mut mirror = Mirror::new();
        let center = ChunkPos(IVec3::ZERO);
        let mut storage = ChunkStorage::Uniform(BlockId::AIR);
        storage.set(LocalIndex::new(31, 7, 9), BlockId(3));
        mirror.0.world_mut().write_message(ChunkData {
            pos: center,
            storage,
        });
        mirror.settle();
        let east = ChunkPos(IVec3::X);
        mirror.0.world_mut().write_message(ChunkData {
            pos: east,
            storage: ChunkStorage::Uniform(BlockId(3)),
        });
        mirror.0.update();
        assert!(
            mirror
                .0
                .world()
                .resource::<MeshQueue>()
                .pending
                .contains_key(&center)
        );
        mirror.settle();
        // Retire the departing mesh without rebuilding the surviving boundary.
        mirror
            .0
            .world_mut()
            .write_message(ChunkUnload { pos: east });
        mirror.0.update();
        let queue = mirror.0.world().resource::<MeshQueue>();
        assert!(!queue.pending.contains_key(&center));
        assert!(!queue.entities.contains_key(&east));
        assert_eq!(queue.entities.len(), 1);
        mirror.settle();
    }

    /// Each visible layer owns one entity and shares the same unlit atlas.
    #[test]
    fn layer_entities_follow_edits_and_unload() {
        let mut mirror = Mirror::new();
        let pos = ChunkPos(IVec3::ZERO);
        let mut storage = ChunkStorage::Uniform(BlockId::AIR);
        for id in 1..=3 {
            storage.set(LocalIndex(id), BlockId(id));
        }
        mirror
            .0
            .world_mut()
            .write_message(ChunkData { pos, storage });
        mirror.settle();
        let world = mirror.0.world();
        let entities = &world.resource::<MeshQueue>().entities;
        assert_eq!(entities.len(), 1);
        let layers = entities[&pos].clone();
        let materials = world.resource::<Assets<StandardMaterial>>();
        let mut atlas = None;
        for (layer, mode) in [
            (RenderLayer::Opaque, AlphaMode::Opaque),
            (RenderLayer::Cutout, AlphaMode::Mask(0.5)),
            (RenderLayer::Translucent, AlphaMode::Blend),
        ] {
            let (entity, _) = layers[layer as usize].as_ref().unwrap();
            let entity = *entity;
            assert!(world.get::<Mesh3d>(entity).is_some());
            let handle = world
                .get::<MeshMaterial3d<StandardMaterial>>(entity)
                .unwrap();
            let material = materials.get(&handle.0).unwrap();
            assert!(material.unlit);
            assert_eq!(material.alpha_mode, mode);
            let texture = material.base_color_texture.as_ref().unwrap().id();
            assert_eq!(*atlas.get_or_insert(texture), texture);
        }

        let [rock, leaves, water] =
            layers.each_ref().map(|slot| slot.as_ref().unwrap().0);
        mirror.0.world_mut().write_message(BlockChanged {
            // Grow the opaque layer while removing the only cutout.
            pos: pos.block(LocalIndex(2)),
            block: BlockId(1),
        });
        mirror.settle();
        let world = mirror.0.world();
        assert!(world.get_entity(leaves).is_err());
        let entities = &world.resource::<MeshQueue>().entities;
        // Surviving layers retain both their entities and their original asset IDs.
        let updated = &entities[&pos];
        assert!(updated[RenderLayer::Cutout as usize].is_none());
        for layer in [RenderLayer::Opaque, RenderLayer::Translucent] {
            let i = layer as usize;
            assert_eq!(updated[i], layers[i]);
            let (entity, handle) = updated[i].as_ref().unwrap();
            assert_eq!(&world.get::<Mesh3d>(*entity).unwrap().0, handle);
            let mesh = world.resource::<Assets<Mesh>>().get(handle).unwrap();
            assert!(!mesh.contains_attribute(Mesh::ATTRIBUTE_NORMAL));
            // Two adjacent rocks expose ten faces and hide one side of the water.
            let faces = if layer == RenderLayer::Opaque { 10 } else { 5 };
            assert_eq!(mesh.count_vertices(), faces * 4);
        }

        mirror.0.world_mut().write_message(ChunkUnload { pos });
        mirror.0.update();
        let world = mirror.0.world();
        assert!(world.get_entity(rock).is_err());
        assert!(world.get_entity(water).is_err());
        assert!(world.resource::<MeshQueue>().entities.is_empty());
    }

    /// Draining the only snapshot reader must transfer the packed allocation intact.
    #[test]
    fn chunk_data_moves_palette_words_into_mirror() {
        let Mirror(mut app) = Mirror::new();
        let pos = ChunkPos(IVec3::ZERO);
        let mut storage = ChunkStorage::Uniform(BlockId::AIR);
        storage.set(LocalIndex(1), BlockId(1));
        let ChunkStorage::Paletted { words, .. } = &storage else {
            unreachable!()
        };
        let allocation = words.as_ptr();
        app.world_mut().write_message(ChunkData { pos, storage });
        app.update();
        let chunks = app.world().resource::<ClientChunks>();
        let ChunkStorage::Paletted { words, .. } = &*chunks.0[&pos] else {
            unreachable!()
        };
        assert_eq!(words.as_ptr(), allocation);
        assert!(app.world().resource::<Messages<ChunkData>>().is_empty());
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
        // A single opaque block must not allocate either transparent layer.
        let entities = &mirror.0.world().resource::<MeshQueue>().entities;
        assert_eq!(entities.len(), 1);
        let entity = entities[&pos][RenderLayer::Opaque as usize]
            .as_ref()
            .unwrap()
            .0;
        assert!(mirror.0.world().get::<Mesh3d>(entity).is_some());
        mirror.0.world_mut().write_message(ChunkUnload { pos });
        mirror.0.update();
        assert!(mirror.0.world().get_entity(entity).is_err());
        assert!(mirror.0.world().resource::<ClientChunks>().0.is_empty());
        assert!(mirror.0.world().resource::<MeshQueue>().entities.is_empty());
    }
    /// Water must render from underneath while opaque terrain keeps back-face culling.
    #[test]
    fn translucent_material_is_double_sided() {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .init_resource::<Assets<StandardMaterial>>();
        Terrain::install(&mut app, Image::default());
        let world = app.world();
        let terrain = world.resource::<Terrain>();
        let materials = world.resource::<Assets<StandardMaterial>>();
        let translucent = materials
            .get(&terrain.materials[RenderLayer::Translucent as usize])
            .unwrap();
        assert!(translucent.double_sided);
        assert_eq!(translucent.cull_mode, None);
        let opaque = materials
            .get(&terrain.materials[RenderLayer::Opaque as usize])
            .unwrap();
        assert!(!opaque.double_sided);
        assert_eq!(opaque.cull_mode, Some(Face::Back));
    }
}
