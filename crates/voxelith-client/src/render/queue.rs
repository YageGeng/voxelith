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
use std::{cmp::Reverse, collections::BinaryHeap, sync::Arc};
use typed_builder::TypedBuilder;
use voxelith_climate::GameTime;
use voxelith_core::{ChunkPos, ColumnPos, Face, RenderLayer};
use voxelith_mesh::{ChunkMeshes, ColumnTints, MeshBlock, MeshInput};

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
        self.climate.column_tints(
            pos.column(),
            midpoint,
            &self.content.0.blocks,
        )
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
type MeshTask = Task<(Arc<ColumnTints>, PreparedMeshes)>;

/// A request for a new mesh.
#[derive(Clone, Copy, Default)]
struct MeshRequest {
    // A revision covers all layers so stale results are dropped together.
    revision: u64,
    /// Only the season or the distance changed, so the work can wait for others.
    cosmetic: bool,
}

/// A worker on one chunk with the request that it answers.
struct RunningMesh {
    request: MeshRequest,
    task: MeshTask,
}

impl RunningMesh {
    /// Move immutable snapshots into a worker without retaining ECS borrows.
    fn spawn(
        request: MeshRequest,
        scene: &MeshScene<'_>,
        pos: ChunkPos,
        tables: Arc<BlockTables>,
        tints: Arc<ColumnTints>,
        distant: bool,
    ) -> Self {
        // Corner samples cross edges and corners as well as face boundaries.
        let neighborhood = MeshInput::neighborhood(pos);
        let chunks = neighborhood.map(|neighbor| {
            // The sides towards a damaged layer show like those towards air.
            Some(Arc::clone(&scene.chunks.0.get(&neighbor)?.storage))
        });
        // Only the center chunk shows what stands in its snow and water.
        let center = scene.chunks.snapshot(pos);
        let inner = center.map(|cells| Arc::clone(&cells.inner));
        // Share both immutable neighborhoods in the same slot order.
        let levels = neighborhood
            .map(|neighbor| scene.light.levels.chunk(neighbor).map(Arc::clone));
        let task = AsyncComputeTaskPool::get().spawn(async move {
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
            (tints, PreparedMeshes::new(data, distant))
        });
        Self { request, task }
    }
}

/// The place of a chunk in the queue. Geometry goes first, then whatever is nearest.
type Rank = (bool, i64, [i32; 3]);

/// Requests and workers, apart from each other so that no frame looks at both.
#[derive(Default)]
struct MeshJobs {
    // A chunk is in both maps only while its worker answers an outdated request.
    waiting: HashMap<ChunkPos, MeshRequest>,
    running: HashMap<ChunkPos, RunningMesh>,
}

impl MeshJobs {
    /// Coalesce repeated invalidations until the current worker finishes.
    fn invalidate(&mut self, pos: ChunkPos) {
        let current = self.running.get(&pos).map(|job| job.request);
        let request = self
            .waiting
            .entry(pos)
            .or_insert(current.unwrap_or_default());
        request.revision += 1;
        // A geometry change must not wait behind cosmetic refreshes.
        request.cosmetic = false;
    }

    /// Ask for new colors or details. Outstanding jobs check their own snapshots.
    fn refresh(&mut self, pos: ChunkPos) {
        if !self.running.contains_key(&pos) {
            self.waiting.entry(pos).or_insert(MeshRequest {
                revision: 0,
                cosmetic: true,
            });
        }
    }

    /// Drop the request for a chunk together with its worker.
    fn cancel(&mut self, pos: ChunkPos) {
        self.waiting.remove(&pos);
        self.running.remove(&pos);
    }

    /// Stop a worker, but keep asking for its mesh.
    fn postpone(&mut self, pos: ChunkPos) {
        if let Some(job) = self.running.remove(&pos) {
            self.waiting.entry(pos).or_insert(job.request);
        }
    }

    /// Take a finished mesh with its tints, unless the chunk has changed since.
    fn poll(
        &mut self,
        pos: ChunkPos,
    ) -> Option<(Arc<ColumnTints>, PreparedMeshes)> {
        let job = self.running.get_mut(&pos)?;
        let revision = job.request.revision;
        let done = check_ready(&mut job.task)?;
        self.running.remove(&pos);
        let newer = self.waiting.get(&pos).map(|it| it.revision);
        newer.is_none_or(|it| it == revision).then_some(done)
    }

    /// Tell whether every request has been answered.
    fn is_empty(&self) -> bool {
        self.waiting.is_empty() && self.running.is_empty()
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
    jobs: MeshJobs,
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
    readiness: HashMap<ColumnPos, bool>,
}

impl MeshQueue {
    // Spread a streamed row of columns over several frames. Uploading a mesh
    // costs more than submitting its job because Bevy also extracts it.
    const SUBMIT_BUDGET: usize = 64;
    const PUBLISH_BUDGET: usize = 32;
    // A refresh for a new season mixes the colors of its column on the main thread, which
    // takes longer than all the rest of a frame's queue. Nobody sees whether it lasts a
    // few frames or a second.
    const REFRESH_COLUMNS: usize = 8;
    // Beyond this many chunks plants and leaves lose half of their cards, and plants
    // under water all of them.
    const DETAIL_RADIUS: i32 = 5;

    /// Refresh published layers only. Outstanding jobs check their own snapshots.
    fn refresh_column(&mut self, column: ColumnPos) {
        for pos in ChunkPos::column_layers(column) {
            let shown = self.published.get(&pos);
            if shown.is_some_and(|chunk| chunk.traits.tinted) {
                self.jobs.refresh(pos);
            }
        }
    }

    /// Recognize a chunk of solid blocks that others cover on all sides.
    ///
    /// Most of the ground is like that, and its mesh would come out empty. Whatever opens
    /// a view into it invalidates it again: an edit next to it or the light of a neighbour
    /// column. A neighbour that has yet to arrive can still be air.
    fn is_buried(&self, pos: ChunkPos, chunks: &ClientChunks) -> bool {
        let solid = |pos: ChunkPos| {
            chunks.snapshot(pos).is_some_and(|cells| {
                cells.storage.palette().iter().all(|id| {
                    let block = self.tables.blocks.get(usize::from(id.0));
                    block
                        .and_then(Option::as_ref)
                        .is_some_and(MeshBlock::is_solid)
                })
            })
        };
        solid(pos)
            && chunks.snapshot(pos).is_some_and(|it| it.inner.is_empty())
            && Face::ALL.into_iter().all(|face| {
                let next = ChunkPos(pos.0 + face.normal());
                // Nobody ever looks up through the floor of the world.
                (face == Face::Down && !next.in_world()) || solid(next)
            })
    }

    /// Drop any stale job and release all visible layers on unload.
    fn retire(&mut self, pos: ChunkPos, commands: &mut Commands<'_, '_>) {
        self.jobs.cancel(pos);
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
        Self::distance(self.center, pos) > i64::from(radius * radius)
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
                self.jobs.refresh(pos);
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
                self.jobs.refresh(pos);
            }
        }
    }

    /// Retire last so a same-frame edit cannot resurrect an unloaded chunk.
    fn apply_changes(
        &mut self,
        changes: &mut ChunkChanges,
        chunks: &ClientChunks,
        commands: &mut Commands<'_, '_>,
    ) {
        for column in changes.retint.drain() {
            self.refresh_column(column);
        }
        for pos in changes.dirty.drain() {
            // Most of every view is empty sky or solid ground, which has nothing to mesh.
            if chunks.is_air(pos) || self.is_buried(pos, chunks) {
                self.retire(pos, commands);
            } else {
                self.jobs.invalidate(pos);
            }
        }
        for pos in changes.retired.drain() {
            self.retire(pos, commands);
        }
    }

    /// Publish meshes from the latest revision, then hand out the most urgent requests.
    pub(super) fn update(
        mut changes: ResMut<'_, ChunkChanges>,
        bounds: Res<'_, WorldBounds>,
        motion: Res<'_, Motion>,
        mut queue: ResMut<'_, Self>,
        mut scene: MeshScene<'_>,
        mut publisher: MeshPublisher<'_, '_>,
    ) {
        queue.apply_changes(
            &mut changes,
            &scene.chunks,
            &mut publisher.commands,
        );
        let midpoint = scene.midpoint();
        queue.retint_bucket(
            midpoint.season_bucket(scene.climate.fields.calendar()),
        );
        queue.readiness.clear();
        let mut frame = queue.frame(midpoint);
        queue.follow(motion.chunk());
        queue.collect(&mut scene, &mut frame, &mut publisher);
        queue.submit(&mut scene, &frame);
        queue.finish_loading(&scene, &bounds);
    }

    /// Tell whether the first view has been complete once, so that a hitch would show.
    pub(crate) fn playable(&self) -> bool {
        !self.loading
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
    fn rank(center: ChunkPos, pos: ChunkPos, request: &MeshRequest) -> Rank {
        let distance = Self::distance(center, pos);
        (request.cosmetic, distance, pos.0.to_array())
    }

    /// Measure the way between two chunks, squared. Nothing limits how high a player flies,
    /// so the square needs the room.
    fn distance(center: ChunkPos, pos: ChunkPos) -> i64 {
        pos.0.as_i64vec3().distance_squared(center.0.as_i64vec3())
    }

    /// Check that nothing around a lit column is about to change its meshes. `None` drops
    /// the work on an unlit one.
    fn readiness(
        &mut self,
        pos: ChunkPos,
        scene: &MeshScene<'_>,
    ) -> Option<bool> {
        // Lighting a column invalidates all of its layers again when they become meshable.
        let column = pos.column();
        scene.light.levels.is_lit(column).then(|| {
            *self.readiness.entry(column).or_insert_with(|| {
                scene.light.column_ready(&scene.chunks, column)
            })
        })
    }

    /// Publish finished meshes from the nearest on, as far as the frame's budget allows.
    fn collect(
        &mut self,
        scene: &mut MeshScene<'_>,
        frame: &mut MeshFrame,
        publisher: &mut MeshPublisher<'_, '_>,
    ) {
        let mut order: Vec<_> = self
            .jobs
            .running
            .iter()
            .map(|(&pos, job)| {
                // An edit must not wait behind the refresh that it has made useless.
                let newer = self.jobs.waiting.get(&pos);
                Self::rank(self.center, pos, newer.unwrap_or(&job.request))
            })
            .collect();
        order.sort_unstable();
        for (_, _, pos) in order {
            // Leave finished work in its task until a later frame can upload it.
            if frame.publishes == 0 {
                return;
            }
            let pos = ChunkPos(pos.into());
            match self.readiness(pos, scene) {
                None => {
                    self.jobs.cancel(pos);
                    continue;
                },
                // Keep the request in case a waiting neighbour leaves before it is lit
                // and therefore never emits LightChanges.
                Some(false) => {
                    self.jobs.postpone(pos);
                    continue;
                },
                Some(true) => {},
            }
            let Some((tints, data)) = self.jobs.poll(pos) else {
                continue;
            };
            frame.publishes -= 1;
            let recolor = data.traits.tinted
                && !Arc::ptr_eq(&tints, &scene.tints(pos, frame.midpoint));
            publisher.publish(&mut self.published, pos, data);
            // The season or the player may have moved on while the worker was busy.
            // Another refresh follows without holding this geometry back.
            if recolor || self.is_outdated(pos) {
                self.jobs.refresh(pos);
            }
        }
    }

    /// Give the most urgent requests to workers, as many as this frame can afford.
    fn submit(&mut self, scene: &mut MeshScene<'_>, frame: &MeshFrame) {
        // A heap sorts no more of a long queue than this frame takes from it.
        let mut order: BinaryHeap<_> = self
            .jobs
            .waiting
            .iter()
            // An outdated worker finishes first, however often its chunk changes.
            .filter(|(pos, _)| !self.jobs.running.contains_key(*pos))
            .map(|(&pos, job)| Reverse(Self::rank(self.center, pos, job)))
            .collect();
        let mut slots = frame.submits;
        let mut refreshed: Vec<ColumnPos> = Vec::new();
        while slots > 0
            && let Some(Reverse((cosmetic, _, pos))) = order.pop()
        {
            let pos = ChunkPos(pos.into());
            let column = pos.column();
            let refreshes =
                cosmetic && !self.loading && !refreshed.contains(&column);
            // Nothing after the first refresh is any more urgent. Too many of them would
            // also hold up the workers for the next edit.
            if refreshes
                && (refreshed.len() == Self::REFRESH_COLUMNS
                    || self.jobs.running.len() >= Self::SUBMIT_BUDGET)
            {
                return;
            }
            match self.readiness(pos, scene) {
                None => self.jobs.cancel(pos),
                Some(false) => {},
                Some(true) => {
                    let Some(request) = self.jobs.waiting.remove(&pos) else {
                        continue;
                    };
                    let tints = scene.tints(pos, frame.midpoint);
                    let job = RunningMesh::spawn(
                        request,
                        scene,
                        pos,
                        Arc::clone(&self.tables),
                        tints,
                        self.is_distant(pos),
                    );
                    self.jobs.running.insert(pos, job);
                    slots -= 1;
                    if refreshes {
                        refreshed.push(column);
                    }
                },
            }
        }
    }

    /// Start limiting frames once the current view is complete.
    fn finish_loading(&mut self, scene: &MeshScene<'_>, bounds: &WorldBounds) {
        // Read the current view, because a smaller one may never send the rest.
        if self.loading
            && self.jobs.is_empty()
            && scene.light.idle()
            && bounds
                .border
                .columns(self.center.column(), bounds.view_radius)
                .all(|column| scene.chunks.complete(column))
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
    use voxelith_core::{
        BlockId, BlockPos, CHUNK_SIZE, ChunkStorage, LocalIndex,
    };
    use voxelith_protocol::{
        BlockChanged, ColumnUnload, TerrainEvent, TimeSync,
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
                    && world.resource::<MeshQueue>().idle()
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
            let MeshJobs { waiting, running } = &self.jobs;
            let worker = running.get(&pos).map(|job| job.request);
            let request = waiting.get(&pos).copied().or(worker)?;
            Some((request.revision, worker.is_some()))
        }

        /// Check that no layer is awaiting either submission or publication.
        pub(crate) fn idle(&self) -> bool {
            self.jobs.is_empty()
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
        let climate = Harness::climate_of(leaf.column(), 10, 0, 0);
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
            .write_message(TerrainEvent::Unload(ColumnUnload(
                retired.column(),
            )));
        mirror.settle();
        mirror.change_bucket();
        let queue = mirror.0.world().resource::<MeshQueue>();
        assert!(queue.jobs.waiting.is_empty());
        assert!(queue.jobs.running.keys().eq([&leaf]));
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
            assert_eq!(queue.jobs.waiting.contains_key(&grass), waiting, "{x}");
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

    /// Streamed geometry starts many jobs in each frame, and a new season only those of a
    /// few columns.
    #[test]
    fn frames_start_a_limited_number_of_jobs() {
        let mut mirror = Harness::new();
        let count = 2 * MeshQueue::SUBMIT_BUDGET + 2;
        let chunks = (0..count as i32).map(|x| ChunkPos(IVec3::X * x));
        for pos in chunks.clone() {
            mirror.block(pos, BlockId(2));
        }
        mirror.settle();
        mirror.0.world_mut().resource_mut::<MeshQueue>().loading = false;
        let waiting = |mirror: &Harness| {
            mirror.0.world().resource::<MeshQueue>().jobs.waiting.len()
        };
        mirror.change_bucket();
        for frame in 1..=3 {
            let started = frame * MeshQueue::REFRESH_COLUMNS;
            assert_eq!(waiting(&mirror), count - started);
            mirror.0.update();
        }
        mirror.settle();
        for pos in chunks {
            let cell = pos.block(LocalIndex::new(9, 9, 9));
            let edit = Harness::edit(cell, BlockId(1));
            mirror.0.world_mut().write_message(edit);
        }
        for left in [MeshQueue::SUBMIT_BUDGET + 2, 2, 0] {
            mirror.0.update();
            assert_eq!(waiting(&mirror), left);
        }
        mirror.settle();
    }

    /// An edit overtakes a change of season, even in a chunk whose refresh is on its way.
    #[test]
    fn edits_overtake_the_season() {
        let mut mirror = Harness::new();
        // The player stands near the first chunk, so the edited one is the last in line.
        let count = 2 * MeshQueue::SUBMIT_BUDGET;
        let chunk = |x: usize| ChunkPos(IVec3::X * x as i32);
        for x in 0..count {
            mirror.block(chunk(x), BlockId(2));
        }
        mirror.settle();
        mirror.0.world_mut().resource_mut::<MeshQueue>().loading = false;
        mirror.change_bucket();
        // One of them still waits, and a worker already refreshes the other.
        let [idle, busy] =
            [count - 1, MeshQueue::REFRESH_COLUMNS - 1].map(chunk);
        for pos in [idle, busy] {
            let cell = pos.block(LocalIndex::new(9, 9, 9));
            let edit = Harness::edit(cell, BlockId(1));
            mirror.0.world_mut().write_message(edit);
        }
        let start = Instant::now();
        let layer = RenderLayer::Opaque as usize;
        let mut frames = 0;
        loop {
            mirror.0.update();
            frames += 1;
            let queue = mirror.0.world().resource::<MeshQueue>();
            // Only the edits have opaque faces.
            if [idle, busy]
                .iter()
                .all(|&it| queue.layers(it)[layer].is_some())
            {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            // Give the workers time, so that only the order counts.
            std::thread::sleep(Duration::from_millis(5));
        }
        let queue = mirror.0.world().resource::<MeshQueue>();
        assert!(frames < 6, "{frames}");
        assert!(!queue.jobs.waiting.is_empty());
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
        mirror.send_climate(pos.column());
        mirror.0.update();
        let queue = mirror.0.world().resource::<MeshQueue>();
        assert!(queue.jobs.waiting.is_empty());
        assert!(queue.jobs.running.keys().eq([&pos]));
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
        mirror.light(pos.column());
        mirror.send_climate(pos.column());
        // Stop on the first publication, before the next frame can submit a retint.
        let start = Instant::now();
        loop {
            mirror.0.update();
            let queue = mirror.0.world().resource::<MeshQueue>();
            if queue.published.contains_key(&pos) {
                assert!(!queue.jobs.waiting.contains_key(&pos));
                assert!(queue.jobs.running[&pos].request.cosmetic);
                assert_eq!(mirror.leaf_color(pos), [1.; 4]);
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::yield_now();
        }
        // Water has no tint mask, while the rock fixture tints its top face.
        mirror.block(pos, BlockId(3));
        mirror.0.update();
        mirror.light(pos.column());
        let queue = mirror.0.world().resource::<MeshQueue>();
        assert!(!queue.jobs.running[&pos].request.cosmetic);
        mirror.settle();
        assert!(!mirror.0.world().resource::<MeshQueue>().tinted(pos));
    }

    /// Solid ground costs no job until somebody opens a view into it from any side.
    #[test]
    fn buried_chunks_wait_for_an_opening() {
        let mut mirror = Harness::new();
        let center = ChunkPos(IVec3::Y);
        let (rock, air) = (BlockId(1), BlockId::AIR);
        let columns = ColumnPos::default().neighborhood();
        for pos in columns.flat_map(ChunkPos::column_layers) {
            let id = if pos.0.y < 3 { rock } else { air };
            mirror.send_layer(pos, ChunkStorage::Uniform(id));
        }
        mirror.settle();
        let shown = |mirror: &Harness, pos| {
            let queue = mirror.0.world().resource::<MeshQueue>();
            queue.published.contains_key(&pos)
        };
        // The floor of the world is solid ground as well, and the surface is not.
        assert!(!shown(&mirror, center));
        assert!(!shown(&mirror, ChunkPos(IVec3::ZERO)));
        assert!(shown(&mirror, ChunkPos(IVec3::Y * 2)));
        let dig = |mirror: &mut Harness, pos: BlockPos, id| {
            mirror.0.world_mut().write_message(Harness::edit(pos, id));
            mirror.0.update();
            let running = mirror.0.world().resource::<MeshQueue>().job(center);
            mirror.settle();
            running.is_some()
        };
        let last = CHUNK_SIZE - 1;
        for face in Face::ALL {
            // The cell on the other side of the middle of this wall.
            let middle = center.origin().0 + 9;
            let wall = match face.normal() {
                n if n.min_element() < 0 => middle + n * 10,
                n => middle + n * (last - 9 + 1),
            };
            // A hollow deep inside the neighbour shows nothing of this chunk.
            let deep = BlockPos(wall + face.normal() * 5);
            assert!(!dig(&mut mirror, deep, air), "{face:?}");
            assert!(!shown(&mirror, center), "{face:?}");
            // The view opens in the very frame of the edit.
            assert!(dig(&mut mirror, BlockPos(wall), air), "{face:?}");
            let mesh = mirror.chunk_mesh(center, RenderLayer::Opaque);
            assert_eq!(mesh.count_vertices(), 4, "{face:?}");
            // Start over with a whole neighbour, which its new snapshot restores.
            let next = ChunkPos(center.0 + face.normal());
            mirror.send_layer(next, ChunkStorage::Uniform(rock));
            mirror.settle();
            assert!(!shown(&mirror, center), "{face:?}");
        }
        // A hole in the chunk itself has six walls of its own.
        assert!(dig(&mut mirror, BlockPos(center.origin().0 + 9), air));
        let mesh = mirror.chunk_mesh(center, RenderLayer::Opaque);
        assert_eq!(mesh.count_vertices(), 6 * 4);
    }

    /// A chunk may only be left out while everything around it is known.
    #[test]
    fn missing_neighbours_bury_nothing() {
        let mut mirror = Harness::new();
        let center = ChunkPos(IVec3::Y);
        let rock = ChunkStorage::Uniform(BlockId(1));
        let check = |mirror: &Harness| {
            let world = mirror.0.world();
            let chunks = world.resource::<ClientChunks>();
            world.resource::<MeshQueue>().is_buried(center, chunks)
        };
        let mut around: Vec<_> = Face::ALL
            .map(|face| ChunkPos(center.0 + face.normal()))
            .to_vec();
        around.push(center);
        for pos in around {
            assert!(!check(&mirror), "{pos:?}");
            mirror.send_layer(pos, rock.clone());
            mirror.0.update();
        }
        assert!(check(&mirror));
        // Glass and leaves let the eye through, and snow hides something else.
        let east = ChunkPos(center.0 + IVec3::X);
        for id in [2, 3, 4].map(BlockId) {
            let mut mixed = rock.clone();
            mixed.set(LocalIndex::new(9, 9, 9), id);
            mirror.send_layer(east, mixed);
            mirror.0.update();
            assert!(!check(&mirror), "{id:?}");
        }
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
        mirror.0.world_mut().write_message(
            // Grow the opaque layer while removing the only cutout.
            Harness::edit(pos.block(cell(2)), BlockId(1)),
        );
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
            .write_message(TerrainEvent::Unload(ColumnUnload(pos.column())));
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
        mirror
            .0
            .world_mut()
            .write_message(TerrainEvent::Unload(ColumnUnload(ColumnPos(
                IVec2::X,
            ))));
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
            .jobs
            .running
            .values()
            .all(|job| job.task.is_finished())
        {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::yield_now();
        }
        mirror.0.update();
        let running = &mirror.0.world().resource::<MeshQueue>().jobs.running;
        assert_eq!(running.len(), WAITING);
        // The player stands near the first chunk, so only the far end waits.
        assert!(
            running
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
            .write_message(Harness::edit(pos.origin(), BlockId(1)));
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
            .write_message(TerrainEvent::Unload(ColumnUnload(pos.column())));
        mirror.0.update();
        assert!(mirror.0.world().get_entity(entity).is_err());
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
                .is_lit(pos.column())
        );
        assert_eq!(mirror.0.world().resource::<MeshQueue>().published(), 0);
    }
}
