use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

use bevy::{
    math::{DVec3, Vec3Swizzles},
    prelude::*,
    state::app::StatesPlugin,
    time::TimeUpdateStrategy,
};
use bevy_replicon::prelude::*;
use criterion::{BatchSize, Criterion, SamplingMode};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, CELL_COUNT, CHUNK_LAYERS, CHUNK_SIZE,
    ChestSlots, Chunk, ChunkPos, Coals, ColumnPos, Content, Farm, FarmWater,
    Fauna, Fertility, FireState, GameMode, Herd, Individual, ItemStack,
    LocalIndex, PitTop, Rack,
};
use voxelith_protocol::{
    Hello, LocalClient, LocalClientPlugin, LocalTransport, PROTOCOL_VERSION,
    PlayerPose, ProtocolPlugin,
};
use voxelith_server::{
    ChunkMap, OpenWorld, PlayerInventory, PlayerVitals, ServerConfig,
    ServerPlugin, WorldClock, WorldRules,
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

    /// Name the file of a layer.
    fn path(&self, pos: ChunkPos) -> PathBuf {
        let [x, y, z] = pos.0.to_array();
        let dir = self.config.world_dir.join("chunks");
        dir.join(format!("{x}_{y}_{z}.bin"))
    }

    /// Encode every layer after a last change, as if the player had edited all of them.
    fn view_files(
        &self,
        content: &Content,
        change: impl FnOnce(&mut App),
    ) -> Vec<(PathBuf, Vec<u8>)> {
        let (mut server, _client) = self.join();
        self.load(&mut server);
        change(&mut server);
        let chunks = &server.world().resource::<ChunkMap>().0;
        chunks
            .iter()
            .map(|(&pos, chunk)| {
                (self.path(pos), chunk.to_saved_bytes(content))
            })
            .collect()
    }

    /// Let the next session start at another hour, and return the present one.
    fn set_hour(&self, hour: impl FnOnce(f64) -> f64) -> f64 {
        let path = self.config.world_dir.join("world.json");
        let bytes = fs::read(&path).expect("metadata");
        let mut meta: serde_json::Value =
            serde_json::from_slice(&bytes).expect("world JSON");
        let hours = meta.get_mut("total_hours").expect("a clock");
        let now = hour(hours.as_f64().expect("an hour"));
        *hours = now.into();
        fs::write(path, meta.to_string()).expect("metadata");
        now
    }

    /// Fill a layer of the sky with 300 vessels of food, which is a rich village.
    fn store(server: &mut App, content: &Content) {
        let block = content.blocks.id("base:storage-vessel").expect("vessel");
        let food = ["salted-meat", "salted-fish", "grain", "soybean"];
        let food = food.map(|code| {
            let item = content.items.id(&format!("base:{code}"));
            ItemStack::fresh(item.expect("food"), 4, content)
        });
        let slots = ChestSlots(std::array::from_fn(|slot| {
            food.get(slot % food.len()).copied().flatten()
        }));
        let mut chunks = server.world_mut().resource_mut::<ChunkMap>();
        let top = chunks.0.iter_mut().find(|(pos, _)| pos.0.y == 7);
        let (_, sky) = top.expect("a layer without land");
        for index in (0..300).map(|i| LocalIndex(i * 109)) {
            sky.set_edited(index, block);
            sky.chests.insert(index, slots);
        }
    }

    /// Lay out a flat meadow around the spawn, with one herd of each species.
    fn meadow(&self, content: &Content, hour: f64, heads: usize) {
        let world = OpenWorld::load(&self.config, &content.blocks);
        let (save, ..) = world.and_then(OpenWorld::commit).expect("a world");
        let spawn = save.spawn();
        drop(save);
        let home = BlockPos::from(spawn);
        let center = home.chunk().0;
        let id = |code| content.blocks.id(code).expect("shipped block");
        let soil = id("base:soil-medium");
        let mut rng = fastrand::Rng::with_seed(7);
        let herds: Vec<_> = [
            ("base:deer", 0..heads * 3 / 4),
            ("base:wolf", heads * 3 / 4..heads),
        ]
        .into_iter()
        .map(|(species, heads)| {
            let species = content.animals.id(species).expect("species");
            let def = content.animals.def(species).expect("animal");
            let count = heads.len();
            let animals = heads.map(|n| {
                let (x, z) = (n as f64 % 32. - 16., (n / 32) as f64 - 4.);
                let at = spawn + DVec3::new(x * 1.5, 0., z * 3. + 1.5);
                Individual::wild(def, at, hour, 1., &mut rng)
            });
            Herd::builder()
                .species(species)
                .home(home)
                .room(count as u8)
                .stock(count as f64)
                .hour(hour)
                .animals(animals.collect())
                .build()
        })
        .collect();
        let dir = self.config.world_dir.join("wildlife");
        fs::create_dir_all(&dir).expect("animals");
        // No other animal comes near.
        for (x, z) in (-7..=7).flat_map(|x| (-7..=7).map(move |z| (x, z))) {
            let column = center.xz() + IVec2::new(x, z);
            let fauna = Fauna {
                herds: if x == 0 && z == 0 {
                    herds.clone()
                } else {
                    Vec::new()
                },
                ..Fauna::default()
            };
            let path = dir.join(format!("{}_{}.bin", column.x, column.y));
            fs::write(path, fauna.to_saved_bytes(content)).expect("animals");
            if x.abs().max(z.abs()) > Self::VIEW as i32 {
                continue;
            }
            for layer in ChunkPos::column_layers(ColumnPos(column)) {
                let block = if layer.0.y < center.y {
                    soil
                } else {
                    BlockId::AIR
                };
                let mut chunk = Chunk::uniform(block);
                chunk.saved_time = hour;
                if layer.0.y == center.y {
                    for index in (0..CELL_COUNT).map(|i| LocalIndex(i as u16)) {
                        if layer.block(index).0.y < home.0.y {
                            chunk.set_edited(index, soil);
                        }
                    }
                }
                fs::write(self.path(layer), chunk.to_saved_bytes(content))
                    .expect("layer file");
            }
        }
    }

    /// Run these ticks with a player who never dies, never stands still and gets chased.
    fn chase(server: &mut App, ticks: i32) -> Duration {
        let world = server.world_mut();
        let mut players = world.query::<(
            &mut PlayerPose,
            &mut PlayerInventory,
            &mut PlayerVitals,
        )>();
        let (pose, ..) = players.single(world).expect("a player");
        let spawn = pose.position;
        let mut sum = Duration::ZERO;
        for step in 0..ticks {
            let world = server.world_mut();
            let (mut pose, mut inventory, mut vitals) =
                players.single_mut(world).expect("a player");
            inventory.mode = GameMode::Survival;
            vitals.vitals.health = 20.;
            let side = f64::from((step % 80 - 40).abs()) * 0.3;
            pose.position = spawn + DVec3::X * side;
            let start = Instant::now();
            server.update();
            sum += start.elapsed();
        }
        sum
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
            for (path, bytes) in bench.view_files(&content, |_| {}) {
                fs::write(path, bytes).expect("layer file");
            }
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
    // The same fields and vessels after an hour, and after a year without any visitor.
    let bench = Bench::new("absence", Bench::VIEW);
    let [_, field, ..] = &Field::all();
    let files = bench.view_files(&content, |server| {
        Bench::sow(server, &content, field);
        Bench::store(server, &content);
    });
    let left = bench.set_hour(|hour| hour);
    let year = WorldRules::for_directory(&bench.config.world_dir, 0)
        .calendar
        .hours_per_year();
    for (name, hours) in [("an_hour", 1.), ("a_year", year)] {
        criterion.bench_function(&format!("load_after/{name}"), |b| {
            b.iter_batched(
                || {
                    // A session can already have saved what it has caught up with.
                    for (path, bytes) in &files {
                        fs::write(path, bytes).expect("layer file");
                    }
                    bench.set_hour(|_| left + hours);
                    bench.join()
                },
                |mut session| {
                    bench.load(&mut session.0);
                    session
                },
                BatchSize::PerIteration,
            );
        });
    }
    drop(bench);
    let bench = Bench::new("animals", Bench::VIEW);
    drop(bench.join());
    let start = bench.set_hour(|hour| hour);
    for (name, hours) in [("day", 60.), ("night", 70.)] {
        for heads in [0, 48, 256] {
            const TICKS: i32 = 200;
            let name = format!("{TICKS}_ticks/{name}/{heads}");
            let mut group = criterion.benchmark_group("animals");
            group
                .sampling_mode(SamplingMode::Flat)
                .sample_size(10)
                .warm_up_time(Duration::from_secs(1))
                .measurement_time(Duration::from_secs(3));
            group.bench_function(name, |b| {
                b.iter_custom(|rounds| {
                    (0..rounds)
                        .map(|_| {
                            // Every hunt starts with the same animals in the same place.
                            let hour = bench.set_hour(|_| start + hours);
                            bench.meadow(&content, hour, heads);
                            let (mut server, _client) = bench.join();
                            bench.load(&mut server);
                            Bench::chase(&mut server, TICKS)
                        })
                        .sum()
                });
            });
        }
    }
    drop(bench);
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
            let fire = FireState::Pit(Coals {
                ash: 0.,
                fuel_hours: 1.,
                top: Some(PitTop::Rack(rack)),
            });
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
