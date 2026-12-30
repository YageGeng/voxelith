//! Tell the motions what the traveller does, from kinematics and hand actions alone.
use std::f32::consts::{PI, TAU};

use bevy::{math::DVec3, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_protocol::{PlayerPose, Posture};

use super::{
    Side,
    motion::{Playback, Signal, Signals},
    traveler::Traveler,
};
use crate::items::ItemLook;

/// Keep a wrist's action phases and equipped item together in every projection.
#[derive(Clone, Copy, Debug, Default, PartialEq, TypedBuilder)]
#[builder(field_defaults(default))]
pub(crate) struct HandInput {
    pub swing: f32,
    pub grasp: Option<Grasp>,
    pub item: Option<ItemLook>,
    /// What the hand does with a fishing line. The view from the own eyes shows a stroke.
    pub line: Option<Tackling>,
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
    /// Swirl a pan with both hands, for so many seconds by now.
    Pan(f32),
}

impl Grasp {
    /// Both arms need this long to bring a bow up.
    pub(super) const RAISE: f32 = 0.2;
}

/// The part of a fishing line that a hand is busy with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Tackling {
    /// How far a cast has come, up to one.
    Cast(f32),
    /// The float is out there.
    Wait,
    /// How far the line has been pulled in, up to one.
    Reel(f32),
}

impl HandInput {
    /// Tell the motions what this hand does.
    fn signal(&self, side: Side, signals: &mut Signals) {
        let action = match (self.grasp, self.line) {
            (Some(Grasp::Bite(share)), _) => Some((Signal::Bite, share)),
            // One motion moves both arms, and the hand with the bow leads.
            (Some(Grasp::Draw { string: true, .. }), _) => return,
            (Some(Grasp::Draw { power, .. }), _) => Some((Signal::Bow, power)),
            (Some(Grasp::Throw(aimed)), _) => Some((Signal::Throw, aimed)),
            (Some(Grasp::Carry), _) => Some((Signal::Carry, 1.)),
            (Some(Grasp::Guard), _) => Some((Signal::Guard, 1.)),
            // One motion moves both arms here as well.
            (Some(Grasp::Pan(_)), _) => Some((Signal::Pan, 1.)),
            (None, Some(Tackling::Cast(share))) => Some((Signal::Cast, share)),
            (None, Some(Tackling::Wait)) => Some((Signal::Angling, 1.)),
            (None, Some(Tackling::Reel(share))) => Some((Signal::Reel, share)),
            (None, None) if self.swing > 0. => {
                Some((Signal::Swing, self.swing))
            },
            (None, None) => None,
        };
        if let Some((signal, value)) = action {
            signals.set_hand(side, signal, value);
        }
        // Whatever hangs from the hand keeps the arm a little raised below any action.
        if self.item.is_some() {
            signals.set_hand(side, Signal::Hold, 1.);
        }
    }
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
    pub posture: Posture,
    #[builder(default)]
    pub wet: bool,
    #[builder(default)]
    pub climbing: bool,
    #[builder(default)]
    pub hands: [HandInput; 2],
}

/// How the whole body stands before any joint bends.
pub(super) struct Bearing {
    pub body_yaw: f32,
    /// Where the eyes look, relative to the body.
    pub look: Quat,
    /// How far a step carries the hands before the eye to the side and down, in blocks.
    pub bob: Vec2,
}

/// Keep only the last sample and the phases that must survive between frames.
#[derive(TypedBuilder)]
pub(super) struct Gait {
    previous: DVec3,
    body_yaw: f32,
    /// Blocks per second on the way and upwards, without the jitter of single frames.
    #[builder(default)]
    speed: f32,
    #[builder(default)]
    rise: f32,
    /// Seconds in the air, and since the feet came down from a real fall or jump.
    #[builder(default)]
    airborne: f32,
    #[builder(default = Self::LONG_AGO)]
    landed: f32,
    /// The step and its size that the hands before the eye follow.
    #[builder(default)]
    stride: f32,
    #[builder(default)]
    amplitude: f32,
    #[builder(default)]
    pub playback: Playback,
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
    /// The measured speed settles within about this time.
    const SETTLES: f32 = 0.05;
    /// Shorter hops, as on stairs, do not end with a landing.
    const HOP: f32 = 0.2;
    /// No motion waits for a landing that is over for so many seconds.
    const LONG_AGO: f32 = 1000.;
    /// Nobody covers more blocks than this in one frame, except when the server moves them.
    const LEAP: f32 = 4.;

    /// Turn toward travel in view-relative space, taking the shortest way through the yaw seam.
    fn turn(&mut self, yaw: f32, travel: Vec2, dt: f32) {
        const LIMIT: f32 = 50_f32.to_radians();
        let wrap = voxelith_core::wrap_angle;
        let current = wrap(self.body_yaw - yaw);
        let target = if travel.length_squared() > 1e-12 {
            let ahead = wrap((-travel.x).atan2(-travel.y) - yaw);
            // On the way back the body faces ahead, and the steps run backwards.
            if ahead.abs() > PI * 0.5 + 0.1 {
                wrap(ahead + PI)
            } else {
                ahead
            }
        } else {
            0.
        };
        // Reach 95% in 0.2 seconds and enforce the neck limit even on a single fast mouse turn.
        let share = voxelith_core::approach(dt, 1. / 15.);
        let offset = current.lerp(target.clamp(-LIMIT, LIMIT), share);
        self.body_yaw = yaw + offset.clamp(-LIMIT, LIMIT);
    }

    /// Advance by distance so blocked movement cannot cycle the legs in place.
    pub fn advance(
        &mut self,
        input: &AvatarInput,
        traveler: &Traveler,
        dt: f32,
    ) -> Bearing {
        let way = (input.position - self.previous).as_vec3();
        self.previous = input.position;
        // Only a correction or a respawn goes that far, which are no steps.
        let way = if way.length() > Self::LEAP {
            Vec3::ZERO
        } else {
            way
        };
        let travel = way.xz();
        self.turn(input.yaw, travel, dt);
        let distance = if input.wet {
            way.length()
        } else {
            travel.length()
        };
        if dt > 0. {
            let share = voxelith_core::approach(dt, Self::SETTLES);
            self.speed += (distance / dt - self.speed) * share;
            self.rise += (way.y / dt - self.rise) * share;
        }
        self.touch(input, dt);
        self.sway(travel.length(), dt);
        let ahead = Vec2::new(-self.body_yaw.sin(), -self.body_yaw.cos());
        let blocks = if travel.dot(ahead) < 0. {
            -distance
        } else {
            distance
        };
        let signals = self.signals(input);
        self.playback
            .advance(&traveler.motions, &signals, blocks, dt);
        let sway = Vec2::new(self.stride.sin(), -self.stride.cos().abs());
        Bearing {
            body_yaw: self.body_yaw,
            look: Quat::from_rotation_y(input.yaw - self.body_yaw)
                * Quat::from_rotation_x(input.pitch),
            // Twice in a stride both feet pass each other, where the hands are lowest.
            bob: Self::BOB * sway * self.amplitude,
        }
    }

    /// Count the time in the air, and since the feet have touched the ground again.
    fn touch(&mut self, input: &AvatarInput, dt: f32) {
        let carried = input.flying || input.wet || input.climbing;
        if !input.grounded && !carried {
            self.airborne += dt;
            self.landed = Self::LONG_AGO;
            return;
        }
        self.landed = if input.grounded && self.airborne > Self::HOP {
            0.
        } else {
            (self.landed + dt).min(Self::LONG_AGO)
        };
        self.airborne = 0.;
    }

    /// Carry the hands before the eye along with the steps.
    fn sway(&mut self, distance: f32, dt: f32) {
        const STEP: f32 = 2.5;
        // A full step settles within 0.2 seconds regardless of frame rate.
        const CHANGE: f32 = 7.5;
        let speed = distance / dt.max(f32::EPSILON);
        let target = (speed / PlayerPose::WALK_SPEED as f32).min(1.);
        self.amplitude +=
            (target - self.amplitude).clamp(-CHANGE * dt, CHANGE * dt);
        self.stride = (self.stride + distance * TAU / STEP) % TAU;
    }

    /// Say in numbers what the traveller does at this moment.
    fn signals(&self, input: &AvatarInput) -> Signals {
        let mut signals = Signals::default();
        for (signal, value) in [
            (Signal::Speed, self.speed),
            (Signal::Rise, self.rise),
            (Signal::Airborne, self.airborne),
            (Signal::Landed, self.landed),
        ] {
            signals.set(signal, value);
        }
        for (signal, on) in [
            (Signal::Grounded, input.grounded),
            (Signal::Flying, input.flying),
            (Signal::Sneaking, input.posture == Posture::Sneaking),
            (Signal::Swimming, input.posture == Posture::Swimming),
            (Signal::Wet, input.wet),
            (Signal::Climbing, input.climbing),
        ] {
            signals.set(signal, u8::from(on));
        }
        for side in Side::ALL {
            side.select(input.hands).signal(side, &mut signals);
        }
        signals
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Harness;

    /// A traveller that moves without a world, one frame after the other.
    #[derive(TypedBuilder)]
    struct Stage {
        traveler: Traveler,
        gait: Gait,
        input: AvatarInput,
        #[builder(default = 1. / 60.)]
        dt: f32,
    }

    impl Stage {
        const AHEAD: DVec3 = DVec3::NEG_Z;

        /// Stand on the ground.
        fn new() -> Self {
            let input = AvatarInput::builder().grounded(true).build();
            Self::builder()
                .traveler(Harness::wardrobe().traveler)
                .gait(Gait::from(&input))
                .input(input)
                .build()
        }

        /// Go on for some frames at this many blocks per second.
        fn go(&mut self, velocity: DVec3, frames: u32) -> Vec<Transform> {
            let mut pose = Vec::new();
            for _ in 0..frames {
                self.input.position += velocity * f64::from(self.dt);
                let bearing =
                    self.gait.advance(&self.input, &self.traveler, self.dt);
                pose = self.gait.playback.pose(
                    &self.traveler.motions,
                    &self.traveler.skeleton,
                    bearing.look,
                );
            }
            pose
        }

        /// Place every part relative to the feet, before the body turns.
        fn whole(&self, pose: &[Transform]) -> Vec<Mat4> {
            let mut places: Vec<Mat4> = Vec::new();
            for (part, joint) in self.traveler.skeleton.parts.iter().zip(pose) {
                let above = part.parent.map_or(Mat4::IDENTITY, |i| places[i]);
                places.push(above * joint.to_matrix());
            }
            places
        }

        /// Find the lowest corner of the skin.
        fn lowest(&self, pose: &[Transform]) -> f32 {
            let places = self.whole(pose);
            let parts = self.traveler.skeleton.parts.iter().zip(places);
            let corners = parts.flat_map(|(part, place)| {
                let slab = &part.boxes[0];
                [-1., 1.].into_iter().flat_map(move |x| {
                    [-1., 1.].map(|z| {
                        let corner = slab.half * Vec3::new(x, -1., z);
                        place.transform_point3(slab.center + corner).y
                    })
                })
            });
            corners.fold(f32::MAX, f32::min)
        }

        /// Read how far a joint is bent about its first axis, in degrees.
        fn bend(&self, pose: &[Transform], name: &str) -> f32 {
            let place = self.traveler.skeleton.place(name).unwrap();
            let (_, x, _) = pose[place].rotation.to_euler(EulerRot::YXZ);
            x.to_degrees()
        }

        /// Find the middle of a fist relative to the feet.
        fn fist(&self, pose: &[Transform], side: Side) -> Vec3 {
            let hand = side.select(self.traveler.hands);
            self.whole(pose)[hand].transform_point3(Vec3::NEG_Y * 0.0675)
        }

        /// Draw a bow in the main hand this far.
        fn draw(&mut self, power: f32) {
            for (hand, string) in self.input.hands.iter_mut().zip([false, true])
            {
                hand.grasp = Some(Grasp::Draw {
                    seconds: 1.,
                    power,
                    string,
                });
            }
        }
    }

    /// Legs swing against each other with bent knees, and wider in a run than in a walk.
    #[test]
    fn steps_match_the_speed() {
        let mut widest = Vec::new();
        for speed in [
            PlayerPose::SNEAK_SPEED,
            PlayerPose::WALK_SPEED,
            PlayerPose::SPRINT_SPEED,
        ] {
            let mut stage = Stage::new();
            if speed < 2. {
                stage.input.posture = Posture::Sneaking;
            }
            stage.go(Stage::AHEAD * speed, 60);
            let (mut thigh, mut knee) = (0_f32, 0_f32);
            for _ in 0..90 {
                let pose = stage.go(Stage::AHEAD * speed, 1);
                let [right, left] =
                    ["thigh_r", "thigh_l"].map(|it| stage.bend(&pose, it));
                thigh = thigh.max((right - left).abs());
                knee = knee.min(stage.bend(&pose, "shin_r"));
                // No foot floats or sinks in much, except in the leap of a run.
                let low = stage.lowest(&pose);
                let leap = if speed > 5. { 0.2 } else { 0.13 };
                assert!((-0.08..leap).contains(&low), "{speed}: {low}");
            }
            assert!(knee < -50., "{speed}: {knee}");
            widest.push(thigh);
        }
        assert!(widest.is_sorted(), "{widest:?}");
        assert!(widest[2] > 75., "{widest:?}");
    }

    /// The same way takes the same steps at any frame rate, and none before a wall.
    #[test]
    fn steps_follow_the_way() {
        let after = |frames: u32| {
            let mut stage = Stage::new();
            stage.dt = 1. / frames as f32;
            let pose =
                stage.go(Stage::AHEAD * PlayerPose::WALK_SPEED, frames * 2);
            stage.bend(&pose, "thigh_r")
        };
        assert!((after(60) - after(240)).abs() < 4.);
        let mut stage = Stage::new();
        stage.go(Stage::AHEAD * PlayerPose::WALK_SPEED, 40);
        let still = stage.go(DVec3::ZERO, 60);
        for limb in ["thigh_r", "thigh_l", "shin_r", "shin_l"] {
            assert!(stage.bend(&still, limb).abs() < 1e-3, "{limb}");
        }
    }

    /// No joint jumps when one action gives way to another, whatever the legs do.
    #[test]
    fn actions_blend_without_a_jump() {
        let mut stage = Stage::new();
        let mut last = stage.go(DVec3::ZERO, 2);
        let mut fastest = (0_f32, "");
        type Act = (&'static str, DVec3, fn(&mut Stage));
        let acts: [Act; 14] = [
            ("walk", Stage::AHEAD * 4.317, |_| {}),
            ("run", Stage::AHEAD * 5.612, |_| {}),
            ("draw", Stage::AHEAD * 5.612, |it| it.draw(0.8)),
            ("sneak", Stage::AHEAD * 1.295, |it| {
                it.input.posture = Posture::Sneaking
            }),
            ("shoot", Stage::AHEAD * 1.295, |it| {
                it.input.hands = default()
            }),
            ("jump", DVec3::Y * 8., |it| {
                it.input.posture = Posture::Standing;
                it.input.grounded = false;
            }),
            ("fall", DVec3::Y * -8., |_| {}),
            ("land", DVec3::ZERO, |it| it.input.grounded = true),
            ("wade", Stage::AHEAD * 2.2, |it| it.input.wet = true),
            ("tread", DVec3::ZERO, |it| it.input.grounded = false),
            ("swim", Stage::AHEAD * 3.918, |it| {
                it.input.posture = Posture::Swimming
            }),
            ("rise", Stage::AHEAD * 2.2, |it| {
                it.input.posture = Posture::Standing
            }),
            ("shore", Stage::AHEAD * 4.317, |it| {
                it.input.wet = false;
                it.input.grounded = true;
            }),
            ("stop", DVec3::ZERO, |_| {}),
        ];
        for (name, velocity, act) in acts {
            act(&mut stage);
            for _ in 0..40 {
                let pose = stage.go(velocity, 1);
                for (now, before) in pose.iter().zip(&last) {
                    let turn = now.rotation.angle_between(before.rotation);
                    fastest = if turn > fastest.0 {
                        (turn, name)
                    } else {
                        fastest
                    };
                }
                last = pose;
            }
        }
        // The fastest strokes of a run and of a landing are about this quick.
        assert!(fastest.0.to_degrees() < 32., "{fastest:?}");
    }

    /// Swimming arms go around in circles, and nothing of that shows as a jump, wherever the
    /// steps were when it began or ended.
    #[test]
    fn swims_begin_and_end_at_any_step() {
        for frames in 1..=60 {
            let mut stage = Stage::new();
            stage.input.wet = true;
            stage.input.grounded = false;
            let mut last = stage.go(Stage::AHEAD * 2.2, 40 + frames);
            for (posture, speed) in [
                (Posture::Swimming, 3.918),
                (Posture::Standing, 2.2),
                (Posture::Swimming, 3.918),
            ] {
                stage.input.posture = posture;
                for frame in 0..30 {
                    let pose = stage.go(Stage::AHEAD * speed, 1);
                    for (now, before) in pose.iter().zip(&last) {
                        let turn = now.rotation.angle_between(before.rotation);
                        let turn = turn.to_degrees();
                        assert!(
                            turn < 35.,
                            "{frames} {posture:?} {frame}: {turn}"
                        );
                    }
                    last = pose;
                }
            }
        }
    }

    /// Whatever the hands do on the way and wherever the water ends, no arm flips over.
    #[test]
    fn interrupted_swims_never_flip_an_arm() {
        type Act = fn(&mut Stage);
        let swim: Act = |it| it.input.posture = Posture::Swimming;
        let wade: Act = |it| it.input.posture = Posture::Standing;
        let strike: Act = |it| it.input.hands[0].swing = 0.5;
        let eat: Act = |it| it.input.hands[0].grasp = Some(Grasp::Bite(0.5));
        let rest: Act = |it| it.input.hands = default();
        let dry: Act = |it| it.input.wet = false;
        let wet: Act = |it| it.input.wet = true;
        // A flip is half a turn in one frame. A stroke takes over within three frames, and an
        // arm that has to go all the way around between swimming and crawling is quick as well.
        for ([act, back], fastest) in [
            ([wade, swim], 45.),
            ([strike, rest], 110.),
            ([eat, rest], 45.),
            ([dry, wet], 110.),
        ] {
            let mut most = 0_f32;
            for before in 1..=100 {
                for during in [3, 11, 20] {
                    let mut stage = Stage::new();
                    stage.input.wet = true;
                    stage.input.grounded = false;
                    let mut last = stage.go(Stage::AHEAD * 2.2, 40);
                    for (act, frames) in
                        [(swim, before), (act, during), (back, 20)]
                    {
                        act(&mut stage);
                        for _ in 0..frames {
                            let pose = stage.go(Stage::AHEAD * 3.918, 1);
                            let turns = pose.iter().zip(&last).map(|(a, b)| {
                                a.rotation.angle_between(b.rotation)
                            });
                            most = turns.fold(most, f32::max);
                            last = pose;
                        }
                    }
                }
            }
            let most = most.to_degrees();
            assert!(most < fastest, "{most} of {fastest}");
        }
    }

    /// A second action in the same layer takes nothing from the first one.
    #[test]
    fn hands_strike_one_after_the_other() {
        for before in 1..=100 {
            let mut stage = Stage::new();
            stage.input.wet = true;
            stage.input.grounded = false;
            stage.input.posture = Posture::Swimming;
            let mut last = stage.go(Stage::AHEAD * 3.918, before);
            for frame in 0..60_u8 {
                let stroke = |start: u8| {
                    let passed = f32::from(frame.saturating_sub(start));
                    (passed / 18.).min(1.) % 1.
                };
                let [right, left] = &mut stage.input.hands;
                (right.swing, left.swing) = (stroke(20), stroke(0));
                let pose = stage.go(Stage::AHEAD * 3.918, 1);
                for (now, old) in pose.iter().zip(&last) {
                    let turn = now.rotation.angle_between(old.rotation);
                    let turn = turn.to_degrees();
                    assert!(turn < 110., "{before} {frame}: {turn}");
                }
                last = pose;
            }
        }
    }

    /// Arms that act leave the hips where the legs carry them: the feet stay on the ground,
    /// and nobody breaks through the roof of a low gap.
    #[test]
    fn arms_never_lift_the_body() {
        let mut stage = Stage::new();
        stage.input.posture = Posture::Sneaking;
        for busy in [false, true] {
            if busy {
                stage.draw(1.);
            }
            let pose = stage.go(DVec3::ZERO, 60);
            let low = stage.lowest(&pose);
            assert!(low.abs() < 0.03, "{busy}: {low}");
        }
        let mut stage = Stage::new();
        stage.input.posture = Posture::Swimming;
        for act in [
            None,
            Some(Grasp::Bite(0.5)),
            Some(Grasp::Throw(1.)),
            Some(Grasp::Draw {
                seconds: 1.,
                power: 1.,
                string: false,
            }),
        ] {
            stage.input.hands[0].grasp = act;
            let pose = stage.go(DVec3::ZERO, 60);
            let head = stage.traveler.skeleton.place("head").unwrap();
            let head = stage.whole(&pose)[head];
            let top = head.transform_point3(Vec3::Y * 0.315).y;
            assert!(top < 0.95, "{act:?}: {top}");
        }
    }

    /// The legs go on below a drawn bow exactly as without one.
    #[test]
    fn arms_aim_while_legs_walk() {
        for (posture, speed) in [
            (Posture::Standing, 4.317),
            (Posture::Sneaking, 1.295),
            (Posture::Standing, 5.612),
        ] {
            let [mut free, mut aiming] = [Stage::new(), Stage::new()];
            aiming.draw(1.);
            for stage in [&mut free, &mut aiming] {
                stage.input.posture = posture;
                stage.go(Stage::AHEAD * speed, 45);
            }
            let [free_pose, aimed] = [&mut free, &mut aiming]
                .map(|it| it.go(Stage::AHEAD * speed, 1));
            for limb in ["thigh_r", "shin_r", "foot_l", "thigh_l"] {
                let gap =
                    free.bend(&free_pose, limb) - aiming.bend(&aimed, limb);
                assert!(gap.abs() < 1e-3, "{limb}: {gap}");
            }
            let gap = free.bend(&free_pose, "upper_arm_r")
                - aiming.bend(&aimed, "upper_arm_r");
            assert!(gap.abs() > 5., "{gap}");
        }
    }

    /// The hand with the bow stretches out along the sight, and the other one ends up behind
    /// it beside the shoulder, on every slope.
    #[test]
    fn a_drawn_bow_follows_the_eyes() {
        for degrees in [-50_f32, -20., 0., 20., 50.] {
            let mut stage = Stage::new();
            stage.input.pitch = degrees.to_radians();
            stage.draw(0.);
            let near = stage.go(DVec3::ZERO, 60);
            stage.draw(1.);
            let full = stage.go(DVec3::ZERO, 60);
            let [bow, string] = Side::ALL.map(|side| stage.fist(&full, side));
            let sight = Quat::from_rotation_x(stage.input.pitch) * Vec3::NEG_Z;
            let arrow = bow - string;
            assert!(
                arrow.angle_between(sight).to_degrees() < 10.,
                "{degrees}: {arrow}"
            );
            assert!((0.72..0.95).contains(&arrow.length()), "{arrow}");
            assert!(
                stage.bend(&full, "forearm_r") < 15.,
                "the arm is straight"
            );
            let [before, start] = Side::ALL.map(|side| stage.fist(&near, side));
            let drawn = arrow.length() - before.distance(start);
            assert!(drawn > 0.4, "{degrees}: {drawn}");
        }
    }

    /// A swimmer lies along the sight and stays within the flat body that the world knows.
    #[test]
    fn swimmers_lie_along_the_sight() {
        for degrees in [-60_f32, 0., 30.] {
            let mut stage = Stage::new();
            stage.input.wet = true;
            stage.input.posture = Posture::Swimming;
            stage.input.grounded = false;
            stage.input.pitch = degrees.to_radians();
            let sight = Quat::from_rotation_x(stage.input.pitch) * Vec3::NEG_Z;
            let pose = stage.go(sight.as_dvec3() * 3.918, 60);
            let places = stage.whole(&pose);
            let spine = places[1].transform_vector3(Vec3::Y);
            assert!(spine.angle_between(sight).to_degrees() < 15., "{spine}");
            if degrees == 0. {
                let hips = places[0].transform_point3(Vec3::ZERO).y;
                assert!((0.2..0.4).contains(&hips), "{hips}");
            }
        }
    }

    /// A jump and a fall look different, and only a real fall ends with bent knees.
    #[test]
    fn landings_bend_the_knees() {
        let mut stage = Stage::new();
        stage.input.grounded = false;
        let up = stage.go(DVec3::Y * 6., 15);
        let down = stage.go(DVec3::NEG_Y * 6., 20);
        assert!(
            stage.bend(&up, "thigh_r") - stage.bend(&down, "thigh_r") > 15.
        );
        stage.input.grounded = true;
        let mut deepest = 0_f32;
        for _ in 0..20 {
            let pose = stage.go(DVec3::ZERO, 1);
            deepest = deepest.min(stage.bend(&pose, "shin_l"));
        }
        assert!(deepest < -40., "{deepest}");
        let rest = stage.go(DVec3::ZERO, 60);
        assert!(stage.bend(&rest, "shin_l").abs() < 1e-3);
        // Two frames in the air are a stair.
        stage.input.grounded = false;
        stage.go(DVec3::NEG_Y, 2);
        stage.input.grounded = true;
        let pose = stage.go(DVec3::ZERO, 5);
        assert!(stage.bend(&pose, "shin_l") > -10.);
    }

    /// The head keeps to the sight within the limit of the neck, also through the yaw seam.
    #[test]
    fn heads_follow_the_sight() {
        let mut stage = Stage::new();
        stage.input.pitch = 0.4;
        for yaw in [PI - 0.02, -PI + 0.02, 0.1] {
            stage.input.yaw = yaw;
            let pose = stage.go(DVec3::ZERO, 1);
            let body = Quat::from_rotation_y(stage.gait.body_yaw);
            let view = Quat::from_rotation_y(yaw);
            assert!(body.angle_between(view).to_degrees() <= 50.01);
            let head = stage.traveler.skeleton.place("head").unwrap();
            let head = stage.whole(&pose)[head].to_scale_rotation_translation();
            let sight = view * Quat::from_rotation_x(0.4);
            assert!((body * head.1).angle_between(sight) < 0.001);
        }
    }

    /// Sideways steps turn the body toward the way, and steps back run backwards.
    #[test]
    fn strafing_turns_the_body() {
        for direction in [DVec3::X, DVec3::NEG_X] {
            let mut stage = Stage::new();
            stage.go(direction * 4., 1);
            let yaw = stage.gait.body_yaw.to_degrees();
            assert!((0. ..25.).contains(&yaw.abs()), "{yaw}");
            stage.go(direction * 4., 12);
            let yaw = stage.gait.body_yaw.to_degrees();
            assert!((45. ..50.01).contains(&yaw.abs()), "{yaw}");
            assert!(yaw * direction.x as f32 <= 0.);
        }
        let mut stage = Stage::new();
        stage.go(Stage::AHEAD * 4., 60);
        let there = stage.go(DVec3::ZERO, 1);
        stage.go(Stage::AHEAD * 4., 20);
        stage.go(-Stage::AHEAD * 4., 20);
        let back = stage.go(DVec3::ZERO, 1);
        assert!(stage.gait.body_yaw.abs() < 0.01);
        let gap = stage.bend(&there, "thigh_r") - stage.bend(&back, "thigh_r");
        assert!(gap.abs() < 6., "{gap}");
    }

    /// A stroke, a bite or a shield moves the arm of its side and no leg.
    #[test]
    fn hands_act_on_their_own_side() {
        let actions = [
            HandInput::builder().swing(0.4).build(),
            HandInput::builder().grasp(Some(Grasp::Bite(0.5))).build(),
            HandInput::builder().grasp(Some(Grasp::Guard)).build(),
        ];
        for action in actions {
            for side in Side::ALL {
                let mut stage = Stage::new();
                let rest = stage.go(DVec3::ZERO, 1);
                *side.select(stage.input.hands.each_mut()) = action;
                let pose = stage.go(DVec3::ZERO, 20);
                let moved = |side: Side, part: &str| {
                    let place = stage.traveler.skeleton.place(&side.part(part));
                    let place = place.unwrap();
                    pose[place].rotation.angle_between(rest[place].rotation)
                };
                assert!(moved(side, "forearm") > 0.4, "{action:?}");
                assert!(moved(side.other(), "forearm") < 0.1, "{action:?}");
                assert!(moved(side, "thigh") < 1e-3, "{action:?}");
            }
        }
    }

    /// The rod whips over the shoulder and rests before the chest in both hands.
    #[test]
    fn casting_moves_both_hands() {
        let mut stage = Stage::new();
        let mut at = |line, frames| {
            stage.input.hands[0].line = Some(line);
            let pose = stage.go(DVec3::ZERO, frames);
            Side::ALL.map(|side| stage.fist(&pose, side))
        };
        let [back, _] = at(Tackling::Cast(0.38), 30);
        let [ahead, _] = at(Tackling::Cast(0.6), 30);
        assert!(back.y > ahead.y + 0.2 && back.z > ahead.z + 0.2);
        let [main, other] = at(Tackling::Wait, 60);
        assert!(main.distance(other) < 0.3, "{main} {other}");
        assert!(main.z < -0.25 && main.x.abs() < 0.15, "{main}");
    }
}
