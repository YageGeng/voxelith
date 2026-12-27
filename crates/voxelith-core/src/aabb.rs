use glam::{BVec3, DVec3, IVec3};

use crate::{BlockPos, ShapeBox, WORLD_HEIGHT};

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
    /// Visit boxes within a layer, reusing storage across all cells and axes.
    fn any(
        &self,
        boxes: &impl Fn(BlockPos, &mut Vec<Aabb>),
        scratch: &mut Vec<Aabb>,
        mut matches: impl FnMut(&Aabb) -> bool,
    ) -> bool {
        for y in self.min.y.max(0)..self.end.y.min(WORLD_HEIGHT) {
            for z in self.min.z..self.end.z {
                for x in self.min.x..self.end.x {
                    scratch.clear();
                    boxes(BlockPos(IVec3::new(x, y, z)), scratch);
                    if scratch.iter().any(&mut matches) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

impl Aabb {
    /// Bound a body of this width and height with its feet here.
    pub fn standing(feet: DVec3, [width, height]: [f64; 2]) -> Self {
        let half = DVec3::new(width / 2., 0., width / 2.);
        Self {
            min: feet - half,
            max: feet + half.with_y(height),
        }
    }

    /// Move both corners by the same world-space offset without resizing the box.
    pub fn translated(self, offset: DVec3) -> Self {
        Self {
            min: self.min + offset,
            max: self.max + offset,
        }
    }

    /// Require positive overlap on all three axes so contact alone is safe.
    pub fn intersects(&self, boxes: impl Fn(BlockPos, &mut Vec<Aabb>)) -> bool {
        CellBounds::from(self).any(&boxes, &mut Vec::new(), |other| {
            self.min.cmplt(other.max).all() && self.max.cmpgt(other.min).all()
        })
    }

    /// Check whether any part of the body is inside a cell of this kind, whatever its shape.
    pub fn enters(&self, matches: impl Fn(BlockPos) -> bool) -> bool {
        self.intersects(|pos, out| {
            if matches(pos) {
                out.push(ShapeBox::FULL.to_aabb(pos));
            }
        })
    }

    /// Measure clearance to a forward face with overlap on both sliding axes.
    fn clearance(&self, other: &Self, axis: usize, step: i32) -> Option<f64> {
        let mut overlap = self.min.cmplt(other.max) & self.max.cmpgt(other.min);
        overlap.set(axis, true);
        if !overlap.all() {
            return None;
        }
        // Ignore faces already behind the leading edge, including initial overlap.
        let travel = if step > 0 {
            other.min[axis] - self.max[axis]
        } else {
            other.max[axis] - self.min[axis]
        };
        (travel * f64::from(step) >= 0.).then_some(travel)
    }

    /// Sweep X, Y, then Z, allowing free axes to slide along blocked faces.
    pub fn sweep(
        &self,
        delta: DVec3,
        boxes: impl Fn(BlockPos, &mut Vec<Aabb>),
    ) -> (DVec3, BVec3) {
        let mut body = *self;
        let mut applied = delta;
        let mut blocked = BVec3::FALSE;
        let mut scratch = Vec::new();
        for axis in 0..3 {
            let distance = delta[axis];
            if distance == 0.0 || !distance.is_finite() {
                continue;
            }
            // Include the leading edge's own cell: it may contain a face ahead.
            let mut layer = CellBounds::from(&body);
            let (edge, mut plane, step) = if distance > 0.0 {
                (body.max[axis], body.max[axis].floor() as i32, 1)
            } else {
                (body.min[axis], body.min[axis].ceil() as i32, -1)
            };
            while let Some(next) = plane.checked_add(step) {
                // Keep exact f64 differences even at distant cell boundaries.
                if (f64::from(plane) - edge) * f64::from(step) >= distance.abs()
                {
                    break;
                }
                layer.min[axis] = plane.min(next);
                layer.end[axis] = plane.max(next);
                // All boxes in this layer compete for the closest blocking face.
                // A zero gap is the only result that cannot be improved.
                layer.any(&boxes, &mut scratch, |other| {
                    if let Some(travel) = body.clearance(other, axis, step)
                        && travel.abs() < applied[axis].abs()
                    {
                        applied[axis] = travel;
                        blocked.set(axis, true);
                    }
                    applied[axis] == 0.
                });
                // Subsequent cells start beyond every face in this layer.
                if blocked.test(axis) {
                    break;
                }
                plane = next;
            }
            body.min[axis] += applied[axis];
            body.max[axis] += applied[axis];
        }
        (applied, blocked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{IVec3, dvec3};

    impl ShapeBox {
        /// Supply a single shape at the origin for partial collision tests.
        fn at_origin(self) -> impl Fn(BlockPos, &mut Vec<Aabb>) {
            move |pos, out| {
                if pos.0 == IVec3::ZERO {
                    out.push(self.to_aabb(pos));
                }
            }
        }
    }

    /// Translate both corners by the same signed offset, preserving the extents.
    #[test]
    fn translation_moves_both_corners() {
        let bounds = Aabb {
            min: dvec3(-1., 2., 3.),
            max: dvec3(1., 3., 4.),
        };
        let moved = bounds.translated(dvec3(0.25, 1., -0.5));
        assert_eq!(moved.min, dvec3(-0.75, 3., 2.5));
        assert_eq!(moved.max, dvec3(1.25, 4., 3.5));
    }

    /// Stop at the slab top even when the feet already share its cell.
    #[test]
    fn sweep_lands_on_slab_top() {
        let slab = ShapeBox {
            min: [0; 3],
            max: [16, 8, 16],
        };
        for height in [0.75, 4.] {
            let body = Aabb {
                min: dvec3(0., height, 0.),
                max: dvec3(1., height + 1., 1.),
            };
            let (applied, blocked) =
                body.sweep(DVec3::NEG_Y * 6., slab.at_origin());
            assert_eq!(blocked, BVec3::new(false, true, false));
            assert!((body.min.y + applied.y - 0.5).abs() < f64::EPSILON);
        }
    }

    /// Sliding across the top must not collide with the side of a thin layer.
    #[test]
    fn sweep_blocked_by_snow_layer_side() {
        let layer = ShapeBox {
            min: [0; 3],
            max: [16, 2, 16],
        };
        for (feet, travel) in [(0., 1.), (0.125, 3.), (0.25, 3.)] {
            let min = dvec3(2., feet, 0.);
            let body = Aabb {
                min,
                max: min + DVec3::ONE,
            };
            let (applied, blocked) =
                body.sweep(DVec3::NEG_X * 3., layer.at_origin());
            assert_eq!(applied, DVec3::NEG_X * travel);
            assert_eq!(blocked.x, feet < 0.125);
        }
    }

    /// A shared face has zero intersection volume.
    #[test]
    fn intersects_partial_box() {
        let slab = ShapeBox {
            min: [0; 3],
            max: [16, 8, 16],
        };
        let mut body = Aabb {
            min: DVec3::Y * 0.5,
            max: DVec3::ONE,
        };
        assert!(!body.intersects(slab.at_origin()));
        body.min.y -= 0.01;
        assert!(body.intersects(slab.at_origin()));
    }

    /// A nearer face in the same distant cell must override the first box.
    #[test]
    fn sweep_clips_to_nearest_inset_face() {
        let target = BlockPos(IVec3::X * 29_000_000);
        let min = target.0.as_dvec3() - DVec3::X;
        let body = Aabb {
            min,
            max: min + DVec3::ONE,
        };
        let (applied, blocked) = body.sweep(DVec3::X, |pos, out| {
            if pos == target {
                for x in [12, 1] {
                    out.push(
                        ShapeBox {
                            min: [x, 0, 0],
                            max: [x + 1, 16, 16],
                        }
                        .to_aabb(pos),
                    );
                }
            }
        });
        assert_eq!(applied, DVec3::X / 16.);
        assert_eq!(blocked, BVec3::new(true, false, false));
    }

    /// Preserve fractional movement and stop at the first distant cell face.
    #[test]
    fn sweep_is_exact_at_far_coordinates() {
        let body = Aabb {
            min: DVec3::new(29_000_000.3, 64., 0.),
            max: DVec3::new(29_000_000.95, 65., 1.),
        };
        let step = DVec3::X * 0.05;
        let (free, blocked) = body.sweep(step, |_, _| {});
        assert!(!blocked.any());
        assert!((body.min.x + free.x - 29_000_000.35).abs() < 1e-9);

        let wall = |pos: BlockPos, out: &mut Vec<Aabb>| {
            if pos.0.x == 29_000_001 {
                out.push(ShapeBox::FULL.to_aabb(pos));
            }
        };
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
        let floor = |pos: BlockPos, out: &mut Vec<Aabb>| {
            if pos.0.y == 0 {
                out.push(ShapeBox::FULL.to_aabb(pos));
            }
        };
        let (applied, blocked) = body.sweep(dvec3(1.0, -5.0, -1.0), floor);
        assert!((body.min.y + applied.y - 1.0).abs() < f64::EPSILON);
        assert_eq!(blocked, BVec3::new(false, true, false));
        assert_eq!(applied, dvec3(1.0, -1.5, -1.0));
        let resting = Aabb {
            min: body.min + applied,
            max: body.max + applied,
        };
        assert!(!resting.intersects(floor));
        assert!(resting.intersects(|pos: BlockPos, out: &mut Vec<Aabb>| {
            if pos.0.y == 1 {
                out.push(ShapeBox::FULL.to_aabb(pos));
            }
        }));
        assert_eq!(resting.sweep(DVec3::NEG_Y, floor).0, DVec3::ZERO);

        // At 2^24 an f32 cannot advance by a single cell on the X axis.
        let far = Aabb {
            min: dvec3(16_777_214.0, 1.0, 0.0),
            max: dvec3(16_777_216.0, 2.0, 1.0),
        };
        let wall = |pos: BlockPos, out: &mut Vec<Aabb>| {
            if pos.0.x == 16_777_217 {
                out.push(ShapeBox::FULL.to_aabb(pos));
            }
        };
        let (applied, blocked) = far.sweep(DVec3::X * 4.0, wall);
        assert_eq!(applied, DVec3::X);
        assert_eq!(blocked, BVec3::new(true, false, false));
    }
}
