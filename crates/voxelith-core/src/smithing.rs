//! Hammer an ingot into another shape on an anvil, by the same rules on both ends.
use std::time::Duration;

use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    Bar, Billet, BlockId, BlockPos, BlockRole, Content, Face, Facing, HeldSlot,
    Inventory, ItemId, ItemStack, Load, Metal, Ray, ShapeBox, ToolKind,
    VoxelLayer,
};

/// What a hammer does to the metal under it.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize,
)]
pub enum HammerMode {
    /// Press the top of a small area down, so that its metal flows to the sides.
    #[default]
    Flatten,
    /// Move one voxel ahead, together with what is in its way.
    Push,
    /// Cut one voxel off for good.
    Split,
}

impl HammerMode {
    pub const ALL: [Self; 3] = [Self::Flatten, Self::Push, Self::Split];

    /// Go on to the next way to use the hammer, and from the last one back to the first.
    pub fn next(self) -> Self {
        match self {
            Self::Flatten => Self::Push,
            Self::Push => Self::Split,
            Self::Split => Self::Flatten,
        }
    }
}

/// One blow of a hammer on the metal on an anvil.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HammerBlow {
    /// The aimed column of voxels, by its X within the cell and its row on the anvil.
    pub at: (u8, u8),
    pub mode: HammerMode,
    /// Where [`HammerMode::Push`] moves the metal.
    pub way: Facing,
}

impl HammerBlow {
    /// The shortest time between two blows of one player, as long as a strike with a stone.
    pub const INTERVAL: Duration = Duration::from_millis(300);
}

/// A shape that a hammer can make of one ingot of some metal.
#[derive(Clone, Debug, PartialEq, Eq, TypedBuilder)]
pub struct Smithing {
    /// The ingot, which names the metal.
    pub metal: ItemId,
    pub output: ItemId,
    /// How many finished pieces come of one ingot.
    pub count: u16,
    /// Every voxel of the finished piece.
    pub goal: Bar,
}

impl Bar {
    /// An ingot that nobody has struck, seven voxels long, three wide and two high.
    pub const WHOLE: Self = {
        const ROW: u16 = 0x0fe0;
        Self([[0; Bar::ROWS], [0, 0, 0, ROW, ROW, ROW, 0, 0]])
    };

    /// Count the voxels on top of each other in one column. There are none beyond the edge.
    pub fn height(&self, (x, z): (u8, u8)) -> u8 {
        let [low, high] = self.0.each_ref().map(|rows| {
            let row = rows.get(usize::from(z)).copied().unwrap_or_default();
            u8::from(x < VoxelLayer::SIZE && row >> x & 1 != 0)
        });
        low + 2 * high
    }

    /// Visit all columns of the working face, row by row.
    pub fn columns() -> impl Iterator<Item = (u8, u8)> {
        (0..Self::ROWS as u8)
            .flat_map(|z| (0..VoxelLayer::SIZE).map(move |x| (x, z)))
    }

    /// Give a column another height.
    fn set_height(&mut self, (x, z): (u8, u8), height: u8) {
        for (digit, rows) in (0..).zip(&mut self.0) {
            let row = rows.get_mut(usize::from(z)).expect("on the anvil");
            *row = *row & !(1 << x) | u16::from(height >> digit & 1) << x;
        }
    }

    /// Bound all of the metal, above the working face at this height in pixels.
    pub fn bounds(&self, face: u8) -> Option<ShapeBox> {
        let filled = Self::columns().filter(|&at| self.height(at) > 0);
        filled
            .map(|at| ShapeBox {
                max: Self::voxel(face, at, self.height(at)).max,
                ..Self::voxel(face, at, 1)
            })
            .reduce(ShapeBox::union)
    }

    /// Place the voxel that makes a column this high within the cell of the anvil.
    pub fn voxel(face: u8, (x, z): (u8, u8), height: u8) -> ShapeBox {
        ShapeBox::from([x, face + height - 1, z + Self::FIRST as u8])
    }

    /// Find the column whose metal a ray hits first, on an anvil in this cell.
    pub fn aimed(
        &self,
        face: u8,
        ray: &Ray,
        pos: BlockPos,
    ) -> Option<(u8, u8)> {
        let filled = Self::columns().filter(|&at| self.height(at) > 0);
        let hits = filled.filter_map(|at| {
            let column = ShapeBox {
                max: Self::voxel(face, at, self.height(at)).max,
                ..Self::voxel(face, at, 1)
            };
            let entry = ray.enter(&column.to_aabb(pos))?;
            Some((entry.distance_squared(ray.origin), at))
        });
        let nearest = hits.min_by(|(a, _), (b, _)| a.total_cmp(b));
        nearest.map(|(_, at)| at)
    }
}

/// The metal on an anvil in the middle of one blow, next to what it has to become.
struct Forging<'a> {
    now: Bar,
    goal: &'a Bar,
}

impl Forging<'_> {
    /// How far metal flows from where it is pressed down.
    const FLOW: i32 = 3;
    /// How many voxels one push moves at most.
    const TRAIN: i32 = 3;

    /// Tell whether the highest voxel of a column has to go somewhere else.
    fn spare(&self, at: (u8, u8)) -> bool {
        self.now.height(at) > self.goal.height(at)
    }

    /// Tell whether a column still needs metal.
    fn lacks(&self, at: (u8, u8)) -> bool {
        self.now.height(at) < self.goal.height(at)
    }

    /// Move the highest voxel of one column on top of another one.
    fn shift(&mut self, from: (u8, u8), to: (u8, u8)) {
        let [low, high] = [from, to].map(|at| self.now.height(at));
        self.now.set_height(from, low - 1);
        self.now.set_height(to, high + 1);
    }

    /// Measure the squared distance between two columns.
    fn distance(a: (u8, u8), b: (u8, u8)) -> u32 {
        let [x, z] = [(a.0, b.0), (a.1, b.1)]
            .map(|(a, b)| u32::from(a.abs_diff(b)).pow(2));
        x + z
    }

    /// Mark every column that still needs metal, row by row.
    fn open(&self) -> [u16; Bar::ROWS] {
        let mut open = [0; Bar::ROWS];
        let [[low, high], [less, more]] = [&self.now.0, &self.goal.0];
        let now = low.iter().zip(high);
        let goal = less.iter().zip(more);
        for (row, ((low, high), (less, more))) in
            open.iter_mut().zip(now.zip(goal))
        {
            // The high digits decide, and the low ones only where those are alike.
            *row = more & !high | !(more ^ high) & less & !low;
        }
        open
    }

    /// Measure how far a column is from the nearest of these, if there is any.
    ///
    /// One blow asks this for hundreds of columns, so it looks at whole rows at once.
    fn gap(open: &[u16; Bar::ROWS], (x, z): (u8, u8)) -> Option<u32> {
        let rows = (0..).zip(open).filter(|(_, row)| **row != 0);
        rows.map(|(row, &open)| {
            // Both ways count from the column itself, and an empty way is longer than a row.
            let east = (open >> x).trailing_zeros();
            let west = (open << (VoxelLayer::SIZE - 1 - x)).leading_zeros();
            Self::distance((0, z), (east.min(west) as u8, row))
        })
        .min()
    }

    /// Press down the highest layer that has no place around the aimed column.
    ///
    /// Each voxel flows to the nearest column that needs one. If none is in reach, it comes
    /// closer to the next one. Metal that already is where it belongs resists, and nothing
    /// ever flows uphill.
    fn flatten(&mut self, (x, z): (u8, u8)) -> Option<()> {
        let area = |at: (u8, u8), reach: i32, center: (u8, u8)| {
            i32::from(at.0.abs_diff(center.0)) <= reach
                && i32::from(at.1.abs_diff(center.1)) <= reach
        };
        let struck: Vec<_> = Bar::columns()
            .filter(|&at| area(at, 1, (x, z)) && self.spare(at))
            .collect();
        let top = struck.iter().map(|&at| self.now.height(at)).max()?;
        // The lowest layer has nowhere to go but sideways.
        if top < 2 {
            return None;
        }
        let mut flows = None;
        for from in struck {
            if self.now.height(from) != top {
                continue;
            }
            let open = self.open();
            let Some(gap) = Self::gap(&open, from) else {
                break;
            };
            let to = Bar::columns()
                .filter(|&to| {
                    area(to, Self::FLOW, from) && self.now.height(to) < top
                })
                .filter_map(|to| {
                    let left = Self::gap(&open, to)?;
                    // Metal on top of the piece is easier to move than beside it.
                    let beside = self.goal.height(to) == 0;
                    let far = Self::distance(from, to);
                    (left < gap).then_some(((left, beside, far), to))
                })
                .min();
            if let Some((_, to)) = to {
                self.shift(from, to);
                flows = Some(());
            }
        }
        flows
    }

    /// Push the highest voxel of the aimed column one step ahead.
    ///
    /// Whatever is in its way goes along, which leaves everything as if the voxel had taken
    /// the first free place behind it. Metal goes up only where it is needed or where nothing
    /// else gives way.
    fn push(&mut self, from: (u8, u8), way: Facing) -> Option<()> {
        if !self.spare(from) {
            return None;
        }
        let step = Face::from(way).normal();
        let ahead = |steps: i32| {
            let x = u8::try_from(i32::from(from.0) + step.x * steps).ok()?;
            let z = u8::try_from(i32::from(from.1) + step.z * steps).ok()?;
            let inside = x < VoxelLayer::SIZE && usize::from(z) < Bar::ROWS;
            inside.then_some((x, z))
        };
        let height = self.now.height(from);
        let free = (1..=Self::TRAIN)
            .map_while(ahead)
            .find(|&to| self.lacks(to) || self.now.height(to) < height);
        let climb = || {
            let next = ahead(1)?;
            let high = self.now.height(next);
            (high == height && usize::from(high) < Bar::HEIGHT).then_some(next)
        };
        let to = free.or_else(climb)?;
        self.shift(from, to);
        Some(())
    }

    /// Cut the highest voxel of the aimed column off, unless the piece needs every one.
    fn split(&mut self, at: (u8, u8)) -> Option<()> {
        if !self.spare(at) || self.now.count() <= self.goal.count() {
            return None;
        }
        self.now.set_height(at, self.now.height(at) - 1);
        Some(())
    }
}

impl Smithing {
    /// Do one blow, or nothing where it would not help.
    ///
    /// The hammer has to come down on metal, which no place beside the anvil has. Every voxel
    /// that already has its place resists, and the piece never loses one that it needs. So
    /// nobody can spoil the work, however careless the blows are.
    pub fn strike(&self, bar: Bar, blow: HammerBlow) -> Option<Bar> {
        if bar.height(blow.at) == 0 {
            return None;
        }
        let goal = &self.goal;
        let mut work = Forging { now: bar, goal };
        match blow.mode {
            HammerMode::Flatten => work.flatten(blow.at)?,
            HammerMode::Push => work.push(blow.at, blow.way)?,
            HammerMode::Split => work.split(blow.at)?,
        }
        Some(work.now)
    }

    /// Bound what a blow is about on an anvil whose face is this high: the metal under the
    /// hammer, or the way of what moves.
    pub fn stroke(
        face: u8,
        blow: HammerBlow,
        before: &Bar,
        after: &Bar,
    ) -> Option<ShapeBox> {
        let (x, z) = blow.at;
        let near =
            |at: (u8, u8)| at.0.abs_diff(x) <= 1 && at.1.abs_diff(z) <= 1;
        let touched = Bar::columns().filter(|&at| {
            let [old, new] = [before, after].map(|bar| bar.height(at));
            match blow.mode {
                HammerMode::Flatten => near(at) && old > 0,
                HammerMode::Push | HammerMode::Split => old != new,
            }
        });
        touched
            .map(|at| {
                let height = before.height(at).max(after.height(at));
                Bar::voxel(face, at, height)
            })
            .reduce(ShapeBox::union)
    }

    /// Lay a new ingot down for this shape.
    pub fn start(&self) -> Billet<ItemId> {
        Billet::builder()
            .output(self.output)
            .bar(Bar::WHOLE)
            .split(0)
            .struck(false)
            .build()
    }

    /// Check that a blow can still finish this shape. The metal may be out of an old save, and
    /// another pack may have made it the very shape that no blow leads to any more.
    pub fn fits(&self, billet: &Billet<ItemId>) -> bool {
        billet.bar.count() >= self.goal.count() && billet.bar != self.goal
    }

    /// Count the voxels that are still missing, and those that nobody needs.
    pub fn left(&self, bar: &Bar) -> (u32, u32) {
        let goal = &self.goal;
        let work = Forging { now: *bar, goal };
        let missing = Bar::columns()
            .filter(|&at| work.lacks(at))
            .map(|at| u32::from(goal.height(at)) - u32::from(bar.height(at)));
        (missing.sum(), bar.count().saturating_sub(goal.count()))
    }
}

/// Something that lies on an anvil, or could lie there.
#[derive(Clone, Copy, Debug)]
pub struct Workpiece<'a> {
    pub metal: &'a Metal,
    /// What the metal is until it is finished.
    pub billet: ItemId,
    /// Nothing before the choice of a shape.
    pub shape: Option<(&'a Smithing, Billet<ItemId>)>,
}

impl Workpiece<'_> {
    /// Tell whether players can still choose, which ends with the first blow.
    pub fn is_open(&self) -> bool {
        self.shape.is_none_or(|(_, billet)| !billet.struck)
    }

    /// See the metal as it lies there. An ingot already looks like the blank that it becomes.
    pub fn bar(&self) -> Bar {
        self.shape.map_or(Bar::WHOLE, |(_, billet)| billet.bar)
    }
}

impl Content {
    /// Recognize an ingot or a piece in work, which nothing else can become on an anvil.
    pub fn workpiece(&self, stack: &ItemStack) -> Option<Workpiece<'_>> {
        let metal = self.metals.of_piece(stack.item)?;
        let billet = metal.billet?;
        if stack.item != billet {
            let shape = None;
            return Some(Workpiece {
                metal,
                billet,
                shape,
            });
        }
        // A pack can have lost the shape since somebody began with it. Then it starts anew.
        let shape = match stack.load {
            Some(Load::Billet(billet)) => self
                .smithing
                .get(metal.ingot, billet.output)
                .filter(|shape| shape.fits(&billet))
                .map(|shape| (shape, billet)),
            _ => None,
        };
        Some(Workpiece {
            metal,
            billet,
            shape,
        })
    }
}

impl Metal {
    /// Tell whether a hammer still moves a piece of this metal at a world hour.
    pub fn is_soft(&self, stack: &ItemStack, hours: f64) -> bool {
        let enough = f64::from(self.forges());
        stack.degrees(hours) >= enough
    }

    /// Tell whether an anvil or a hammer of this tier is hard enough for it.
    pub(crate) fn yields_to(&self, tier: u8) -> bool {
        tier >= self.anvil
    }
}

/// What players can do at an anvil depends on this, for the server and for the clients.
#[derive(Clone, Copy, Debug, TypedBuilder)]
pub struct AnvilView<'a> {
    content: &'a Content,
    pub tier: u8,
    /// How high its working face is, in pixels.
    pub face: u8,
    /// Whatever lies on it.
    #[builder(default)]
    pub metal: Option<ItemStack>,
}

/// What a click with the main hand does at an anvil.
#[derive(Clone, Copy, Debug)]
pub enum AnvilAction<'a> {
    /// Lay this piece out of the hand on the anvil.
    Lay(Workpiece<'a>),
    /// Take what lies there into the empty hand.
    Take,
}

/// Why nobody can work on an anvil here and now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnvilStop {
    /// Nothing lies there.
    Empty,
    /// There is metal on it already.
    Taken,
    /// No hammer makes anything of what lies there.
    Useless,
    /// This metal takes a harder anvil.
    Soft,
    /// It is too hot to touch without tongs.
    Tongs,
    /// Nobody has chosen what becomes of it.
    Shape,
    /// It takes a hammer of this tier in the main hand.
    Hammer(u8),
    /// No hammer moves it any more.
    Cold,
}

/// A piece in work together with its metal and what it has to become.
pub type Forgework<'a> = (&'a Metal, &'a Smithing, Billet<ItemId>);

impl AnvilStop {
    /// Name the text that explains it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Empty => "anvil.use",
            Self::Taken => "mend.taken",
            Self::Useless => "anvil.take",
            Self::Soft => "anvil.soft",
            Self::Tongs => "anvil.tongs",
            Self::Shape => "knapping.choose",
            Self::Hammer(_) => "hammer.needed",
            Self::Cold => "smithing.cold",
        }
    }
}

impl Content {
    /// Look at a block as an anvil with this on it, if it is one.
    pub fn anvil(
        &self,
        block: BlockId,
        metal: Option<ItemStack>,
    ) -> Option<AnvilView<'_>> {
        // Whatever a player cannot use as an anvil is none, or the wrong rules would guard it.
        if self.role(block) != BlockRole::Anvil {
            return None;
        }
        let def = self.blocks.def(block)?;
        Some(
            AnvilView::builder()
                .content(self)
                .tier(def.anvil()?)
                .face(def.working_face())
                .metal(metal)
                .build(),
        )
    }
}

impl<'a> AnvilView<'a> {
    /// Recognize the metal on an anvil that can take its blows.
    pub fn piece(&self) -> Result<Workpiece<'a>, AnvilStop> {
        let stack = self.metal.ok_or(AnvilStop::Empty)?;
        let piece = self.content.workpiece(&stack);
        let piece = piece.ok_or(AnvilStop::Useless)?;
        if !piece.metal.yields_to(self.tier) {
            return Err(AnvilStop::Soft);
        }
        Ok(piece)
    }

    /// Find what the hammer in the main hand is there for, however cold the metal is.
    pub fn in_work(
        &self,
        bags: &Inventory,
    ) -> Result<Forgework<'a>, AnvilStop> {
        let Workpiece { metal, shape, .. } = self.piece()?;
        let (shape, billet) = shape.ok_or(AnvilStop::Shape)?;
        if !bags.can_forge(bags.main_hand(), self.content, metal) {
            return Err(AnvilStop::Hammer(metal.anvil));
        }
        Ok((metal, shape, billet))
    }

    /// Decide whether the hammer in the main hand moves the metal at this world hour, by the
    /// same rule on both ends. Only the shape knows whether a blow helps.
    pub fn struck_by(
        &self,
        bags: &Inventory,
        hours: f64,
    ) -> Result<Forgework<'a>, AnvilStop> {
        let work = self.in_work(bags)?;
        let soft = |stack: &ItemStack| work.0.is_soft(stack, hours);
        self.metal.filter(soft).map(|_| work).ok_or(AnvilStop::Cold)
    }

    /// Decide what a click with the main hand does, by the same rule on both ends. Without an
    /// answer the hand is there for something else.
    pub fn used_by(
        &self,
        bags: &Inventory,
        hours: f64,
    ) -> Option<Result<AnvilAction<'a>, AnvilStop>> {
        let items = &self.content.items;
        let (moved, action) = match (bags.held(bags.main_hand()), self.metal) {
            (Some(held), None) => {
                let piece = self.content.workpiece(held)?;
                if !piece.metal.yields_to(self.tier) {
                    return Some(Err(AnvilStop::Soft));
                }
                (*held, AnvilAction::Lay(piece))
            },
            (None, Some(metal)) => (metal, AnvilAction::Take),
            (Some(_), Some(_)) => return Some(Err(AnvilStop::Taken)),
            (None, None) => return None,
        };
        let free = bags.can_touch(&moved, hours, items);
        Some(free.then_some(action).ok_or(AnvilStop::Tongs))
    }
}

impl Inventory {
    /// Tell whether this hand has a hammer that is hard enough for a metal.
    pub fn can_forge(
        &self,
        slot: HeldSlot,
        content: &Content,
        metal: &Metal,
    ) -> bool {
        let held = self.held(slot);
        held.is_some_and(|stack| {
            let hammer = stack.usable_tool(&content.items);
            let def = content.items.def(stack.item);
            let tier = def.and_then(|def| def.tool.as_ref()).map(|it| it.tier);
            hammer == Some(ToolKind::Hammer)
                && tier.is_some_and(|tier| metal.yields_to(tier))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, VecDeque};

    use glam::{DVec3, IVec3};

    use super::*;
    use crate::BlockRegistry;

    impl Smithing {
        /// List every blow that anybody could do.
        fn blows() -> impl Iterator<Item = HammerBlow> {
            Bar::columns().flat_map(|at| {
                let pushes =
                    Facing::ALL.map(|way| (HammerMode::Push, way)).into_iter();
                pushes
                    .chain([
                        (HammerMode::Flatten, Facing::North),
                        (HammerMode::Split, Facing::North),
                    ])
                    .map(move |(mode, way)| HammerBlow { at, mode, way })
            })
        }

        /// Add up how much is still to do: the gaps, and how far all metal has to go that does
        /// not have its place yet.
        fn effort(&self, bar: Bar) -> u32 {
            let goal = &self.goal;
            let open = Forging { now: bar, goal }.open();
            let ways = Bar::columns().map(|at| {
                let spare = bar.height(at).saturating_sub(goal.height(at));
                u32::from(spare) * Forging::gap(&open, at).unwrap_or(0)
            });
            1000 * self.left(&bar).0 + ways.sum::<u32>()
        }

        /// Finish the piece as a patient player would: spread the metal, cut off what is too
        /// much, and push the rest voxel by voxel into the gaps.
        fn solve(&self, mut bar: Bar) -> Vec<HammerBlow> {
            let mut blows = Vec::new();
            while bar != self.goal {
                let after = |mode| {
                    Self::blows()
                        .filter(move |blow| blow.mode == mode)
                        .filter_map(|blow| {
                            Some((blow, self.strike(bar, blow)?))
                        })
                };
                let least = |mode| {
                    after(mode).min_by_key(|&(_, next)| self.effort(next))
                };
                let step = least(HammerMode::Flatten)
                    .or_else(|| least(HammerMode::Split));
                let steps = match step {
                    Some(step) => vec![step],
                    None => self.route(bar).unwrap_or_else(|| {
                        panic!("stuck with {:?}:\n{bar:?}", self.left(&bar))
                    }),
                };
                for (blow, next) in steps {
                    blows.push(blow);
                    bar = next;
                }
                assert!(blows.len() < 400, "no end");
            }
            blows
        }

        /// Find the fewest pushes that bring one voxel to where the piece needs it.
        fn route(&self, bar: Bar) -> Option<Vec<(HammerBlow, Bar)>> {
            let missing = self.left(&bar).0;
            let mut came = HashMap::from([(bar.0, None)]);
            let mut open = VecDeque::from([(bar, None)]);
            while let Some((now, last)) = open.pop_front() {
                // Only the voxel that has moved goes on.
                let pushes = Self::blows().filter(|blow| {
                    blow.mode == HammerMode::Push
                        && last.is_none_or(|last| last == blow.at)
                });
                for blow in pushes {
                    let Some(next) = self.strike(now, blow) else {
                        continue;
                    };
                    if came.contains_key(&next.0) {
                        continue;
                    }
                    came.insert(next.0, Some((blow, now)));
                    if self.left(&next).0 < missing {
                        let mut steps = Vec::new();
                        let mut at = next;
                        while let Some((blow, before)) = came[&at.0] {
                            steps.push((blow, at));
                            at = before;
                        }
                        steps.reverse();
                        return Some(steps);
                    }
                    let moved = Bar::columns()
                        .find(|&at| next.height(at) > now.height(at));
                    open.push_back((next, moved));
                }
            }
            None
        }

        /// Do one blow, and check everything about it that holds for all of them.
        fn checked(&self, before: Bar, blow: HammerBlow) -> Option<Bar> {
            let after = self.strike(before, blow)?;
            assert!(before.height(blow.at) > 0, "no metal at {blow:?}");
            let cut = u32::from(blow.mode == HammerMode::Split);
            assert_eq!(after.count() + cut, before.count());
            assert!(after.count() >= self.goal.count());
            assert_ne!(after, before, "a useless blow costs the hammer a use");
            // Nothing leaves its place, so the number of gaps never grows.
            assert!(self.left(&after).0 <= self.left(&before).0);
            Some(after)
        }

        /// Draw the finished piece from above, with the height of every column.
        fn picture(&self) -> String {
            let row = |z| {
                let row = (0..16).map(|x| match self.goal.height((x, z)) {
                    0 => '.',
                    height => char::from(b'0' + height),
                });
                row.chain(['\n']).collect::<String>()
            };
            (0..Bar::ROWS as u8).map(row).collect()
        }
    }

    impl Content {
        /// Read the shipped pack.
        fn shipped() -> Self {
            Self::load(BlockRegistry::BUNDLED_CONTENT.as_ref()).unwrap()
        }
    }

    /// Every shipped shape can be made in a reasonable number of blows, with an ingot.
    #[test]
    fn every_shape_can_be_forged() {
        let content = Content::shipped();
        let shapes = content.smithing.all();
        // Every metal shares its shapes with the others, apart from a few pieces.
        assert_eq!(shapes.len(), 71);
        let mut goals = Vec::new();
        let mut most = 0;
        for shape in shapes {
            if goals.contains(&shape.goal) {
                continue;
            }
            goals.push(shape.goal);
            let code = &content.items.def(shape.output).unwrap().code;
            let blows = shape.solve(shape.start().bar);
            let mut bar = Bar::WHOLE;
            for &blow in &blows {
                bar = shape.checked(bar, blow).unwrap();
            }
            assert_eq!(bar, shape.goal);
            let count =
                |mode| blows.iter().filter(|it| it.mode == mode).count();
            let [flat, push, split] = HammerMode::ALL.map(count);
            println!(
                "{code}: {} voxels, {} blows ({flat} flatten, {push} push, {split} split)\n{}",
                shape.goal.count(),
                blows.len(),
                shape.picture()
            );
            most = most.max(blows.len());
        }
        assert_eq!(goals.len(), 16);
        assert!(most <= 80, "{most} blows for one piece");
    }

    /// Thousands of careless blows neither lose metal nor make a piece impossible.
    #[test]
    fn careless_blows_never_spoil_a_piece() {
        let content = Content::shipped();
        let mut rng = fastrand::Rng::with_seed(7);
        let mut goals = Vec::new();
        for shape in content.smithing.all() {
            if goals.contains(&shape.goal) {
                continue;
            }
            goals.push(shape.goal);
            for _ in 0..12 {
                let mut bar = Bar::WHOLE;
                for _ in 0..600 {
                    let blow = HammerBlow {
                        // Some of them miss the anvil.
                        at: (rng.u8(..18), rng.u8(..10)),
                        // Splitting ends soon, so it comes later and less often.
                        mode: HammerMode::ALL[rng.usize(..30).min(20) / 10],
                        way: Facing::ALL[rng.usize(..4)],
                    };
                    bar = shape.checked(bar, blow).unwrap_or(bar);
                }
                // Whatever is left of it still becomes the piece.
                shape.solve(bar);
            }
        }
    }

    /// Forged messages can name any column, which must never leave the anvil.
    #[test]
    fn blows_beside_the_anvil_do_nothing() {
        let content = Content::shipped();
        let shape = &content.smithing.all()[0];
        for at in [(16, 0), (0, 8), (255, 255), (0, 0), (15, 7)] {
            for mode in HammerMode::ALL {
                for way in Facing::ALL {
                    let blow = HammerBlow { at, mode, way };
                    assert_eq!(
                        shape.strike(Bar::WHOLE, blow),
                        None,
                        "{blow:?}"
                    );
                }
            }
        }
        // Metal at the very edge would be in reach of a hammer that comes down beside it.
        let shape = Smithing::flat([0b1111, 0]);
        for (metal, beside) in [
            ([(6, 7), (7, 7)], [(6, 8), (7, 8), (6, 255)]),
            ([(15, 4), (15, 5)], [(16, 4), (16, 5), (255, 4)]),
        ] {
            let bar = Bar::of(&metal.map(|at| (at, 2)));
            let blow = |at| HammerBlow {
                at,
                mode: HammerMode::Flatten,
                way: Facing::North,
            };
            assert!(shape.strike(bar, blow(metal[0])).is_some());
            for at in beside {
                assert_eq!(shape.strike(bar, blow(at)), None, "{at:?}");
            }
        }
    }

    impl Smithing {
        /// Ask for a flat piece with these rows, the first of them in the middle.
        fn flat(rows: [u16; 2]) -> Self {
            let mut layers = [[0; Bar::ROWS]; Bar::HEIGHT];
            layers[0][3..5].copy_from_slice(&rows);
            let goal = Bar::stacked(layers).unwrap();
            Self::builder()
                .metal(ItemId(1))
                .output(ItemId(2))
                .count(1)
                .goal(goal)
                .build()
        }
    }

    impl Bar {
        /// Lay these columns down with their heights.
        fn of(columns: &[((u8, u8), u8)]) -> Self {
            let mut bar = Self([[0; Self::ROWS]; 2]);
            for &(at, height) in columns {
                bar.set_height(at, height);
            }
            bar
        }
    }

    /// A push moves up to three voxels, falls off edges and climbs only in need.
    #[test]
    fn pushes_move_a_short_train() {
        let shape = Smithing::flat([0b1000_0000_0000, 0]);
        let push = |columns: &[((u8, u8), u8)], at| {
            let way = Facing::East;
            let mode = HammerMode::Push;
            shape.strike(Bar::of(columns), HammerBlow { at, mode, way })
        };
        let at = |x| (x, 3);
        // One step onto the free anvil.
        assert_eq!(push(&[(at(2), 1)], at(2)), Some(Bar::of(&[(at(3), 1)])));
        // Two more in the way go along.
        assert_eq!(
            push(&[(at(2), 1), (at(3), 1), (at(4), 1)], at(2)),
            Some(Bar::of(&[(at(3), 1), (at(4), 1), (at(5), 1)]))
        );
        // A fourth one is too heavy, so the first climbs onto the second.
        let row = [2, 3, 4, 5].map(|x| (at(x), 1));
        assert_eq!(
            push(&row, at(2)),
            Some(Bar::of(&[(at(3), 2), (at(4), 1), (at(5), 1)]))
        );
        // From the second layer it falls off the edge.
        assert_eq!(
            push(&[(at(2), 2)], at(2)),
            Some(Bar::of(&[(at(2), 1), (at(3), 1)]))
        );
        // The end of the anvil and a wall of three voxels stop it.
        assert_eq!(push(&[(at(15), 1)], at(15)), None);
        assert_eq!(
            push(&[(at(2), 1), (at(3), 3)], at(2)),
            Some(Bar::of(&[(at(3), 3), (at(4), 1)]))
        );
        let wall = [(at(2), 1), (at(3), 3), (at(4), 3), (at(5), 3)];
        assert_eq!(push(&wall, at(2)), None);
        // The piece keeps what it has.
        assert_eq!(push(&[(at(11), 1), (at(2), 1)], at(11)), None);
    }

    /// Pressed metal goes into the gaps of the piece before it goes anywhere else.
    #[test]
    fn pressed_metal_fills_gaps_first() {
        let shape = Smithing::flat([0b1111_1000, 0]);
        let bar = Bar::of(&[((4, 3), 2), ((5, 3), 2), ((6, 3), 1)]);
        let blow = |mode, at| HammerBlow {
            at,
            mode,
            way: Facing::North,
        };
        let flat = shape.strike(bar, blow(HammerMode::Flatten, (5, 3)));
        assert_eq!(flat, Some(shape.goal));
        // Nobody can aim at the anvil beside it, however near the metal is.
        let beside = shape.strike(bar, blow(HammerMode::Flatten, (4, 2)));
        assert_eq!(beside, None);
        assert_eq!(shape.left(&bar), (2, 0));
        // Without any voxel to spare, nothing can be cut off.
        assert_eq!(shape.strike(bar, blow(HammerMode::Split, (5, 3))), None);
        let more = Bar::of(&[((4, 3), 3), ((5, 3), 2), ((6, 3), 1)]);
        assert_eq!(shape.left(&more), (2, 1));
        let less = shape.strike(more, blow(HammerMode::Split, (4, 3)));
        assert_eq!(less, Some(bar));
    }

    /// The crosshair finds the nearest metal on the anvil, and nothing between it.
    #[test]
    fn aim_finds_every_column() {
        let bar = Bar::of(&[((0, 0), 1), ((7, 3), 3), ((15, 7), 2)]);
        for cell in [
            IVec3::new(-1, 160, 31),
            IVec3::new(29_999_983, 200, -29_999_984),
        ] {
            let pos = BlockPos(cell);
            let look = |to: DVec3| {
                let from = DVec3::new(0.5, 2.2, 1.9);
                let ray = Ray {
                    origin: cell.as_dvec3() + from,
                    dir: (to / 16. - from).normalize(),
                    max_dist: 5.,
                };
                bar.aimed(11, &ray, pos)
            };
            for (at, height) in [((0, 0), 1), ((7, 3), 3), ((15, 7), 2)] {
                let top = DVec3::new(
                    f64::from(at.0) + 0.5,
                    11. + f64::from(height),
                    f64::from(at.1) + 4.5,
                );
                assert_eq!(look(top), Some(at), "{at:?} of {pos:?}");
            }
            assert_eq!(look(DVec3::new(3.5, 11., 7.5)), None);
            assert_eq!(
                bar.bounds(11),
                Some(ShapeBox {
                    min: [0, 11, 4],
                    max: [16, 14, 12],
                })
            );
        }
        assert_eq!(Bar::of(&[]).bounds(11), None);
    }

    /// An ingot on the anvil has the voxels of an ingot, and lies firmly.
    #[test]
    fn a_whole_ingot_is_a_bar() {
        assert_eq!(Bar::WHOLE.count(), Bar::INGOT);
        assert_eq!(Bar::WHOLE.height((5, 3)), 2);
        assert_eq!(Bar::WHOLE.height((11, 5)), 2);
        assert_eq!(Bar::WHOLE.height((4, 3)) + Bar::WHOLE.height((12, 3)), 0);
        let layer = |row| [row; Bar::ROWS];
        for floating in [[0, 1, 0], [1, 0, 1], [1, 3, 0], [2, 2, 3]] {
            assert_eq!(Bar::stacked(floating.map(layer)), None);
        }
    }

    /// Both digits of a height go their way together, whatever is beside them.
    #[test]
    fn heights_survive_every_change() {
        let mut rng = fastrand::Rng::with_seed(7);
        let mut bar = Bar::of(&[]);
        let mut heights = HashMap::new();
        for _ in 0..5000 {
            let at = (rng.u8(..16), rng.u8(..8));
            let height = rng.u8(..=3);
            bar.set_height(at, height);
            heights.insert(at, height);
        }
        for at in Bar::columns() {
            assert_eq!(bar.height(at), heights.get(&at).copied().unwrap_or(0));
        }
        let sum: u8 = heights.values().map(|&it| it / 3).sum();
        assert!(sum > 0, "no column is full");
        let voxels: u32 = heights.values().map(|&it| u32::from(it)).sum();
        assert_eq!(bar.count(), voxels);
        let [ground, middle, top] = bar.layers();
        assert_eq!(ground.count() + middle.count() + top.count(), voxels);
        for (at @ (x, z), height) in heights {
            let layers = [ground, middle, top]
                .iter()
                .filter(|layer| layer.has(x, z + Bar::FIRST as u8))
                .count();
            assert_eq!(layers, usize::from(height), "{at:?}");
        }
        assert_eq!(bar.height((16, 0)) + bar.height((0, 8)), 0);
    }

    /// Looking at whole rows finds the same gaps as looking at every column.
    #[test]
    fn gaps_are_as_near_as_they_look() {
        let mut rng = fastrand::Rng::with_seed(11);
        for round in 0..300 {
            let mut bar = || {
                let mut bar = Bar::of(&[]);
                for at in Bar::columns() {
                    if rng.u32(..300) < round {
                        bar.set_height(at, rng.u8(..=3));
                    }
                }
                bar
            };
            let (now, goal) = (bar(), bar());
            let work = Forging { now, goal: &goal };
            let open = work.open();
            for at in Bar::columns() {
                let lacking = Bar::columns().filter(|&it| work.lacks(it));
                let nearest = lacking.map(|it| Forging::distance(at, it)).min();
                assert_eq!(Forging::gap(&open, at), nearest, "{at:?}");
            }
        }
    }
}
