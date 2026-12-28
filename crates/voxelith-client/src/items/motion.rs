//! Move the items in the world: pickups spin and bob, thrown weapons fly, the rest lies still.
use std::f32::consts::TAU;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::WeaponDef;
use voxelith_protocol::{ItemHeading, ItemPosition};
use voxelith_server::ServerPlugin;

use super::{
    ItemMesh, ItemVisuals, RestingItem, RestingPlace, shape::ItemShape,
};
use crate::render::RenderOrigin;

// Everything that decides where an item in the world appears.
type ShownItem = (
    Entity,
    &'static ItemMesh,
    &'static ItemPosition,
    Option<&'static RestingItem>,
    Option<&'static ItemHeading>,
    Option<&'static mut Trail>,
    &'static mut Transform,
);

/// Where a thrown weapon appears, which follows the server without its steps of a tick.
#[derive(Component)]
pub(super) struct Trail {
    shown: DVec3,
    /// Where the server last had it, and how fast it has to go there.
    goal: DVec3,
    speed: f64,
}

impl From<DVec3> for Trail {
    /// Appear at once where it is.
    fn from(place: DVec3) -> Self {
        Self {
            shown: place,
            goal: place,
            speed: 0.,
        }
    }
}

impl Trail {
    // Its tip goes this far into the surface that its small collision box touches.
    const DEPTH: f32 = 0.1;

    /// Catch up with the server within a tick, but never faster than needed.
    fn follow(&mut self, pos: DVec3, dt: f32) {
        if self.goal != pos {
            self.goal = pos;
            // The way left shrinks with every frame, but the speed has to last until then.
            let way = self.shown.distance(pos);
            self.speed = f64::from(WeaponDef::THROW_SPEED)
                .max(way / ServerPlugin::TICK.as_secs_f64());
        }
        self.shown = self.shown.move_towards(pos, self.speed * f64::from(dt));
    }

    /// Lay the shaft along its flight, with the tip just inside whatever stopped it.
    ///
    /// Returns the middle and the turn of the cell of its model.
    fn place(&self, heading: Vec3, origin: &RenderOrigin) -> (Vec3, Quat) {
        let back = 0.5 - ItemShape::FLOOR - Self::DEPTH;
        let center = origin.relative(self.shown) - heading * back;
        (center, Quat::from_rotation_arc(Vec3::Y, heading))
    }
}

impl ItemVisuals {
    // Seconds per full pickup turn and per bob cycle; both divide Bevy's
    // 3600 s wrap period so the wrapped clock never causes a visible jump.
    const SPIN_PERIOD: f32 = 6.;
    const BOB_PERIOD: f32 = 3.;
    // How far an item bobs up and down from the middle, as a share of its size.
    const BOB: f32 = 0.1;

    /// Let pickups spin and bob, while resting items only follow the render origin and
    /// thrown weapons point where they fly.
    pub(super) fn animate(
        mut commands: Commands<'_, '_>,
        time: Res<'_, Time>,
        (origin, visuals): (Res<'_, RenderOrigin>, Res<'_, ItemVisuals>),
        mut items: Query<'_, '_, ShownItem>,
    ) {
        let elapsed = time.elapsed_secs_wrapped();
        let spin = Quat::from_rotation_y(elapsed / Self::SPIN_PERIOD * TAU);
        // The lowest point of the bob still touches the floor of the pickup box.
        let phase = elapsed / Self::BOB_PERIOD * TAU;
        let bob = Self::BOB * (1. + phase.sin());
        for (id, mesh, position, resting, heading, trail, mut transform) in
            &mut items
        {
            let Some(shape) = visuals.shapes.get(&mesh.look) else {
                continue;
            };
            if let Some(heading) = heading {
                let mut first = Trail::from(position.0);
                let trail = if let Some(trail) = trail {
                    let trail = trail.into_inner();
                    trail.follow(position.0, time.delta_secs());
                    trail
                } else {
                    commands.entity(id).insert(Trail::from(position.0));
                    &mut first
                };
                let (center, turn) = trail.place(heading.0, &origin);
                transform.set_if_neq(shape.whole(center, turn));
                continue;
            }
            let place = origin.relative(position.0);
            let floor = place - Vec3::Y * ItemShape::FLOOR;
            transform.set_if_neq(match resting {
                Some(resting) => match resting.place {
                    RestingPlace::Cell => shape.whole(place, Quat::IDENTITY),
                    RestingPlace::Open => shape.resting(floor, f32::INFINITY),
                    RestingPlace::Between(width) => shape.resting(floor, width),
                },
                None => {
                    let size = shape.size * shape.scale.dropped;
                    let lift = bob * shape.edges(size).max_element();
                    Transform::from_translation(floor + Vec3::Y * lift)
                        .with_rotation(spin)
                        .with_scale(size)
                },
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Harness;

    /// Nothing sinks into the ground at any moment of the bob, and everything touches it.
    #[test]
    fn drops_bob_above_the_floor() {
        use bevy::time::TimeUpdateStrategy;
        for code in ["planks", "stone-axe", "bread", "loose-sticks"] {
            let mut session = Harness::bundled(None);
            let (drop, _) = session.spawn_drop::<1>(&format!("base:{code}"));
            let step = ItemVisuals::BOB_PERIOD / 60.;
            session
                .0
                .insert_resource(TimeUpdateStrategy::ManualDuration(
                    std::time::Duration::from_secs_f32(step),
                ));
            let [low, high] = [f32::min, f32::max].map(|pick| {
                let heights = (0..60).map(|_| {
                    session.0.update();
                    session.drop_bounds(drop)[0].y
                });
                heights.reduce(pick).unwrap()
            });
            // The pickup box is centred an eighth of a block above the ground.
            assert!((0. ..2e-3).contains(&(low - 5.)), "{code}: {low}");
            assert!((0.05..0.2).contains(&(high - low)), "{code}: {high}");
        }
    }

    /// Spears and faster arrows glide evenly along their flight in full size, arrive within
    /// a tick, and stop with the tip in the wall.
    #[test]
    fn thrown_weapons_point_where_they_fly() {
        use bevy::time::TimeUpdateStrategy;
        // A spear does more than a block in a tick, a half and a full draw less and more.
        for (code, blocks) in
            [("stone-spear", 1.1), ("arrow", 0.9), ("arrow", 1.5)]
        {
            let mut session = Harness::bundled(None);
            let half = ServerPlugin::TICK / 2;
            session
                .0
                .insert_resource(TimeUpdateStrategy::ManualDuration(half));
            let (drop, _) = session.spawn_drop::<1>(&format!("base:{code}"));
            let world = session.0.world();
            let look = world.get::<ItemMesh>(drop).unwrap().look;
            let frame = world.resource::<ItemVisuals>().shapes[&look].frame;
            // The middle of both ends of the cell, as the mesh sees them.
            let ends = [0., 1.].map(|y| frame.apply(Vec3::new(0.5, y, 0.5)));
            let start = DVec3::new(3.5, 5.125, 5.5);
            let step = DVec3::X * blocks;
            let world = session.0.world_mut();
            world.entity_mut(drop).insert(ItemHeading(Vec3::X));
            session.0.update();
            let world = session.0.world_mut();
            world.entity_mut(drop).insert(ItemPosition(start + step));
            let tips = [0, 1, 2].map(|_| {
                session.0.update();
                let shown = session.0.world().get::<Transform>(drop).unwrap();
                let [foot, tip] = ends.map(|end| shown.transform_point(end));
                // The cell of its model is as large as a block, without any spin or bob.
                let shaft = tip - foot;
                assert!(shaft.abs_diff_eq(Vec3::X, 1e-5), "{shaft}");
                tip
            });
            // The box of the item touches the wall an eighth of a block before its centre.
            let depth = ItemShape::FLOOR + Trail::DEPTH;
            // Nothing flies slower than a spear.
            let first = blocks.max(1.1) / 2.;
            for (tip, way) in tips.into_iter().zip([first, blocks, blocks]) {
                let at = (start + DVec3::X * way).as_vec3() + Vec3::X * depth;
                assert!(tip.abs_diff_eq(at, 1e-3), "{tip} instead of {at}");
            }
        }
    }
}
