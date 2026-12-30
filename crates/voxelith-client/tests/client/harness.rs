use bevy::{
    input::{
        ButtonState,
        keyboard::{Key, KeyboardInput, NativeKey},
        mouse::AccumulatedMouseMotion,
    },
    math::DVec3,
    prelude::*,
    state::app::StatesPlugin,
    time::TimeUpdateStrategy,
    window::{CursorOptions, WindowEvent},
};
use std::{
    path::Path,
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};
use voxelith_client::{
    ClientChunks, ClientLight, ClientSchedule, ClientSession, GameplayPlugin,
    SessionPlugin, Settings, SettingsPlugin, SkyCyclePlugin, TerrainMaterial,
};
use voxelith_climate::{CalendarConfig, GameTime};
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, COLUMN_CELLS, CellState, ChunkCells,
    ChunkPos, ChunkStorage, ColumnPos, Content, LocalIndex,
};
use voxelith_protocol::{
    BlockChanged, ChunkData, ColumnClimate, Hello, LocalEndpoint,
    LocalTransport, PROTOCOL_VERSION, PlayerPose, TerrainEvent, Welcome,
};

/// Keep the server endpoint alive until a test deliberately disconnects it.
pub(crate) struct Harness(pub(crate) App, pub(crate) Option<LocalEndpoint>);

impl Harness {
    /// Tell where the player of these tests stands and looks.
    pub(crate) fn pose() -> PlayerPose {
        let height = f64::from(voxelith_core::SEA_LEVEL + 10);
        PlayerPose::builder()
            .position(DVec3::new(-0.5, height, 34.5))
            .yaw(1.25)
            .pitch(-0.45)
            .build()
    }

    /// Use the small layer pack for geometry, lighting and message tests.
    pub(crate) fn layer_content() -> Content {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../voxelith-core/tests/content/fixtures/layers");
        // Load the whole fixture before negotiating the client block table.
        Content::load(&root).expect("load layer fixture")
    }

    /// Keep the wire order different from the local pack to exercise negotiation.
    pub(crate) fn layers() -> BlockRegistry {
        let content = Self::layer_content();
        let codes = [
            "core:air",
            "test:rock",
            "test:leaves",
            "test:water",
            "test:glass",
            // Append required fire IDs without changing the layer fixture prefix.
            "base:fire-pit",
            "base:fire-pit-lit",
            "base:torch",
            "base:torch-out",
        ]
        .map(String::from);
        // The server has no items besides those of its blocks.
        let items = codes.iter().filter(|it| content.items.id(it).is_some());
        let items: Vec<_> = items.cloned().collect();
        content
            .reordered(&codes, &items)
            .expect("resolve layer fixture IDs")
            .blocks
    }

    /// Share the frame ordering and deterministic clock even without a renderer.
    pub(crate) fn base() -> Self {
        let mut app = App::new();
        // Pin the language so text assertions do not depend on the host's locale.
        app.insert_resource(Settings::builder().language("zh_cn").build())
            .add_plugins((
                MinimalPlugins,
                StatesPlugin,
                ClientSchedule,
                SettingsPlugin,
            ))
            .insert_resource(TimeUpdateStrategy::ManualDuration(
                Duration::ZERO,
            ));
        Self(app, None)
    }

    /// Queue one change of a key, as the window would report it.
    fn key(app: &mut App, key_code: KeyCode, state: ButtonState) {
        app.world_mut()
            .write_message(WindowEvent::from(KeyboardInput {
                key_code,
                logical_key: Key::Unidentified(NativeKey::Unidentified),
                state,
                text: None,
                repeat: false,
                window: Entity::PLACEHOLDER,
            }));
    }

    /// Press a key and keep it down.
    pub(crate) fn press_key(app: &mut App, key: KeyCode) {
        Self::key(app, key, ButtonState::Pressed);
    }

    /// Let go of a key.
    pub(crate) fn release_key(app: &mut App, key: KeyCode) {
        Self::key(app, key, ButtonState::Released);
    }

    /// Share CPU asset stores and input with the real integrated server tests.
    pub(crate) fn stores() -> App {
        let Self(mut app, _) = Self::base();
        // Publish real asset events for the shared lightmap and terrain materials.
        app.add_plugins(AssetPlugin::default())
            .init_asset::<bevy::render::storage::ShaderBuffer>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<GizmoAsset>>()
            .init_resource::<Assets<StandardMaterial>>()
            // The terrain store also owns blended water materials.
            .init_asset::<TerrainMaterial>()
            .init_resource::<AccumulatedMouseMotion>()
            .add_plugins(SkyCyclePlugin);
        // Pointer capture reads the same window and button state as the real client.
        app.init_resource::<ButtonInput<MouseButton>>();
        app.world_mut()
            .spawn((Window::default(), CursorOptions::default()));
        app
    }

    /// Attach a controlled protocol peer in place of the integrated server.
    pub(crate) fn connect(local: Content) -> Self {
        Self::connect_in(Self::stores(), local.into())
    }

    /// Allow fixtures to install UI and picking plugins before the app is finalized.
    pub(crate) fn connect_in(mut app: App, local: Arc<Content>) -> Self {
        app.add_plugins(SessionPlugin);
        let (server, client) = LocalTransport::pair();
        ClientSession::new(
            local,
            Hello {
                protocol_version: PROTOCOL_VERSION,
                player_name: "Player".into(),
                view_radius: 1,
            },
        )
        .expect("pack session textures")
        .connect(&mut app, client);
        app.add_plugins(GameplayPlugin);
        app.finish();
        app.cleanup();
        app.update();
        Self(app, Some(server))
    }

    /// Drive the same admission systems for both content packs.
    fn admit(mut self, welcome: Welcome) -> Self {
        self.0.world_mut().write_message(welcome);
        self.0.update();
        self
    }

    /// Share the bundled pack, which no test changes. It is loaded only once.
    pub(crate) fn pack() -> Arc<Content> {
        static PACK: LazyLock<Arc<Content>> = LazyLock::new(|| {
            Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
                .expect("load bundled content")
                .into()
        });
        Arc::clone(&PACK)
    }

    /// Apply the real handshake and leave the first gameplay frame to the caller.
    pub(crate) fn bundled(codes: Option<Vec<String>>) -> Self {
        Self::bundled_in(Self::stores(), codes)
    }

    /// Use the same content negotiation for layout tests and renderer-free sessions.
    pub(crate) fn bundled_in(app: App, codes: Option<Vec<String>>) -> Self {
        let local = Self::pack();
        // State-only blocks are absent from the negotiated item prefix.
        let mut blocks = codes.unwrap_or_else(|| local.blocks.codes());
        // Reduced test tables must still support the full fire interaction contract.
        for code in [
            "base:fire-pit",
            "base:fire-pit-lit",
            "base:torch",
            "base:torch-out",
        ] {
            if !blocks.iter().any(|name| name == code) {
                blocks.push(code.into());
            }
        }
        let items = blocks
            .iter()
            .filter(|code| local.items.id(code).is_some())
            .cloned()
            .chain(
                local
                    .items
                    .iter()
                    .filter(|(_, def)| def.block.is_none())
                    .map(|(_, def)| def.code.clone()),
            )
            .collect();
        let welcome = Welcome::builder()
            .fingerprint(local.fingerprint)
            .item_codes(items)
            .game_mode(default())
            .block_codes(blocks)
            .pose(Self::pose())
            .calendar(CalendarConfig {
                minutes_per_day: 24.,
                ..default()
            })
            .time(GameTime { total_hours: 12. })
            .climate_seed(17)
            .view_radius(1)
            .border(100)
            .build();
        Self::connect_in(app, local).admit(welcome)
    }

    /// Describe the layer fixture at noon with the camera at the origin.
    pub(crate) fn welcome(local: &BlockRegistry) -> Welcome {
        // Follow the negotiated block-item prefix with the single standalone stick.
        let items = local
            .iter()
            .filter(|(_, def)| !def.no_item)
            .map(|(_, def)| def.code.clone())
            .chain(["base:stick".into()])
            .collect();
        Welcome::builder()
            .fingerprint(Self::layer_content().fingerprint)
            .item_codes(items)
            .game_mode(default())
            .block_codes(local.codes())
            .pose(
                PlayerPose::builder()
                    .position(DVec3::ZERO)
                    .yaw(0.)
                    .pitch(0.)
                    .build(),
            )
            .calendar(default())
            .time(GameTime { total_hours: 12. })
            .climate_seed(0)
            .view_radius(1)
            .border(10000)
            .build()
    }

    /// Start a layer session just before the first gameplay frame.
    pub(crate) fn new() -> Self {
        let local = Self::layers();
        let welcome = Self::welcome(&local);
        Self::connect(Self::layer_content()).admit(welcome)
    }

    /// Build a layer event from plain blocks or a snapshot shared with the test.
    pub(crate) fn layer(
        pos: ChunkPos,
        cells: impl Into<ChunkCells>,
    ) -> TerrainEvent {
        let cells = cells.into();
        TerrainEvent::Data(ChunkData::builder().pos(pos).cells(cells).build())
    }

    /// Build the event of one changed cell.
    pub(crate) fn edit(
        pos: BlockPos,
        cell: impl Into<CellState>,
    ) -> TerrainEvent {
        let cell = cell.into();
        TerrainEvent::Edit(BlockChanged { pos, cell })
    }

    /// Queue one layer through the same event stream as live terrain.
    pub(crate) fn send_layer(&mut self, pos: ChunkPos, storage: ChunkStorage) {
        self.0.world_mut().write_message(Self::layer(pos, storage));
    }

    /// Supply the missing layers needed for lighting without replacing loaded data.
    pub(crate) fn fill_air_except(&mut self, target: ChunkPos) {
        for pos in ChunkPos::column_layers(target.column()) {
            if pos != target
                && self
                    .0
                    .world()
                    .resource::<ClientChunks>()
                    .snapshot(pos)
                    .is_none()
            {
                self.send_layer(pos, ChunkStorage::Uniform(BlockId::AIR));
            }
        }
    }

    /// Give all cells of a column the same climate, in the units of the wire.
    pub(crate) fn climate_of(
        column: ColumnPos,
        temperature: i8,
        rainfall: u8,
        sea: u8,
    ) -> ColumnClimate {
        ColumnClimate::builder()
            .column(column)
            .temperature(Box::new([temperature; COLUMN_CELLS]))
            .rainfall(Box::new([rainfall; COLUMN_CELLS]))
            .sea(Box::new([sea; COLUMN_CELLS]))
            .build()
    }

    /// A warm, dry cell gives the fixture map a pure green climate color.
    pub(crate) fn send_climate(&mut self, column: ColumnPos) {
        let climate = Self::climate_of(column, 70, 0, 0);
        self.0
            .world_mut()
            .write_message(TerrainEvent::Climate(climate));
    }

    /// Stream one exposed block away from all chunk seams.
    pub(crate) fn block(&mut self, pos: ChunkPos, id: BlockId) {
        self.fill_air_except(pos);
        let mut storage = ChunkStorage::Uniform(BlockId::AIR);
        storage.set(LocalIndex::new(3, 4, 5), id);
        self.send_layer(pos, storage);
    }

    /// Update until a worker has lit a column, then stop in that same frame.
    pub(crate) fn light(&mut self, column: ColumnPos) {
        let start = Instant::now();
        loop {
            self.0.update();
            let light = self.0.world().resource::<ClientLight>();
            if light.levels().is_lit(column) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::yield_now();
        }
    }
}
