//! Authoritative headless world driven by the caller's app loop.
// Blanks share the terrain writes and the hand checks of other edits.
// Liquids and what soaks in them.
mod barrels;
mod blanks;
// One client must not hold up the tick of all others.
mod budget;
// Edits decide which channels have water, and the fields beside them drink of it.
mod channels;
// Metal goes from the crucible into the mould in one step, or not at all.
mod casting;
// Burning firewood is judged once per game minute, for a whole kiln at a time.
mod charcoal;
mod clock;
// Stabs share the damage of thrown weapons.
mod combat;
mod config;
// First times count for the goals of a player and for the playlog.
mod deeds;
// Liquid finds its own way down.
mod dome;
mod ducts;
mod edits;
// Seasonal simulation shares the authoritative fixed tick.
mod environment;
// An axe takes a natural tree as a whole.
mod felling;
mod fields;
// Fire simulation shares block transitions with edits and seasonal replay.
mod bloomery;
mod fire;
// The coals take metal instead of food, and give it back hot.
mod forge;
// Things slide from container to container without any hands.
mod hoppers;
// Harvesting shares the seasonal IDs and terrain edit path.
mod harvest;
// Pits and ovens take fuel, food and pots, one click at a time.
mod hearths;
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
// Players see their map during a pause as well.
mod map;
mod mining;
mod movement;
// Notes on play for balancing, which the simulation never reads.
mod playlog;
// Windmills, shafts and machines go on through the night.
mod power;
mod processing;
mod prospecting;
mod quenching;
// Whoever acts tells about it in the same way.
mod reports;
mod retort;
mod rooms;
mod rules;
// Expose the catalog and save types only through the crate root.
mod save;
mod session;
mod signs;
mod sleep;
// Hammers and anvils share the terrain writes and the hand checks of other edits.
mod smithing;
// Food ages alike in every place that can hold it.
mod spoilage;
// Waking hours and skipped nights pass in the same steps.
mod step;
mod streaming;
// Player edits, loading and seasonal updates share attachment handling.
mod terrain;
mod thread;
// Goods, coins and the land around the houses of others.
mod trading;
// Clients only hear of what is near them.
mod views;
// Survival runs only on authoritative poses.
mod vitals;
mod weather;
// Herds, their animals, and everything that players do to them.
mod wildlife;
mod world;

use std::time::Duration;

use bevy::{
    ecs::{schedule::ScheduleConfigs, system::ScheduleSystem},
    prelude::*,
    time::common_conditions::on_timer,
};
use bevy_replicon::server::visibility::AppVisibilityExt;

use budget::Budget;
use channels::Channels;
pub use clock::WorldClock;
pub use config::{ServerConfig, ServerError};
use edits::Edits;
use held_use::HeldUse;
use loader::ColumnLoader;
// Transport tests inject and observe full spawn messages, seed inventory and
// mode, and advance age or velocity without exposing the simulation systems.
pub use inventory::{DropSpawn, PlayerInventory};
pub use items::ItemBody;
use map::{Cartographer, Marks};
use mining::Mining;
use movement::Movement;
use playlog::Playlog;
use prospecting::Prospector;
// The death policy belongs to the server simulation.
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
use wildlife::{Arms, Fishery, HiveChanged, Stirred, Swarm, Traps, Wildlife};
pub use world::ChunkMap;

/// The stages of one server tick. Every system of the server belongs to one of them, and
/// [`ServerPlugin`] is the only place that puts them in order.
///
/// What people and animals do by themselves while a night is skipped is in a
/// [`Step`] instead, which the stages run.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Phase {
    /// Players join, pause and move. The time goes on, and the bodies feel it.
    Input,
    /// The terrain comes and goes, and then players and animals change it.
    World,
    /// Items fall, the night passes, and the dead come back to life.
    Settle,
    /// The clients hear of all that, and so do the notes on play. Nothing here changes the
    /// world any more.
    Publish,
    /// The disk hears of it, and the clock stops for a pause.
    Persist,
}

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
            .init_resource::<Channels>()
            .init_resource::<power::Machinery>()
            .init_resource::<ducts::Ducts>()
            .init_resource::<hoppers::Hoppers>()
            // Worker state is independent of immutable world identity.
            .init_resource::<ColumnLoader>()
            .init_resource::<save::SaveQueue>()
            .init_resource::<Wildlife>()
            // Each client hears only of what is around its player.
            .add_visibility_filter::<views::Locale>()
            .add_visibility_filter::<views::Landmark>()
            .add_message::<DropSpawn>()
            .add_message::<playlog::Note>()
            .add_message::<deeds::Did>()
            .add_message::<terrain::CellFilled>()
            .add_message::<prospecting::Sampled>()
            .add_message::<Stirred>()
            .add_message::<HiveChanged>()
            .add_plugins(StepPlugin)
            .add_observer(Session::disconnect)
            .add_observer(Playlog::leave)
            .configure_sets(
                FixedUpdate,
                (
                    (
                        Phase::Input,
                        Phase::World,
                        Phase::Settle,
                        Phase::Publish,
                        Phase::Persist,
                    )
                        .chain(),
                    // The controls decide about the gate, also on the tick that resumes.
                    Gameplay
                        .after(WorldClock::control)
                        .run_if(WorldClock::running),
                ),
            )
            .add_systems(
                FixedUpdate,
                (
                    Self::input().in_set(Phase::Input),
                    Self::world().in_set(Phase::World),
                    Self::settle().in_set(Phase::Settle),
                    Self::publish().in_set(Phase::Publish),
                    Self::persist().in_set(Phase::Persist),
                ),
            );
    }
}

impl ServerPlugin {
    /// Take in who is there and where everybody goes.
    fn input() -> ScheduleConfigs<ScheduleSystem> {
        (
            (Session::hello, Interest::resize, WorldClock::control).chain(),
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
        )
            .chain()
    }

    /// Change the terrain and whatever stands on it.
    fn world() -> ScheduleConfigs<ScheduleSystem> {
        (
            // Streaming remains live while paused. Publication uses the frozen clock.
            ColumnLoader::poll,
            charcoal::Kilns::settle,
            Interest::plan.pipe(ChunkMap::unload),
            (Cartographer::survey, Cartographer::look_up, Marks::edit)
                .chain()
                .run_if(Cartographer::is_allowed),
            (
                // Clients replay changes in this order, so edits follow the season.
                environment::Environment::hourly,
                PlayerInventory::close_lost,
                (PlayerInventory::receive, trading::Market::trade).chain(),
                HeldUse::resolve(),
                // The hands are settled, and so is the bait in them.
                Fishery::fish,
                Edits::receive,
                interact::Interactions::receive,
                // Animals see the players where this tick has taken them.
                Wildlife::live(),
                combat::Combat::receive,
                // The dead leave their things before a screen can close.
                PlayerVitals::settle,
                // The clicks have decided who lies in bed.
                sleep::Asleep::disturb,
                Edits::craft,
                Edits::write_sign,
                Mining::receive,
                (Mining::tick, Prospector::read).chain(),
                Traps::settle,
                // Every edit of the tick is in, and so is what the loader has published.
                Channels::settle,
                Swarm::attack,
                Wildlife::notice_hives,
                // Overflow has to become saved drops in this tick, before any shutdown.
                PlayerInventory::close_lost,
            )
                .chain()
                .in_set(Gameplay),
        )
            .chain()
    }

    /// Let everything find its place, for as many steps as the night has.
    fn settle() -> ScheduleConfigs<ScheduleSystem> {
        (
            // Loading while paused can also detach blocks, and the messages expire.
            Step::Drops.run(),
            (
                Step::Items.run(),
                // The whole tick has run, so nobody who has just got up sleeps on.
                Step::skip_night,
                // A thrown weapon kills after the drops of the tick. What its victim had
                // must be in the world before anything is saved.
                Step::Drops.run(),
                PlayerVitals::note,
                // After the last damage, and before a new life leads elsewhere.
                Arms::struggle,
                // Consume stale actions while still dead, then snap and publish once.
                PlayerVitals::respawn,
            )
                .chain()
                .in_set(Gameplay),
        )
            .chain()
    }

    /// Tell the clients and the notes on play what has become of it all. Every change of the
    /// tick is in, and none has been sent.
    fn publish() -> ScheduleConfigs<ScheduleSystem> {
        (
            (
                WorldClock::publish,
                PlayerVitals::publish,
                Budget::settle,
                deeds::Record::tell(),
                PlayerInventory::flush,
            )
                .chain()
                .in_set(Gameplay),
            (trading::Market::warn, trading::Hints::tell),
            // Newly streamed pits need replicas even when their fuel is frozen, and whatever
            // has come with them can be seen as well.
            fire::Fires::publish,
            power::Machinery::publish,
            ducts::Ducts::publish,
            views::Locale::follow,
            Interest::send,
            (Cartographer::deliver, Marks::publish, Prospector::publish)
                .run_if(Cartographer::is_allowed),
        )
            .chain()
    }

    /// Hand everything to the disk.
    fn persist() -> ScheduleConfigs<ScheduleSystem> {
        (
            // Tick the timer only during gameplay and coalesce coincident saves.
            (
                charcoal::Kilns::settle,
                save::SaveQueue::autosave,
                Playlog::save,
            )
                .chain()
                .run_if(
                    WorldClock::running.and_then(
                        on_timer(Self::AUTOSAVE)
                            .or_else(WorldClock::suspending)
                            .or_else(save::SaveQueue::requested),
                    ),
                ),
            // Finish outstanding writes even while paused.
            save::SaveQueue::update,
            (HeldUse::rest, WorldClock::suspend)
                .chain()
                .run_if(WorldClock::suspending),
        )
            .chain()
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::PathBuf,
        sync::{Arc, LazyLock},
    };

    use bevy::prelude::*;
    use voxelith_core::{BlockRegistry, Chunk, ChunkPos, Content};
    use voxelith_protocol::LocalTransport;

    use crate::{ServerConfig, WorldRules, world::Registry};

    /// Own a server without players and its private world directory.
    pub(crate) struct Harness {
        pub app: App,
        pub dir: PathBuf,
    }

    impl Harness {
        /// Share the bundled pack, which no test changes. It is loaded only once.
        pub(crate) fn pack() -> Arc<Content> {
            static PACK: LazyLock<Arc<Content>> = LazyLock::new(|| {
                let root = BlockRegistry::BUNDLED_CONTENT.as_ref();
                Arc::new(Content::load(root).expect("bundled content"))
            });
            Arc::clone(&PACK)
        }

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
                .content(Self::pack())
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
