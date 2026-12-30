use std::{path::PathBuf, sync::Arc};

use bevy::{
    app::ScheduleRunnerPlugin,
    ecs::schedule::{Schedules, SingleThreadedExecutor},
    prelude::*,
    state::app::StatesPlugin,
};
use bevy_replicon::prelude::RepliconPlugins;
use thiserror::Error;
use typed_builder::TypedBuilder;
use voxelith_core::{Content, ContentError, WorldBorder};
use voxelith_protocol::{LocalEndpoint, LocalServerPlugin, ProtocolPlugin};
use voxelith_worldgen::WorldGenError;

use crate::{
    ServerPlugin, WorldClock, WorldRules,
    environment::Environment,
    fire::Fires,
    luck::Luck,
    save::{OpenWorld, SaveQueue},
    spoilage::SettledHour,
    trading::{Hints, Stalls},
    world::Registry,
};

#[derive(Resource, TypedBuilder, Clone)]
pub struct ServerConfig {
    pub world_dir: PathBuf,
    pub content_root: PathBuf,
    /// What a client in the same process has already loaded from there. Both sides then
    /// play by the same rules, even if the files change in the meantime.
    #[builder(default, setter(strip_option))]
    pub content: Option<Arc<Content>>,
    #[builder(default = 8)]
    pub view_radius: u32,
    /// None only opens existing worlds. Creation options never override persisted rules.
    #[builder(default)]
    pub creation: Option<WorldRules>,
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
        let registry = match &self.content {
            Some(content) => Arc::clone(content),
            None => Arc::new(Content::load(&self.content_root)?),
        };
        // Saved generation parameters take precedence without changing startup options.
        let world = OpenWorld::load(&self, &registry.blocks)?;
        // Both publication and hourly work need the harvest definitions and calendar.
        let environment = Environment::new(
            Arc::clone(&world.save.generator),
            &registry,
            world.rules.calendar,
            world.time,
        )?;
        // Resolve fire variants before accepting edits or loading saved fires.
        let fires = Fires::try_from(registry.as_ref())?;
        // Publish a new header only after every content check has passed.
        let border = WorldBorder(world.rules.border);
        let known = (registry.as_ref(), border, world.time.total_hours);
        let stalls = Stalls::restore(&world.stalls, known);
        let (save, rules, time) = world.commit()?;
        // A damaged file gets another name, which needs the lock.
        let strays = save.load_strays(&registry)?;
        let spawn = save.spawn();
        tracing::info!("selected world spawn {spawn:?}");
        let mut app = App::new();
        // Restore the calendar from the same metadata as the generator identity.
        app.insert_resource(
            WorldClock::builder()
                .calendar(rules.calendar)
                .time(time)
                .build(),
        )
        // Preserve a boundary crossed on the very first online tick.
        .insert_resource(SettledHour(time.whole_hours()))
        .insert_resource(environment)
        .insert_resource(Luck::new(&rules, time))
        .insert_resource(self)
        // Both gameplay and the save queue need the rules chosen by OpenWorld.
        .insert_resource(rules)
        .insert_resource(save)
        .insert_resource(fires)
        .insert_resource(stalls)
        .init_resource::<Hints>()
        .insert_resource(Registry(registry))
        .add_plugins((
            MinimalPlugins.build().disable::<ScheduleRunnerPlugin>(),
            StatesPlugin,
            RepliconPlugins,
            ProtocolPlugin,
            LocalServerPlugin(transport),
            ServerPlugin,
        ));
        SaveQueue::restore(app.world_mut(), strays);
        // The systems of a tick form a single chain, so workers would only cost
        // the time to wake them. Column jobs still use the task pools.
        let mut schedules = app.world_mut().resource_mut::<Schedules>();
        for (_, schedule) in schedules.iter_mut() {
            schedule.set_executor(SingleThreadedExecutor::new());
        }
        Ok(app)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Harness;
    use voxelith_protocol::LocalTransport;

    /// A server in the process of its client must not read the packs a second time.
    #[test]
    fn shared_content_is_not_loaded_again() {
        let h = Harness::new("shared-content");
        let world = h.app.world();
        let content = Arc::clone(&world.resource::<Registry>().0);
        let mut config = world.resource::<ServerConfig>().clone();
        config.world_dir = h.dir.join("second");
        config.content = Some(Arc::clone(&content));
        let (server, _client) = LocalTransport::pair();
        let app = config.build_app(server).expect("second server");
        assert!(Arc::ptr_eq(&content, &app.world().resource::<Registry>().0));
    }
}
