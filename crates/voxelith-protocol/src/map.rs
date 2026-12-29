//! The map of a player, which the client draws and the server keeps.
use bevy::prelude::*;
use serde::{Deserialize, Serialize};
use voxelith_core::{MapSheet, MapTile, Waypoint, Waypoints};

/// The player has seen this column, and it looks different from before.
#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Survey {
    pub column: IVec2,
    /// Decoding refuses a picture of any other size.
    pub tile: MapTile,
}

/// The player wants to see this sheet of the own map.
#[derive(
    Message, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct SheetRequest(pub IVec2);

/// Everything that the server knows about the sheet that somebody has asked for.
#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SheetData {
    pub pos: IVec2,
    /// Empty if the player has never been there.
    pub sheet: MapSheet,
}

/// The player changes one of the own waypoints.
#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WaypointRequest {
    Add(Waypoint),
    Change(u32, Waypoint),
    Remove(u32),
}

/// All waypoints of the player, on arrival and after every change.
#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaypointList(pub Waypoints);
