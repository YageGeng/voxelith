//! Authoritative headless world driven by the caller's app loop.
// Blanks share the terrain writes and the hand checks of other edits.
mod blanks;
mod clock;
// Stabs share the damage of thrown weapons.
mod combat;
mod config;
// First times count for the goals of a player and for the playlog.
mod deeds;
mod edits;
// Seasonal simulation shares the authoritative fixed tick.
mod environment;
// An axe takes a natural tree as a whole.
mod felling;
mod fields;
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
// Raw pottery on its way through the fire.
mod kilns;
// Merge saved, pinned and generated terrain off the main thread.
mod loader;
// Whatever is left to chance starts from the seed of the world.
mod luck;
mod mining;
mod movement;
// Notes on play for balancing, which the simulation never reads.
mod playlog;
mod processing;
// Whoever acts tells about it in the same way.
mod reports;
mod rooms;
mod rules;
// Expose the catalog and save types only through the crate root.
mod save;
mod session;
mod signs;
mod sleep;
// Food ages alike in every place that can hold it.
mod spoilage;
// Waking hours and skipped nights pass in the same steps.
mod step;
mod streaming;
// Player edits, loading and seasonal updates share attachment handling.
mod terrain;
mod thread;
// Survival runs only on authoritative poses.
mod vitals;
mod weather;
// Herds, their animals, and everything that players do to them.
mod wildlife;
mod world;

use std::time::Duration;

use bevy::{prelude::*, time::common_conditions::on_timer};
use bevy_replicon::server::visibility::AppVisibilityExt;

pub use clock::WorldClock;
pub use config::{ServerConfig, ServerError};
// Hold state and death policy belong to the server simulation.
use edits::Edits;
use held_use::HeldUse;
use loader::ColumnLoader;
// Transport tests inject and observe full spawn messages, seed inventory and
// mode, and advance age or velocity without exposing the simulation systems.
pub use inventory::{DropSpawn, PlayerInventory};
pub use items::ItemBody;
use mining::Mining;
use movement::Movement;
use playlog::Playlog;
pub use rules::{DeathPenalty, WorldRules};
pub use save::{
    Catalog, OpenWorld, PlayerSave, WorldEntry, WorldSave, WorldSummary,
};
use session::Session;
use step::{Step, StepPlugin};
pub(crate) use streaming::Interest;
pub use thread::ServerHandle;
pub use vitals::PlayerVitals;
pub use wildlife::Carried;
use wildlife::{
    Arms, Beasts, Fishery, Herds, HiveChanged, Hives, Locale, Minds, Shoals,
    Stirred, Swarm, Traps, Wildlife,
};
pub use world::ChunkMap;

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
            .init_resource::<rooms::ServerRooms>()
            .init_resource::<terrain::LostContainers>()
            .init_resource::<terrain::OpenedTraps>()
            // Worker state is independent of immutable world identity.
            .init_resource::<ColumnLoader>()
            .init_resource::<save::SaveQueue>()
            .init_resource::<Wildlife>()
            // Each client hears only of the animals around its player.
            .add_visibility_filter::<Locale>()
            .add_message::<DropSpawn>()
            .add_message::<playlog::Note>()
            .add_message::<deeds::Did>()
            .add_message::<terrain::CellFilled>()
            .add_message::<Stirred>()
            .add_message::<HiveChanged>()
            .add_plugins(StepPlugin)
            .add_observer(Session::disconnect)
            .add_observer(Playlog::leave)
            // Process controls before evaluating the gate, including on the resume tick.
            .add_systems(
                FixedUpdate,
                (Session::hello, Interest::resize, WorldClock::control).chain(),
            )
            .configure_sets(
                FixedUpdate,
                Gameplay
                    .after(WorldClock::control)
                    .run_if(WorldClock::running),
            )
            .add_systems(
                FixedUpdate,
                (
                    (
                        // Advance resident fires before new layers catch up to this tick.
                        Step::World.run(),
                        // Apply lethal hits before any inventory or terrain request.
                        Movement::receive,
                        HeldUse::receive,
                        Step::Bodies.run(),
                    )
                        .chain()
                        .in_set(Gameplay),
                    // Streaming remains live while paused. Publication uses the frozen clock.
                    ColumnLoader::poll,
                    Interest::plan.pipe(ChunkMap::unload),
                    (
                        // Clients replay changes in this order, so edits follow the season.
                        environment::Environment::hourly,
                        PlayerInventory::close_lost,
                        PlayerInventory::receive,
                        (
                            HeldUse::eat,
                            HeldUse::ignite,
                            HeldUse::throw,
                            HeldUse::process,
                            HeldUse::shoot,
                            HeldUse::handle,
                            // The hands are settled, and so is the bait in them.
                            Fishery::fish,
                        )
                            .chain(),
                        Edits::receive,
                        interact::Interactions::receive,
                        // Animals see the players where this tick has taken them.
                        (
                            // Another trap can stand there by now, which is for others.
                            Traps::release,
                            Arms::receive,
                            Beasts::receive,
                            Herds::watch,
                            Herds::follow,
                            Hives::tend,
                            Minds::live,
                            Shoals::swim,
                            // What they ate must be gone before anybody digs up the trough.
                            Traps::settle,
                        )
                            .chain(),
                        combat::Combat::receive,
                        // The dead leave their things before a screen can close.
                        PlayerVitals::settle,
                        // The clicks have decided who lies in bed.
                        sleep::Asleep::disturb,
                        Edits::craft,
                        Edits::write_sign,
                        Mining::receive,
                        Mining::tick,
                        Traps::settle,
                        Swarm::attack,
                        Wildlife::notice_hives,
                        // Overflow has to become saved drops in this tick, before any shutdown.
                        PlayerInventory::close_lost,
                    )
                        .chain()
                        .in_set(Gameplay),
                    // Loading while paused can also detach blocks, and the messages expire.
                    Step::Drops.run(),
                    (
                        Step::Items.run(),
                        // The whole tick has run, so nobody who has just got up sleeps on.
                        Step::skip_night,
                        // A thrown weapon kills after the drops of the tick. What its
                        // victim had must be in the world before anything is saved.
                        Step::Drops.run(),
                        WorldClock::publish,
                        PlayerVitals::note,
                        // After the last damage, and before a new life leads elsewhere.
                        Arms::struggle,
                        // Consume stale actions while still dead, then snap and publish once.
                        PlayerVitals::respawn,
                        PlayerVitals::publish,
                        // Every change of the tick is in, and none has been sent.
                        (
                            deeds::Record::follow,
                            Playlog::join,
                            Playlog::turn_day,
                            Playlog::listen,
                            Playlog::watch,
                            deeds::Record::publish,
                        )
                            .chain(),
                        PlayerInventory::flush,
                    )
                        .chain()
                        .in_set(Gameplay),
                    // Newly streamed pits need replicas even when their fuel is frozen.
                    fire::Fires::publish,
                    Interest::send,
                    // Tick the timer only during gameplay and coalesce coincident saves.
                    (save::SaveQueue::autosave, Playlog::save).chain().run_if(
                        WorldClock::running.and_then(
                            on_timer(Self::AUTOSAVE)
                                .or_else(WorldClock::suspending)
                                .or_else(save::SaveQueue::requested),
                        ),
                    ),
                    // Finish outstanding writes even while paused.
                    save::SaveQueue::update,
                    WorldClock::suspend.run_if(WorldClock::suspending),
                )
                    .chain(),
            );
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf};

    use bevy::prelude::*;
    use voxelith_core::{BlockRegistry, Chunk, ChunkPos};
    use voxelith_protocol::LocalTransport;

    use crate::{ServerConfig, WorldRules, world::Registry};

    /// Own a server without players and its private world directory.
    pub(crate) struct Harness {
        pub app: App,
        pub dir: PathBuf,
    }

    impl Harness {
        /// Build the real server but leave every system to the test.
        pub(crate) fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("voxelith-{name}-{}", std::process::id()));
            fs::create_dir(&dir).expect("private test world");
            let (server, _client) = LocalTransport::pair();
            let app = ServerConfig::builder()
                .creation(Some(WorldRules::for_directory(&dir, 0)))
                .world_dir(dir.clone())
                .content_root(BlockRegistry::BUNDLED_CONTENT.into())
                .build()
                .build_app(server)
                .expect("headless server");
            Self { app, dir }
        }

        /// Leave a layer on disk as an earlier session would.
        pub(crate) fn write_chunk(&self, pos: ChunkPos, chunk: &Chunk) {
            let [x, y, z] = pos.0.to_array();
            let content = &self.app.world().resource::<Registry>().0;
            fs::write(
                self.dir.join(format!("chunks/{x}_{y}_{z}.bin")),
                chunk.to_saved_bytes(content),
            )
            .expect("saved layer");
        }
    }

    impl Drop for Harness {
        /// Remove only the directory created by this test.
        fn drop(&mut self) {
            fs::remove_dir_all(&self.dir).expect("clean test world");
        }
    }
}
