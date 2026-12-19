use bevy::prelude::*;
use serde::{Deserialize, Serialize};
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
    pub position: Vec3,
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

#[derive(Message, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Welcome {
    pub block_codes: Vec<String>,
    pub spawn: Vec3,
    pub view_radius: u32,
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
    pub position: Vec3,
}

#[derive(Component, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerName(pub String);

#[derive(Component, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayerPose {
    pub position: Vec3,
    pub yaw: f32,
    pub pitch: f32,
}

// Keep client physics, edit reach and server validation in one coordinate frame.
impl PlayerPose {
    pub const HALF_WIDTH: f32 = 0.3;
    pub const HEIGHT: f32 = 1.8;
    pub const EYE_HEIGHT: f32 = 1.62;

    /// Build the collision box at a proposed feet position.
    pub fn bounds_at(feet: Vec3) -> Aabb {
        let extent = Vec3::new(Self::HALF_WIDTH, 0., Self::HALF_WIDTH);
        Aabb {
            min: feet - extent,
            max: feet + extent + Vec3::Y * Self::HEIGHT,
        }
    }

    /// Locate the origin for targeting and reach checks.
    pub fn eye(&self) -> Vec3 {
        self.position + Vec3::Y * Self::EYE_HEIGHT
    }
}
