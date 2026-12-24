use super::{RenderOrigin, Terrain};
use crate::{
    ClientContent,
    atlas::BlockTables,
    chunks::{ChunkChanges, ClientChunks, WorldBounds},
    climate::{ClientClimate, ClientClock},
    light::ClientLight,
    player::Motion,
};
use bevy::{
    ecs::system::SystemParam,
    platform::collections::HashMap,
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};
use std::sync::Arc;
use typed_builder::TypedBuilder;
use voxelith_climate::GameTime;
use voxelith_core::{ChunkPos, RenderLayer};
use voxelith_mesh::{ChunkMeshes, ColumnTints, MeshInput};

/// Read everything that a mesh depends on when submitting and validating jobs.
#[derive(SystemParam)]
pub(super) struct MeshScene<'w> {
    chunks: Res<'w, ClientChunks>,
    light: Res<'w, ClientLight>,
    climate: ResMut<'w, ClientClimate>,
    clock: Res<'w, ClientClock>,
    // Borrow the same negotiated registry used for item prediction.
    content: Res<'w, ClientContent>,
}

impl MeshScene<'_> {
    /// Sample the season once per bucket, so nearby frames share their tints.
    fn midpoint(&self) -> GameTime {
        self.clock
            .now()
            .bucket_midpoint(self.climate.fields.calendar())
    }

    /// Resolve tints lazily only for a submission or a completed tinted mesh.
    fn tints(&mut self, pos: ChunkPos, midpoint: GameTime) -> Arc<ColumnTints> {
        self.climate
            .column_tints(pos.0.xz(), midpoint, &self.content.0.blocks)
    }
}

/// Limit the work of one frame and fix the instant that colors it.
struct MeshFrame {
    submits: usize,
    publishes: usize,
    midpoint: GameTime,
}

/// What decides whether a finished mesh still suits the season and the distance.
#[derive(Clone, Copy, Default)]
struct MeshTraits {
    /// Some of the colors follow the season.
    tinted: bool,
    /// Something here looks different from afar.
    varies: bool,
    /// Plants and leaves show only half of their cards or nothing at all.
    distant: bool,
}

/// Only populated layers need a render asset when the snapshot is accepted.
struct PreparedMeshes {
    layers: [Option<Mesh>; RenderLayer::ALL.len()],
    traits: MeshTraits,
}

impl PreparedMeshes {
    /// Pack UVs and indices on the worker while it owns the mesher's buffers.
    fn new(meshes: ChunkMeshes, distant: bool) -> Self {
        Self {
            traits: MeshTraits {
                tinted: meshes.tinted(),
                varies: meshes.varies(),
                distant,
            },
            layers: meshes.0.map(|data| {
                (!data.indices.is_empty()).then(|| Terrain::mesh(data))
            }),
        }
    }
}

/// Return the exact snapshot alongside the geometry to detect climate races.
type MeshTask = Task<(u64, Arc<ColumnTints>, PreparedMeshes)>;

#[derive(Default)]
struct PendingMesh {
    revision: u64,
    // A revision covers all layers so stale results are dropped together.
    task: Option<MeshTask>,
    /// Only the season or the distance changed, so the work can wait for others.
    cosmetic: bool,
}

impl PendingMesh {
    // Geometry invalidations always take priority over a queued refresh.
    const REFRESH: Self = Self {
        revision: 0,
        task: None,
        cosmetic: true,
    };

    /// Move immutable snapshots into a worker without retaining ECS borrows.
    fn submit(
        &mut self,
        scene: &MeshScene<'_>,
        pos: ChunkPos,
        tables: Arc<BlockTables>,
        tints: Arc<ColumnTints>,
        distant: bool,
    ) {
        let revision = self.revision;
        // Corner samples cross edges and corners as well as face boundaries.
        let neighborhood = MeshInput::neighborhood(pos);
        let chunks = neighborhood.map(|neighbor| {
            Some(Arc::clone(&scene.chunks.snapshot(neighbor)?.storage))
        });
        // Only the center chunk shows what stands in its snow and water.
        let center = scene.chunks.snapshot(pos);
        let inner = center.map(|cells| Arc::clone(&cells.inner));
        // Share both immutable neighborhoods in the same slot order.
        let levels = neighborhood
            .map(|neighbor| scene.light.levels.chunk(neighbor).map(Arc::clone));
        self.task = Some(AsyncComputeTaskPool::get().spawn(async move {
            // All borrows stay inside the worker's immutable snapshots.
            let data = MeshInput::builder()
                .chunks(chunks.each_ref().map(Option::as_deref))
                .inner(inner.as_deref())
                .light(levels.each_ref().map(Option::as_deref))
                .blocks(&tables.blocks)
                .tints(&tints)
                .distant(distant)
                .build()
                .mesh_at(pos);
            // Only asset insertion and entity updates need the main thread.
            (revision, tints, PreparedMeshes::new(data, distant))
        }));
    }

    /// Take a finished mesh with its tints, unless the chunk has changed since.
    fn poll(&mut self) -> Option<(Arc<ColumnTints>, PreparedMeshes)> {
        let (revision, tints, data) = check_ready(self.task.as_mut()?)?;
        self.task = None;
        (revision == self.revision).then_some((tints, data))
    }
}

/// What a chunk shows until it empties or leaves the subscription.
#[derive(Default)]
struct PublishedChunk {
    /// Each mesh asset stays alive until its layer disappears.
    layers: [Option<(Entity, Handle<Mesh>)>; RenderLayer::ALL.len()],
    traits: MeshTraits,
}

impl PublishedChunk {
    /// Release every live layer.
    fn despawn(self, commands: &mut Commands<'_, '_>) {
        for (entity, _) in self.layers.into_iter().flatten() {
            commands.entity(entity).despawn();
        }
    }
}

/// Keep asset updates separate from scheduling and validating jobs.
#[derive(SystemParam)]
pub(super) struct MeshPublisher<'w, 's> {
    commands: Commands<'w, 's>,
    terrain: Res<'w, Terrain>,
    origin: Res<'w, RenderOrigin>,
    meshes: ResMut<'w, Assets<Mesh>>,
}

impl MeshPublisher<'_, '_> {
    /// Replace all layers of an accepted snapshot while retaining live handles.
    fn publish(
        &mut self,
        published: &mut HashMap<ChunkPos, PublishedChunk>,
        pos: ChunkPos,
        data: PreparedMeshes,
    ) {
        // Empty chunks must not retain a map entry or allocate layer slots, unless
        // only the distance hides their plants.
        if data.layers.iter().all(Option::is_none) && !data.traits.varies {
            if let Some(chunk) = published.remove(&pos) {
                chunk.despawn(&mut self.commands);
            }
            return;
        }
        let chunk = published.entry(pos).or_default();
        chunk.traits = data.traits;
        for ((layer, mesh), slot) in RenderLayer::ALL
            .into_iter()
            .zip(data.layers)
            .zip(&mut chunk.layers)
        {
            // A missing mesh retires only this layer of a nonempty chunk.
            let Some(mesh) = mesh else {
                if let Some((entity, _)) = slot.take() {
                    self.commands.entity(entity).despawn();
                }
                continue;
            };
            if let Some((_, handle)) = slot {
                // RENDER_WORLD may already have consumed the CPU copy. Reinsert
                // by ID so Bevy updates the asset without replacing Mesh3d.
                self.meshes
                    .insert(handle.id(), mesh)
                    .expect("live mesh handle");
            } else {
                let handle = self.meshes.add(mesh);
                let entity = self.terrain.spawn(
                    &mut self.commands,
                    &self.origin,
                    pos.origin(),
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
    #[builder(default, setter(skip))]
    pending: HashMap<ChunkPos, PendingMesh>,
    #[builder(default, setter(skip))]
    published: HashMap<ChunkPos, PublishedChunk>,
    // Hitches cannot be noticed until the initial terrain is complete.
    #[builder(default = true, setter(skip))]
    loading: bool,
    #[builder(default, setter(skip))]
    bucket: Option<u8>,
    // The player's chunk orders the work and decides how much detail plants show.
    #[builder(default = ChunkPos(IVec3::ZERO), setter(skip))]
    center: ChunkPos,
    // Reuse the allocation while sharing one lighting check across twelve layers.
    #[builder(default, setter(skip))]
    readiness: HashMap<IVec2, bool>,
}

impl MeshQueue {
    // Spread a streamed row of columns over several frames. Uploading a mesh
    // costs more than submitting its job because Bevy also extracts it.
    const SUBMIT_BUDGET: usize = 64;
    const PUBLISH_BUDGET: usize = 32;
    // Beyond this many chunks plants and leaves lose half of their cards, and plants
    // under water all of them.
    const DETAIL_RADIUS: i32 = 5;

    /// Refresh published layers only. Outstanding jobs check their own snapshots.
    fn refresh_column(&mut self, column: IVec2) {
        for pos in ChunkPos::column_layers(column) {
            let shown = self.published.get(&pos);
            if shown.is_some_and(|chunk| chunk.traits.tinted) {
                self.pending.entry(pos).or_insert(PendingMesh::REFRESH);
            }
        }
    }

    /// Coalesce repeated invalidations until the current worker finishes.
    fn invalidate(&mut self, pos: ChunkPos) {
        // A geometry change must not wait behind cosmetic refreshes.
        let job = self.pending.entry(pos).or_default();
        job.revision += 1;
        job.cosmetic = false;
    }

    /// Drop any stale job and release all visible layers on unload.
    fn retire(&mut self, pos: ChunkPos, commands: &mut Commands<'_, '_>) {
        self.pending.remove(&pos);
        if let Some(chunk) = self.published.remove(&pos) {
            chunk.despawn(commands);
        }
    }

    /// Decide whether a chunk lies too far away for all of its cards.
    ///
    /// A chunk that has lost cards gets them back one step closer, so that walking
    /// to and fro between two chunks does not mesh others again and again.
    fn is_distant(&self, pos: ChunkPos) -> bool {
        let shown = self.published.get(&pos);
        let thinned = shown.is_some_and(|chunk| chunk.traits.distant);
        let radius = Self::DETAIL_RADIUS - i32::from(thinned);
        pos.0.distance_squared(self.center.0) > radius * radius
    }

    /// Check whether published plants or leaves no longer suit their distance.
    fn is_outdated(&self, pos: ChunkPos) -> bool {
        self.published.get(&pos).is_some_and(|chunk| {
            let MeshTraits {
                varies, distant, ..
            } = chunk.traits;
            varies && distant != self.is_distant(pos)
        })
    }

    /// Refresh the plants and leaves that the player approaches or leaves behind.
    fn follow(&mut self, center: ChunkPos) {
        if self.center == center {
            return;
        }
        self.center = center;
        for &pos in self.published.keys() {
            if self.is_outdated(pos) {
                self.pending.entry(pos).or_insert(PendingMesh::REFRESH);
            }
        }
    }

    /// Retint published geometry only when the seasonal sample advances.
    fn retint_bucket(&mut self, next: u8) {
        if self.bucket == Some(next) {
            return;
        }
        self.bucket = Some(next);
        for (&pos, chunk) in &self.published {
            if chunk.traits.tinted {
                self.pending.entry(pos).or_insert(PendingMesh::REFRESH);
            }
        }
    }

    /// Retire last so a same-frame edit cannot resurrect an unloaded chunk.
    fn apply_changes(
        &mut self,
        changes: &mut ChunkChanges,
        commands: &mut Commands<'_, '_>,
    ) {
        for column in changes.retint.drain() {
            self.refresh_column(column);
        }
        for pos in changes.dirty.drain() {
            self.invalidate(pos);
        }
        for pos in changes.retired.drain() {
            self.retire(pos, commands);
        }
    }

    /// Poll only outstanding jobs and publish meshes from the latest revision.
    pub(super) fn update(
        mut changes: ResMut<'_, ChunkChanges>,
        bounds: Res<'_, WorldBounds>,
        motion: Res<'_, Motion>,
        mut queue: ResMut<'_, Self>,
        mut scene: MeshScene<'_>,
        mut publisher: MeshPublisher<'_, '_>,
    ) {
        queue.apply_changes(&mut changes, &mut publisher.commands);
        let midpoint = scene.midpoint();
        queue.retint_bucket(
            midpoint.season_bucket(scene.climate.fields.calendar()),
        );
        queue.readiness.clear();
        let mut frame = queue.frame(midpoint);
        queue.follow(motion.chunk());
        for pos in queue.nearest() {
            queue.advance(pos, &mut scene, &mut frame, &mut publisher);
        }
        queue.finish_loading(&scene, &bounds);
    }

    /// Fill the first view at once, then keep every frame short.
    fn frame(&self, midpoint: GameTime) -> MeshFrame {
        let (submits, publishes) = if self.loading {
            (usize::MAX, usize::MAX)
        } else {
            (Self::SUBMIT_BUDGET, Self::PUBLISH_BUDGET)
        };
        MeshFrame {
            submits,
            publishes,
            midpoint,
        }
    }

    /// Order geometry from the player outwards, so streaming cannot delay an edit.
    fn nearest(&self) -> Vec<ChunkPos> {
        let mut order: Vec<_> = self
            .pending
            .iter()
            .map(|(&pos, job)| {
                (job.cosmetic, pos.0.distance_squared(self.center.0), pos)
            })
            .collect();
        order.sort_unstable_by_key(|&(late, distance, _)| (late, distance));
        order.into_iter().map(|(_, _, pos)| pos).collect()
    }

    /// Move one pending mesh as far as its inputs and the frame's budget allow.
    fn advance(
        &mut self,
        pos: ChunkPos,
        scene: &mut MeshScene<'_>,
        frame: &mut MeshFrame,
        publisher: &mut MeshPublisher<'_, '_>,
    ) {
        let distant = self.is_distant(pos);
        let Some(job) = self.pending.get_mut(&pos) else {
            return;
        };
        // Drop stale workers as well as new requests. Lighting a column
        // invalidates all of its layers again when they become meshable.
        let column = pos.0.xz();
        if !scene.light.levels.is_lit(column) {
            self.pending.remove(&pos);
            return;
        }
        let ready = self
            .readiness
            .entry(column)
            .or_insert_with(|| scene.light.column_ready(&scene.chunks, column));
        if !*ready {
            // Keep the request in case a waiting neighbour loses a layer
            // before lighting and therefore never emits LightChanges.
            job.task = None;
            return;
        }
        // Leave finished work in its task until a later frame can upload it.
        if frame.publishes == 0 && job.task.is_some() {
            return;
        }
        let Some((tints, data)) = job.poll() else {
            // Charge actual submissions, including rescheduled stale workers.
            if job.task.is_none() && frame.submits > 0 {
                frame.submits -= 1;
                let tints = scene.tints(pos, frame.midpoint);
                let tables = Arc::clone(&self.tables);
                job.submit(scene, pos, tables, tints, distant);
            }
            return;
        };
        self.pending.remove(&pos);
        frame.publishes -= 1;
        let recolor = data.traits.tinted
            && !Arc::ptr_eq(&tints, &scene.tints(pos, frame.midpoint));
        publisher.publish(&mut self.published, pos, data);
        // The season or the player may have moved on while the worker was busy.
        // Another refresh follows without holding this geometry back.
        if recolor || self.is_outdated(pos) {
            self.pending.insert(pos, PendingMesh::REFRESH);
        }
    }

    /// Start limiting frames once the current view is complete.
    fn finish_loading(&mut self, scene: &MeshScene<'_>, bounds: &WorldBounds) {
        // Read the current view, because a smaller one may never send the rest.
        if self.loading
            && self.pending.is_empty()
            && scene.light.idle()
            && bounds
                .columns(self.center.0.xz())
                .all(|column| scene.chunks.started(column))
        {
            tracing::info!(
                "loaded {} chunks ({} nonempty chunks)",
                scene.chunks.0.len(),
                self.published.len()
            );
            self.loading = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{render::TerrainMaterial, tests::Harness};
    use bevy::ecs::system::RunSystemOnce;
    use std::time::{Duration, Instant};
    use voxelith_core::{BlockId, ChunkStorage, LocalIndex};
    use voxelith_protocol::{
        BlockChanged, ChunkUnload, TerrainEvent, TimeSync,
    };

    // Keep assertions about worker state and layer slots inside the library.
    impl Harness {
        /// Check the published tint of cutout leaves or, without any, of plants.
        pub(crate) fn leaf_color(&self, pos: ChunkPos) -> [f32; 4] {
            let world = self.0.world();
            let layers = world.resource::<MeshQueue>().layers(pos);
            let (_, handle) = [RenderLayer::Cutout, RenderLayer::Foliage]
                .into_iter()
                .find_map(|layer| layers[layer as usize].as_ref())
                .unwrap();
            let mesh = world.resource::<Assets<Mesh>>().get(handle).unwrap();
            // Mirror the vertex stage so the test observes the uploaded channel order.
            let color = Terrain::unpack(mesh).colors[0];
            let [r, g, b] = color.into();
            [r, g, b, 1.]
        }

        /// Read the mesh that one layer of a published chunk shows.
        pub(crate) fn chunk_mesh(
            &self,
            pos: ChunkPos,
            layer: RenderLayer,
        ) -> &Mesh {
            let layers = self.0.world().resource::<MeshQueue>().layers(pos);
            let (entity, _) =
                layers[layer as usize].as_ref().expect("published layer");
            self.layer_mesh(*entity)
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
        pub(crate) fn settle(&mut self) {
            let start = Instant::now();
            loop {
                self.0.update();
                let world = self.0.world();
                if world.resource::<ClientLight>().idle()
                    && world.resource::<MeshQueue>().pending.is_empty()
                {
                    return;
                }
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::yield_now();
            }
        }
    }

    impl MeshQueue {
        /// Expose the job state to mirror tests without opening production internals.
        pub(crate) fn job(&self, pos: ChunkPos) -> Option<(u64, bool)> {
            self.pending
                .get(&pos)
                .map(|job| (job.revision, job.task.is_some()))
        }

        /// Check that no layer is awaiting either submission or publication.
        pub(crate) fn idle(&self) -> bool {
            self.pending.is_empty()
        }

        /// Observe published layers from lighting and origin tests.
        pub(crate) fn layers(
            &self,
            pos: ChunkPos,
        ) -> &[Option<(Entity, Handle<Mesh>)>] {
            &self.published[&pos].layers
        }

        /// Count nonempty chunks after seam or unload notifications.
        pub(crate) fn published(&self) -> usize {
            self.published.len()
        }

        /// Confirm the seasonal fixture actually has a visible tint mask.
        pub(crate) fn tinted(&self, pos: ChunkPos) -> bool {
            self.published
                .get(&pos)
                .is_some_and(|chunk| chunk.traits.tinted)
        }
    }

    /// A bucket transition skips untinted fixture water, retired chunks and removed leaves.
    #[test]
    fn bucket_change_remeshes_only_tinted_chunks() {
        let mut mirror = Harness::new();
        let [leaf, water, removed, retired] =
            [0, 2, 4, 6].map(|x| ChunkPos(IVec3::X * x));
        for pos in [leaf, removed, retired] {
            mirror.block(pos, BlockId(2));
        }
        mirror.block(water, BlockId(3));
        // Keep this leaf below the tropical threshold so a bucket changes its color.
        let climate = Harness::climate_of(leaf.0.xz(), 10, 0, 0);
        mirror
            .0
            .world_mut()
            .write_message(TerrainEvent::Climate(climate));
        mirror.settle();
        let spring = mirror.leaf_color(leaf);
        mirror.block(removed, BlockId(3));
        mirror
            .0
            .world_mut()
            .write_message(TerrainEvent::Unload(ChunkUnload { pos: retired }));
        mirror.settle();
        mirror.change_bucket();
        let queue = mirror.0.world().resource::<MeshQueue>();
        assert_eq!(queue.pending.len(), 1);
        assert!(queue.pending[&leaf].task.is_some());
        mirror.settle();
        assert_ne!(mirror.leaf_color(leaf), spring);
    }

    /// Plants that only the distance hides send their chunk back to the workers.
    #[test]
    fn hidden_plants_return_when_the_player_approaches() {
        let mut mirror = Harness::new();
        let [grass, bare] = [9, 10].map(|x| ChunkPos(IVec3::X * x));
        for (pos, varies) in [(grass, true), (bare, false)] {
            let publish =
                move |mut queue: ResMut<'_, MeshQueue>,
                      mut publisher: MeshPublisher<'_, '_>| {
                    let data = PreparedMeshes {
                        layers: std::array::from_fn(|_| None),
                        traits: MeshTraits {
                            varies,
                            distant: true,
                            ..Default::default()
                        },
                    };
                    publisher.publish(&mut queue.published, pos, data);
                };
            mirror.0.world_mut().run_system_once(publish).unwrap();
        }
        let mut queue = mirror.0.world_mut().resource_mut::<MeshQueue>();
        assert!(queue.published.keys().eq([&grass]));
        for (x, waiting) in [(4, false), (5, true)] {
            queue.follow(ChunkPos(IVec3::X * x));
            assert_eq!(queue.pending.contains_key(&grass), waiting, "{x}");
        }
    }

    /// Loading ends for the view the server confirms, even one that shrank meanwhile.
    #[test]
    fn loading_ends_after_the_view_shrinks() {
        let mut mirror = Harness::new();
        mirror
            .0
            .world_mut()
            .resource_mut::<WorldBounds>()
            .view_radius = 4;
        for x in -1..=1 {
            for z in -1..=1 {
                mirror.block(ChunkPos(IVec3::new(x, 0, z)), BlockId(1));
            }
        }
        mirror.settle();
        assert!(mirror.0.world().resource::<MeshQueue>().loading);
        mirror
            .0
            .world_mut()
            .write_message(voxelith_protocol::ViewDistanceConfirmed(1));
        mirror.0.update();
        assert!(!mirror.0.world().resource::<MeshQueue>().loading);
    }

    /// Count real worker submissions separately from queued seasonal work.
    #[test]
    fn remesh_rate_limited_to_64_per_frame() {
        let mut mirror = Harness::new();
        for x in 0..(2 * MeshQueue::SUBMIT_BUDGET + 2) as i32 {
            mirror.block(ChunkPos(IVec3::X * x), BlockId(2));
        }
        mirror.settle();
        mirror.0.world_mut().resource_mut::<MeshQueue>().loading = false;
        mirror.change_bucket();
        for waiting in [MeshQueue::SUBMIT_BUDGET + 2, 2, 0] {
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
        let mut mirror = Harness::new();
        let pos = ChunkPos(IVec3::new(-1, 5, 3));
        let other = ChunkPos(IVec3::ZERO);
        mirror.block(pos, BlockId(2));
        mirror.block(other, BlockId(2));
        mirror.settle();
        assert_eq!(mirror.leaf_color(pos), [1.; 4]);
        mirror.send_climate(pos.0.xz());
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
        let mut mirror = Harness::new();
        let pos = ChunkPos(IVec3::ZERO);
        mirror.block(pos, BlockId(2));
        // Submit the first job before its tints arrive.
        mirror.light(pos.0.xz());
        mirror.send_climate(pos.0.xz());
        // Stop on the first publication, before the next frame can submit a retint.
        let start = Instant::now();
        loop {
            mirror.0.update();
            let queue = mirror.0.world().resource::<MeshQueue>();
            if queue.published.contains_key(&pos) {
                assert!(queue.pending[&pos].cosmetic);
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
        mirror.light(pos.0.xz());
        let queue = mirror.0.world().resource::<MeshQueue>();
        assert!(!queue.pending[&pos].cosmetic);
        assert!(queue.pending[&pos].task.is_some());
        mirror.settle();
        assert!(!mirror.0.world().resource::<MeshQueue>().tinted(pos));
    }

    /// Each visible layer owns one entity, with glass and water sharing only their atlas.
    #[test]
    fn layer_entities_follow_edits_and_unload() {
        let mut mirror = Harness::new();
        let pos = ChunkPos(IVec3::ZERO);
        mirror.fill_air_except(pos);
        let mut storage = ChunkStorage::Uniform(BlockId::AIR);
        // Stay off the borders, whose missing neighbours would hide outward faces.
        let cell = |id: u8| LocalIndex::new(id, 1, 1);
        for id in 1..=4 {
            storage.set(cell(id), BlockId(id.into()));
        }
        mirror.send_layer(pos, storage);
        mirror.settle();
        let world = mirror.0.world();
        let queue = world.resource::<MeshQueue>();
        assert_eq!(queue.published(), 1);
        let layers = queue.layers(pos).to_vec();
        let materials = world.resource::<Assets<TerrainMaterial>>();
        let mut atlas = None;
        let mut glass_material = None;
        for (layer, mode) in [
            (RenderLayer::Opaque, AlphaMode::Opaque),
            (RenderLayer::Cutout, AlphaMode::Mask(0.5)),
            (RenderLayer::Translucent, AlphaMode::Multiply),
        ] {
            let (entity, _) = layers[layer as usize].as_ref().unwrap();
            let entity = *entity;
            assert!(world.get::<Mesh3d>(entity).is_some());
            let handle = world
                .get::<MeshMaterial3d<TerrainMaterial>>(entity)
                .unwrap();
            let material = &materials.get(&handle.0).unwrap().base;
            assert!(material.unlit);
            assert_eq!(material.alpha_mode, mode);
            let texture = material.base_color_texture.as_ref().unwrap().id();
            if layer == RenderLayer::Translucent {
                glass_material = Some((handle.0.id(), texture));
            } else {
                assert_eq!(*atlas.get_or_insert(texture), texture);
            }
        }

        let [rock, leaves, glass, water] = [
            RenderLayer::Opaque,
            RenderLayer::Cutout,
            RenderLayer::Translucent,
            RenderLayer::Fluid,
        ]
        .map(|layer| layers[layer as usize].as_ref().unwrap().0);
        let handle =
            world.get::<MeshMaterial3d<TerrainMaterial>>(water).unwrap();
        // Binding the same material would make water multiply the scene too.
        let (glass_id, glass_texture) = glass_material.unwrap();
        assert_ne!(handle.0.id(), glass_id);
        let fluid = &materials.get(&handle.0).unwrap().base;
        assert!(fluid.unlit && fluid.double_sided);
        assert_eq!(fluid.alpha_mode, AlphaMode::Blend);
        assert_eq!(fluid.cull_mode, None);
        assert_eq!(
            fluid.base_color_texture.as_ref().unwrap().id(),
            glass_texture
        );
        assert_ne!(glass_texture, atlas.unwrap());
        mirror
            .0
            .world_mut()
            .write_message(TerrainEvent::Edit(BlockChanged {
                // Grow the opaque layer while removing the only cutout.
                pos: pos.block(cell(2)),
                cell: BlockId(1).into(),
            }));
        mirror.settle();
        let world = mirror.0.world();
        assert!(world.get_entity(leaves).is_err());
        // Surviving layers retain both their entities and their original asset IDs.
        let updated = world.resource::<MeshQueue>().layers(pos);
        assert!(updated[RenderLayer::Cutout as usize].is_none());
        for layer in [
            RenderLayer::Opaque,
            RenderLayer::Translucent,
            RenderLayer::Fluid,
        ] {
            let i = layer as usize;
            assert_eq!(updated[i], layers[i]);
            let (entity, handle) = updated[i].as_ref().unwrap();
            assert_eq!(&world.get::<Mesh3d>(*entity).unwrap().0, handle);
            let mesh = world.resource::<Assets<Mesh>>().get(handle).unwrap();
            // Every terrain shader invocation requires both light channels, even without normals.
            assert_eq!(mesh.attributes().count(), 1);
            assert!(mesh.contains_attribute(Terrain::VERTEX));
            // Two adjacent rocks expose ten faces and hide one side of the water.
            let faces = match layer {
                RenderLayer::Opaque => 10,
                RenderLayer::Fluid => 5,
                _ => 6,
            };
            assert_eq!(mesh.count_vertices(), faces * 4);
        }

        mirror
            .0
            .world_mut()
            .write_message(TerrainEvent::Unload(ChunkUnload { pos }));
        mirror.0.update();
        let world = mirror.0.world();
        assert!(world.get_entity(rock).is_err());
        assert!(world.get_entity(water).is_err());
        assert!(world.get_entity(glass).is_err());
        assert_eq!(world.resource::<MeshQueue>().published(), 0);
    }

    /// A wall toward a missing column appears once air arrives, and unloading costs no remesh.
    #[test]
    fn boundary_faces_follow_neighbour_columns() {
        let mut mirror = Harness::new();
        let pos = ChunkPos(IVec3::ZERO);
        let east = ChunkPos(IVec3::X);
        let mut storage = ChunkStorage::Uniform(BlockId::AIR);
        storage.set(LocalIndex::new(31, 7, 9), BlockId(1));
        mirror.fill_air_except(pos);
        mirror.send_layer(pos, storage);
        let faces = |mirror: &mut Harness| {
            mirror.settle();
            mirror.chunk_mesh(pos, RenderLayer::Opaque).count_vertices() / 4
        };
        assert_eq!(faces(&mut mirror), 5);
        mirror.send_layer(east, ChunkStorage::Uniform(BlockId::AIR));
        mirror.fill_air_except(east);
        assert_eq!(faces(&mut mirror), 6);
        for pos in ChunkPos::column_layers(east.0.xz()) {
            mirror
                .0
                .world_mut()
                .write_message(TerrainEvent::Unload(ChunkUnload { pos }));
        }
        mirror.0.update();
        assert!(mirror.0.world().resource::<MeshQueue>().idle());
        assert_eq!(faces(&mut mirror), 6);
    }

    /// A burst of finished meshes uploads the nearest ones first and defers the rest.
    #[test]
    fn publish_budget_prefers_nearest_chunks() {
        const WAITING: usize = 8;
        let mut mirror = Harness::new();
        let chunks = (0..(MeshQueue::PUBLISH_BUDGET + WAITING) as i32)
            .map(|x| ChunkPos(IVec3::X * x));
        for pos in chunks.clone() {
            mirror.block(pos, BlockId(1));
        }
        mirror.settle();
        mirror.0.world_mut().resource_mut::<MeshQueue>().loading = false;
        // Interior edits invalidate exactly one chunk each in the same frame.
        for pos in chunks {
            mirror.0.world_mut().write_message(TerrainEvent::Edit(
                BlockChanged {
                    pos: pos.block(LocalIndex::new(9, 9, 9)),
                    cell: BlockId(1).into(),
                },
            ));
        }
        mirror.0.update();
        let start = Instant::now();
        while !mirror
            .0
            .world()
            .resource::<MeshQueue>()
            .pending
            .values()
            .all(|job| job.task.as_ref().is_some_and(Task::is_finished))
        {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::yield_now();
        }
        mirror.0.update();
        let pending = &mirror.0.world().resource::<MeshQueue>().pending;
        assert_eq!(pending.len(), WAITING);
        // The player stands near the first chunk, so only the far end waits.
        assert!(
            pending
                .keys()
                .all(|pos| pos.0.x >= MeshQueue::PUBLISH_BUDGET as i32)
        );
        mirror.settle();
    }

    /// Plants thin out behind the player and fill up again on the way back, with one
    /// chunk of slack in between.
    #[test]
    fn plants_follow_the_distance_of_their_chunk() {
        let mut mirror = Harness::vegetation();
        let chunk = ChunkPos(IVec3::ZERO);
        mirror.block(chunk, BlockId(2));
        let radius = MeshQueue::DETAIL_RADIUS;
        let mut cards = |x: i32| {
            let feet = ChunkPos(IVec3::X * x).origin().0.as_dvec3() + 16.;
            mirror.0.world_mut().resource_mut::<Motion>().pose.position = feet;
            mirror.settle();
            mirror
                .chunk_mesh(chunk, RenderLayer::Foliage)
                .count_vertices()
                / 4
        };
        let all = cards(0);
        assert_eq!(cards(radius), all);
        assert_eq!(cards(radius + 1), all / 2);
        assert_eq!(cards(radius), all / 2);
        assert_eq!(cards(radius - 1), all);
    }

    /// Replacing a snapshot before polling must discard its mesh, even if already ready.
    #[test]
    fn stale_mesh_is_discarded_and_unload_retires_the_entity() {
        let mut mirror = Harness::new();
        let pos = ChunkPos(IVec3::ZERO);
        mirror.fill_air_except(pos);
        mirror.send_layer(pos, ChunkStorage::Uniform(BlockId(1)));
        mirror.0.update();
        mirror.send_layer(pos, ChunkStorage::Uniform(BlockId::AIR));
        mirror.settle();
        assert_eq!(mirror.0.world().resource::<MeshQueue>().published(), 0);

        mirror
            .0
            .world_mut()
            .write_message(TerrainEvent::Edit(BlockChanged {
                pos: pos.origin(),
                cell: BlockId(1).into(),
            }));
        mirror.settle();
        // A single opaque block must not allocate any transparent layer.
        let queue = mirror.0.world().resource::<MeshQueue>();
        assert_eq!(queue.published(), 1);
        let entity = queue.layers(pos)[RenderLayer::Opaque as usize]
            .as_ref()
            .unwrap()
            .0;
        assert!(mirror.0.world().get::<Mesh3d>(entity).is_some());
        mirror
            .0
            .world_mut()
            .write_message(TerrainEvent::Unload(ChunkUnload { pos }));
        mirror.0.update();
        assert!(mirror.0.world().get_entity(entity).is_err());
        // A partial unload retires this entity but keeps the other air layers.
        assert!(
            !mirror
                .0
                .world()
                .resource::<ClientChunks>()
                .0
                .contains_key(&pos)
        );
        assert!(
            !mirror
                .0
                .world()
                .resource::<ClientLight>()
                .levels
                .is_lit(pos.0.xz())
        );
        assert_eq!(mirror.0.world().resource::<MeshQueue>().published(), 0);
    }
}
