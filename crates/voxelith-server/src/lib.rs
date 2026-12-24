//! Authoritative headless world driven by the caller's app loop.
mod clock;
mod config;
mod edits;
// Seasonal simulation shares the authoritative fixed tick.
mod environment;
// Fire simulation shares block transitions with edits and seasonal replay.
mod fire;
// Harvesting shares the seasonal IDs and terrain edit path.
mod harvest;
// Hold progress is authoritative and never sent to other clients.
mod held_use;
// Resolve instant block actions in arrival order against live inventory.
mod interact;
mod inventory;
// Simulate public drops separately from private player storage.
mod items;
// Blanks share the terrain writes and the hand checks of other edits.
mod knapping;
mod mining;
mod movement;
mod rules;
// Expose the catalog and save types only through the crate root.
mod save;
mod session;
mod streaming;
// Player edits, loading and seasonal updates share attachment handling.
mod terrain;
mod thread;
// Survival runs only on authoritative poses.
mod vitals;
mod world;

use std::time::Duration;

use bevy::{prelude::*, time::common_conditions::on_timer};

pub use clock::WorldClock;
pub use config::{ServerConfig, ServerError};
// Hold state and death policy belong to the server simulation.
use edits::Edits;
use held_use::HeldUse;
// Transport tests inject and observe full spawn messages, seed inventory and
// mode, and advance age or velocity without exposing the simulation systems.
pub use inventory::{DropSpawn, PlayerInventory};
pub use items::ItemBody;
use mining::Mining;
use movement::Movement;
pub use rules::{DeathPenalty, WorldRules};
pub use save::{Catalog, PlayerSave, WorldEntry, WorldSave, WorldSummary};
use session::Session;
pub(crate) use streaming::Interest;
pub use thread::ServerHandle;
pub use vitals::PlayerVitals;
pub use world::ChunkMap;
pub(crate) use world::ColumnLoader;

/// Freeze simulation and its periodic timer while networking and disk I/O continue.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Gameplay;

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
            // Process controls before evaluating the gate, including on the resume tick.
            .add_systems(
                FixedUpdate,
                (Session::hello, Interest::resize, WorldClock::control).chain(),
            )
            .configure_sets(
                FixedUpdate,
                Gameplay.after(WorldClock::control).run_if(WorldClock::running),
            )
            .add_systems(
                FixedUpdate,
                (
                    (
                        // Advance resident fires before new layers catch up to this tick.
                        WorldClock::advance,
                        fire::Fires::tick,
                        fire::Fires::rain,
                        items::Spoilage::hourly,
                        // Apply lethal hits before any inventory or terrain request.
                        Movement::receive,
                        HeldUse::receive,
                        PlayerVitals::tick,
                    ).chain().in_set(Gameplay),
                    // Streaming remains live while paused. Publication uses the frozen clock.
                    ColumnLoader::poll,
                    Interest::plan.pipe(ChunkMap::unload),
                    (
                        // Clients replay changes in this order, so edits follow the season.
                        environment::Environment::hourly,
                        PlayerInventory::receive,
                        HeldUse::eat,
                        HeldUse::ignite,
                        Edits::receive,
                        interact::Interactions::receive,
                        Edits::knap,
                        Mining::receive,
                        Mining::tick,
                        // Overflow has to become saved drops in this tick, before any shutdown.
                        PlayerInventory::close_lost,
                    ).chain().in_set(Gameplay),
                    // Loading while paused can also detach blocks, and the messages expire.
                    ItemBody::spawn,
                    (
                        // Flush spawns, expired items and merged donors before pickup.
                        items::ItemSimulation::simulate,
                        ItemBody::pickup,
                        // Consume stale actions while still dead, then snap and publish once.
                        PlayerVitals::respawn,
                        PlayerVitals::publish,
                        PlayerInventory::flush,
                    ).chain().in_set(Gameplay),
                    // Newly streamed pits need replicas even when their fuel is frozen.
                    fire::Fires::publish,
                    Interest::send,
                    // Tick the timer only during gameplay and coalesce coincident saves.
                    save::SaveQueue::autosave.run_if(WorldClock::running.and_then(
                        on_timer(Self::AUTOSAVE)
                            .or_else(WorldClock::suspending)
                            .or_else(save::SaveQueue::requested),
                    )),
                    // Finish outstanding writes even while paused.
                    save::SaveQueue::update,
                    WorldClock::suspend.run_if(WorldClock::suspending),
                ).chain(),
            );
    }
}
