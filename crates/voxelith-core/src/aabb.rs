use glam::{BVec3, DVec3, IVec3, Vec3Swizzles};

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

    /// Find the face that another box turns towards a body on one axis. There is none if the
    /// two pass each other, or if the body has already gone past it.
    fn face(&self, other: &Self, axis: usize, step: i32) -> Option<f64> {
        let mut overlap = self.min.cmplt(other.max) & self.max.cmpgt(other.min);
        overlap.set(axis, true);
        let (edge, face) = if step > 0 {
            (self.max[axis], other.min[axis])
        } else {
            (self.min[axis], other.max[axis])
        };
        let ahead = (face - edge) * f64::from(step) >= 0.;
        (overlap.all() && ahead).then_some(face)
    }
}

/// A solid body, as the place that is kept of it and its reach around that place.
///
/// Only the place is saved, sent and moved. The box follows from it with a rounded sum, so
/// a move decides by the box of the very place that it returns. Moving the corners of the
/// box instead can end inside a wall as soon as somebody builds the box again.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Hull {
    pub place: DVec3,
    /// How far it reaches towards smaller coordinates.
    low: DVec3,
    /// How far it reaches towards greater coordinates.
    high: DVec3,
}

impl Hull {
    /// Put a body of this width and height with its feet here.
    pub fn standing(feet: DVec3, [width, height]: [f64; 2]) -> Self {
        let half = DVec3::new(width / 2., 0., width / 2.);
        Self {
            place: feet,
            low: half,
            high: half.with_y(height),
        }
    }

    /// Put a body around its centre.
    pub fn centered(center: DVec3, half: DVec3) -> Self {
        Self {
            place: center,
            low: half,
            high: half,
        }
    }

    /// Build the box that this body fills at its place.
    pub fn bounds(&self) -> Aabb {
        Aabb {
            min: self.place - self.low,
            max: self.place + self.high,
        }
    }

    /// Tell where the side that leads in a direction is.
    fn edge(&self, axis: usize, step: i32) -> f64 {
        if step > 0 {
            self.place[axis] + self.high[axis]
        } else {
            self.place[axis] - self.low[axis]
        }
    }

    /// Bring this body up to a face ahead of it, as near as its rounded box allows.
    fn stop_at(mut self, face: f64, axis: usize, step: i32) -> Self {
        let from = self.place[axis];
        self.place[axis] = if step > 0 {
            face - self.high[axis]
        } else {
            face + self.low[axis]
        };
        // One step is enough unless the coordinates have no room for the body any more.
        while (self.edge(axis, step) - face) * f64::from(step) > 0. {
            self.place[axis] = if step > 0 {
                self.place[axis].next_down()
            } else {
                self.place[axis].next_up()
            };
        }
        // It touches the face already and must not be pushed back.
        if (self.place[axis] - from) * f64::from(step) < 0. {
            self.place[axis] = from;
        }
        self
    }

    /// Sweep X, Y, then Z, allowing free axes to slide along blocked faces. Tell where the
    /// body ends up, and which axes were blocked.
    pub fn sweep(
        self,
        delta: DVec3,
        boxes: impl Fn(BlockPos, &mut Vec<Aabb>),
    ) -> (Self, BVec3) {
        let mut hull = self;
        let mut blocked = BVec3::FALSE;
        let mut scratch = Vec::new();
        for axis in 0..3 {
            let distance = delta[axis];
            if distance == 0.0 || !distance.is_finite() {
                continue;
            }
            let step = if distance > 0. { 1 } else { -1 };
            let mut goal = hull;
            goal.place[axis] += distance;
            // Tell whether the body would end up beyond this face or plane.
            let crosses = |goal: &Self, face: f64| {
                (goal.edge(axis, step) - face) * f64::from(step) > 0.
            };
            let bounds = hull.bounds();
            // Include the leading edge's own cell: it may contain a face ahead.
            let mut layer = CellBounds::from(&bounds);
            let mut plane = if step > 0 {
                bounds.max[axis].floor() as i32
            } else {
                bounds.min[axis].ceil() as i32
            };
            while let Some(next) = plane.checked_add(step) {
                if !crosses(&goal, f64::from(plane)) {
                    break;
                }
                layer.min[axis] = plane.min(next);
                layer.end[axis] = plane.max(next);
                // All boxes in this layer compete for the closest blocking face.
                // Whoever cannot move at all is a result that cannot be improved.
                layer.any(&boxes, &mut scratch, |other| {
                    if let Some(face) = bounds.face(other, axis, step)
                        && crosses(&goal, face)
                    {
                        goal = hull.stop_at(face, axis, step);
                        blocked.set(axis, true);
                    }
                    goal == hull
                });
                // Subsequent cells start beyond every face in this layer.
                if blocked.test(axis) {
                    break;
                }
                plane = next;
            }
            hull = goal;
        }
        (hull, blocked)
    }

    /// Measure the square of the level way that a sweep covered from here, to compare it
    /// with another one that wanted the same. An axis without a wall counts as wanted: the
    /// places alone differ by their rounding, even if both ways are equally long.
    pub fn progress(
        &self,
        wanted: DVec3,
        (end, blocked): &(Self, BVec3),
    ) -> f64 {
        DVec3::select(*blocked, end.place - self.place, wanted)
            .xz()
            .length_squared()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{IVec3, dvec3};

    impl Hull {
        /// Put the kept place of a body into the lower corner of its box.
        fn boxed(min: DVec3, max: DVec3) -> Self {
            Self {
                place: min,
                low: DVec3::ZERO,
                high: max - min,
            }
        }
    }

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
            let body =
                Hull::boxed(dvec3(0., height, 0.), dvec3(1., height + 1., 1.));
            let (moved, blocked) =
                body.sweep(DVec3::NEG_Y * 6., slab.at_origin());
            assert_eq!(blocked, BVec3::new(false, true, false));
            assert_eq!(moved.place, dvec3(0., 0.5, 0.));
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
            let body = Hull::boxed(min, min + DVec3::ONE);
            let (moved, blocked) =
                body.sweep(DVec3::NEG_X * 3., layer.at_origin());
            assert_eq!(moved.place - min, DVec3::NEG_X * travel);
            assert_eq!(blocked.x, feet < 0.125);
        }
    }

    /// Whoever pushes against a wall slides along it, gets as near as rounding allows, and
    /// can leave, wherever the wall stands and however it was reached.
    #[test]
    fn a_wall_never_holds_a_body() {
        // Typical players and animals, and one that is very narrow.
        let widths = [0.6_f32, 0.4, 0.45, 0.8, 0.7, 0.48, 1e-6].map(f64::from);
        let powers = (0..=24).map(|it| 1 << it);
        let planes = powers.flat_map(|it| [it - 1, it, it + 1, -it]);
        for (plane, step) in planes.flat_map(|it| [(it, -1), (it, 1)]) {
            // The wall fills all cells behind the plane, as seen from the body.
            let wall = move |pos: BlockPos, out: &mut Vec<Aabb>| {
                if (pos.0.z >= plane) == (step > 0) {
                    out.push(ShapeBox::FULL.to_aabb(pos));
                }
            };
            let (face, forth) = (f64::from(plane), f64::from(step));
            for width in widths.into_iter().chain([0.6]) {
                for away in [0.35, 0.362_499_970_197_677_6, 0.75, 1.1] {
                    let start = face - forth * (away + width / 2.);
                    let feet = dvec3(0.5, 1., start);
                    let mut body = Hull::standing(feet, [width, 1.8]);
                    // Also a push that is lost in the rounding.
                    for push in [0.45, 0.45, 0.45, 1e-9, 4e-7, 1e-17, 0.45] {
                        let push = dvec3(0.25, 0., push * forth);
                        let (moved, _) = body.sweep(push, wall);
                        assert_eq!(moved.place.x, body.place.x + 0.25);
                        // The next one only knows the place.
                        body = Hull::standing(moved.place, [width, 1.8]);
                        assert!(!body.bounds().intersects(wall), "{body:?}");
                    }
                    let gap = (face - body.edge(2, step)) * forth;
                    let ulp = face.abs().max(1.) * f64::EPSILON;
                    assert!((0. ..=ulp).contains(&gap), "{gap} at {plane}");
                    let (stuck, blocked) =
                        body.sweep(DVec3::Z * forth * 0.1, wall);
                    assert_eq!((stuck, blocked.z), (body, true));
                    let (left, blocked) =
                        body.sweep(DVec3::Z * forth * -0.1, wall);
                    assert_eq!(left.place.z, body.place.z - forth * 0.1);
                    assert!(!blocked.any());
                }
            }
        }
    }

    /// Only a push that would end beyond the face counts as blocked.
    #[test]
    fn a_touch_alone_is_not_blocked() {
        let wall = |pos: BlockPos, out: &mut Vec<Aabb>| {
            if pos.0.z == 2 {
                out.push(ShapeBox::FULL.to_aabb(pos));
            }
        };
        let far = Hull::standing(dvec3(0.5, 1., 1.5), [0.5, 1.]);
        let near = Hull::standing(dvec3(0.5, 1., 1.75), [0.5, 1.]);
        for (from, push, to, blocked) in [
            (far, 0.25, near, false),
            // Rounding swallows this one whole.
            (near, 1e-17, near, false),
            (near, 0.1, near, true),
            (far, 0.3, near, true),
        ] {
            let result = from.sweep(DVec3::Z * push, wall);
            assert_eq!(result, (to, BVec3::new(false, false, blocked)));
        }
    }

    /// Whoever cuts a corner by less than a rounding error still ends up free.
    #[test]
    fn a_corner_never_holds_a_body() {
        for plane in [1, 2, 4, 512, 8_388_608] {
            let wall = move |pos: BlockPos, out: &mut Vec<Aabb>| {
                if pos.0.x == plane && pos.0.z >= 1 {
                    out.push(ShapeBox::FULL.to_aabb(pos));
                }
            };
            let touch = f64::from(plane) - 0.3;
            let mut near = [touch; 9];
            for i in 1..5 {
                near[i] = near[i - 1].next_down();
                near[i + 4] = if i == 1 { touch } else { near[i + 3] };
                near[i + 4] = near[i + 4].next_up();
            }
            for from in near {
                // It passes beside the wall or stops in front of it, but never inside.
                let start = dvec3(from - 0.01, 1., 0.69);
                let body = Hull::standing(start, [0.6, 1.8]);
                for sidestep in [0.01, 0.01_f64.next_up(), 0.0101, 0.] {
                    let (moved, _) =
                        body.sweep(dvec3(sidestep, 0., 0.07), wall);
                    assert!(!moved.bounds().intersects(wall), "{moved:?}");
                }
            }
        }
    }

    /// A body that rises against a ceiling stays below it, and can walk on.
    #[test]
    fn a_ceiling_never_holds_a_body() {
        let lid = ShapeBox {
            min: [0, 14, 0],
            max: [16; 3],
        };
        for level in [1, 3, 15, 63, 127, 255, 256, 257] {
            let ceiling = |pos: BlockPos, out: &mut Vec<Aabb>| {
                if pos.0.y == level {
                    out.push(lid.to_aabb(pos));
                }
            };
            let height = f64::from(level) + 0.875;
            for below in [2.9, 3.75, 1.916_666_629_999_87] {
                let feet = dvec3(0.5, height - below, 0.5);
                let mut body = Hull::standing(feet, [0.6, 1.8]);
                for _ in 0..20 {
                    let (moved, _) =
                        body.sweep(dvec3(0.1, 1. / 6., 0.), ceiling);
                    assert_eq!(moved.place.x, body.place.x + 0.1);
                    body = moved;
                    assert!(!body.bounds().intersects(ceiling), "{body:?}");
                }
                assert!((body.place.y + 1.8 - height).abs() < 1e-12);
            }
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
        let body = Hull::boxed(min, min + DVec3::ONE);
        let (moved, blocked) = body.sweep(DVec3::X, |pos, out| {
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
        assert_eq!(moved.place - min, DVec3::X / 16.);
        assert_eq!(blocked, BVec3::new(true, false, false));
    }

    /// Preserve fractional movement and stop at the first distant cell face.
    #[test]
    fn sweep_is_exact_at_far_coordinates() {
        let body = Hull::boxed(
            DVec3::new(29_000_000.3, 64., 0.),
            DVec3::new(29_000_000.95, 65., 1.),
        );
        let step = DVec3::X * 0.05;
        let (free, blocked) = body.sweep(step, |_, _| {});
        assert!(!blocked.any());
        assert!((free.place.x - 29_000_000.35).abs() < 1e-9);

        let wall = |pos: BlockPos, out: &mut Vec<Aabb>| {
            if pos.0.x == 29_000_001 {
                out.push(ShapeBox::FULL.to_aabb(pos));
            }
        };
        assert!(!body.bounds().intersects(wall));
        let (moved, blocked) = body.sweep(DVec3::X, wall);
        assert!((moved.place - body.place).abs_diff_eq(step, 1e-8));
        assert_eq!(blocked, BVec3::new(true, false, false));
    }

    /// Cross a whole floor in one tick without tunnelling or blocking sliding.
    #[test]
    fn sweep_stops_on_floor() {
        let body = Hull::boxed(dvec3(0.2, 2.5, 0.2), dvec3(0.8, 4.3, 0.8));
        let floor = |pos: BlockPos, out: &mut Vec<Aabb>| {
            if pos.0.y == 0 {
                out.push(ShapeBox::FULL.to_aabb(pos));
            }
        };
        let (moved, blocked) = body.sweep(dvec3(1.0, -5.0, -1.0), floor);
        assert_eq!(blocked, BVec3::new(false, true, false));
        assert_eq!(moved.place, dvec3(1.2, 1.0, -0.8));
        let resting = moved.bounds();
        assert!(!resting.intersects(floor));
        assert!(resting.intersects(|pos: BlockPos, out: &mut Vec<Aabb>| {
            if pos.0.y == 1 {
                out.push(ShapeBox::FULL.to_aabb(pos));
            }
        }));
        assert_eq!(moved.sweep(DVec3::NEG_Y, floor).0, moved);

        // At 2^24 an f32 cannot advance by a single cell on the X axis.
        let far = Hull::boxed(
            dvec3(16_777_214.0, 1.0, 0.0),
            dvec3(16_777_216.0, 2.0, 1.0),
        );
        let wall = |pos: BlockPos, out: &mut Vec<Aabb>| {
            if pos.0.x == 16_777_217 {
                out.push(ShapeBox::FULL.to_aabb(pos));
            }
        };
        let (moved, blocked) = far.sweep(DVec3::X * 4.0, wall);
        assert_eq!(moved.place - far.place, DVec3::X);
        assert_eq!(blocked, BVec3::new(true, false, false));
    }
}
