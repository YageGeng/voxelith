//! Hold what a system has dug so far, take pieces back, and find ways through it.
use glam::{DVec3, IVec2, IVec3, Vec3Swizzles};
use typed_builder::TypedBuilder;
use voxelith_core::BlockPos;

use super::{grid::Grid, rock::Rock, shapes::Dig};
use crate::caves::Hollow;

/// The hollows of a system in the making.
#[derive(TypedBuilder)]
pub(super) struct Dug {
    /// The hollows of each line, the lowest first.
    lines: Grid<Box<[Vec<Hollow>]>>,
    /// The lines that changed since the last mark, as they were before, in order.
    #[builder(default)]
    changes: Vec<(IVec2, Vec<Hollow>)>,
    /// The floors of each line that the search has reached, one bit for each. All of them are
    /// back at zero after it.
    seen: Grid<Box<[u64]>>,
    /// The feet of the search in the order of their distance, each with the step before it.
    #[builder(default)]
    trail: Vec<(IVec3, usize)>,
}

impl Dug {
    /// Feet and head, and one more cell to step up.
    pub(super) const HEADROOM: i32 = 3;
    const SIDES: [IVec2; 4] = [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y];
    /// The bit of the natural ground. No line has room for so many hollows.
    const GROUND: usize = 63;

    /// Start with solid rock in a square.
    pub(super) fn new(square: IVec2, spacing: i32) -> Self {
        Self::builder()
            .lines(Grid::new(square, spacing))
            .seen(Grid::new(square, spacing))
            .build()
    }

    /// Fill up everything.
    pub(super) fn clear(&mut self) {
        self.lines.clear();
        self.changes.clear();
    }

    /// List all lines with any hollow, tile by tile.
    pub(super) fn iter(&self) -> impl Iterator<Item = (IVec2, &[Hollow])> {
        let lines = self
            .lines
            .iter()
            .flat_map(|(tile, lines)| tile.area().cells().zip(lines));
        // Whatever was filled up again leaves lines without any.
        lines
            .filter(|(_, line)| !line.is_empty())
            .map(|(p, line)| (p, &**line))
    }

    /// List the hollows of one line, the lowest first.
    pub(super) fn at(&self, p: IVec2) -> &[Hollow] {
        self.lines.line(p).map_or(&[], |line| line)
    }

    /// Tell whether a new hollow keeps a floor and a wall away from all others.
    pub(super) fn is_apart(&self, p: IVec2, new: Hollow) -> bool {
        Self::SIDES.into_iter().chain([IVec2::ZERO]).all(|side| {
            self.at(p + side)
                .iter()
                .all(|old| old.end < new.start - 1 || new.end + 1 < old.start)
        })
    }

    /// Make a checked piece part of the system.
    pub(super) fn commit(&mut self, dig: &Dig) {
        for (p, mut new) in dig.iter() {
            let line = self.lines.line_mut(p);
            self.changes.push((p, line.clone()));
            line.retain(|old| {
                let apart = old.end < new.start || new.end < old.start;
                if !apart {
                    new.start = new.start.min(old.start);
                    new.end = new.end.max(old.end);
                    new.open |= old.open;
                }
                apart
            });
            line.push(new);
            line.sort_unstable_by_key(|it| it.start);
        }
    }

    /// Remember this state for [`Self::restore`].
    pub(super) fn mark(&mut self) {
        self.changes.clear();
    }

    /// Fill up everything that was dug since the last mark.
    pub(super) fn restore(&mut self) {
        for (p, old) in self.changes.drain(..).rev() {
            *self.lines.line_mut(p) = old;
        }
    }

    /// Find the cell for feet on the floor of a hall.
    pub(super) fn floor_at(&self, center: DVec3) -> Option<BlockPos> {
        let p = center.xz().floor().as_ivec2();
        let y = center.y.round() as i32;
        let mut line = self.at(p).iter();
        let hollow = line.find(|it| (it.start..it.end).contains(&y))?;
        Some(BlockPos(IVec3::new(p.x, hollow.start, p.y)))
    }

    /// Tell whether somebody can walk from one place to another and back.
    pub(super) fn is_connected(
        &mut self,
        rock: &mut Rock<'_>,
        from: BlockPos,
        to: BlockPos,
    ) -> bool {
        self.search(rock, from, to).is_some()
    }

    /// Find the shortest way for walking that leads there and back.
    pub(super) fn walk(
        &mut self,
        rock: &mut Rock<'_>,
        from: BlockPos,
        to: BlockPos,
    ) -> Option<Box<[BlockPos]>> {
        let last = self.search(rock, from, to)?;
        // The first step is its own predecessor.
        let back = |&step: &usize| {
            let &(_, before) = self.trail.get(step)?;
            (before != step).then_some(before)
        };
        let steps = std::iter::successors(Some(last), back);
        let feet = steps.filter_map(|step| self.trail.get(step));
        let mut way: Vec<_> = feet.map(|&(at, _)| BlockPos(at)).collect();
        way.reverse();
        Some(way.into())
    }

    /// Look around from one place until the other is found, and number its step on the trail.
    ///
    /// It takes one step up or down at a time, has room for a head on top of each step, and is
    /// never narrower than two cells below the ground.
    fn search(
        &mut self,
        rock: &mut Rock<'_>,
        from: BlockPos,
        to: BlockPos,
    ) -> Option<usize> {
        self.trail.clear();
        self.trail.push((from.0, 0));
        let mut step = 0;
        let found = loop {
            let Some(&(at, _)) = self.trail.get(step) else {
                break None;
            };
            if at == to.0 {
                break Some(step);
            }
            for side in Self::SIDES {
                let p = at.xz() + side;
                let ground = self.ground(rock, p, from);
                let floors = (0..).zip(self.at(p)).filter(|(_, it)| {
                    it.open || it.end - it.start >= Self::HEADROOM
                });
                let floors = floors.map(|(bit, it)| (bit, it.start));
                let mut new = [None; 2];
                let near = floors
                    .chain(ground.map(|y| (Self::GROUND, y)))
                    .filter(|(_, y)| (y - at.y).abs() <= 1);
                // The hollows of a line lie farther apart, so only the ground can be a second one.
                for (place, floor) in new.iter_mut().zip(near) {
                    *place = Some(floor);
                }
                for (bit, y) in new.into_iter().flatten() {
                    let next = IVec3::new(p.x, y, p.y);
                    let bit = 1_u64 << bit;
                    if self.seen.line(p).is_some_and(|seen| seen & bit != 0)
                        || !self.is_roomy(next)
                    {
                        continue;
                    }
                    *self.seen.line_mut(p) |= bit;
                    self.trail.push((next, step));
                }
            }
            step += 1;
        };
        for (at, _) in &self.trail {
            *self.seen.line_mut(at.xz()) = 0;
        }
        found
    }

    /// Find the natural ground of one line, which counts as a floor right around the start.
    fn ground(
        &self,
        rock: &mut Rock<'_>,
        p: IVec2,
        start: BlockPos,
    ) -> Option<i32> {
        const OUTSIDE: i32 = 4;
        let near = (p - start.0.xz()).abs().max_element() <= OUTSIDE;
        if !near || self.at(p).iter().any(|it| it.open) {
            return None;
        }
        let ground = rock.natural(p) + 1;
        ((ground - start.0.y).abs() <= OUTSIDE).then_some(ground)
    }

    /// Tell whether feet and head find a square of two by two cells around this one.
    fn is_roomy(&self, feet: IVec3) -> bool {
        let free = |p: IVec2| {
            self.at(p).iter().any(|it| {
                it.start <= feet.y + 1
                    && (it.open || it.end >= feet.y + Self::HEADROOM)
            })
        };
        let p = feet.xz();
        // Below the sky there is room to all sides.
        let line = self.at(p);
        line.is_empty()
            || line.iter().any(|it| it.open)
            || (0..4).any(|quarter| {
                let corner =
                    IVec2::new(1 - (quarter & 2), 1 - (quarter & 1) * 2);
                [corner, corner.with_x(0), corner.with_y(0)]
                    .into_iter()
                    .all(|side| free(p + side))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{area::IRect, tests::Bundled};

    impl Dug {
        /// Dig one box out of the rock.
        fn cut(&mut self, area: IRect, start: i32, end: i32) {
            let mut dig = Dig::new(area);
            for p in area.cells() {
                *dig.line(p).unwrap() = Hollow {
                    start,
                    end,
                    open: false,
                };
            }
            self.commit(&dig);
        }

        /// List everything that is dug.
        fn all(&self) -> Vec<(IVec2, Vec<Hollow>)> {
            self.iter().map(|(p, line)| (p, line.to_vec())).collect()
        }
    }

    /// Whatever is dug after a mark goes away without a trace, also where it ran into older
    /// hollows or into itself. Everything else stays, and one can walk there as before.
    #[test]
    fn failed_pieces_leave_no_trace() {
        let pack = Bundled::load();
        let world = pack.world(1);
        let mut rock = Rock::new(&world, IVec2::ZERO, 8);
        let mut dug = Dug::new(IVec2::ZERO, 8);
        let area = |x, width| IRect {
            min: IVec2::new(x, 60),
            max: IVec2::new(x + width, 63),
        };
        dug.cut(area(40, 20), 50, 54);
        let [from, to] = [41, 59].map(|x| BlockPos(IVec3::new(x, 50, 61)));
        let way = dug.walk(&mut rock, from, to).expect("a level way");
        assert_eq!(way.len(), 19);
        assert_eq!((way[0], way[18]), (from, to));
        let before = dug.all();
        dug.mark();
        // A pit in the middle, which nobody can cross, and something new beside it.
        dug.cut(area(48, 4), 40, 52);
        dug.cut(area(50, 4), 44, 50);
        dug.cut(area(80, 3), 44, 50);
        assert!(!dug.is_connected(&mut rock, from, to));
        assert_ne!(dug.all(), before);
        dug.restore();
        assert_eq!(dug.all(), before);
        assert_eq!(dug.walk(&mut rock, from, to), Some(way));
        // One mark serves only once.
        dug.restore();
        assert_eq!(dug.all(), before);
    }

    /// A step of one block is no obstacle, but two are, and so is a way of a single cell.
    #[test]
    fn ways_need_low_steps_and_some_room() {
        let pack = Bundled::load();
        let world = pack.world(1);
        let mut rock = Rock::new(&world, IVec2::ZERO, 8);
        for (rise, width, leads) in
            [(0, 1, true), (1, 1, true), (2, 1, false), (0, 0, false)]
        {
            let mut dug = Dug::new(IVec2::ZERO, 8);
            let part = |x| IRect {
                min: IVec2::new(x, 60),
                max: IVec2::new(x + 9, 60 + width),
            };
            dug.cut(part(40), 50, 56);
            dug.cut(part(50), 50 + rise, 56 + rise);
            let [from, to] = [(41, 50), (58, 50 + rise)]
                .map(|(x, y)| BlockPos(IVec3::new(x, y, 60)));
            let there = dug.is_connected(&mut rock, from, to);
            let back = dug.is_connected(&mut rock, to, from);
            assert_eq!([there, back], [leads; 2], "{rise}, {width}");
        }
    }
}
