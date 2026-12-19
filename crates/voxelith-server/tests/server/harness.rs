use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use bevy::{prelude::*, state::app::StatesPlugin, time::TimeUpdateStrategy};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::BlockRegistry;
use voxelith_protocol::*;
use voxelith_server::ServerConfig;

/// Retain the complete message history across Bevy's message cleanup.
#[derive(Resource)]
pub struct Inbox<T: Message>(pub Vec<T>);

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

/// Own the temporary directory across restarts and clean it after the apps.
pub struct TestWorld(pub ServerConfig);

impl TestWorld {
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
        std::fs::remove_dir_all(&self.0.world_dir).expect("clean test world");
    }
}

#[derive(TypedBuilder)]
pub struct Harness {
    pub server: App,
    pub clients: Vec<App>,
    pub registry: BlockRegistry,
    pub save: TestWorld,
}

impl Harness {
    const TICK: Duration = Duration::from_millis(50);
    pub const SPAWN: Vec3 = Vec3::new(0.5, 64.0, 0.5);

    /// Connect independent clients before finishing the server plugins.
    pub fn connected(count: usize) -> Self {
        Self::open(TestWorld::new(), count)
    }

    /// Use the same transport and inboxes for manual and threaded servers.
    pub fn client(end: LocalClientEnd) -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            StatesPlugin,
            RepliconPlugins,
            ProtocolPlugin,
            LocalClientPlugin(end),
        ));
        Inbox::<Welcome>::install(&mut app);
        Inbox::<Rejected>::install(&mut app);
        Inbox::<ChunkData>::install(&mut app);
        Inbox::<ChunkUnload>::install(&mut app);
        Inbox::<BlockChanged>::install(&mut app);
        Inbox::<Correction>::install(&mut app);
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Self::TICK));
        app.finish();
        app.cleanup();
        app
    }

    /// Build fresh apps against a new or previously saved directory.
    pub fn open(save: TestWorld, count: usize) -> Self {
        let config = save.0.clone();
        let registry =
            BlockRegistry::load(&config.content_root).expect("base pack");
        let (end, first) = LocalTransport::pair();
        let mut server = config.build_app(end).expect("headless server");
        let mut ends = vec![first];
        for _ in 1..count {
            let (end, client) = LocalTransport::pair();
            server.add_plugins(LocalServerPlugin(end));
            ends.push(client);
        }
        let clients: Vec<_> = ends.into_iter().map(Self::client).collect();
        server.insert_resource(TimeUpdateStrategy::ManualDuration(Self::TICK));
        server.finish();
        server.cleanup();
        let mut harness = Self::builder()
            .server(server)
            .clients(clients)
            .registry(registry)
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
        h.pump_until(
            |h| (0..count).all(|i| h.received::<ChunkData>(i).len() >= 108),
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
                view_radius: 1,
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
    pub fn move_to(&mut self, position: Vec3) {
        self.send(
            0,
            PlayerMove {
                position,
                yaw: 0.25,
                pitch: -0.5,
            },
        );
        self.pump(2);
    }

    /// Read all messages delivered to a particular client.
    pub fn received<T: Message>(&self, client: usize) -> &[T] {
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

    /// Allow bounded time for asynchronous generation without wall-clock sleeps.
    pub fn pump_until(&mut self, done: impl Fn(&Self) -> bool, max: usize) {
        for _ in 0..max {
            if done(self) {
                return;
            }
            self.pump(1);
        }
        assert!(done(self), "condition not reached after {max} ticks");
    }
}
