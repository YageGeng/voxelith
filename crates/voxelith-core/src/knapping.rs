//! Strike a shape out of a flat blank, one voxel at a time.
use serde::{Deserialize, Serialize};

use crate::{BlockId, BlockPos, Content, Inventory, ItemId, Ray, ShapeBox};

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

impl VoxelLayer {
    /// Look up one voxel. Everything beyond the edge is empty.
    pub fn has(&self, x: u8, z: u8) -> bool {
        self.0
            .get(usize::from(z))
            .is_some_and(|row| x < 16 && row >> x & 1 != 0)
    }

    /// Bound the place of one voxel at the bottom of a cell.
    pub fn part((x, z): (u8, u8)) -> ShapeBox {
        ShapeBox {
            min: [x, 0, z],
            max: [x + 1, 1, z + 1],
        }
    }

    /// Count the filled voxels.
    pub fn count(&self) -> u32 {
        self.0.iter().map(|row| row.count_ones()).sum()
    }

    /// Visit the filled voxels by X and Z, row by row.
    pub fn voxels(&self) -> impl Iterator<Item = (u8, u8)> + '_ {
        (0..16)
            .flat_map(|z| (0..16).map(move |x| (x, z)))
            .filter(|&(x, z)| self.has(x, z))
    }

    /// Check that nothing of the other layer is missing here.
    fn covers(&self, other: &Self) -> bool {
        self.0
            .iter()
            .zip(other.0)
            .all(|(row, other)| other & !row == 0)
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
}

/// A blank whose shape has been chosen. Any other blank is still whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blank {
    /// The finished piece, which also names the pattern.
    pub output: ItemId,
    /// Everything that has not been struck off yet.
    pub voxels: VoxelLayer,
}

impl Blank {
    /// The shape can still change until the first strike.
    pub fn is_whole(&self) -> bool {
        self.voxels == Pattern::WHOLE
    }
}

impl Inventory {
    /// Check the main hand for something that can strike a blank.
    pub fn holds_hammer(&self, content: &Content) -> bool {
        self.mining_tool()
            .def(&content.items)
            .is_some_and(|def| content.patterns.is_hammer(def))
    }
}

/// A shape that one kind of blank can take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pattern {
    pub blank: BlockId,
    pub output: ItemId,
    kept: VoxelLayer,
}

impl Pattern {
    /// The bounds of every blank, one voxel thick in the middle of its cell.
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

    /// Accept only a shape that takes work and that stays in one piece.
    pub(crate) fn new(
        blank: BlockId,
        output: ItemId,
        kept: VoxelLayer,
    ) -> Result<Self, &'static str> {
        if kept == VoxelLayer::default() || kept == Self::WHOLE {
            return Err("expected voxels to keep and voxels to strike off");
        }
        let first = kept.voxels().take(1).collect();
        if kept.attached(&first) != kept {
            return Err("the voxels to keep must share edges with each other");
        }
        Ok(Self {
            blank,
            output,
            kept,
        })
    }

    /// Tell a voxel that has to go from the shape and from the gaps.
    pub fn is_waste(&self, voxels: &VoxelLayer, (x, z): (u8, u8)) -> bool {
        voxels.has(x, z) && !self.kept.has(x, z)
    }

    /// Count the voxels that still have to go.
    pub fn waste(&self, voxels: &VoxelLayer) -> u32 {
        // Another pack may know a larger shape under the same name.
        voxels.count().saturating_sub(self.kept.count())
    }

    /// Strike off one voxel, together with everything that loses its hold on the shape.
    ///
    /// The shape itself resists, and a gap has nothing to give.
    pub fn strike(
        &self,
        voxels: VoxelLayer,
        at: (u8, u8),
    ) -> Option<VoxelLayer> {
        self.is_waste(&voxels, at).then(|| {
            let left: VoxelLayer =
                voxels.voxels().filter(|&voxel| voxel != at).collect();
            left.attached(&self.kept)
        })
    }

    /// Check whether only the shape is left.
    pub fn is_done(&self, voxels: &VoxelLayer) -> bool {
        *voxels == self.kept
    }

    /// Check that somebody can still finish these voxels, which may come from an old save.
    pub fn fits(&self, voxels: &VoxelLayer) -> bool {
        !self.is_done(voxels)
            && Self::WHOLE.covers(voxels)
            && voxels.covers(&self.kept)
            && voxels.attached(&self.kept) == *voxels
    }

    /// Find the voxel under a ray that reaches the plate of the blank in this cell.
    ///
    /// Gaps count too, so that the aim does not fall through to the ground.
    pub fn aimed(ray: &Ray, pos: BlockPos) -> Option<(u8, u8)> {
        let point = ray.enter(&Self::PLATE.to_aabb(pos))?;
        let local = (point - pos.0.as_dvec3()) * 16.;
        let [west, _, north] = Self::PLATE.min;
        let [east, _, south] = Self::PLATE.max;
        // A point on the rim belongs to the voxel inside.
        #[expect(clippy::cast_sign_loss, reason = "clamped to the plate")]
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
    }

    impl Pattern {
        /// Keep a square of two by two voxels in the middle of the plate.
        fn square() -> Self {
            let kept = VoxelLayer::block((7, 7), (8, 8));
            Self::new(BlockId(1), ItemId(1), kept).unwrap()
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
        let whole = Pattern::WHOLE;
        for kept in [(7, 7), (8, 8)] {
            assert_eq!(pattern.strike(whole, kept), None);
        }
        for outside in [(2, 7), (13, 7), (7, 0), (40, 7)] {
            assert_eq!(pattern.strike(whole, outside), None);
        }
        assert_eq!(pattern.waste(&whole), 96);
        let next = pattern.strike(whole, (3, 3)).unwrap();
        assert_eq!(next.count(), 99);
        assert!(!next.has(3, 3) && pattern.is_waste(&whole, (3, 3)));
        assert_eq!(pattern.strike(next, (3, 3)), None);
        assert_eq!(pattern.waste(&next), 95);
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
        let mut voxels = Pattern::WHOLE;
        for (struck, at) in rim.into_iter().enumerate() {
            assert!(!pattern.is_done(&voxels));
            // The whole outside still hangs on the edges that are left.
            assert_eq!(voxels.count(), 100 - struck as u32);
            voxels = pattern.strike(voxels, at).unwrap();
        }
        // Four voxels still touched the corners of the square.
        assert!(pattern.is_done(&voxels));
        assert_eq!(pattern.waste(&voxels), 0);

        // A cut across the plate drops one side only.
        let mut voxels = Pattern::WHOLE;
        for x in 3..13 {
            voxels = pattern.strike(voxels, (x, 5)).unwrap();
        }
        assert_eq!(voxels.count(), 70);
        assert!(voxels.has(3, 6) && !voxels.has(3, 4));
    }

    /// Only shapes in one piece that need work and leave the rest of the plate are patterns.
    #[test]
    fn useless_shapes_are_rejected() {
        let is_valid = |voxels: &[(u8, u8)]| {
            let kept = voxels.iter().copied().collect();
            Pattern::new(BlockId(1), ItemId(1), kept).is_ok()
        };
        let whole: Vec<_> = Pattern::WHOLE.voxels().collect();
        for useless in [&[][..], &whole, &[(5, 5), (6, 6)], &[(5, 5), (7, 5)]] {
            assert!(!is_valid(useless), "{useless:?}");
        }
        for useful in [&[(5, 5)][..], &[(5, 5), (6, 5), (6, 6)], &whole[1..]] {
            assert!(is_valid(useful), "{useful:?}");
        }
    }

    /// Saved voxels must still lead to the shape by at least one strike.
    #[test]
    fn only_workable_voxels_fit() {
        let pattern = Pattern::square();
        let fits = |voxels: VoxelLayer| pattern.fits(&voxels);
        assert!(fits(Pattern::WHOLE));
        assert!(fits(VoxelLayer::block((7, 7), (9, 8))));
        assert!(!fits(pattern.kept));
        assert!(!fits(VoxelLayer::default()));
        // A part of the shape is missing.
        assert!(!fits(VoxelLayer::block((8, 7), (11, 8))));
        // Something lies beside the shape without any hold.
        let torn = pattern.kept.voxels().chain([(3, 3)]).collect();
        assert!(!fits(torn));
        // The plate has no voxels there.
        assert!(!fits(VoxelLayer::block((2, 7), (8, 8))));
    }

    /// Every voxel can be aimed at from above, near the origin and at both borders.
    #[test]
    fn aim_finds_every_voxel() {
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
                            Pattern::aimed(&ray, pos),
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
            assert_eq!(Pattern::aimed(&ray, pos), expected, "{from:?}");
        }
    }
}
