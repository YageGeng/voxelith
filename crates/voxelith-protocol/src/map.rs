//! The map of a player, which the client draws and the server keeps.
use bevy::prelude::*;
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;
use voxelith_core::{
    Amount, MapSheet, MapTile, Reading, Readings, SampleFit, Samples, Waypoint,
    Waypoints,
};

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

/// What the prospecting pick of the player has just found.
#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProspectNews {
    /// Another sample tells more about the land.
    Density(NewReading),
    /// The ores close to the sample by their codes, the most plentiful one first.
    Node(Vec<(String, Amount)>),
    /// The land around the sample is not loaded, so the block stays for another try.
    Blind,
}

/// One reading, as far as the samples allow.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TypedBuilder)]
pub struct NewReading {
    /// How many good samples there are, with this one.
    pub samples: u8,
    /// What this one was worth.
    pub fit: SampleFit,
    pub reading: Reading,
    /// It is on the map now.
    pub kept: bool,
}

impl NewReading {
    /// Tell whether no other sample can make it any better.
    pub fn is_whole(&self) -> bool {
        self.samples >= Samples::WHOLE
    }
}

/// All readings of the player, only on arrival.
#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadingList(pub Readings);
