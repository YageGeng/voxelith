//! Shafts as clients see them. Every column of a network travels on its own, so that each
//! client only hears of what is near.
use bevy::prelude::*;
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, Face, Strap, Trouble, WaterSite, WindSite,
};

use crate::Noise;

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
    /// The strap around a pulley. The other one has it as well.
    #[builder(default)]
    pub strap: Option<Strap>,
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
    /// The most that wind and water could give to the whole network, and what all of its machines
    /// with work would take at their rated speed, in kW.
    pub gives: f32,
    pub takes: f32,
    /// The straps that bear anything, at both of their ends.
    #[builder(default)]
    pub links: Vec<LinkView>,
    /// The pulleys here whose strap slips.
    #[builder(default)]
    pub slipping: Vec<BlockPos>,
    pub mills: Vec<MillView>,
    /// In the order of their places, so that nobody has to look through all of them.
    #[builder(default)]
    pub wheels: Vec<WheelView>,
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

/// A water wheel as its players see it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WheelView {
    pub pos: BlockPos,
    /// What the water gives at the rated speed.
    pub kw: f32,
    pub site: WaterSite,
}

impl ShaftPace {
    /// Find a water wheel.
    pub fn wheel(&self, pos: BlockPos) -> Option<&WheelView> {
        let order = |it: &WheelView| it.pos.0.to_array();
        let place = self.wheels.binary_search_by_key(&pos.0.to_array(), order);
        self.wheels.get(place.ok()?)
    }
}

/// Something in a network has broken.
#[derive(
    Message, Clone, Debug, PartialEq, Serialize, Deserialize, TypedBuilder,
)]
pub struct ShaftBreak {
    pub pos: BlockPos,
    /// What was there, or the pulley that stood for a chain.
    pub block: BlockId,
    /// How it broke.
    pub noise: Noise,
    /// The parts that held on to it, or both pulleys of a chain.
    pub near: Vec<BlockPos>,
    /// One more part of the same network for each of its columns, because nobody has to see
    /// more than some of them.
    #[builder(default)]
    pub columns: Vec<BlockPos>,
}

impl ShaftBreak {
    /// List all parts of the network that this names.
    pub fn witnesses(&self) -> impl Iterator<Item = &BlockPos> {
        self.near.iter().chain(&self.columns)
    }
}

/// How hard it is on a strap.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkView {
    /// One of its pulleys.
    pub pos: BlockPos,
    /// In percent of what the strap stands.
    pub strain: u8,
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
    /// The shaft still gathers speed, and will soon be fast enough.
    Starting,
    /// Something holds the whole network.
    Held,
    /// The bloom on the anvil is too cold for the hammer.
    Cold,
    /// The strap on the way here slips.
    Slipping,
    /// Something around it is missing or in the way.
    Lacks(Hitch),
    Working,
}

impl EngineState {
    /// Tell whether the machine has nothing to do, however fast the shaft is.
    pub fn is_resting(self) -> bool {
        matches!(self, Self::Idle | Self::Cold | Self::Lacks(_))
    }
}

/// What a pump or a press needs before it does anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Hitch {
    /// There is no open barrel with room for the juice below the press.
    Tub,
    /// The foot of the pump does not reach any water.
    Thirsty,
    /// Salt water does no channel any good.
    Salty,
    /// More parts lie above each other than one pump lifts.
    High,
    /// Everything around the top is walled up.
    Walled,
    /// The gate beside the top is shut.
    Shut,
    /// The water belongs to people who live there.
    Claimed,
    /// Some of the water lies in land that is not in memory.
    Unseen,
    /// Nobody can pump out a lake, and there is no channel for its water.
    Endless,
}

impl Hitch {
    /// Name the text that explains it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Tub => "press.tub",
            Self::Thirsty => "pump.thirsty",
            Self::Salty => "pump.salty",
            Self::High => "pump.high",
            Self::Walled => "pump.walled",
            Self::Shut => "pump.shut",
            Self::Claimed => "pump.claimed",
            Self::Unseen => "pump.unseen",
            Self::Endless => "pump.endless",
        }
    }
}
