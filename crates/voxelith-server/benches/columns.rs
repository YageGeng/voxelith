use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

use bevy::{prelude::*, state::app::StatesPlugin, time::TimeUpdateStrategy};
use bevy_replicon::prelude::*;
use criterion::{BatchSize, Criterion};
use voxelith_core::{
    BlockRegistry, CELL_COUNT, CHUNK_LAYERS, Content, FireState, ItemStack,
    LocalIndex, Rack,
};
use voxelith_protocol::{
    Hello, LocalClient, LocalClientPlugin, LocalTransport, PROTOCOL_VERSION,
    ProtocolPlugin,
};
use voxelith_server::{ChunkMap, ServerConfig, ServerPlugin, WorldRules};

/// Own one private world directory across all sessions of a benchmark.
struct Bench {
    config: ServerConfig,
}

impl Bench {
    const VIEW: u32 = 2;
    const CHUNKS: usize =
        (2 * Self::VIEW as usize + 1).pow(2) * CHUNK_LAYERS as usize;

    /// Create the world once, so every session starts from the same files.
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir()
            .join(format!("voxelith-bench-{name}-{}", std::process::id()));
        fs::create_dir(&dir).expect("private world directory");
        let config = ServerConfig::builder()
            .creation(Some(WorldRules::for_directory(&dir, 0)))
            .world_dir(dir)
            .content_root(PathBuf::from(BlockRegistry::BUNDLED_CONTENT))
            .view_radius(Self::VIEW)
            .build();
        Self { config }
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
            view_radius: Self::VIEW,
        });
        client.update();
        (server, client)
    }

    /// Tick until the whole view is resident, yielding to the column workers.
    fn load(server: &mut App) {
        let start = Instant::now();
        while server.world().resource::<ChunkMap>().0.len() < Self::CHUNKS {
            assert!(start.elapsed() < Duration::from_secs(60), "view loads");
            server.update();
            std::thread::yield_now();
        }
    }

    /// Give every layer a file, as if the player had edited all of them.
    fn save_view(&self, content: &Content) {
        let (mut server, _client) = self.join();
        Self::load(&mut server);
        let dir = self.config.world_dir.join("chunks");
        for (pos, chunk) in &server.world().resource::<ChunkMap>().0 {
            let [x, y, z] = pos.0.to_array();
            let path = dir.join(format!("{x}_{y}_{z}.bin"));
            fs::write(path, chunk.to_saved_bytes(content)).expect("layer file");
        }
    }

    /// Shorten the day in the saved calendar so every tick starts a new hour.
    fn hour_per_tick(&self) {
        let path = self.config.world_dir.join("world.json");
        let mut metadata: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).expect("metadata"))
                .expect("world JSON");
        *metadata
            .pointer_mut("/rules/calendar/minutes_per_day")
            .expect("saved calendar") =
            (ServerPlugin::TICK.as_secs_f64() * 24. / 60.).into();
        fs::write(path, metadata.to_string()).expect("fast calendar");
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
        let bench = Bench::new(name);
        // The first session also writes world.json for all later ones.
        drop(bench.join());
        if saved {
            bench.save_view(&content);
        }
        criterion.bench_function(name, |b| {
            b.iter_batched(
                || bench.join(),
                |mut session| {
                    Bench::load(&mut session.0);
                    session
                },
                // Only one session can hold the world lock at a time.
                BatchSize::PerIteration,
            );
        });
    }
    let bench = Bench::new("hourly");
    drop(bench.join());
    bench.hour_per_tick();
    let (mut server, _client) = bench.join();
    Bench::load(&mut server);
    let raw = content.items.id("base:bolete").expect("raw food");
    let rack = Rack {
        stack: ItemStack::fresh(raw, 4, &content).expect("fresh food"),
        cooked_hours: 0.,
    };
    // Unindexed states add only the weight that a snapshot might copy.
    for chunk in server.world_mut().resource_mut::<ChunkMap>().0.values_mut() {
        chunk.fires.extend((0..CELL_COUNT).step_by(32).map(|cell| {
            let fire = FireState::Pit {
                fuel_hours: 1.,
                rack: Some(rack),
            };
            (LocalIndex(cell as u16), fire)
        }));
    }
    criterion.bench_function("hourly_with_fires", |b| {
        b.iter(|| server.update());
    });
    criterion.final_summary();
}
