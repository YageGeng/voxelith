use std::{
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::Duration,
};

use bevy::{
    platform::collections::HashMap,
    prelude::*,
    tasks::{IoTaskPool, Task, block_on, futures::check_ready},
};
use typed_builder::TypedBuilder;
use voxelith_climate::GameTime;
use voxelith_core::{
    BlockId, BlockPos, CellState, Chunk, ChunkPos, Content, Fauna,
};
use voxelith_protocol::{PlayerName, PlayerPose};

use super::{Journal, Metadata, PlayerSave, WorldSave};
use crate::{
    ChunkMap, PlayerInventory, PlayerVitals, ServerError, WorldClock,
    WorldRules,
    deeds::Record,
    environment::Environment,
    fire::Fires,
    items::{ItemSnapshots, LiveItem},
    rooms::ServerRooms,
    sleep::RespawnBed,
    wildlife::{Arms, HerdSnapshots},
    world::{ChunkCatchUp, Registry},
};

/// Keep explicit overrides even when they equal the current world default.
#[derive(Component)]
pub(crate) struct ModeOverride;

/// All save boundaries must freeze the same authoritative player state.
pub(crate) type SavedPlayer<'a> = (
    &'a PlayerName,
    &'a PlayerPose,
    &'a PlayerInventory,
    &'a PlayerVitals,
    &'a RespawnBed,
    &'a Record,
    Option<&'a ModeOverride>,
    Option<&'a Arms>,
);

/// Freeze offsets with the cells so reloading an outstanding edit restores both.
#[derive(Default, Clone, TypedBuilder)]
#[builder(field_defaults(default))]
struct Snapshots {
    // Every nonempty save refreshes the catalog timestamp, even at a frozen instant.
    time: Option<GameTime>,
    chunks: HashMap<ChunkPos, Arc<Chunk>>,
    players: HashMap<PathBuf, PlayerSave>,
    fauna: HashMap<IVec2, Arc<Fauna>>,
}

impl Snapshots {
    /// Check whether a save request still has work after older acknowledgements.
    fn is_empty(&self) -> bool {
        self.time.is_none()
            && self.chunks.is_empty()
            && self.players.is_empty()
            && self.fauna.is_empty()
    }

    /// Replace every file of this instant, or leave a journal that will.
    fn write(
        &self,
        save: &WorldSave,
        rules: WorldRules,
        registry: &Content,
    ) -> Result<(), ServerError> {
        let mut journal = Journal::default();
        let mut push = |path: &Path, data| {
            let path = path
                .strip_prefix(&save.dir)
                .expect("save files inside the world");
            journal.push(path, data);
        };
        for (&pos, chunk) in &self.chunks {
            push(&save.chunk_path(pos), chunk.to_saved_bytes(registry));
        }
        for (&column, fauna) in &self.fauna {
            let bytes = fauna.to_saved_bytes(registry);
            push(&save.fauna_path(column), bytes);
        }
        for (path, player) in &self.players {
            let bytes = serde_json::to_vec(player)
                .map_err(|e| ServerError::at(path, e))?;
            push(path, bytes);
        }
        if let Some(time) = self.time {
            let path = save.dir.join("world.json");
            let bytes = serde_json::to_vec(&Metadata::new(rules, time))
                .map_err(|e| ServerError::at(&path, e))?;
            push(&path, bytes);
        }
        journal
            .write(&save.dir)
            .inspect(|()| {
                tracing::info!(
                    "save finished (chunks={}, players={}, herds={})",
                    self.chunks.len(),
                    self.players.len(),
                    self.fauna.len()
                );
            })
            .inspect_err(|e| tracing::error!("save batch failed: {e}"))
    }
}

/// One writer serializes atomic replacements; the map always exposes the newest version.
#[derive(Resource, TypedBuilder)]
pub(crate) struct SaveQueue {
    save: WorldSave,
    // Rules are fixed at admission, even if the host supplied other creation defaults.
    rules: WorldRules,
    saved_time: GameTime,
    registry: Arc<Content>,
    // Everything not yet on disk, including chunks that left memory since.
    #[builder(default, setter(skip))]
    latest: Snapshots,
    // One captured instant waiting for the writer. Later evictions stay out of it.
    #[builder(default, setter(skip))]
    batch: Option<Snapshots>,
    // The writer returns a batch only once all of it is on disk.
    #[builder(default, setter(skip))]
    writer: Option<Task<Option<Snapshots>>>,
    #[builder(default, setter(skip))]
    requested: bool,
    // Layers outside memory that this tick has read for single cells, so that a row of
    // beds needs each file only once. Nothing stands for a file that is damaged.
    #[builder(default, setter(skip))]
    glimpses: HashMap<ChunkPos, Option<Chunk>>,
}

impl FromWorld for SaveQueue {
    /// Bind all queued writes and reconnects to the same validated world.
    fn from_world(world: &mut World) -> Self {
        Self::builder()
            // The clock starts at the instant already persisted with the world.
            .saved_time(world.resource::<WorldClock>().time())
            .save(world.resource::<WorldSave>().clone())
            .rules(world.resource::<WorldRules>().clone())
            .registry(Arc::clone(&world.resource::<Registry>().0))
            .build()
    }
}

impl SaveQueue {
    const FLUSH_ATTEMPTS: u32 = 3;
    const RETRY_DELAY: Duration = Duration::from_millis(200);

    /// Freeze one consistent instant even if another batch delays dispatch.
    fn schedule(&mut self, time: GameTime) {
        // Skip idle autosaves but timestamp player and chunk writes at unchanged game time.
        self.latest.time = (time != self.saved_time || !self.latest.is_empty())
            .then_some(time);
        self.batch = (!self.latest.is_empty()).then(|| self.latest.clone());
    }

    /// Hold edited storage until the next capture includes the players too.
    ///
    /// Writing it alone could save an item in both a chunk and a backpack.
    pub fn enqueue(
        &mut self,
        pos: ChunkPos,
        chunk: &mut Chunk,
        time: GameTime,
    ) {
        // Linear burning replays from the last snapshot until a durable edit occurs.
        if !chunk.dirty {
            return;
        }
        // The queue owns retries for this version. Only a later edit needs a new snapshot.
        chunk.dirty = false;
        let mut snapshot = chunk.clone();
        // Preserve partial hours for a later fire catch-up.
        snapshot.saved_time = time.total_hours;
        self.latest.chunks.insert(pos, Arc::new(snapshot));
    }

    /// Keep the latest edit alive across writer acknowledgements without copying cells.
    pub fn pinned(&self, pos: ChunkPos) -> Option<Arc<Chunk>> {
        self.latest.chunks.get(&pos).map(Arc::clone)
    }

    /// Hold the animals of a column until the next capture, like its terrain.
    pub(crate) fn enqueue_fauna(&mut self, column: IVec2, fauna: Arc<Fauna>) {
        self.latest.fauna.insert(column, fauna);
    }

    /// Find animals that are newer than the file of their column.
    pub(crate) fn fauna(&self, column: IVec2) -> Option<Arc<Fauna>> {
        self.latest.fauna.get(&column).map(Arc::clone)
    }

    /// Reconnect from memory while a departure or autosave is outstanding.
    pub fn resume(
        &self,
        name: &str,
    ) -> Result<Option<PlayerSave>, ServerError> {
        match self.latest.players.get(&self.save.player_path(name)?) {
            Some(player) => Ok(Some(player.clone())),
            None => self.save.load_player(name),
        }
    }

    /// Coalesce saves by the sanitized path so aliases cannot race each other.
    pub fn player(
        &mut self,
        (name, pose, player, state, bed, record, overridden, arms): SavedPlayer<
            '_,
        >,
        time: GameTime,
    ) -> Result<(), ServerError> {
        // Freeze death and the post-penalty inventory at the same boundary.
        let snapshot = PlayerSave::builder()
            .pose(*pose)
            .inventory((&player.inventory, self.registry.as_ref()).into())
            .game_mode(overridden.map(|_| player.mode))
            .vitals(state.vitals)
            .bed(bed.0)
            .deeds(record.deeds.clone())
            .born(record.born)
            .winter(record.winter)
            .carried(arms.and_then(|it| it.to_saved(&self.registry)))
            // Reconnects can read this copy before the disk writer finishes.
            .last_spoil_hour(time.whole_hours())
            .build();
        self.latest
            .players
            .insert(self.save.player_path(&name.0)?, snapshot);
        Ok(())
    }

    /// Keep a departing player and capture the rest of the world this tick.
    pub fn depart(
        &mut self,
        player: SavedPlayer<'_>,
        time: GameTime,
    ) -> Result<(), ServerError> {
        self.requested = true;
        self.player(player, time)
    }

    /// Report a departure that should not wait for the minute boundary.
    pub fn requested(queue: Res<'_, Self>) -> bool {
        queue.requested
    }

    /// Include current players and live edits as well as previously failed writes.
    fn capture(
        &mut self,
        (chunks, rooms, herds): (
            &mut ChunkMap,
            &mut ServerRooms,
            &mut HerdSnapshots<'_, '_>,
        ),
        snapshots: &mut ItemSnapshots,
        players: &Query<'_, '_, SavedPlayer<'_>>,
        time: GameTime,
    ) -> Result<(), ServerError> {
        // No file may hold a new wall together with what the old one did to the food.
        rooms.note_cellars(chunks, &self.registry.blocks, |_| true);
        // Include item-only changes and removals on autosave and shutdown.
        for (&pos, chunk) in &mut chunks.0 {
            snapshots.capture(pos, chunk, None);
            // Use the same dirty gate as eviction, even for resident fires.
            self.enqueue(pos, chunk, time);
        }
        self.latest.fauna.extend(herds.changed());
        let mut result = Ok(());
        for player in players {
            if let Err(err) = self.player(player, time) {
                result = Err(err);
            }
        }
        // Include clock-only changes and failed writes, but skip idle minutes.
        self.schedule(time);
        result
    }

    /// Snapshot on pause, departure or the minute boundary without waiting for disk access.
    pub fn autosave(
        clock: Res<'_, WorldClock>,
        mut queue: ResMut<'_, Self>,
        (mut chunks, mut rooms, mut herds): (
            ResMut<'_, ChunkMap>,
            ResMut<'_, ServerRooms>,
            HerdSnapshots<'_, '_>,
        ),
        players: Query<'_, '_, SavedPlayer<'_>>,
        items: Query<'_, '_, LiveItem<'_>>,
    ) {
        queue.requested = false;
        if let Err(err) = queue.capture(
            (&mut chunks, &mut rooms, &mut herds),
            &mut ItemSnapshots::from(&items),
            &players,
            clock.time(),
        ) {
            tracing::error!("cannot queue autosave: {err}");
        }
    }

    /// Retire only versions still owned by the queue, leaving later edits untouched.
    fn confirm(&mut self, saved: Snapshots) {
        if let Some(time) = saved.time {
            self.saved_time = time;
            if self.latest.time == Some(time) {
                self.latest.time = None;
            }
        }
        for (pos, snapshot) in saved.chunks {
            if self
                .latest
                .chunks
                .get(&pos)
                .is_some_and(|latest| Arc::ptr_eq(latest, &snapshot))
            {
                self.latest.chunks.remove(&pos);
            }
        }
        for (column, fauna) in saved.fauna {
            let latest = self.latest.fauna.get(&column);
            if latest.is_some_and(|latest| Arc::ptr_eq(latest, &fauna)) {
                self.latest.fauna.remove(&column);
            }
        }
        for (path, player) in saved.players {
            if self.latest.players.get(&path) == Some(&player) {
                self.latest.players.remove(&path);
            }
        }
    }

    /// Poll once per tick and dispatch any replacements after the prior batch.
    pub fn update(mut queue: ResMut<'_, Self>) {
        // The files can change from here on.
        queue.glimpses.clear();
        if let Some(writer) = &mut queue.writer {
            let Some(saved) = check_ready(writer) else {
                return;
            };
            queue.writer = None;
            if let Some(saved) = saved {
                queue.confirm(saved);
            }
        }
        let Some(batch) = queue.batch.take() else {
            return;
        };
        let save = queue.save.clone();
        // The worker owns its header inputs until the journal is durable.
        let rules = queue.rules.clone();
        let registry = Arc::clone(&queue.registry);
        queue.writer = Some(IoTaskPool::get().spawn(async move {
            // The writer logs failures. Everything stays queued until the next
            // capture instead of retrying a broken disk every tick.
            batch
                .write(&save, rules, &registry)
                .is_ok()
                .then_some(batch)
        }));
    }

    /// Look into one cell outside memory, or return nothing if its file cannot be read.
    ///
    /// The game thread waits for the disk, but only when a pair falls apart at the edge of
    /// the loaded area.
    pub(crate) fn glimpse(&mut self, pos: BlockPos) -> Option<CellState> {
        let layer = pos.chunk();
        if let Some(chunk) = self.latest.chunks.get(&layer) {
            return Some(chunk.cell(pos.local()));
        }
        let chunk = self.glimpses.entry(layer).or_insert_with(|| {
            tracing::debug!("reading {layer:?} for the cell at {pos:?}");
            match self.save.load_chunk(layer, &self.registry) {
                // Without a file the layer is as generated. Such terrain has no pair
                // across columns, so air tells the same as generating all of it.
                Ok(chunk) => {
                    Some(chunk.unwrap_or_else(|| Chunk::uniform(BlockId::AIR)))
                },
                Err(err) => {
                    tracing::error!("cannot look into {layer:?}: {err}");
                    None
                },
            }
        });
        Some(chunk.as_ref()?.cell(pos.local()))
    }

    /// Read a layer outside memory, with everything that still waits for the disk.
    pub(crate) fn unloaded_chunk(
        &self,
        pos: ChunkPos,
    ) -> Result<Chunk, ServerError> {
        if let Some(chunk) = self.pinned(pos) {
            return Ok(Arc::unwrap_or_clone(chunk));
        }
        if let Some(chunk) = self.save.load_chunk(pos, &self.registry)? {
            return Ok(chunk);
        }
        // The first visit may not have generated terrain before shutdown.
        let layer = usize::try_from(pos.0.y)
            .ok()
            .filter(|_| pos.in_world())
            .ok_or_else(|| {
                ServerError::World(format!("invalid drop layer {pos:?}"))
            })?;
        let column = self.save.generator.generate_column(pos.0.xz());
        Ok(column
            .into_iter()
            .nth(layer)
            .expect("validated layer")
            .into())
    }

    /// Join the worker before synchronously retrying failures and final edits.
    pub fn flush(
        mut commands: Commands<'_, '_>,
        (clock, environment, fires): (
            Res<'_, WorldClock>,
            Res<'_, Environment>,
            Res<'_, Fires>,
        ),
        mut queue: ResMut<'_, Self>,
        (mut chunks, mut rooms, mut herds): (
            ResMut<'_, ChunkMap>,
            ResMut<'_, ServerRooms>,
            HerdSnapshots<'_, '_>,
        ),
        players: Query<'_, '_, SavedPlayer<'_>>,
        items: Query<'_, '_, LiveItem<'_>>,
    ) -> Result<(), ServerError> {
        if let Some(writer) = queue.writer.take()
            && let Some(saved) = block_on(writer)
        {
            queue.confirm(saved);
        }
        let mut snapshots = ItemSnapshots::from(&items).last_copy();
        let mut captured = queue.capture(
            (&mut chunks, &mut rooms, &mut herds),
            &mut snapshots,
            &players,
            clock.time(),
        );
        // Until shutdown these entities wait in the world for the normal loader.
        // Only after joining the writer is it safe to read and append on disk.
        for (pos, drops) in snapshots.unloaded() {
            match queue.unloaded_chunk(pos) {
                Ok(mut chunk) => {
                    // Pending drops must not erase elapsed burn time on an unloaded layer.
                    ChunkCatchUp {
                        environment: &environment,
                        content: &queue.registry,
                        blocks: fires.blocks,
                    }
                    .apply(pos, &mut chunk, clock.time());
                    for (entity, item) in drops {
                        chunk.items.push(item);
                        // The queue owns the group even if the write needs a retry.
                        commands.entity(entity).despawn();
                    }
                    chunk.dirty = true;
                    queue.enqueue(pos, &mut chunk, clock.time());
                },
                Err(err) => {
                    tracing::error!(
                        "cannot save pending drops in {pos:?}: {err}"
                    );
                    captured = Err(err);
                },
            }
        }
        // Closing a paused or never-admitted session is still a final save.
        queue.latest.time = Some(clock.time());
        queue.batch = None;
        let batch = queue.latest.clone();
        // Nothing can retry after this, so outlast a short disk problem.
        let write =
            || batch.write(&queue.save, queue.rules.clone(), &queue.registry);
        let mut result = write();
        for attempt in 1..Self::FLUSH_ATTEMPTS {
            if result.is_ok() {
                break;
            }
            tracing::warn!("retrying the final save (attempt {})", attempt + 1);
            thread::sleep(Self::RETRY_DELAY);
            result = write();
        }
        if result.is_ok() {
            queue.confirm(batch);
        }
        captured.and(result)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use crate::{DropSpawn, ItemBody, tests::Harness};
    use bevy::ecs::system::RunSystemOnce;
    use voxelith_core::{ItemStack, SavedItem};

    use super::*;

    impl WorldSave {
        /// Read the persisted instant independently of the live clock or generator.
        fn persisted_time(&self) -> GameTime {
            let bytes = fs::read(self.dir.join("world.json")).unwrap();
            let meta: crate::save::Metadata =
                serde_json::from_slice(&bytes).unwrap();
            GameTime {
                total_hours: meta.total_hours,
            }
        }
    }

    impl Harness {
        /// Start a real write and leave its acknowledgement under the test's control.
        fn capture_edit(&mut self) -> ChunkPos {
            let world = self.app.world_mut();
            let pos = ChunkPos(IVec3::ZERO);
            let mut chunk = Chunk::uniform(BlockId::AIR);
            chunk.set_edited(pos.origin().local(), BlockId(1));
            world.resource_mut::<ChunkMap>().0.insert(pos, chunk);
            world.run_system_once(SaveQueue::autosave).unwrap();
            assert!(!world.resource::<ChunkMap>().0[&pos].dirty);
            assert!(!world.resource::<SaveQueue>().pinned(pos).unwrap().dirty);
            world.run_system_once(SaveQueue::update).unwrap();
            pos
        }

        /// Acknowledge exactly one write and read its chunk back from disk.
        fn finish_write(&mut self, pos: ChunkPos) -> Chunk {
            let mut queue = self.app.world_mut().resource_mut::<SaveQueue>();
            let saved = block_on(queue.writer.take().expect("chunk write"))
                .expect("successful write");
            queue.confirm(saved);
            queue
                .save
                .load_chunk(pos, &queue.registry)
                .unwrap()
                .unwrap()
        }
    }

    /// Acknowledging one write must leave a later edit for the next autosave.
    #[test]
    fn chunk_capture_preserves_a_second_edit() {
        let mut h = Harness::new("second-edit");
        let pos = h.capture_edit();
        let cell = pos.origin().local();
        h.app
            .world_mut()
            .resource_mut::<ChunkMap>()
            .0
            .get_mut(&pos)
            .unwrap()
            .set_edited(cell, BlockId(2));
        assert_eq!(h.finish_write(pos).get(cell), BlockId(1));
        let world = h.app.world_mut();
        assert!(world.resource::<ChunkMap>().0[&pos].dirty);
        world.run_system_once(SaveQueue::autosave).unwrap();
        assert!(!world.resource::<ChunkMap>().0[&pos].dirty);
        world.run_system_once(SaveQueue::update).unwrap();
        assert_eq!(h.finish_write(pos).get(cell), BlockId(2));
    }

    /// A clean chunk needs no further write after the captured version reaches disk.
    #[test]
    fn chunk_capture_skips_an_unchanged_chunk() {
        let mut h = Harness::new("unchanged-chunk");
        let pos = h.capture_edit();
        assert_eq!(h.finish_write(pos).get(pos.origin().local()), BlockId(1));
        let world = h.app.world_mut();
        assert!(!world.resource::<ChunkMap>().0[&pos].dirty);
        world.run_system_once(SaveQueue::autosave).unwrap();
        let queue = world.resource::<SaveQueue>();
        assert!(queue.pinned(pos).is_none());
        assert!(queue.batch.is_none());
    }

    /// A previously saved drop must update its in-memory age without scheduling I/O.
    #[test]
    fn idle_drops_do_not_dirty_chunk() {
        let mut h = Harness::new("idle-drops");
        let world = h.app.world_mut();
        let pos = ChunkPos(IVec3::ZERO);
        // Use stack defaults so non-food fixtures carry no spoilage.
        let stack = ItemStack::builder()
            .item(
                world
                    .resource::<Registry>()
                    .0
                    .items
                    .id("base:stone")
                    .unwrap(),
            )
            .count(2)
            .build();
        world
            .resource_mut::<ChunkMap>()
            .0
            .insert(pos, Chunk::uniform(BlockId::AIR));
        world.write_message(
            DropSpawn::builder()
                .pos(pos.origin().0.as_dvec3())
                .stack(stack)
                .velocity(Vec3::ZERO)
                .build(),
        );
        world.run_system_once(ItemBody::spawn).unwrap();
        world.run_system_once(SaveQueue::flush).unwrap().unwrap();
        world
            .query::<&mut ItemBody>()
            .single_mut(world)
            .unwrap()
            .age = std::time::Duration::from_secs(60);
        world.run_system_once(SaveQueue::autosave).unwrap();
        let chunk = &world.resource::<ChunkMap>().0[&pos];
        assert_eq!(chunk.items[0].age.to_bits(), 60_f32.to_bits());
        assert!(!chunk.dirty);
        assert!(world.resource::<SaveQueue>().batch.is_none());
    }

    /// Preserve existing terrain and drops, and handle a layer with no save yet.
    #[test]
    fn drop_into_unloaded_chunk_survives_shutdown() {
        let mut h = Harness::new("unloaded-drops");
        let world = h.app.world_mut();
        let saved = ChunkPos(IVec3::ZERO);
        let fresh = ChunkPos(IVec3::Y);
        let registry = Arc::clone(&world.resource::<Registry>().0);
        let stack = ItemStack::builder()
            .item(registry.items.id("base:stone").unwrap())
            .count(3)
            .build();
        let mut chunk = Chunk::uniform(BlockId(1));
        // Appending a drop must first burn an unloaded torch from its old fractional time.
        let index = saved.origin().local();
        chunk.set_edited(index, registry.blocks.id("base:torch").unwrap());
        chunk
            .fires
            .insert(index, voxelith_core::FireState::Torch { hours_left: 48. });
        chunk.saved_time =
            world.resource::<WorldClock>().time().total_hours - 1.25;
        // This preexisting drop uses the ordinary lifetime.
        chunk.items.push(
            SavedItem::builder()
                .pos(saved.origin().0.as_dvec3())
                .stack(stack)
                .age(10.)
                .build(),
        );
        h.write_chunk(saved, &chunk);
        let world = h.app.world_mut();
        for pos in [saved, fresh] {
            world.write_message(
                DropSpawn::builder()
                    .pos((pos.origin().0 + IVec3::ONE).as_dvec3())
                    .stack(stack)
                    .velocity(Vec3::Y)
                    .build(),
            );
        }
        world.run_system_once(ItemBody::spawn).unwrap();
        world.run_system_once(SaveQueue::autosave).unwrap();
        assert!(world.resource::<ChunkMap>().0.is_empty());
        // A repeated flush must not append either group twice.
        for _ in 0..2 {
            world.run_system_once(SaveQueue::flush).unwrap().unwrap();
        }
        let save = world.resource::<WorldSave>();
        for pos in [saved, fresh] {
            let disk = save.load_chunk(pos, &registry).unwrap().unwrap();
            if pos == saved {
                assert_eq!(disk.cells, chunk.cells);
                assert_eq!(
                    disk.fires[&index],
                    voxelith_core::FireState::Torch { hours_left: 46.75 }
                );
                assert_eq!(disk.items[0], chunk.items[0]);
                assert_eq!(disk.items.len(), 2);
            } else {
                assert_eq!(disk.items.len(), 1);
            }
            let added = disk.items.last().unwrap();
            assert_eq!(added.stack, stack);
            assert_eq!(added.pos, (pos.origin().0 + IVec3::ONE).as_dvec3());
        }
    }

    /// A tick reads each file once, prefers what still waits for the disk and does not
    /// take a damaged file for an empty layer.
    #[test]
    fn glimpses_read_each_layer_once_per_tick() {
        let mut h = Harness::new("glimpses");
        let [saved, fresh, waiting] = [0, 1, 2].map(|y| ChunkPos(IVec3::Y * y));
        let stone = CellState::from(BlockId(1));
        h.write_chunk(saved, &Chunk::uniform(stone.block));
        h.write_chunk(waiting, &Chunk::uniform(stone.block));
        let file = h.dir.join("chunks/0_0_0.bin");
        let world = h.app.world_mut();
        let time = world.resource::<WorldClock>().time();
        let mut queue = world.resource_mut::<SaveQueue>();
        let mut edited = Chunk::uniform(BlockId(2));
        edited.dirty = true;
        queue.enqueue(waiting, &mut edited, time);
        let air = CellState::from(BlockId::AIR);
        assert_eq!(queue.glimpse(saved.origin()), Some(stone));
        assert_eq!(queue.glimpse(fresh.origin()), Some(air));
        assert_eq!(queue.glimpse(waiting.origin()), Some(BlockId(2).into()));
        fs::write(&file, b"scratched").unwrap();
        // Another cell of the same layer needs no second look at the disk.
        let other = BlockPos(saved.origin().0 + IVec3::ONE);
        assert_eq!(queue.glimpse(other), Some(stone));
        world.run_system_once(SaveQueue::update).unwrap();
        let mut queue = world.resource_mut::<SaveQueue>();
        assert_eq!(queue.glimpse(other), None);
        assert_eq!(queue.glimpse(fresh.origin()), Some(air));
    }

    /// Passive burn can replay from disk without scheduling another chunk write.
    #[test]
    fn clean_burning_pit_autosave_writes_nothing() {
        let mut h = Harness::new("clean-burning-pit");
        let world = h.app.world_mut();
        let pos = ChunkPos(IVec3::ZERO);
        let index = pos.origin().local();
        let mut chunk = Chunk::uniform(BlockId::AIR);
        chunk.set_environment(index, world.resource::<Fires>().blocks.lit);
        chunk.fires.insert(
            index,
            voxelith_core::FireState::Pit {
                ash: 0.,
                fuel_hours: 1.5,
                top: None,
            },
        );
        world.resource_mut::<ChunkMap>().0.insert(pos, chunk);
        world.run_system_once(SaveQueue::autosave).unwrap();
        let queue = world.resource::<SaveQueue>();
        assert!(queue.latest.is_empty());
        assert!(queue.batch.is_none());
    }

    /// An unchanged paused clock must not dispatch a batch or log a save.
    #[test]
    fn idle_autosave_writes_nothing() {
        let mut h = Harness::new("idle");
        let world = h.app.world_mut();
        assert!(world.resource::<WorldClock>().paused());
        world.run_system_once(SaveQueue::autosave).unwrap();
        assert!(world.resource::<SaveQueue>().batch.is_none());
        world.run_system_once(SaveQueue::update).unwrap();
        assert!(world.resource::<SaveQueue>().writer.is_none());
    }

    /// Dispatch the captured instant without consulting the live clock again.
    #[test]
    fn time_change_alone_triggers_save() {
        let mut h = Harness::new("time");
        let world = h.app.world_mut();
        let calendar = world.resource::<WorldClock>().calendar();
        let time = calendar.new_world().advanced(120., &calendar);
        world.insert_resource(
            WorldClock::builder().calendar(calendar).time(time).build(),
        );
        world.run_system_once(SaveQueue::autosave).unwrap();
        let clock = world.remove_resource::<WorldClock>().unwrap();
        world.run_system_once(SaveQueue::update).unwrap();
        // Inspect the first write before any additional capture could mask an error.
        let mut queue = world.resource_mut::<SaveQueue>();
        let saved = block_on(queue.writer.take().expect("clock-only write"))
            .expect("successful write");
        assert_eq!(queue.save.persisted_time(), time);
        queue.confirm(saved);
        assert_eq!(queue.saved_time, time);
        world.insert_resource(clock);
        world.run_system_once(SaveQueue::autosave).unwrap();
        assert!(world.resource::<SaveQueue>().batch.is_none());
    }

    /// A failed metadata replacement must remain eligible for a clock-only retry.
    #[test]
    fn failed_time_write_retries_while_paused() {
        let mut h = Harness::new("retry-time");
        let blocked = h.dir.join("world.json.tmp");
        fs::create_dir(&blocked).expect("block metadata replacement");
        let world = h.app.world_mut();
        let calendar = world.resource::<WorldClock>().calendar();
        let time = calendar.new_world().advanced(120., &calendar);
        world.insert_resource(
            WorldClock::builder().calendar(calendar).time(time).build(),
        );
        assert!(world.run_system_once(SaveQueue::flush).unwrap().is_err());
        assert_eq!(
            world.resource::<SaveQueue>().saved_time,
            calendar.new_world()
        );
        fs::remove_dir(blocked).expect("restore writes");
        world.run_system_once(SaveQueue::autosave).unwrap();
        assert!(world.resource::<SaveQueue>().batch.is_some());
        world.run_system_once(SaveQueue::flush).unwrap().unwrap();
        assert_eq!(world.resource::<WorldSave>().persisted_time(), time);
    }

    /// The shutdown system must join a pending writer before committing newer edits.
    #[test]
    fn shutdown_waits_for_inflight_saves() {
        let mut h = Harness::new("flush");
        let world = h.app.world_mut();
        let time = world.resource::<WorldClock>().time();
        let pos = ChunkPos(IVec3::ZERO);
        let cell = pos.origin().local();
        let mut chunk = Chunk::uniform(BlockId::AIR);
        chunk.set_edited(cell, BlockId(1));
        world
            .resource_mut::<SaveQueue>()
            .enqueue(pos, &mut chunk, time);
        world.run_system_once(SaveQueue::autosave).unwrap();
        world.run_system_once(SaveQueue::update).unwrap();
        assert!(world.resource::<SaveQueue>().writer.is_some());

        // Do not poll the old task. Its completion cannot acknowledge the new edit.
        chunk.set_edited(cell, BlockId(2));
        world.resource_mut::<ChunkMap>().0.insert(pos, chunk);
        world.run_system_once(SaveQueue::flush).unwrap().unwrap();
        let queue = world.resource::<SaveQueue>();
        assert!(queue.writer.is_none());
        assert!(queue.latest.chunks.is_empty());
        assert!(!world.resource::<ChunkMap>().0[&pos].dirty);
        assert_eq!(
            queue
                .save
                .load_chunk(pos, &queue.registry)
                .unwrap()
                .unwrap()
                .get(cell),
            BlockId(2)
        );
    }
}
