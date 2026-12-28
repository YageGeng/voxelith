//! What clients see and hear of animals, and what hunters ask for.
use std::sync::Arc;

use bevy::{math::DVec3, prelude::*};
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;
use voxelith_core::{Call, Individual, Plenty, Plight, Sex, Traits};

/// Which animal this is. The pack of the client knows what it looks like.
#[derive(Component, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnimalLook {
    pub species: Arc<str>,
    pub sex: Sex,
    pub grown: bool,
}

/// How an animal fares that can live with people, for whoever looks at it.
#[derive(
    Component,
    Copy,
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    TypedBuilder,
)]
pub struct AnimalCare {
    /// How many generations of its ancestors were tame.
    pub generation: u16,
    /// In percent of a fat one.
    pub weight: u8,
    /// It belongs to people. Wild ones feed themselves.
    #[builder(default)]
    pub kept: bool,
    pub fed: bool,
    pub watered: bool,
    /// Young are on the way, or eggs lie under her.
    pub expecting: bool,
    /// Somebody can milk her now.
    pub milk: bool,
    /// It hangs on a rope.
    #[builder(default)]
    pub led: bool,
    /// It gives nothing and gets lean until it is well again.
    #[builder(default)]
    pub ill: bool,
    /// What makes animals ill in its pen, and keeps them so.
    #[builder(default)]
    pub crowded: bool,
    #[builder(default)]
    pub foul: bool,
}

/// What an animal is good for by birth, rated from one star to five. It never changes.
#[derive(
    Component,
    Copy,
    Clone,
    Debug,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    TypedBuilder,
)]
pub struct AnimalTraits {
    /// Eggs or milk. An animal that gives neither has it all the same.
    pub output: u8,
    pub growth: u8,
    pub temper: u8,
    pub hardiness: u8,
    pub resistance: u8,
    /// Its parents were close relatives.
    #[builder(default)]
    pub inbred: bool,
}

impl From<&Individual> for AnimalTraits {
    /// Rate an animal without giving the numbers away.
    fn from(own: &Individual) -> Self {
        let Traits {
            output,
            growth,
            temper,
            hardiness,
            resistance,
        } = own.traits;
        Self::builder()
            .output(Traits::stars(output))
            .growth(Traits::stars(growth))
            .temper(Traits::stars(temper))
            .hardiness(Traits::stars(hardiness))
            .resistance(Traits::stars(resistance))
            .inbred(own.inbred)
            .build()
    }
}

/// The line that a player has in the water.
#[derive(Component, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Angler {
    /// Where the float swims.
    pub float: DVec3,
    /// How many fish are left around it.
    pub plenty: Plenty,
    /// Something pulls at it right now.
    pub bites: bool,
}

/// The player at the other end of the rope on which an animal hangs.
#[derive(Component, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedBy(pub String);

/// Where an animal stands, between its feet. Far away it moves in larger steps.
#[derive(Component, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimalPose {
    pub position: DVec3,
    pub yaw: f32,
}

impl AnimalPose {
    /// The distances in blocks up to which an animal counts as near and as halfway.
    pub const NEAR: f64 = 32.;
    pub const HALFWAY: f64 = 96.;
    /// No animal is awake or visible beyond this many columns from every player.
    pub const COLUMNS: u32 = 6;

    /// Count the ticks between two samples of an animal at this distance to its nearest
    /// player.
    pub const fn send_ticks(distance: f64) -> u32 {
        if distance <= Self::NEAR {
            1
        } else if distance <= Self::HALFWAY {
            4
        } else {
            20
        }
    }
}

/// What an animal does. Clients see from its way how fast it moves.
#[derive(
    Component,
    Copy,
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
)]
pub enum AnimalAct {
    #[default]
    Idle,
    Graze,
    /// Looks up and does not move.
    Alert,
    Flee,
    /// Circles its prey.
    Stalk,
    Attack,
    /// Lies down on a nest.
    Rest,
    /// Shut in a trap.
    Held,
    Dead,
}

impl From<Plight> for AnimalAct {
    /// Animals that can go where they want stand still at first.
    fn from(plight: Plight) -> Self {
        match plight {
            Plight::Free => Self::Idle,
            Plight::Trapped { .. } => Self::Held,
            Plight::Dead { .. } => Self::Dead,
        }
    }
}

/// The animal in the arms of this player, who can do nothing else with them.
#[derive(Component, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Carrying {
    pub look: AnimalLook,
    /// The whole seconds until it gets away.
    pub seconds: u16,
}

/// Put the carried animal down along this sight, which can be newer than the last move.
#[derive(Message, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SetDown {
    pub yaw: f32,
    pub pitch: f32,
}

/// Reach out along this sight with empty hands, to stroke an animal or to lift a small one.
#[derive(Message, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pat {
    pub yaw: f32,
    pub pitch: f32,
}

/// An animal made a sound here. Only those who can hear it get this.
#[derive(Message, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimalCall {
    pub species: Arc<str>,
    pub call: Call,
    pub position: DVec3,
}

/// Something else made a sound here.
#[derive(Message, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldNoise {
    pub noise: Noise,
    pub position: DVec3,
}

/// Sounds that belong to no animal.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Noise {
    BowShot,
    ArrowHit,
    TrapShut,
    /// Milk goes into a bowl.
    Milking,
    /// A shield stops a blow.
    ShieldBlock,
    /// Bees come out of their hive, and nobody would call it a hum any more.
    AngryBees,
    LineCast,
    FishBite,
    FishLanded,
}

impl Noise {
    /// How many blocks away anybody can hear it.
    pub const REACH: f64 = 32.;
}
