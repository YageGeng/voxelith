use std::{ops::RangeInclusive, path::Path};

use bevy::prelude::Resource;
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;
use voxelith_climate::{CalendarConfig, StartSeason};
use voxelith_core::{GameMode, MapRule, WorldBorder};

/// Choose whether a death releases the entire inventory into the world.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum DeathPenalty {
    #[default]
    Drop,
    Keep,
}

/// How much washing sand and gravel yields.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum PanYield {
    Scarce,
    #[default]
    Standard,
    Rich,
}

impl PanYield {
    /// Multiply the chance of everything that a pan can hold.
    pub fn factor(self) -> f32 {
        match self {
            Self::Scarce => 0.5,
            Self::Standard => 1.,
            Self::Rich => 2.,
        }
    }
}

/// Persist the rules selected at creation and share them throughout the session.
#[derive(Resource, TypedBuilder, Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldRules {
    pub name: String,
    /// Reuse the same terrain and climate on every visit.
    #[builder(default)]
    pub seed: i64,
    /// Movement, edits and streaming share this horizontal limit.
    #[builder(default = WorldBorder::DEFAULT_RADIUS)]
    pub border: i32,
    #[builder(default)]
    pub game_mode: GameMode,
    #[builder(default)]
    pub death_penalty: DeathPenalty,
    /// Players can hurt each other. Without it their weapons still stop at a body.
    #[builder(default = WorldRules::DEFAULT_PVP)]
    pub pvp: bool,
    #[builder(default)]
    pub calendar: CalendarConfig,
    /// The first day of the world, which also decides where a good spawn is.
    #[builder(default)]
    pub start_season: StartSeason,
    /// How much the players may know about where they are.
    #[builder(default)]
    pub map: MapRule,
    #[builder(default)]
    pub panning: PanYield,
}

impl WorldRules {
    pub const DEFAULT_NAME: &str = "New World";
    /// Players can hurt each other unless the creator of a world says otherwise.
    pub const DEFAULT_PVP: bool = true;
    // Creation and every later reading of the save share the limits of the menu.
    pub const MINUTES_PER_DAY: RangeInclusive<f64> = 10.0..=120.0;
    pub const DAYS_PER_MONTH: RangeInclusive<u32> = 3..=30;

    /// Check the rules before anything trusts them, whether they are new or come from a file.
    pub fn validate(&self) -> Result<(), &'static str> {
        // Nothing would ever load around a player in there.
        if self.border <= 0 {
            return Err("the world border leaves no room");
        }
        // A day of any length could stop the clock, or turn it by years in a single step.
        if !Self::MINUTES_PER_DAY.contains(&self.calendar.minutes_per_day) {
            return Err("invalid calendar: a day takes 10 to 120 minutes");
        }
        if !Self::DAYS_PER_MONTH.contains(&self.calendar.days_per_month) {
            return Err("invalid calendar: a month has 3 to 30 days");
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
