use glam::IVec3;
use serde::{Deserialize, Serialize};

/// Runtime identifier assigned by the world's block registry.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BlockId(pub u16);

impl BlockId {
    pub const AIR: Self = Self(0);
}

/// Face order shared by block textures, meshing and picking.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
// Share pack face names with tint lists while preserving binary variant order.
#[serde(rename_all = "lowercase")]
pub enum Face {
    Up,
    Down,
    North,
    South,
    East,
    West,
}

impl Face {
    pub const ALL: [Self; 6] = [
        Self::Up,
        Self::Down,
        Self::North,
        Self::South,
        Self::East,
        Self::West,
    ];

    /// Return the outward step from a block through this face.
    pub const fn normal(self) -> IVec3 {
        match self {
            Self::Up => IVec3::Y,
            Self::Down => IVec3::NEG_Y,
            Self::North => IVec3::NEG_Z,
            Self::South => IVec3::Z,
            Self::East => IVec3::X,
            Self::West => IVec3::NEG_X,
        }
    }

    /// The entry face points against the step across the selected axis.
    pub(crate) const fn entry(axis: usize, step: i32) -> Self {
        match (axis, step) {
            (0, 1) => Self::West,
            (0, _) => Self::East,
            (1, 1) => Self::Down,
            (1, _) => Self::Up,
            (2, 1) => Self::North,
            _ => Self::South,
        }
    }

    /// Store directional shade as an exact percentage for byte-packed vertex lighting.
    pub const fn shade_percent(self) -> u8 {
        match self {
            Self::Up => 100,
            Self::Down => 50,
            Self::North | Self::South => 80,
            Self::East | Self::West => 60,
        }
    }
}
