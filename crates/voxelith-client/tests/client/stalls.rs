//! Measure how long the game thread stands still while a world comes in.
//!
//! Run with `cargo test -p voxelith-client --test client stalls -- --ignored --nocapture
//! --test-threads 1`. The numbers mean something only next to others of the same machine.
use super::harness::Harness;
use bevy::prelude::*;
use clap::Parser;
use std::{
    thread,
    time::{Duration, Instant},
};
use typed_builder::TypedBuilder;
use voxelith_client::{
    AppState, BootPlugin, Cli, ClientChunks, ClientLight, ClientState, DataDir,
    GameplayPlugin, MenuPlugin, Motion, SessionRequest, SkyViewPlugin,
};
use voxelith_core::{BlockPos, BlockRegistry, ChunkPos};
use voxelith_server::WorldRules;

/// A headless client of the real integrated server that times its own frames.
#[derive(TypedBuilder)]
struct Stopwatch {
    app: App,
    radius: usize,
    #[builder(default)]
    longest: Duration,
    #[builder(default)]
    frames: usize,
}

impl Stopwatch {
    /// The pace of a common screen.
    const FRAME: Duration = Duration::from_micros(16_667);

    /// Boot the client in front of the menu and ask for a new world.
    fn request(root: &std::path::Path, radius: usize) -> Self {
        let cli = Cli::parse_from([
            "voxelith",
            "--data-dir",
            root.to_str().expect("UTF-8 data directory"),
            "--content",
            BlockRegistry::BUNDLED_CONTENT,
            "--view-radius",
            &radius.to_string(),
        ]);
        let mut app = Harness::stores();
        app.register_required_components::<Mesh3d, Visibility>()
            .insert_resource(DataDir::from(&cli))
            .add_plugins((
                SkyViewPlugin,
                BootPlugin(cli),
                GameplayPlugin,
                MenuPlugin,
            ));
        app.finish();
        app.cleanup();
        app.update();
        let dir = root.join("saves/test");
        let creation = Some(WorldRules::for_directory(&dir, 0));
        let world = app.world_mut();
        world.insert_resource(SessionRequest { dir, creation });
        world
            .resource_mut::<NextState<AppState>>()
            .set(AppState::Session);
        Self::builder().app(app).radius(radius).build()
    }

    /// Read how long this thread has waited for a processor. Other programs of a busy machine
    /// must not count as part of a frame.
    fn queued() -> Duration {
        let stat = std::fs::read_to_string("/proc/thread-self/schedstat");
        let stat = stat.unwrap_or_default();
        let nanos = stat.split(' ').nth(1).and_then(|it| it.parse().ok());
        Duration::from_nanos(nanos.unwrap_or_default())
    }

    /// Draw frames at their pace until something has happened, and tell how long it took.
    fn until(&mut self, done: impl Fn(&Self) -> bool) -> Duration {
        let start = Instant::now();
        (self.longest, self.frames) = default();
        while !done(self) {
            assert!(start.elapsed() < Duration::from_secs(60), "stalled");
            let (frame, queued) = (Instant::now(), Self::queued());
            self.app.update();
            let spent = frame.elapsed();
            let own = (spent + queued).saturating_sub(Self::queued());
            self.longest = self.longest.max(own);
            self.frames += 1;
            thread::sleep(Self::FRAME.saturating_sub(spent));
        }
        start.elapsed()
    }

    /// Tell whether the server has let the player in.
    fn is_playing(&self) -> bool {
        self.app
            .world()
            .get_resource::<State<ClientState>>()
            .is_some_and(|state| **state == ClientState::Playing)
    }

    /// Count the columns of the view that have arrived, and those with light.
    fn columns(&self) -> (usize, usize) {
        let world = self.app.world();
        let radius = self.radius as i32;
        let pose = world.resource::<Motion>().pose;
        let center = BlockPos::from(pose.position).column();
        let chunks = world.resource::<ClientChunks>();
        let light = world.resource::<ClientLight>();
        let (mut arrived, mut lit) = (0, 0);
        for x in -radius..=radius {
            for z in -radius..=radius {
                let column = center + IVec2::new(x, z);
                let mut layers = ChunkPos::column_layers(column);
                arrived += usize::from(
                    layers.all(|pos| chunks.snapshot(pos).is_some()),
                );
                lit += usize::from(light.levels().is_lit(column));
            }
        }
        (arrived, lit)
    }

    /// Tell whether the whole view has arrived and has light.
    fn is_loaded(&self) -> bool {
        let all = (2 * self.radius + 1).pow(2);
        self.is_playing() && self.columns() == (all, all)
    }
}

/// Time the frames on the way into a world.
#[test]
#[ignore = "measures the machine"]
fn entering_a_world() {
    for _ in 0..7 {
        let root = tempfile::tempdir().unwrap();
        let mut watch = Stopwatch::request(root.path(), 2);
        let total = watch.until(Stopwatch::is_playing);
        println!(
            "enter: longest frame {:?} of {}, playing after {total:?}",
            watch.longest, watch.frames
        );
    }
}

/// Let the server run ahead of a client that stands still, then time how it catches up.
#[test]
#[ignore = "measures the machine"]
fn catching_up_with_289_columns() {
    for _ in 0..3 {
        let root = tempfile::tempdir().unwrap();
        let mut watch = Stopwatch::request(root.path(), 8);
        watch.until(Stopwatch::is_playing);
        thread::sleep(Duration::from_secs(4));
        let total = watch.until(Stopwatch::is_loaded);
        println!(
            "backlog: longest frame {:?} of {}, loaded after {total:?}",
            watch.longest, watch.frames
        );
    }
}

/// Time the first load of a wide view.
#[test]
#[ignore = "measures the machine"]
fn loading_a_wide_view() {
    for _ in 0..3 {
        let root = tempfile::tempdir().unwrap();
        let mut watch = Stopwatch::request(root.path(), 12);
        let total = watch.until(Stopwatch::is_loaded);
        println!(
            "view 12: longest frame {:?} of {}, loaded after {total:?}",
            watch.longest, watch.frames
        );
    }
}
