use glam::{BVec3, IVec3, Vec3};

use crate::{BlockPos, WORLD_HEIGHT};

/// Axis-aligned bounds with a half-open interior, so contact is not overlap.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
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
    /// Stop at the first solid cell, treating out-of-world Y as air.
    fn any_solid(&self, is_solid: &impl Fn(BlockPos) -> bool) -> bool {
        for y in self.min.y.max(0)..self.end.y.min(WORLD_HEIGHT) {
            for z in self.min.z..self.end.z {
                for x in self.min.x..self.end.x {
                    if is_solid(BlockPos(IVec3::new(x, y, z))) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

impl Aabb {
    /// Test whether a solid voxel overlaps the interior of the box.
    pub fn intersects_solid(
        &self,
        is_solid: impl Fn(BlockPos) -> bool,
    ) -> bool {
        CellBounds::from(self).any_solid(&is_solid)
    }

    /// Sweep X, Y, then Z, allowing free axes to slide along blocked faces.
    pub fn sweep(
        &self,
        delta: Vec3,
        is_solid: impl Fn(BlockPos) -> bool,
    ) -> (Vec3, BVec3) {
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
                let travel = f64::from(plane) - f64::from(edge);
                if travel.abs() >= f64::from(distance.abs()) {
                    break;
                }
                layer.min[axis] = plane.min(next);
                layer.end[axis] = plane.max(next);
                if layer.any_solid(&is_solid) {
                    applied[axis] = travel as f32;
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
    use glam::vec3;

    /// Cross a whole floor in one tick without tunnelling or blocking sliding.
    #[test]
    fn sweep_stops_on_floor() {
        let body = Aabb {
            min: vec3(0.2, 2.5, 0.2),
            max: vec3(0.8, 4.3, 0.8),
        };
        let floor = |pos: BlockPos| pos.0.y == 0;
        let (applied, blocked) = body.sweep(vec3(1.0, -5.0, -1.0), floor);
        assert!((body.min.y + applied.y - 1.0).abs() < f32::EPSILON);
        assert_eq!(blocked, BVec3::new(false, true, false));
        assert_eq!(applied, vec3(1.0, -1.5, -1.0));
        let resting = Aabb {
            min: body.min + applied,
            max: body.max + applied,
        };
        assert!(!resting.intersects_solid(floor));
        assert!(resting.intersects_solid(|pos| pos.0.y == 1));
        assert_eq!(resting.sweep(Vec3::NEG_Y, floor).0, Vec3::ZERO);

        // At 2^24 an f32 cannot advance by a single cell on the X axis.
        let far = Aabb {
            min: vec3(16_777_214.0, 1.0, 0.0),
            max: vec3(16_777_216.0, 2.0, 1.0),
        };
        let wall = |pos: BlockPos| pos.0.x == 16_777_217;
        let (applied, blocked) = far.sweep(Vec3::X * 4.0, wall);
        assert_eq!(applied, Vec3::X);
        assert_eq!(blocked, BVec3::new(true, false, false));
    }
}
