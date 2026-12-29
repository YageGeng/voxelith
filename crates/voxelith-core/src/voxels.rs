//! Layers of voxels, which fill a cell from the ground up, and the outside of a stack.
use std::ops::{BitOr, Sub};

use serde::{Deserialize, Serialize};

use crate::{Face, ShapeBox, VoxelFace};

/// One layer of 16 by 16 voxels inside a block.
///
/// A row keeps one bit per voxel from west to east, and the rows run from north to south.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct VoxelLayer(pub(crate) [u16; 16]);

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

impl BitOr for VoxelLayer {
    type Output = Self;

    /// Unite the voxels of both layers.
    fn bitor(mut self, other: Self) -> Self {
        for (row, other) in self.0.iter_mut().zip(other.0) {
            *row |= other;
        }
        self
    }
}

impl VoxelLayer {
    /// The voxels along each side of a cell.
    pub const SIZE: u8 = 16;
    /// A layer without any gap.
    pub const FULL: Self = Self([u16::MAX; 16]);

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
    pub(crate) fn covers(&self, other: &Self) -> bool {
        (*other - *self).is_empty()
    }

    /// Keep what hangs together with a part of this layer. Corners give no hold.
    pub(crate) fn attached(&self, part: &Self) -> Self {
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

#[cfg(test)]
mod tests {
    use glam::IVec3;

    use super::*;

    impl VoxelLayer {
        /// Fill a rectangle that includes both corners.
        pub(crate) fn block((x0, z0): (u8, u8), (x1, z1): (u8, u8)) -> Self {
            (z0..=z1)
                .flat_map(|z| (x0..=x1).map(move |x| (x, z)))
                .collect()
        }

        /// Fill only the rim of a rectangle that includes both corners.
        pub(crate) fn ring((x0, z0): (u8, u8), (x1, z1): (u8, u8)) -> Self {
            Self::block((x0, z0), (x1, z1))
                - Self::block((x0 + 1, z0 + 1), (x1 - 1, z1 - 1))
        }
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
        let wall = VoxelLayer::ring((5, 5), (10, 10));
        let rim = wall | VoxelLayer::ring((4, 4), (11, 11));
        let mut shapes = vec![
            // A bowl with a wide rim.
            vec![VoxelLayer::block((5, 5), (10, 10)), wall, wall, rim],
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
