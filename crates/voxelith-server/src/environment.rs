//! Materialize seasonal overlays on worker snapshots, then commit checked deltas.
use std::{collections::VecDeque, sync::Arc};

use bevy::{
    platform::collections::{HashMap, HashSet},
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};
use typed_builder::TypedBuilder;
use voxelith_climate::{CalendarConfig, GameTime};
use voxelith_core::{
    BlockId, BlockPos, CHUNK_LAYERS, CHUNK_SIZE, COLUMN_CELLS, CellState,
    Chunk, ChunkPos, ColumnPos, Content, ContentError, EnvOffset, Farm,
    LocalIndex, WORLD_HEIGHT,
};
use voxelith_protocol::{BlockBatch, FarmView, TerrainEvent};
use voxelith_worldgen::{
    ColumnEnvironment, ColumnSurface, EnvironmentModel, Generator,
};

use crate::{
    ChunkMap, Interest, WorldClock, loader::LoadedLayers, rooms::ServerRooms,
    terrain::TerrainWriter,
};

/// The loader and hourly workers share regional history and resolved block IDs.
#[derive(TypedBuilder)]
pub(crate) struct Simulation {
    // Food uses the same weather fields as seasonal replay.
    pub(crate) model: EnvironmentModel,
    // Fruit ripeness uses the same calendar as the snow and ice replay.
    pub(crate) calendar: CalendarConfig,
    // Stubs, cuttings and bushes find what they become in here.
    pub(crate) content: Arc<Content>,
}

/// Compare the complete cell before publishing a worker's change.
#[derive(TypedBuilder)]
pub(crate) struct CellChange {
    pub index: LocalIndex,
    pub expected: CellState,
    pub new: CellState,
    /// A plant that has grown back stays, unlike snow, ice and ripe berries, which every
    /// reload works out again. Its halves can lie in two layers with files of their own.
    #[builder(default)]
    pub grown: bool,
    /// The hour from which a grown plant counts on, if it needs one.
    #[builder(default)]
    tended: Option<u32>,
}

/// The changes of one layer, at most one for each cell.
#[derive(Default)]
pub(crate) struct LayerChanges {
    pub list: Vec<CellChange>,
    /// Where in the list the change of a cell is.
    places: HashMap<LocalIndex, usize>,
    /// How much shoveled snow counted before and after some hours over a crop, which can
    /// include a thaw that nobody sees any more in this one.
    pub thaws: Vec<(LocalIndex, EnvOffset, EnvOffset)>,
}

impl LayerChanges {
    /// Add the change of a cell that has none yet.
    pub(crate) fn push(&mut self, change: CellChange) {
        self.places.insert(change.index, self.list.len());
        self.list.push(change);
    }

    /// Tell whether something happens to this cell already.
    pub(crate) fn contains(&self, index: LocalIndex) -> bool {
        self.places.contains_key(&index)
    }

    /// Let a plant change in the same batch in which snow may come or go around it.
    pub(crate) fn turn(
        &mut self,
        index: LocalIndex,
        old: CellState,
        plant: BlockId,
    ) -> &mut CellChange {
        if !self.contains(index) {
            self.push(
                CellChange::builder()
                    .index(index)
                    .expected(old)
                    .new(old)
                    .build(),
            );
        }
        let place = self.places.get(&index).copied();
        let change = place.and_then(|place| self.list.get_mut(place));
        let change = change.expect("a change for this cell");
        change.new = change.new.with_occupant(plant);
        change
    }
}

/// What some hours have made of one cell of farmland.
#[derive(TypedBuilder)]
pub(crate) struct FarmChange {
    index: LocalIndex,
    expected: Farm,
    new: Farm,
    /// A reload could not work this out again from the last record on the disk.
    durable: bool,
}

impl FarmChange {
    /// Write the record, unless somebody was faster, and tell what players see of it now.
    ///
    /// The glass is nobody's work and can change with a roof in another column. Its last value
    /// stays, or the crop of this hour would come without the record that goes with it.
    pub(crate) fn apply(
        &self,
        chunk: &mut Chunk,
    ) -> Option<(LocalIndex, FarmView)> {
        let farm = chunk.farms.get_mut(&self.index)?;
        let old = *farm;
        let mut expected = self.expected;
        expected.glass = old.glass;
        if old != expected {
            return None;
        }
        *farm = self.new;
        farm.glass = old.glass;
        chunk.dirty |= self.durable;
        let view = FarmView::from(&*farm);
        (view != FarmView::from(&old)).then_some((self.index, view))
    }
}

/// Keep each layer's checked changes with the potentials that produced them.
pub(crate) struct ColumnUpdate {
    pub potentials: Arc<ColumnEnvironment>,
    changes: [LayerChanges; CHUNK_LAYERS as usize],
    farms: [Vec<FarmChange>; CHUNK_LAYERS as usize],
}

impl Simulation {
    /// How many hours a crash can leave to work out again.
    const CHECKPOINT: u32 = 12;

    /// Tell whether the time from one hour to a later one includes one in which a column is
    /// saved even if nothing but the age of its farmland and its food has changed. The
    /// columns take turns, so that not all of them need the disk in the same hour.
    pub(crate) fn is_checkpoint(
        column: ColumnPos,
        before: i64,
        after: i64,
    ) -> bool {
        let turn = i64::from(column.x + column.y * 5);
        let period =
            |hour: i64| (hour + turn).div_euclid(Self::CHECKPOINT.into());
        period(before) != period(after)
    }

    /// Materialize before publication, without inferring surfaces across corrupt layers.
    pub(crate) fn materialize(
        &self,
        layers: &mut LoadedLayers,
        column: ColumnPos,
        time: GameTime,
        changed: &mut Vec<BlockPos>,
    ) -> Option<Arc<ColumnEnvironment>> {
        let snapshot = layers.each_ref().map(|layer| layer.as_ref().ok());
        if snapshot.iter().any(Option::is_none) {
            return None;
        }
        let update = self.compute(
            column,
            snapshot.map(|chunk| chunk.expect("complete column")),
            time,
        );
        for (i, (pos, chunk)) in ChunkPos::column_layers(column)
            .zip(layers.iter_mut().flatten())
            .enumerate()
        {
            // Settle cross-layer attachments after publication, never on a partial snapshot.
            changed.extend(
                update
                    .apply(i, chunk)
                    .into_iter()
                    .map(|it| pos.block(it.index)),
            );
            // Nobody has seen this farmland yet.
            update.settle(i, chunk);
        }
        Some(update.potentials)
    }

    /// Scan exposed snow and ice separately from bushes at any height.
    #[expect(
        clippy::indexing_slicing,
        reason = "surface heights and cell indices are bounded by the fixed column dimensions"
    )]
    pub fn compute(
        &self,
        column: ColumnPos,
        layers: [&Chunk; CHUNK_LAYERS as usize],
        time: GameTime,
    ) -> ColumnUpdate {
        let blocks = &self.model.blocks;
        let surface = ColumnSurface::from_column(
            &layers.map(|c| c.cells.storage.as_ref()),
            blocks,
        );
        let potentials = self.model.column(column, &surface, time);
        let mut changes = std::array::from_fn(|_| LayerChanges::default());
        for cell in 0..COLUMN_CELLS {
            // A roof and the lake below it may both change in this update.
            let snow_y = surface.support[cell]
                .map(|y| y + 1)
                .filter(|&y| y < WORLD_HEIGHT);
            for (height, snow) in [(snow_y, true), (surface.lake[cell], false)]
            {
                let Some(y) = height else { continue };
                let layer = (y / CHUNK_SIZE).cast_unsigned() as usize;
                let index = LocalIndex::from_column(
                    cell,
                    (y % CHUNK_SIZE).cast_unsigned() as u8,
                );
                let chunk = layers[layer];
                let old = chunk.cell(index);
                // Ignore expired history before deciding the first visible block.
                let offsets = chunk
                    .env_offsets
                    .get(&index)
                    .filter(|offset| !offset.expired(potentials.year))
                    .copied()
                    .unwrap_or_default();
                // Offsets above the current potential also yield zero layers or
                // liquid water. Clamp the stored values only on successful apply.
                // The negotiated palette owns burial, freezing and thaw.
                let new = if snow {
                    let depth = potentials.snow_layers(cell, offsets.snow);
                    blocks.snow_cell(old, depth)
                } else {
                    let frozen = potentials.frozen(cell, offsets.ice);
                    blocks.lake_cell(old, frozen)
                };
                if let Some(new) = new.filter(|&new| new != old) {
                    changes[layer].push(
                        CellChange::builder()
                            .index(index)
                            .expected(old)
                            .new(new)
                            .build(),
                    );
                }
            }
        }
        // Include roofed bushes at any height in the same checked batch.
        for ((pos, chunk), changes) in ChunkPos::column_layers(column)
            .zip(layers)
            .zip(&mut changes)
        {
            self.ripen(chunk, pos, time, changes);
        }
        self.regrow(column, layers, time, &mut changes);
        let farms =
            self.cultivate(column, layers, &surface, &potentials, &mut changes);
        ColumnUpdate {
            potentials: Arc::new(potentials),
            changes,
            farms,
        }
    }
}

impl ColumnUpdate {
    /// Persist offset decay while keeping purely seasonal block changes clean.
    #[expect(
        clippy::indexing_slicing,
        reason = "horizontal indices are reduced modulo the grid size"
    )]
    pub fn apply(&self, layer: usize, chunk: &mut Chunk) -> Vec<&CellChange> {
        if !chunk.env_offsets.is_empty() {
            let offsets = Arc::make_mut(&mut chunk.env_offsets);
            for (index, expected, new) in &self.changes[layer].thaws {
                // Somebody may have shoveled again while the job ran.
                if let Some(offset) = offsets.get_mut(index)
                    && offset == expected
                {
                    *offset = *new;
                    chunk.dirty = true;
                }
            }
            offsets.retain(|index, offset| {
                let cell = index.column();
                let changed = offset.decay(
                    self.potentials.snow[cell],
                    self.potentials.ice[cell],
                );
                let keep = !offset.expired(self.potentials.year)
                    && (offset.snow > 0. || offset.ice > 0.);
                // An offset-only edit still needs a save even if the block stays air.
                chunk.dirty |= changed || !keep;
                keep
            });
        }
        let mut applied = Vec::new();
        for change in &self.changes[layer].list {
            // A same-block edit can remove an inner block while the job runs.
            if chunk.cell(change.index) == change.expected {
                if change.grown {
                    match change.tended {
                        Some(hour) => chunk.tended.insert(change.index, hour),
                        None => chunk.tended.remove(&change.index),
                    };
                    chunk.set_edited(change.index, change.new);
                } else {
                    chunk.set_environment(change.index, change.new);
                }
                applied.push(change);
            }
        }
        applied
    }

    /// Settle the farmland of a layer, and list what players see of it now.
    #[expect(
        clippy::indexing_slicing,
        reason = "callers count the layers of a column"
    )]
    pub(crate) fn settle(
        &self,
        layer: usize,
        chunk: &mut Chunk,
    ) -> Vec<(LocalIndex, FarmView)> {
        let farms = self.farms[layer].iter();
        farms.filter_map(|change| change.apply(chunk)).collect()
    }

    /// Write the finished hour into the world, and tell everybody who can see the column.
    pub(crate) fn publish(
        self,
        column: ColumnPos,
        terrain: &mut TerrainWriter<'_, '_>,
    ) -> Arc<ColumnEnvironment> {
        for (layer, pos) in ChunkPos::column_layers(column).enumerate() {
            let Some(chunk) = terrain.chunks.0.get_mut(&pos) else {
                continue;
            };
            let changes = self.apply(layer, chunk);
            let farms = self.settle(layer, chunk);
            terrain.show_farms(pos, farms);
            if changes.is_empty() {
                continue;
            }
            // Publish first, because settling can edit the same cells again.
            // Move the full batch to the event and retain only its indices.
            let settle: Vec<_> = changes.iter().map(|it| it.index).collect();
            let blocks = &terrain.registry.0.blocks;
            let stirs = |it: &&&CellChange| {
                !blocks.airs_alike(it.expected.block, it.new.block)
            };
            let stirred = changes.iter().filter(stirs).map(|it| it.index);
            terrain.rooms.edit(pos, stirred);
            let changes = changes.iter().map(|it| (it.index, it.new));
            let changes = changes.collect();
            Interest::broadcast(
                &terrain.clients,
                &mut terrain.events,
                pos,
                TerrainEvent::Batch(BlockBatch {
                    chunk: pos,
                    changes,
                }),
            );
            // Thaw can remove a ceiling as well as a floor. Read both
            // neighbors live because earlier settlements may have changed them.
            for index in settle {
                terrain.machinery.disturb(pos.block(index));
                terrain.settle_neighbors(pos.block(index));
            }
        }
        self.potentials
    }
}

/// One hourly job, and how much of the budget it takes.
pub(crate) struct Job {
    task: Task<ColumnUpdate>,
    farms: usize,
}

/// Bound snapshot copies and worker lifetimes independently of view distance.
#[derive(Resource, TypedBuilder)]
pub(crate) struct Environment {
    pub simulation: Arc<Simulation>,
    // Only the overlay scheduler owns this cursor.
    last_hour: i64,
    #[builder(default)]
    pending: VecDeque<ColumnPos>,
    #[builder(default)]
    running: HashMap<ColumnPos, Job>,
    #[builder(default)]
    cache: HashMap<ColumnPos, Arc<ColumnEnvironment>>,
    /// The columns that have caught up in this tick. No field of theirs can be behind again
    /// before the next one, however many clicks and edits still come.
    #[builder(default)]
    fresh: HashSet<ColumnPos>,
    /// So much of its scarcest nutrient has to be missing from medium soil that somebody must
    /// have farmed there: two thirds of what the most modest crop takes.
    pub(crate) worked_soil: f32,
}

impl Environment {
    const BUDGET: usize = 32;
    /// The cells of farmland in all running jobs together. The main thread looks at the
    /// water of each one, copies it, and writes it back. A single column may have more.
    const FARM_BUDGET: usize = 1024;
    /// How many rooms around farmland one tick searches before the next column has to wait. A
    /// column always gets all of its own. A house of glass as large as they get takes a third of a
    /// millisecond.
    const ROOM_BUDGET: usize = 8;

    /// Validate overlay definitions before any worker can use the world.
    pub fn new(
        generator: Arc<Generator>,
        content: &Arc<Content>,
        calendar: CalendarConfig,
        time: GameTime,
    ) -> Result<Self, ContentError> {
        let needs = content.blocks.iter().filter_map(|(_, def)| {
            Some(def.crop()?.needs.into_iter().fold(0., f32::max))
        });
        let least = needs.filter(|&it| it > 0.).fold(f32::INFINITY, f32::min);
        Ok(Self::builder()
            .simulation(Arc::new(
                Simulation::builder()
                    // Replay must use the same calendar as the server clock.
                    .model(EnvironmentModel::new(
                        generator,
                        &content.blocks,
                        calendar,
                    )?)
                    .calendar(calendar)
                    .content(Arc::clone(content))
                    .build(),
            ))
            .last_hour(time.whole_hours())
            .worked_soil(least * (2. / 3.))
            .build())
    }

    /// Keep completed terrain even when its snow needs an immediate hourly refresh.
    pub fn publish(
        &mut self,
        column: ColumnPos,
        potentials: Arc<ColumnEnvironment>,
    ) {
        // If the clock just advanced, schedule will rebuild the queue from the cache.
        if potentials.hour != self.last_hour && !self.pending.contains(&column)
        {
            self.pending.push_back(column);
        }
        self.cache.insert(column, potentials);
        // The disk can have older fields than the ones that were here before.
        self.fresh.remove(&column);
    }

    /// Cancel work that could otherwise target a later incarnation of a layer.
    pub fn retain(&mut self, resident: impl Fn(ColumnPos) -> bool) {
        self.running.retain(|&column, _| resident(column));
        self.pending.retain(|&column| resident(column));
        self.cache.retain(|&column, _| resident(column));
    }

    /// Tell whether the surface of a lake freezes at this hour, whoever breaks the ice.
    pub(crate) fn freezes(&self, lake: BlockPos) -> bool {
        let env = self.cache.get(&lake.column());
        env.is_some_and(|it| it.frozen(lake.local().column(), 0.))
    }

    /// Record a removal against the last visible potential and return what it exposes.
    pub fn break_block(
        &self,
        pos: BlockPos,
        chunk: &mut Chunk,
        year: u32,
    ) -> CellState {
        let blocks = &self.simulation.model.blocks;
        let index = pos.local();
        let old = chunk.cell(index);
        let ice = old.block == blocks.ice;
        let snow = blocks.is_snow_layer(old.block);
        if (ice || snow)
            && let Some(env) = self.cache.get(&pos.column())
        {
            let cell = index.column();
            // A player can mine an older visible snapshot just after New Year.
            let potential = if ice { &env.ice } else { &env.snow };
            let potential = *potential.get(cell).expect("column cell");
            if potential > 0. {
                let offset = Arc::make_mut(&mut chunk.env_offsets)
                    .entry(index)
                    .or_default();
                // Manually placed overlays must not renew a removal at the same level.
                if offset.expired(year) {
                    *offset = default();
                }
                let channel = if ice {
                    &mut offset.ice
                } else {
                    &mut offset.snow
                };
                if potential > *channel {
                    *channel = potential;
                    offset.year = year;
                }
            }
        }
        // Mining an overlay is an early thaw, which spares whatever is inside.
        let thawed = if ice {
            blocks.lake_cell(old, false)
        } else if snow {
            blocks.snow_cell(old, 0)
        } else {
            None
        };
        thawed.unwrap_or_else(|| old.vacated().into())
    }

    /// The hour that all settled farmland has reached, or is about to.
    pub(crate) fn hour(&self) -> u32 {
        u32::try_from(self.last_hour).unwrap_or_default()
    }

    /// Recompute a running snapshot if an edit changed support or exposure elsewhere.
    pub fn edited(&mut self, column: ColumnPos) {
        if self.running.remove(&column).is_some() {
            self.pending.push_back(column);
        }
    }

    /// Bound both the number of snapshots copied and the completions per tick.
    ///
    /// Only a column with farmland touches the map, so any other tick leaves it unchanged.
    fn schedule(
        &mut self,
        time: GameTime,
        chunks: &mut ResMut<'_, ChunkMap>,
        rooms: &mut ServerRooms,
    ) {
        let hour = time.whole_hours();
        let Self {
            simulation,
            last_hour,
            pending,
            running,
            cache,
            ..
        } = self;
        if *last_hour != hour {
            // A time jump supersedes unfinished work, including across anchors.
            *last_hour = hour;
            running.clear();
            // Whoever has waited since the hour before goes first, however fast time runs.
            let waiting: HashSet<_> = pending.iter().copied().collect();
            let rest = cache.keys().filter(|&it| !waiting.contains(it));
            pending.extend(rest.copied());
        }
        let searched = rooms.searches();
        let mut load: usize = running.values().map(|job| job.farms).sum();
        // Keep the queue lightweight: copy at most one budget of columns at once.
        while running.len() < Self::BUDGET {
            let Some(column) = pending.pop_front() else {
                break;
            };
            let Some(mut layers) = chunks.column(column) else {
                continue;
            };
            let farms = layers.iter().map(|chunk| chunk.farms.len()).sum();
            if farms > 0 {
                if load > 0 && load + farms > Self::FARM_BUDGET {
                    // The next ticks go on from here.
                    pending.push_front(column);
                    break;
                }
                load += farms;
                chunks.irrigate(column, simulation);
                rooms.glaze(column, chunks, &simulation.content.blocks);
                layers = chunks.column(column).expect("complete column");
            }
            // Leave out drops, fires and chests, which the scan never reads.
            let snapshot = layers.map(|chunk| {
                Chunk::builder()
                    .cells(chunk.cells.clone())
                    .env_offsets(Arc::clone(&chunk.env_offsets))
                    .tended(chunk.tended.clone())
                    .farms(chunk.farms.clone())
                    .build()
            });
            let worker = Arc::clone(simulation);
            let task = AsyncComputeTaskPool::get().spawn(async move {
                worker.compute(column, snapshot.each_ref(), time)
            });
            running.insert(column, Job { task, farms });
            // A large greenhouse takes longer to search than all of its fields to count.
            if rooms.searches() - searched >= Self::ROOM_BUDGET {
                break;
            }
        }
    }

    /// Bring the farmland of a column up to this hour, before somebody changes anything there.
    ///
    /// The hours that no job has settled yet belong to the old roof, water and crop. This is
    /// the same work as that of the job, which has nothing left to do afterwards.
    pub(crate) fn catch_up(
        &mut self,
        column: ColumnPos,
        terrain: &mut TerrainWriter<'_, '_>,
    ) {
        if !self.fresh.insert(column) {
            return;
        }
        let hour = self.hour();
        let behind = |chunk: &Chunk| {
            chunk.farms.values().any(|farm| farm.settled < hour)
        };
        if !terrain
            .chunks
            .column(column)
            .is_some_and(|layers| layers.into_iter().any(behind))
        {
            return;
        }
        tracing::debug!("settled {column} up to hour {hour} before an edit");
        let simulation = Arc::clone(&self.simulation);
        terrain.chunks.irrigate(column, &simulation);
        terrain.glaze(column);
        let layers = terrain.chunks.column(column).expect("complete column");
        let time = GameTime::from(hour);
        let update = simulation.compute(column, layers, time);
        self.running.remove(&column);
        self.cache.insert(column, update.publish(column, terrain));
    }

    /// Advance only complete columns and publish one delta per subscribed layer.
    pub fn hourly(
        mut env: ResMut<'_, Self>,
        clock: Res<'_, WorldClock>,
        mut terrain: TerrainWriter<'_, '_>,
    ) {
        env.fresh.clear();
        let Self { running, cache, .. } = &mut *env;
        running.retain(|&column, job| {
            let Some(update) = check_ready(&mut job.task) else {
                return true;
            };
            cache.insert(column, update.publish(column, &mut terrain));
            false
        });
        // A new hour cancels only what has not been ready by now.
        env.schedule(clock.time(), &mut terrain.chunks, &mut terrain.rooms);
        terrain.show_glass();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use voxelith_core::WorldBorder;
    use voxelith_core::{BlockRegistry, Climate};
    use voxelith_protocol::ColumnClimate;
    use voxelith_worldgen::WorldGenConfig;

    /// Keep the worker and the editable column separate to control race ordering.
    struct Harness {
        env: Environment,
        layers: [Chunk; CHUNK_LAYERS as usize],
        content: Arc<Content>,
    }

    impl Harness {
        /// Prepare a winter roof spanning a chunk seam above two editable cells.
        fn new() -> Self {
            let path = Path::new(BlockRegistry::BUNDLED_CONTENT);
            // Resolve the test palette through the server startup loader.
            let content = crate::tests::Harness::pack();
            let registry = &content.blocks;
            let config = WorldGenConfig::load(path, registry).unwrap();
            let generator = Arc::new(Generator::new(
                42,
                WorldBorder::DEFAULT_RADIUS,
                config,
            ));
            let mut layers =
                std::array::from_fn(|_| Chunk::uniform(BlockId::AIR));
            layers[4] = Chunk::uniform(registry.id("base:granite").unwrap());
            let env = Environment::new(
                generator,
                &content,
                CalendarConfig::default(),
                CalendarConfig::default().new_world_in(Default::default()),
            )
            .unwrap();
            Self {
                env,
                layers,
                content,
            }
        }
    }

    /// Even a sheltered bush follows the local calendar and ignores stale jobs.
    #[test]
    fn bush_ripens_in_local_summer_only() {
        let mut h = Harness::new();
        let green = h.content.blocks.id("base:berry-bush-blueberry").unwrap();
        let ripe = h
            .content
            .blocks
            .id("base:berry-bush-blueberry-ripe")
            .unwrap();
        let bush = LocalIndex::new(4, 1, 7);
        let roof = LocalIndex::new(4, 4, 7);
        let stone = h.content.blocks.id("base:granite").unwrap();
        h.layers[5].set_environment(roof, stone);
        for (z, month, old, expected) in [
            (0, 7, green, ripe),
            (0, 5, ripe, green),
            (800, 1, green, ripe),
            (800, 7, ripe, green),
        ] {
            h.layers[5].set_environment(bush, old);
            let update = h.env.simulation.compute(
                ColumnPos::new(0, z),
                h.layers.each_ref(),
                GameTime {
                    total_hours: f64::from(month - 1) * 9. * 24.,
                },
            );
            update.apply(5, &mut h.layers[5]);
            assert_eq!(h.layers[5].get(bush), expected);
            assert!(!h.layers[5].dirty);
            // A mined or replaced bush must not reappear when a job finishes.
            h.layers[5].set_environment(bush, stone);
            update.apply(5, &mut h.layers[5]);
            assert_eq!(h.layers[5].get(bush), stone);
        }
    }

    /// Only the picked bush waits until the season of the next year.
    #[test]
    fn picked_bush_stays_unripe_until_next_year() {
        let mut h = Harness::new();
        let green = h.content.blocks.id("base:berry-bush-blueberry").unwrap();
        let ripe = h
            .content
            .blocks
            .id("base:berry-bush-blueberry-ripe")
            .unwrap();
        let bush = LocalIndex(0);
        // Noon of the first day of July.
        h.layers[5].tended.insert(bush, 6 * 9 * 24 + 12);
        h.layers[5].set_environment(bush, green);
        h.layers[5].set_environment(LocalIndex(1), green);
        for (month, expected) in [(7, green), (8, green), (19, ripe)] {
            let update = h.env.simulation.compute(
                ColumnPos::default(),
                h.layers.each_ref(),
                GameTime {
                    total_hours: f64::from(month - 1) * 9. * 24.,
                },
            );
            update.apply(5, &mut h.layers[5]);
            assert_eq!(h.layers[5].get(bush), expected);
            assert_eq!(h.layers[5].get(LocalIndex(1)), ripe);
            assert!(!h.layers[5].dirty);
        }
    }

    impl Harness {
        /// Run one hourly job on a column and commit it.
        fn pass(&mut self, column: ColumnPos, hour: u32) {
            let time = GameTime {
                total_hours: f64::from(hour),
            };
            let update = self.env.simulation.compute(
                column,
                self.layers.each_ref(),
                time,
            );
            for (i, layer) in self.layers.iter_mut().enumerate() {
                update.apply(i, layer);
            }
        }

        /// Find a column where a cutting fares like this, between a pole and the equator.
        fn column_for(&self, cutting: BlockId, climate: Climate) -> ColumnPos {
            let blocks = &self.content.blocks;
            let growth = blocks.def(cutting).unwrap().regrows().unwrap();
            let model = &self.env.simulation.model;
            (-930..620)
                .step_by(5)
                .flat_map(|z| (0..20).map(move |x| ColumnPos::new(x * 40, z)))
                .find(|&column| {
                    let grid = (column, &model.climate(column)).into();
                    let pos = ChunkPos::column_layers(column)
                        .nth(5)
                        .unwrap()
                        .block(LocalIndex(0));
                    let (mean, rain) = ColumnClimate::annual_at(&grid, pos);
                    growth.climate(blocks, mean, rain) == climate
                })
                .expect("a place with this climate")
        }
    }

    /// Every shipped berry ripens in the months of its file, half a year later in the south.
    #[test]
    fn berries_ripen_in_their_local_months() {
        let mut h = Harness::new();
        let content = Arc::clone(&h.content);
        let berries: Vec<_> = content
            .blocks
            .iter()
            .filter_map(|(id, def)| {
                def.berry().filter(|berry| berry.green == id)
            })
            .collect();
        assert_eq!(berries.len(), 4);
        let at = |i: usize| LocalIndex(i as u16);
        for (z, shift) in [(0, 0), (800, 6)] {
            for (i, berry) in berries.iter().enumerate() {
                h.layers[5].set_environment(at(i), berry.green);
            }
            for month in 0..24 {
                h.pass(ColumnPos::new(0, z), month * 9 * 24);
                let local = (month + shift) % 12 + 1;
                for (i, berry) in berries.iter().enumerate() {
                    let ripe = h.layers[5].get(at(i)) == berry.ripe;
                    let season = berry.months.contains(&local);
                    assert_eq!(ripe, season, "{berry:?} {z} {month}");
                }
            }
        }
    }

    /// The southern season of the acerola spans New Year and still bears only once.
    #[test]
    fn a_season_around_new_year_bears_once() {
        let mut h = Harness::new();
        let id = |code| h.content.blocks.id(code).unwrap();
        let green = id("base:berry-bush-acerola");
        let ripe = id("base:berry-bush-acerola-ripe");
        let (picked, other) = (LocalIndex(0), LocalIndex(1));
        h.layers[5].set_environment(picked, green);
        h.layers[5].set_environment(other, green);
        let month = |month: u32| (month - 1) * 9 * 24;
        // November of the first year, in local May.
        h.layers[5].tended.insert(picked, month(11) + 30);
        for (now, expected) in [
            (11, green),
            (12, green),
            (13, green),
            (16, green),
            (17, green),
            (21, green),
            // The next local April is October.
            (22, ripe),
        ] {
            h.pass(ColumnPos::new(0, 800), month(now) + 40);
            assert_eq!(h.layers[5].get(picked), expected, "month {now}");
            let season = !(17..22).contains(&now);
            let expected = if season { ripe } else { green };
            assert_eq!(h.layers[5].get(other), expected, "month {now}");
        }
    }

    /// A cutting always grows where the climate suits it, and always dies elsewhere.
    #[test]
    fn cuttings_follow_the_climate() {
        let mut h = Harness::new();
        let id = |code| h.content.blocks.id(code).unwrap();
        let cutting = id("base:strawberry-cutting");
        let bush = id("base:berry-bush-strawberry");
        let dead = id("base:dead-bush");
        // December, when no bush of the northern half bears fruit.
        let planted = 11 * 9 * 24;
        for (climate, expected) in [
            (Climate::Suitable, bush),
            (Climate::TooCold, dead),
            (Climate::TooHot, dead),
            (Climate::TooDry, dead),
        ] {
            let column = h.column_for(cutting, climate);
            for i in 0..COLUMN_CELLS as u16 {
                h.layers[5].set_environment(LocalIndex(i), cutting);
                h.layers[5].tended.insert(LocalIndex(i), planted);
            }
            h.pass(column, planted + 10 * 24 - 1);
            let grown = |h: &Harness| {
                let cells = (0..COLUMN_CELLS as u16).map(LocalIndex);
                cells.filter(|&i| h.layers[5].get(i) != cutting).count()
            };
            assert_eq!(grown(&h), 0, "{climate:?} at {column}");
            // Neighbours take their turns.
            h.pass(column, planted + 12 * 24);
            assert!((1..COLUMN_CELLS).contains(&grown(&h)), "{climate:?}");
            h.pass(column, planted + 14 * 24 + 1);
            // The climate can change within the column, but never at its first cell.
            // Snow can already lie on what has died.
            let first = h.layers[5].cell(LocalIndex(0)).occupant();
            assert_eq!(first, expected, "{column}");
            assert_eq!(grown(&h), COLUMN_CELLS);
            assert!(h.layers[5].tended.is_empty() && h.layers[5].dirty);
            h.layers[5] = Chunk::uniform(BlockId::AIR);
        }
    }

    /// A bush that grew up in the middle of a season waits for the next one, whether or not
    /// anybody was there to see it.
    #[test]
    fn a_new_bush_bears_in_its_next_season() {
        let mut h = Harness::new();
        let id = |code| h.content.blocks.id(code).unwrap();
        let cutting = id("base:strawberry-cutting");
        let green = id("base:berry-bush-strawberry");
        let ripe = id("base:berry-bush-strawberry-ripe");
        let column = h.column_for(cutting, Climate::Suitable);
        let z = column.y * CHUNK_SIZE;
        let hemisphere = voxelith_climate::Latitude::at(z).hemisphere;
        // The first day of a local month, which has nine days.
        let month = |local: u32| (local - 1 + hemisphere.month_shift()) * 216;
        let index = LocalIndex(0);
        // Strawberries bear in May and June, and a cutting takes up to fourteen days.
        for (planted, looks) in [
            // Grown in May: nothing before the next May.
            (
                month(4),
                [
                    (month(5) + 150, green),
                    (month(6) + 215, green),
                    (month(9), green),
                    (month(17), ripe),
                ],
            ),
            // Grown in February: the first season is still to come.
            (
                month(1),
                [
                    (month(3), green),
                    (month(5), ripe),
                    (month(6), ripe),
                    (month(7), green),
                ],
            ),
        ] {
            // The visitor comes every hour, now and then, or once at the very end.
            for (last, (hour, expected)) in looks.into_iter().enumerate() {
                for visits in [vec![], vec![0], (0..last).collect()] {
                    h.layers[5].set_environment(index, cutting);
                    h.layers[5].tended.insert(index, planted);
                    for visit in visits.into_iter().filter(|&i| i < last) {
                        h.pass(column, looks[visit].0);
                        h.pass(column, looks[visit].0 + 1);
                    }
                    h.pass(column, hour);
                    let block = h.layers[5].get(index);
                    assert_eq!(block, expected, "{planted} at {hour}");
                }
            }
        }
    }

    /// Snow lies beside a cutting and on the block above it, and it grows all the same.
    #[test]
    fn snow_does_not_stop_a_cutting() {
        let mut h = Harness::new();
        let id = |code| h.content.blocks.id(code).unwrap();
        let cutting = id("base:lingonberry-cutting");
        let bush = id("base:berry-bush-lingonberry");
        let roof = id("base:granite");
        let column = h.column_for(cutting, Climate::Suitable);
        let planted = 11 * 9 * 24;
        let [open, roofed, bare] = [0, 1, 2].map(LocalIndex);
        for index in [open, roofed] {
            h.layers[5].set_environment(index, cutting);
            h.layers[5].tended.insert(index, planted);
        }
        let above = LocalIndex(roofed.0 + COLUMN_CELLS as u16);
        h.layers[5].set_environment(above, roof);
        let mut snowed = false;
        for day in 1..10 {
            h.pass(column, planted + day * 24);
            let snow = &h.env.simulation.model.blocks;
            snowed |= snow.is_snow_layer(h.layers[5].get(bare));
            for index in [open, roofed] {
                assert_eq!(h.layers[5].cell(index), cutting.into());
            }
        }
        assert!(snowed, "no snow at {column}");
        h.pass(column, planted + 14 * 24 + 1);
        for index in [open, roofed] {
            assert_eq!(h.layers[5].cell(index), bush.into());
        }
    }

    /// Rebreaking placed snow at the same potential must not renew an old removal.
    #[test]
    fn removal_year_changes_only_on_a_raise() {
        let mut h = Harness::new();
        let column = ColumnPos::new(0, -320);
        let update = h.env.simulation.compute(
            column,
            h.layers.each_ref(),
            GameTime { total_hours: 2700. },
        );
        h.env.publish(column, update.potentials);
        let index = LocalIndex(0);
        let pos = ChunkPos::column_layers(column).nth(5).unwrap().block(index);
        let id = h.env.simulation.model.blocks.snow[1];
        let chunk = &mut h.layers[5];
        chunk.set_environment(index, id);
        h.env.break_block(pos, chunk, 2);
        h.env.break_block(pos, chunk, 3);
        assert_eq!(chunk.env_offsets[&index].year, 2);
        Arc::make_mut(&mut chunk.env_offsets)
            .get_mut(&index)
            .unwrap()
            .snow = 0.5;
        h.env.break_block(pos, chunk, 3);
        assert_eq!(chunk.env_offsets[&index].year, 3);
    }

    /// An offset can shrink while the visible cell remains air and needs no delta.
    #[test]
    fn partial_thaw_dirties_only_changed_offsets() {
        let mut h = Harness::new();
        let index = LocalIndex(0);
        let mut update = h.env.simulation.compute(
            ColumnPos::new(0, -320),
            h.layers.each_ref(),
            GameTime { total_hours: 0. },
        );
        let chunk = &mut h.layers[5];
        Arc::make_mut(&mut chunk.env_offsets).insert(
            index,
            voxelith_core::EnvOffset {
                snow: 3.,
                ice: 0.,
                year: 1,
            },
        );
        // Below the placement threshold there is no new block to trigger a save.
        Arc::get_mut(&mut update.potentials).unwrap().snow.fill(0.5);
        assert!(update.apply(5, chunk).is_empty());
        assert!(chunk.dirty);
        assert_eq!(chunk.env_offsets[&index].snow.to_bits(), 0.5_f32.to_bits());
        chunk.dirty = false;
        assert!(update.apply(5, chunk).is_empty());
        assert!(!chunk.dirty);
    }

    /// A previous-hour result published after the clock tick must join the refresh queue.
    #[test]
    fn late_column_refreshes_in_the_current_hour() {
        let Harness {
            mut env, layers, ..
        } = Harness::new();
        let column = ColumnPos::new(0, -320);
        let stale = env.simulation.compute(
            column,
            layers.each_ref(),
            GameTime { total_hours: 0. },
        );
        env.publish(column, stale.potentials);
        assert_eq!(env.pending.pop_front(), Some(column));
        assert!(env.pending.is_empty());
        let fresh = env.simulation.compute(
            column,
            layers.each_ref(),
            CalendarConfig::default().new_world_in(Default::default()),
        );
        env.publish(column, fresh.potentials);
        assert!(env.pending.is_empty());
    }

    /// Complete a burst larger than one tick without depending on task timing.
    #[test]
    fn hourly_work_respects_column_budget() {
        let Harness {
            mut env, layers, ..
        } = Harness::new();
        let mut chunks = ChunkMap::default();
        // Span the snowy regions on both sides of the origin.
        for x in -16..=16 {
            let column = ColumnPos::new(x, -320);
            let initial = env.simulation.compute(
                column,
                layers.each_ref(),
                GameTime { total_hours: 0. },
            );
            env.publish(column, initial.potentials);
            chunks
                .0
                .extend(ChunkPos::column_layers(column).zip(layers.clone()));
        }
        // Hourly commits use the same resources as live edits.
        let mut server = crate::tests::Harness::new("column-budget");
        let world = server.app.world_mut();
        world.insert_resource(chunks);
        world.insert_resource(env);
        world.insert_resource(
            WorldClock::builder()
                .time(GameTime { total_hours: 2700. })
                .calendar(default())
                .build(),
        );
        let mut remaining = 33;
        for _ in 0..300 {
            world.run_system_cached(Environment::hourly).unwrap();
            let env = world.resource::<Environment>();
            let next = env.pending.len() + env.running.len();
            assert!(remaining - next <= 32);
            remaining = next;
            if remaining == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(remaining, 0);
        assert!(
            world
                .resource::<Environment>()
                .cache
                .values()
                .all(|env| env.hour == 2700 && env.snow[0] > 0.)
        );
    }

    /// A picked plant keeps its time below the snow, while that falls, lies and melts.
    #[test]
    fn wild_crops_ripen_below_the_snow() {
        let mut h = Harness::new();
        let id = |code| h.content.blocks.id(code).unwrap();
        let [ripe, young] =
            ["base:wild-carrot", "base:wild-carrot-young"].map(id);
        let seasons = &h.env.simulation.model.blocks;
        let covered = |inner| CellState {
            block: seasons.snow[1],
            inner: Some(inner),
        };
        let index = LocalIndex(4);
        // It is January at the first hour, and July at the second.
        for (hour, winter) in [(2700_u32, true), (4000, false)] {
            for (since, plant) in [(143, young), (145, ripe)] {
                for old in [CellState::from(young), covered(young)] {
                    let layer = &mut h.layers[5];
                    layer.set_environment(index, old);
                    layer.tended.insert(index, hour - since);
                    let update = h.env.simulation.compute(
                        ColumnPos::new(0, -320),
                        h.layers.each_ref(),
                        GameTime::from(hour),
                    );
                    update.apply(5, &mut h.layers[5]);
                    let cell = h.layers[5].cell(index);
                    assert_eq!(cell.occupant(), plant, "{old:?} in {hour}");
                    assert_eq!(cell.inner.is_some(), winter, "{old:?}");
                    // Every reload works this out again.
                    assert!(!h.layers[5].dirty);
                }
            }
        }
    }

    /// Many fields spread over several ticks, while one of any size always gets its turn.
    #[test]
    fn farmland_has_a_budget_of_its_own() {
        AsyncComputeTaskPool::get_or_init(Default::default);
        let mut h = Harness::new();
        let soil = h.content.blocks.id("base:farmland-low").unwrap();
        let mut world = World::new();
        world.insert_resource(ChunkMap::default());
        let mut state =
            bevy::ecs::system::SystemState::<ResMut<'_, ChunkMap>>::new(
                &mut world,
            );
        let mut chunks = state.get_mut(&mut world).unwrap();
        let farm = voxelith_core::Farm::tilled(
            voxelith_core::Fertility::Low,
            voxelith_core::FarmWater::Dry,
            h.env.hour(),
        );
        // The first columns have more fields than the budget, and the last ones have none.
        let sizes = [1024, 600, 300, 124, 1, 1000, 0, 0];
        for (x, fields) in sizes.into_iter().enumerate() {
            let column = ColumnPos::new(x as i32 * 3, 0);
            for pos in ChunkPos::column_layers(column) {
                chunks.0.insert(pos, Chunk::uniform(BlockId::AIR));
            }
            let ground = ChunkPos(IVec3::new(column.x, 4, column.y));
            let ground = chunks.0.get_mut(&ground).unwrap();
            for cell in 0..fields {
                let index = LocalIndex::from_column(cell, 0);
                ground.set_environment(index, soil);
                ground.farms.insert(index, farm);
            }
            h.env.pending.push_back(column);
        }
        let time = GameTime::from(h.env.hour());
        let mut rounds = Vec::new();
        let mut rooms = ServerRooms::default();
        while !h.env.pending.is_empty() {
            h.env.schedule(time, &mut chunks, &mut rooms);
            let mut jobs: Vec<_> =
                h.env.running.drain().map(|(at, _)| at.x / 3).collect();
            jobs.sort_unstable();
            rounds.push(jobs);
        }
        assert_eq!(rounds, [vec![0], vec![1, 2, 3], vec![4, 5, 6, 7]]);
    }

    /// Every column gets its turn, even if a new hour begins before the queue is empty.
    #[test]
    fn fast_hours_reach_every_column() {
        AsyncComputeTaskPool::get_or_init(Default::default);
        let mut h = Harness::new();
        let mut world = World::new();
        world.insert_resource(ChunkMap::default());
        let mut state =
            bevy::ecs::system::SystemState::<ResMut<'_, ChunkMap>>::new(
                &mut world,
            );
        let mut chunks = state.get_mut(&mut world).unwrap();
        let layers = h.layers.each_ref();
        let hour = h.env.hour();
        let update = h.env.simulation.compute(
            ColumnPos::default(),
            layers,
            GameTime::from(hour),
        );
        let count = Environment::BUDGET * 3;
        for x in 0..count {
            let column = ColumnPos::new(x as i32, 0);
            for pos in ChunkPos::column_layers(column) {
                chunks.0.insert(pos, Chunk::uniform(BlockId::AIR));
            }
            h.env.publish(column, Arc::clone(&update.potentials));
        }
        let mut seen = HashSet::new();
        let mut rooms = ServerRooms::default();
        for round in 1..=3 {
            let time = GameTime::from(hour + round);
            h.env.schedule(time, &mut chunks, &mut rooms);
            seen.extend(h.env.running.keys().copied());
            assert_eq!(seen.len(), Environment::BUDGET * round as usize);
        }
    }

    /// Force the race without sleeps: a changed target must fail exact comparison
    /// even if its new block would itself be eligible for environmental updates.
    #[test]
    fn stale_env_job_does_not_overwrite_edit() {
        let mut h = Harness::new();
        let worker = &h.env.simulation;
        let a = LocalIndex(0);
        let b = LocalIndex(1);
        let c = LocalIndex(2);
        let d = LocalIndex(3);
        // Mining an upper half removes only the buried plant below.
        let buried = LocalIndex(4);
        let snow = worker.model.blocks.snow[1];
        h.layers[5].set_environment(
            buried,
            CellState {
                block: snow,
                inner: Some(
                    h.content.blocks.id("base:grass-double-lower").unwrap(),
                ),
            },
        );
        h.layers[5].set_environment(b, worker.model.blocks.snow[1]);
        h.layers[5].set_environment(d, worker.model.blocks.water);
        let update = worker.compute(
            ColumnPos::new(0, -320),
            h.layers.each_ref(),
            GameTime { total_hours: 2700. },
        );
        for index in [a, b, c, d, buried] {
            assert!(update.changes[5].contains(index));
        }
        let planks = h.content.blocks.id("base:planks").unwrap();
        let chunk = &mut h.layers[5];
        chunk.set_edited(a, planks);
        chunk.set_edited(b, BlockId::AIR);
        chunk.set_edited(d, planks);
        chunk.set_edited(buried, snow);
        let applied = update.apply(5, chunk);
        assert_eq!(
            (chunk.get(a), chunk.get(b), chunk.get(d)),
            (planks, BlockId::AIR, planks)
        );
        assert_ne!(chunk.get(c), BlockId::AIR);
        assert_eq!(chunk.cell(buried), snow.into());
        assert!(
            applied
                .iter()
                .all(|it| ![a, b, d, buried].contains(&it.index))
        );
        assert!(chunk.dirty);
    }
}
