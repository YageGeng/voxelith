//! Shafts as clients see them. Every column of a network travels on its own, so that each
//! client only hears of what is near.
use bevy::prelude::*;
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockId, BlockPos, Face, Trouble, WindSite};

/// How the parts of a network in one column hang together. This only changes when somebody
/// builds something.
#[derive(Component, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShaftParts {
    /// The same number in all columns of a network, which therefore share one angle.
    pub network: u32,
    pub parts: Vec<ShaftPart>,
}

/// One part of a network.
#[derive(
    Clone, Copy, Debug, PartialEq, Serialize, Deserialize, TypedBuilder,
)]
pub struct ShaftPart {
    pub pos: BlockPos,
    /// The block itself, because the edit that has put it there can still be on its way.
    pub block: BlockId,
    /// See [`voxelith_core::PowerNode::turn`].
    pub turn: f32,
    /// See [`voxelith_core::PowerNode::from`].
    #[builder(default)]
    pub from: Option<Face>,
    /// See [`voxelith_core::PowerNode::sides`].
    pub sides: u8,
}

/// What goes on in one column of a network right now, rounded so that it changes seldom.
#[derive(
    Component, Clone, Debug, PartialEq, Serialize, Deserialize, TypedBuilder,
)]
pub struct ShaftPace {
    /// The speed of a part with a turn of one.
    pub rpm: f32,
    /// How much torque goes through each part, in percent of what it stands and in the order
    /// of [`ShaftParts::parts`].
    pub strain: Vec<u8>,
    #[builder(default)]
    pub trouble: Option<Trouble>,
    pub mills: Vec<MillView>,
    pub engines: Vec<EngineView>,
}

/// A windmill as its players see it.
#[derive(
    Clone, Copy, Debug, PartialEq, Serialize, Deserialize, TypedBuilder,
)]
pub struct MillView {
    pub pos: BlockPos,
    /// In meters per second.
    pub wind: f32,
    pub site: WindSite,
}

/// Whether a machine does anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineView {
    pub pos: BlockPos,
    pub state: EngineState,
}

/// What keeps a machine from its work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineState {
    /// There is no whole batch, or no room for what comes of it.
    Idle,
    /// The shaft is too slow.
    Slow,
    /// Something holds the whole network.
    Held,
    /// The bloom on the anvil is too cold for the hammer.
    Cold,
    Working,
}
