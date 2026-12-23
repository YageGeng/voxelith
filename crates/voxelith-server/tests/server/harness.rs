use std::{
    cell::OnceCell,
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use bevy::{
    ecs::system::SystemParam, math::DVec3, prelude::*,
    state::app::StatesPlugin, time::TimeUpdateStrategy,
};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, CHUNK_LAYERS, CHUNK_SIZE, CellState,
    ChunkPos, Content, HeldSlot, ItemId, ItemStack, WorldBorder,
};
use voxelith_protocol::*;
use voxelith_server::{
    ChunkMap, DropSpawn, PlayerInventory, ServerConfig, ServerPlugin,
    WorldCreation, WorldSave,
};
use voxelith_worldgen::{Generator, WorldGenConfig};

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

/// Every terrain change by kind, for tests that do not check the order.
#[derive(SystemParam)]
struct TerrainInboxes<'w> {
    climates: ResMut<'w, Inbox<ColumnClimate>>,
    data: ResMut<'w, Inbox<ChunkData>>,
    unloads: ResMut<'w, Inbox<ChunkUnload>>,
    batches: ResMut<'w, Inbox<BlockBatch>>,
    edits: ResMut<'w, Inbox<BlockChanged>>,
}

impl TerrainInboxes<'_> {
    /// Keep both the combined history and one history per kind.
    fn install(app: &mut App) {
        Inbox::<TerrainEvent>::install(app);
        app.insert_resource(Inbox::<ColumnClimate>(Vec::new()))
            .insert_resource(Inbox::<ChunkData>(Vec::new()))
            .insert_resource(Inbox::<ChunkUnload>(Vec::new()))
            .insert_resource(Inbox::<BlockBatch>(Vec::new()))
            .insert_resource(Inbox::<BlockChanged>(Vec::new()))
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
                TerrainEvent::Unload(m) => inboxes.unloads.0.push(m),
                TerrainEvent::Batch(m) => inboxes.batches.0.push(m),
                TerrainEvent::Edit(m) => inboxes.edits.0.push(m),
            }
        }
    }
}

/// Own the temporary directory across restarts and clean it after the apps.
pub struct TestWorld(pub ServerConfig);

impl TestWorld {
    /// After the app drops, wait for any writer still holding this world's lock.
    pub(super) fn wait_for_writer(&self) {
        let path = self.0.world_dir.join("session.lock");
        // Some fixtures create only a directory and never open a world.
        if path.exists() {
            fs::File::open(path)
                .and_then(|lock| lock.lock())
                .expect("released world");
        }
    }

    /// Read the actual on-disk metadata after a save boundary.
    pub fn metadata(&self) -> serde_json::Value {
        let bytes =
            fs::read(self.0.world_dir.join("world.json")).expect("metadata");
        serde_json::from_slice(&bytes).expect("world JSON")
    }

    /// Install a metadata fixture before the server opens the world.
    pub fn write_metadata(&self, metadata: &serde_json::Value) {
        fs::write(self.0.world_dir.join("world.json"), metadata.to_string())
            .expect("metadata fixture");
    }

    /// Locate files from actual chunk coordinates, including negative columns.
    pub fn chunk_path(&self, pos: ChunkPos) -> PathBuf {
        let [x, y, z] = pos.0.to_array();
        self.0.world_dir.join(format!("chunks/{x}_{y}_{z}.bin"))
    }

    /// Copy the bundled pack before a test changes definitions on disk.
    pub(super) fn with_private_content() -> Self {
        let mut save = Self::new();
        let root = save.0.world_dir.join("content");
        // Keep world generation intact and all fixture writes in the private save.
        let mut dirs =
            vec![(save.0.content_root.join("base"), root.join("base"))];
        while let Some((source, target)) = dirs.pop() {
            fs::create_dir_all(&target).expect("fixture directory");
            for entry in fs::read_dir(source).expect("base pack") {
                let entry = entry.expect("pack entry");
                let dest = target.join(entry.file_name());
                if entry.path().is_dir() {
                    dirs.push((entry.path(), dest));
                } else {
                    fs::copy(entry.path(), dest).expect("copy pack file");
                }
            }
        }
        save.0.content_root = root;
        save
    }

    /// Allocate a private directory so cleanup can never remove a preexisting save.
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "voxelith-server-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let root = PathBuf::from(BlockRegistry::BUNDLED_CONTENT);
        std::fs::create_dir(&dir).expect("private world directory");
        Self(
            ServerConfig::builder()
                .creation(Some(WorldCreation::for_directory(&dir, 0)))
                .world_dir(dir)
                .content_root(root)
                .view_radius(1)
                .build(),
        )
    }
}

impl Drop for TestWorld {
    /// Remove only the private world created for this test.
    fn drop(&mut self) {
        // A background rename during removal can leave a partially deleted world.
        self.wait_for_writer();
        std::fs::remove_dir_all(&self.0.world_dir).expect("clean test world");
    }
}

#[derive(TypedBuilder)]
pub struct Harness {
    pub server: App,
    pub clients: Vec<App>,
    // Persistence needs both tables from the same content load.
    pub content: Content,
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
            let save = self.server.world().resource::<WorldSave>();
            Generator::new(
                save.seed(),
                save.border(),
                WorldGenConfig::load(
                    &config.content_root,
                    &self.content.blocks,
                )
                .expect("worldgen pack"),
            )
        })
    }

    /// Pick the first reachable cell above the players' bodies for both transports.
    pub fn target(spawn: DVec3) -> BlockPos {
        BlockPos(spawn.floor().as_ivec3() + 2 * IVec3::Y)
    }

    /// Set a known starting cell without registering a player edit or dirtying the chunk.
    ///
    /// Use `ChunkMap::set_block` once the simulation tracks the cell.
    pub fn stamp(&mut self, pos: BlockPos, block: BlockId) {
        self.stamp_cell(pos, block.into());
    }

    /// Seed both the block and its buried plant without a simulated player edit.
    pub fn stamp_cell(&mut self, pos: BlockPos, cell: CellState) {
        let mut chunks = self.server.world_mut().resource_mut::<ChunkMap>();
        let chunk = chunks.0.get_mut(&pos.chunk()).expect("loaded chunk");
        assert!(!chunk.fires.contains_key(&pos.local()), "burning {pos:?}");
        chunk.set_cell_environment(pos.local(), cell);
    }

    /// Resolve a test client by name so entity ordering never picks another owner.
    pub fn player(&mut self, client: usize) -> Mut<'_, PlayerInventory> {
        let world = self.server.world_mut();
        let name = format!("Player{client}");
        world
            .query::<(&PlayerName, &mut PlayerInventory)>()
            .iter_mut(world)
            .find(|(player, _)| player.0 == name)
            .expect("admitted player")
            .1
    }

    /// Return the hand populated by this fixture so placement names the same cell.
    pub fn equip(&mut self, client: usize, block: BlockId) -> HeldSlot {
        // A state-only block shifts the IDs of all later block items.
        // Preserve deliberately invalid IDs for the rejection tests.
        let item = match self.content.blocks.def(block) {
            Some(def) if !def.no_item => self
                .content
                .items
                .id(&def.code)
                .expect("placeable block item"),
            Some(_) => ItemId(0),
            None => ItemId(block.0),
        };
        self.player(client).inventory.hotbar[0] =
            Some(ItemStack::builder().item(item).count(1).build());
        HeldSlot::Hotbar(0)
    }

    /// Capture the item at send time so a later inventory edit cannot change this placement.
    pub fn place(
        &mut self,
        client: usize,
        pos: BlockPos,
        slot: HeldSlot,
    ) -> PlaceBlock {
        let expected_item =
            self.player(client).inventory.held(slot).map(|s| s.item);
        let request = PlaceBlock {
            pos,
            slot,
            expected_item,
        };
        self.send(client, request);
        request
    }

    /// Record the current item, including empty-hand clicks on a rack or a bush.
    pub fn interact(&mut self, client: usize, pos: BlockPos, slot: HeldSlot) {
        let expected_item =
            self.player(client).inventory.held(slot).map(|s| s.item);
        self.send(
            client,
            Interact {
                pos,
                slot,
                expected_item,
            },
        );
    }

    /// Read all server-side spawn requests across the simulated ticks.
    pub fn drops(&self) -> &[DropSpawn] {
        &self.server.world().resource::<Inbox<DropSpawn>>().0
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
        app.insert_resource(TimeUpdateStrategy::ManualDuration(
            ServerPlugin::TICK,
        ));
        app.finish();
        app.cleanup();
        app
    }

    /// Build fresh apps against a new or previously saved directory.
    pub fn open(save: TestWorld, count: usize) -> Self {
        let config = save.0.clone();
        // Keep harness and server IDs in sync through the shared loader.
        let content = Content::load(&config.content_root).expect("base pack");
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

    /// Wait for the entire spawn volume before testing edits or movement.
    pub fn playing(count: usize) -> Self {
        let mut h = Self::connected(count);
        for i in 0..count {
            h.hello(i, PROTOCOL_VERSION);
        }
        let expected = Self::chunks_for(h.save.0.view_radius);
        h.pump_until(
            |h| {
                (0..count).all(|i| h.received::<ChunkData>(i).len() >= expected)
            },
            200,
        );
        h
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

    /// Move through the normal unreliable channel and await the server tick.
    pub fn move_to(&mut self, position: DVec3) {
        self.send(
            0,
            PlayerMove(PlayerPose {
                position,
                yaw: 0.25,
                pitch: -0.5,
            }),
        );
        self.pump(2);
    }

    /// Place the only player without walking there or checking collisions.
    pub fn move_player(&mut self, position: DVec3) {
        let world = self.server.world_mut();
        world
            .query::<&mut PlayerPose>()
            .single_mut(world)
            .expect("single active player")
            .position = position;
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

    /// Yield to workers while keeping the simulated tick count bounded.
    pub fn pump_until(
        &mut self,
        mut done: impl FnMut(&Self) -> bool,
        max: usize,
    ) {
        for tick in 0..max {
            self.pump(1);
            if done(self) {
                return;
            }
            // Back off under parallel test load so generation can finish before
            // the manual clock crosses a save boundary on slow machines.
            let delay = (tick + 1).min(20) as u64;
            std::thread::sleep(Duration::from_millis(delay));
        }
        assert!(done(self), "condition not reached after {max} ticks");
    }
}
