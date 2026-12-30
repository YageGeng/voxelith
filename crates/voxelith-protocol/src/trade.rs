//! What a client and the server say about traders and their land.
use bevy::prelude::*;
use serde::{Deserialize, Serialize};
use voxelith_core::{Bargain, BlockPos, Dealings};

/// Strike a bargain with the trader who stands here.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct TradeRequest {
    /// The lower half of the block of the trader.
    pub foot: BlockPos,
    /// The week on the screen, so that nobody buys what the next one has in its place.
    pub week: i64,
    pub bargain: Bargain,
}

/// Tell how much a trader still has. The goods and the prices follow from the place and the
/// hour.
#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StallView {
    pub foot: BlockPos,
    pub dealings: Dealings,
    /// This answers a click and opens the screen. Everything else is news for whoever has it
    /// open already.
    pub opens: bool,
}

/// What the trader who stands here knows of the nearest village, if there is one. It can come
/// a little after the goods, because the server may have to look for it.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct VillageHint {
    pub foot: BlockPos,
    pub village: Option<IVec2>,
}

/// The server has refused to change land that belongs to people who live there.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct LandTaken;
