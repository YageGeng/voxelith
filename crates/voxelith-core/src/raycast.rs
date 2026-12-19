use glam::Vec3;

use crate::{BlockPos, Face};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct RayHit {
    pub pos: BlockPos,
    pub face: Face,
}

/// A voxel query whose reach is measured in blocks regardless of direction length.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Ray {
    pub origin: Vec3,
    pub dir: Vec3,
    pub max_dist: f32,
}

impl Ray {
    /// Return the first solid cell entered. The starting cell has no entry face.
    pub fn cast(&self, is_solid: impl Fn(BlockPos) -> bool) -> Option<RayHit> {
        let Self {
            origin,
            dir,
            max_dist,
        } = *self;
        if !origin.is_finite() || !max_dist.is_finite() || max_dist < 0.0 {
            return None;
        }
        let dir = dir.try_normalize()?;
        let mut cell = origin.floor().as_ivec3();
        let step = dir.signum().as_ivec3();
        let stride = dir.abs().recip();
        let fraction = origin - origin.floor();
        let gap =
            Vec3::select(dir.cmpgt(Vec3::ZERO), Vec3::ONE - fraction, fraction);
        // Parallel axes never cross a plane, even when starting on that plane.
        let mut next =
            Vec3::select(dir.cmpeq(Vec3::ZERO), Vec3::INFINITY, gap * stride);

        while next.min_element() <= max_dist {
            let axis = next.min_position();
            // Cross tied planes together to skip cells touched only at an edge.
            let crossed = next.cmpeq(Vec3::splat(next[axis]));
            for i in 0..3 {
                if crossed.test(i) {
                    cell[i] = cell[i].checked_add(step[i])?;
                    next[i] += stride[i];
                }
            }
            let pos = BlockPos(cell);
            if pos.in_world() && is_solid(pos) {
                // Use the first tied axis for a deterministic entry face.
                let face = Face::entry(axis, step[axis]);
                return Some(RayHit { pos, face });
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::ivec3;

    /// Return the entry face and measure reach in blocks, even for scaled rays.
    #[test]
    fn raycast_hits_face() {
        let ray = Ray {
            origin: Vec3::splat(0.5),
            dir: Vec3::Z,
            max_dist: 8.0,
        };
        let target = BlockPos(ivec3(0, 0, 5));
        let solid = |pos| pos == target;
        let hit = ray.cast(solid).expect("in range");
        assert_eq!(hit.pos, target);
        assert_eq!(hit.face, Face::North);

        // Vary only reach or direction to isolate normalization and range checks.
        let short = Ray {
            max_dist: 4.0,
            ..ray
        };
        assert!(short.cast(solid).is_none());
        let scaled = Ray {
            dir: Vec3::Z * 2.0,
            ..short
        };
        assert!(scaled.cast(solid).is_none());
        let stationary = Ray {
            dir: Vec3::ZERO,
            ..ray
        };
        assert!(stationary.cast(solid).is_none());

        let west = Ray {
            dir: Vec3::NEG_X,
            max_dist: 1.5,
            ..ray
        };
        let hit = west
            .cast(|pos| pos == BlockPos(ivec3(-2, 0, 0)))
            .expect("exactly at reach");
        assert_eq!(hit.face, Face::East);
    }
}
