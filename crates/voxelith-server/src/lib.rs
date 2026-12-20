//! Authoritative headless world driven by the caller's app loop.
mod clock;
mod config;
// Hold progress is authoritative and never sent to other clients.
mod eating;
mod edits;
// Seasonal simulation shares the authoritative fixed tick.
mod environment;
// Harvesting shares the seasonal IDs and terrain edit path.
mod harvest;
mod inventory;
// Simulate public drops separately from private player storage.
mod items;
mod mining;
mod movement;
mod save;
mod session;
mod streaming;
mod thread;
// Survival runs only on authoritative poses.
mod vitals;
mod world;

use std::time::Duration;

use bevy::{prelude::*, time::common_conditions::on_timer};

pub use clock::WorldClock;
pub use config::{ServerConfig, ServerError};
// Hold state and death policy belong to the server simulation.
pub(crate) use eating::Eating;
use edits::Edits;
// Transport tests inject and observe full spawn messages, seed inventory and
// mode, and advance age or velocity without exposing the simulation systems.
pub use inventory::{DropSpawn, PlayerInventory};
pub use items::ItemBody;
use mining::Mining;
use movement::Movement;
pub(crate) use save::DeathPenalty;
pub use save::{PlayerSave, WorldSave};
use session::Session;
pub(crate) use streaming::Interest;
pub use thread::ServerHandle;
pub use vitals::PlayerVitals;
pub use world::ChunkMap;
pub(crate) use world::ColumnLoader;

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
            // Worker state is independent of immutable world identity.
            .init_resource::<ColumnLoader>()
            .init_resource::<save::SaveQueue>()
            .add_message::<DropSpawn>()
            .add_observer(Session::disconnect)
            .add_systems(
                FixedUpdate,
                (
                    Session::hello,
                    // Settle live stacks after admission but before loading drops or moving them on death.
                    (WorldClock::advance, items::Spoilage::hourly).chain(),
                    // Apply lethal hits before any inventory or terrain request.
                    // Check fullness before this tick's passive hunger drain.
                    (Movement::receive, Eating::receive, PlayerVitals::tick).chain(),
                    // Free finished slots before prefetch so every tick can refill them.
                    ColumnLoader::poll,
                    // Only horizontal subscription changes can orphan layers.
                    Interest::plan.pipe(ChunkMap::unload),
                    // Match the client's batch-before-edit order for same-tick writes.
                    environment::Environment::hourly,
                    // Apply selection before validating eating and placement.
                    (PlayerInventory::receive, Eating::tick).chain(),
                    Edits::receive,
                    // Revalidate mining against any bush just picked by another player.
                    harvest::BlueberryBush::receive,
                    Mining::receive,
                    Mining::tick,
                    // Flush spawns, expired items and merged donors before pickup.
                    (ItemBody::spawn, items::ItemSimulation::simulate, ItemBody::pickup).chain(),
                    // Consume stale actions while still dead, then snap and publish once.
                    (PlayerVitals::respawn, PlayerVitals::publish).chain(),
                    Interest::send,
                    // Dispatch both evictions and autosaves outside the fixed tick.
                    save::SaveQueue::autosave.run_if(on_timer(Self::AUTOSAVE)),
                    save::SaveQueue::update,
                    // Reconcile once after all mutations, including same-tick pickups.
                    PlayerInventory::flush,
                )
                    .chain(),
            );
    }
}
