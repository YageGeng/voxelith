use std::sync::Arc;

use bevy::{
    ecs::system::SystemParam,
    platform::collections::{HashMap, HashSet, hash_map::Entry},
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};
use typed_builder::TypedBuilder;
use voxelith_climate::GameTime;
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, CHUNK_LAYERS, CHUNK_SIZE, COLUMN_CELLS,
    CellState, ChestSlots, Chunk, ChunkPos, Content, FireContent, FireState,
    LocalIndex,
};
use voxelith_protocol::ColumnClimate;
use voxelith_worldgen::ColumnEnvironment;

use crate::{
    ItemBody, ServerError, WorldClock, WorldSave,
    environment::{Environment, Simulation},
    fire::Fires,
    items::{ItemSnapshots, LiveItem, Spoilage},
    save::SaveQueue,
    streaming::Interest,
    terrain::TerrainWriter,
};

/// Reuse one ID space across background readers and authoritative gameplay.
#[derive(Resource)]
pub(crate) struct Registry(pub Arc<Content>);

/// Only completed chunks are visible to simulation and subscribers.
///
/// Changing cells through the map skips fires, support, drops and clients.
/// Use [`ChunkMap::set_block`] for gameplay edits.
#[derive(Resource, Default)]
pub struct ChunkMap(pub HashMap<ChunkPos, Chunk>);

/// Reconcile disk and pending snapshots against the same world rules.
pub(crate) struct ChunkCatchUp<'a> {
    pub environment: &'a Environment,
    pub content: &'a Content,
    pub blocks: FireContent,
}

impl ChunkCatchUp<'_> {
    /// Burn first so spoilage ages the resulting stack over the original interval.
    pub(crate) fn apply(
        &self,
        pos: ChunkPos,
        chunk: &mut Chunk,
        now: GameTime,
    ) {
        self.blocks.on_load(chunk, now.total_hours, self.content);
        let hours = now
            .whole_hours()
            .saturating_sub(chunk.saved_time.floor() as i64);
        if hours > 0 {
            Spoilage::new(self.environment, now, self.content)
                .chunk(pos, chunk, hours);
        }
        // Advance only after both consumers have seen the original snapshot time.
        chunk.saved_time = now.total_hours;
    }
}

/// Capture departing entities and terrain in the same queued snapshot.
#[derive(SystemParam)]
pub(crate) struct Eviction<'w, 's> {
    commands: Commands<'w, 's>,
    items: Query<'w, 's, LiveItem<'static>>,
    chunks: ResMut<'w, ChunkMap>,
    // Fire entities leave with the same snapshot as ground items.
    fires: ResMut<'w, Fires>,
}

impl ChunkMap {
    /// Read a cell without assuming the requested layer has loaded.
    pub fn block(&self, pos: BlockPos) -> Option<BlockId> {
        Some(self.0.get(&pos.chunk())?.get(pos.local()))
    }

    /// Include a buried plant when checking support across resident layers.
    pub fn cell(&self, pos: BlockPos) -> Option<CellState> {
        Some(self.0.get(&pos.chunk())?.cell(pos.local()))
    }

    /// Edit a resident cell with all of its consequences, like a player would.
    ///
    /// Returns false without any change if the chunk is not loaded.
    pub fn set_block(world: &mut World, pos: BlockPos, block: BlockId) -> bool {
        let loaded = world.resource::<Self>().block(pos).is_some();
        if loaded {
            world
                .run_system_cached_with(TerrainWriter::set, (pos, block))
                .expect("server terrain resources");
        } else {
            tracing::warn!("ignored edit at {pos:?} in an unloaded chunk");
        }
        loaded
    }

    /// Read a resident fire without assuming the requested layer has loaded.
    pub(crate) fn fire(&self, pos: BlockPos) -> Option<&FireState> {
        self.0.get(&pos.chunk())?.fires.get(&pos.local())
    }

    /// Borrow the dirty flag separately so failed transfers and passive burns stay clean.
    pub(crate) fn fire_mut(
        &mut self,
        pos: BlockPos,
    ) -> Option<(&mut FireState, &mut bool)> {
        let chunk = self.0.get_mut(&pos.chunk())?;
        Some((chunk.fires.get_mut(&pos.local())?, &mut chunk.dirty))
    }

    /// Read a chest, which has no entry while it is empty.
    pub(crate) fn chest(&self, pos: BlockPos) -> ChestSlots {
        self.0
            .get(&pos.chunk())
            .and_then(|chunk| chunk.chests.get(&pos.local()))
            .copied()
            .unwrap_or_default()
    }

    /// Store changed contents and queue the chunk for the next save.
    pub(crate) fn set_chest(&mut self, pos: BlockPos, slots: ChestSlots) {
        let Some(chunk) = self.0.get_mut(&pos.chunk()) else {
            return;
        };
        chunk.dirty = true;
        if slots == ChestSlots::default() {
            chunk.chests.remove(&pos.local());
        } else {
            chunk.chests.insert(pos.local(), slots);
        }
    }

    /// Keep per-column grids alive until the last resident sibling is evicted.
    pub(crate) fn has_layer(&self, column: IVec2) -> bool {
        ChunkPos::column_layers(column).any(|pos| self.0.contains_key(&pos))
    }

    /// Borrow a bottom-up snapshot only if every layer is resident.
    pub(crate) fn column(
        &self,
        column: IVec2,
    ) -> Option<[&Chunk; CHUNK_LAYERS as usize]> {
        let mut positions = ChunkPos::column_layers(column);
        let layers: [_; CHUNK_LAYERS as usize] = std::array::from_fn(|_| {
            self.0
                .get(&positions.next().expect("one position per layer"))
        });
        layers
            .iter()
            .all(Option::is_some)
            .then(|| layers.map(|layer| layer.expect("complete column")))
    }

    /// Drop unused jobs and evict chunks only after the last subscriber leaves.
    pub(crate) fn unload(
        In(resubscribed): In<bool>,
        eviction: Eviction<'_, '_>,
        // Retire loader and hourly work against the same resident set.
        (mut jobs, mut environment): (
            ResMut<'_, ColumnLoader>,
            ResMut<'_, Environment>,
        ),
        clients: Query<'_, '_, &Interest>,
        mut departed: RemovedComponents<'_, '_, Interest>,
        (mut queue, clock): (ResMut<'_, SaveQueue>, Res<'_, WorldClock>),
    ) {
        // Stable subscriptions cannot orphan chunks. Avoid scanning the entire
        // map on every tick while players stay within their current chunks.
        if departed.read().count() == 0 && !resubscribed {
            return;
        }
        // Evict first so grid retention sees the final set of resident layers.
        // Snapshot and retire only the drops owned by each departing layer.
        let Eviction {
            mut commands,
            items,
            mut chunks,
            mut fires,
        } = eviction;
        // Moving within the retention ring often evicts nothing.
        let mut snapshots = None;
        chunks.0.retain(|&pos, chunk| {
            if clients.iter().any(|interest| interest.covers(pos)) {
                return true;
            }
            snapshots
                .get_or_insert_with(|| ItemSnapshots::from(&items).last_copy())
                .capture(pos, chunk, Some(&mut commands));
            // Stop live burning before this snapshot becomes a catch-up source.
            fires.unload(pos, chunk, &mut commands);
            queue.enqueue(pos, chunk, clock.time());
            false
        });
        jobs.retain(&chunks, &clients);
        // Evicted snapshots cannot apply to a newly loaded column.
        environment.retain(&chunks);
    }
}

/// Capture which layers can be read before the worker races a save acknowledgement.
enum LayerSource {
    Skip,
    // Retained siblings participate in the scan but must never be republished.
    Live(Chunk),
    Pinned(Arc<Chunk>),
    Disk,
}

/// The outcome of one layer. A corrupt file fails only its own layer.
pub(crate) enum LoadedLayer {
    // An earlier job already reported this layer as damaged.
    Skipped,
    // A copy of the resident layer. The original stays authoritative.
    Retained(Chunk),
    Ready(Chunk),
    Failed(ServerError),
}

/// Reconcile only attachments affected by mixing saved and generated terrain.
struct SeamRepair<'a> {
    layers: &'a mut [LoadedLayer],
    blocks: &'a BlockRegistry,
}

impl SeamRepair<'_> {
    /// Check both sides of the seam, following removals through any further ready layers.
    fn repair(&mut self, upper_layer: usize) {
        let top = upper_layer * CHUNK_SIZE as usize;
        let mut pending = Vec::new();
        for column in 0..COLUMN_CELLS {
            // Each pair is (dependent, anchor). An unchanged cell ends that branch.
            pending.extend([(top, top - 1), (top - 1, top)]);
            while let Some((y, anchor)) = pending.pop() {
                if self.detach_unsupported(column, y, anchor) {
                    // Deleting a lower half can release an upper, and vice versa.
                    if y > 0 {
                        pending.push((y - 1, y));
                    }
                    pending.push((y + 1, y));
                }
            }
        }
    }

    /// Remove only the plant or block that depends on this particular neighbour.
    fn detach_unsupported(
        &mut self,
        column: usize,
        y: usize,
        anchor: usize,
    ) -> bool {
        let size = CHUNK_SIZE as usize;
        let index =
            |h: usize| LocalIndex::from_column(column, (h % size) as u8);
        // A missing layer is unknown and a retained snapshot belongs to live terrain.
        let Some(LoadedLayer::Ready(source)) = self.layers.get(anchor / size)
        else {
            return false;
        };
        let support = source.cell(index(anchor));
        let Some(LoadedLayer::Ready(chunk)) = self.layers.get_mut(y / size)
        else {
            return false;
        };
        let local = index(y);
        let cell = chunk.cell(local);
        let block = cell.buried.unwrap_or(cell.block);
        let Some(def) = self.blocks.def(block) else {
            return false;
        };
        let detached = if anchor < y {
            def.support.is_some()
                && !def.hangs()
                && !self.blocks.is_attached(block, support, None)
        } else {
            // A lower half also requires its matching upper, independent of its floor.
            def.upper.is_some_and(|upper| upper != support.block)
                || (def.hangs()
                    && !self.blocks.is_attached(
                        block,
                        BlockId::AIR.into(),
                        Some(support.block),
                    ))
        };
        if detached {
            // Defer stateful blocks to live edits, which can spill racks and containers.
            if chunk.fires.contains_key(&local)
                || chunk.chests.contains_key(&local)
            {
                return false;
            }
            // Rewriting the snow clears only its buried entry and preserves its storage.
            let replacement = if cell.buried.is_some() {
                cell.block
            } else {
                BlockId::AIR
            };
            chunk.harvested.remove(&local);
            chunk.set_edited(local, replacement);
        }
        detached
    }
}

impl LoadedLayer {
    /// Borrow the terrain that a scan of the whole column can use.
    pub(crate) fn chunk(&self) -> Option<&Chunk> {
        match self {
            Self::Retained(chunk) | Self::Ready(chunk) => Some(chunk),
            Self::Skipped | Self::Failed(_) => None,
        }
    }
}

/// All layers of one column from bottom to top.
pub(crate) type LoadedLayers = [LoadedLayer; CHUNK_LAYERS as usize];

/// A ready job owns the layers and grids that can be published together.
#[derive(TypedBuilder)]
struct LoadedColumn {
    layers: LoadedLayers,
    // The main thread checks support only after installing all new siblings.
    changed: Vec<BlockPos>,
    #[builder(default)]
    climate: Option<ColumnClimate>,
    #[builder(default)]
    potentials: Option<Arc<ColumnEnvironment>>,
}

/// Freeze the authoritative state before any background I/O can race a save.
#[derive(SystemParam)]
pub(crate) struct ColumnRequests<'w> {
    loader: ResMut<'w, ColumnLoader>,
    chunks: Res<'w, ChunkMap>,
    queue: Res<'w, SaveQueue>,
    environment: Res<'w, Environment>,
    clock: Res<'w, WorldClock>,
    pub(crate) save: Res<'w, WorldSave>,
    registry: Res<'w, Registry>,
}

impl ColumnRequests<'_> {
    /// Stop scanning subscriber queues as soon as all worker slots are taken.
    pub(crate) fn full(&self) -> bool {
        self.loader.tasks.len()
            >= AsyncComputeTaskPool::get().thread_num()
                * ColumnLoader::JOBS_PER_THREAD
    }

    /// Report a damaged layer that this session will never load.
    pub(crate) fn is_failed(&self, pos: ChunkPos) -> bool {
        self.loader.is_failed(pos)
    }

    /// Charge a subscriber only for a newly submitted column, never a shared job.
    pub(crate) fn request(&mut self, pos: ChunkPos) -> bool {
        let loader = &mut *self.loader;
        if loader.is_failed(pos) || self.chunks.0.contains_key(&pos) {
            return false;
        }
        let column = pos.0.xz();
        let Entry::Vacant(entry) = loader.tasks.entry(column) else {
            return false;
        };
        // Retained siblings and known failures must never trigger disk reads.
        let mut positions = ChunkPos::column_layers(column);
        let layers: [_; CHUNK_LAYERS as usize] = std::array::from_fn(|_| {
            let pos = positions.next().expect("one position per layer");
            let source = if let Some(chunk) = self.chunks.0.get(&pos) {
                LayerSource::Live(chunk.clone())
            } else if loader.failed.contains(&pos) {
                LayerSource::Skip
            } else if let Some(storage) = self.queue.pinned(pos) {
                LayerSource::Pinned(storage)
            } else {
                LayerSource::Disk
            };
            (pos, source)
        });
        let job = ColumnJob::builder()
            .column(column)
            .layers(layers)
            .needs_climate(!loader.climates.contains_key(&column))
            .registry(Arc::clone(&self.registry.0))
            .save(self.save.reader())
            .simulation(Arc::clone(&self.environment.simulation))
            .time(self.clock.time())
            .build();
        entry.insert(
            AsyncComputeTaskPool::get().spawn(async move { job.run() }),
        );
        true
    }
}

/// Own only the inputs needed after the fixed tick releases its resource borrows.
#[derive(TypedBuilder)]
struct ColumnJob {
    column: IVec2,
    layers: [(ChunkPos, LayerSource); CHUNK_LAYERS as usize],
    needs_climate: bool,
    registry: Arc<Content>,
    save: WorldSave,
    simulation: Arc<Simulation>,
    time: GameTime,
}

impl ColumnJob {
    /// Merge generated, saved and pinned layers before applying seasonal overlays.
    fn run(self) -> LoadedColumn {
        let Self {
            column,
            layers,
            needs_climate,
            registry,
            save,
            simulation,
            time,
        } = self;
        let generator = &save.generator;
        // Only a missing file leaves a gap for generated terrain.
        let layers = layers.map(|(pos, source)| match source {
            LayerSource::Skip => Some(LoadedLayer::Skipped),
            LayerSource::Live(chunk) => Some(LoadedLayer::Retained(chunk)),
            LayerSource::Pinned(chunk) => {
                // Poll reconciles the original write separately from any new decay.
                let mut chunk = Arc::unwrap_or_clone(chunk);
                chunk.dirty = false;
                Some(LoadedLayer::Ready(chunk))
            },
            LayerSource::Disk => match save.load_chunk(pos, &registry) {
                Ok(chunk) => chunk.map(LoadedLayer::Ready),
                Err(err) => Some(LoadedLayer::Failed(err)),
            },
        });
        // Layers generate together, but a fully saved column needs none of them.
        // Preserve provenance until pairs spanning old and new terrain are checked.
        let generated = layers.each_ref().map(Option::is_none);
        let mut terrain = generated
            .contains(&true)
            .then(|| generator.generate_column(column))
            .into_iter()
            .flatten();
        let mut layers = layers.map(|layer| {
            let generated = terrain.next();
            layer.unwrap_or_else(|| {
                LoadedLayer::Ready(generated.expect("generated layer").into())
            })
        });
        // Only mixed seams can start a repair. Finish every cascade before overlay scans.
        let mut repair = SeamRepair {
            layers: &mut layers,
            blocks: &registry.blocks,
        };
        for (i, [lower, upper]) in generated.array_windows().enumerate() {
            if lower != upper {
                repair.repair(i + 1);
            }
        }
        let mut changed = Vec::new();
        let potentials =
            simulation.materialize(&mut layers, column, time, &mut changed);
        // A wholly corrupt column has no resident layer to own a new grid.
        let climate = (needs_climate
            && layers
                .iter()
                .any(|layer| matches!(layer, LoadedLayer::Ready(_))))
        .then(|| {
            ColumnClimate::from((column, &generator.column_climate(column)))
        });
        LoadedColumn::builder()
            .layers(layers)
            .changed(changed)
            .climate(climate)
            .potentials(potentials)
            .build()
    }
}

/// Share bounded jobs and their publication state across all clients.
#[derive(Resource, Default)]
pub(crate) struct ColumnLoader {
    tasks: HashMap<IVec2, Task<LoadedColumn>>,
    climates: HashMap<IVec2, ColumnClimate>,
    failed: HashSet<ChunkPos>,
}

impl ColumnLoader {
    // Allow one queued column per busy worker to absorb uneven generation times.
    const JOBS_PER_THREAD: usize = 2;

    /// Retain active jobs, relevant failures and grids still needed by the loader.
    fn retain(
        &mut self,
        chunks: &ChunkMap,
        clients: &Query<'_, '_, &Interest>,
    ) {
        // The outer ring only owns previously sent layers, never a full new job.
        self.tasks.retain(|&column, _| {
            clients.iter().any(|interest| interest.wants_column(column))
        });
        self.failed
            .retain(|&pos| clients.iter().any(|interest| interest.covers(pos)));
        // A reload may skip climate generation when a sibling already has a grid.
        self.climates.retain(|&column, _| {
            self.tasks.contains_key(&column) || chunks.has_layer(column)
        });
    }

    /// Every published layer has a grid from the same or an earlier column job.
    pub(crate) fn climate(&self, column: IVec2) -> &ColumnClimate {
        self.climates
            .get(&column)
            .expect("published column has climate")
    }

    /// Let subscribers skip a failed layer without exposing the failure set.
    pub(crate) fn is_failed(&self, pos: ChunkPos) -> bool {
        self.failed.contains(&pos)
    }

    /// Publish a ready column without overwriting live edits or corrupt files.
    pub(crate) fn poll(
        mut jobs: ResMut<'_, Self>,
        mut terrain: TerrainWriter<'_, '_>,
        queue: Res<'_, SaveQueue>,
        mut environment: ResMut<'_, Environment>,
        clock: Res<'_, WorldClock>,
    ) {
        let Self {
            tasks,
            failed,
            climates,
            ..
        } = &mut *jobs;
        tasks.retain(|&column, task| {
            let Some(LoadedColumn {
                layers,
                mut changed,
                climate,
                potentials,
            }) = check_ready(task)
            else {
                return true;
            };
            // Crossing an hour only invalidates overlays, never terrain or climate.
            if let Some(potentials) = potentials {
                environment.publish(column, potentials);
            }
            // Publish the grid before exposing any layers to subscribers.
            if let Some(climate) = climate {
                climates.insert(column, climate);
            }
            // Sample at publication because the worker may have crossed an hour.
            let catch_up = ChunkCatchUp {
                environment: &environment,
                content: &terrain.registry.0,
                blocks: terrain.fires.blocks,
            };
            for (pos, layer) in ChunkPos::column_layers(column).zip(layers) {
                // Only live chunks can be edited or queued. This is the sole job
                // for this column and it skipped all live layers, so a pin can
                // be acknowledged while loading but cannot acquire a newer edit.
                match layer {
                    LoadedLayer::Skipped | LoadedLayer::Retained(_) => {},
                    LoadedLayer::Ready(mut chunk) => {
                        // The writer may have acknowledged a pin while loading.
                        chunk.dirty |= queue.is_pending(pos);
                        // Pinned and disk snapshots share a single publication path.
                        // Remember even torches that expire before the first snapshot.
                        changed.extend(
                            chunk.fires.keys().map(|&index| pos.block(index)),
                        );
                        catch_up.apply(pos, &mut chunk, clock.time());
                        for item in &chunk.items {
                            ItemBody::restore(&mut terrain.commands, item);
                        }
                        terrain.chunks.0.insert(pos, chunk);
                    },
                    LoadedLayer::Failed(err) => {
                        tracing::error!("cannot load chunk {pos:?}: {err}");
                        failed.insert(pos);
                    },
                }
            }
            // Use the final block, since an earlier settlement may have removed it.
            for pos in changed {
                if let Some(block) = terrain.block(pos) {
                    // New layers have no previous index entries.
                    terrain.after_write(pos, BlockId::AIR, block);
                }
            }
            false
        });
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use bevy::{ecs::system::RunSystemOnce, tasks::block_on};
    use voxelith_protocol::LocalTransport;

    use super::*;
    use crate::{ServerConfig, WorldCreation};

    /// A valid lower half may be visible or under snow, but never another species.
    #[test]
    fn plant_seam_respects_buried_partners_and_rejects_mismatches() {
        let blocks =
            Content::load(std::path::Path::new(BlockRegistry::BUNDLED_CONTENT))
                .unwrap()
                .blocks;
        let lower = blocks.id("base:grass-double-lower").unwrap();
        let upper = blocks.id("base:grass-double-upper").unwrap();
        let other = blocks.id("base:fern-large-upper").unwrap();
        let snow = blocks.id("base:snow-layer-2").unwrap();
        let mut below = Chunk::uniform(BlockId::AIR);
        let mut above = Chunk::uniform(BlockId::AIR);
        let hidden = CellState {
            block: snow,
            buried: Some(lower),
        };
        for (x, base) in [(0, lower.into()), (1, hidden)] {
            below.set_cell_environment(LocalIndex::new(x, 31, 0), base);
            above.set_environment(LocalIndex::new(x, 0, 0), upper);
        }
        // Keep both layers in a single view, as on the loader worker.
        let mut layers = [
            LoadedLayer::Ready(below.clone()),
            LoadedLayer::Ready(above.clone()),
        ];
        SeamRepair {
            layers: &mut layers,
            blocks: &blocks,
        }
        .repair(1);
        for (layer, original) in layers.iter().zip([&below, &above]) {
            let chunk = layer.chunk().unwrap();
            assert!(!chunk.dirty);
            assert!(Arc::ptr_eq(&chunk.storage, &original.storage));
            assert!(Arc::ptr_eq(&chunk.buried, &original.buried));
        }
        // A different upper is not a substitute. Remove both halves but keep snow.
        above.set_environment(LocalIndex(1), other);
        layers[1] = LoadedLayer::Ready(above);
        SeamRepair {
            layers: &mut layers,
            blocks: &blocks,
        }
        .repair(1);
        let [low, high] = layers.each_ref().map(|l| l.chunk().unwrap());
        assert!(low.dirty && high.dirty);
        assert_eq!(low.cell(LocalIndex::new(1, 31, 0)), snow.into());
        assert_eq!(high.get(LocalIndex(1)), BlockId::AIR);
        assert_eq!(high.get(LocalIndex(0)), upper);
    }

    /// A missing floor releases both a stack and a buried plant, but not its snow.
    #[test]
    fn mixed_seam_settles_stacks_and_buried_plants() {
        let registry =
            Content::load(std::path::Path::new(BlockRegistry::BUNDLED_CONTENT))
                .unwrap()
                .blocks;
        let cactus = registry.id("base:cactus").unwrap();
        let snow = registry.id("base:snow-layer-2").unwrap();
        let grass = registry.id("base:grass-double-lower").unwrap();
        let tip = registry.def(grass).unwrap().upper.unwrap();
        let mut top = Chunk::uniform(BlockId::AIR);
        for y in 0..3 {
            top.set_environment(LocalIndex::new(0, y, 0), cactus);
        }
        top.set_cell_environment(
            LocalIndex::new(1, 0, 0),
            CellState {
                block: snow,
                buried: Some(grass),
            },
        );
        top.set_environment(LocalIndex::new(1, 1, 0), tip);
        let mut layers = [
            LoadedLayer::Ready(Chunk::uniform(BlockId::AIR)),
            LoadedLayer::Ready(top),
        ];
        SeamRepair {
            layers: &mut layers,
            blocks: &registry,
        }
        .repair(1);
        let [below, layer] = layers.each_ref().map(|l| l.chunk().unwrap());
        for y in 0..3 {
            assert_eq!(layer.get(LocalIndex::new(0, y, 0)), BlockId::AIR);
        }
        assert_eq!(layer.cell(LocalIndex::new(1, 0, 0)), snow.into());
        assert_eq!(layer.get(LocalIndex::new(1, 1, 0)), BlockId::AIR);
        assert!(layer.dirty);
        assert!(!below.dirty);
    }

    /// Follow a chain past its initial layer without touching a retained sibling.
    #[test]
    fn mixed_seam_cascade_stops_at_a_retained_layer() {
        let blocks =
            Content::load(std::path::Path::new(BlockRegistry::BUNDLED_CONTENT))
                .unwrap()
                .blocks;
        let cactus = blocks.id("base:cactus").unwrap();
        let fern = blocks.id("base:fern").unwrap();
        let mut stack = Chunk::uniform(BlockId::AIR);
        for y in 0..CHUNK_SIZE as u8 {
            stack.set_environment(LocalIndex::new(0, y, 0), cactus);
        }
        let mut first = stack.clone();
        first.set_environment(LocalIndex::new(1, 0, 0), fern);
        let mut layers = [
            LoadedLayer::Ready(Chunk::uniform(BlockId::AIR)),
            LoadedLayer::Ready(first),
            LoadedLayer::Ready(stack.clone()),
            LoadedLayer::Retained(stack.clone()),
        ];
        // Only the bottom seam starts a check. The second stack must fall with it.
        SeamRepair {
            layers: &mut layers,
            blocks: &blocks,
        }
        .repair(1);
        for layer in &layers[1..3] {
            let chunk = layer.chunk().unwrap();
            assert!(chunk.dirty);
            assert!(
                chunk
                    .storage
                    .to_cells()
                    .iter()
                    .all(|&id| id == BlockId::AIR)
            );
        }
        let live = layers[3].chunk().unwrap();
        assert!(!live.dirty);
        assert!(Arc::ptr_eq(&live.storage, &stack.storage));
        assert_eq!(live.get(LocalIndex(0)), cactus);
    }

    /// Pin one old layer between two newly generated layers of empty sky.
    #[test]
    fn mixed_column_repairs_only_cross_seam_dependencies() {
        let dir = std::env::temp_dir()
            .join(format!("voxelith-plant-seams-{}", std::process::id()));
        fs::create_dir(&dir).expect("private world");
        let (server, _client) = LocalTransport::pair();
        let mut app = ServerConfig::builder()
            .creation(Some(WorldCreation::for_directory(&dir, 0)))
            .world_dir(dir.clone())
            .content_root(BlockRegistry::BUNDLED_CONTENT.into())
            .build()
            .build_app(server)
            .unwrap();
        let world = app.world_mut();
        let blocks = &world.resource::<Registry>().0.blocks;
        let lower = blocks.id("base:grass-double-lower").unwrap();
        let upper = blocks.id("base:grass-double-upper").unwrap();
        let snow = blocks.id("base:snow-layer-2").unwrap();
        let single = blocks.id("base:fern").unwrap();
        let pin = ChunkPos(IVec3::Y * 9);
        let bottom = LocalIndex::new(1, 0, 3);
        let top = LocalIndex::new(2, 31, 3);
        let buried = LocalIndex::new(3, 31, 3);
        let fern = LocalIndex::new(4, 31, 3);
        let interior = LocalIndex::new(5, 4, 3);
        let mut old = Chunk::uniform(BlockId::AIR);
        old.set_edited(bottom, upper);
        old.set_edited(top, lower);
        old.set_cell_environment(
            buried,
            CellState {
                block: snow,
                buried: Some(lower),
            },
        );
        old.set_edited(fern, single);
        // An interior half is outside the mixed seam, even if it too lacks a partner.
        old.set_edited(interior, lower);
        let time = world.resource::<WorldClock>().time();
        world.resource_mut::<SaveQueue>().enqueue(pin, &old, time);
        world
            .run_system_once(move |mut requests: ColumnRequests<'_>| {
                assert!(requests.request(pin));
            })
            .unwrap();
        let task = world
            .resource_mut::<ColumnLoader>()
            .tasks
            .remove(&IVec2::ZERO)
            .unwrap();
        let column = block_on(task);
        let repaired = column.layers[9].chunk().unwrap();
        assert_eq!(repaired.cell(bottom), BlockId::AIR.into());
        assert_eq!(repaired.cell(top), BlockId::AIR.into());
        assert_eq!(repaired.cell(buried), snow.into());
        assert_eq!(repaired.cell(fern), single.into());
        assert_eq!(repaired.cell(interior), lower.into());
        // Check before publication can mark the layer pending for the old save.
        assert!(repaired.dirty);
        assert!(!column.layers[8].chunk().unwrap().dirty);
        assert!(!column.layers[10].chunk().unwrap().dirty);
        assert_eq!(old.cell(buried).buried, Some(lower));
        fs::remove_dir_all(dir).expect("clean test world");
    }

    /// With just one slot freed per tick, both disjoint head columns must start first.
    #[test]
    fn two_clients_both_make_progress() {
        use crate::session::Session;
        use voxelith_protocol::PlayerPose;

        let dir = std::env::temp_dir()
            .join(format!("voxelith-fair-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let (server, _client) = LocalTransport::pair();
        let mut app = ServerConfig::builder()
            .creation(Some(WorldCreation::for_directory(&dir, 0)))
            .world_dir(dir.clone())
            .content_root(BlockRegistry::BUNDLED_CONTENT.into())
            .build()
            .build_app(server)
            .unwrap();
        let world = app.world_mut();
        let centers = [IVec2::ZERO, IVec2::new(16, 0)];
        for column in centers {
            let player = world
                .spawn(PlayerPose {
                    position: ChunkPos::column_layers(column)
                        .next()
                        .unwrap()
                        .origin()
                        .0
                        .as_dvec3(),
                    yaw: 0.,
                    pitch: 0.,
                })
                .id();
            world.spawn((
                Session {
                    player,
                    last_move: None,
                    // No validated samples yet.
                    horizontal_motion: None,
                },
                Interest::builder().radius(3).build(),
            ));
        }
        // Reserve the rest of the pool independently of the host CPU count.
        let pool = AsyncComputeTaskPool::get();
        for i in 1..pool.thread_num() * ColumnLoader::JOBS_PER_THREAD {
            world.resource_mut::<ColumnLoader>().tasks.insert(
                IVec2::new(-100, i as i32),
                pool.spawn(std::future::pending()),
            );
        }
        let plan = world.register_system(Interest::plan);
        world.run_system(plan).unwrap();
        drop(
            world
                .resource_mut::<ColumnLoader>()
                .tasks
                .remove(&IVec2::new(-100, 1))
                .unwrap(),
        );
        world.run_system(plan).unwrap();
        for column in centers {
            let task = world
                .resource_mut::<ColumnLoader>()
                .tasks
                .remove(&column)
                .expect("client head scheduled");
            assert!(block_on(task).climate.is_some());
        }
        drop(app);
        fs::remove_dir_all(dir).unwrap();
    }

    /// Publish terrain and climate even when a load was sampled before this hour.
    #[test]
    fn previous_hour_load_is_published_without_retry() {
        let dir = std::env::temp_dir()
            .join(format!("voxelith-late-column-{}", std::process::id()));
        fs::create_dir(&dir).expect("private test world");
        let (server, _client) = LocalTransport::pair();
        let mut app = ServerConfig::builder()
            .creation(Some(WorldCreation::for_directory(&dir, 0)))
            .world_dir(dir.clone())
            .content_root(BlockRegistry::BUNDLED_CONTENT.into())
            .build()
            .build_app(server)
            .unwrap();
        let world = app.world_mut();
        let column = IVec2::ZERO;
        let pos = ChunkPos::column_layers(column).next().unwrap();
        // Queue at the current hour and cross the boundary before polling.
        world
            .run_system_once(move |mut requests: ColumnRequests<'_>| {
                assert!(requests.request(pos))
            })
            .unwrap();
        let clock = world.resource::<WorldClock>();
        let time = GameTime {
            total_hours: clock.time().total_hours + 1.,
        };
        world.insert_resource(
            WorldClock::builder()
                .calendar(clock.calendar())
                .time(time)
                .build(),
        );
        // Poll only the original job. No interest system can submit a replacement.
        let started = std::time::Instant::now();
        while world.resource::<ColumnLoader>().tasks.contains_key(&column) {
            assert!(started.elapsed() < std::time::Duration::from_secs(10));
            world.run_system_once(ColumnLoader::poll).unwrap();
            std::thread::yield_now();
        }
        assert!(world.resource::<ChunkMap>().column(column).is_some());
        assert!(
            world
                .resource::<ColumnLoader>()
                .climates
                .contains_key(&column)
        );
        fs::remove_dir_all(dir).expect("clean test world");
    }

    /// Inspect worker results before publication can hide a redundant sibling load.
    #[test]
    fn mixed_column_skips_live_and_failed_layers_and_prefers_pins() {
        let dir = std::env::temp_dir()
            .join(format!("voxelith-column-{}", std::process::id()));
        fs::create_dir(&dir).expect("private test world");
        let (server, _client) = LocalTransport::pair();
        let mut app = ServerConfig::builder()
            .creation(Some(WorldCreation::for_directory(&dir, 0)))
            .world_dir(dir.clone())
            .content_root(BlockRegistry::BUNDLED_CONTENT.into())
            .build()
            .build_app(server)
            .unwrap();
        let world = app.world_mut();

        let mut layers = ChunkPos::column_layers(IVec2::ZERO);
        let live = layers.next().unwrap();
        let failed = layers.next().unwrap();
        let pinned = layers.next().unwrap();
        let disk = layers.next().unwrap();

        // Give all four layers a readable file so any unwanted fallback is visible.
        let saved = Chunk::uniform(BlockId(1));
        for pos in [live, failed, pinned, disk] {
            world
                .resource::<WorldSave>()
                .save_chunk(pos, &saved, &world.resource::<Registry>().0)
                .unwrap();
        }
        world
            .resource_mut::<ChunkMap>()
            .0
            .insert(live, Chunk::uniform(BlockId::AIR));
        world.resource_mut::<ColumnLoader>().failed.insert(failed);
        let mut edit = Chunk::uniform(BlockId::AIR);
        edit.set_edited(pinned.origin().local(), BlockId(2));
        let time = world.resource::<WorldClock>().time();
        world
            .resource_mut::<SaveQueue>()
            .enqueue(pinned, &edit, time);
        world
            .run_system_once(move |mut requests: ColumnRequests<'_>| {
                assert!(requests.request(disk))
            })
            .unwrap();
        let task = world
            .resource_mut::<ColumnLoader>()
            .tasks
            .remove(&IVec2::ZERO)
            .unwrap();
        // The worker also returns climate for the first load of this column.
        let LoadedColumn {
            layers: [live, failed, pinned, disk, ..],
            climate,
            ..
        } = block_on(task);
        assert!(climate.is_some());
        assert!(matches!(live, LoadedLayer::Retained(_)));
        assert!(matches!(failed, LoadedLayer::Skipped));
        for (layer, expected) in [(pinned, edit), (disk, saved)] {
            assert!(matches!(&layer, LoadedLayer::Ready(_)));
            assert_eq!(layer.chunk().unwrap().storage, expected.storage);
        }
        fs::remove_dir_all(dir).expect("clean test world");
    }
}
