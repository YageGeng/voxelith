//! Motions that files describe: when they play, what moves them on, and which joints they turn.
//!
//! Every file in the `motions` directory of a pack is one motion. All motions whose conditions
//! hold play at once. They ease in and out, share their layer by weight, and each layer covers
//! those below it only as far as its weights reach. Walking legs thus go on below a drawn bow.
mod playback;
mod signal;

use std::{collections::HashMap, fs, path::Path};

use bevy::prelude::*;
use serde::{Deserialize, de::IntoDeserializer};
use typed_builder::TypedBuilder;
use voxelith_core::MotionBook;

use super::Side;
use crate::skeleton::{Skeleton, Track};
pub(super) use playback::Playback;
pub(super) use signal::{Signal, Signals};

/// The values of a signal at which a motion plays.
#[derive(Clone, Copy, Deserialize)]
#[serde(untagged)]
enum Span {
    Flag(bool),
    Between([f32; 2]),
}

impl Span {
    /// Tell whether any value lies in it.
    fn is_open(self) -> bool {
        let [low, high] = self.into();
        // A number that is too large for the file is infinite.
        low <= high && low.is_finite() && high.is_finite()
    }
}

impl From<Span> for [f32; 2] {
    /// Flags are exactly zero or one.
    fn from(span: Span) -> Self {
        match span {
            Span::Flag(on) => [f32::from(u8::from(on)); 2],
            Span::Between(ends) => ends,
        }
    }
}

/// How a motion treats the layers below it.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Deserialize,
)]
#[serde(rename_all = "lowercase")]
enum Blend {
    #[default]
    Cover,
    /// Turn the joints further from wherever they are.
    Add,
}

/// One motion as its file describes it. All angles are degrees, and all shifts are in the units
/// of the model. Names that end in `_r` and `_l` are the two sides of the body.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MotionFile {
    layer: i32,
    #[serde(default)]
    blend: Blend,
    /// All of these have to hold. A signal of a hand makes the motion one of the right hand,
    /// and its mirror image one of the left.
    when: HashMap<String, Span>,
    /// Seconds to ease in and out.
    #[serde(default = "MotionFile::ease")]
    ease: [f32; 2],
    /// What moves it on: time, the way, or a signal from zero to one. Without any of them it
    /// is a still pose.
    #[serde(default)]
    seconds: Option<f32>,
    #[serde(default)]
    stride: Option<f32>,
    #[serde(default)]
    follows: Option<Signal>,
    /// The moment of its cycle at which a stride begins anew each time, instead of joining the
    /// step that all others share.
    #[serde(default)]
    start: Option<f32>,
    /// The left side does the same as the right one, this part of a cycle later.
    #[serde(default)]
    twin: Option<f32>,
    /// How far it covers a part that it turns, which is entirely by default. All other parts
    /// go on with whatever the layers below do.
    #[serde(default)]
    weights: HashMap<String, f32>,
    /// How far a part turns with the eyes instead of its parent.
    #[serde(default)]
    gaze: HashMap<String, f32>,
    tracks: HashMap<String, Track>,
}

impl MotionFile {
    /// Most motions take over quickly and leave a little slower.
    fn ease() -> [f32; 2] {
        [0.12, 0.18]
    }

    /// Name the same part on the other side.
    fn across(name: &str) -> Option<String> {
        name.strip_suffix("_r")
            .map(|part| format!("{part}_l"))
            .or_else(|| Some(format!("{}_r", name.strip_suffix("_l")?)))
    }

    /// Put together what this motion does to one part.
    fn limb(&self, name: &str) -> Limb {
        let twin = self
            .twin
            .and_then(|delay| Some((Self::across(name)?, delay)));
        // What the file says about the part itself comes first.
        let share = |shares: &HashMap<String, f32>| {
            let other = || shares.get(&twin.as_ref()?.0);
            shares.get(name).or_else(other).copied()
        };
        let (track, delay) = match (self.tracks.get(name), &twin) {
            (Some(track), _) => (track.clone(), 0.),
            (None, Some((other, delay))) => {
                let track = self.tracks.get(other).map(Self::mirrored);
                (track.unwrap_or_default(), *delay)
            },
            (None, None) => Default::default(),
        };
        let gaze = share(&self.gaze).unwrap_or_default();
        let touched = gaze > 0.
            || !track.rotation.is_empty()
            || !track.position.is_empty();
        let weight = if touched {
            share(&self.weights).unwrap_or(1.)
        } else {
            0.
        };
        Limb::builder()
            .weight(weight)
            .gaze(gaze)
            .track(track)
            .delay(delay)
            .build()
    }

    /// Reflect all frames of a track.
    fn mirrored(track: &Track) -> Track {
        let flip = |frames: &[(f32, Vec3)], by: Vec3| {
            frames.iter().map(|&(time, it)| (time, it * by)).collect()
        };
        Track {
            rotation: flip(&track.rotation, Vec3::new(1., -1., -1.)),
            position: flip(&track.position, Vec3::new(-1., 1., 1.)),
        }
    }
}

/// What moves a motion on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pace {
    Still,
    Seconds(f32),
    /// Blocks on the way for each round. All of these keep step with each other.
    Stride(f32),
    Follows(Signal),
}

/// What one motion does to one part.
#[derive(Clone, TypedBuilder)]
struct Limb {
    #[builder(default)]
    weight: f32,
    #[builder(default)]
    gaze: f32,
    #[builder(default)]
    track: Track,
    /// How much later this part does everything.
    #[builder(default)]
    delay: f32,
}

/// One motion with a limb for every part, in the order of the skeleton.
#[derive(Clone, TypedBuilder)]
struct Motion {
    layer: i32,
    blend: Blend,
    side: Side,
    when: Vec<(Signal, [f32; 2])>,
    ease: [f32; 2],
    pace: Pace,
    #[builder(default)]
    start: Option<f32>,
    limbs: Vec<Limb>,
}

impl Motion {
    /// Name the layer that it shares with others of its kind.
    fn rank(&self) -> (i32, Blend) {
        (self.layer, self.blend)
    }

    /// Tell whether everything is as this motion wants it.
    fn plays(&self, signals: &Signals) -> bool {
        self.when.iter().all(|&(signal, [low, high])| {
            (low..=high).contains(&signals.get(self.side, signal))
        })
    }

    /// Tell whether one hand leads it, in what it waits for or in what moves it on.
    fn is_of_hand(&self) -> bool {
        let leads = match self.pace {
            Pace::Follows(signal) => signal.of_hand(),
            _ => false,
        };
        leads || self.when.iter().any(|(signal, _)| signal.of_hand())
    }

    /// Reflect the whole motion for the other hand.
    fn mirrored(&self, skeleton: &Skeleton) -> Self {
        let limbs = skeleton.parts.iter().enumerate().map(|(i, part)| {
            let other = MotionFile::across(&part.name)
                .and_then(|name| skeleton.place(&name));
            let limb = self.limbs.get(other.unwrap_or(i));
            limb.map_or_else(
                || Limb::builder().build(),
                |limb| Limb {
                    track: MotionFile::mirrored(&limb.track),
                    ..limb.clone()
                },
            )
        });
        Self {
            side: self.side.other(),
            limbs: limbs.collect(),
            ..self.clone()
        }
    }
}

/// Every motion of one skeleton, from the lowest layer to the highest.
#[derive(Default)]
pub(super) struct Motions(Vec<Motion>);

impl Motions {
    /// Read and check all files at boot, so that no broken one comes up during the game.
    pub(super) fn load(
        book: &MotionBook,
        skeleton: &Skeleton,
    ) -> Result<Self, String> {
        let mut motions = Vec::new();
        for path in book.0.values() {
            let read = Self::read(path, skeleton);
            motions.extend(
                read.map_err(|it| format!("{}: {it}", path.display()))?,
            );
        }
        // The order of the names decides within a layer, which only matters for sums.
        motions.sort_by_key(Motion::rank);
        Ok(Self(motions))
    }

    /// Read one file, which is two motions if it is about a hand.
    fn read(path: &Path, skeleton: &Skeleton) -> Result<Vec<Motion>, String> {
        let text = fs::read(path).map_err(|err| err.to_string())?;
        let mut json = serde_json::Deserializer::from_slice(&text);
        let file: MotionFile = serde_path_to_error::deserialize(&mut json)
            .map_err(|err| err.to_string())?;
        json.end().map_err(|err| err.to_string())?;
        let motion = file.link(skeleton)?;
        let other = motion.is_of_hand().then(|| motion.mirrored(skeleton));
        Ok([motion].into_iter().chain(other).collect())
    }
}

impl MotionFile {
    /// Check every number and sort everything like the parts.
    fn link(self, skeleton: &Skeleton) -> Result<Motion, String> {
        let pace = match (self.seconds, self.stride, self.follows) {
            (None, None, None) => Pace::Still,
            (Some(length), None, None) => Pace::Seconds(length),
            (None, Some(length), None) => Pace::Stride(length),
            (None, None, Some(signal)) => Pace::Follows(signal),
            _ => {
                return Err(
                    "seconds, stride and follows: only one of them".into()
                );
            },
        };
        let when = self.when.iter().map(|(name, span)| {
            let at = |reason: String| format!("when.{name}: {reason}");
            let signal = name.as_str().into_deserializer();
            let signal = Signal::deserialize(signal)
                .map_err(|err: serde::de::value::Error| at(err.to_string()))?;
            if !span.is_open() {
                return Err(at("must rise from low to high".into()));
            }
            Ok((signal, (*span).into()))
        });
        let when = when.collect::<Result<_, _>>()?;
        if self.start.is_some_and(|it| !(0. ..1.).contains(&it))
            || self.start.is_some() && self.stride.is_none()
        {
            return Err("start: must be a part of the cycle of a stride".into());
        }
        if let Pace::Seconds(length) | Pace::Stride(length) = pace
            && !(length > 0. && length.is_finite())
        {
            return Err("seconds or stride: must be positive".into());
        }
        if self.ease.iter().any(|it| !(0. ..=10.).contains(it)) {
            return Err("ease: must lie between 0 and 10 seconds".into());
        }
        if self.twin.is_some_and(|it| !(0. ..1.).contains(&it)) {
            return Err("twin: must be a part of a cycle".into());
        }
        for (field, shares) in
            [("weights", &self.weights), ("gaze", &self.gaze)]
        {
            for (name, share) in shares {
                if skeleton.place(name).is_none() {
                    return Err(format!("{field}.{name}: unknown part"));
                }
                if !(0. ..=1.).contains(share) {
                    return Err(format!("{field}.{name}: must be a share"));
                }
            }
        }
        for (name, track) in &self.tracks {
            if skeleton.place(name).is_none() {
                return Err(format!("tracks.{name}: unknown part"));
            }
            track.check(name)?;
        }
        let limbs: Vec<_> = skeleton
            .parts
            .iter()
            .map(|part| self.limb(&part.name))
            .collect();
        for (name, share) in &self.weights {
            let limb = skeleton.place(name).and_then(|i| limbs.get(i));
            // The weight of a part that this motion leaves alone has gone nowhere.
            if limb.is_none_or(|limb| limb.weight < *share) {
                return Err(format!("weights.{name}: nothing turns this part"));
            }
        }
        Ok(Motion::builder()
            .layer(self.layer)
            .blend(self.blend)
            .side(Side::Right)
            .when(when)
            .start(self.start)
            .ease(self.ease)
            .pace(pace)
            .limbs(limbs)
            .build())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::tests::Harness;

    /// The seconds of a frame, and what the traveller does in it.
    type Frame<'a> = (f32, &'a dyn Fn(&mut Signals));

    /// The file of one motion, ready to be broken in one place at a time.
    struct Sheet(Value);

    impl Sheet {
        /// Describe how somebody could sit on the ground.
        fn sitting() -> Self {
            Self(json!({
                "layer": 10,
                "when": { "sneaking": true, "speed": [0, 0.3] },
                "twin": 0,
                "tracks": {
                    "hips": { "position": [[0, [0, -13, 0]]] },
                    "thigh_r": { "rotation": [[0, [85, 10, 0]]] }
                }
            }))
        }

        /// Bend the right forearm evenly up to a right angle under these conditions.
        fn bending(when: &Value, pace: (&str, Value)) -> Self {
            let mut file = json!({
                "layer": 20,
                "when": when,
                "ease": [0, 0.1],
                "tracks": {
                    "forearm_r": {
                        "rotation": [[0, [0, 0, 0]], [1, [90, 0, 0]]]
                    }
                }
            });
            file[pace.0] = pace.1;
            Self(file)
        }

        /// Read it as the only motion of a pack.
        fn load(&self) -> Result<(Skeleton, Motions), String> {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join("sit.json");
            fs::write(&path, self.0.to_string()).unwrap();
            let mut book = MotionBook::default();
            book.0.insert("sit".into(), path);
            let skeleton = Harness::wardrobe().traveler.skeleton;
            let motions = Motions::load(&book, &skeleton)?;
            Ok((skeleton, motions))
        }

        /// Play it on its own, one frame of so many seconds for each set of signals, and
        /// tell how far both forearms are bent at the end, in degrees.
        fn bend<const N: usize>(&self, frames: [Frame<'_>; N]) -> [f32; 2] {
            let (skeleton, motions) = self.load().unwrap();
            let mut playback = Playback::default();
            for (seconds, tell) in frames {
                let mut signals = Signals::default();
                tell(&mut signals);
                playback.advance(&motions, &signals, 0., seconds);
            }
            let pose = playback.pose(&motions, &skeleton, Quat::IDENTITY);
            Side::ALL.map(|side| {
                let arm = skeleton.place(&side.part("forearm")).unwrap();
                pose[arm].rotation.to_euler(EulerRot::YXZ).1.to_degrees()
            })
        }
    }

    /// A new action takes a file and nothing else, and its left side mirrors the right one.
    #[test]
    fn a_file_adds_an_action() {
        let (skeleton, motions) = Sheet::sitting().load().unwrap();
        let [hips, right, left] = ["hips", "thigh_r", "thigh_l"]
            .map(|it| skeleton.place(it).unwrap());
        for sits in [false, true] {
            let mut signals = Signals::default();
            signals.set(Signal::Speed, 0_f32);
            signals.set(Signal::Sneaking, u8::from(sits));
            let mut playback = Playback::default();
            playback.advance(&motions, &signals, 0., 0.1);
            let pose = playback.pose(&motions, &skeleton, Quat::IDENTITY);
            let ways = [right, left].map(|it| pose[it].rotation * Vec3::NEG_Y);
            if !sits {
                assert_eq!(ways, [Vec3::NEG_Y; 2]);
                continue;
            }
            assert!((pose[hips].translation.y - 0.225).abs() < 1e-5);
            assert!(ways[0].z < -0.9, "{ways:?}");
            let mirrored = ways[0] * Vec3::new(-1., 1., 1.);
            assert!(ways[1].abs_diff_eq(mirrored, 1e-5), "{ways:?}");
        }
    }

    /// A motion about a hand plays on the side of that hand only, whether the hand starts it
    /// or moves it on. Empty hands can have motions as well.
    #[test]
    fn hands_have_motions_of_their_own() {
        let still = ("seconds", json!(1));
        let guard = Sheet::bending(&json!({ "guard": true }), still.clone());
        let empty = Sheet::bending(&json!({ "hold": false }), still);
        let follows = ("follows", json!("bite"));
        let bite = Sheet::bending(&json!({}), follows);
        for (i, side) in Side::ALL.into_iter().enumerate() {
            let on = |signal, value| {
                move |it: &mut Signals| it.set_hand(side, signal, value)
            };
            let bent = guard.bend([(0.5, &on(Signal::Guard, 1.))]);
            assert!((bent[i] - 45.).abs() < 0.01 && bent[1 - i] == 0.);
            let bent = empty.bend([(0.5, &on(Signal::Hold, 1.))]);
            assert!(bent[i] == 0. && (bent[1 - i] - 45.).abs() < 0.01);
            let bent = bite.bend([(0.5, &on(Signal::Bite, 0.5))]);
            assert!((bent[i] - 45.).abs() < 0.01 && bent[1 - i] == 0.);
        }
    }

    /// Two files can share a joint: one turns it, and the other one only shifts it.
    #[test]
    fn shifts_leave_the_turns_below_alone() {
        let still = ("seconds", json!(1));
        let bend = Sheet::bending(&json!({}), still.clone());
        let mut shift = Sheet::bending(&json!({}), still);
        shift.0["layer"] = json!(30);
        shift.0["tracks"] =
            json!({ "forearm_r": { "position": [[0, [1, 0, 0]]] } });
        let (skeleton, mut motions) = bend.load().unwrap();
        motions.0.append(&mut shift.load().unwrap().1.0);
        let mut playback = Playback::default();
        playback.advance(&motions, &Signals::default(), 0., 0.5);
        let pose = playback.pose(&motions, &skeleton, Quat::IDENTITY);
        let arm = pose[skeleton.place("forearm_r").unwrap()];
        let bent = arm.rotation.to_euler(EulerRot::YXZ).1.to_degrees();
        assert!((bent - 45.).abs() < 0.01, "{bent}");
        assert!((arm.translation.x - 0.045).abs() < 1e-5, "{arm:?}");
    }

    /// The left side comes later, and a motion that eases out stays where it was.
    #[test]
    fn twins_follow_later_and_ends_hold_still() {
        let mut file =
            Sheet::bending(&json!({ "wet": true }), ("seconds", json!(1)));
        file.0["twin"] = json!(0.25);
        let wet = |it: &mut Signals| it.set(Signal::Wet, 1_u8);
        let dry = |it: &mut Signals| it.set(Signal::Wet, 0_u8);
        let [right, left] = file.bend([(0.6, &wet)]);
        assert!((right - 54.).abs() < 0.01, "{right}");
        assert!((left - 31.5).abs() < 0.01, "{left}");
        // Half of the weight is left after half of the time, at the same moment.
        let [right, _] = file.bend([(0.6, &wet), (0.05, &dry)]);
        assert!((right - 27.).abs() < 0.01, "{right}");
    }

    /// A broken file names itself and the field to repair.
    #[test]
    fn errors_name_the_file_and_the_field() {
        Sheet::sitting().load().unwrap();
        for (at, value, expected) in [
            ("/colour", json!(1), "colour"),
            ("/when/sits", json!(true), "when.sits: unknown variant"),
            ("/start", json!(0), "start"),
            ("/when/speed", json!("fast"), "when.speed"),
            ("/when/speed", json!([4, 1]), "when.speed: must rise"),
            ("/when/speed", json!([0, 1e99]), "when.speed: must rise"),
            ("/tracks/tail", json!({}), "tracks.tail: unknown part"),
            ("/gaze", json!({ "horn": 1 }), "gaze.horn: unknown part"),
            ("/gaze", json!({ "head": 2 }), "gaze.head: must be a share"),
            ("/weights", json!({ "chest": 1 }), "weights.chest: nothing"),
            ("/twin", json!(1), "twin"),
            ("/ease", json!([-1, 0]), "ease"),
            ("/seconds", json!(0), "must be positive"),
            (
                "/tracks/hips/position",
                json!([[0.5, [0, 0, 0]], [0.2, [0, 0, 0]]]),
                "tracks.hips: moments must rise",
            ),
            (
                "/tracks/hips/position",
                json!([[0, [0, 1e99, 0]]]),
                "tracks.hips: a number is too large",
            ),
        ] {
            let mut file = Sheet::sitting();
            let (parent, field) = at.rsplit_once('/').unwrap();
            file.0.pointer_mut(parent).unwrap()[field] = value;
            let reason = file.load().err().unwrap_or_default();
            assert!(reason.contains("sit.json: "), "{at}: {reason}");
            assert!(reason.contains(expected), "{at}: {reason}");
        }
        let mut file = Sheet::sitting();
        file.0["seconds"] = json!(1);
        file.0["stride"] = json!(1);
        let reason = file.load().err().unwrap();
        assert!(reason.contains("only one of them"), "{reason}");
    }
}
