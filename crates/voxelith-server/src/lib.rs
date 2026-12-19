//! Authoritative headless world driven by the caller's app loop.
mod clock;
mod config;
mod edits;
mod movement;
mod save;
mod session;
mod streaming;
mod thread;
mod world;

use std::time::Duration;

use bevy::{prelude::*, time::common_conditions::on_timer};

pub use clock::WorldClock;
pub use config::{ServerConfig, ServerError};
use edits::Edits;
use movement::Movement;
pub use save::WorldSave;
use session::Session;
pub use streaming::Interest;
pub use thread::ServerHandle;
pub use world::{ChunkMap, ColumnLoader};

/// Install the game simulation after the transport and protocol plugins.
pub struct ServerPlugin;

impl ServerPlugin {
    /// Keep the worker and manual clients aligned with the simulation clock.
    pub const TICK: Duration = Duration::from_millis(50);
    /// Share the save boundary with callers driving a fixed clock.
    pub const AUTOSAVE: Duration = Duration::from_secs(60);
}

impl Plugin for ServerPlugin {
    /// Run game messages between Replicon's packet receive and send phases.
    fn build(&self, app: &mut App) {
        app.insert_resource(Time::<Fixed>::from_duration(Self::TICK))
            .init_resource::<ChunkMap>()
            .init_resource::<save::SaveQueue>()
            .add_observer(Session::disconnect)
            .add_systems(
                FixedUpdate,
                (
                    Session::hello,
                    // Count accepted sessions before advancing or saving this tick.
                    WorldClock::advance,
                    Movement::receive,
                    // Free finished slots before prefetch so every tick can refill them.
                    ColumnLoader::poll,
                    // Only horizontal subscription changes can orphan layers.
                    Interest::plan.pipe(ChunkMap::unload),
                    Edits::receive,
                    Interest::send,
                    // Dispatch both evictions and autosaves outside the fixed tick.
                    save::SaveQueue::autosave.run_if(on_timer(Self::AUTOSAVE)),
                    save::SaveQueue::update,
                )
                    .chain(),
            );
    }
}
