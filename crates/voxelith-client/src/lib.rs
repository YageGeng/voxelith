//! Windowed client and session plugins for a local Voxelith world.

mod atlas;
mod boot;
mod chunks;
mod climate;
mod hud;
mod interaction;
mod inventory;
mod items;
mod light;
mod player;
mod render;
mod sky;
// Share slot rendering between the persistent HUD and the inventory screen.
mod ui;
mod vitals;
mod weather;

use std::path::PathBuf;

use bevy::prelude::*;
use clap::Parser;
use typed_builder::TypedBuilder;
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
                // Gate all gameplay input together while waiting for a respawn.
                ClientSet::Input.run_if(vitals::LocalVitals::alive),
                ClientSet::Present,
            )
                .chain(),
        );
    }
}

/// Startup options shared by argument parsing and the local boot plugin.
#[derive(Parser, TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
#[command(version, about = "Explore a local Voxelith world")]
pub struct Cli {
    /// Save directory to create or reopen.
    #[arg(long, default_value = "saves/default")]
    world: PathBuf,
    /// Seed used only for a new world.
    #[arg(long, default_value_t = 0, allow_negative_numbers = true)]
    seed: i64,
    /// Player name used for the saved pose.
    #[arg(long, default_value = "Player")]
    name: String,
    /// Requested horizontal view distance in chunk columns.
    #[arg(long, default_value_t = 8)]
    view_radius: u32,
    /// Directory containing the installed content packs.
    #[arg(long, default_value = BlockRegistry::BUNDLED_CONTENT)]
    content: PathBuf,
}

// Keep the module tree private so consumers depend only on session boundaries.
pub use boot::{ClientSession, ClientState, SessionPlugin};
pub use chunks::ClientChunks;
pub use climate::{ClientClock, LocalWeather};
pub use inventory::{ClientContent, ClientInventory};
pub use light::ClientLight;
pub use player::Motion;
// Both blended layers use the terrain material.
pub use render::TerrainMaterial;
pub use sky::{SkyCyclePlugin, SkyState};
use ui::InventoryScreen;

/// Install the world mirror and its consumers after session admission is configured.
pub struct GameplayPlugin;

impl Plugin for GameplayPlugin {
    /// Preserve the ordering of simulation, presentation, input and HUD plugins.
    fn build(&self, app: &mut App) {
        app.add_plugins((
            // Reconcile in headless sessions and share slot visuals with both displays.
            inventory::ClientInventoryPlugin,
            ui::UiPlugin,
            // Physics and weather share the mirror even without mesh publication.
            chunks::ChunkPlugin,
            render::RenderPlugin,
            items::ItemPlugin,
            // Install climate and precipitation independently of mesh publication.
            climate::ClimatePlugin,
            weather::WeatherPlugin,
            vitals::VitalsPlugin,
            player::PlayerPlugin,
            hud::HudPlugin,
            // Install inventory input in the same schedule as the HUD.
            ui::InventoryPlugin,
        ));
    }
}

impl Cli {
    /// Build the windowed client, leaving the event loop to the executable.
    pub fn into_app(self) -> App {
        let mut app = App::new();
        app.add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "Voxelith".into(),
                ..default()
            }),
            ..default()
        }))
        .add_plugins((
            ClientSchedule,
            // Allocate shader stores before boot uploads the atlas.
            render::TerrainPlugin,
            // Install sky assets separately from the terrain bindings.
            sky::SkyPlugin,
            boot::BootPlugin(self),
            GameplayPlugin,
            interaction::InteractionPlugin,
        ));
        app
    }
}

#[cfg(test)]
mod tests {
    // Share the integration fixture with assertions that need private ECS state.
    use crate as voxelith_client;
    include!("../tests/client/harness.rs");
}
