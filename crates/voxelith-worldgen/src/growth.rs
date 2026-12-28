//! Grow trees from a seed: a trunk, limbs with pads of leaves, roots and hanging strands.
use std::f32::consts::TAU;

use glam::{IVec2, IVec3, Vec2, Vec3, Vec3Swizzles};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockId, SplitMix64};

use crate::{Growth, TreeSpecies, trees::TreeRoot};

impl Growth {
    /// Limbs and heights vary by up to a fifth around their configured length.
    const SPREAD: f32 = 0.2;
    /// Distance between the trunk and the foot of a stilt.
    const STRIDE: f32 = 4.1;

    /// Bound the distance of every block from the root on both horizontal axes.
    pub(crate) fn reach(&self) -> i32 {
        let lean = self.lean * f32::from(self.height.1);
        let stilts = self.stilts.as_ref().map_or(0., |_| Self::STRIDE);
        // One more block covers the second row of a thick trunk or a buttress.
        (self.crown(1.) + lean).max(stilts).ceil() as i32 + 2
    }

    /// Bound the height of every block above the root.
    fn ceiling(&self) -> i32 {
        let crown = self.crown(self.pads.flat).max(self.spire.into());
        i32::from(self.height.1) + crown.ceil() as i32 + 2
    }

    /// Bound the way from the trunk to the outermost leaf along one axis.
    ///
    /// `stretch` is the extent of a pad on that axis relative to its radius.
    fn crown(&self, stretch: f32) -> f32 {
        let limb = self.longest_limb() * (1. + Self::SPREAD);
        (limb + self.pads.radius.1 * stretch).max(self.tip * stretch)
    }

    /// Count the cells of the scratch volume.
    pub(crate) fn volume(&self) -> f64 {
        let side = f64::from(2 * self.reach() + 1);
        side * side * f64::from(self.ceiling())
    }

    /// Bound the cells that limbs and leaves look at while one tree grows.
    pub(crate) fn work(&self) -> f64 {
        let (limbs, pads) = (&self.limbs, &self.pads);
        // Rounding outwards adds up to one cell to both ends of a clump.
        let clump = |radius: f32| {
            let width = f64::from(2. * radius + 3.);
            let height = f64::from(2. * (radius * pads.flat).max(0.6) + 3.);
            width * width * height
        };
        let crown = (1. - limbs.from) * f32::from(self.height.1);
        let whorls = (crown / (limbs.every * (1. - Self::SPREAD))).floor() + 1.;
        let steps = self.longest_limb() * (1. + Self::SPREAD) / 0.5 + 1.;
        // A clump needs a step of its own, and the last one stands at the very end.
        let clumps = (steps * 0.5 / pads.every).min(steps) + 1.;
        let limb = f64::from(steps) + f64::from(clumps) * clump(pads.radius.1);
        let count = f64::from(whorls) * f64::from(limbs.count.1);
        count * limb + clump(self.tip)
    }

    /// Return the length of the longest limb before its random variation.
    fn longest_limb(&self) -> f32 {
        self.limbs.length.into_iter().fold(0., f32::max)
    }
}

/// Contents of the scratch volume. A later kind replaces an earlier one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Cell {
    Air,
    Leaf,
    Branch,
    Log,
}

/// The blocks of one tree in world space, before columns clip them.
pub(crate) struct Tree {
    pub blocks: Vec<(IVec3, BlockId)>,
    pub strands: Vec<Strand>,
}

/// A chain of hanging plants below a leaf.
pub(crate) struct Strand {
    /// The highest cell of the chain.
    pub top: IVec3,
    pub length: usize,
}

impl Tree {
    /// Grow the same tree for every column that asks about this root.
    pub(crate) fn new(species: &TreeSpecies, root: &TreeRoot) -> Self {
        let growth = &species.growth;
        let reach = growth.reach();
        let size = IVec3::new(2 * reach + 1, growth.ceiling(), 2 * reach + 1);
        let volume = size.element_product().cast_unsigned() as usize;
        let mut grower = Grower::builder()
            .growth(growth)
            .random(SplitMix64(root.seed))
            .size(size)
            .cells(vec![Cell::Air; volume])
            .build();
        grower.grow();
        let mut tree = Self {
            blocks: Vec::new(),
            strands: Vec::new(),
        };
        // Most of the volume is air, so walk its rows instead of dividing every
        // index into coordinates.
        let starts = (0..size.y).flat_map(|y| {
            (-reach..=reach).map(move |z| IVec3::new(-reach, y, z))
        });
        let rows = grower.cells.chunks_exact(size.x.cast_unsigned() as usize);
        for (start, row) in starts.zip(rows) {
            for (x, cell) in (0..).zip(row) {
                let id = match cell {
                    Cell::Air => continue,
                    Cell::Leaf => species.leaves,
                    Cell::Branch => species.branch,
                    Cell::Log => species.log,
                };
                tree.blocks.push((root.pos + start + x * IVec3::X, id));
            }
        }
        let Some(strands) = &species.strands else {
            return tree;
        };
        for &(pos, id) in &tree.blocks {
            let local = pos - root.pos;
            // Only the lowest leaves carry strands, which stop above the ground.
            if id == species.leaves
                && local.y > 1
                && grower.at(local - IVec3::Y) == Some(Cell::Air)
                && grower.unit() < strands.chance
            {
                let length = grower.whole(strands.length).min(local.y - 1);
                tree.strands.push(Strand {
                    top: pos - IVec3::Y,
                    length: length.cast_unsigned() as usize,
                });
            }
        }
        tree
    }
}

/// The straight line through the middle of a possibly leaning trunk.
struct Axis {
    /// Horizontal centre at the foot, half the width of the trunk.
    middle: f32,
    drift: Vec2,
}

impl Axis {
    /// Return the centre of the trunk at a height above its foot.
    fn at(&self, y: f32) -> Vec2 {
        Vec2::splat(self.middle) + self.drift * y
    }

    /// Return the cell of the trunk with the smallest coordinates at one level.
    fn corner(&self, y: i32) -> IVec2 {
        (self.at(y as f32) - (self.middle - 0.5)).floor().as_ivec2()
    }
}

/// A scratch volume around the root and the random sequence of one tree.
#[derive(TypedBuilder)]
struct Grower<'a> {
    growth: &'a Growth,
    random: SplitMix64,
    /// The root stands in the middle of the lowest layer.
    size: IVec3,
    cells: Vec<Cell>,
}

impl Grower<'_> {
    /// Draw a fraction below one.
    fn unit(&mut self) -> f32 {
        (self.random.draw() >> 40) as f32 / (1 << 24) as f32
    }

    /// Draw a number between two bounds.
    fn between(&mut self, low: f32, high: f32) -> f32 {
        low + self.unit() * (high - low)
    }

    /// Draw a whole number from an inclusive range.
    fn whole(&mut self, (low, high): (u8, u8)) -> i32 {
        i32::from(low)
            + (self.random.draw() % (u64::from(high - low) + 1)) as i32
    }

    /// Vary a length by the common spread.
    fn varied(&mut self, length: f32) -> f32 {
        length * self.between(1. - Growth::SPREAD, 1. + Growth::SPREAD)
    }

    /// Locate a cell relative to the root, or reject one outside the volume.
    fn index(&self, p: IVec3) -> Option<usize> {
        let q = p + IVec3::new(self.size.x / 2, 0, self.size.z / 2);
        (q.cmpge(IVec3::ZERO).all() && q.cmplt(self.size).all()).then(|| {
            let index = (q.y * self.size.z + q.z) * self.size.x + q.x;
            index.cast_unsigned() as usize
        })
    }

    /// Read a cell relative to the root.
    fn at(&self, p: IVec3) -> Option<Cell> {
        self.cells.get(self.index(p)?).copied()
    }

    /// Keep the more solid of the old and the new contents.
    fn set(&mut self, p: IVec3, cell: Cell) {
        let slot = self.index(p).and_then(|index| self.cells.get_mut(index));
        // The volume must hold the whole tree. Only the ground cuts leaves off.
        debug_assert!(slot.is_some() || p.y < 0, "{p} lies outside");
        if let Some(slot) = slot {
            *slot = (*slot).max(cell);
        }
    }

    /// Fill a level path between two cells so that every step shares a face.
    fn run(&mut self, from: IVec2, to: IVec2, y: i32, cell: Cell) {
        let mut p = from;
        self.set(IVec3::new(p.x, y, p.y), cell);
        while p != to {
            let step = (to - p).signum();
            p += if step.x == 0 {
                IVec2::new(0, step.y)
            } else {
                IVec2::new(step.x, 0)
            };
            self.set(IVec3::new(p.x, y, p.y), cell);
        }
    }

    /// Build the whole tree from the ground up.
    fn grow(&mut self) {
        let growth = self.growth;
        let height = self.whole(growth.height);
        let heading = Vec2::from_angle(self.unit() * TAU);
        let axis = Axis {
            middle: if growth.thick { 1. } else { 0.5 },
            drift: heading * self.unit() * growth.lean,
        };
        self.trunk(&axis, height);
        self.buttresses();
        self.stilts();
        self.crown(&axis, height);
    }

    /// Stack the logs and fill the elbow of every sideways step.
    fn trunk(&mut self, axis: &Axis, height: i32) {
        let width = i32::from(self.growth.thick);
        let mut last = axis.corner(0);
        for y in 0..height {
            let corner = axis.corner(y);
            for shift in (0..=width)
                .flat_map(|z| (0..=width).map(move |x| IVec2::new(x, z)))
            {
                self.run(last + shift, corner + shift, y, Cell::Log);
            }
            last = corner;
        }
    }

    /// Lean short walls against some sides of the foot, lower towards the outside.
    fn buttresses(&mut self) {
        let width = i32::from(self.growth.thick) + 1;
        let sides = if self.growth.flare > 0 { 4 * width } else { 0 };
        for side in 0..sides {
            if self.unit() < 0.35 {
                continue;
            }
            let along = side % width;
            let tall = self.whole((1, self.growth.flare));
            for distance in 0..tall.min(2) {
                let out = width + distance;
                let foot = match side / width {
                    0 => IVec2::new(along, -1 - distance),
                    1 => IVec2::new(out, along),
                    2 => IVec2::new(along, out),
                    _ => IVec2::new(-1 - distance, along),
                };
                for y in 0..(tall - 2 * distance).max(1) {
                    self.set(IVec3::new(foot.x, y, foot.y), Cell::Branch);
                }
            }
        }
    }

    /// Arch evenly spread roots from the trunk down to the ground.
    fn stilts(&mut self) {
        let Some(stilts) = &self.growth.stilts else {
            return;
        };
        let count = self.whole(stilts.count);
        let start = self.unit() * TAU;
        for i in 0..count {
            let turn = (i as f32 + self.between(0., 0.5)) / count as f32;
            let heading = Vec2::from_angle(start + turn * TAU);
            let top = i32::from(stilts.height) + self.whole((0, 1));
            let mut last = IVec2::ZERO;
            for y in (0..=top).rev() {
                // Leave the trunk quickly, then fall ever more steeply.
                let fallen = 1. - y as f32 / top as f32;
                let distance = 0.9 + (Growth::STRIDE - 0.9) * fallen.powf(0.6);
                let next =
                    (Vec2::splat(0.5) + heading * distance).floor().as_ivec2();
                self.run(last, next, y, Cell::Branch);
                last = next;
            }
        }
    }

    /// Set whorls of limbs along the upper trunk and close the top with leaves.
    fn crown(&mut self, axis: &Axis, height: i32) {
        let growth = self.growth;
        let limbs = &growth.limbs;
        let height = height as f32;
        let bottom = limbs.from * height;
        let [low, middle, high] = limbs.length;
        let mut heading = self.unit() * TAU;
        let mut y = bottom;
        while y <= height - 0.5 {
            let rise = (y - bottom) / (height - bottom).max(1.);
            let length = if rise < 0.5 {
                low + (middle - low) * rise * 2.
            } else {
                middle + (high - middle) * (rise * 2. - 1.)
            };
            let count = self.whole(limbs.count);
            for i in 0..count {
                // Full whorls share the circle. Single limbs follow the golden
                // angle, so that no limb grows straight above the last one.
                heading += if count > 2 {
                    TAU / count as f32 + self.between(-0.25, 0.25)
                } else {
                    2.4 + self.between(-0.4, 0.4)
                };
                let pitch = limbs.pitch.0
                    + (limbs.pitch.1 - limbs.pitch.0) * rise
                    + self.between(-8., 8.);
                let start = axis.at(y)
                    + Vec2::from_angle(heading) * (axis.middle - 0.5);
                let length = self.varied(length);
                // Two limbs of one whorl do not leave the trunk at one height.
                let lift = if count > 2 { 0. } else { i as f32 * 0.4 };
                let from = Vec3::new(start.x, y + lift, start.y);
                self.limb(from, heading, pitch, length);
            }
            heading += 0.7;
            y += self.varied(limbs.every);
        }
        let top = axis.at(height);
        if growth.tip > 0. {
            self.pad(Vec3::new(top.x, height + 0.2, top.y), growth.tip);
        }
        let top = top.floor().as_ivec2();
        for y in 0..i32::from(growth.spire) {
            self.set(IVec3::new(top.x, height as i32 + y, top.y), Cell::Leaf);
        }
    }

    /// Walk along a limb in half blocks, leaving wood and pads of leaves behind.
    fn limb(&mut self, from: Vec3, heading: f32, pitch: f32, length: f32) {
        const STEP: f32 = 0.5;
        let growth = self.growth;
        let pads = &growth.pads;
        // Short limbs carry smaller pads than the longest ones.
        let share = length / growth.longest_limb().max(1.);
        let scale = (0.75 + 0.25 * share).min(1.);
        let heading = Vec2::from_angle(heading);
        let bend = growth.limbs.bend.to_radians() * STEP;
        let mut pitch = pitch.to_radians();
        let mut p = from;
        let mut last = p.floor().as_ivec3();
        let mut walked = 0.;
        let mut next_pad = length * pads.bare;
        while walked < length {
            pitch += bend;
            let (rise, run) = pitch.sin_cos();
            p += Vec3::new(heading.x * run, rise, heading.y * run) * STEP;
            walked += STEP;
            if walked <= length * growth.limbs.wood {
                let cell = p.floor().as_ivec3();
                // Wood may turn over an edge, but never over a bare corner.
                if (cell - last).abs().element_sum() == 3 {
                    self.set(last.with_x(cell.x).with_z(cell.z), Cell::Branch);
                }
                self.set(cell, Cell::Branch);
                last = cell;
            }
            if walked >= next_pad || walked >= length {
                next_pad = walked + pads.every;
                let radius = self.between(pads.radius.0, pads.radius.1);
                self.pad(p, radius * scale);
            }
        }
    }

    /// Fill a flattened ball of leaves with a ragged surface.
    fn pad(&mut self, center: Vec3, radius: f32) {
        // Every pad is at least one leaf high.
        let height = (radius * self.growth.pads.flat).max(0.6);
        let extent = Vec3::new(radius, height, radius);
        let low = (center - extent).floor().as_ivec3();
        let high = (center + extent).ceil().as_ivec3();
        for y in low.y..=high.y {
            for z in low.z..=high.z {
                // Most rows of the box miss the ball, so test them as a whole.
                let row = Vec2::new(y as f32, z as f32) + 0.5;
                let side = (row - center.yz()) / extent.yz();
                if side.length_squared() > 1. {
                    continue;
                }
                for x in low.x..=high.x {
                    let p = IVec3::new(x, y, z);
                    let depth = 1.
                        - ((p.as_vec3() + 0.5 - center) / extent)
                            .length_squared();
                    // The outer half thins out, leaving a quarter at the surface.
                    if depth >= 0.
                        && (depth > 0.45 || self.unit() < (depth + 0.15) / 0.6)
                    {
                        self.set(p, Cell::Leaf);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use super::*;
    use crate::tests::Bundled;

    /// One grown tree with its blocks relative to the root.
    struct Specimen {
        species: TreeSpecies,
        blocks: HashMap<IVec3, BlockId>,
        strands: Vec<Strand>,
    }

    impl Specimen {
        /// Grow every bundled species from several seeds.
        fn all(seeds: std::ops::Range<u64>) -> impl Iterator<Item = Self> {
            let trees = Bundled::load().config.trees;
            assert_eq!(trees.species.len(), 10);
            trees.species.into_iter().flat_map(move |species| {
                seeds
                    .clone()
                    .map(move |seed| Self::grow(species.clone(), seed))
            })
        }

        /// Grow one tree at the origin and reject cells that are placed twice.
        fn grow(species: TreeSpecies, seed: u64) -> Self {
            let root = TreeRoot {
                pos: IVec3::ZERO,
                species: 0,
                seed,
            };
            let tree = Tree::new(&species, &root);
            let count = tree.blocks.len();
            let blocks: HashMap<_, _> = tree.blocks.into_iter().collect();
            assert_eq!(blocks.len(), count);
            Self {
                species,
                blocks,
                strands: tree.strands,
            }
        }

        /// List the cells of the trunk, the limbs and the roots.
        fn wood(&self) -> HashSet<IVec3> {
            let leaf = self.species.leaves;
            let wood = self.blocks.iter().filter(|(_, id)| **id != leaf);
            wood.map(|(p, _)| *p).collect()
        }
    }

    /// Neighbouring columns search for roots by this reach, so it must not be too
    /// large. Growing the tree checks that it is not too small either.
    #[test]
    fn trees_stay_within_reach_and_height() {
        for tree in Specimen::all(0..64) {
            let growth = &tree.species.growth;
            assert!(growth.reach() <= 20, "{}", growth.reach());
            let logs = tree.blocks.iter();
            let trunk = logs
                .filter(|(_, id)| **id == tree.species.log)
                .map(|(p, _)| p.y + 1)
                .max()
                .unwrap();
            let (low, high) = growth.height;
            assert!((low.into()..=high.into()).contains(&trunk), "{trunk}");
            // Leaves close the crown above the trunk or at least around it.
            let top = tree.blocks.keys().map(|p| p.y).max().unwrap();
            assert_ne!(tree.blocks[&IVec3::ZERO], tree.species.leaves);
            assert!(top >= trunk, "{top} above {trunk}");
        }
    }

    /// Try trees of all allowed forms. None may leave its volume, which growing one checks, or
    /// have more cells than its file was judged by. The shipped trees are nowhere near that.
    #[test]
    #[expect(clippy::cast_sign_loss, reason = "no drawn number is negative")]
    fn allowed_trees_keep_their_bounds() {
        let species = Bundled::load().config.trees.species;
        for tree in &species {
            let most = tree.growth.volume().max(tree.growth.work());
            assert!(most < Growth::CELLS / 10., "{most}");
        }
        let stilts = species.iter().find_map(|it| it.growth.stilts.clone());
        assert!(stilts.is_some(), "mangroves stand on stilts");
        let mut random = SplitMix64(7);
        let mut unit = || (random.draw() >> 40) as f32 / (1 << 24) as f32;
        // Squares prefer small numbers, or most trees would be too large.
        let mut upto = |most: f32| most * unit().powi(2);
        let mut tree = species.first().unwrap().clone();
        let mut largest = [0_f64; 2];
        let mut allowed = 0;
        for seed in 0..4000 {
            let mut whole = |most: f32| 1 + upto(most - 1.) as u8;
            let height = whole(96.);
            let mut growth = tree.growth.clone();
            growth.height = (height, height.saturating_add(whole(30.)));
            growth.thick = seed % 2 == 0;
            growth.flare = whole(16.);
            growth.spire = whole(255.);
            growth.limbs.count = (1, whole(16.));
            growth.stilts = stilts.clone().filter(|_| seed % 3 == 0);
            if let Some(stilts) = &mut growth.stilts {
                stilts.count = (1, whole(16.));
                stilts.height = whole(96.);
            }
            growth.lean = upto(1.);
            growth.tip = upto(24.);
            growth.limbs.from = upto(1.);
            growth.limbs.every = 0.25 + upto(4.);
            growth.limbs.pitch = (upto(360.) - 180., upto(360.) - 180.);
            growth.limbs.bend = upto(360.) - 180.;
            growth.limbs.length = [upto(24.), upto(24.), upto(24.)];
            growth.limbs.wood = upto(1.);
            growth.pads.radius.1 = 0.1 + upto(23.9);
            growth.pads.radius.0 = 0.01 + upto(0.09);
            growth.pads.flat = 0.1 + upto(3.9);
            growth.pads.bare = upto(1.);
            growth.pads.every = 0.1 + upto(4.);
            if growth.validate().is_err() {
                continue;
            }
            allowed += 1;
            let bounds = [growth.volume(), growth.work()];
            tree.growth = growth;
            let root = TreeRoot {
                pos: IVec3::ZERO,
                species: 0,
                seed,
            };
            let cells = Tree::new(&tree, &root).blocks.len() as f64;
            assert!(cells <= bounds[0], "{:?}", tree.growth);
            largest = [0, 1].map(|i| largest[i].max(bounds[i]));
        }
        assert!(allowed > 200, "{allowed}");
        assert!(
            largest.iter().all(|&it| it > Growth::CELLS / 2.),
            "{largest:?}"
        );
    }

    /// Limbs and roots may bend over an edge, but no wood floats beside the trunk.
    #[test]
    fn wood_is_connected_to_the_root() {
        for tree in Specimen::all(0..64) {
            let mut wood = tree.wood();
            let mut open = vec![IVec3::ZERO];
            while let Some(p) = open.pop() {
                if !wood.remove(&p) {
                    continue;
                }
                for z in -1..=1 {
                    for y in -1..=1 {
                        for x in -1..=1 {
                            let step = IVec3::new(x, y, z);
                            if step.abs().element_sum() <= 2 {
                                open.push(p + step);
                            }
                        }
                    }
                }
            }
            assert!(wood.is_empty(), "loose wood at {wood:?}");
        }
    }

    /// Vines and willow twigs start below a leaf and end above the ground.
    #[test]
    fn strands_hang_from_leaves_above_the_ground() {
        let mut hanging = 0;
        for tree in Specimen::all(0..16) {
            let Some(rule) = &tree.species.strands else {
                assert!(tree.strands.is_empty());
                continue;
            };
            for strand in &tree.strands {
                let anchor = strand.top + IVec3::Y;
                assert_eq!(tree.blocks[&anchor], tree.species.leaves);
                assert!(!tree.blocks.contains_key(&strand.top));
                assert!((1..=rule.length.1.into()).contains(&strand.length));
                assert!(strand.top.y - strand.length as i32 >= 0);
                hanging += 1;
            }
            assert!(!tree.strands.is_empty());
        }
        assert!(hanging > 500, "{hanging}");
    }

    /// Mangroves stand on roots that reach the ground on different sides of the trunk.
    #[test]
    fn stilts_reach_the_bed() {
        let mut stilted = 0;
        for tree in Specimen::all(0..64) {
            if tree.species.growth.stilts.is_none() {
                continue;
            }
            stilted += 1;
            let sides: HashSet<_> = tree
                .wood()
                .into_iter()
                .filter(|p| p.y == 0 && p.x.abs().max(p.z.abs()) >= 2)
                .map(|p| (p.x > 0, p.z > 0))
                .collect();
            assert!(sides.len() >= 2, "{sides:?}");
        }
        assert_eq!(stilted, 64);
    }

    /// Every seed gives a tree of its own, and each column grows it alike.
    #[test]
    fn seeds_repeat_and_differ() {
        for (first, second) in Specimen::all(0..8).zip(Specimen::all(0..8)) {
            assert_eq!(first.blocks, second.blocks);
        }
        let mut shapes = HashMap::<_, Vec<_>>::new();
        for tree in Specimen::all(0..8) {
            let kind = (tree.species.log, tree.species.growth.height);
            let shapes = shapes.entry(kind).or_default();
            assert!(!shapes.contains(&tree.blocks), "{kind:?}");
            shapes.push(tree.blocks);
        }
    }
}
