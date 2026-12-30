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

    /// The text key that names this side, such as `side.north`.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Up => "side.up",
            Self::Down => "side.down",
            Self::North => "side.north",
            Self::South => "side.south",
            Self::East => "side.east",
            Self::West => "side.west",
        }
    }

    /// Return the side on the far end of the block.
    pub const fn opposite(self) -> Self {
        match self {
            Self::Up => Self::Down,
            Self::Down => Self::Up,
            Self::North => Self::South,
            Self::South => Self::North,
            Self::East => Self::West,
            Self::West => Self::East,
        }
    }

    /// Find the side that this one becomes when a block turns from north to `facing`.
    pub fn turned(self, facing: Facing) -> Self {
        let turns = facing as usize;
        let sides = Facing::ALL.map(Self::from);
        sides
            .iter()
            .position(|&side| side == self)
            .and_then(|at| sides.into_iter().cycle().nth(at + turns))
            .unwrap_or(self)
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

/// The way that a block or a player faces, in quarter turns clockwise seen from above.
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
pub enum Facing {
    #[default]
    North,
    East,
    South,
    West,
}

impl Facing {
    pub const ALL: [Self; 4] =
        [Self::North, Self::East, Self::South, Self::West];

    /// Choose the nearest direction for a heading, where zero looks north and positive
    /// angles turn to the left.
    pub fn from_yaw(yaw: f32) -> Self {
        let turns = (-yaw / std::f32::consts::FRAC_PI_2).round();
        match (turns as i32).rem_euclid(4) {
            1 => Self::East,
            2 => Self::South,
            3 => Self::West,
            _ => Self::North,
        }
    }

    /// Name the direction as in the codes of turned blocks.
    pub const fn name(self) -> &'static str {
        match self {
            Self::North => "north",
            Self::East => "east",
            Self::South => "south",
            Self::West => "west",
        }
    }

    /// Return the turn that leads back to the north.
    pub const fn inverse(self) -> Self {
        match self {
            Self::North => Self::North,
            Self::East => Self::West,
            Self::South => Self::South,
            Self::West => Self::East,
        }
    }

    /// Hand every side the value of the side that it was before the turn.
    pub fn turned<T: Clone>(self, faces: &[T; 6]) -> [T; 6] {
        Face::ALL.map(|face| {
            let before = face.turned(self.inverse()) as usize;
            faces.get(before).expect("one value per face").clone()
        })
    }
}

impl From<Facing> for Face {
    /// Name the side of a block that lies in this direction.
    fn from(facing: Facing) -> Self {
        match facing {
            Facing::North => Self::North,
            Facing::East => Self::East,
            Facing::South => Self::South,
            Facing::West => Self::West,
        }
    }
}
