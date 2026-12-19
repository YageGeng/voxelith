use bevy::{math::DVec3, prelude::*};
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;
use voxelith_core::{Aabb, BlockId, BlockPos, ChunkPos, ChunkStorage};

#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol_version: u32,
    pub player_name: String,
    /// The server caps this request independently for each connection.
    pub view_radius: u32,
}

#[derive(Message, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayerMove {
    pub position: DVec3,
    pub yaw: f32,
    pub pitch: f32,
}

#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct EditBlock {
    pub pos: BlockPos,
    pub action: EditAction,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EditAction {
    Break,
    Place(BlockId),
}

#[derive(
    Message, Clone, Debug, PartialEq, Serialize, Deserialize, TypedBuilder,
)]
pub struct Welcome {
    pub block_codes: Vec<String>,
    pub spawn: DVec3,
    pub view_radius: u32,
    /// Mirror the saved world's horizontal limit even on a remote client.
    pub border: i32,
}

#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rejected {
    pub reason: String,
}

#[derive(Message, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkData {
    pub pos: ChunkPos,
    // ponytail: Keep storage uncompressed until M5 adds network transport.
    // The client must validate it against the session registry before use.
    pub storage: ChunkStorage,
}

#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct ChunkUnload {
    pub pos: ChunkPos,
}

#[derive(
    Message, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct BlockChanged {
    pub pos: BlockPos,
    pub block: BlockId,
}

#[derive(Message, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Correction {
    pub position: DVec3,
}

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

    /// Locate the origin for targeting and reach checks.
    pub fn eye(&self) -> DVec3 {
        self.position + DVec3::Y * Self::EYE_HEIGHT
    }
}
