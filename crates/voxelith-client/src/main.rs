use bevy::prelude::AppExit;
use clap::Parser;
use voxelith_client::Cli;

/// Parse the launch options before entering the client event loop.
fn main() -> AppExit {
    Cli::parse().into_app().run()
}
