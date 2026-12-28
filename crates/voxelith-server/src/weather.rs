//! The weather where something is, as clients see it there.
use bevy::{ecs::system::SystemParam, prelude::*};
use voxelith_climate::{GameTime, WeatherSample};
use voxelith_core::BlockPos;

use crate::{ColumnLoader, WorldClock, environment::Environment};

/// Everything that the weather of a place depends on.
#[derive(SystemParam)]
pub(crate) struct Weather<'w> {
    loader: Res<'w, ColumnLoader>,
    environment: Res<'w, Environment>,
    clock: Res<'w, WorldClock>,
}

impl Weather<'_> {
    /// Look at the sky over a block at some hour. Nobody can where the column is not in
    /// memory.
    pub(crate) fn at(
        &self,
        pos: BlockPos,
        time: GameTime,
    ) -> Option<WeatherSample> {
        let climate = self.loader.climate(pos.column())?;
        let instant = self.environment.simulation.model.weather(&time);
        Some(climate.weather_at(pos, &instant))
    }

    /// Look at the sky over a block at this moment.
    pub(crate) fn now(&self, pos: BlockPos) -> Option<WeatherSample> {
        self.at(pos, self.clock.time())
    }
}
