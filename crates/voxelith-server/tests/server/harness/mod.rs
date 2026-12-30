//! The server with its clients over the local transport, one tick at a time.
mod angling;
mod cells;
mod craft;
mod disk;
mod fires;
mod foundry;
mod meadow;
mod news;
mod player;
mod rest;
mod scenes;
mod shore;
mod threaded;

use std::{cell::OnceCell, fs, sync::Arc, time::Duration};

use bevy::{
    ecs::{
        schedule::{Schedules, SingleThreadedExecutor},
        system::SystemParam,
    },
    math::DVec3,
    prelude::*,
    state::app::StatesPlugin,
    time::TimeUpdateStrategy,
};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    CHUNK_LAYERS, CHUNK_SIZE, ChunkPos, Content, HeldSlot, WorldBorder,
};
use voxelith_protocol::*;
use voxelith_server::{
    ChunkMap, DropSpawn, ServerConfig, ServerPlugin, WorldClock, WorldRules,
    WorldSave,
};
use voxelith_worldgen::{Generator, WorldGenConfig};

pub use disk::TestWorld;
pub use meadow::{NOON, Seen};

/// The slot that is selected from the beginning.
const HAND: HeldSlot = HeldSlot::Hotbar(0);

/// Retain the complete message history across Bevy's message cleanup.
#[derive(Resource)]
pub struct Inbox<T: Send + Sync + 'static>(pub Vec<T>);

impl<T: Message + Clone> Inbox<T> {
    /// Record packets on the receiving app, including the last rejection.
    fn record(
        mut messages: MessageReader<'_, '_, T>,
        mut inbox: ResMut<'_, Self>,
    ) {
        inbox.0.extend(messages.read().cloned());
    }

    /// Install a separate history for this message type on one client.
    fn install(app: &mut App) {
        app.insert_resource(Self(Vec::new()))
            .add_systems(Update, Self::record);
    }
}

/// A layer that the server could not read.
#[derive(Debug, PartialEq, Eq)]
pub struct Damaged(pub ChunkPos);

/// Every terrain change by kind, for tests that do not check the order.
#[derive(SystemParam)]
struct TerrainInboxes<'w> {
    climates: ResMut<'w, Inbox<ColumnClimate>>,
    data: ResMut<'w, Inbox<ChunkData>>,
    damaged: ResMut<'w, Inbox<Damaged>>,
    unloads: ResMut<'w, Inbox<ColumnUnload>>,
    batches: ResMut<'w, Inbox<BlockBatch>>,
    edits: ResMut<'w, Inbox<BlockChanged>>,
    blanks: ResMut<'w, Inbox<BlankChanged>>,
    anvils: ResMut<'w, Inbox<AnvilChanged>>,
    casts: ResMut<'w, Inbox<CastChanged>>,
    barrels: ResMut<'w, Inbox<BarrelChanged>>,
    signs: ResMut<'w, Inbox<SignChanged>>,
    tended: ResMut<'w, Inbox<PlantTended>>,
    farms: ResMut<'w, Inbox<FarmBatch>>,
    felled: ResMut<'w, Inbox<TreeFelled>>,
}

impl TerrainInboxes<'_> {
    /// Keep both the combined history and one history per kind.
    fn install(app: &mut App) {
        Inbox::<TerrainEvent>::install(app);
        app.insert_resource(Inbox::<ColumnClimate>(Vec::new()))
            .insert_resource(Inbox::<ChunkData>(Vec::new()))
            .insert_resource(Inbox::<Damaged>(Vec::new()))
            .insert_resource(Inbox::<ColumnUnload>(Vec::new()))
            .insert_resource(Inbox::<BlockBatch>(Vec::new()))
            .insert_resource(Inbox::<BlockChanged>(Vec::new()))
            .insert_resource(Inbox::<BlankChanged>(Vec::new()))
            .insert_resource(Inbox::<AnvilChanged>(Vec::new()))
            .insert_resource(Inbox::<CastChanged>(Vec::new()))
            .insert_resource(Inbox::<BarrelChanged>(Vec::new()))
            .insert_resource(Inbox::<SignChanged>(Vec::new()))
            .insert_resource(Inbox::<PlantTended>(Vec::new()))
            .insert_resource(Inbox::<FarmBatch>(Vec::new()))
            .insert_resource(Inbox::<TreeFelled>(Vec::new()))
            .add_systems(Update, Self::sort);
    }

    /// Unpack each event exactly as a client would receive it.
    fn sort(
        mut events: MessageReader<'_, '_, TerrainEvent>,
        mut inboxes: TerrainInboxes<'_>,
    ) {
        for event in events.read().cloned() {
            match event {
                TerrainEvent::Climate(m) => inboxes.climates.0.push(m),
                TerrainEvent::Data(m) => inboxes.data.0.push(m),
                TerrainEvent::Damaged(m) => inboxes.damaged.0.push(Damaged(m)),
                TerrainEvent::Unload(m) => inboxes.unloads.0.push(m),
                TerrainEvent::Batch(m) => inboxes.batches.0.push(m),
                TerrainEvent::Edit(m) => inboxes.edits.0.push(m),
                TerrainEvent::Blank(m) => inboxes.blanks.0.push(m),
                TerrainEvent::Anvil(m) => inboxes.anvils.0.push(m),
                TerrainEvent::Cast(m) => inboxes.casts.0.push(m),
                TerrainEvent::Barrel(m) => inboxes.barrels.0.push(m),
                TerrainEvent::Sign(m) => inboxes.signs.0.push(m),
                TerrainEvent::Tended(m) => inboxes.tended.0.push(m),
                TerrainEvent::Farms(m) => inboxes.farms.0.push(m),
                TerrainEvent::Felled(m) => inboxes.felled.0.push(m),
            }
        }
    }
}

#[derive(TypedBuilder)]
pub struct Harness {
    pub server: App,
    pub clients: Vec<App>,
    // Persistence needs both tables from the same content load.
    pub content: Arc<Content>,
    pub save: TestWorld,
    #[builder(default)]
    generator: OnceCell<Generator>,
    pub spawn: DVec3,
}

impl Harness {
    /// Count fixed updates through the first tick reaching the requested duration.
    pub fn ticks(duration: Duration) -> usize {
        duration.as_nanos().div_ceil(ServerPlugin::TICK.as_nanos()) as usize
    }

    /// Allow only accumulated floating-point error in game-hour comparisons.
    #[track_caller]
    pub fn assert_hours(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "expected {expected} hours, got {actual}"
        );
    }

    /// Count full-height chunks in an unclipped square subscription.
    pub fn chunks_for(radius: u32) -> usize {
        (2 * radius as usize + 1).pow(2) * CHUNK_LAYERS as usize
    }

    /// Load independent terrain only for tests comparing generated snapshots.
    pub fn generator(&self) -> &Generator {
        self.generator.get_or_init(|| {
            let config = self.server.world().resource::<ServerConfig>();
            // Reopened worlds may differ from the supplied creation defaults.
            let rules = self.server.world().resource::<WorldRules>();
            Generator::new(
                rules.seed,
                rules.border,
                WorldGenConfig::load(
                    &config.content_root,
                    &self.content.blocks,
                )
                .expect("worldgen pack"),
            )
            .starting_in(rules.start_season)
            .with_ores(rules.ore)
        })
    }

    /// Use a small world so the spawn is within walking distance of a wall.
    pub fn bounded(border: i32) -> Self {
        let mut world = TestWorld::new();
        world.0.creation.as_mut().expect("new world options").border = border;
        // Cover even the farthest column if the spawn lies at one wall.
        let width = WorldBorder(border).chunk_range().count();
        world.0.view_radius = (width - 1) as u32;
        let mut h = Self::open(world, 1);
        h.hello(0, PROTOCOL_VERSION);
        let expected = width.pow(2) * CHUNK_LAYERS as usize;
        h.pump_until(|h| h.received::<ChunkData>(0).len() == expected, 300);
        h
    }

    /// Connect independent clients before finishing the server plugins.
    pub fn connected(count: usize) -> Self {
        Self::open(TestWorld::new(), count)
    }

    /// Use the same transport and inboxes for manual and threaded servers.
    pub fn client(end: LocalEndpoint) -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            StatesPlugin,
            RepliconPlugins,
            ProtocolPlugin,
            LocalClientPlugin,
        ))
        .insert_resource(LocalClient::from(end));
        Inbox::<Welcome>::install(&mut app);
        // Keep owner-only snapshots for privacy and reconciliation assertions.
        Inbox::<InventorySnapshot>::install(&mut app);
        Inbox::<Rejected>::install(&mut app);
        // Keep clock corrections and column metadata across fixed ticks.
        Inbox::<TimeSync>::install(&mut app);
        // Collect every confirmation to detect redundant replies in a tick.
        Inbox::<ViewDistanceConfirmed>::install(&mut app);
        TerrainInboxes::install(&mut app);
        Inbox::<Correction>::install(&mut app);
        // Record hit feedback separately on each connected client.
        Inbox::<Hurt>::install(&mut app);
        Inbox::<BodyWarmth>::install(&mut app);
        Inbox::<BedNotice>::install(&mut app);
        Inbox::<WorkStopped>::install(&mut app);
        Inbox::<StallView>::install(&mut app);
        Inbox::<VillageHint>::install(&mut app);
        Inbox::<LandTaken>::install(&mut app);
        Inbox::<FellingTime>::install(&mut app);
        Inbox::<LineLanded>::install(&mut app);
        Inbox::<WorldNoise>::install(&mut app);
        Inbox::<Progress>::install(&mut app);
        Inbox::<SheetData>::install(&mut app);
        Inbox::<SurveyReceipt>::install(&mut app);
        Inbox::<WaypointList>::install(&mut app);
        Inbox::<ReadingList>::install(&mut app);
        Inbox::<ProspectNews>::install(&mut app);
        app.insert_resource(TimeUpdateStrategy::ManualDuration(
            ServerPlugin::TICK,
        ));
        // Thousands of nearly empty ticks finish sooner without waking workers.
        let mut schedules = app.world_mut().resource_mut::<Schedules>();
        for (_, schedule) in schedules.iter_mut() {
            schedule.set_executor(SingleThreadedExecutor::new());
        }
        app.finish();
        app.cleanup();
        app
    }

    /// Build fresh apps against a new or previously saved directory.
    pub fn open(save: TestWorld, count: usize) -> Self {
        // A program that another test starts can hold on to the lock for a moment.
        save.wait_for_writer();
        let mut config = save.0.clone();
        // Keep harness and server IDs in sync, and read the pack only once for all tests.
        let content = save.content();
        config.content = Some(Arc::clone(&content));
        let (end, first) = LocalTransport::pair();
        let mut server = config.build_app(end).expect("headless server");
        // Read the actual world spawn even before a greeting or a saved pose.
        let spawn = server.world().resource::<WorldSave>().spawn();
        let mut ends = vec![first];
        for _ in 1..count {
            let (end, client) = LocalTransport::pair();
            server.add_plugins(LocalServerPlugin(end));
            ends.push(client);
        }
        let clients: Vec<_> = ends.into_iter().map(Self::client).collect();
        server.insert_resource(TimeUpdateStrategy::ManualDuration(
            ServerPlugin::TICK,
        ));
        // Record messages before Bevy retires them, without consuming them.
        Inbox::<DropSpawn>::install(&mut server);
        server.finish();
        server.cleanup();
        let mut harness = Self::builder()
            .server(server)
            .clients(clients)
            .content(content)
            .spawn(spawn)
            .save(save)
            .build();
        harness.pump(3);
        harness
    }

    /// Join a new world with the entire spawn volume loaded.
    pub fn playing(count: usize) -> Self {
        Self::enter(TestWorld::new(), count)
    }

    /// Open a prepared world and let every client in.
    pub fn enter(save: TestWorld, count: usize) -> Self {
        let mut h = Self::open(save, count);
        h.admit();
        h
    }

    /// Let every client in and wait until each has its whole view.
    ///
    /// Later changes then arrive as edits, not as late snapshots.
    pub fn admit(&mut self) {
        for client in 0..self.clients.len() {
            self.hello(client, PROTOCOL_VERSION);
        }
        let expected = Self::chunks_for(self.save.0.view_radius);
        self.pump_until(
            |h| {
                (0..h.clients.len())
                    .all(|i| h.received::<ChunkData>(i).len() == expected)
            },
            300,
        );
    }

    /// Initiate a game session independently of transport authentication.
    pub fn hello(&mut self, client: usize, protocol_version: u32) {
        self.send(
            client,
            Hello {
                protocol_version,
                player_name: format!("Player{client}"),
                view_radius: self.save.0.view_radius,
            },
        );
    }

    /// Queue input on the selected client for its next transport flush.
    pub fn send<T: Message>(&mut self, client: usize, message: T) {
        self.clients
            .get_mut(client)
            .expect("client")
            .world_mut()
            .write_message(message);
    }

    /// Move the authoritative pose beyond the retention ring, then return to reload.
    pub fn round_trip(&mut self) {
        // Isolate interest changes from travel over hills and through trees.
        let target = Self::target(self.spawn).chunk();
        // Repeated clean evictions must each wait for their own snapshot.
        let previous = self
            .received::<ChunkData>(0)
            .iter()
            .filter(|c| c.pos == target)
            .count();
        for offset in [3 * CHUNK_SIZE, 0] {
            self.move_player(self.spawn + DVec3::Z * f64::from(offset));
            self.pump(2);
            if offset != 0 {
                // Every sibling must leave memory before comparing regenerated layers.
                let chunks = &self.server.world().resource::<ChunkMap>().0;
                assert!(chunks.keys().all(|pos| pos.0.xz() != target.0.xz()));
            }
        }
        self.pump_until(
            |h| {
                h.received::<ChunkData>(0)
                    .iter()
                    .filter(|c| c.pos == target)
                    .count()
                    == previous + 1
            },
            500,
        );
    }

    /// Read all messages delivered to a particular client.
    pub fn received<T: Send + Sync + 'static>(&self, client: usize) -> &[T] {
        &self
            .clients
            .get(client)
            .expect("client")
            .world()
            .resource::<Inbox<T>>()
            .0
    }

    /// Advance each server tick before its corresponding client frames.
    pub fn pump(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.server.update();
            for client in &mut self.clients {
                client.update();
            }
        }
    }

    /// So many of the last ticks before a test gives up take this long, since a busy disk
    /// needs time and not ticks. The first ones never do.
    const PATIENCE: (usize, Duration) = (40, Duration::from_millis(250));

    /// Go on until something has happened that depends on nothing but the simulated time. For
    /// whatever has to come from a worker or the disk there is [`Self::pump_until`].
    pub fn run_until(
        &mut self,
        mut done: impl FnMut(&Self) -> bool,
        max: usize,
    ) {
        let happened = (0..max).any(|_| {
            self.pump(1);
            done(self)
        });
        assert!(happened, "condition not reached after {max} ticks");
    }

    /// Yield to workers while keeping the simulated tick count bounded.
    pub fn pump_until(
        &mut self,
        mut done: impl FnMut(&Self) -> bool,
        max: usize,
    ) {
        let (patient, long) = Self::PATIENCE;
        let patient = max.saturating_sub(patient).max(patient);
        for tick in 0..max {
            self.pump(1);
            if done(self) {
                return;
            }
            // Back off under parallel test load so generation can finish before
            // the manual clock crosses a save boundary on slow machines.
            let short = Duration::from_millis((tick + 1).min(20) as u64);
            std::thread::sleep(if tick < patient { short } else { long });
        }
        assert!(done(self), "condition not reached after {max} ticks");
    }

    /// Disconnect the last player, discard memory and join the same world.
    pub fn restart(mut self) -> Self {
        let edited = !self.received::<BlockChanged>(0).is_empty();
        // Every save after this moment knows all that the test has done.
        let hour = self.hours();
        self.pump(1);
        if self.hours() <= hour {
            // The clock stands still in a pause, also after everybody has left.
            self.send(0, Pause(false));
            self.pump(2);
        }
        self.clients.clear();
        // The manual harness has no ServerHandle to join the departure batch.
        let player = self.save.player_path("Player0");
        let chunk = self.save.chunk_path(Self::target(self.spawn).chunk());
        // The file may be there since the player came.
        let _ = fs::remove_file(&player);
        self.pump_until(
            |h| {
                player.is_file()
                    && (!edited || chunk.is_file())
                    && h.save.is_younger(hour)
            },
            300,
        );
        drop(self.server);
        // The writer can outlive the server for a moment and still own the lock.
        self.save.wait_for_writer();
        Self::enter(self.save, 1)
    }

    /// Reload saved cells at an exact season without advancing through intermediate years.
    pub fn reopen_at(self, hour: f64) -> Self {
        drop(self.server);
        // The writer can still replace world.json after the player file appears.
        self.save.wait_for_writer();
        self.save.set_hour(hour);
        Self::enter(self.save, 1)
    }

    /// Skip ahead on the running clock, into the given hour.
    pub fn jump_to(&mut self, hour: f64) {
        let world = self.server.world_mut();
        let clock = world.resource::<WorldClock>();
        // Stay clear of the boundary, where rounding could fall back into the hour before.
        let seconds = (hour + 0.25 - clock.time().total_hours)
            / clock.calendar().game_hours_per_real_second();
        world
            .resource_mut::<Time<Fixed>>()
            .advance_by(Duration::from_secs_f64(seconds));
        world.run_schedule(FixedUpdate);
    }
}
