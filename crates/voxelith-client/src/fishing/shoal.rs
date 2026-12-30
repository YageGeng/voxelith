//! Fish on the straight ways that the server sends.
use std::f32::consts::TAU;

use bevy::{math::DVec3, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::BlockPos;
use voxelith_protocol::{FishCourse, FishLook};

use crate::{ClientLight, items::ItemRenderer, render::RenderOrigin};

/// How one fish appears between two turns.
#[derive(Component, TypedBuilder)]
pub(super) struct Swimmer {
    /// Seconds since the server let it turn.
    #[builder(default)]
    since: f32,
    at: DVec3,
    /// Where its head points, as for players.
    yaw: f32,
    /// How far its tail is through a beat.
    #[builder(default)]
    beat: f32,
    /// How far its head swings to both sides.
    #[builder(default)]
    swing: f32,
    /// It fades in from nothing, since nobody should see it appear.
    #[builder(default)]
    grown: f32,
}

/// What a replica of a fish brings along.
type Shown = (
    Entity,
    &'static FishLook,
    Ref<'static, FishCourse>,
    Option<(&'static mut Swimmer, &'static mut Transform)>,
);

impl Swimmer {
    /// It takes about this long to catch up with a course that arrives late, and to turn.
    const CATCH_UP: f32 = 0.12;
    const TURNING: f32 = 0.25;
    const GROWING: f32 = 0.8;
    /// Beats per second at rest, and how many more for each block per second.
    const BEATS: [f32; 2] = [0.7, 1.7];
    /// How far the head swings to both sides, at rest and at full speed.
    const SWING: [f32; 2] = [0.06, 0.22];
    /// The speed at which it swings the most.
    const QUICK: f32 = 2.;

    /// Appear where the course begins.
    fn new(course: &FishCourse) -> Self {
        Self::builder()
            .at(course.from)
            .yaw(Self::heading(course).unwrap_or_default())
            .build()
    }

    /// Tell where a course leads. One that stays where it is does not turn the fish.
    fn heading(course: &FishCourse) -> Option<f32> {
        let way = (course.to - course.from).as_vec3();
        (way.xz().length() > 0.05).then(|| (-way.x).atan2(-way.z))
    }

    /// Go on by some seconds.
    fn advance(&mut self, course: &FishCourse, seconds: f32) {
        self.since += seconds;
        let share = |time: f32| voxelith_core::approach(seconds, time);
        let goal = course.at(self.since.into());
        self.at = self.at.lerp(goal, share(Self::CATCH_UP).into());
        let moves = goal.distance_squared(course.to) > 1e-6;
        let speed = if moves { course.speed } else { 0. };
        if let Some(yaw) = Self::heading(course) {
            // The shorter way round.
            let turn = voxelith_core::wrap_angle(yaw - self.yaw);
            self.yaw += turn * share(Self::TURNING);
        }
        let [rest, more] = Self::BEATS;
        self.beat = (self.beat + seconds * (rest + more * speed)).fract();
        self.grown = (self.grown + seconds / Self::GROWING).min(1.);
        let [calm, wild] = Self::SWING;
        let swing = calm + (wild - calm) * (speed / Self::QUICK).min(1.);
        self.swing += (swing - self.swing) * share(Self::TURNING);
    }

    /// Turn the model, whose head points north, along its way.
    fn turn(&self) -> Quat {
        let swing = self.swing * (self.beat * TAU).sin();
        Quat::from_rotation_y(self.yaw + swing)
    }

    /// Show every fish that the server knows with the model of its item.
    pub(super) fn swim(
        mut commands: Commands<'_, '_>,
        time: Res<'_, Time>,
        (origin, light): (Res<'_, RenderOrigin>, Res<'_, ClientLight>),
        mut fish: Query<'_, '_, Shown>,
        mut items: ItemRenderer<'_, '_>,
    ) {
        for (id, look, course, shown) in &mut fish {
            let Some((mut own, mut place)) = shown else {
                let level = light.sample(BlockPos::from(course.from));
                items.display(id, Some(look.0.into()), level, None);
                let hidden = Transform::from_scale(Vec3::ZERO);
                commands.entity(id).insert((Self::new(&course), hidden));
                continue;
            };
            if course.is_changed() {
                own.since = 0.;
            }
            own.advance(&course, time.delta_secs());
            let level = light.sample(BlockPos::from(own.at));
            items.display(id, Some(look.0.into()), level, None);
            let at = origin.relative(own.at);
            if let Some(whole) = items.afloat(look.0.into(), at, own.turn()) {
                let scale = whole.scale * own.grown.max(0.01);
                *place = whole.with_scale(scale);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientContent, tests::Harness};
    use voxelith_core::ChunkPos;
    use voxelith_core::ColumnPos;

    /// A fish ends where the server has it, with the head first, and turns the shorter way.
    #[test]
    fn fish_follow_their_course() {
        let from = DVec3::new(0.5, 9.4, 0.5);
        let mut course = FishCourse {
            from,
            to: from - DVec3::Z * 3.,
            speed: 1.5,
        };
        let mut fish = Swimmer::new(&course);
        assert!((fish.turn() * Vec3::NEG_Z).z < -0.99);
        let mut most = 0_f64;
        for _ in 0..300 {
            let before = fish.at;
            fish.advance(&course, 1. / 60.);
            most = most.max(before.distance(fish.at));
        }
        assert!(fish.at.distance(course.to) < 0.01);
        assert!(most < 1.6 / 60., "{most}");
        course = FishCourse {
            from: course.to,
            to: course.to + DVec3::X,
            ..course
        };
        fish.since = 0.;
        for _ in 0..120 {
            fish.advance(&course, 1. / 60.);
        }
        assert!(
            (fish.yaw + std::f32::consts::FRAC_PI_2).abs() < 0.01,
            "{}",
            fish.yaw
        );
        // A fish that rests keeps its head where it was.
        course = FishCourse {
            from: course.to,
            to: course.to,
            ..course
        };
        fish.advance(&course, 1.);
        assert!((fish.yaw + std::f32::consts::FRAC_PI_2).abs() < 0.01);
    }

    /// The model of its item appears around the place where it swims, and goes with it.
    #[test]
    fn fish_wear_the_model_of_their_item() {
        let mut session = Harness::bundled(None);
        session.block(ChunkPos(IVec3::ZERO), voxelith_core::BlockId::AIR);
        session.light(ColumnPos::default());
        let world = session.0.world_mut();
        let content = &world.resource::<ClientContent>().0;
        let item = content.items.id("base:raw-fish").unwrap();
        let at = DVec3::new(5.5, 6.5, 5.5);
        let course = FishCourse {
            from: at,
            to: at,
            speed: 1.,
        };
        let fish = world.spawn((FishLook(item), course)).id();
        for _ in 0..3 {
            session.0.update();
        }
        let world = session.0.world();
        let layers = world.get::<Children>(fish).expect("a model");
        session.assert_model_faces(layers[0]);
        assert!(world.get::<Transform>(fish).unwrap().scale.x > 0.);
        session.0.world_mut().despawn(fish);
        session.0.update();
    }
}
