use std::{path::PathBuf, sync::Arc};

use bevy::{app::ScheduleRunnerPlugin, prelude::*, state::app::StatesPlugin};
use bevy_replicon::prelude::RepliconPlugins;
use thiserror::Error;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockRegistry, ContentError};
use voxelith_protocol::{LocalServerEnd, LocalServerPlugin, ProtocolPlugin};

use crate::{
    ServerPlugin, WorldSave,
    world::{FlatGenerator, Generation, Registry},
};

#[derive(Resource, TypedBuilder, Clone)]
pub struct ServerConfig {
    pub world_dir: PathBuf,
    pub content_root: PathBuf,
    #[builder(default = 0)]
    pub seed: i64,
    #[builder(default = 8)]
    pub view_radius: u32,
}

#[derive(Debug, Error)]
pub enum ServerError {
    #[error("content error: {0}")]
    Content(#[from] ContentError),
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
        let generator = FlatGenerator::try_from(registry.as_ref())?;
        // Validate metadata before exposing a server and honor the saved seed.
        let save = WorldSave::open_or_create(&self.world_dir, self.seed)?;
        let mut config = self;
        config.seed = save.seed();
        let mut app = App::new();
        app.insert_resource(config)
            .insert_resource(Generation::new(
                generator,
                save.clone(),
                Arc::clone(&registry),
            ))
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
