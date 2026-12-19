use std::sync::Arc;

use bevy::{
    asset::RenderAssetUsages,
    ecs::system::SystemParam,
    math::DVec3,
    mesh::Indices,
    platform::collections::{HashMap, HashSet},
    prelude::*,
    render::render_resource::{Face, PrimitiveTopology},
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};
use typed_builder::TypedBuilder;
use voxelith_core::{ChunkPos, Face as BlockFace, RenderLayer};
use voxelith_mesh::{ChunkMeshData, ChunkMeshes, ColumnTints, MeshInput};

use crate::{
    atlas::BlockTables,
    boot::{ClientState, Registry},
    chunks::ClientChunks,
    climate::{ClientClimate, ClientClock, ClientSet},
    player::Motion,
};

pub struct RenderPlugin;

impl Plugin for RenderPlugin {
    /// Publish meshes only after the current frame's invalidations.
    fn build(&self, app: &mut App) {
        app.init_resource::<ClientChunks>()
            .init_resource::<RenderOrigin>()
            .add_systems(
                Update,
                (
                    // Apply invalidations and rebase before any new layer is placed.
                    (ClientChunks::apply_messages, RenderOrigin::recenter)
                        .in_set(ClientSet::Mirror),
                    MeshQueue::update.in_set(ClientSet::Present),
                )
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
    pub(crate) materials: [Handle<StandardMaterial>; 3],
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

/// Keep the negotiated maps and clock together when submitting and validating jobs.
#[derive(SystemParam)]
pub(crate) struct MeshClimate<'w> {
    climate: ResMut<'w, ClientClimate>,
    clock: Res<'w, ClientClock>,
    registry: Res<'w, Registry>,
}

/// Return the exact snapshot alongside the geometry to detect climate races.
type MeshTask = Task<(u64, Arc<ColumnTints>, ChunkMeshes)>;

impl ClientChunks {
    /// Move immutable snapshots into a worker without retaining ECS borrows.
    fn mesh(
        &self,
        pos: ChunkPos,
        tables: Arc<BlockTables>,
        revision: u64,
        tints: Arc<ColumnTints>,
    ) -> MeshTask {
        let center =
            Arc::clone(self.0.get(&pos).expect("queued chunk is loaded"));
        let neighbors = BlockFace::ALL.map(|face| {
            self.0.get(&ChunkPos(pos.0 + face.normal())).map(Arc::clone)
        });
        AsyncComputeTaskPool::get().spawn(async move {
            // All borrows stay inside the worker's immutable snapshots.
            let data = MeshInput::builder()
                .center(&center)
                .neighbors(neighbors.each_ref().map(Option::as_deref))
                .blocks(&tables.blocks)
                .tints(&tints)
                .build()
                .mesh();
            (revision, tints, data)
        })
    }
}

#[derive(Default)]
pub(crate) struct PendingMesh {
    revision: u64,
    // A revision covers all three layers so stale results are dropped together.
    task: Option<MeshTask>,
    tint_only: bool,
}

impl PendingMesh {
    // Geometry invalidations always take priority over a queued recolor.
    const RETINT: Self = Self {
        revision: 0,
        task: None,
        tint_only: true,
    };

    /// Reject obsolete geometry but publish a current revision even if its tint expired.
    fn poll(
        &mut self,
        current: impl FnOnce() -> Arc<ColumnTints>,
    ) -> Option<ChunkMeshes> {
        let (revision, tints, data) = check_ready(self.task.as_mut()?)?;
        self.task = None;
        if revision != self.revision {
            return None;
        }
        // Retain only the follow-up recolor. The completed geometry is ready now.
        self.tint_only = data.tinted() && !Arc::ptr_eq(&tints, &current());
        Some(data)
    }
}

/// Keep each mesh asset alive until its layer disappears or the chunk retires.
type LayerEntities = [Option<(Entity, Handle<Mesh>)>; 3];

/// Keep asset updates separate from scheduling and validating seasonal jobs.
#[derive(SystemParam)]
pub(crate) struct MeshPublisher<'w> {
    terrain: Res<'w, Terrain>,
    origin: Res<'w, RenderOrigin>,
    meshes: ResMut<'w, Assets<Mesh>>,
}

impl MeshPublisher<'_> {
    /// Replace all layers of an accepted snapshot while retaining live handles.
    fn publish(
        &mut self,
        commands: &mut Commands<'_, '_>,
        entities: &mut HashMap<ChunkPos, LayerEntities>,
        pos: ChunkPos,
        data: ChunkMeshes,
    ) {
        // Empty chunks must not retain a map entry or allocate layer slots.
        if data.0.iter().all(|mesh| mesh.indices.is_empty()) {
            if let Some(layers) = entities.remove(&pos) {
                for (entity, _) in layers.into_iter().flatten() {
                    commands.entity(entity).despawn();
                }
            }
            return;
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
                self.meshes
                    .insert(handle.id(), Terrain::mesh(data))
                    .expect("live mesh handle");
            } else {
                let handle = self.meshes.add(Terrain::mesh(data));
                let entity = self.terrain.spawn(
                    commands,
                    &self.origin,
                    pos,
                    layer,
                    Mesh3d(handle.clone()),
                );
                *slot = Some((entity, handle));
            }
        }
    }
}

#[derive(Resource, TypedBuilder)]
pub(crate) struct MeshQueue {
    tables: Arc<BlockTables>,
    #[builder(default)]
    pending: HashMap<ChunkPos, PendingMesh>,
    #[builder(default)]
    entities: HashMap<ChunkPos, LayerEntities>,
    #[builder(default, setter(strip_option))]
    initial_count: Option<usize>,
    // Only published meshes with visible tint masks need seasonal updates.
    #[builder(default)]
    tinted: HashSet<ChunkPos>,
    #[builder(default)]
    bucket: Option<u8>,
}

impl MeshQueue {
    const TINT_BUDGET: usize = 64;

    /// Refresh published layers only. Outstanding jobs check their own snapshots.
    pub fn refresh_column(&mut self, column: IVec2) {
        for pos in ChunkPos::column_layers(column) {
            if self.tinted.contains(&pos) {
                self.pending.entry(pos).or_insert(PendingMesh::RETINT);
            }
        }
    }

    /// Coalesce repeated invalidations until the current worker finishes.
    pub fn invalidate(&mut self, pos: ChunkPos) {
        // A geometry change must not wait behind the seasonal budget.
        let job = self.pending.entry(pos).or_default();
        job.revision += 1;
        job.tint_only = false;
    }

    /// Drop any stale job and release all visible layers on unload.
    pub fn retire(&mut self, pos: ChunkPos, commands: &mut Commands<'_, '_>) {
        self.pending.remove(&pos);
        self.tinted.remove(&pos);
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
        mut season: MeshClimate<'_>,
        mut publisher: MeshPublisher<'_>,
    ) {
        let Self {
            tables,
            pending,
            entities,
            initial_count,
            tinted,
            bucket,
        } = &mut *queue;
        let cfg = &season.clock.config;
        let midpoint = season.clock.now().bucket_midpoint(cfg);
        let next = midpoint.season_bucket(cfg);
        if *bucket != Some(next) {
            *bucket = Some(next);
            for &pos in tinted.iter() {
                pending.entry(pos).or_insert(PendingMesh::RETINT);
            }
        }

        // Charge actual submissions, including stale workers rescheduled this frame.
        let mut budget = Self::TINT_BUDGET;
        pending.retain(|&pos, job| {
            let mut current = || {
                season.climate.column_tints(
                    pos.0.xz(),
                    midpoint,
                    cfg,
                    &season.registry.0,
                )
            };
            let Some(data) = job.poll(&mut current) else {
                if job.task.is_none() && (!job.tint_only || budget > 0) {
                    if job.tint_only {
                        budget -= 1;
                    }
                    job.task = Some(chunks.mesh(
                        pos,
                        Arc::clone(tables),
                        job.revision,
                        current(),
                    ));
                }
                return true;
            };
            // Replace membership even when an edit removed the last tinted face.
            if data.tinted() {
                tinted.insert(pos);
            } else {
                tinted.remove(&pos);
            }
            publisher.publish(&mut commands, entities, pos, data);
            // A subsequent edit promotes this queued recolor to immediate geometry.
            job.tint_only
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
        chunks::{TerrainQuery, WorldBounds},
    };
    use std::{
        path::Path,
        time::{Duration, Instant},
    };
    use voxelith_climate::{ClimateClock, GameTime, Latitude};
    use voxelith_core::{
        BlockId, BlockRegistry, COLUMN_CELLS, ChunkStorage, LocalIndex,
    };
    use voxelith_protocol::{
        BlockChanged, ChunkData, ChunkUnload, ColumnClimate, PlayerPose,
        TimeSync, Welcome,
    };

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
            // Use the same time and climate inputs as the gameplay schedule.
            let welcome = Welcome::builder()
                .block_codes(registry.codes())
                .pose(PlayerPose {
                    position: DVec3::ZERO,
                    yaw: 0.,
                    pitch: 0.,
                })
                .calendar(default())
                .time(GameTime::NEW_WORLD)
                .climate_seed(0)
                .polar_equator_distance(Latitude::POLAR_EQUATOR_DISTANCE)
                .view_radius(1)
                .border(10000)
                .build();
            let mut app = App::new();
            app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
                .insert_state(ClientState::Playing)
                .insert_resource(ClientClock::from(&welcome))
                .insert_resource(ClientClimate::from(&welcome))
                .add_message::<ColumnClimate>()
                .add_message::<TimeSync>()
                // Exercise the same roof invalidation path as the gameplay plugin.
                .init_resource::<crate::weather::RainHeightmap>()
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
                // Use the real set ordering for race and rebasing tests.
                .add_plugins((RenderPlugin, crate::climate::ClimatePlugin));
            Terrain::install(&mut app, Image::default());
            Self(app)
        }

        /// Stream one exposed block away from all chunk seams.
        fn block(&mut self, pos: ChunkPos, id: BlockId) {
            let mut storage = ChunkStorage::Uniform(BlockId::AIR);
            storage.set(LocalIndex::new(3, 4, 5), id);
            self.0.world_mut().write_message(ChunkData { pos, storage });
        }

        /// A warm, dry cell gives the fixture map a pure green climate color.
        fn climate(&mut self, column: IVec2) {
            self.0.world_mut().write_message(ColumnClimate {
                column,
                temperature: Box::new([70; COLUMN_CELLS]),
                rainfall: Box::new([0; COLUMN_CELLS]),
            });
        }

        /// Read the first upward-facing vertex from the actual published cutout.
        fn leaf_color(&self, pos: ChunkPos) -> [f32; 4] {
            let world = self.0.world();
            let (_, handle) = world.resource::<MeshQueue>().entities[&pos]
                [RenderLayer::Cutout as usize]
                .as_ref()
                .unwrap();
            let mesh = world.resource::<Assets<Mesh>>().get(handle).unwrap();
            let bevy::mesh::VertexAttributeValues::Float32x4(colors) =
                mesh.attribute(Mesh::ATTRIBUTE_COLOR).unwrap()
            else {
                unreachable!()
            };
            colors[0]
        }

        /// Cross a bucket boundary using the normal authoritative sync path.
        fn change_bucket(&mut self) {
            self.0.world_mut().write_message(TimeSync {
                time: GameTime { total_hours: 1200. },
                paused: true,
            });
            self.0.update();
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

    /// A bucket transition must skip water, retired chunks and removed leaves.
    #[test]
    fn bucket_change_remeshes_only_tinted_chunks() {
        let mut mirror = Mirror::new();
        let [leaf, water, removed, retired] =
            [0, 2, 4, 6].map(|x| ChunkPos(IVec3::X * x));
        for pos in [leaf, removed, retired] {
            mirror.block(pos, BlockId(2));
        }
        mirror.block(water, BlockId(3));
        // Keep this leaf below the tropical threshold so a bucket changes its color.
        mirror.0.world_mut().write_message(ColumnClimate {
            column: leaf.0.xz(),
            temperature: Box::new([10; COLUMN_CELLS]),
            rainfall: Box::new([0; COLUMN_CELLS]),
        });
        mirror.settle();
        let spring = mirror.leaf_color(leaf);
        mirror.block(removed, BlockId(3));
        mirror
            .0
            .world_mut()
            .write_message(ChunkUnload { pos: retired });
        mirror.settle();
        mirror.change_bucket();
        let queue = mirror.0.world().resource::<MeshQueue>();
        assert_eq!(queue.pending.len(), 1);
        assert!(queue.pending[&leaf].task.is_some());
        mirror.settle();
        assert_ne!(mirror.leaf_color(leaf), spring);
    }

    /// Count real worker submissions separately from queued seasonal work.
    #[test]
    fn remesh_rate_limited_to_64_per_frame() {
        let mut mirror = Mirror::new();
        for x in 0..(2 * MeshQueue::TINT_BUDGET + 2) as i32 {
            mirror.block(ChunkPos(IVec3::X * x), BlockId(2));
        }
        mirror.settle();
        mirror.change_bucket();
        for waiting in [MeshQueue::TINT_BUDGET + 2, 2, 0] {
            let queue = mirror.0.world().resource::<MeshQueue>();
            assert_eq!(
                queue
                    .pending
                    .values()
                    .filter(|job| job.task.is_none())
                    .count(),
                waiting
            );
            mirror.0.update();
        }
        mirror.settle();
    }

    /// Missing grids publish neutral vertices and refresh only their own column.
    #[test]
    fn chunk_without_climate_uses_neutral_tint_then_remeshes() {
        let mut mirror = Mirror::new();
        let pos = ChunkPos(IVec3::new(-1, 5, 3));
        let other = ChunkPos(IVec3::ZERO);
        mirror.block(pos, BlockId(2));
        mirror.block(other, BlockId(2));
        mirror.settle();
        assert_eq!(mirror.leaf_color(pos), [1.; 4]);
        mirror.climate(pos.0.xz());
        mirror.0.update();
        let queue = mirror.0.world().resource::<MeshQueue>();
        assert_eq!(queue.pending.len(), 1);
        assert!(queue.pending.contains_key(&pos));
        mirror.settle();
        assert_eq!(mirror.leaf_color(pos), [0., 1., 0., 1.]);
        assert_eq!(mirror.leaf_color(other), [1.; 4]);
    }

    /// Late climate cannot hold a geometry edit behind the seasonal budget.
    #[test]
    fn stale_tint_does_not_delay_geometry() {
        let mut mirror = Mirror::new();
        let pos = ChunkPos(IVec3::ZERO);
        mirror.block(pos, BlockId(2));
        mirror.0.update();
        mirror.climate(pos.0.xz());
        // Stop on the first publication, before the next frame can submit a retint.
        let start = Instant::now();
        loop {
            mirror.0.update();
            let queue = mirror.0.world().resource::<MeshQueue>();
            if queue.entities.contains_key(&pos) {
                assert!(queue.pending[&pos].tint_only);
                assert!(queue.pending[&pos].task.is_none());
                assert_eq!(mirror.leaf_color(pos), [1.; 4]);
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::yield_now();
        }
        // Water has no tint mask, while the rock fixture tints its top face.
        mirror.block(pos, BlockId(3));
        mirror.0.update();
        let queue = mirror.0.world().resource::<MeshQueue>();
        assert!(!queue.pending[&pos].tint_only);
        assert!(queue.pending[&pos].task.is_some());
        mirror.settle();
        assert!(
            !mirror
                .0
                .world()
                .resource::<MeshQueue>()
                .tinted
                .contains(&pos)
        );
    }

    /// A grid arriving between submission and the first poll must also win.
    #[test]
    fn climate_arriving_during_first_mesh_replaces_neutral_result() {
        let mut mirror = Mirror::new();
        let pos = ChunkPos(IVec3::ZERO);
        mirror.block(pos, BlockId(2));
        mirror.0.update();
        mirror.climate(pos.0.xz());
        mirror.settle();
        assert_eq!(mirror.leaf_color(pos), [0., 1., 0., 1.]);
    }

    /// Preserve fractional eye offsets that would disappear in absolute f32 space.
    #[test]
    fn relative_is_exact_far_from_origin() {
        let origin = RenderOrigin(IVec3::new(
            29_000_000,
            ClimateClock::SEA_LEVEL,
            -29_000_000,
        ));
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
            DVec3::new(-513.25, f64::from(ClimateClock::SEA_LEVEL), 35.5);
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
            .add_systems(Update, Motion::follow.in_set(ClientSet::Present));
        mirror.0.world_mut().resource_mut::<Motion>().pose.position =
            DVec3::new(29_000_001.5, f64::from(ClimateClock::SEA_LEVEL), -0.5);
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

    /// A roof edit changes one cell, while replacement and unload affect only its grid.
    #[test]
    fn heightmap_invalidated_only_for_edited_column() {
        use crate::weather::RainHeightmap;
        let Mirror(mut app) = Mirror::new();
        for column in [IVec2::NEG_X, IVec2::ZERO] {
            for pos in ChunkPos::column_layers(column) {
                let block = match pos.0.y {
                    0 => BlockId(1),
                    1 => BlockId(3), // Water must leave the submerged rock as the roof.
                    _ => BlockId::AIR,
                };
                app.world_mut().write_message(ChunkData {
                    pos,
                    storage: ChunkStorage::Uniform(block),
                });
            }
        }
        app.update();
        let pos = voxelith_core::BlockPos(IVec3::new(-1, 90, 0));
        let roofs = |app: &App| {
            [-2, -1, 0]
                .map(|x| app.world().resource::<RainHeightmap>().height(x, 0))
        };
        assert_eq!(roofs(&app), [Some(31); 3]);
        // Bypass notifications for the two controls. An accidental broader
        // rescan would pick up these hidden changes and report 90 instead of 31.
        for x in [-2, 0] {
            let control = voxelith_core::BlockPos(pos.0.with_x(x));
            let mut chunks = app.world_mut().resource_mut::<ClientChunks>();
            Arc::make_mut(chunks.0.get_mut(&control.chunk()).unwrap())
                .set(control.local(), BlockId(1));
        }
        app.world_mut().write_message(BlockChanged {
            pos,
            block: BlockId(2),
        });
        app.update();
        assert_eq!(roofs(&app), [Some(31), Some(90), Some(31)]);
        app.world_mut().write_message(BlockChanged {
            pos,
            block: BlockId::AIR,
        });
        app.update();
        assert_eq!(roofs(&app), [Some(31); 3]);
        app.world_mut().write_message(ChunkData {
            pos: pos.chunk(),
            storage: ChunkStorage::Uniform(BlockId(1)),
        });
        app.update();
        assert_eq!(roofs(&app), [Some(95), Some(95), Some(31)]);
        app.world_mut()
            .write_message(ChunkUnload { pos: pos.chunk() });
        app.update();
        assert_eq!(roofs(&app), [None, None, Some(31)]);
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
