use glam::DVec3;

use crate::{Aabb, BlockPos, Face};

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
    /// Intersect the three slab intervals and keep the last entering plane.
    fn entry(&self, bounds: &Aabb) -> Option<(f64, Face)> {
        let mut near = f64::NEG_INFINITY;
        let mut far = f64::INFINITY;
        let mut face = None;
        for axis in 0..3 {
            let origin = self.origin[axis];
            let dir = self.dir[axis];
            if dir == 0. {
                // Parallel rays use the same half-open convention as cell lookup.
                if origin < bounds.min[axis] || origin >= bounds.max[axis] {
                    return None;
                }
                continue;
            }
            let a = (bounds.min[axis] - origin) / dir;
            let b = (bounds.max[axis] - origin) / dir;
            // Strict comparison retains the first axis at a tied corner.
            if a.min(b) > near {
                near = a.min(b);
                face = Some(Face::entry(axis, dir.signum() as i32));
            }
            far = far.min(a.max(b));
        }
        // Discard boxes enclosing the origin and edge-only contacts.
        (near >= 0. && near <= self.max_dist && near < far)
            .then_some((near, face?))
    }

    /// Find where a ray of unit direction enters these bounds from outside.
    pub(crate) fn enter(&self, bounds: &Aabb) -> Option<DVec3> {
        let (distance, _) = self.entry(bounds)?;
        Some(self.origin + self.dir * distance)
    }

    /// Measure how far away these bounds are, which is nothing from inside them.
    ///
    /// The direction needs unit length.
    pub fn distance(&self, bounds: &Aabb) -> Option<f64> {
        let inside = self.origin.cmpge(bounds.min).all()
            && self.origin.cmplt(bounds.max).all();
        if inside {
            return Some(0.);
        }
        self.entry(bounds).map(|(distance, _)| distance)
    }

    /// Hit the first surface along the ray. The callback returns the block
    /// owning its geometry, which can differ from the cell being visited.
    pub fn cast(
        &self,
        boxes: impl Fn(BlockPos, &mut Vec<Aabb>) -> BlockPos,
    ) -> Option<RayHit> {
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

        let ray = Self { dir, ..*self };
        let mut scratch = Vec::new();
        let start = cell;
        loop {
            let pos = BlockPos(cell);
            if pos.in_world() {
                // A partial box can be ahead even in the origin cell. As before,
                // the origin cell itself has no entry face at distance zero.
                scratch.clear();
                // A floating plant occupies part of the fluid cell below its owner.
                let owner = boxes(pos, &mut scratch);
                if let Some((_, face)) = scratch
                    .iter()
                    .filter_map(|bounds| ray.entry(bounds))
                    .filter(|(distance, _)| cell != start || *distance > 0.)
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                {
                    return Some(RayHit { pos: owner, face });
                }
            }
            if next.min_element() > max_dist {
                return None;
            }
            let axis = next.min_position();
            // Cross tied planes together to skip cells touched only at an edge.
            let crossed = next.cmpeq(DVec3::splat(next[axis]));
            for i in 0..3 {
                if crossed.test(i) {
                    cell[i] = cell[i].checked_add(step[i])?;
                    next[i] += stride[i];
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ShapeBox;
    use glam::ivec3;

    impl ShapeBox {
        /// Limit ray fixtures to a single occupied cell that owns its shape.
        fn at(
            self,
            target: BlockPos,
        ) -> impl Fn(BlockPos, &mut Vec<Aabb>) -> BlockPos + Copy {
            move |pos, out| {
                if pos == target {
                    out.push(self.to_aabb(pos));
                }
                pos
            }
        }
    }

    /// A ray may enter the upper air from the side before striking the top.
    #[test]
    fn ray_hits_slab_top_face() {
        let slab = ShapeBox {
            min: [0; 3],
            max: [16, 8, 16],
        };
        let pos = BlockPos(ivec3(0, 0, 0));
        for origin in [DVec3::new(-0.25, 1., 0.5), DVec3::new(0.25, 0.75, 0.5)]
        {
            let ray = Ray {
                origin,
                dir: DVec3::new(1., -1., 0.),
                max_dist: 1.,
            };
            assert_eq!(
                ray.cast(slab.at(pos)),
                Some(RayHit {
                    pos,
                    face: Face::Up
                })
            );
            assert!(
                Ray {
                    max_dist: 0.3,
                    ..ray
                }
                .cast(slab.at(pos))
                .is_none()
            );
        }
    }

    /// Traversal must continue past the empty half of an occupied cell.
    #[test]
    fn ray_passes_through_empty_upper_half() {
        let slab = ShapeBox {
            min: [0; 3],
            max: [16, 8, 16],
        };
        let ray = Ray {
            origin: DVec3::new(-1., 0.75, 0.5),
            dir: DVec3::X,
            max_dist: 3.,
        };
        let pos = BlockPos(ivec3(0, 0, 0));
        assert!(ray.cast(slab.at(pos)).is_none());
        let wall = BlockPos(ivec3(1, 0, 0));
        let hit = ray.cast(|cell, out| {
            slab.at(pos)(cell, out);
            ShapeBox::FULL.at(wall)(cell, out);
            cell
        });
        assert_eq!(
            hit,
            Some(RayHit {
                pos: wall,
                face: Face::West
            })
        );
    }

    /// An inset wall listed first must not hide a closer floor in its cell.
    #[test]
    fn ray_keeps_nearest_entry_face() {
        let target = BlockPos(ivec3(0, 0, 0));
        let wall = ShapeBox {
            min: [12, 0, 0],
            max: [16; 3],
        };
        let floor = ShapeBox {
            min: [0; 3],
            max: [16, 8, 16],
        };
        let ray = Ray {
            origin: DVec3::new(-0.5, 1., 0.5),
            dir: DVec3::new(1., -0.5, 0.),
            max_dist: 2.,
        };
        let hit = ray.cast(|cell, out| {
            wall.at(target)(cell, out);
            floor.at(target)(cell, out);
            cell
        });
        assert_eq!(
            hit,
            Some(RayHit {
                pos: target,
                face: Face::Up
            })
        );
    }

    /// Losing the fractional origin puts the target beyond the exact reach.
    #[test]
    fn ray_hits_far_block() {
        let ray = Ray {
            origin: DVec3::new(29_000_000.5, 64.5, 0.5),
            dir: DVec3::X,
            max_dist: 2.5,
        };
        let target = BlockPos(ivec3(29_000_003, 64, 0));
        let hit = ray
            .cast(ShapeBox::FULL.at(target))
            .expect("exactly at reach");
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
        let solid = ShapeBox::FULL.at(target);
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
            .cast(ShapeBox::FULL.at(BlockPos(ivec3(-2, 0, 0))))
            .expect("exactly at reach");
        assert_eq!(hit.face, Face::East);
    }
}
