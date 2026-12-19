use glam::{BVec3, DVec3, IVec3};

use crate::{BlockPos, WORLD_HEIGHT};

/// Double precision preserves sub-block offsets even near the world border.
/// The interior is half-open, so contact alone is not overlap.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Aabb {
    pub min: DVec3,
    pub max: DVec3,
}

/// Half-open integer ranges keep consecutive layers distinct at large X/Z.
#[derive(Copy, Clone)]
struct CellBounds {
    min: IVec3,
    end: IVec3,
}

impl From<&Aabb> for CellBounds {
    /// Round outward so touching a face alone does not include its cell.
    fn from(bounds: &Aabb) -> Self {
        Self {
            min: bounds.min.floor().as_ivec3(),
            end: bounds.max.ceil().as_ivec3(),
        }
    }
}

impl CellBounds {
    /// Stop at the first matching cell, treating out-of-world Y as air.
    fn any(&self, pred: &impl Fn(BlockPos) -> bool) -> bool {
        for y in self.min.y.max(0)..self.end.y.min(WORLD_HEIGHT) {
            for z in self.min.z..self.end.z {
                for x in self.min.x..self.end.x {
                    if pred(BlockPos(IVec3::new(x, y, z))) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

impl Aabb {
    /// Test whether a voxel matching the predicate overlaps the interior of the box.
    pub fn intersects(&self, pred: impl Fn(BlockPos) -> bool) -> bool {
        CellBounds::from(self).any(&pred)
    }

    /// Sweep X, Y, then Z, allowing free axes to slide along blocked faces.
    pub fn sweep(
        &self,
        delta: DVec3,
        is_solid: impl Fn(BlockPos) -> bool,
    ) -> (DVec3, BVec3) {
        let mut bounds = CellBounds::from(self);
        let mut applied = delta;
        let mut blocked = BVec3::FALSE;
        for axis in 0..3 {
            let distance = delta[axis];
            if distance == 0.0 || !distance.is_finite() {
                continue;
            }
            // Scan new layers nearest first to prevent tunnelling. Use f64
            // for subtraction so even adjacent large planes remain distinct.
            let (edge, mut plane, step) = if distance > 0.0 {
                (self.max[axis], bounds.end[axis], 1)
            } else {
                (self.min[axis], bounds.min[axis], -1)
            };
            let mut layer = bounds;
            while let Some(next) = plane.checked_add(step) {
                let travel = f64::from(plane) - edge;
                if travel.abs() >= distance.abs() {
                    break;
                }
                layer.min[axis] = plane.min(next);
                layer.end[axis] = plane.max(next);
                if layer.any(&is_solid) {
                    applied[axis] = travel;
                    blocked.set(axis, true);
                    break;
                }
                plane = next;
            }
            // Later axes slide along the position reached on this axis.
            bounds.min[axis] = (self.min[axis] + applied[axis]).floor() as i32;
            bounds.end[axis] = (self.max[axis] + applied[axis]).ceil() as i32;
        }
        (applied, blocked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::dvec3;

    /// Preserve fractional movement and stop at the first distant cell face.
    #[test]
    fn sweep_is_exact_at_far_coordinates() {
        let body = Aabb {
            min: DVec3::new(29_000_000.3, 64., 0.),
            max: DVec3::new(29_000_000.95, 65., 1.),
        };
        let step = DVec3::X * 0.05;
        let (free, blocked) = body.sweep(step, |_| false);
        assert!(!blocked.any());
        assert!((body.min.x + free.x - 29_000_000.35).abs() < 1e-9);

        let wall = |pos: BlockPos| pos.0.x == 29_000_001;
        assert!(!body.intersects(wall));
        let (applied, blocked) = body.sweep(DVec3::X, wall);
        assert!(applied.abs_diff_eq(step, 1e-9));
        assert_eq!(blocked, BVec3::new(true, false, false));
    }

    /// Cross a whole floor in one tick without tunnelling or blocking sliding.
    #[test]
    fn sweep_stops_on_floor() {
        let body = Aabb {
            min: dvec3(0.2, 2.5, 0.2),
            max: dvec3(0.8, 4.3, 0.8),
        };
        let floor = |pos: BlockPos| pos.0.y == 0;
        let (applied, blocked) = body.sweep(dvec3(1.0, -5.0, -1.0), floor);
        assert!((body.min.y + applied.y - 1.0).abs() < f64::EPSILON);
        assert_eq!(blocked, BVec3::new(false, true, false));
        assert_eq!(applied, dvec3(1.0, -1.5, -1.0));
        let resting = Aabb {
            min: body.min + applied,
            max: body.max + applied,
        };
        assert!(!resting.intersects(floor));
        assert!(resting.intersects(|pos| pos.0.y == 1));
        assert_eq!(resting.sweep(DVec3::NEG_Y, floor).0, DVec3::ZERO);

        // At 2^24 an f32 cannot advance by a single cell on the X axis.
        let far = Aabb {
            min: dvec3(16_777_214.0, 1.0, 0.0),
            max: dvec3(16_777_216.0, 2.0, 1.0),
        };
        let wall = |pos: BlockPos| pos.0.x == 16_777_217;
        let (applied, blocked) = far.sweep(DVec3::X * 4.0, wall);
        assert_eq!(applied, DVec3::X);
        assert_eq!(blocked, BVec3::new(true, false, false));
    }
}
