//! Hold two pulleys together with a belt or a chain.
use std::ops::RangeInclusive;

use glam::IVec3;
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use super::{PartKind, PowerPart};
use crate::{BlockId, BlockPos, Content, ItemId, ItemStack, content::Quotable};

/// The land in which parts hang together: its blocks, and the straps on its pulleys.
pub trait PowerLand {
    /// Read a cell, or nothing if it is not in memory.
    fn block(&self, pos: BlockPos) -> Option<BlockId>;

    /// Look at the strap on the pulley in a cell.
    fn strap(&self, _pos: BlockPos) -> Option<Strap> {
        None
    }
}

impl<F: Fn(BlockPos) -> Option<BlockId>> PowerLand for F {
    /// Land without any strap is nothing but its blocks.
    fn block(&self, pos: BlockPos) -> Option<BlockId> {
        self(pos)
    }
}

/// What a pulley remembers of the strap on it. The other one remembers the same the other way
/// round.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Strung<S = ItemStack> {
    /// The way to the other pulley.
    pub way: IVec3,
    /// The pieces that it is made of.
    pub stack: S,
}

impl Strung {
    /// Tell whether this is the same strap as another one, seen from its far end.
    pub fn is_other_end(&self, other: &Self) -> bool {
        other.way == -self.way && other.stack.item == self.stack.item
    }
}

impl<S> Strung<S> {
    /// Tell whether players could have hung this up on a pulley with so many pieces.
    pub fn is_sound(&self, pulley: &PowerPart, pieces: u16) -> bool {
        pulley.kind == PartKind::Pulley
            && Strap::is_way(self.way)
            && self.way.as_vec3().dot(pulley.front.axis()) == 0.
            && pieces == Strap::pieces(self.way)
    }
}

/// A belt or a chain as the shafts feel it, seen from one of its pulleys.
#[derive(
    Clone, Copy, Debug, PartialEq, Serialize, Deserialize, TypedBuilder,
)]
pub struct Strap {
    /// The way to the other pulley.
    pub way: IVec3,
    pub item: ItemId,
    /// The share of the power that gets lost on it.
    pub loss: f32,
    /// The most torque that it passes on, in N·m.
    pub limit: f32,
    /// Whether it slips under more than that, instead of breaking.
    pub slips: bool,
}

/// What a click with some hand does to a pulley.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrapAction {
    /// Hang up so many pieces, as far as the pulley that lies this way.
    Hang { way: IVec3, pieces: u16 },
    /// Take the strap down.
    Take,
    /// Hang up so many new pieces in the place of worn ones.
    Renew { pieces: u16 },
}

/// Why nobody can hang a strap up here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrapStop {
    /// There is one already.
    Taken,
    /// No other pulley is where a strap could go.
    Alone,
    /// The hand does not hold enough for the whole way.
    Short,
}

impl StrapStop {
    /// Name the text that explains it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Taken => "strap.taken",
            Self::Alone => "strap.alone",
            Self::Short => "strap.short",
        }
    }
}

impl Strap {
    /// How far apart two pulleys can be, in blocks from shaft to shaft.
    pub const REACH: RangeInclusive<f32> = 2. ..=8.;
    /// One piece is enough for so many blocks.
    pub const PIECE: f32 = 4.;
    /// So many pieces reach from one end to the other in any case.
    pub const MOST_PIECES: u16 = 2;

    /// Tell how far this is from shaft to shaft.
    pub fn length(way: IVec3) -> f32 {
        way.as_vec3().length()
    }

    /// Tell whether a strap can go this way, whatever is there.
    pub fn is_way(way: IVec3) -> bool {
        // A way from a damaged file could be too long for its own square.
        let most = *Self::REACH.end() as i32;
        let near = way.max_element() <= most && way.min_element() >= -most;
        near && Self::REACH.contains(&Self::length(way))
    }

    /// Count the pieces that it takes for this way.
    #[expect(clippy::cast_sign_loss, reason = "no length is negative")]
    pub fn pieces(way: IVec3) -> u16 {
        (Self::length(way) / Self::PIECE).ceil() as u16
    }

    /// Tell whether this is the same strap as another one, seen from its far end.
    pub fn is_other_end(&self, other: &Self) -> bool {
        other.way == -self.way && other.item == self.item
    }

    /// Name the one of both pulleys that stands for the whole strap, whichever end this is.
    pub fn owner(&self, pos: BlockPos) -> BlockPos {
        if self.way.to_array() > [0; 3] {
            pos
        } else {
            BlockPos(pos.0 + self.way)
        }
    }

    /// Tell whether the line from shaft to shaft goes through a cell between two pulleys.
    pub fn covers(way: IVec3, cell: IVec3) -> bool {
        let [low, high] = [way.min(IVec3::ZERO), way.max(IVec3::ZERO)];
        let between = cell.cmpge(low).all() && cell.cmple(high).all();
        // Twice the distance of the middle of the cell from the line, against the width of the
        // cell across it. Whole numbers find the same cells from both ends.
        let far = || way.cross(cell).abs().max_element() * 2;
        between
            && cell != IVec3::ZERO
            && cell != way
            && far() < way.abs().element_sum()
    }

    /// List the cells between two pulleys, which have to be free: all that the line from
    /// shaft to shaft goes through.
    pub fn path(way: IVec3) -> impl Iterator<Item = IVec3> {
        let [low, high] = [way.min(IVec3::ZERO), way.max(IVec3::ZERO)];
        let cells = (low.x..=high.x).flat_map(move |x| {
            (low.y..=high.y).flat_map(move |y| {
                (low.z..=high.z).map(move |z| IVec3::new(x, y, z))
            })
        });
        cells.filter(move |&cell| Self::covers(way, cell))
    }

    /// Work out what a hand with this stack does to the pulley in a cell, or nothing if it is
    /// not there for that.
    pub fn click(
        held: Option<&ItemStack>,
        pos: BlockPos,
        content: &Content,
        land: &impl PowerLand,
    ) -> Option<Result<StrapAction, StrapStop>> {
        let hangs = land.strap(pos);
        let Some(held) = held else {
            return hangs.map(|_| Ok(StrapAction::Take));
        };
        let kind = content.straps.kind(held.item)?;
        if let Some(old) = hangs {
            let pieces = Self::pieces(old.way);
            let renews = kind.wears.is_some_and(|it| it.1 == old.item);
            return Some(if !renews {
                Err(StrapStop::Taken)
            } else if held.count < pieces {
                Err(StrapStop::Short)
            } else {
                Ok(StrapAction::Renew { pieces })
            });
        }
        let Some(way) = Self::partner(pos, content, land) else {
            return Some(Err(StrapStop::Alone));
        };
        let pieces = Self::pieces(way);
        Some(if held.count < pieces {
            Err(StrapStop::Short)
        } else {
            Ok(StrapAction::Hang { way, pieces })
        })
    }

    /// Find the pulley to which a new strap goes from this one: the nearest one without any
    /// strap, on a parallel shaft and in the same plane, with nothing in between.
    pub fn partner(
        pos: BlockPos,
        content: &Content,
        land: &impl PowerLand,
    ) -> Option<IVec3> {
        let pulley = |at: BlockPos| -> Option<&PowerPart> {
            let part = content.power.part(land.block(at)?)?;
            let free = land.strap(at).is_none();
            (part.kind == PartKind::Pulley && free).then_some(part)
        };
        let axis = pulley(pos)?.front.axis();
        let free = |at: BlockPos| {
            let block = land.block(at);
            let def = block.and_then(|block| content.blocks.def(block));
            block == Some(BlockId::AIR)
                || def.is_some_and(|def| !def.solid && !def.fluid)
        };
        let most = *Self::REACH.end() as i32;
        let across = |unit: IVec3| {
            let turns = unit.as_vec3() != axis;
            if turns { -most..=most } else { 0..=0 }
        };
        let [xs, ys, zs] = [IVec3::X, IVec3::Y, IVec3::Z].map(across);
        let cells = xs.flat_map(|x| {
            let zs = zs.clone();
            let plane = ys.clone();
            plane
                .flat_map(move |y| zs.clone().map(move |z| IVec3::new(x, y, z)))
        });
        let mut ways: Vec<_> = cells
            .filter(|&way| Self::is_way(way))
            .filter(|&way| {
                pulley(BlockPos(pos.0 + way))
                    .is_some_and(|it| it.front.axis() == axis)
            })
            .collect();
        // The place decides between equals, so that both ends of a session agree.
        ways.sort_unstable_by_key(|way| (way.length_squared(), way.to_array()));
        ways.into_iter()
            .find(|&way| Self::path(way).all(|it| free(BlockPos(pos.0 + it))))
    }
}

impl Quotable for Strap {
    /// Tell the rules for all straps.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "least" => (*Self::REACH.start()).into(),
            "most" => (*Self::REACH.end()).into(),
            "piece" => Self::PIECE.into(),
            _ => return None,
        })
    }
}
