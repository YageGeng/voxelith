//! Player state, the actions a player requests and the server's answers.
use std::time::Duration;

use bevy::{
    math::{DQuat, DVec3},
    prelude::*,
};
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;
use voxelith_core::{
    Aabb, BlockId, BlockPos, BlockRegistry, BlockShape, ChestSlots, Climb,
    Container, DamageCause, Deeds, Face, GameMode, HammerBlow, HeldSlot, Hull,
    Inventory, InventoryAction, ItemId, Nutrition, ProspectMode, Ray, SignText,
    Vitals, Wear,
};

#[derive(Component, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerName(pub String);

/// How a body holds itself, which decides how much room it takes and where its eye is.
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
pub enum Posture {
    #[default]
    Standing,
    /// Low and slow. The server still measures how fast the player really is.
    Sneaking,
    /// Stretched out flat, to swim or to crawl where nobody can stand.
    Swimming,
    /// Upright in the air, at the speed of flight, which also counts under water.
    Flying,
}

impl Posture {
    /// A flat body fits through a gap of one block.
    const FLAT: f64 = 0.6;

    /// Tell how high the eye is above the feet, in blocks.
    pub fn eye_height(self) -> f64 {
        match self {
            Self::Standing | Self::Flying => PlayerPose::EYE_HEIGHT,
            Self::Sneaking => PlayerPose::EYE_HEIGHT - PlayerPose::DIP,
            Self::Swimming => 0.4,
        }
    }

    /// Put the solid body of a player at a proposed feet position.
    pub fn hull(self, feet: DVec3) -> Hull {
        let height = match self {
            Self::Swimming => Self::FLAT,
            _ => PlayerPose::HEIGHT,
        };
        Hull::standing(feet, [PlayerPose::HALF_WIDTH * 2., height])
    }

    /// Build the collision box at a proposed feet position.
    pub fn bounds(self, feet: DVec3) -> Aabb {
        self.hull(feet).bounds()
    }
}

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
pub struct PlayerPose {
    pub position: DVec3,
    pub yaw: f32,
    pub pitch: f32,
    /// A save only knows whether the body lies flat, and its files need not tell.
    #[serde(default)]
    #[builder(default)]
    pub posture: Posture,
}

// Keep client physics, edit reach and server validation in the same f64 world frame.
impl PlayerPose {
    pub const REACH: f64 = 8.;
    // Infer sprinting from accepted batches using the same cadence and speeds as prediction.
    pub const MOVEMENT_HZ: f64 = 60.;
    pub const SPRINT_SPEED: f64 = 5.612;
    pub const WALK_SPEED: f64 = 4.317;
    pub const SNEAK_SPEED: f64 = 1.295;
    /// Upright in water, on the level.
    pub const WADE_SPEED: f64 = 2.2;
    /// Stretched out in water, in any direction.
    pub const SWIM_SPEED: f64 = 3.918;
    pub const GROUND_PROBE: f64 = 0.001;
    pub const FLY_SPEED: f64 = 10.;
    pub const CLIMB_SPEED: f64 = 3.;
    pub const MAX_SPEED: f64 = 2. * Self::FLY_SPEED;
    pub const MOVEMENT_SLACK: f64 = 1.;

    /// Turn around world Y, then pitch around the player's local X axis.
    pub fn rotation(&self) -> DQuat {
        DQuat::from_rotation_y(f64::from(self.yaw))
            * DQuat::from_rotation_x(f64::from(self.pitch))
    }

    /// Aim eye rays and thrown items along the camera's negative Z axis.
    pub fn look(&self) -> DVec3 {
        self.rotation() * DVec3::NEG_Z
    }

    /// Tell whether clients may send this, before anything calculates with it.
    pub fn is_finite(&self) -> bool {
        self.position.is_finite()
            && self.yaw.is_finite()
            && self.pitch.is_finite()
    }

    /// Stand here, but look along a sight that came with a request, unless that is none.
    ///
    /// Moves travel on another channel, so a turn right before a click can still be on its
    /// way. Only the place is what the server knows.
    pub fn turned(self, yaw: f32, pitch: f32) -> Option<Self> {
        let turned = Self { yaw, pitch, ..self };
        turned.is_finite().then_some(turned)
    }

    /// Reach out from the eye in a direction of unit length.
    pub fn ray(&self, dir: DVec3) -> Ray {
        Ray {
            origin: self.eye(),
            dir,
            max_dist: Self::REACH,
        }
    }

    /// Measure to the cell centre in world precision, independent of hit shape.
    pub fn can_reach(&self, pos: BlockPos) -> bool {
        let center = pos.0.as_dvec3() + DVec3::splat(0.5);
        self.eye().distance_squared(center) <= Self::REACH.powi(2)
    }

    pub const HALF_WIDTH: f64 = 0.3;
    pub const HEIGHT: f64 = 1.8;
    pub const EYE_HEIGHT: f64 = 1.62;
    /// How far the eye goes down with a sneaking body, in blocks.
    pub const DIP: f64 = 0.15;
    /// Nobody runs with an animal in both arms, on foot or in flight.
    pub const LADEN: f64 = Self::WALK_SPEED / Self::SPRINT_SPEED;

    /// Tell whether something solid is right below the feet.
    pub fn is_grounded(
        &self,
        boxes: impl Fn(BlockPos, &mut Vec<Aabb>),
    ) -> bool {
        let below = DVec3::NEG_Y * Self::GROUND_PROBE;
        self.hull().sweep(below, boxes).1.y
    }

    /// Tell whether somebody stands upright on the ground with the feet in water, as it takes
    /// to wash a pan. Clients predict by the same rule.
    pub fn stands_in_water(
        &self,
        is_fluid: impl Fn(BlockPos) -> bool,
        boxes: impl Fn(BlockPos, &mut Vec<Aabb>),
    ) -> bool {
        self.posture == Posture::Standing
            && is_fluid(BlockPos::from(self.position))
            && self.is_grounded(boxes)
    }

    /// Fill the room that the body takes where it is, as it is.
    pub fn hull(&self) -> Hull {
        self.posture.hull(self.position)
    }

    /// Build the collision box of the body where it is, as it is.
    pub fn bounds(&self) -> Aabb {
        self.hull().bounds()
    }

    /// Tell whether a body right here could hold on to what is in a cell that it touches.
    ///
    /// The server and the clients share this rule. A client with another one would keep
    /// falling where the server thinks that it hangs.
    pub fn grasps(&self, pos: BlockPos, climb: Climb) -> bool {
        match climb {
            Climb::Frame => true,
            Climb::Line => BlockPos::from(self.position).0.xz() == pos.0.xz(),
        }
    }

    /// Check whether something climbable carries a body, from the inside or from below.
    ///
    /// Such a body is not falling, exactly as if it stood on the ground.
    pub fn is_held(&self, climb: impl Fn(BlockPos) -> Option<Climb>) -> bool {
        let below = DVec3::NEG_Y * Self::GROUND_PROBE;
        self.bounds()
            .translated(below)
            .enters(|pos| climb(pos).is_some_and(|it| self.grasps(pos, it)))
    }

    /// Apply the same exposed fluid surface to server breathing and client fog.
    pub fn eye_underwater(&self, is_fluid: impl Fn(BlockPos) -> bool) -> bool {
        let eye = self.eye();
        let cell = eye.floor().as_ivec3();
        // A second fluid cell above fills the gap over the exposed surface.
        is_fluid(BlockPos(cell))
            && (eye.y
                < f64::from(cell.y) + f64::from(BlockShape::FLUID_SURFACE)
                || is_fluid(BlockPos(cell + IVec3::Y)))
    }

    /// Locate the origin of the view, of targeting and of reach checks.
    pub fn eye(&self) -> DVec3 {
        self.position + DVec3::Y * self.posture.eye_height()
    }
}

/// Carry exactly the pose the server will apply on acceptance.
#[derive(Message, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayerMove(pub PlayerPose);

#[derive(Message, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Correction {
    pub position: DVec3,
}

/// What everybody hears about a player: health, satiety, air, the lethal cause and nutrition.
type Meters = (f32, f32, f32, Option<DamageCause>, Nutrition);

/// Share meters and the lethal cause without server-side hazard timers.
#[derive(Component, Deref, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "Meters", into = "Meters")]
pub struct ReplicatedVitals(pub Vitals);

impl From<ReplicatedVitals> for Meters {
    /// Leave out everything that stays on the server or goes to the owner alone.
    fn from(ReplicatedVitals(it): ReplicatedVitals) -> Self {
        (it.health, it.satiety, it.air, it.dead, it.nutrition)
    }
}

impl From<Meters> for ReplicatedVitals {
    /// Take the meters as they were sent, without rounding them again.
    fn from((health, satiety, air, dead, nutrition): Meters) -> Self {
        Self(
            Vitals::builder()
                .health(health)
                .satiety(satiety)
                .air(air)
                .dead(dead)
                .nutrition(nutrition)
                .build(),
        )
    }
}

impl From<&Vitals> for ReplicatedVitals {
    /// Round to what a meter can show, since hunger alone changes on every tick.
    fn from(vitals: &Vitals) -> Self {
        // Neither a living nor a breathing player may look empty.
        let tenths = |level: f32| (level * 10.).ceil() / 10.;
        Self(
            Vitals::builder()
                .health(tenths(vitals.health))
                // Only a completely full player cannot eat.
                .satiety(vitals.satiety.floor())
                .air(tenths(vitals.air))
                .dead(vitals.dead.clone())
                // The time of the last meal stays on the server.
                .nutrition(vitals.nutrition.floor())
                // Only the owner hears about the warmth, see [`BodyWarmth`].
                .build(),
        )
    }
}

/// Tell one player how warm and how sick the own body is, which nobody else needs to know.
#[derive(
    Message,
    Copy,
    Clone,
    Debug,
    Default,
    PartialEq,
    Serialize,
    Deserialize,
    TypedBuilder,
)]
pub struct BodyWarmth {
    wetness: f32,
    #[builder(default)]
    felt: Option<f32>,
    chill_hours: f64,
    sick_hours: f64,
}

impl From<&Vitals> for BodyWarmth {
    /// Round to what the player can see, since the weather never stands still.
    ///
    /// Rounding down keeps every limit in whole degrees where it is, and does not end the
    /// time that is left before the cold does harm.
    fn from(vitals: &Vitals) -> Self {
        Self::builder()
            .wetness((vitals.wetness * 20.).ceil() / 20.)
            .felt(vitals.felt.map(f32::floor))
            .chill_hours((vitals.chill_hours * 60.).floor() / 60.)
            .sick_hours((vitals.sick_hours * 60.).ceil() / 60.)
            .build()
    }
}

impl BodyWarmth {
    /// Add the private part to the public meters.
    pub fn apply(&self, vitals: &mut Vitals) {
        vitals.wetness = self.wetness;
        vitals.felt = self.felt;
        vitals.chill_hours = self.chill_hours;
        vitals.sick_hours = self.sick_hours;
    }
}

/// Notify only the hit player, independently of public meter updates.
#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hurt {
    pub cause: voxelith_core::DamageCause,
}

/// Request a server-selected spawn only after death.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct Respawn;

/// Get out of bed again. Walking off or a second click on the bed does the same.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct Rise;

/// Tell one player what became of the bed or of the night in it.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub enum BedNotice {
    /// The player lies down, and the night passes as soon as everybody else does.
    Lying,
    /// The player got up or was woken, and no time was skipped.
    Risen,
    /// The night is over.
    Morning,
    /// The bed is the new respawn point, but nobody can sleep by day.
    TooEarly,
    /// The player returned to the world spawn, because the bed is gone.
    Missing,
    /// The same, because there is no room to stand on the bed.
    Blocked,
    /// The same, because the files of the world could not be read around the bed.
    Unreadable,
}

impl BedNotice {
    /// The night passes only after the screen of everybody has turned black for this long.
    pub const FALL_ASLEEP: Duration = Duration::from_secs(2);
}

/// Tell one player that the stroke at this block brings down a whole tree, which only the
/// server recognizes, and how long that takes.
#[derive(Message, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FellingTime {
    pub pos: BlockPos,
    /// Counted from the start of the attempt. Nothing at all where nobody may mine.
    pub seconds: f32,
}

/// Tell one player that the server has ended their work at a station or with a pan.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct WorkStopped {
    /// The number of the press that began it, see [`Hold::press`]. The same hand may already
    /// do the same again.
    pub press: u32,
    /// Somebody stands where the lid of the station would close.
    pub crowded: bool,
}

/// Tell one player everything that they have achieved so far, whenever something is new.
#[derive(
    Message, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct Progress(pub Deeds);

/// Request one instant action without predicting the reward or replacement.
#[derive(
    Message,
    Copy,
    Clone,
    Debug,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    TypedBuilder,
)]
pub struct Interact {
    pub pos: BlockPos,
    /// The server checks that the hand is still wielded before acting.
    pub slot: HeldSlot,
    /// Match the click even for an empty hand, which can harvest or take food.
    #[builder(default)]
    pub expected_item: Option<ItemId>,
    /// The click came with the key for a careful one, and means only a little of it.
    #[builder(default)]
    pub careful: bool,
}

#[derive(
    Message,
    Copy,
    Clone,
    Debug,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    TypedBuilder,
)]
pub struct PlaceBlock {
    /// Where the block goes. A click on a rope names that part, and the server finds the end.
    pub pos: BlockPos,
    /// The side that was clicked, which tells a ladder its wall.
    pub face: Face,
    /// Charge the predicted hand because hotbar selection travels separately.
    pub slot: HeldSlot,
    /// A swap must never redirect a placement to a different block item.
    #[builder(default)]
    pub expected_item: Option<ItemId>,
}

/// Work on the blank in one cell or on the metal on an anvil: choose its shape first, then
/// strike stone off, add clay or swing the hammer.
///
/// One message type for all steps keeps them in order.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct Craft {
    pub pos: BlockPos,
    pub action: CraftAction,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CraftAction {
    /// Name a shape by its finished piece.
    Choose(ItemId),
    /// Do one stroke at the voxel with this X and Z within the block.
    Shape(u8, u8),
    /// Hit the metal on an anvil with the hammer in the main hand.
    Strike(HammerBlow),
}

/// Replace the text on a sign. Text beyond the limits does not even arrive.
#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteSign {
    pub pos: BlockPos,
    pub text: SignText,
}

/// Stab with the weapon in the main hand, along the sight that the server knows.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct Stab;

/// The last target in a tick wins. None cancels the current attempt.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct MiningTarget {
    pub pos: Option<BlockPos>,
    /// Only prospecting picks care about it.
    pub mode: ProspectMode,
}

impl From<Option<BlockPos>> for MiningTarget {
    /// Mine with any tool, or stop.
    fn from(pos: Option<BlockPos>) -> Self {
        let mode = ProspectMode::default();
        Self { pos, mode }
    }
}

/// Begin or end a held action. The last input wins.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub enum HoldUse {
    Start(Hold),
    /// The button went up, which is what shoots an arrow.
    Release,
    /// Something else ended the action, such as a menu or another item in the hand.
    Cancel,
}

/// A targeted hold attempts ignition. Food and thrown weapons have no target.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hold {
    /// Every hold remains bound to this hand for the entire hold.
    pub slot: HeldSlot,
    pub target: Option<BlockPos>,
    /// Counts the presses of a client. The server only sends it back in [`WorkStopped`].
    pub press: u32,
}

#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventoryRequest {
    pub seq: u32,
    pub action: InventoryAction,
    /// The chest on the sender's screen, so no click can reach another one.
    pub chest: Option<BlockPos>,
}

/// Sent directly to the owner, including after a rejected prediction.
#[derive(
    Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TypedBuilder,
)]
pub struct InventorySnapshot {
    /// Last request applied or rejected by the server. Ordered updates may share an ack.
    pub ack: u32,
    pub inventory: Inventory,
    pub mode: GameMode,
    /// Travel with the inventory so one acknowledgement covers both sides of a move.
    #[builder(default)]
    pub chest: Option<ChestView>,
    /// News about a tool that wore down since the last snapshot.
    #[builder(default)]
    pub worn: Option<Wear>,
}

/// The chest its viewer has open.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TypedBuilder,
)]
pub struct ChestView {
    pub pos: BlockPos,
    /// Its definition tells how many of the slots exist, and what to call them.
    pub block: BlockId,
    pub slots: ChestSlots,
    /// How many slots the pot on this fire pit offers, which its block cannot tell.
    #[builder(default)]
    pub pot: Option<u8>,
}

impl ChestView {
    /// Describe the open slots, unless the pack of this client lacks the block.
    pub fn container(&self, blocks: &BlockRegistry) -> Option<Container> {
        let block = || blocks.def(self.block)?.container;
        self.pot.map(Container::pot).or_else(block)
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use super::*;

    /// Positive yaw turns left, and looking straight up is independent of yaw.
    #[test]
    fn look_follows_yaw_and_pitch_from_negative_z() {
        let mut pose = PlayerPose::builder()
            .position(DVec3::ZERO)
            .yaw(0.)
            .pitch(0.)
            .build();
        assert!(pose.look().abs_diff_eq(DVec3::NEG_Z, 1e-7));
        pose.yaw = FRAC_PI_2;
        assert!(pose.look().abs_diff_eq(DVec3::NEG_X, 1e-7));
        pose.pitch = FRAC_PI_2;
        assert!(pose.look().abs_diff_eq(DVec3::Y, 1e-7));
    }

    /// The posture alone decides how tall a body is and where its eye is.
    #[test]
    fn postures_shape_the_body() {
        let feet = DVec3::new(-3.5, 60., 7.25);
        for (posture, height, eye) in [
            (Posture::Standing, 1.8, 1.62),
            (Posture::Sneaking, 1.8, 1.47),
            (Posture::Swimming, 0.6, 0.4),
        ] {
            let pose = PlayerPose::builder()
                .position(feet)
                .yaw(0.)
                .pitch(0.)
                .posture(posture)
                .build();
            let Aabb { min, max } = pose.bounds();
            let size = DVec3::new(0.6, height, 0.6);
            assert!((max - min).abs_diff_eq(size, 1e-9), "{posture:?}");
            assert!((pose.eye().y - feet.y - eye).abs() < 1e-9);
            assert_eq!(pose.ray(DVec3::X).origin, pose.eye());
        }
    }
}
