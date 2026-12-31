//! Joining a world, pausing it and keeping its clock in step.
use bevy::prelude::*;
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;
use voxelith_climate::{CalendarConfig, GameTime};
use voxelith_core::{Abundance, GameMode, MapRule};

use crate::PlayerPose;

#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol_version: u32,
    pub player_name: String,
    /// The server caps this request independently for each connection.
    pub view_radius: u32,
}

/// Request a new column radius from the server.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct ViewDistance(pub u32);

/// Keep replies on a separate wire type so Replicon never resends them as requests.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct ViewDistanceConfirmed(pub u32);

/// Suspend or resume simulation on a pausable server.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct Pause(pub bool);

#[derive(
    Message, Clone, Debug, PartialEq, Serialize, Deserialize, TypedBuilder,
)]
pub struct Welcome {
    pub block_codes: Vec<String>,
    /// Item ID one is the first entry because air has no item.
    pub item_codes: Vec<String>,
    /// The codes alone cannot tell whether both sides mean the same by them.
    pub fingerprint: u64,
    pub game_mode: GameMode,
    // Restore the saved viewing angles along with the feet position.
    pub pose: PlayerPose,
    pub view_radius: u32,
    /// Mirror the saved world's horizontal limit even on a remote client.
    pub border: i32,
    // Supply all inputs for deterministic local weather at admission.
    pub calendar: CalendarConfig,
    pub time: GameTime,
    pub climate_seed: u64,
    /// The client hides whatever this world keeps from its players.
    #[builder(default)]
    pub map: MapRule,
    /// How many lodes there are. A player may know that before looking for one.
    #[builder(default)]
    pub ore: Abundance,
    /// Whether prospecting picks can count the ore around a sample.
    #[builder(default = true)]
    pub nodes: bool,
    /// Whether mills need care, which the handbook only asks for if they do.
    #[builder(default = true)]
    pub wear: bool,
}

#[derive(Message, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimeSync {
    pub time: GameTime,
    pub paused: bool,
}

#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rejected {
    pub reason: String,
}
