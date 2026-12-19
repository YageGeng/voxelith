use glam::DVec3;

use crate::{BlockPos, Face};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct RayHit {
    pub pos: BlockPos,
    pub face: Face,
}

/// A voxel query whose reach is measured in blocks regardless of direction length.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Ray {
    pub origin: DVec3,
    pub dir: DVec3,
    pub max_dist: f64,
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
        // Keep the first crossing in f64 so distant rays retain their reach.
        let fraction = origin - origin.floor();
        let gap = DVec3::select(
            dir.cmpgt(DVec3::ZERO),
            DVec3::ONE - fraction,
            fraction,
        );
        // Parallel axes never cross a plane, even when starting on that plane.
        let mut next = DVec3::select(
            dir.cmpeq(DVec3::ZERO),
            DVec3::INFINITY,
            gap * stride,
        );

        while next.min_element() <= max_dist {
            let axis = next.min_position();
            // Cross tied planes together to skip cells touched only at an edge.
            let crossed = next.cmpeq(DVec3::splat(next[axis]));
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

    /// Losing the fractional origin puts the target beyond the exact reach.
    #[test]
    fn ray_hits_far_block() {
        let ray = Ray {
            origin: DVec3::new(29_000_000.5, 64.5, 0.5),
            dir: DVec3::X,
            max_dist: 2.5,
        };
        let target = BlockPos(ivec3(29_000_003, 64, 0));
        let hit = ray.cast(|pos| pos == target).expect("exactly at reach");
        assert_eq!(hit.pos, target);
        assert_eq!(hit.face, Face::West);
    }

    /// Return the entry face and measure reach in blocks, even for scaled rays.
    #[test]
    fn raycast_hits_face() {
        let ray = Ray {
            origin: DVec3::splat(0.5),
            dir: DVec3::Z,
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
            dir: DVec3::Z * 2.0,
            ..short
        };
        assert!(scaled.cast(solid).is_none());
        let stationary = Ray {
            dir: DVec3::ZERO,
            ..ray
        };
        assert!(stationary.cast(solid).is_none());

        let west = Ray {
            dir: DVec3::NEG_X,
            max_dist: 1.5,
            ..ray
        };
        let hit = west
            .cast(|pos| pos == BlockPos(ivec3(-2, 0, 0)))
            .expect("exactly at reach");
        assert_eq!(hit.face, Face::East);
    }
}
