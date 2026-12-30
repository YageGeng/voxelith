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
    BlockId, BlockPos, CellState, Chunk, ChunkPos, Content, Dealings, Fauna,
    MapSheet, MapTile, SavedItem,
};
use voxelith_protocol::{PlayerName, PlayerPose, Posture};

use super::{Journal, Metadata, PlayerSave, WorldSave};
use crate::{
    ChunkMap, ItemBody, Marks, PlayerInventory, PlayerVitals, Prospector,
    ServerError, WorldClock, WorldRules,
    deeds::Record,
    items::{ItemSnapshots, LiveItem},
    rooms::ServerRooms,
    sleep::RespawnBed,
    trading::Stalls,
    wildlife::{Arms, HerdSnapshots},
    world::Registry,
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
    (&'a Marks, &'a Prospector),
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
    // Only what the players have drawn since their files were written. The writer adds it to
    // the rest, so that nobody has to keep whole maps in memory.
    maps: HashMap<PathBuf, Arc<MapSheet>>,
    // All drops outside of the layers in memory. Without them, only the backpack that they
    // came from would reach the disk.
    strays: Option<Vec<SavedItem>>,
    // Belongs to the header of the world, and is only written together with the time.
    stalls: Vec<(BlockPos, Dealings)>,
}

impl Snapshots {
    /// Check whether a save request still has work after older acknowledgements.
    fn is_empty(&self) -> bool {
        self.time.is_none()
            && self.chunks.is_empty()
            && self.players.is_empty()
            && self.fauna.is_empty()
            && self.maps.is_empty()
            && self.strays.is_none()
    }

    /// Replace every file of this instant, or leave a journal that will.
    ///
    /// Nobody loses a world over a map. A sheet that nobody can read right now leaves the
    /// batch, so that it stays in the queue for the next one.
    fn write(
        &mut self,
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
        self.maps.retain(|path, newer| {
            save.merge_sheet(path, newer)
                .map(|sheet| push(path, sheet.to_saved_bytes()))
                .inspect_err(|e| tracing::error!("cannot save a map: {e}"))
                .is_ok()
        });
        for (path, player) in &self.players {
            let bytes = serde_json::to_vec(player)
                .map_err(|e| ServerError::at(path, e))?;
            push(path, bytes);
        }
        if let Some(strays) = &self.strays {
            let bytes = SavedItem::to_saved_bytes(strays, registry);
            push(&save.dir.join(WorldSave::STRAYS), bytes);
        }
        if let Some(time) = self.time {
            let path = save.dir.join("world.json");
            let bytes = serde_json::to_vec(&Metadata::new(
                rules,
                time,
                self.stalls.clone(),
            ))
            .map_err(|e| ServerError::at(&path, e))?;
            push(&path, bytes);
        }
        journal
            .write(&save.dir)
            .inspect(|()| {
                tracing::info!(
                    "save finished (chunks={}, players={}, herds={}, maps={})",
                    self.chunks.len(),
                    self.players.len(),
                    self.fauna.len(),
                    self.maps.len()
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
    // The drops outside of all layers in memory, as the disk knows them.
    #[builder(default, setter(skip))]
    strays: Vec<SavedItem>,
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

    /// Bring back the drops that lay outside of the loaded land. They wait there for it, like
    /// they did before the restart.
    pub(crate) fn restore(world: &mut World, strays: Vec<SavedItem>) {
        let mut commands = world.commands();
        for item in &strays {
            ItemBody::restore(&mut commands, item);
        }
        world.flush();
        world.resource_mut::<Self>().strays = strays;
    }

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

    /// Hold a column of the map of a player until the next capture.
    pub(crate) fn chart(
        &mut self,
        name: &str,
        column: IVec2,
        tile: MapTile,
    ) -> Result<(), ServerError> {
        let path = self.save.sheet_path(name, MapSheet::of(column))?;
        // A batch on its way to the disk keeps the sheet as it was.
        let sheet = self.latest.maps.entry(path).or_default();
        Arc::make_mut(sheet).insert(column, tile);
        Ok(())
    }

    /// Let a worker read a sheet, with everything that still waits for the disk.
    ///
    /// The file only ever gains columns, so whatever is not in it by now is in memory.
    pub(crate) fn sheet(
        &self,
        name: &str,
        pos: IVec2,
    ) -> Result<Task<MapSheet>, ServerError> {
        let path = self.save.sheet_path(name, pos)?;
        let newer = self.latest.maps.get(&path).map(Arc::clone);
        Ok(IoTaskPool::get().spawn(async move {
            // The next save of this sheet puts a damaged file aside.
            let mut sheet = WorldSave::load_sheet(&path)
                .inspect_err(|err| {
                    tracing::error!("cannot show a part of a map: {err}");
                })
                .ok()
                .flatten()
                .unwrap_or_default();
            if let Some(newer) = newer {
                sheet.overlay(&newer);
            }
            sheet
        }))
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

    /// Keep only the newest save of each file, however often its player comes and goes.
    pub fn player(
        &mut self,
        (
            name,
            pose,
            player,
            state,
            bed,
            record,
            (marks, prospector),
            overridden,
            arms,
        ): SavedPlayer<'_>,
        time: GameTime,
    ) -> Result<(), ServerError> {
        // Freeze death and the post-penalty inventory at the same boundary.
        let snapshot = PlayerSave::builder()
            // Where only a flat body fits, nobody could come back upright. Everything else
            // ends with the session.
            .pose(PlayerPose {
                posture: match pose.posture {
                    Posture::Swimming => Posture::Swimming,
                    _ => Posture::Standing,
                },
                ..*pose
            })
            .inventory((&player.inventory, self.registry.as_ref()).into())
            .game_mode(overridden.map(|_| player.mode))
            .vitals(state.vitals.clone())
            .bed(bed.0)
            .deeds(record.deeds.clone())
            .waypoints(marks.0.clone())
            .readings(prospector.readings.clone())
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
        (chunks, rooms, herds, stalls): (
            &mut ChunkMap,
            &mut ServerRooms,
            &mut HerdSnapshots<'_, '_>,
            &mut Stalls,
        ),
        mut snapshots: ItemSnapshots,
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
        // An older list can still be on its way to the disk, where it would bring back what
        // somebody has picked up since.
        let strays = snapshots.strays();
        if self.latest.strays.is_some() || strays != self.strays {
            self.latest.strays = Some(strays);
        }
        self.latest.fauna.extend(herds.changed());
        self.latest.stalls = stalls.current(time.total_hours);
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
        (mut chunks, mut rooms, mut herds, mut stalls): (
            ResMut<'_, ChunkMap>,
            ResMut<'_, ServerRooms>,
            HerdSnapshots<'_, '_>,
            ResMut<'_, Stalls>,
        ),
        players: Query<'_, '_, SavedPlayer<'_>>,
        items: Query<'_, '_, LiveItem<'_>>,
    ) {
        queue.requested = false;
        if let Err(err) = queue.capture(
            (&mut chunks, &mut rooms, &mut herds, &mut stalls),
            ItemSnapshots::from(&items),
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
        for (path, sheet) in saved.maps {
            // Equal pixels can still be newer than those of a batch in between.
            let latest = self.latest.maps.get(&path);
            if latest.is_some_and(|latest| Arc::ptr_eq(latest, &sheet)) {
                self.latest.maps.remove(&path);
            }
        }
        if let Some(strays) = saved.strays {
            self.latest.strays.take_if(|latest| *latest == strays);
            self.strays = strays;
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
        let mut batch = batch;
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
        clock: Res<'_, WorldClock>,
        mut queue: ResMut<'_, Self>,
        (mut chunks, mut rooms, mut herds, mut stalls): (
            ResMut<'_, ChunkMap>,
            ResMut<'_, ServerRooms>,
            HerdSnapshots<'_, '_>,
            ResMut<'_, Stalls>,
        ),
        players: Query<'_, '_, SavedPlayer<'_>>,
        items: Query<'_, '_, LiveItem<'_>>,
    ) -> Result<(), ServerError> {
        if let Some(writer) = queue.writer.take()
            && let Some(saved) = block_on(writer)
        {
            queue.confirm(saved);
        }
        let captured = queue.capture(
            (&mut chunks, &mut rooms, &mut herds, &mut stalls),
            ItemSnapshots::from(&items).last_copy(),
            &players,
            clock.time(),
        );
        // Closing a paused or never-admitted session is still a final save.
        queue.latest.time = Some(clock.time());
        queue.batch = None;
        let mut result = queue.write_latest();
        // Nothing can retry after this, so outlast a short disk problem.
        for attempt in 1..Self::FLUSH_ATTEMPTS {
            if result.is_ok() {
                break;
            }
            tracing::warn!("retrying the final save (attempt {})", attempt + 1);
            thread::sleep(Self::RETRY_DELAY);
            result = queue.write_latest();
        }
        captured.and(result)
    }

    /// Write everything that is not on the disk yet, and tell about each part that is still
    /// not there.
    fn write_latest(&mut self) -> Result<(), ServerError> {
        let mut batch = self.latest.clone();
        batch.write(&self.save, self.rules.clone(), &self.registry)?;
        self.confirm(batch);
        if self.latest.maps.is_empty() {
            return Ok(());
        }
        let reason = "a part of a map could not be saved";
        Err(ServerError::World(reason.into()))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use crate::{DropSpawn, ItemBody, fire::Fires, tests::Harness};
    use bevy::{ecs::system::RunSystemOnce, math::DVec3};
    use voxelith_core::{COLUMN_CELLS, ItemStack};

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

    /// A sheet that looks like an older batch can still be newer than the one in between.
    #[test]
    fn a_sheet_that_turns_back_stays_queued() {
        let mut h = Harness::new("turning-sheet");
        let mut queue = h.app.world_mut().resource_mut::<SaveQueue>();
        let mut draw = |color: u16| {
            let tile = Box::new([color; COLUMN_CELLS]).into();
            queue.chart("player", IVec2::ZERO, tile).unwrap();
            queue.latest.clone()
        };
        let [first, second, _] = [5, 6, 5].map(&mut draw);
        queue.confirm(first);
        assert_eq!(queue.latest.maps.len(), 1);
        queue.confirm(second);
        let last = queue.latest.clone();
        assert_eq!(last.maps.len(), 1);
        queue.confirm(last);
        assert!(queue.latest.maps.is_empty());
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

    /// Only getting older is no reason to write a drop, until it leaves the memory.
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
        assert!(!world.resource::<ChunkMap>().0[&pos].dirty);
        assert!(world.resource::<SaveQueue>().batch.is_none());
        world.run_system_once(SaveQueue::flush).unwrap().unwrap();
        let content = Arc::clone(&world.resource::<Registry>().0);
        let save = world.resource::<WorldSave>();
        let chunk = save.load_chunk(pos, &content).unwrap().unwrap();
        assert_eq!(chunk.items[0].age.to_bits(), 60_f32.to_bits());
    }

    /// A normal exit keeps drops outside of the loaded land without a look at the disk, so
    /// that not even a damaged layer there stands in the way of the save.
    #[test]
    fn drops_on_missing_land_survive_shutdown() {
        let mut h = Harness::new("unloaded-drops");
        fs::write(h.dir.join("chunks/0_0_0.bin"), b"scratched").unwrap();
        let world = h.app.world_mut();
        let content = Arc::clone(&world.resource::<Registry>().0);
        let stack = ItemStack::builder()
            .item(content.items.id("base:stone").unwrap())
            .count(3)
            .build();
        let places = [IVec3::ZERO, IVec3::Y]
            .map(|layer| (ChunkPos(layer).origin().0 + IVec3::ONE).as_dvec3());
        for pos in places {
            world.write_message(
                DropSpawn::builder()
                    .pos(pos)
                    .stack(stack)
                    .velocity(Vec3::Y)
                    .build(),
            );
        }
        world.run_system_once(ItemBody::spawn).unwrap();
        // A repeated flush must not write either of them twice.
        for _ in 0..2 {
            world.run_system_once(SaveQueue::flush).unwrap().unwrap();
        }
        let save = world.resource::<WorldSave>();
        let saved = save.load_strays(&content).unwrap();
        assert_eq!(saved.len(), 2);
        for (item, pos) in saved.iter().zip(places) {
            assert_eq!((item.stack, item.pos), (stack, pos));
        }
        let layer = fs::read(h.dir.join("chunks/0_0_0.bin")).unwrap();
        assert_eq!(layer, b"scratched");

        // The next session holds the same ones, and has nothing new to write.
        let world = h.app.world_mut();
        let items: Vec<_> = world
            .query_filtered::<Entity, With<ItemBody>>()
            .iter(world)
            .collect();
        for item in items {
            world.despawn(item);
        }
        SaveQueue::restore(world, saved);
        world.run_system_once(SaveQueue::autosave).unwrap();
        assert!(world.resource::<SaveQueue>().batch.is_none());
        assert_eq!(world.query::<&ItemBody>().iter(world).count(), 2);
    }

    /// Nobody gets back what was picked up while an older save was still on its way.
    #[test]
    fn a_late_save_brings_no_drop_back() {
        let mut h = Harness::new("late-drops");
        let world = h.app.world_mut();
        let content = Arc::clone(&world.resource::<Registry>().0);
        let stone = content.items.id("base:stone").unwrap();
        let stray = SavedItem::builder()
            .pos(DVec3::splat(1.5))
            .stack(ItemStack::fresh(stone, 3, &content).unwrap())
            .age(0.)
            .build();
        ItemBody::restore(&mut world.commands(), &stray);
        world.flush();
        world.run_system_once(SaveQueue::autosave).unwrap();
        world.run_system_once(SaveQueue::update).unwrap();
        let item = world.query_filtered::<Entity, With<ItemBody>>();
        let item = { item }.single(world).unwrap();
        world.despawn(item);
        // Nobody has heard of the first write yet, so the disk still seems to be empty.
        world.run_system_once(SaveQueue::autosave).unwrap();
        for left in [1, 0] {
            let mut queue = world.resource_mut::<SaveQueue>();
            let writer = queue.writer.take().expect("a write");
            let saved = block_on(writer).expect("successful write");
            queue.confirm(saved);
            let strays = queue.save.load_strays(&content).unwrap();
            assert_eq!(strays.len(), left);
            world.run_system_once(SaveQueue::update).unwrap();
        }
        let queue = world.resource::<SaveQueue>();
        assert!(queue.latest.is_empty() && queue.strays.is_empty());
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
        chunk.set_environment(index, world.resource::<Fires>().blocks.pit.lit);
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
        let time = calendar
            .new_world_in(Default::default())
            .advanced(120., &calendar);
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
        let time = calendar
            .new_world_in(Default::default())
            .advanced(120., &calendar);
        world.insert_resource(
            WorldClock::builder().calendar(calendar).time(time).build(),
        );
        assert!(world.run_system_once(SaveQueue::flush).unwrap().is_err());
        assert_eq!(
            world.resource::<SaveQueue>().saved_time,
            calendar.new_world_in(Default::default())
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
