mod atlas;
mod boot;
mod chunks;
// Share one session clock across rendering and the HUD.
mod climate;
mod hud;
mod interaction;
mod player;
mod render;
// Keep transient weather geometry separate from persistent terrain meshes.
mod weather;

use std::path::PathBuf;

use bevy::prelude::*;
use clap::Parser;
use typed_builder::TypedBuilder;
use voxelith_core::BlockRegistry;

#[derive(Parser, TypedBuilder)]
#[command(version, about = "Explore a local Voxelith world")]
struct Cli {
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

/// Run the local client and keep initialization errors inside the window.
fn main() -> AppExit {
    // Each plugin owns its schedule and resources for the local session.
    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "Voxelith".into(),
                ..default()
            }),
            ..default()
        }))
        .add_plugins((
            boot::BootPlugin(Cli::parse()),
            // Rendering owns both the chunk mirror and mesh publication.
            render::RenderPlugin,
            // Install climate and precipitation independently of mesh publication.
            climate::ClimatePlugin,
            weather::WeatherPlugin,
            player::PlayerPlugin,
            hud::HudPlugin,
            interaction::InteractionPlugin,
        ))
        .run()
}
