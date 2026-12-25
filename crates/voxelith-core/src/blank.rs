//! Make a shape out of a blank voxel by voxel: strike stone off, or press clay on.
use std::{ops::Sub, sync::Arc};

use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    BlockId, BlockPos, Content, Face, Inventory, ItemId, Ray, ShapeBox,
};

/// One layer of 16 by 16 voxels inside a block.
///
/// A row keeps one bit per voxel from west to east, and the rows run from north to south.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct VoxelLayer([u16; 16]);

impl FromIterator<(u8, u8)> for VoxelLayer {
    /// Fill these voxels, named by X and Z. The layer ignores everything beyond its edge.
    fn from_iter<T: IntoIterator<Item = (u8, u8)>>(voxels: T) -> Self {
        let mut layer = Self::default();
        for (x, z) in voxels {
            if x < 16
                && let Some(row) = layer.0.get_mut(usize::from(z))
            {
                *row |= 1 << x;
            }
        }
        layer
    }
}

impl Sub for VoxelLayer {
    type Output = Self;

    /// Take away every voxel that the other layer has too.
    fn sub(mut self, other: Self) -> Self {
        for (row, other) in self.0.iter_mut().zip(other.0) {
            *row &= !other;
        }
        self
    }
}

impl VoxelLayer {
    /// The voxels along each side of a cell.
    pub const SIZE: u8 = 16;

    /// Look up one voxel. Everything beyond the edge is empty.
    pub fn has(&self, x: u8, z: u8) -> bool {
        self.0
            .get(usize::from(z))
            .is_some_and(|row| x < 16 && row >> x & 1 != 0)
    }

    /// Count the filled voxels.
    pub fn count(&self) -> u32 {
        self.0.iter().map(|row| row.count_ones()).sum()
    }

    /// Check whether the layer has no voxels at all.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Visit the filled voxels by X and Z, row by row.
    pub fn voxels(self) -> impl Iterator<Item = (u8, u8)> {
        (0..Self::SIZE)
            .flat_map(|z| (0..Self::SIZE).map(move |x| (x, z)))
            .filter(move |&(x, z)| self.has(x, z))
    }

    /// Check that nothing of the other layer is missing here.
    fn covers(&self, other: &Self) -> bool {
        (*other - *self).is_empty()
    }

    /// Keep what hangs together with a part of this layer. Corners give no hold.
    fn attached(&self, part: &Self) -> Self {
        let mut held = *part;
        loop {
            let row = |z: usize| held.0.get(z).copied().unwrap_or_default();
            let mut next = *self;
            for (z, left) in next.0.iter_mut().enumerate() {
                let same = row(z);
                // The row before the first one wraps around to no row at all.
                *left &= same
                    | same << 1
                    | same >> 1
                    | row(z.wrapping_sub(1))
                    | row(z + 1);
            }
            if next == held {
                return held;
            }
            held = next;
        }
    }

    /// Cover the outside of stacked layers with as few rectangles as a simple scan finds.
    ///
    /// The first layer lies at the bottom of the cell.
    pub fn faces(layers: &[Self]) -> Vec<VoxelFace> {
        let has = |[x, y, z]: [u8; 3]| {
            let layer = layers.get(usize::from(y));
            layer.is_some_and(|layer| layer.has(x, z))
        };
        let mut faces = Vec::new();
        let planes = Face::ALL
            .into_iter()
            .flat_map(|face| (0..Self::SIZE).map(move |depth| (face, depth)));
        for (face, depth) in planes {
            // Each plane borrows a layer to remember its open sides.
            let cell = |u, v| match face {
                Face::Up | Face::Down => [u, depth, v],
                Face::North | Face::South => [u, v, depth],
                Face::East | Face::West => [depth, v, u],
            };
            let [dx, dy, dz] = face.normal().to_array().map(|step| step as i8);
            let mut open: Self = (0..Self::SIZE)
                .flat_map(|v| (0..Self::SIZE).map(move |u| (u, v)))
                .filter(|&(u, v)| {
                    let [x, y, z] = cell(u, v);
                    // A step off the first voxel wraps to one that never exists.
                    let next = [(x, dx), (y, dy), (z, dz)]
                        .map(|(at, step)| at.wrapping_add_signed(step));
                    has([x, y, z]) && !has(next)
                })
                .collect();
            while let Some((left, low)) = open.voxels().next() {
                let right = (left..=Self::SIZE)
                    .find(|&u| !open.has(u, low))
                    .expect("nothing beyond the edge");
                let high = (low..=Self::SIZE)
                    .find(|&v| (left..right).any(|u| !open.has(u, v)))
                    .expect("nothing beyond the edge");
                faces.push(VoxelFace {
                    face,
                    bounds: ShapeBox {
                        min: cell(left, low),
                        max: cell(right - 1, high - 1).map(|at| at + 1),
                    },
                });
                open = open
                    - (low..high)
                        .flat_map(|v| (left..right).map(move |u| (u, v)))
                        .collect();
            }
        }
        faces
    }
}

/// A rectangle on the outside of a shape made of voxels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoxelFace {
    pub face: Face,
    /// The voxels behind the rectangle.
    pub bounds: ShapeBox,
}

/// The craft that turns a blank into something else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Work {
    /// Strike voxels off a flat stone until only the shape is left.
    Knapping,
    /// Press voxels of clay onto each other, one layer after the other.
    Clay,
}

impl Work {
    /// Refuse a layer that nobody could make on top of the one below it.
    pub(crate) fn check(
        self,
        layer: VoxelLayer,
        below: Option<VoxelLayer>,
    ) -> Result<(), &'static str> {
        match self {
            Self::Knapping if layer.is_empty() || layer == Pattern::WHOLE => {
                Err("expected voxels to keep and voxels to strike off")
            },
            Self::Knapping => {
                let first = layer.voxels().take(1).collect();
                (layer.attached(&first) == layer).then_some(()).ok_or(
                    "the voxels to keep must share edges with each other",
                )
            },
            Self::Clay if layer.is_empty() => {
                Err("expected at least one voxel in every layer")
            },
            Self::Clay => below
                .is_none_or(|below| {
                    let resting = layer - (layer - below);
                    layer.attached(&resting) == layer
                })
                .then_some(())
                .ok_or("every part of a layer must rest on the one below"),
        }
    }

    /// How far one stroke reaches around the aimed voxel. A finger is wider than an edge.
    const fn reach(self) -> u8 {
        match self {
            Self::Knapping => 0,
            Self::Clay => 1,
        }
    }
}

/// A blank whose shape has been chosen, with the progress of the work on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blank {
    /// The finished piece, which also names the pattern.
    pub output: ItemId,
    /// The layer in work, counted from the ground. Everything below it is finished.
    pub layer: u8,
    /// What is left of a stone, or the clay that already lies in this layer.
    pub voxels: VoxelLayer,
}

impl Inventory {
    /// Check the main hand for something that can do this work.
    pub fn can_work(&self, content: &Content, work: Work) -> bool {
        self.mining_tool()
            .def(&content.items)
            .is_some_and(|def| content.patterns.is_tool(def, work))
    }
}

/// A shape that one kind of blank can take.
#[derive(Clone, Debug, PartialEq, Eq, TypedBuilder)]
pub struct Pattern {
    pub blank: BlockId,
    pub output: ItemId,
    pub work: Work,
    /// The finished piece from the ground up. A stone has a single layer.
    pub layers: Arc<[VoxelLayer]>,
}

impl Pattern {
    /// The bounds of every stone blank, one voxel thick in the middle of its cell.
    pub const PLATE: ShapeBox = ShapeBox {
        min: [3, 0, 3],
        max: [13, 1, 13],
    };
    /// All voxels of the plate.
    pub const WHOLE: VoxelLayer = {
        const ROW: u16 = 0x1ff8;
        VoxelLayer([
            0, 0, 0, ROW, ROW, ROW, ROW, ROW, ROW, ROW, ROW, ROW, ROW, 0, 0, 0,
        ])
    };
    /// The voxels in one piece of clay.
    const PER_PIECE: u32 = 25;

    /// Choose this shape for a blank that nobody has worked on.
    pub fn start(&self) -> Blank {
        Blank {
            output: self.output,
            layer: 0,
            voxels: match self.work {
                Work::Knapping => Self::WHOLE,
                Work::Clay => VoxelLayer::default(),
            },
        }
    }

    /// The shape can still change until the first stroke.
    pub fn is_untouched(&self, blank: &Blank) -> bool {
        *blank == self.start()
    }

    /// Look up what the layer in work has to become. Nothing follows the last one.
    fn goal(&self, blank: &Blank) -> VoxelLayer {
        let layer = self.layers.get(usize::from(blank.layer));
        layer.copied().unwrap_or_default()
    }

    /// Find the voxels of this layer that still have to go, or those that are missing.
    pub fn todo(&self, blank: &Blank) -> VoxelLayer {
        let goal = self.goal(blank);
        match self.work {
            Work::Knapping => blank.voxels - goal,
            Work::Clay => goal - blank.voxels,
        }
    }

    /// Stack up everything that lies in the cell now.
    pub fn built(&self, blank: &Blank) -> Vec<VoxelLayer> {
        let finished = self.layers.iter().take(usize::from(blank.layer));
        finished.chain([&blank.voxels]).copied().collect()
    }

    /// Do one stroke of work at a voxel of the cell. Nothing happens where no work is left.
    ///
    /// Stone breaks off together with everything that loses its hold on the shape.
    /// Clay goes only where it belongs, and a full layer lets the next one begin.
    pub fn shape(&self, blank: Blank, at: (u8, u8)) -> Option<Blank> {
        let reach = self.work.reach();
        let todo = self.todo(&blank);
        let touched: VoxelLayer = todo
            .voxels()
            .filter(|&(x, z)| {
                x.abs_diff(at.0) <= reach && z.abs_diff(at.1) <= reach
            })
            .collect();
        if touched.is_empty() || at.0.max(at.1) >= VoxelLayer::SIZE {
            return None;
        }
        Some(match self.work {
            Work::Knapping => Blank {
                voxels: (blank.voxels - touched).attached(&self.goal(&blank)),
                ..blank
            },
            Work::Clay if touched == todo => Blank {
                layer: blank.layer + 1,
                voxels: VoxelLayer::default(),
                ..blank
            },
            Work::Clay => Blank {
                voxels: blank.voxels.voxels().chain(touched.voxels()).collect(),
                ..blank
            },
        })
    }

    /// Check whether only the finished piece is left.
    pub fn is_done(&self, blank: &Blank) -> bool {
        match self.work {
            Work::Knapping => blank.voxels == self.goal(blank),
            Work::Clay => usize::from(blank.layer) >= self.layers.len(),
        }
    }

    /// Check that somebody can still finish this work, which may come from an old save.
    pub fn fits(&self, blank: &Blank) -> bool {
        // Nothing fits above the last layer, where there is no goal.
        let goal = self.goal(blank);
        let voxels = blank.voxels;
        voxels != goal
            && match self.work {
                Work::Knapping => {
                    Self::WHOLE.covers(&voxels)
                        && voxels.covers(&goal)
                        && voxels.attached(&goal) == voxels
                },
                Work::Clay => goal.covers(&voxels),
            }
    }

    /// Count the pieces of material in the work so far. Laying down the blank took the first.
    ///
    /// The rest of the work keeps what it still needs, so the last piece goes in with the
    /// last stroke. Whoever has the exact amount never stands there with empty hands.
    pub fn material(&self, blank: &Blank) -> u16 {
        match self.work {
            Work::Knapping => 1,
            Work::Clay => {
                let [whole, built] =
                    [&*self.layers, &self.built(blank)].map(|layers| {
                        layers.iter().map(VoxelLayer::count).sum::<u32>()
                    });
                let [whole, left] = [whole, whole.saturating_sub(built)]
                    .map(|voxels| voxels.div_ceil(Self::PER_PIECE));
                // Sixteen full layers need 164 pieces.
                (whole - left).max(1) as u16
            },
        }
    }

    /// Bound everything that one stroke at this voxel reaches.
    pub fn stroke(&self, blank: &Blank, (x, z): (u8, u8)) -> ShapeBox {
        let reach = self.work.reach();
        let low = |at: u8| at.saturating_sub(reach);
        let high = |at: u8, by| at.saturating_add(by).min(VoxelLayer::SIZE);
        ShapeBox {
            min: [low(x), blank.layer, low(z)],
            max: [high(x, reach + 1), high(blank.layer, 1), high(z, reach + 1)],
        }
    }

    /// Bound what a player can aim at: the plate, or the clay up to the layer in work.
    pub fn bounds(&self, blank: &Blank) -> ShapeBox {
        if self.work == Work::Knapping {
            return Self::PLATE;
        }
        // A stroke beside the widest layer still reaches its edge.
        let voxels = self.layers.iter().copied().flat_map(VoxelLayer::voxels);
        let ShapeBox { min, max } = voxels
            .map(|voxel| self.stroke(blank, voxel))
            .reduce(ShapeBox::union)
            .expect("no layer is empty");
        ShapeBox {
            min: [min[0], 0, min[2]],
            max,
        }
    }

    /// Find the voxel under a ray that reaches the blank in this cell.
    ///
    /// Clay offers the nearest voxel that it still misses. Without one in the way, gaps
    /// count too, so that the aim does not fall through to the ground.
    pub fn aimed(
        &self,
        blank: &Blank,
        ray: &Ray,
        pos: BlockPos,
    ) -> Option<(u8, u8)> {
        let bounds = self.bounds(blank);
        let entry = ray.enter(&bounds.to_aabb(pos))?;
        let mut local = (entry - pos.0.as_dvec3()) * 16.;
        if self.work == Work::Clay {
            let missing = self.todo(blank).voxels().filter_map(|(x, z)| {
                let voxel = ShapeBox::from([x, blank.layer, z]);
                let entry = ray.enter(&voxel.to_aabb(pos))?;
                Some((entry.distance_squared(ray.origin), (x, z)))
            });
            let nearest = missing.min_by(|(a, _), (b, _)| a.total_cmp(b));
            if let Some((_, voxel)) = nearest {
                return Some(voxel);
            }
            // Clay goes onto the layer below, unless the ray has passed that plane already.
            let steps = (f64::from(blank.layer) - local.y) / ray.dir.y;
            if steps.is_finite() && steps > 0. {
                local += ray.dir * steps;
            }
        }
        let [west, _, north] = bounds.min;
        let [east, _, south] = bounds.max;
        // A point on the rim belongs to the voxel inside.
        #[expect(clippy::cast_sign_loss, reason = "clamped to the bounds")]
        let voxel = |at: f64, low: u8, high: u8| {
            (at.floor().clamp(low.into(), (high - 1).into())) as u8
        };
        Some((voxel(local.x, west, east), voxel(local.z, north, south)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{DVec3, IVec3};

    impl VoxelLayer {
        /// Fill a rectangle that includes both corners.
        fn block((x0, z0): (u8, u8), (x1, z1): (u8, u8)) -> Self {
            (z0..=z1)
                .flat_map(|z| (x0..=x1).map(move |x| (x, z)))
                .collect()
        }

        /// Fill only the rim of a rectangle that includes both corners.
        fn ring((x0, z0): (u8, u8), (x1, z1): (u8, u8)) -> Self {
            Self::block((x0, z0), (x1, z1))
                - Self::block((x0 + 1, z0 + 1), (x1 - 1, z1 - 1))
        }
    }

    impl Pattern {
        /// Give a pattern of any craft the same blank and the same output.
        fn of(work: Work, layers: &[VoxelLayer]) -> Self {
            Self::builder()
                .blank(BlockId(1))
                .output(ItemId(1))
                .work(work)
                .layers(layers.into())
                .build()
        }

        /// Keep a square of two by two voxels in the middle of the plate.
        fn square() -> Self {
            let kept = VoxelLayer::block((7, 7), (8, 8));
            Self::of(Work::Knapping, &[kept])
        }

        /// Build a bowl from a floor, two layers of wall and a wider rim.
        fn bowl() -> Self {
            let wall = VoxelLayer::ring((5, 5), (10, 10));
            let lip = VoxelLayer::ring((4, 4), (11, 11));
            let rim = wall.voxels().chain(lip.voxels()).collect();
            let floor = VoxelLayer::block((5, 5), (10, 10));
            Self::of(Work::Clay, &[floor, wall, wall, rim])
        }

        /// Leave exactly these voxels in the layer in work.
        fn with(&self, layer: u8, voxels: VoxelLayer) -> Blank {
            Blank {
                layer,
                voxels,
                ..self.start()
            }
        }
    }

    impl Ray {
        /// Look from a point relative to a cell towards another one.
        fn between(pos: BlockPos, from: DVec3, to: DVec3) -> Self {
            Self {
                origin: pos.0.as_dvec3() + from,
                dir: (to - from).normalize(),
                max_dist: 8.,
            }
        }
    }

    /// The bit pattern of a whole plate and its box describe the same hundred voxels.
    #[test]
    fn whole_plate_fills_its_box() {
        let [x0, _, z0] = Pattern::PLATE.min;
        let [x1, _, z1] = Pattern::PLATE.max;
        let plate = VoxelLayer::block((x0, z0), (x1 - 1, z1 - 1));
        assert_eq!(Pattern::WHOLE, plate);
        assert_eq!(plate.count(), 100);
        assert_eq!(plate.voxels().collect::<VoxelLayer>(), plate);
        // Nothing beyond the edge exists, and asking for it is harmless.
        assert!(!plate.has(16, 5) && !plate.has(5, 16) && !plate.has(255, 255));
        let empty: VoxelLayer =
            [(16, 0), (0, 16), (200, 200)].into_iter().collect();
        assert_eq!(empty, VoxelLayer::default());
    }

    /// The shape resists, gaps give nothing, and only one voxel goes per strike.
    #[test]
    fn a_strike_takes_only_waste() {
        let pattern = Pattern::square();
        let whole = pattern.start();
        assert_eq!(whole, pattern.with(0, Pattern::WHOLE));
        for kept in [(7, 7), (8, 8)] {
            assert_eq!(pattern.shape(whole, kept), None);
        }
        for outside in [(2, 7), (13, 7), (7, 0), (40, 7)] {
            assert_eq!(pattern.shape(whole, outside), None);
        }
        assert_eq!(pattern.todo(&whole).count(), 96);
        let next = pattern.shape(whole, (3, 3)).unwrap();
        assert_eq!(next.voxels.count(), 99);
        assert!(!next.voxels.has(3, 3) && pattern.todo(&whole).has(3, 3));
        assert_eq!(pattern.shape(next, (3, 3)), None);
        assert_eq!(pattern.todo(&next).count(), 95);
        // The whole plate came out of one stone, whatever is left of it.
        assert_eq!((pattern.material(&whole), pattern.material(&next)), (1, 1));
        assert!(pattern.is_untouched(&whole) && !pattern.is_untouched(&next));
        assert_eq!(pattern.bounds(&next), Pattern::PLATE);
        assert_eq!(pattern.stroke(&whole, (3, 12)), ShapeBox::from([3, 0, 12]));
    }

    /// The rest of the plate falls with the last edge that held it, corners do not count.
    #[test]
    fn severed_waste_falls_at_once() {
        let pattern = Pattern::square();
        let rim = [
            (7, 6),
            (8, 6),
            (7, 9),
            (8, 9),
            (6, 7),
            (6, 8),
            (9, 7),
            (9, 8),
        ];
        let mut blank = pattern.start();
        for (struck, at) in rim.into_iter().enumerate() {
            assert!(!pattern.is_done(&blank));
            // The whole outside still hangs on the edges that are left.
            assert_eq!(blank.voxels.count(), 100 - struck as u32);
            blank = pattern.shape(blank, at).unwrap();
        }
        // Four voxels still touched the corners of the square.
        assert!(pattern.is_done(&blank));
        assert!(pattern.todo(&blank).is_empty());

        // A cut across the plate drops one side only.
        let mut blank = pattern.start();
        for x in 3..13 {
            blank = pattern.shape(blank, (x, 5)).unwrap();
        }
        assert_eq!(blank.voxels.count(), 70);
        assert!(blank.voxels.has(3, 6) && !blank.voxels.has(3, 4));
    }

    /// Only shapes in one piece that need work and leave the rest of the plate are patterns.
    #[test]
    fn useless_shapes_are_rejected() {
        let is_valid = |voxels: &[(u8, u8)]| {
            let kept = voxels.iter().copied().collect();
            Work::Knapping.check(kept, None).is_ok()
        };
        let whole: Vec<_> = Pattern::WHOLE.voxels().collect();
        for useless in [&[][..], &whole, &[(5, 5), (6, 6)], &[(5, 5), (7, 5)]] {
            assert!(!is_valid(useless), "{useless:?}");
        }
        for useful in [&[(5, 5)][..], &[(5, 5), (6, 5), (6, 6)], &whole[1..]] {
            assert!(is_valid(useful), "{useful:?}");
        }
    }

    /// Every part of a layer needs something below, though it may stand far out.
    #[test]
    fn clay_must_not_float() {
        let below = VoxelLayer::block((5, 5), (6, 6));
        let is_valid = |voxels: &[(u8, u8)], below| {
            let layer = voxels.iter().copied().collect();
            Work::Clay.check(layer, below).is_ok()
        };
        // Whatever lies on the ground holds, in as many parts as it likes.
        assert!(is_valid(&[(0, 0), (9, 9)], None));
        assert!(!is_valid(&[], None) && !is_valid(&[], Some(below)));
        for (voxels, expected) in [
            (&[(5, 5)][..], true),
            // A lip reaches out by any length from the voxel that rests.
            (&[(6, 6), (7, 6), (8, 6)], true),
            // Two parts that rest on their own.
            (&[(5, 5), (6, 6)], true),
            (&[(8, 8)], false),
            // The second part touches the first one at a corner only.
            (&[(6, 6), (7, 7)], false),
            (&[(5, 5), (9, 5)], false),
        ] {
            assert_eq!(is_valid(voxels, Some(below)), expected, "{voxels:?}");
        }
    }

    /// Saved voxels must still lead to the shape by at least one strike.
    #[test]
    fn only_workable_voxels_fit() {
        let pattern = Pattern::square();
        let fits = |voxels: VoxelLayer| pattern.fits(&pattern.with(0, voxels));
        let shape = VoxelLayer::block((7, 7), (8, 8));
        assert!(fits(Pattern::WHOLE));
        assert!(fits(VoxelLayer::block((7, 7), (9, 8))));
        assert!(!fits(shape));
        assert!(!fits(VoxelLayer::default()));
        // A part of the shape is missing.
        assert!(!fits(VoxelLayer::block((8, 7), (11, 8))));
        // Something lies beside the shape without any hold.
        let torn = shape.voxels().chain([(3, 3)]).collect();
        assert!(!fits(torn));
        // The plate has no voxels there.
        assert!(!fits(VoxelLayer::block((2, 7), (8, 8))));
        // A stone has a single layer.
        assert!(!pattern.fits(&pattern.with(1, Pattern::WHOLE)));
    }

    /// Saved clay fits only as an unfinished part of its own layer.
    #[test]
    fn only_unfinished_layers_fit() {
        let pattern = Pattern::bowl();
        let floor = VoxelLayer::block((5, 5), (10, 10));
        let wall = VoxelLayer::ring((5, 5), (10, 10));
        let fits = |layer, voxels| pattern.fits(&pattern.with(layer, voxels));
        assert!(fits(0, VoxelLayer::default()));
        assert!(fits(0, wall));
        // A single voxel in the middle of a layer is progress like any other.
        assert!(fits(1, [(5, 8)].into_iter().collect()));
        assert!(fits(3, wall));
        // The next layer would have begun with the last voxel.
        assert!(!fits(0, floor) && !fits(1, wall));
        // The hollow of the bowl stays empty.
        assert!(!fits(1, [(7, 7)].into_iter().collect()));
        for beyond in [4, 5, 16, 255] {
            assert!(!fits(beyond, VoxelLayer::default()), "layer {beyond}");
        }
    }

    /// A dab covers three by three voxels, and clay sticks only where the shape needs it.
    #[test]
    fn a_dab_fills_only_the_shape() {
        let pattern = Pattern::bowl();
        let start = pattern.start();
        assert!(pattern.is_untouched(&start) && start.voxels.is_empty());
        assert_eq!(pattern.todo(&start).count(), 36);
        for (at, filled) in [
            ((7, 7), VoxelLayer::block((6, 6), (8, 8))),
            // Over the edge, and beside it by a single voxel.
            ((5, 5), VoxelLayer::block((5, 5), (6, 6))),
            ((4, 7), VoxelLayer::block((5, 6), (5, 8))),
            ((11, 11), VoxelLayer::block((10, 10), (10, 10))),
        ] {
            let next = pattern.shape(start, at).unwrap();
            assert_eq!(next, pattern.with(0, filled), "{at:?}");
            assert!(!pattern.is_untouched(&next));
            // The same dab again finds nothing to do.
            assert_eq!(pattern.shape(next, at), None, "{at:?}");
        }
        for far in [(3, 7), (12, 12), (0, 0), (15, 15), (255, 255)] {
            assert_eq!(pattern.shape(start, far), None, "{far:?}");
        }
        // The edge of a full cell is not in reach from the next cell.
        let whole = VoxelLayer::block((0, 0), (15, 15));
        let whole = Pattern::of(Work::Clay, &[whole]);
        assert!(whole.shape(whole.start(), (15, 15)).is_some());
        for beside in [(16, 7), (7, 16)] {
            assert_eq!(whole.shape(whole.start(), beside), None);
        }
        // The hollow gives no hold either, unless a wall is in reach.
        let wall = pattern.with(1, VoxelLayer::default());
        assert_eq!(pattern.shape(wall, (7, 7)), None);
        let reached = pattern.shape(wall, (6, 7)).unwrap();
        assert_eq!(reached.voxels, VoxelLayer::block((5, 6), (5, 8)));
    }

    /// The last voxel of a layer opens the next one, and the last layer ends the work.
    #[test]
    fn full_layers_raise_the_work() {
        let pattern = Pattern::bowl();
        let mut blank = pattern.start();
        let mut dabs = 0;
        for layer in 0..4 {
            assert_eq!((blank.layer, blank.voxels.count()), (layer, 0));
            let built = pattern.built(&blank);
            assert_eq!(built.len(), usize::from(layer) + 1);
            assert_eq!(
                built[..usize::from(layer)],
                pattern.layers[..usize::from(layer)]
            );
            while blank.layer == layer {
                assert!(!pattern.is_done(&blank) && pattern.fits(&blank));
                let at = pattern.todo(&blank).voxels().next().unwrap();
                blank = pattern.shape(blank, at).unwrap();
                dabs += 1;
            }
        }
        assert!(pattern.is_done(&blank) && dabs > 4);
        assert!(!pattern.fits(&blank));
        assert!(pattern.todo(&blank).is_empty());
        assert_eq!(pattern.shape(blank, (7, 7)), None);
    }

    /// The first piece comes with the lump, and the last one goes in with the last voxel.
    #[test]
    fn clay_is_counted_in_pieces() {
        let pattern = Pattern::bowl();
        let used = |layer, count| {
            let layers = pattern.layers.get(usize::from(layer)).unwrap();
            let voxels = layers.voxels().take(count).collect();
            pattern.material(&pattern.with(layer, voxels))
        };
        // The floor has 36 voxels, each layer of the wall 20 and the rim 48. Together
        // they need five pieces, one more whenever 75, 50, 25 and no voxels are left.
        for (layer, count, pieces) in [
            (0, 0, 1),
            (0, 35, 1),
            (1, 12, 1),
            (1, 13, 2),
            (2, 17, 2),
            (2, 18, 3),
            (3, 22, 3),
            (3, 23, 4),
            (3, 47, 4),
        ] {
            assert_eq!(used(layer, count), pieces, "{count} in layer {layer}");
        }
        let done = pattern.with(4, VoxelLayer::default());
        assert_eq!(pattern.material(&done), 5);
        // Nothing overflows, not even in a solid block.
        let solid = [VoxelLayer::block((0, 0), (15, 15)); 16];
        let solid = Pattern::of(Work::Clay, &solid);
        let done = solid.with(16, VoxelLayer::default());
        assert_eq!(solid.material(&done), 164);
    }

    /// Every voxel can be aimed at from above, near the origin and at both borders.
    #[test]
    fn aim_finds_every_voxel() {
        let pattern = Pattern::square();
        let blank = pattern.start();
        for cell in [
            IVec3::ZERO,
            IVec3::new(-1, 160, -1),
            IVec3::new(31, 31, 32),
            IVec3::new(29_999_983, 200, -29_999_984),
        ] {
            let pos = BlockPos(cell);
            for (x, z) in Pattern::WHOLE.voxels() {
                let voxel = DVec3::new(f64::from(x), 1., f64::from(z));
                // Stay a little inside the corners of the voxel.
                for corner in [0.02, 0.5, 0.98] {
                    let to = (voxel + DVec3::new(corner, 0., corner)) / 16.;
                    for from in [DVec3::Y * 2., DVec3::new(-2., 1.6, 1.5)] {
                        let ray = Ray::between(pos, from, to);
                        assert_eq!(
                            pattern.aimed(&blank, &ray, pos),
                            Some((x, z)),
                            "{pos:?} from {from:?}"
                        );
                    }
                }
            }
        }
    }

    /// A ray that reaches a side belongs to the outermost voxel, and a miss to none.
    #[test]
    fn aim_clamps_to_the_rim() {
        let pattern = Pattern::square();
        let blank = pattern.start();
        let pos = BlockPos(IVec3::new(-5, 70, 9));
        let height = 0.5 / 16.;
        for (from, to, expected) in [
            ([-1., height, 0.5], [0.5, height, 0.5], Some((3, 8))),
            ([2., height, 0.5], [0.5, height, 0.5], Some((12, 8))),
            ([0.5, height, -1.], [0.5, height, 0.5], Some((8, 3))),
            ([0.5, height, 2.], [0.5, height, 0.5], Some((8, 12))),
            ([0.5, 1., 0.5], [3., 1., 0.5], None),
            ([0.05, 1., 0.05], [0.05, 0., 0.05], None),
        ] {
            let ray = Ray::between(pos, DVec3::from(from), DVec3::from(to));
            assert_eq!(pattern.aimed(&blank, &ray, pos), expected, "{from:?}");
        }
    }

    /// Beside the missing voxels, the aim follows the bottom of the layer in work.
    #[test]
    fn aim_on_clay_follows_the_layer() {
        let pattern = Pattern::bowl();
        // All strokes together reach one voxel around the rim, the widest layer.
        let reach = VoxelLayer::block((3, 3), (12, 12));
        for cell in [
            IVec3::ZERO,
            IVec3::new(-33, 160, 31),
            IVec3::new(29_999_983, 200, -29_999_984),
        ] {
            let pos = BlockPos(cell);
            for (layer, &full) in (0..).zip(&*pattern.layers) {
                // Nothing is missing that could stand in the way.
                let blank = pattern.with(layer, full);
                assert_eq!(
                    pattern.bounds(&blank),
                    ShapeBox {
                        min: [3, 0, 3],
                        max: [13, layer + 1, 13],
                    }
                );
                for (x, z) in reach.voxels() {
                    let at = DVec3::new(
                        f64::from(x) + 0.5,
                        f64::from(layer),
                        f64::from(z) + 0.5,
                    ) / 16.;
                    for from in [
                        DVec3::new(0.5, 2.6, 0.5),
                        DVec3::new(-1.5, 1.6, 0.5),
                        DVec3::new(2.5, 1.6, 0.4),
                        DVec3::new(0.6, 1.6, -1.5),
                        DVec3::new(0.4, 1.6, 2.5),
                    ] {
                        let ray = Ray::between(pos, from, at);
                        assert_eq!(
                            pattern.aimed(&blank, &ray, pos),
                            Some((x, z)),
                            "layer {layer} of {pos:?} from {from:?}"
                        );
                    }
                }
            }
        }
    }

    /// Whatever part of a missing voxel a player points at, the aim finds it first.
    #[test]
    fn aim_on_clay_finds_the_missing_voxel() {
        let pattern = Pattern::bowl();
        for cell in [
            IVec3::new(-33, 160, 31),
            IVec3::new(29_999_983, 200, -29_999_984),
        ] {
            let pos = BlockPos(cell);
            for (layer, &full) in (0..).zip(&*pattern.layers) {
                for (x, z) in full.voxels() {
                    let gap = [(x, z)].into_iter().collect();
                    let blank = pattern.with(layer, full - gap);
                    let low = DVec3::new(x.into(), layer.into(), z.into());
                    // The middle, the upper half of a side and two corners of the top.
                    for part in [
                        DVec3::splat(0.5),
                        DVec3::new(0.1, 0.9, 0.5),
                        DVec3::new(0.1, 0.99, 0.1),
                        DVec3::new(0.9, 0.99, 0.9),
                    ] {
                        let at = (low + part) / 16.;
                        for from in [
                            DVec3::new(0.5, 2.6, 0.5),
                            DVec3::new(-3.5, 1.6, 0.5),
                            DVec3::new(2.5, 0.9, 0.4),
                            DVec3::new(0.6, 1.6, -3.5),
                            DVec3::new(0.4, 0.9, 2.5),
                        ] {
                            let ray = Ray::between(pos, from, at);
                            assert_eq!(
                                pattern.aimed(&blank, &ray, pos),
                                Some((x, z)),
                                "layer {layer} of {pos:?} from {from:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// Rays along the ground and from below still find the nearest voxel.
    #[test]
    fn flat_rays_stay_on_the_clay() {
        let pattern = Pattern::bowl();
        let blank = pattern.with(3, VoxelLayer::default());
        let pos = BlockPos(IVec3::new(-5, 70, 9));
        for (from, to, expected) in [
            // The finished wall lies in the way, below the layer in work.
            ([-1., 0.1, 0.5], [0.5, 0.1, 0.5], Some((3, 8))),
            ([0.5, 0.1, 2.], [0.5, 0.1, 0.5], Some((8, 12))),
            // Level with the layer, the near side of the rim hides the far one.
            ([-1., 0.22, 0.5], [0.5, 0.22, 0.5], Some((4, 8))),
            ([2., 0.22, 0.5], [0.5, 0.2199, 0.5], Some((11, 8))),
            // Out of the hollow, from a pit beside the bowl.
            ([-0.5, 0., 0.5], [0.5, 0.21, 0.5], Some((10, 8))),
            // Level again, past a corner of the rim but not of all strokes.
            ([-1., 0.22, 0.24], [0.5, 0.22, 0.24], Some((3, 3))),
            // Over the bowl and past its corner.
            ([-1., 0.3, 0.5], [2., 0.3, 0.5], None),
            ([0.1, 1., 0.1], [0.1, 0., 0.1], None),
        ] {
            let ray = Ray::between(pos, DVec3::from(from), DVec3::from(to));
            assert_eq!(
                pattern.aimed(&blank, &ray, pos),
                expected,
                "from {from:?} to {to:?}"
            );
        }
    }

    /// One stroke never leaves the cell, not even in its corners.
    #[test]
    fn strokes_end_at_the_edge() {
        let solid = VoxelLayer::block((0, 0), (15, 15));
        let pattern = Pattern::of(Work::Clay, &[solid; 16]);
        for (layer, at, min, max) in [
            (0, (0, 0), [0, 0, 0], [2, 1, 2]),
            (15, (15, 15), [14, 15, 14], [16, 16, 16]),
            (7, (8, 3), [7, 7, 2], [10, 8, 5]),
        ] {
            let blank = pattern.with(layer, VoxelLayer::default());
            assert_eq!(pattern.stroke(&blank, at), ShapeBox { min, max });
        }
        let last = pattern.with(15, VoxelLayer::default());
        assert_eq!(pattern.bounds(&last), ShapeBox::FULL);
    }

    /// Each open side of each voxel lies under exactly one rectangle, and nothing else does.
    #[test]
    fn faces_cover_every_open_side_once() {
        let mut rng = fastrand::Rng::with_seed(11);
        let mut random = |density: f32| -> Vec<VoxelLayer> {
            (0..rng.u8(1..=16))
                .map(|_| {
                    VoxelLayer::block((0, 0), (15, 15))
                        .voxels()
                        .filter(|_| rng.f32() < density)
                        .collect()
                })
                .collect()
        };
        let mut shapes = vec![
            Pattern::bowl().layers.to_vec(),
            vec![VoxelLayer::block((0, 0), (15, 15)); 16],
            vec![VoxelLayer::default(); 3],
            Vec::new(),
        ];
        shapes.extend([0.05, 0.3, 0.6, 0.95].map(&mut random));
        for layers in shapes {
            let has = |at: IVec3| {
                let [x, y, z] = at.to_array().map(|at| u8::try_from(at).ok());
                x.zip(z).is_some_and(|(x, z)| {
                    y.and_then(|y| layers.get(usize::from(y)))
                        .is_some_and(|layer| layer.has(x, z))
                })
            };
            let mut covered = std::collections::HashMap::new();
            for VoxelFace { face, bounds } in VoxelLayer::faces(&layers) {
                let [min, max] =
                    [bounds.min, bounds.max].map(|at| at.map(i32::from));
                for x in min[0]..max[0] {
                    for y in min[1]..max[1] {
                        for z in min[2]..max[2] {
                            let at = IVec3::new(x, y, z);
                            *covered.entry((face, at)).or_insert(0) += 1;
                        }
                    }
                }
            }
            assert!(covered.values().all(|&count| count == 1));
            let mut open = 0;
            for (y, layer) in layers.iter().enumerate() {
                for (x, z) in layer.voxels() {
                    let at = IVec3::new(x.into(), y as i32, z.into());
                    for face in Face::ALL {
                        let shows = !has(at + face.normal());
                        assert_eq!(covered.contains_key(&(face, at)), shows);
                        open += usize::from(shows);
                    }
                }
            }
            assert_eq!(covered.len(), open);
        }
    }

    /// A solid shape needs one rectangle per side, and a hollow one also shows its inside.
    #[test]
    fn faces_are_merged() {
        let solid = [VoxelLayer::block((3, 4), (12, 9)); 5];
        let faces = VoxelLayer::faces(&solid);
        assert_eq!(faces.len(), 6);
        let hull = ShapeBox {
            min: [3, 0, 4],
            max: [13, 5, 10],
        };
        for (expected, VoxelFace { face, bounds }) in
            Face::ALL.into_iter().zip(faces)
        {
            assert_eq!(face, expected);
            // Only the outermost voxels lie behind each side.
            let mut slice = hull;
            for (axis, step) in face.normal().to_array().into_iter().enumerate()
            {
                match step {
                    1 => slice.min[axis] = hull.max[axis] - 1,
                    -1 => slice.max[axis] = hull.min[axis] + 1,
                    _ => {},
                }
            }
            assert_eq!(bounds, slice, "{face:?}");
        }
        // Four walls outside and inside, the floor below and in between, and the rim.
        let hollow = [
            VoxelLayer::block((4, 4), (11, 11)),
            VoxelLayer::ring((4, 4), (11, 11)),
        ];
        assert_eq!(VoxelLayer::faces(&hollow).len(), 4 + 4 + 2 + 4);
    }
}
