//! Animate rigid joints from kinematics and normalized hand actions alone.
use bevy::{math::DVec3, prelude::*};
use std::f32::consts::{PI, TAU};
use typed_builder::TypedBuilder;
use voxelith_protocol::PlayerPose;

use super::Side;
use crate::{items::ItemLook, view::Crouch};

/// Keep a wrist's action phases and equipped item together in every projection.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct HandInput {
    pub swing: f32,
    pub grasp: Option<Grasp>,
    pub item: Option<ItemLook>,
}

/// What a hand goes on doing instead of a stroke.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Grasp {
    /// Bring food to the mouth, at this part of a bite.
    Bite(f32),
    /// Draw a bow together with the other hand.
    Draw {
        seconds: f32,
        /// How far the string has come, up to one.
        power: f32,
        /// This hand pulls at the string, while the other one holds the bow.
        string: bool,
    },
    /// Aim a weapon over the shoulder, up to one.
    Throw(f32),
    /// Hold an animal before the chest along with the other hand.
    Carry,
    /// Hold a shield before the body.
    Guard,
}

impl Grasp {
    /// Both arms need this long to bring a bow up.
    pub(super) const RAISE: f32 = 0.2;
}

/// Plain animation inputs, sampled once for the whole avatar.
// Compare the complete sample so a count-only inventory change stays invisible to animation.
#[derive(Component, PartialEq, TypedBuilder)]
pub(super) struct AvatarInput {
    #[builder(default)]
    pub position: DVec3,
    #[builder(default)]
    pub yaw: f32,
    #[builder(default)]
    pub pitch: f32,
    pub grounded: bool,
    #[builder(default)]
    pub flying: bool,
    #[builder(default)]
    pub sneaking: bool,
    #[builder(default)]
    pub hands: [HandInput; 2],
}

/// Joint rotations relative to the body.
#[derive(TypedBuilder)]
pub(super) struct AvatarPose {
    pub body_yaw: f32,
    pub head: Quat,
    pub arms: [Quat; 2],
    pub legs: [Quat; 2],
    /// How far a step carries the hands before the eye to the side and down, in blocks.
    pub bob: Vec2,
    /// How far the body bends down, up to one.
    pub crouch: f32,
}

/// Keep only the last sample and the phases that must survive between frames.
#[derive(TypedBuilder)]
pub(super) struct Gait {
    previous: DVec3,
    body_yaw: f32,
    #[builder(default)]
    stride: f32,
    #[builder(default)]
    amplitude: f32,
    #[builder(default)]
    breath: f32,
    #[builder(default)]
    crouch: Crouch,
}

impl From<&AvatarInput> for Gait {
    /// Start at the saved pose so spawning far from the origin never produces a stride.
    fn from(input: &AvatarInput) -> Self {
        Self::builder()
            .previous(input.position)
            .body_yaw(input.yaw)
            .build()
    }
}

impl Gait {
    /// How far a walk moves the hands before the eye.
    const BOB: Vec2 = Vec2::new(0.05, 0.1);

    /// Turn toward travel in view-relative space, taking the shortest way through the yaw seam.
    fn turn(&mut self, yaw: f32, travel: Vec2, dt: f32) {
        const LIMIT: f32 = 50_f32.to_radians();
        let wrap = |x: f32| (x + PI).rem_euclid(TAU) - PI;
        let current = wrap(self.body_yaw - yaw);
        let mut target = if travel.length_squared() > 1e-12 {
            wrap((-travel.x).atan2(-travel.y) - yaw)
        } else {
            0.
        };
        // Exactly backward travel has two equally close turns. Keep the same shoulder leading.
        if target.abs() > PI - 0.001 {
            target = PI.copysign(current);
        }
        // Reach 95% in 0.2 seconds and enforce the neck limit even on a single fast mouse turn.
        let offset =
            current.lerp(target.clamp(-LIMIT, LIMIT), 1. - (-15. * dt).exp());
        self.body_yaw = yaw + offset.clamp(-LIMIT, LIMIT);
    }

    /// Advance by distance so blocked movement cannot cycle the legs in place.
    pub fn advance(&mut self, input: &AvatarInput, dt: f32) -> AvatarPose {
        let travel = (input.position - self.previous).xz().as_vec2();
        self.previous = input.position;
        self.turn(input.yaw, travel, dt);
        let distance = travel.length();
        let speed = distance / dt.max(f32::EPSILON);
        let walk = PlayerPose::WALK_SPEED as f32;
        let sprint = PlayerPose::SPRINT_SPEED as f32;
        let target = 40. * (speed / walk).min(1.)
            + 20. * ((speed - walk) / (sprint - walk)).clamp(0., 1.);
        // A full 60-degree sprint settles within 0.2 seconds regardless of frame rate.
        self.amplitude +=
            (target - self.amplitude).clamp(-300. * dt, 300. * dt);
        self.stride = (self.stride + distance * TAU / 2.5) % TAU;
        self.crouch.advance(input.sneaking, dt);
        self.breath = (self.breath + dt * TAU / 4.) % TAU;
        let (step, spread) = if input.flying {
            (self.breath.sin() * 6., 5.)
        } else if !input.grounded {
            (9., 16.)
        } else {
            (
                self.stride.sin() * self.amplitude,
                1.5 + 1.5 * self.breath.sin(),
            )
        };
        // Twice in a stride both feet pass each other, where the hands are lowest.
        let sway = Vec2::new(self.stride.sin(), -self.stride.cos().abs())
            * (self.amplitude / 40.).min(1.);
        let legs = Side::ALL.map(|side| {
            Quat::from_rotation_x((side.sign() * step).to_radians())
        });
        // Keep each stroke, bite and item on the same arm in both projections.
        let arms = Side::ALL.map(|side| {
            let hand = side.select(input.hands);
            let side = side.sign();
            // Turn the wrist inward by the first angle and raise the arm by the second.
            let raised = hand.grasp.map(|grasp| match grasp {
                // Keep it just in front of the mouth.
                Grasp::Bite(bite) => (32., 114. + 3. * (bite * TAU).sin()),
                Grasp::Draw {
                    seconds, string, ..
                } => {
                    let raise = (seconds / Grasp::RAISE).min(1.);
                    // The hand at the string ends up beside the shoulder with the bow.
                    let inward = if string { 95. } else { 15. };
                    (inward * raise, 18_f32.lerp(90., raise))
                },
                Grasp::Throw(aimed) => (0., 18_f32.lerp(165., aimed)),
                Grasp::Carry => (22., 62.),
                Grasp::Guard => (44., 34.),
            });
            if let Some((inward, up)) = raised {
                // Both arms aim as one, or the hand would leave the string on a slope.
                let aim = match hand.grasp {
                    Some(Grasp::Draw { seconds, .. }) => {
                        input.pitch * (seconds / Grasp::RAISE).min(1.)
                    },
                    _ => 0.,
                };
                return Quat::from_rotation_x(aim)
                    * Quat::from_rotation_y(side * inward.to_radians())
                    * Quat::from_rotation_x(up.to_radians());
            }
            let rest = if hand.item.is_some() { 18. } else { 0. };
            let swing = (hand.swing * PI).sin().max(0.);
            let reach = (rest - side * step).lerp(80., swing);
            Quat::from_rotation_z(side * spread.to_radians())
                * Quat::from_rotation_x(reach.to_radians())
        });
        AvatarPose::builder()
            .body_yaw(self.body_yaw)
            .head(
                Quat::from_rotation_y(input.yaw - self.body_yaw)
                    * Quat::from_rotation_x(input.pitch),
            )
            .arms(arms)
            .legs(legs)
            .bob(Self::BOB * sway)
            .crouch(*self.crouch)
            .build()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Check the actual fore-aft angles at both ground speeds, independent of breathing.
    #[test]
    fn limbs_swing_in_opposition() {
        for (speed, peak) in [(4.3, 40.), (8., 60.)] {
            let mut input = AvatarInput::builder().grounded(true).build();
            let mut gait = Gait::from(&input);
            let mut maximum = 0_f32;
            for _ in 0..120 {
                input.position.z -= speed / 60.;
                let pose = gait.advance(&input, 1. / 60.);
                let [right, left] = pose.legs.map(|q| q * Vec3::NEG_Y);
                let [arm, other] = pose.arms.map(|q| q * Vec3::NEG_Y);
                assert!((right.z + left.z).abs() < 0.001);
                assert!((arm.z - left.z).abs() < 0.005);
                assert!((other.z - right.z).abs() < 0.005);
                maximum = maximum.max(right.z.abs().asin().to_degrees());
            }
            assert!((maximum - peak).abs() < 1., "{maximum}");
        }
    }

    /// After a stop only a small four-second breathing cycle may remain.
    #[test]
    fn gait_settles_when_stopped() {
        let mut input = AvatarInput::builder().grounded(true).build();
        let mut gait = Gait::from(&input);
        for _ in 0..24 {
            input.position.z -= 0.1;
            gait.advance(&input, 1. / 60.);
        }
        let rest = gait.advance(&input, 0.2);
        assert!(
            rest.legs
                .into_iter()
                .all(|q| q.abs_diff_eq(Quat::IDENTITY, 1e-5))
        );
        let mut maximum = 0_f32;
        for _ in 0..80 {
            let pose = gait.advance(&input, 0.05);
            maximum = maximum.max(
                Side::Right
                    .select(pose.arms)
                    .angle_between(Quat::IDENTITY)
                    .to_degrees(),
            );
        }
        assert!((0.5..=3.01).contains(&maximum));
        let again = gait.advance(&input, 0.);
        assert!(
            Side::Right
                .select(again.arms)
                .abs_diff_eq(Side::Right.select(rest.arms), 1e-4)
        );
    }

    /// A sudden turn and a wrap through pi must keep the head on the current sightline.
    #[test]
    fn body_yaw_stays_near_view() {
        let mut input =
            AvatarInput::builder().grounded(true).pitch(0.4).build();
        let mut gait = Gait::from(&input);
        for yaw in [PI - 0.02, -PI + 0.02, 0.1] {
            input.yaw = yaw;
            let pose = gait.advance(&input, 1. / 60.);
            let body = Quat::from_rotation_y(pose.body_yaw);
            let view = Quat::from_rotation_y(yaw);
            assert!(body.angle_between(view).to_degrees() <= 50.01);
            assert!(
                (body * pose.head)
                    .angle_between(view * Quat::from_rotation_x(0.4))
                    < 0.001
            );
        }
    }

    /// A stroke has two neutral endpoints and leaves the other arm and legs alone.
    #[test]
    fn swing_moves_only_its_arm() {
        let mut input = AvatarInput::builder().grounded(true).build();
        let mut gait = Gait::from(&input);
        let rest = gait.advance(&input, 0.);
        for [hand, other] in [Side::ALL, [Side::Left, Side::Right]] {
            hand.select(input.hands.each_mut()).swing = 0.5;
            let stroke = gait.advance(&input, 0.);
            assert!(
                hand.select(stroke.arms)
                    .angle_between(hand.select(rest.arms))
                    > 0.8
            );
            assert_eq!(other.select(stroke.arms), other.select(rest.arms));
            assert_eq!(stroke.legs, rest.legs);
            hand.select(input.hands.each_mut()).swing = 1.;
            assert!(
                hand.select(gait.advance(&input, 0.).arms)
                    .abs_diff_eq(hand.select(rest.arms), 1e-5)
            );
        }
    }

    /// A held item tilts the arm forward, and a bite brings that hand up and in.
    #[test]
    fn eating_raises_the_hand() {
        for [hand, other] in [Side::ALL, [Side::Left, Side::Right]] {
            let side = hand.sign();
            let mut input = AvatarInput::builder().grounded(true).build();
            hand.select(input.hands.each_mut()).item =
                Some(voxelith_core::ItemId(1).into());
            let mut gait = Gait::from(&input);
            let held = gait.advance(&input, 0.);
            let forward = -(hand.select(held.arms) * Vec3::NEG_Y).z;
            assert!((forward.asin().to_degrees() - 18.).abs() < 1.);
            hand.select(input.hands.each_mut()).grasp = Some(Grasp::Bite(0.25));
            let bite = gait.advance(&input, 0.);
            let wrist = Vec3::new(5. * side, 22., 0.)
                + hand.select(bite.arms) * (Vec3::NEG_Y * 10.);
            assert!(
                wrist.x.abs() < 3. && wrist.y > 24. && wrist.z < -4.,
                "{wrist}"
            );
            assert_eq!(other.select(bite.arms), other.select(held.arms));
            hand.select(input.hands.each_mut()).grasp = Some(Grasp::Bite(0.5));
            let bob = hand
                .select(gait.advance(&input, 0.).arms)
                .angle_between(hand.select(bite.arms));
            assert!((0.01..0.2).contains(&bob));
        }
    }

    /// Whoever aims up or down turns both arms as one, so the hand stays at the string.
    #[test]
    fn drawing_arms_aim_together() {
        let apart = |pitch: f32| {
            let mut input =
                AvatarInput::builder().grounded(true).pitch(pitch).build();
            for (hand, string) in input.hands.iter_mut().zip([false, true]) {
                hand.grasp = Some(Grasp::Draw {
                    seconds: 1.,
                    power: 1.,
                    string,
                });
            }
            let arms = Gait::from(&input).advance(&input, 0.).arms;
            let [bow, string] = arms.map(|arm| arm * Vec3::NEG_Y);
            assert!((bow.y - pitch.sin() * bow.zy().length()).abs() < 1e-5);
            bow.distance(string)
        };
        let level = apart(0.);
        for degrees in [-60_f32, 45., 60.] {
            let gap = apart(degrees.to_radians());
            assert!((gap - level).abs() < 1e-5, "{degrees}: {gap}");
        }
    }

    /// Sideways and reverse motion must turn smoothly toward travel within the neck limit.
    #[test]
    fn walking_backwards_and_strafing_turn_the_body() {
        for direction in [DVec3::Z, DVec3::X, DVec3::NEG_X] {
            let mut input = AvatarInput::builder().grounded(true).build();
            let mut gait = Gait::from(&input);
            for frame in 1..=12 {
                input.position += direction * 0.07;
                let yaw = gait.advance(&input, 1. / 60.).body_yaw.to_degrees();
                assert!(yaw.abs() <= 50.01);
                if frame == 1 {
                    assert!(yaw.abs() > 0. && yaw.abs() < 25.);
                } else if frame == 12 {
                    assert!(yaw.abs() > 45.);
                    assert!(yaw * direction.x as f32 <= 0.);
                }
            }
        }
    }

    /// The body bends down evenly and arrives together with the camera at any frame rate.
    #[test]
    fn bodies_go_down_evenly() {
        for frames in [3_u8, 15, 60] {
            let mut input = AvatarInput::builder().grounded(true).build();
            let mut gait = Gait::from(&input);
            input.sneaking = true;
            for frame in 1..=frames {
                let dt = 0.15 / f32::from(frames);
                let bent = gait.advance(&input, dt).crouch;
                let share = f32::from(frame) / f32::from(frames);
                assert!((bent - share).abs() < 1e-4, "{bent} at {share}");
            }
        }
    }

    /// A jump opens both arms, while flight keeps the stroke small even at full speed.
    #[test]
    fn airborne_pose_differs_from_flight() {
        let mut input = AvatarInput::builder().grounded(false).build();
        let mut gait = Gait::from(&input);
        for dy in [0.1, -0.1] {
            input.position.y += dy;
            let pose = gait.advance(&input, 0.1);
            assert!((Side::Right.select(pose.arms) * Vec3::NEG_Y).x > 0.15);
            assert!((pose.arms[1] * Vec3::NEG_Y).x < -0.15);
            assert!(pose.legs[0].angle_between(pose.legs[1]) < 0.5);
        }
        input.flying = true;
        for _ in 0..20 {
            input.position.z -= 0.5;
            let pose = gait.advance(&input, 0.05);
            for limb in pose.arms.into_iter().chain(pose.legs) {
                assert!(limb.angle_between(Quat::IDENTITY) < 0.25);
            }
        }
    }
}
