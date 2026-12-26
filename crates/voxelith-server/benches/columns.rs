use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

use bevy::{
    math::Vec3Swizzles, prelude::*, state::app::StatesPlugin,
    time::TimeUpdateStrategy,
};
use bevy_replicon::prelude::*;
use criterion::{BatchSize, Criterion};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockRegistry, CELL_COUNT, CHUNK_LAYERS, CHUNK_SIZE, ChunkPos, Content,
    Farm, FarmWater, Fertility, FireState, ItemStack, LocalIndex, PitTop, Rack,
};
use voxelith_protocol::{
    Hello, LocalClient, LocalClientPlugin, LocalTransport, PROTOCOL_VERSION,
    ProtocolPlugin,
};
use voxelith_server::{
    ChunkMap, ServerConfig, ServerPlugin, WorldClock, WorldRules,
};

/// Own one private world directory across all sessions of a benchmark.
struct Bench {
    config: ServerConfig,
    view: u32,
}

impl Bench {
    const VIEW: u32 = 2;
    /// Enough columns for the farmland of a large village.
    const FARM_VIEW: u32 = 3;

    /// Create the world once, so every session starts from the same files.
    fn new(name: &str, view: u32) -> Self {
        let dir = std::env::temp_dir()
            .join(format!("voxelith-bench-{name}-{}", std::process::id()));
        fs::create_dir(&dir).expect("private world directory");
        let config = ServerConfig::builder()
            .creation(Some(WorldRules::for_directory(&dir, 0)))
            .world_dir(dir)
            .content_root(PathBuf::from(BlockRegistry::BUNDLED_CONTENT))
            .view_radius(view)
            .build();
        Self { config, view }
    }

    /// Start a session and stop right before the first column is requested.
    fn join(&self) -> (App, App) {
        let (server_end, client_end) = LocalTransport::pair();
        let mut server =
            self.config.clone().build_app(server_end).expect("server");
        let mut client = App::new();
        client
            .add_plugins((
                MinimalPlugins,
                StatesPlugin,
                RepliconPlugins,
                ProtocolPlugin,
                LocalClientPlugin,
            ))
            .insert_resource(LocalClient::from(client_end));
        for app in [&mut server, &mut client] {
            app.insert_resource(TimeUpdateStrategy::ManualDuration(
                ServerPlugin::TICK,
            ));
            app.finish();
            app.cleanup();
        }
        for _ in 0..3 {
            server.update();
            client.update();
        }
        client.world_mut().write_message(Hello {
            protocol_version: PROTOCOL_VERSION,
            player_name: "Bench".into(),
            view_radius: self.view,
        });
        client.update();
        (server, client)
    }

    /// Tick until the whole view is resident, yielding to the column workers.
    fn load(&self, server: &mut App) {
        let columns = (2 * self.view as usize + 1).pow(2);
        let chunks = columns * CHUNK_LAYERS as usize;
        let start = Instant::now();
        while server.world().resource::<ChunkMap>().0.len() < chunks {
            assert!(start.elapsed() < Duration::from_secs(60), "view loads");
            server.update();
            std::thread::yield_now();
        }
    }

    /// Give every layer a file, as if the player had edited all of them.
    fn save_view(&self, content: &Content) {
        let (mut server, _client) = self.join();
        self.load(&mut server);
        let dir = self.config.world_dir.join("chunks");
        for (pos, chunk) in &server.world().resource::<ChunkMap>().0 {
            let [x, y, z] = pos.0.to_array();
            let path = dir.join(format!("{x}_{y}_{z}.bin"));
            fs::write(path, chunk.to_saved_bytes(content)).expect("layer file");
        }
    }

    /// Let one server tick take a whole hour of the game, however long a day is.
    fn pass_hour(server: &mut App) {
        let calendar = server.world().resource::<WorldClock>().calendar();
        let hour = calendar.game_hours_per_real_second().recip();
        Self::pass(server, Duration::from_secs_f64(hour));
    }

    /// Run one tick that takes this long.
    fn pass(server: &mut App, time: Duration) {
        let world = server.world_mut();
        world.resource_mut::<Time<Fixed>>().advance_by(time);
        world.run_schedule(FixedUpdate);
    }

    /// Lay out the same field in many columns, one crop on every cell but the
    /// water. No cell is more than three away from that.
    fn sow(server: &mut App, content: &Content, field: &Field) {
        let time = server.world().resource::<WorldClock>().time();
        let now = u32::try_from(time.whole_hours()).expect("a new world");
        let farm = Farm::tilled(Fertility::Medium, FarmWater::Dry, now);
        let mut chunks = server.world_mut().resource_mut::<ChunkMap>();
        for chunk in chunks.0.values_mut() {
            chunk.farms.clear();
        }
        let id = |code| content.blocks.id(code).expect("shipped block");
        let soil = id("base:farmland-medium");
        let columns = chunks.0.keys().filter(|pos| pos.0.y == 0);
        let mut columns: Vec<_> = columns.map(|pos| pos.0.xz()).collect();
        columns.sort_by_key(|column| column.to_array());
        columns.truncate(Field::COLUMNS);
        for column in columns {
            let [ground, above] = [Field::LAYER, Field::LAYER + 1]
                .map(|y| ChunkPos(column.extend(y).xzy()));
            for cell in 0..field.cells {
                let top = LocalIndex::from_column(cell, CHUNK_SIZE as u8 - 1);
                let (x, _, z) = top.xyz();
                let ground = chunks.0.get_mut(&ground).expect("a layer");
                if x % 7 == 3 && z % 7 == 3 {
                    ground.set_environment(top, id(field.water));
                    continue;
                }
                ground.set_environment(top, soil);
                ground.farms.insert(top, farm);
                let bottom = LocalIndex::from_column(cell, 0);
                let above = chunks.0.get_mut(&above).expect("a layer");
                above.set_environment(bottom, id(field.crop));
            }
        }
    }

    /// Let one hour pass over every field, and return its worst tick with the sum of all.
    fn farm_hour(server: &mut App) -> (Duration, Duration) {
        let start = Instant::now();
        Self::pass_hour(server);
        let mut worst = start.elapsed();
        let mut sum = worst;
        while !Self::is_settled(server) {
            // The jobs of a real server have a whole tick as well.
            std::thread::sleep(Duration::from_millis(1));
            let start = Instant::now();
            Self::pass(server, ServerPlugin::TICK);
            let tick = start.elapsed();
            worst = worst.max(tick);
            sum += tick;
        }
        (worst, sum)
    }

    /// Tell whether every field has seen the last hour.
    fn is_settled(server: &App) -> bool {
        let time = server.world().resource::<WorldClock>().time();
        let chunks = server.world().resource::<ChunkMap>().0.values();
        chunks
            .flat_map(|chunk| chunk.farms.values())
            .all(|farm| i64::from(farm.settled) == time.whole_hours())
    }
}

/// The farmland of one column.
#[derive(TypedBuilder)]
struct Field {
    name: &'static str,
    cells: usize,
    crop: &'static str,
    water: &'static str,
}

impl Field {
    const COLUMNS: usize = 32;
    const LAYER: i32 = 2;

    /// List every case, from what a tick costs without any farmland on.
    fn all() -> [Self; 4] {
        let growing = |name, cells| {
            Self::builder()
                .name(name)
                .cells(cells)
                .crop("base:crop-carrot-3")
                .water("base:water-fresh")
                .build()
        };
        [
            growing("no_cells", 0),
            growing("256_cells", 256),
            growing("1024_cells", 1024),
            // Salt water kills everything in the same hour.
            Self::builder()
                .name("1024_ripe_cells_change")
                .cells(1024)
                .crop("base:crop-carrot-6")
                .water("base:water-salt")
                .build(),
        ]
    }
}

impl Drop for Bench {
    /// Remove only the private world created for this benchmark.
    fn drop(&mut self) {
        fs::remove_dir_all(&self.config.world_dir).expect("clean world");
    }
}

/// Compare saved with generated columns and measure hourly work beside many fires.
fn main() {
    let content =
        Content::load(BlockRegistry::BUNDLED_CONTENT.as_ref()).expect("pack");
    let mut criterion = Criterion::default().configure_from_args();
    for (name, saved) in [("load_generated", false), ("load_saved", true)] {
        let bench = Bench::new(name, Bench::VIEW);
        // The first session also writes world.json for all later ones.
        drop(bench.join());
        if saved {
            bench.save_view(&content);
        }
        criterion.bench_function(name, |b| {
            b.iter_batched(
                || bench.join(),
                |mut session| {
                    bench.load(&mut session.0);
                    session
                },
                // Only one session can hold the world lock at a time.
                BatchSize::PerIteration,
            );
        });
    }
    let bench = Bench::new("hourly", Bench::VIEW);
    let (mut server, _client) = bench.join();
    bench.load(&mut server);
    let raw = content.items.id("base:bolete").expect("raw food");
    let rack = Rack {
        stack: ItemStack::fresh(raw, 4, &content).expect("fresh food"),
        cooked_hours: 0.,
    };
    // Unindexed states add only the weight that a snapshot might copy.
    for chunk in server.world_mut().resource_mut::<ChunkMap>().0.values_mut() {
        chunk.fires.extend((0..CELL_COUNT).step_by(32).map(|cell| {
            let fire = FireState::Pit {
                ash: 0.,
                fuel_hours: 1.,
                top: Some(PitTop::Rack(rack)),
            };
            (LocalIndex(cell as u16), fire)
        }));
    }
    criterion.bench_function("hourly_with_fires", |b| {
        b.iter(|| Bench::pass_hour(&mut server));
    });
    drop((server, bench));
    let bench = Bench::new("farms", Bench::FARM_VIEW);
    let (mut server, _client) = bench.join();
    bench.load(&mut server);
    for all in [false, true] {
        for field in &Field::all() {
            let name = if all { "all_ticks" } else { "worst_tick" };
            let name = format!("farm_hour/{}/{name}", field.name);
            let mut group = criterion.benchmark_group("fields");
            group
                .sample_size(10)
                .measurement_time(Duration::from_secs(3));
            group.bench_function(name, |b| {
                b.iter_custom(|rounds| {
                    (0..rounds)
                        .map(|_| {
                            Bench::sow(&mut server, &content, field);
                            let (worst, sum) = Bench::farm_hour(&mut server);
                            if all { sum } else { worst }
                        })
                        .sum()
                });
            });
        }
    }
    criterion.final_summary();
}
