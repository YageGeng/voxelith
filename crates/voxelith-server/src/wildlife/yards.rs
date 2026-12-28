//! The land around some feet: how far animals can walk there, and what they find.
use bevy::{math::DVec3, platform::collections::HashSet, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockId, BlockPos, Span, StableBook};

use super::body::{Ground, Tread};
use crate::world::Stamp;

/// The ground that some animals can walk over, and what stands on it.
#[derive(TypedBuilder)]
pub(super) struct Yard {
    /// Where feet can stand, as the animals spread over it, and the same in no order.
    pub(super) floor: Vec<BlockPos>,
    pub(super) cells: HashSet<BlockPos>,
    /// The cells with a way back to where the walk began, if some may have none. Animals drop
    /// farther than they climb, so what is true for one of them can be wrong for another.
    #[builder(default)]
    pub(super) home: Option<HashSet<BlockPos>>,
    /// How high the animals are that can walk there.
    pub(super) tall: i32,
    /// Nothing leads out of here.
    #[builder(default = true)]
    pub(super) closed: bool,
    /// The first cell that is too far away for the walk.
    #[builder(default)]
    exit: Option<BlockPos>,
    /// Some of the land around is not in memory, so nobody can tell what is there.
    #[builder(default)]
    pub(super) cut: bool,
    /// A lake with fresh water that nobody has to carry, frozen or not.
    #[builder(default)]
    pub(super) pond: bool,
    #[builder(default)]
    pub(super) stores: Vec<(BlockPos, BlockId)>,
    /// The terrain on which all of this depends. While that stays the same, nobody has to
    /// look again.
    pub(super) seen: Stamp,
}

impl Yard {
    /// Nobody looks for a trough farther away than this, on the level and up.
    const REACH: IVec3 = IVec3::new(16, 4, 16);
    /// Troughs stand beside the floor.
    pub(super) const TROUGHS: IVec3 = IVec3::new(17, 4, 17);
    /// The most cells within this reach, with some on top of each other.
    const LARGEST: usize = 2048;
    /// Dung covers no more than one cell out of so many.
    pub(super) const CLEAN: usize = 8;

    /// Name the cell that an animal stands in, also on top of something low.
    pub(super) fn cell(feet: DVec3) -> BlockPos {
        BlockPos::from(feet + DVec3::Y * 0.1)
    }

    /// Put a box around some cells, with a margin.
    pub(super) fn bounds(
        cells: impl Iterator<Item = BlockPos>,
        margin: IVec3,
    ) -> Option<Span> {
        let all = cells.map(|at| Span::from(at.0)).reduce(|mut all, cell| {
            all.include(cell.min);
            all
        });
        all.map(|all| all.grown(margin))
    }

    /// Tell whether an animal at this cell would find out the same about ways out of here.
    pub(super) fn answers(&self, at: BlockPos) -> bool {
        self.is_home(at)
            && self.exit.is_none_or(|exit| {
                let away = (exit.0 - at.0).abs();
                away.cmpgt(Self::REACH).any()
                    || self.floor.len() >= Self::LARGEST
            })
    }

    /// Tell whether animals can get from here to a trap. Whoever has found a way out can go
    /// on farther than anybody has looked, but what is not in memory is no way out.
    pub(super) fn is_open_to(&self, trap: BlockPos) -> bool {
        self.leads_to(trap) || !self.closed && !self.cut
    }

    /// Tell whether animals in this yard have something to eat out of.
    pub(super) fn has_trough(&self, stables: &StableBook) -> bool {
        self.stores
            .iter()
            .any(|&(_, block)| stables.is_manger(block))
    }

    /// Tell whether an animal at this cell gets to all the places that the first one does.
    pub(super) fn is_home(&self, at: BlockPos) -> bool {
        self.home.as_ref().unwrap_or(&self.cells).contains(&at)
    }

    /// Tell whether somebody in here gets as far as this cell or right beside it.
    fn leads_to(&self, at: BlockPos) -> bool {
        let sides =
            [IVec3::ZERO, IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];
        sides.into_iter().any(|side| {
            let beside = |dy| BlockPos(at.0 + side + IVec3::Y * dy);
            [-1, 0, 1]
                .map(beside)
                .iter()
                .any(|it| self.cells.contains(it))
        })
    }

    /// Count the cells that are good for something, up to a number.
    pub(super) fn count(
        &self,
        most: usize,
        wanted: impl Fn(BlockPos) -> bool,
    ) -> usize {
        let cells = self.floor.iter().copied();
        cells.filter(|&at| wanted(at)).take(most).count()
    }
}

/// Somebody who walks over the land to find out where that leads.
#[derive(TypedBuilder)]
pub(super) struct Explorer<'a> {
    ground: Ground<'a>,
    stables: &'a StableBook,
    /// Fresh water, open and frozen.
    lake: [BlockId; 2],
    tall: i32,
    /// Goes on when there is a way out, to see everything within reach.
    whole: bool,
}

impl Explorer<'_> {
    /// Spread out from some feet like an animal that explores its surroundings.
    pub(super) fn walk(&self, from: BlockPos) -> Yard {
        let chunks = self.ground.chunks;
        let mut yard = Yard::builder()
            .floor(vec![from])
            .cells(HashSet::from([from]))
            .tall(self.tall)
            .seen(chunks.stamp(std::iter::empty()))
            .build();
        // Every step looks at the cells right around the feet.
        let margin = IVec3::new(1, self.tall.max(Ground::DEEPEST + 1), 1);
        let near = Span::around(from, Yard::REACH + margin);
        // Hardly any land has a lake, and the palettes tell.
        let wet = near.chunks().any(|pos| {
            let cells = chunks.0.get(&pos).map(|chunk| &chunk.cells);
            let mut palette =
                cells.into_iter().flat_map(|it| it.storage.palette());
            palette.any(|id| self.lake.contains(id))
        });
        // Where a step leads depends only on the cell beside, from wherever it comes.
        let mut tried = HashSet::new();
        let mut next = 0;
        let mut uneven = false;
        'walk: while let Some(&feet) = yard.floor.get(next) {
            next += 1;
            // Nests stand on the floor.
            self.note(feet, &mut yard);
            for side in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
                let at = BlockPos(feet.0 + side);
                if !tried.insert(at) {
                    continue;
                }
                self.note(at, &mut yard);
                yard.pond |= wet && !yard.pond && self.is_shore(at);
                let Some(next) = self.ground.next(at, self.tall, false) else {
                    yard.cut |= chunks.block(at).is_none();
                    yard.closed &= !yard.cut;
                    continue;
                };
                let away = (next.0 - from.0).abs();
                if away.cmpgt(Yard::REACH).any()
                    || yard.floor.len() >= Yard::LARGEST
                {
                    yard.closed = false;
                    yard.exit.get_or_insert(next);
                    if !self.whole {
                        break 'walk;
                    }
                } else {
                    // Even a single step can lack the headroom for the way back.
                    uneven |= next != at;
                    if yard.cells.insert(next) {
                        yard.floor.push(next);
                    }
                }
            }
        }
        if uneven {
            yard.home = Some(self.way_back(&yard, from));
        }
        let floor = yard.floor.iter().copied();
        if let Some(all) = Yard::bounds(floor, margin) {
            yard.seen = chunks.stamp(all.chunks());
        }
        yard
    }

    /// Find the cells from which animals get back to where a walk began.
    fn way_back(&self, yard: &Yard, from: BlockPos) -> HashSet<BlockPos> {
        let mut home = HashSet::from([from]);
        let mut next = vec![from];
        while let Some(to) = next.pop() {
            let sides = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];
            for (side, y) in sides
                .into_iter()
                .flat_map(|side| (-1..=Ground::DEEPEST).map(move |y| (side, y)))
            {
                let at = BlockPos(to.0 + side + IVec3::Y * y);
                let step = BlockPos(to.0.with_y(at.0.y));
                if yard.cells.contains(&at)
                    && !home.contains(&at)
                    && self.ground.next(step, self.tall, false) == Some(to)
                {
                    home.insert(at);
                    next.push(at);
                }
            }
        }
        home
    }

    /// Remember a trough or a nest.
    fn note(&self, at: BlockPos, yard: &mut Yard) {
        let block = self.ground.chunks.block(at);
        if let Some(block) = block.filter(|&id| id != BlockId::AIR)
            && self.stables.at(block).next().is_some()
            && !yard.stores.contains(&(at, block))
        {
            yard.stores.push((at, block));
        }
    }

    /// Tell whether a step to this cell would lead into a lake or onto its ice. That is the
    /// same water in summer and in winter.
    fn is_shore(&self, at: BlockPos) -> bool {
        for down in 0..=Ground::DEEPEST + 1 {
            let at = BlockPos(at.0 - IVec3::Y * down);
            let block = self.ground.chunks.block(at);
            if block.is_some_and(|id| self.lake.contains(&id)) {
                return true;
            }
            if self.ground.tread(at) != Some(Tread::Open) {
                return false;
            }
        }
        false
    }
}
