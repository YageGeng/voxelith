//! Windowed client and session plugins for a local Voxelith world.

// Species come with models of rigid parts and keyframes.
mod animals;
mod atlas;
// Keep the body separate from local motion and input.
mod avatar;
// Blanks change between two chunk meshes, one voxel at a time.
mod bees;
mod blanks;
mod boot;
mod chunks;
mod climate;
mod cord;
mod fires;
mod fishing;
// Pages about every item and the guides of the packs.
mod handbook;
// Each hint keeps its text, occasion and lesson in one table.
mod hints;
mod hud;
// Menus and gameplay labels share one language preference.
mod i18n;
// Named actions separate every system from the physical keys.
mod input;
mod interaction;
mod inventory;
mod items;
mod light;
// Keep the window menus separate from in-game HUD lifetimes.
mod menu;
mod player;
mod render;
// Tell rooms from drafty places on the mirrored terrain.
mod rooms;
mod session;
mod settings;
mod signs;
mod skin_box;
mod sky;
// Animals and weapons are heard from where they are.
mod sounds;
// A sleeper sees nothing but the dark until the server reports the morning.
mod sleep;
// Share slot rendering between the persistent HUD and the inventory screen.
mod ui;
// Keep perspective and camera collision out of movement prediction.
mod view;
mod vitals;
mod weather;
// Everything that the wind moves reads the same gusts.
mod wind;

use std::path::PathBuf;

use bevy::{
    ecs::schedule::SingleThreadedExecutor,
    log::{DEFAULT_FILTER, LogPlugin},
    prelude::*,
    render::{ExtractSchedule, Render, RenderApp},
};
use bevy_hanabi::HanabiPlugin;
use clap::Parser;
use voxelith_climate::StartSeason;
use voxelith_core::BlockRegistry;

/// All presentation reads the final chunk mirror, clock, sky and render origin.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ClientSet {
    Mirror,
    Climate,
    Input,
    Present,
}

/// Own frame ordering independently of the plugins that participate in each phase.
pub struct ClientSchedule;

impl Plugin for ClientSchedule {
    /// Use the same phase boundaries in the game and in headless sessions.
    fn build(&self, app: &mut App) {
        app.configure_sets(
            Update,
            (
                ClientSet::Mirror,
                ClientSet::Climate,
                // Suspend gameplay input during a pause or while waiting for a respawn.
                ClientSet::Input
                    .run_if(vitals::LocalVitals::alive)
                    .run_if(not(Paused::is_paused)),
                ClientSet::Present,
            )
                .chain()
                // Every phase works on the resources of a running session.
                .run_if(in_state(ClientState::Playing)),
        );
    }
}

/// Clap parses launch preferences once for all worlds opened in this app.
#[derive(Parser, Clone, Resource)]
#[command(version, about = "Explore a local Voxelith world")]
pub struct Cli {
    /// Save directory to create or reopen.
    #[arg(long)]
    world: Option<PathBuf>,
    /// Root directory for saves and settings.
    #[arg(long)]
    data_dir: Option<PathBuf>,
    /// Seed used only for a new world.
    #[arg(long, default_value_t = 0, allow_negative_numbers = true)]
    seed: i64,
    /// Season used only for a new world, late-summer or spring.
    #[arg(long, default_value = "late-summer")]
    season: StartSeason,
    /// Player name used for the saved pose.
    #[arg(long, default_value = "Player")]
    name: String,
    /// Requested horizontal view distance in chunk columns.
    #[arg(long)]
    view_radius: Option<u32>,
    /// Directory containing the installed content packs.
    #[arg(long, default_value = BlockRegistry::BUNDLED_CONTENT)]
    content: PathBuf,
}

// Keep the module tree private so consumers depend only on session boundaries.
pub use boot::{BootPlugin, ClientAssets, ClientSession};
pub use chunks::ClientChunks;
pub use climate::{ClientClock, LocalWeather};
pub use inventory::{ClientContent, ClientInventory};
pub use light::ClientLight;
pub use menu::{MenuAction, MenuPlugin};
pub use player::Motion;
pub use session::{
    AppState, ClientState, Failure, HostedWorld, MenuScreen, Paused,
    SessionPlugin, SessionRequest,
};
// Glass and water share this material type but bind distinct blend states.
pub use render::TerrainMaterial;
pub use settings::{DataDir, Settings, SettingsPlugin};
pub use sky::{SkyCyclePlugin, SkyState, SkyViewPlugin};
use ui::InventoryScreen;
// Expose the ordered family list for clients validating their font installation.
pub use ui::UiFont;
// Consumers can distinguish the world view from other 3D cameras.
pub use view::WorldCamera;

/// Install the world mirror and its consumers after session admission is configured.
pub struct GameplayPlugin;

impl Plugin for GameplayPlugin {
    /// Preserve the ordering of simulation, presentation, input and HUD plugins.
    fn build(&self, app: &mut App) {
        app.add_plugins((
            interaction::InteractionState,
            // Reconcile in headless sessions and share slot visuals with both displays.
            inventory::ClientInventoryPlugin,
            ui::UiPlugin,
            // Physics and weather share the mirror even without mesh publication.
            chunks::ChunkPlugin,
            render::RenderPlugin,
            items::ItemPlugin,
            fires::FirePlugin,
            (blanks::BlankPlugin, signs::SignPlugin),
            // Install climate and precipitation independently of mesh publication.
            climate::ClimatePlugin,
            (weather::WeatherPlugin, wind::WindPlugin),
            vitals::VitalsPlugin,
            player::PlayerPlugin,
            // Publish local motion as independent avatar inputs.
            (
                avatar::AvatarPlugin,
                animals::AnimalPlugin,
                fishing::FishingPlugin,
            ),
            (
                hud::HudPlugin,
                hints::HintPlugin,
                sleep::SleepPlugin,
                (sounds::SoundPlugin, bees::BeesPlugin),
                rooms::RoomPlugin,
            ),
            // Install inventory input in the same schedule as the HUD.
            (ui::InventoryPlugin, handbook::HandbookPlugin),
        ));
    }
}

impl Cli {
    /// Build the windowed client, leaving the event loop to the executable.
    pub fn into_app(self) -> App {
        let mut app = App::new();
        // Install logging first so recovery warnings are visible before window creation.
        app.add_plugins(LogPlugin {
            // The audio thread reports a lost ALSA device again and again without a pause, which
            // writes gigabytes in minutes.
            // shortcut: sound stays off until a restart, until cpal reports a lost device once.
            filter: format!("{DEFAULT_FILTER},rodio::stream=off"),
            ..default()
        });
        let data = DataDir::from(&self);
        let settings = Settings::load(&data.settings());
        let window = settings.window();
        app.insert_resource(input::Keymap::load(&data.keymap()))
            .insert_resource(data)
            // Use the same viewport limit before the first settings update.
            .insert_resource(UiScale(
                settings.effective_ui_scale(window.size()),
            ))
            .insert_resource(settings)
            .add_plugins(DefaultPlugins.build().disable::<LogPlugin>().set(
                WindowPlugin {
                    primary_window: Some(window),
                    ..default()
                },
            ))
            .add_plugins((
                ClientSchedule,
                // Apply preferences before sky and terrain allocate their shared tables.
                SettingsPlugin,
                // Allocate shader stores before boot uploads the atlas.
                render::TerrainPlugin,
                // Install sky assets separately from the terrain bindings.
                sky::SkyPlugin,
                boot::BootPlugin(self),
                GameplayPlugin,
                // Flames are simulated on the GPU, so only the window shows them.
                HanabiPlugin,
                fires::FlamePlugin,
                // The window owns menus even when no world is loaded.
                MenuPlugin,
                interaction::InteractionPlugin,
            ));
        // These schedules hold hundreds of tiny systems, and waking workers for each costs more
        // than it saves. Parallel queries and mesh jobs still use the task pools.
        let alone = |schedule: &mut Schedule| {
            schedule.set_executor(SingleThreadedExecutor::new());
        };
        app.edit_schedule(Update, alone)
            .edit_schedule(PostUpdate, alone);
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.edit_schedule(ExtractSchedule, |schedule| {
                alone(schedule);
                // Leave the commands to the render thread, as Bevy sets it for its own executor.
                schedule.set_apply_final_deferred(false);
            });
            // Only the parallel executor creates surfaces on the main thread, as macOS demands.
            #[cfg(not(any(target_os = "macos", target_os = "ios")))]
            render.edit_schedule(Render, alone);
        }
        app
    }
}

#[cfg(test)]
mod tests {
    // Share the integration fixture with assertions that need private ECS state.
    use crate as voxelith_client;
    include!("../tests/client/harness.rs");
}
