use std::{path::PathBuf, sync::Arc};

use bevy::{app::ScheduleRunnerPlugin, prelude::*, state::app::StatesPlugin};
use bevy_replicon::prelude::RepliconPlugins;
use thiserror::Error;
use typed_builder::TypedBuilder;
use voxelith_core::{Content, ContentError, WorldBorder};
use voxelith_protocol::{LocalEndpoint, LocalServerPlugin, ProtocolPlugin};
use voxelith_worldgen::WorldGenError;

use crate::{
    ServerPlugin, WorldClock, WorldSave, environment::Environment, fire::Fires,
    items::SpoilageHour, world::Registry,
};

#[derive(Resource, TypedBuilder, Clone)]
pub struct ServerConfig {
    pub world_dir: PathBuf,
    pub content_root: PathBuf,
    #[builder(default = 0)]
    pub seed: i64,
    /// Only new worlds use the configured horizontal extent.
    #[builder(default = WorldBorder::DEFAULT_RADIUS)]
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
        transport: LocalEndpoint,
    ) -> Result<App, ServerError> {
        // Keep all negotiated definitions together for inventory and terrain rules.
        let registry = Arc::new(Content::load(&self.content_root)?);
        // Saved generation parameters take precedence without changing startup options.
        let (save, time) = WorldSave::open_or_create(&self, &registry.blocks)?;
        let spawn = save.spawn();
        tracing::info!("selected world spawn {spawn:?}");
        let mut app = App::new();
        // Restore the calendar from the same metadata as the generator identity.
        app.insert_resource(
            WorldClock::builder()
                .calendar(save.calendar())
                .time(time)
                .build(),
        )
        // Preserve a boundary crossed on the very first online tick.
        .insert_resource(SpoilageHour(time.whole_hours()))
        // Both publication and hourly work need the harvest definitions and calendar.
        .insert_resource(Environment::new(
            Arc::clone(&save.generator),
            &registry,
            save.calendar(),
            time,
        )?)
        .insert_resource(self)
        .insert_resource(save)
        // Resolve fire variants before accepting edits or loading saved fires.
        .insert_resource(Fires::try_from(registry.as_ref())?)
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
