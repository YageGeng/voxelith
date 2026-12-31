//! Load whole columns on workers and publish them on the fixed tick.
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
    Aabb, BlockId, BlockPos, BlockRegistry, CHUNK_LAYERS, CHUNK_SIZE,
    COLUMN_CELLS, Chunk, ChunkPos, ColumnPos, Content, Face, Fauna,
    FireContent, LocalIndex,
};
use voxelith_protocol::ColumnClimate;
use voxelith_worldgen::{ColumnEnvironment, Estate, Generator, Native};

use crate::{
    ChunkMap, Interest, ItemBody, ServerError, WorldClock, WorldSave,
    environment::{Environment, Simulation},
    fire::Fires,
    save::SaveQueue,
    terrain::TerrainWriter,
    wildlife::Wildlife,
    world::{ChunkCatchUp, Registry},
};

/// A corrupt file fails only its own layer.
pub(crate) type LoadedLayer = Result<Chunk, ServerError>;

/// All layers of one column from bottom to top.
pub(crate) type LoadedLayers = [LoadedLayer; CHUNK_LAYERS as usize];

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
        // Nobody knows what a damaged layer held, so its neighbours stay.
        let Some(Ok(source)) = self.layers.get(anchor / size) else {
            return false;
        };
        let support = source.cell(index(anchor));
        let Some(Ok(chunk)) = self.layers.get_mut(y / size) else {
            return false;
        };
        let local = index(y);
        let cell = chunk.cell(local);
        let block = self.blocks.standing(cell);
        let Some(def) = self.blocks.def(block) else {
            return false;
        };
        let detached = if anchor < y {
            def.stands() && !self.blocks.is_attached(block, support, None)
        } else {
            // A lower half also requires its matching upper, independent of its floor.
            def.half(Face::Up)
                .is_some_and(|upper| upper != support.block)
                || (def.hangs()
                    && !self.blocks.is_attached(
                        block,
                        BlockId::AIR.into(),
                        Some(support.block),
                    ))
        };
        if detached {
            // Only live edits can spill anything, also from racks, kilns, pots and
            // containers.
            // Seasonal ice may even come back below these blocks right after this repair.
            // What takes a tool to get is lost with every fall, and flowers are plentiful.
            if def.is_kiln()
                || def.soil().is_some()
                || !def.is_potted()
                    && def.mining.drops.iter().any(|entry| entry.tool.is_none())
                || chunk.fires.contains_key(&local)
                || chunk.chests.contains_key(&local)
            {
                return false;
            }
            chunk.tended.remove(&local);
            chunk.set_edited(local, cell.vacated());
        }
        detached
    }
}

/// What every resident column keeps, even if all of its layers are damaged. A tick reads it
/// instead of the generator, which could have to plan a whole cave first.
struct Resident {
    climate: ColumnClimate,
    /// Whose land it is.
    estate: Estate,
    native: Arc<Native>,
}

impl Resident {
    /// Collect everything about a column. Only jobs have the time for it.
    fn new(generator: &Generator, column: ColumnPos) -> Self {
        Self {
            climate: (column, &generator.column_climate(column)).into(),
            estate: generator.estate(column),
            native: generator.native(column),
        }
    }
}

/// A finished job owns the layers and grids that belong together.
#[derive(TypedBuilder)]
struct LoadedColumn {
    layers: LoadedLayers,
    // The main thread checks support only after installing all new siblings.
    changed: Vec<BlockPos>,
    /// All shafts, gears and machines, which take a look at every cell to find.
    powered: Vec<BlockPos>,
    /// Gutters, pipes and taps.
    ducts: Vec<BlockPos>,
    hoppers: Vec<BlockPos>,
    resident: Resident,
    // Nothing if their file is damaged, and an error if nobody could read it.
    fauna: Result<Option<Fauna>, ServerError>,
    // A damaged column cannot take part in seasonal changes.
    #[builder(default)]
    potentials: Option<Arc<ColumnEnvironment>>,
}

/// Own only the inputs needed after the fixed tick releases its resource borrows.
#[derive(TypedBuilder)]
struct ColumnJob {
    column: ColumnPos,
    // Snapshots that are newer than the file of their layer.
    pinned: [Option<Arc<Chunk>>; CHUNK_LAYERS as usize],
    // The same for the animals of the column.
    #[builder(default)]
    fauna: Option<Arc<Fauna>>,
    registry: Arc<Content>,
    save: WorldSave,
    simulation: Arc<Simulation>,
    fires: FireContent,
    time: GameTime,
}

impl ColumnJob {
    /// Merge generated, saved and pinned layers before applying seasonal overlays.
    fn run(self) -> LoadedColumn {
        let Self {
            column,
            pinned,
            fauna,
            registry,
            save,
            simulation,
            fires,
            time,
        } = self;
        let generator = &save.generator;
        let mut positions = ChunkPos::column_layers(column);
        // Only a missing file leaves a gap for generated terrain.
        let saved = pinned.map(|pinned| {
            let pos = positions.next().expect("one position per layer");
            match pinned {
                // The queue keeps the clean snapshot for retries during loading.
                Some(chunk) => Some(Ok(Arc::unwrap_or_clone(chunk))),
                None => save.load_chunk(pos, &registry).transpose(),
            }
        });
        // Layers generate together, but a fully saved column needs none of them.
        // Preserve provenance until pairs spanning old and new terrain are checked.
        let generated = saved.each_ref().map(Option::is_none);
        let mut terrain = generated
            .contains(&true)
            .then(|| generator.generate_column(column))
            .into_iter()
            .flatten();
        let mut layers = saved.map(|layer| {
            let generated = terrain.next();
            layer.unwrap_or_else(|| {
                Ok(generated.expect("generated layer").into())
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
        // Food and fires can have a whole year to catch up on. What little time passes
        // before the publication follows there.
        let catch_up = ChunkCatchUp::until(time, &simulation, fires);
        catch_up.stifle(column, &mut layers);
        for (pos, layer) in ChunkPos::column_layers(column).zip(&mut layers) {
            if let Ok(chunk) = layer {
                // Remember even torches that expire before the first snapshot.
                changed.extend(chunk.fires.keys().map(|&at| pos.block(at)));
                catch_up.apply(pos, chunk);
            }
        }
        let find = |wanted: &dyn Fn(BlockId) -> bool| {
            let layers = ChunkPos::column_layers(column).zip(&layers);
            layers
                .filter_map(|(pos, layer)| Some((pos, layer.as_ref().ok()?)))
                .flat_map(|(pos, chunk)| {
                    let found = chunk.cells.find(wanted);
                    found.map(move |(index, _)| pos.block(index))
                })
                .collect::<Vec<_>>()
        };
        let powered = find(&|id| registry.power.part(id).is_some());
        let ducts = find(&|id| registry.is_duct(id));
        let hoppers = find(&|id| registry.is_hopper(id));
        let fauna = match fauna {
            Some(fauna) => Ok(Some(Arc::unwrap_or_clone(fauna))),
            None => save.fauna(column, &registry, time),
        };
        LoadedColumn::builder()
            .layers(layers)
            .changed(changed)
            .powered(powered)
            .ducts(ducts)
            .hoppers(hoppers)
            .resident(Resident::new(generator, column))
            .fauna(fauna)
            .potentials(potentials)
            .build()
    }
}

/// Share bounded jobs and their publication state across all clients.
#[derive(Resource, Default)]
pub(crate) struct ColumnLoader {
    tasks: HashMap<ColumnPos, Task<LoadedColumn>>,
    residents: HashMap<ColumnPos, Resident>,
    failed: HashSet<ChunkPos>,
    // The squares whose cave somebody plans right now, by their first columns.
    plans: HashMap<ColumnPos, Task<()>>,
}

impl ColumnLoader {
    /// Tell whether a body is inside of a damaged layer, which stays a gap until its column
    /// loads again. Nobody can be in there, just like in a wall, so contact does not count.
    pub(crate) fn traps(&self, body: &Aabb) -> bool {
        // Hardly any world has a gap.
        !self.failed.is_empty()
            && body.enters(|at| self.failed.contains(&at.chunk()))
    }

    /// Tell whether the terrain of a cell can still come into memory. A damaged layer never
    /// does.
    pub(crate) fn awaits(&self, pos: BlockPos, chunks: &ChunkMap) -> bool {
        let missing = pos.in_world() && chunks.block(pos).is_none();
        missing && !self.failed.contains(&pos.chunk())
    }

    /// Most columns take about a millisecond, and new jobs start only once per tick. Those of a
    /// square whose cave nobody has planned yet take many times longer, see [`Self::AHEAD`].
    const JOBS_PER_THREAD: usize = 16;
    /// Publish no more columns than this per tick. The others keep their job, which also
    /// keeps new ones from starting.
    const PUBLISHED: usize = 32;

    /// The caves of all squares up to so many columns beyond a view are planned ahead. Nobody
    /// runs through a single column before that is done.
    const AHEAD: u32 = 2;

    /// Forget the jobs, grids and failures of columns that nobody watches.
    pub(crate) fn retain(&mut self, clients: &Query<'_, '_, &Interest>) {
        // The outer ring only holds what was sent before, never a new job.
        self.tasks.retain(|&column, _| {
            clients.iter().any(|interest| interest.wants(column))
        });
        let watched = |column| clients.iter().any(|i| i.covers(column));
        self.residents.retain(|&column, _| watched(column));
        // Hardly any world has a gap.
        self.failed.retain(|pos| watched(pos.column()));
        // The generator keeps the finished ones.
        self.plans.retain(|_, plan| !plan.is_finished());
    }

    /// Find the grid of a resident column, which every published column has.
    pub(crate) fn climate(&self, column: ColumnPos) -> Option<&ColumnClimate> {
        self.residents.get(&column).map(|it| &it.climate)
    }

    /// Find what nature has put into a resident column.
    pub(crate) fn native(&self, column: ColumnPos) -> Option<&Arc<Native>> {
        self.residents.get(&column).map(|it| &it.native)
    }

    /// Tell whether a cell of a resident column belongs to people who live there.
    pub(crate) fn is_claimed(&self, pos: BlockPos) -> bool {
        let resident = self.residents.get(&pos.column());
        resident.is_some_and(|it| it.estate.contains(pos))
    }

    /// Tell whether this column or one next to it is still on its way.
    pub(crate) fn is_loading_around(&self, column: ColumnPos) -> bool {
        self.tasks
            .keys()
            .any(|it| it.chebyshev_distance(column) <= 1)
    }

    /// Publish the nearest finished columns and report damaged layers.
    pub(crate) fn poll(
        mut jobs: ResMut<'_, Self>,
        clients: Query<'_, '_, &Interest>,
        mut terrain: TerrainWriter<'_, '_>,
        mut environment: ResMut<'_, Environment>,
        mut wildlife: ResMut<'_, Wildlife>,
        (clock, save): (Res<'_, WorldClock>, Res<'_, WorldSave>),
    ) {
        let Self {
            tasks,
            residents,
            failed,
            ..
        } = &mut *jobs;
        let mut finished: Vec<_> = tasks
            .iter()
            .filter(|(_, task)| task.is_finished())
            .map(|(&column, _)| column)
            .collect();
        // Every player waits for the columns around its own one first.
        finished.sort_by_cached_key(|&column| {
            clients.iter().filter_map(|it| it.distance(column)).min()
        });
        finished.truncate(Self::PUBLISHED);
        for column in finished {
            let Some(LoadedColumn {
                layers,
                changed,
                powered,
                ducts,
                hoppers,
                resident,
                fauna,
                potentials,
            }) = tasks.get_mut(&column).and_then(check_ready)
            else {
                continue;
            };
            tasks.remove(&column);
            residents.insert(column, resident);
            // The land goes on without those that nobody can read. Their file must not get lost
            // with the next save.
            let fauna = fauna.and_then(|fauna| match fauna {
                Some(fauna) => Ok(fauna),
                None => save.put_fauna_aside(column).map(|()| default()),
            });
            let fauna = fauna.inspect_err(|err| {
                tracing::error!(
                    "no animals of {column} until a restart: {err}"
                );
            });
            wildlife.load(column, fauna.ok());
            // Crossing an hour only invalidates overlays, never terrain or climate.
            if let Some(potentials) = potentials {
                environment.publish(column, potentials);
            }
            // Sample at publication because the worker may have crossed an hour.
            let catch_up = ChunkCatchUp::until(
                clock.time(),
                &environment.simulation,
                terrain.fires.blocks,
            );
            for (pos, layer) in ChunkPos::column_layers(column).zip(layers) {
                match layer {
                    // Pinned and disk snapshots share a single publication path.
                    Ok(mut chunk) => {
                        catch_up.apply(pos, &mut chunk);
                        for item in &chunk.items {
                            ItemBody::restore(&mut terrain.commands, item);
                        }
                        terrain.chunks.0.insert(pos, chunk);
                        terrain.rooms.load(pos);
                    },
                    Err(err) => {
                        tracing::error!("cannot load chunk {pos:?}: {err}");
                        failed.insert(pos);
                    },
                }
            }
            for pos in ChunkPos::column_layers(column) {
                terrain.clear_lone_halves(pos);
                terrain.rejoin_rim(pos);
                terrain.channels.load(pos, &terrain.chunks);
            }
            terrain.machinery.load(column, powered);
            terrain.ducts.load(column, ducts);
            terrain.hoppers.load(column, hoppers);
            // Use the final block, since an earlier settlement may have removed it.
            for pos in changed {
                if let Some(cell) = terrain.cell(pos) {
                    // New layers have no previous index entries.
                    terrain.after_write(pos, BlockId::AIR.into(), cell);
                }
            }
            terrain.inspect_domes();
        }
    }
}

/// Freeze the authoritative state before any background I/O can race a save.
#[derive(SystemParam)]
pub(crate) struct ColumnRequests<'w> {
    loader: ResMut<'w, ColumnLoader>,
    queue: Res<'w, SaveQueue>,
    environment: Res<'w, Environment>,
    clock: Res<'w, WorldClock>,
    // Only column jobs need access to the backing files and generator.
    save: Res<'w, WorldSave>,
    registry: Res<'w, Registry>,
    fires: Res<'w, Fires>,
}

impl ColumnRequests<'_> {
    /// Stop scanning subscriber queues as soon as all worker slots are taken.
    pub(crate) fn full(&self) -> bool {
        self.loader.tasks.len()
            >= AsyncComputeTaskPool::get().thread_num()
                * ColumnLoader::JOBS_PER_THREAD
    }

    /// Tell whether a body is inside of a damaged layer, see [`ColumnLoader::traps`].
    pub(crate) fn traps(&self, body: &Aabb) -> bool {
        self.loader.traps(body)
    }

    /// Plan the caves around a finished view, so that no column that comes into sight next has to
    /// wait for one.
    pub(crate) fn look_ahead(&mut self, center: ColumnPos, radius: u32) {
        let reach = radius.saturating_add(ColumnLoader::AHEAD);
        for square in self.save.generator.cave_squares(center, reach) {
            self.loader.plans.entry(square).or_insert_with(|| {
                let generator = Arc::clone(&self.save.generator);
                AsyncComputeTaskPool::get()
                    .spawn(async move { generator.plan_cave(square) })
            });
        }
    }

    /// Start loading a column, unless it is resident or on its way already.
    pub(crate) fn request(&mut self, column: ColumnPos) -> bool {
        let loader = &mut *self.loader;
        if loader.residents.contains_key(&column) {
            return false;
        }
        let Entry::Vacant(entry) = loader.tasks.entry(column) else {
            return false;
        };
        let mut positions = ChunkPos::column_layers(column);
        let job = ColumnJob::builder()
            .column(column)
            .pinned(std::array::from_fn(|_| {
                let pos = positions.next().expect("one position per layer");
                self.queue.pinned(pos)
            }))
            .fauna(self.queue.fauna(column))
            .registry(Arc::clone(&self.registry.0))
            .save(self.save.reader())
            .simulation(Arc::clone(&self.environment.simulation))
            .fires(self.fires.blocks)
            .time(self.clock.time())
            .build();
        entry.insert(
            AsyncComputeTaskPool::get().spawn(async move { job.run() }),
        );
        true
    }
}

#[cfg(test)]
mod tests {
    use bevy::{ecs::system::RunSystemOnce, tasks::block_on};
    use voxelith_core::{Bloomery, CellState, FireState, ItemStack};

    use super::*;
    use crate::{ChunkMap, tests::Harness};

    impl Harness {
        /// Load a column and join its job instead of publishing it.
        fn load(&mut self, column: ColumnPos) -> LoadedColumn {
            let world = self.app.world_mut();
            world
                .run_system_once(move |mut requests: ColumnRequests<'_>| {
                    assert!(requests.request(column));
                })
                .unwrap();
            let mut loader = world.resource_mut::<ColumnLoader>();
            block_on(loader.tasks.remove(&column).unwrap())
        }
    }

    /// A valid lower half may be visible or under snow, but never another species.
    #[test]
    fn plant_seam_respects_buried_partners_and_rejects_mismatches() {
        let blocks = crate::tests::Harness::pack().blocks.clone();
        let lower = blocks.id("base:grass-double-lower").unwrap();
        let upper = blocks.id("base:grass-double-upper").unwrap();
        let other = blocks.id("base:fern-large-upper").unwrap();
        let snow = blocks.id("base:snow-layer-2").unwrap();
        let mut below = Chunk::uniform(BlockId::AIR);
        let mut above = Chunk::uniform(BlockId::AIR);
        let hidden = CellState {
            block: snow,
            inner: Some(lower),
        };
        for (x, base) in [(0, lower.into()), (1, hidden)] {
            below.set_environment(LocalIndex::new(x, 31, 0), base);
            above.set_environment(LocalIndex::new(x, 0, 0), upper);
        }
        // Keep both layers in a single view, as on the loader worker.
        let mut layers = [Ok(below.clone()), Ok(above.clone())];
        SeamRepair {
            layers: &mut layers,
            blocks: &blocks,
        }
        .repair(1);
        for (layer, original) in layers.iter().zip([&below, &above]) {
            let chunk = layer.as_ref().unwrap();
            assert!(!chunk.dirty);
            assert!(Arc::ptr_eq(&chunk.cells.storage, &original.cells.storage));
            assert!(Arc::ptr_eq(&chunk.cells.inner, &original.cells.inner));
        }
        // A different upper is not a substitute. Remove both halves but keep snow.
        above.set_environment(LocalIndex(1), other);
        layers[1] = Ok(above);
        SeamRepair {
            layers: &mut layers,
            blocks: &blocks,
        }
        .repair(1);
        let [low, high] = layers.each_ref().map(|l| l.as_ref().unwrap());
        assert!(low.dirty && high.dirty);
        assert_eq!(low.cell(LocalIndex::new(1, 31, 0)), snow.into());
        assert_eq!(high.get(LocalIndex(1)), BlockId::AIR);
        assert_eq!(high.get(LocalIndex(0)), upper);
    }

    /// A missing floor releases both a stack and a buried plant, but not its snow.
    #[test]
    fn mixed_seam_settles_stacks_and_buried_plants() {
        let registry = crate::tests::Harness::pack().blocks.clone();
        let cactus = registry.id("base:cactus").unwrap();
        let snow = registry.id("base:snow-layer-2").unwrap();
        let grass = registry.id("base:grass-double-lower").unwrap();
        let tip = registry.def(grass).unwrap().half(Face::Up).unwrap();
        let mut top = Chunk::uniform(BlockId::AIR);
        for y in 0..3 {
            top.set_environment(LocalIndex::new(0, y, 0), cactus);
        }
        top.set_environment(
            LocalIndex::new(1, 0, 0),
            CellState {
                block: snow,
                inner: Some(grass),
            },
        );
        top.set_environment(LocalIndex::new(1, 1, 0), tip);
        let mut layers = [Ok(Chunk::uniform(BlockId::AIR)), Ok(top)];
        SeamRepair {
            layers: &mut layers,
            blocks: &registry,
        }
        .repair(1);
        let [below, layer] = layers.each_ref().map(|l| l.as_ref().unwrap());
        for y in 0..3 {
            assert_eq!(layer.get(LocalIndex::new(0, y, 0)), BlockId::AIR);
        }
        assert_eq!(layer.cell(LocalIndex::new(1, 0, 0)), snow.into());
        assert_eq!(layer.get(LocalIndex::new(1, 1, 0)), BlockId::AIR);
        assert!(layer.dirty);
        assert!(!below.dirty);
    }

    /// Follow a chain past its initial layer, but only through known terrain.
    #[test]
    fn mixed_seam_cascade_stops_at_a_damaged_layer() {
        let blocks = crate::tests::Harness::pack().blocks.clone();
        let cactus = blocks.id("base:cactus").unwrap();
        let fern = blocks.id("base:fern").unwrap();
        let mut stack = Chunk::uniform(BlockId::AIR);
        for y in 0..CHUNK_SIZE as u8 {
            stack.set_environment(LocalIndex::new(0, y, 0), cactus);
        }
        let mut first = stack.clone();
        first.set_environment(LocalIndex::new(1, 0, 0), fern);
        let mut layers = [
            Ok(Chunk::uniform(BlockId::AIR)),
            Ok(first),
            Ok(stack.clone()),
            Err(ServerError::World("damaged".into())),
            Ok(stack),
        ];
        // Only the bottom seam starts a check. The second stack must fall with it.
        SeamRepair {
            layers: &mut layers,
            blocks: &blocks,
        }
        .repair(1);
        let [_, first, second, _, above] = &layers;
        assert!(!above.as_ref().unwrap().dirty);
        for layer in [first, second] {
            let chunk = layer.as_ref().unwrap();
            assert!(chunk.dirty);
            assert!(
                chunk
                    .cells
                    .storage
                    .to_cells()
                    .iter()
                    .all(|&id| id == BlockId::AIR)
            );
        }
    }

    /// Pin one old layer between two newly generated layers of empty sky.
    #[test]
    fn mixed_column_repairs_only_cross_seam_dependencies() {
        let mut h = Harness::new("plant-seams");
        let world = h.app.world_mut();
        let blocks = &world.resource::<Registry>().0.blocks;
        let lower = blocks.id("base:grass-double-lower").unwrap();
        let upper = blocks.id("base:grass-double-upper").unwrap();
        let snow = blocks.id("base:snow-layer-2").unwrap();
        let single = blocks.id("base:fern").unwrap();
        let bottom = LocalIndex::new(1, 0, 3);
        let top = LocalIndex::new(2, 31, 3);
        let buried = LocalIndex::new(3, 31, 3);
        let fern = LocalIndex::new(4, 31, 3);
        let interior = LocalIndex::new(5, 4, 3);
        let mut old = Chunk::uniform(BlockId::AIR);
        old.set_edited(bottom, upper);
        old.set_edited(top, lower);
        old.set_environment(
            buried,
            CellState {
                block: snow,
                inner: Some(lower),
            },
        );
        old.set_edited(fern, single);
        // An interior half is outside the mixed seam, even if it too lacks a partner.
        old.set_edited(interior, lower);
        let time = world.resource::<WorldClock>().time();
        world.resource_mut::<SaveQueue>().enqueue(
            ChunkPos(IVec3::Y * 9),
            &mut old,
            time,
        );
        let layers = h.load(ColumnPos::default()).layers.map(Result::unwrap);
        let repaired = &layers[9];
        assert_eq!(repaired.cell(bottom), BlockId::AIR.into());
        assert_eq!(repaired.cell(top), BlockId::AIR.into());
        assert_eq!(repaired.cell(buried), snow.into());
        assert_eq!(repaired.cell(fern), single.into());
        assert_eq!(repaired.cell(interior), lower.into());
        // Repair must mark its own edit even when the source is a clean pin.
        assert!(repaired.dirty);
        assert!(!layers[8].dirty && !layers[10].dirty);
        assert_eq!(old.cell(buried).inner, Some(lower));
    }

    /// With just one slot freed per tick, both disjoint head columns must start first.
    #[test]
    fn two_clients_both_make_progress() {
        use crate::session::Session;
        use voxelith_protocol::PlayerPose;

        let mut h = Harness::new("fair");
        let world = h.app.world_mut();
        let centers = [ColumnPos::default(), ColumnPos::new(16, 0)];
        for column in centers {
            let player = world
                .spawn(
                    PlayerPose::builder()
                        .position((column.origin()).as_dvec2().extend(0.).xzy())
                        .yaw(0.)
                        .pitch(0.)
                        .build(),
                )
                .id();
            world.spawn((
                Session {
                    player,
                    allowance: default(),
                    // No validated samples yet.
                },
                Interest::builder().radius(3).build(),
            ));
        }
        // Reserve the rest of the pool independently of the host CPU count.
        let pool = AsyncComputeTaskPool::get();
        for i in 1..pool.thread_num() * ColumnLoader::JOBS_PER_THREAD {
            world.resource_mut::<ColumnLoader>().tasks.insert(
                ColumnPos::new(-100, i as i32),
                pool.spawn(std::future::pending()),
            );
        }
        let plan = world.register_system(Interest::plan);
        world.run_system(plan).unwrap();
        let mut loader = world.resource_mut::<ColumnLoader>();
        drop(loader.tasks.remove(&ColumnPos::new(-100, 1)).unwrap());
        world.run_system(plan).unwrap();
        let tasks = &world.resource::<ColumnLoader>().tasks;
        assert!(centers.iter().all(|column| tasks.contains_key(column)));
        // Whoever stands next to them has to wait as well.
        let loader = world.resource::<ColumnLoader>();
        let near = [ColumnPos::new(17, -1), ColumnPos::new(-90, 0)];
        assert_eq!(near.map(|at| loader.is_loading_around(at)), [true, false]);
    }

    /// Looking ahead plans every square around the view once, and forgets it when it is done.
    #[test]
    fn caves_beyond_the_view_are_planned() {
        let mut h = Harness::new("ahead");
        let world = h.app.world_mut();
        let mut look = || {
            let look = |mut requests: ColumnRequests<'_>| {
                requests.look_ahead(ColumnPos::default(), 3);
            };
            world.run_system_once(look).unwrap();
            let loader = world.resource::<ColumnLoader>();
            loader.plans.keys().copied().collect::<HashSet<_>>()
        };
        let planned = look();
        assert_eq!(look(), planned);
        let generator = &world.resource::<WorldSave>().generator;
        let around = generator.cave_squares(ColumnPos::default(), 3 + 2);
        assert_eq!(planned, around.collect());
        let started = std::time::Instant::now();
        while !world.resource::<ColumnLoader>().plans.is_empty() {
            assert!(started.elapsed() < std::time::Duration::from_secs(20));
            let forget =
                |mut loader: ResMut<'_, ColumnLoader>,
                 clients: Query<'_, '_, &Interest>| {
                    loader.retain(&clients);
                };
            world.run_system_once(forget).unwrap();
            std::thread::yield_now();
        }
    }

    /// A column that comes from the disk alone still knows its cave and its trees, so no tick
    /// has to plan or to generate anything.
    #[test]
    fn saved_columns_know_their_nature() {
        let mut h = Harness::new("nature");
        let generator = &h.app.world().resource::<WorldSave>().generator;
        let near = IVec2::splat(2000);
        let cave = generator.caves_in(-near, near).next().expect("a cave");
        let hall = cave.halls[0];
        for pos in ChunkPos::column_layers(hall.column()) {
            h.write_chunk(pos, &Chunk::uniform(BlockId::AIR));
        }
        let column = h.load(hall.column());
        let layers = column.layers.map(Result::unwrap);
        assert!(
            layers
                .iter()
                .all(|it| it.get(LocalIndex(0)) == BlockId::AIR)
        );
        let native = &column.resident.native;
        assert!(native.is_cave(hall));
        assert!(!native.is_cave(BlockPos(hall.0 - IVec3::Y)));
    }

    /// One tick takes over a limited number of columns, beginning around the player.
    #[test]
    fn publication_starts_nearest_and_stops_at_its_limit() {
        let mut h = Harness::new("publication");
        let world = h.app.world_mut();
        let center = ColumnPos::new(3, 0);
        world
            .spawn(Interest::builder().radius(60).center(Some(center)).build());
        let count = ColumnLoader::PUBLISHED as i32 + 8;
        // Ask for them from afar, so that their order cannot come from the requests.
        world
            .run_system_once(move |mut requests: ColumnRequests<'_>| {
                for x in (0..count).rev() {
                    assert!(requests.request(center + IVec2::X * x));
                }
            })
            .unwrap();
        let started = std::time::Instant::now();
        let mut tasks = world.resource::<ColumnLoader>().tasks.values();
        while !tasks.all(Task::is_finished) {
            assert!(started.elapsed() < std::time::Duration::from_secs(20));
            std::thread::yield_now();
            tasks = world.resource::<ColumnLoader>().tasks.values();
        }
        for limit in [count - 8, count] {
            world.run_system_once(ColumnLoader::poll).unwrap();
            let loader = world.resource::<ColumnLoader>();
            for x in 0..count {
                let column = center + IVec2::X * x;
                assert_eq!(loader.climate(column).is_some(), x < limit);
                assert_eq!(loader.tasks.contains_key(&column), x >= limit);
            }
        }
    }

    /// Publish terrain and climate even when a load was sampled before this hour.
    #[test]
    fn previous_hour_load_is_published_without_retry() {
        let mut h = Harness::new("late-column");
        let world = h.app.world_mut();
        let column = ColumnPos(IVec2::ZERO);
        // Queue at the current hour and cross the boundary before polling.
        world
            .run_system_once(move |mut requests: ColumnRequests<'_>| {
                assert!(requests.request(column));
                // The running job keeps the slot of its column.
                assert!(!requests.request(column));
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
        assert!(world.resource::<ColumnLoader>().climate(column).is_some());
    }

    /// An unsaved edit beats its file, and a damaged file spoils only its own layer.
    #[test]
    fn column_job_prefers_pins_over_files() {
        let mut h = Harness::new("column");
        let [damaged, pinned, disk] = [0, 1, 2].map(|y| ChunkPos(IVec3::Y * y));
        // Give the pinned layer a readable file so an unwanted fallback is visible.
        let saved = Chunk::uniform(BlockId(1));
        for pos in [damaged, pinned, disk] {
            h.write_chunk(pos, &saved);
        }
        std::fs::write(h.dir.join("chunks/0_0_0.bin"), b"damaged").unwrap();
        let mut edit = Chunk::uniform(BlockId::AIR);
        edit.set_edited(pinned.origin().local(), BlockId(2));
        let world = h.app.world_mut();
        let time = world.resource::<WorldClock>().time();
        world
            .resource_mut::<SaveQueue>()
            .enqueue(pinned, &mut edit, time);
        let column = h.load(ColumnPos::default());
        let [damaged, pinned, disk, ..] = &column.layers;
        assert!(damaged.is_err());
        assert_eq!(pinned.as_ref().unwrap().cells, edit.cells);
        assert_eq!(disk.as_ref().unwrap().cells, saved.cells);
        // Unknown terrain has no surface for snow or ice.
        assert!(column.potentials.is_none());
    }

    /// A pack can make another block of a chimney. What burnt below the old one goes out with
    /// all that is in there, and does not smelt while nobody looks.
    #[test]
    fn furnaces_without_a_chimney_do_not_catch_up() {
        let mut h = Harness::new("chimney");
        let content = Harness::pack();
        let fires = content.fire.unwrap();
        let def = fires.bloomery.unwrap();
        let stack = |code: &str, count| {
            let item = content.items.id(code).unwrap();
            ItemStack::fresh(item, count, &content)
        };
        let world = h.app.world_mut();
        let now = world.resource::<WorldClock>().time().total_hours;
        let begun = now - 2.;
        let mut inside = Bloomery::builder()
            .ore(stack("base:iron-nugget", 20))
            .coal(stack("base:charcoal", 1))
            .build();
        inside.light(&def, begun);
        inside.hours_left = 1.;
        let mut layers = [(); 2].map(|()| {
            let mut layer = Chunk::uniform(BlockId::AIR);
            layer.saved_time = begun;
            layer
        });
        let [low, high] = &mut layers;
        // Both chimneys are in the layer above their furnaces, but only one is good.
        for (x, chimney) in [(3, def.chimney), (9, BlockId(1))] {
            let index = LocalIndex::new(x, 31, 4);
            low.set_edited(index, def.lit);
            low.fires.insert(index, FireState::Bloomery(inside));
            high.set_edited(LocalIndex::new(x, 0, 4), chimney);
        }
        for (y, layer) in (0..).zip(&layers) {
            h.write_chunk(ChunkPos(IVec3::Y * y), layer);
        }
        let column = h.load(ColumnPos::default());
        // Nobody can tell what stands on a furnace below a damaged layer.
        let name = h.dir.join("chunks/0_1_0.bin");
        std::fs::write(name, b"damaged").unwrap();
        let blind = h.load(ColumnPos::default());
        let low = blind.layers[0].as_ref().unwrap();
        for x in [3, 9] {
            let FireState::Bloomery(left) =
                low.fires[&LocalIndex::new(x, 31, 4)]
            else {
                unreachable!("a furnace")
            };
            assert!(left.ore.is_some() && left.hours_left > 0.);
        }
        let low = column.layers[0].as_ref().unwrap();
        for (x, made) in [(3, 1), (9, 0)] {
            let index = LocalIndex::new(x, 31, 4);
            assert_eq!(low.get(index), def.cold);
            let FireState::Bloomery(left) = low.fires[&index] else {
                unreachable!("a furnace")
            };
            assert_eq!(left.blooms.map_or(0, |it| it.count), made);
            assert_eq!(left.ore.is_some(), made == 0);
            assert_eq!(left.hours_left > 0., made == 0);
        }
    }
}
