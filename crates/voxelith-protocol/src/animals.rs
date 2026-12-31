//! What clients see and hear of animals, and what hunters ask for.
use std::{num::NonZeroU16, sync::Arc};

use bevy::{math::DVec3, prelude::*};
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;
use voxelith_core::{
    AnimalDef, Call, HeldSlot, Individual, ItemId, ItemStack, Plenty, Plight,
    Sex, Traits,
};

/// Which animal this is. The pack of the client knows what it looks like.
#[derive(
    Component, Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TypedBuilder,
)]
pub struct AnimalLook {
    pub species: Arc<str>,
    pub sex: Sex,
    pub grown: bool,
    /// Somebody has taken its wool, and it has not grown back yet.
    #[builder(default)]
    pub shorn: bool,
}

impl AnimalLook {
    /// Describe an animal as it looks at this hour.
    pub fn new(def: &AnimalDef, own: &Individual, now: f64) -> Self {
        Self::builder()
            .species(Arc::clone(&def.code))
            .sex(own.sex)
            .grown(own.is_grown(def, now))
            .shorn(own.wool_hours(def, now).is_some_and(|left| left > 0.))
            .build()
    }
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
    /// Somebody can shear it now.
    #[builder(default)]
    pub shear: bool,
    /// The days until its wool has grown back, while it is short.
    #[builder(default)]
    pub bald_days: Option<NonZeroU16>,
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
    /// It wears a bell, so that players hear it and find it on the map.
    #[builder(default)]
    pub bell: bool,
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
    /// Eggs, milk and wool. An animal that gives neither has it all the same.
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
#[derive(
    Component,
    Copy,
    Clone,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    TypedBuilder,
)]
pub struct Angler {
    /// Where the float swims.
    pub float: DVec3,
    /// How many fish are left around it.
    pub plenty: Plenty,
    pub hook: Hook,
    /// What pulls at it right now, so that everybody sees it come out of the water.
    #[builder(default)]
    pub bites: Option<ItemId>,
}

/// What is on the hook of a line.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Hook {
    /// Nobody has put anything on it.
    Bare,
    Bait(ItemId),
    /// A fish got away with the bait.
    Robbed,
}

/// What a player does with the rod in the main hand. The two never depend on what the other
/// end believes about the line.
#[derive(Message, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum LineRequest {
    /// Throw the line along this sight, with one piece of bait from the other hand.
    Cast {
        yaw: f32,
        pitch: f32,
        /// The hand, the rod and the bait that the player saw. Changes of the inventory
        /// travel on their own, so they can arrive at another time.
        slot: HeldSlot,
        rod: ItemStack,
        bait: Option<ItemId>,
    },
    /// Pull it in with whatever hangs on it.
    Reel,
}

/// A fish that everybody can see, by the item that it will be.
#[derive(
    Component, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct FishLook(pub ItemId);

/// The straight way that a fish swims before it rests at the end. The server sends nothing
/// else until it turns.
#[derive(Component, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FishCourse {
    pub from: DVec3,
    pub to: DVec3,
    /// Blocks per second.
    pub speed: f32,
}

impl FishCourse {
    /// Tell where the fish is some seconds after it has turned.
    pub fn at(&self, seconds: f64) -> DVec3 {
        self.from
            .move_towards(self.to, f64::from(self.speed) * seconds)
    }

    /// Tell how many seconds the whole way takes.
    pub fn seconds(&self) -> f64 {
        self.from.distance(self.to) / f64::from(self.speed)
    }
}

/// Tell one player what has come out of the water on their line. Whoever reels in without this
/// has caught nothing, whatever has pulled at the hook.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct LineLanded(pub ItemId);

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
    /// Take its bell instead.
    pub bell: bool,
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
    /// Shears go through wool.
    Shearing,
    /// A shield stops a blow.
    ShieldBlock,
    /// Bees come out of their hive, and nobody would call it a hum any more.
    AngryBees,
    LineCast,
    FishBite,
    FishLanded,
    /// Gravel and water go round in a pan.
    Panning,
    /// A hammer meets hot metal.
    Hammer,
    /// An animal with a bell on its neck takes a few steps.
    Bell,
    /// Metal runs out of a crucible.
    Pouring,
    /// A hammer breaks a piece of ore.
    Crushing,
    /// A shaft breaks, or a storm takes sails away.
    Snap,
    /// The teeth of a gear break off.
    Strip,
    /// A chain breaks.
    Chain,
    /// Gears slide into each other, cams take another place, or a strap goes on or off.
    Shift,
    /// Somebody greases a bearing.
    Grease,
    /// Air rushes out of bellows into the coals.
    Bellows,
    /// The head of a helve hammer comes down on a bloom.
    Helve,
    /// A piece of slag comes off a bloom.
    Slag,
    /// A vessel empties into a barrel.
    Pour,
    /// A hand or a vessel comes out of the liquid in a barrel.
    Draw,
    /// The lid of a barrel comes on or off.
    Lid,
    /// A knife scrapes a wet hide.
    Scrape,
    /// Glowing steel goes into water.
    Quench,
    /// It cracks in there.
    Crack,
    /// Something slides through a hopper.
    Hopper,
}

impl Noise {
    /// How many blocks away anybody can hear it.
    pub const REACH: f64 = 32.;
    /// How far from the middle of its anvil a helve hammer sounds, on its own side.
    pub const SIDE: f64 = 0.25;
}
