//! Look at the walls and the door of a furnace that players build around a grate.
use glam::IVec3;
use typed_builder::TypedBuilder;

use crate::{BlockDef, BlockId, BlockPos, BlockRegistry, Face, Facing};

/// One kind of bricks that a furnace can have in its walls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wall {
    pub block: BlockId,
    /// How likely each block breaks in one long firing.
    pub breaks: f32,
    /// What the heat leaves of one that breaks.
    pub cracked: BlockId,
}

/// What is wrong with the furnace around a grate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MasonryFlaw {
    /// No casket stands on the grate.
    Casket,
    /// No side has a door.
    Door,
    /// The door is open.
    Ajar,
    /// There are no bricks here that stand the heat, so many cells from the grate.
    Wall(IVec3),
    /// A part of it is too far away to tell more than that.
    Unknown,
}

/// The plan of such a furnace: which cells belong to it, and which blocks they need.
#[derive(TypedBuilder)]
pub(crate) struct Masonry<'a> {
    /// All walls, with the cells of a door on every side.
    pub(crate) cells: &'a [IVec3],
    /// How far the door is from the grate.
    pub(crate) reach: i32,
    /// The lower half of the door, shut and open, as it looks to the north.
    pub(crate) doors: [BlockId; 2],
    pub(crate) blocks: &'a BlockRegistry,
}

impl MasonryFlaw {
    /// Name the text that explains it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Casket => "retort.casket",
            Self::Door => "retort.door",
            Self::Ajar => "retort.ajar",
            Self::Wall(_) => "retort.wall",
            Self::Unknown => "retort.unknown",
        }
    }
}

impl Wall {
    /// How many kinds of bricks can go into the walls of one furnace.
    pub const GRADES: usize = 4;

    /// Find the kind that a block is of.
    pub fn of(walls: &[Option<Self>], block: BlockId) -> Option<Self> {
        let mut walls = walls.iter().flatten();
        walls.find(|it| it.block == block).copied()
    }
}

impl Masonry<'_> {
    /// How high a door is, whose lower half stands beside the grate.
    const DOOR: i32 = 2;

    /// Tell whether a door on this side of the grate fills a cell.
    pub(crate) fn is_door(at: IVec3, side: IVec3) -> bool {
        at.with_y(0) == side && at.y < Self::DOOR
    }

    /// Read a cell near the grate. Nothing but air lies above the world.
    pub(crate) fn cell(
        grate: BlockPos,
        step: IVec3,
        block: impl Fn(BlockPos) -> Option<BlockId>,
    ) -> Option<BlockId> {
        let pos = BlockPos(grate.0 + step);
        if pos.in_world() {
            block(pos)
        } else {
            Some(BlockId::AIR)
        }
    }

    /// Look for the first thing that is wrong, by the same rule on both ends. An open door comes
    /// last, because it takes nothing but a click.
    ///
    /// Without an answer a part of it is not loaded, and nothing is wrong with the others.
    /// `hidden` tells that this is already so with something inside.
    pub(crate) fn flaw(
        &self,
        mut hidden: bool,
        at: impl Fn(IVec3) -> Option<BlockId>,
        stands: impl Fn(BlockId) -> bool,
    ) -> Option<Result<(), MasonryFlaw>> {
        let Self {
            cells,
            reach,
            doors: [shut, ajar],
            blocks,
        } = *self;
        let sides = Facing::ALL.map(|it| Face::from(it).normal() * reach);
        let door = sides.into_iter().find_map(|side| {
            let door = at(side)?;
            let kind = blocks.kind(door);
            let known = [shut, ajar].contains(&kind);
            known.then_some((side, door, kind == ajar))
        });
        if let Some((side, door, _)) = door {
            let above = blocks.def(door).and_then(BlockDef::partner);
            match at(side + IVec3::Y) {
                Some(upper) if above.is_none_or(|it| it.block != upper) => {
                    return Some(Err(MasonryFlaw::Door));
                },
                Some(_) => {},
                None => hidden = true,
            }
        }
        let uppers = [shut, ajar].map(|it| {
            let half = blocks.def(it).and_then(BlockDef::partner);
            half.map(|it| blocks.kind(it.block))
        });
        // As long as nobody sees one, it can be on any side that shows nothing else.
        let is_hidden_door = |side: IVec3| {
            let above = at(side + IVec3::Y).map(|it| blocks.kind(it));
            at(side).is_none()
                && above.is_none_or(|it| uppers.contains(&Some(it)))
        };
        let mut open = door.is_some_and(|(.., ajar)| ajar);
        if door.is_none() {
            let doors = sides.into_iter().filter(|&it| is_hidden_door(it));
            let doors: Vec<_> = doors.map(|it| at(it + IVec3::Y)).collect();
            // Two upper halves are one too many.
            let mut halves = doors.iter().flatten();
            let half = halves.next().map(|&it| Some(blocks.kind(it)));
            if doors.is_empty() || halves.next().is_some() {
                return Some(Err(MasonryFlaw::Door));
            }
            open = half.is_some_and(|it| it == uppers[1]);
            hidden = true;
        }
        let is_wall = |step: IVec3| match door {
            Some((side, ..)) => !Self::is_door(step, side),
            None => !sides
                .into_iter()
                .any(|side| Self::is_door(step, side) && is_hidden_door(side)),
        };
        for &step in cells.iter().filter(|&&it| is_wall(it)) {
            match at(step) {
                Some(block) if !stands(block) => {
                    return Some(Err(MasonryFlaw::Wall(step)));
                },
                Some(_) => {},
                None => hidden = true,
            }
        }
        match (open, hidden) {
            // It lets the heat out, but nobody can tell whether that is all.
            (true, true) => Some(Err(MasonryFlaw::Unknown)),
            (true, false) => Some(Err(MasonryFlaw::Ajar)),
            (false, true) => None,
            (false, false) => Some(Ok(())),
        }
    }
}
