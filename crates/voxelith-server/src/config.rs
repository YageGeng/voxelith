use std::{path::PathBuf, sync::Arc};

use bevy::{app::ScheduleRunnerPlugin, prelude::*, state::app::StatesPlugin};
use bevy_replicon::prelude::RepliconPlugins;
use thiserror::Error;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockRegistry, ContentError, WorldBorder};
use voxelith_protocol::{LocalServerEnd, LocalServerPlugin, ProtocolPlugin};
use voxelith_worldgen::{Generator, WorldGenConfig, WorldGenError};

use crate::{
    ServerPlugin, WorldClock, WorldSave,
    world::{ColumnLoader, Registry},
};

#[derive(Resource, TypedBuilder, Clone)]
pub struct ServerConfig {
    pub world_dir: PathBuf,
    pub content_root: PathBuf,
    #[builder(default = 0)]
    pub seed: i64,
    /// Only new worlds use the configured horizontal extent.
    #[builder(default = WorldBorder::DEFAULT)]
    pub border: i32,
    #[builder(default = 8)]
    pub view_radius: u32,
}

#[derive(Debug, Error)]
pub enum ServerError {
    #[error("content error: {0}")]
    Content(#[from] ContentError),
    #[error("world generation error: {0}")]
    WorldGen(#[from] WorldGenError),
    #[error("world error: {0}")]
    World(String),
}

impl ServerConfig {
    /// Validate content and leave finalization and updates to the app owner.
    pub fn build_app(
        self,
        transport: LocalServerEnd,
    ) -> Result<App, ServerError> {
        let registry = Arc::new(BlockRegistry::load(&self.content_root)?);
        // Validate the pack before creating a world, then use its saved identity.
        let terrain = WorldGenConfig::load(&self.content_root, &registry)?;
        let (save, time) =
            WorldSave::open_or_create(&self.world_dir, self.seed, self.border)?;
        let mut config = self;
        config.seed = save.seed();
        config.border = save.border();
        let generator =
            Arc::new(Generator::new(config.seed, config.border, terrain));
        // Resolve terrain once at startup so joins only copy the chosen position.
        let spawn = generator.spawn_point();
        tracing::info!("selected world spawn {spawn:?}");
        let mut app = App::new();
        // Restore the calendar from the same metadata as the generator identity.
        app.insert_resource(
            WorldClock::builder()
                .calendar(save.calendar())
                .time(time)
                .build(),
        )
        .insert_resource(config)
        .insert_resource(
            ColumnLoader::builder()
                .generator(generator)
                .spawn(spawn)
                .save(save.clone())
                .registry(Arc::clone(&registry))
                .build(),
        )
        .insert_resource(save)
        .insert_resource(Registry(registry))
        .add_plugins((
            MinimalPlugins.build().disable::<ScheduleRunnerPlugin>(),
            StatesPlugin,
            RepliconPlugins,
            ProtocolPlugin,
            LocalServerPlugin(transport),
            ServerPlugin,
        ));
        Ok(app)
    }
}
