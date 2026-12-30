//! The map of a player, which the client draws and the server keeps.
use bevy::prelude::*;
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;
use voxelith_core::{
    Amount, ColumnPos, Findings, MapSheet, MapTile, Readings, SampleFit,
    SheetPos, Waypoint, Waypoints,
};

/// The player has seen this column, and it looks different from before.
#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Survey {
    pub column: ColumnPos,
    /// Decoding refuses a picture of any other size.
    pub tile: MapTile,
}

/// The server has dealt with one [`Survey`] of this column, and whatever it keeps of it is on
/// every later [`SheetData`]. Every survey gets one, unless the rules of the world rule maps out.
#[derive(
    Message, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct SurveyReceipt(pub ColumnPos);

/// The player wants to see this sheet of the own map. Whoever asks for the same one several
/// times before the answer gets only one.
#[derive(
    Message, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct SheetRequest(pub SheetPos);

/// The answer to every [`SheetRequest`] in a world with maps.
#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SheetData {
    pub pos: SheetPos,
    /// What the server knows. It is empty if the player has never been there.
    pub sheet: MapSheet,
    /// Nothing is missing. Otherwise the file cannot be read right now, or the client asks for
    /// too much at once, and it may ask again later.
    pub whole: bool,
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
    pub findings: Findings,
    /// It is on the map now.
    pub kept: bool,
}

impl NewReading {
    /// Tell whether no other sample can make it any better.
    pub fn is_whole(&self) -> bool {
        matches!(self.findings, Findings::Whole(_))
    }
}

/// All readings of the player, only on arrival.
#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadingList(pub Readings);
