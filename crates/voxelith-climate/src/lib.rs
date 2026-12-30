//! Shared calendar, solar geometry and deterministic weather for voxel worlds.

mod calendar;
mod clock;
mod latitude;
mod sun;
mod wind;

use voxelith_core::COLUMN_CELLS;

pub use calendar::{
    CalendarConfig, CalendarDate, CalendarError, GameTime, Season, StartSeason,
};
pub use clock::{ClimateClock, WeatherInstant, WeatherSample};
pub use latitude::{Hemisphere, Latitude};
pub use sun::SunPosition;
pub use wind::Wind;

/// Sea-level annual means in local X-fastest order, shared by terrain and wire encoding.
pub struct ClimateGrid {
    pub temperature: Box<[f32; COLUMN_CELLS]>,
    pub rainfall: Box<[f32; COLUMN_CELLS]>,
    /// The share of the open sea, from none inland to one far from any coast.
    pub sea: Box<[f32; COLUMN_CELLS]>,
}
