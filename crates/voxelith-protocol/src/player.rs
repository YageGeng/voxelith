//! Player state, the actions a player requests and the server's answers.
use bevy::{
    math::{DQuat, DVec3},
    prelude::*,
};
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;
use voxelith_core::{
    Aabb, BlockId, BlockPos, BlockRegistry, BlockShape, ChestSlots, Container,
    DamageCause, Deeds, GameMode, HeldSlot, Inventory, InventoryAction, ItemId,
    Nutrition, Ray, SignText, Vitals, Wear,
};

#[derive(Component, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerName(pub String);

#[derive(Component, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayerPose {
    pub position: DVec3,
    pub yaw: f32,
    pub pitch: f32,
}

// Keep client physics, edit reach and server validation in the same f64 world frame.
impl PlayerPose {
    pub const REACH: f64 = 8.;
    // Infer sprinting from accepted batches using the same cadence and speeds as prediction.
    pub const MOVEMENT_HZ: f64 = 60.;
    pub const SPRINT_SPEED: f64 = 8.;
    pub const WALK_SPEED: f64 = 4.3;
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

    /// Build the collision box at a proposed feet position.
    pub fn bounds_at(feet: DVec3) -> Aabb {
        let extent = DVec3::new(Self::HALF_WIDTH, 0., Self::HALF_WIDTH);
        Aabb {
            min: feet - extent,
            max: feet + extent + DVec3::Y * Self::HEIGHT,
        }
    }

    /// Check whether something climbable carries a body, from the inside or from below.
    ///
    /// Such a body is not falling, exactly as if it stood on the ground.
    pub fn is_held(feet: DVec3, climbable: impl Fn(BlockPos) -> bool) -> bool {
        Self::bounds_at(feet - DVec3::Y * Self::GROUND_PROBE).enters(climbable)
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

    /// Locate the origin for targeting and reach checks.
    pub fn eye(&self) -> DVec3 {
        self.position + DVec3::Y * Self::EYE_HEIGHT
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
#[derive(
    Component, Deref, Clone, Copy, Debug, PartialEq, Serialize, Deserialize,
)]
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

impl From<Vitals> for ReplicatedVitals {
    /// Round to what a meter can show, since hunger alone changes on every tick.
    fn from(vitals: Vitals) -> Self {
        // Neither a living nor a breathing player may look empty.
        let tenths = |level: f32| (level * 10.).ceil() / 10.;
        Self(
            Vitals::builder()
                .health(tenths(vitals.health))
                // Only a completely full player cannot eat.
                .satiety(vitals.satiety.floor())
                .air(tenths(vitals.air))
                .dead(vitals.dead)
                // The time of the last meal stays on the server.
                .nutrition(vitals.nutrition.floor())
                // Only the owner hears about the warmth, see [`BodyWarmth`].
                .build(),
        )
    }
}

/// Tell one player how warm the own body is, which nobody else needs to know.
#[derive(
    Message, Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize,
)]
pub struct BodyWarmth {
    wetness: f32,
    felt: Option<f32>,
    chill_hours: f64,
}

impl From<&Vitals> for BodyWarmth {
    /// Round to what the player can see, since the weather never stands still.
    ///
    /// Rounding down keeps every limit in whole degrees where it is, and does not end the
    /// time that is left before the cold does harm.
    fn from(vitals: &Vitals) -> Self {
        Self {
            wetness: (vitals.wetness * 20.).ceil() / 20.,
            felt: vitals.felt.map(f32::floor),
            chill_hours: (vitals.chill_hours * 60.).floor() / 60.,
        }
    }
}

impl BodyWarmth {
    /// Add the private part to the public meters.
    pub fn apply(&self, vitals: &mut Vitals) {
        vitals.wetness = self.wetness;
        vitals.felt = self.felt;
        vitals.chill_hours = self.chill_hours;
    }
}

/// Notify only the hit player, independently of public meter updates.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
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

/// Tell one player that the server has ended their work at a station.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct WorkStopped {
    /// What the player held, because the hand may already do something else.
    pub hold: Hold,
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
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct Interact {
    pub pos: BlockPos,
    /// The server checks that the hand is still wielded before acting.
    pub slot: HeldSlot,
    /// Match the click even for an empty hand, which can harvest or take food.
    pub expected_item: Option<ItemId>,
}

#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct PlaceBlock {
    pub pos: BlockPos,
    /// Charge the predicted hand because hotbar selection travels separately.
    pub slot: HeldSlot,
    /// A swap must never redirect a placement to a different block item.
    pub expected_item: Option<ItemId>,
}

/// Work on the blank in one cell: choose its shape first, then strike stone off or add clay.
///
/// One message type for both steps keeps them in order.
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
pub struct MiningTarget(pub Option<BlockPos>);

/// Start a held action or release it with None. The last input wins.
#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct HoldUse(pub Option<Hold>);

/// A targeted hold attempts ignition. Food and thrown weapons have no target.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hold {
    /// Every hold remains bound to this hand for the entire hold.
    pub slot: HeldSlot,
    pub target: Option<BlockPos>,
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
        let mut pose = PlayerPose {
            position: DVec3::ZERO,
            yaw: 0.,
            pitch: 0.,
        };
        assert!(pose.look().abs_diff_eq(DVec3::NEG_Z, 1e-7));
        pose.yaw = FRAC_PI_2;
        assert!(pose.look().abs_diff_eq(DVec3::NEG_X, 1e-7));
        pose.pitch = FRAC_PI_2;
        assert!(pose.look().abs_diff_eq(DVec3::Y, 1e-7));
    }
}
