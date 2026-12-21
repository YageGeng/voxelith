use std::{
    ops::RangeInclusive,
    path::{Path, PathBuf},
    sync::Arc,
};

use bevy::{app::ScheduleRunnerPlugin, prelude::*, state::app::StatesPlugin};
use bevy_replicon::prelude::RepliconPlugins;
use thiserror::Error;
use typed_builder::TypedBuilder;
use voxelith_climate::CalendarConfig;
use voxelith_core::{Content, ContentError, GameMode, WorldBorder};
use voxelith_protocol::{LocalEndpoint, LocalServerPlugin, ProtocolPlugin};
use voxelith_worldgen::WorldGenError;

use crate::{
    DeathPenalty, ServerPlugin, WorldClock, environment::Environment,
    fire::Fires, items::SpoilageHour, save::OpenWorld, world::Registry,
};

/// Menu choices used only for a world's first metadata write.
#[derive(TypedBuilder, Clone, Debug)]
pub struct WorldCreation {
    pub name: String,
    /// The generation seed belongs to the initial world identity only.
    #[builder(default)]
    pub seed: i64,
    /// Only new worlds use the configured horizontal extent.
    #[builder(default = WorldBorder::DEFAULT_RADIUS)]
    pub border: i32,
    #[builder(default)]
    pub game_mode: GameMode,
    #[builder(default)]
    pub death_penalty: DeathPenalty,
    #[builder(default)]
    pub calendar: CalendarConfig,
}

impl WorldCreation {
    pub const DEFAULT_NAME: &str = "New World";
    // Only creation uses the menu limits. Existing saves use the climate codec's wider bounds.
    pub const MINUTES_PER_DAY: RangeInclusive<f64> = 10.0..=120.0;
    pub const DAYS_PER_MONTH: RangeInclusive<u32> = 3..=30;

    /// Check builder inputs before creating a directory or writing the initial header.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.border < 0 {
            return Err("negative world border");
        }
        if !Self::MINUTES_PER_DAY.contains(&self.calendar.minutes_per_day)
            || !Self::DAYS_PER_MONTH.contains(&self.calendar.days_per_month)
        {
            return Err("invalid creation calendar");
        }
        Ok(())
    }

    /// Share the folder-derived display name between direct launches and bare hosts.
    pub fn for_directory(dir: &Path, seed: i64) -> Self {
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| Self::DEFAULT_NAME.into());
        Self::builder().name(name).seed(seed).build()
    }
}

#[derive(Resource, TypedBuilder, Clone)]
pub struct ServerConfig {
    pub world_dir: PathBuf,
    pub content_root: PathBuf,
    #[builder(default = 8)]
    pub view_radius: u32,
    /// None only opens existing worlds. Creation options never override persisted rules.
    #[builder(default)]
    pub creation: Option<WorldCreation>,
    /// Only the single-player host should accept remote pause requests.
    #[builder(default)]
    pub pausable: bool,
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
    /// Apply the same minimum and server cap at admission and during play.
    pub(crate) fn clamp_radius(&self, requested: u32) -> u32 {
        requested.min(self.view_radius).max(1)
    }

    /// Validate content and leave finalization and updates to the app owner.
    pub fn build_app(
        self,
        transport: LocalEndpoint,
    ) -> Result<App, ServerError> {
        // Keep all negotiated definitions together for inventory and terrain rules.
        let registry = Arc::new(Content::load(&self.content_root)?);
        // Saved generation parameters take precedence without changing startup options.
        let world = OpenWorld::load(&self, &registry.blocks)?;
        // Both publication and hourly work need the harvest definitions and calendar.
        let environment = Environment::new(
            Arc::clone(&world.save.generator),
            &registry,
            world.save.calendar(),
            world.time,
        )?;
        // Resolve fire variants before accepting edits or loading saved fires.
        let fires = Fires::try_from(registry.as_ref())?;
        // The whole pack is valid, so a new world may now reach the disk.
        let (save, time) = world.commit()?;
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
        .insert_resource(environment)
        .insert_resource(self)
        .insert_resource(save)
        .insert_resource(fires)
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
