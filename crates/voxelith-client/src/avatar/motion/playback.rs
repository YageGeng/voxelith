//! Play all motions of a traveller at once and add them up to one pose.
use std::f32::consts::TAU;

use bevy::prelude::*;
use typed_builder::TypedBuilder;

use super::{Blend, Motion, Motions, Pace, Signals};
use crate::skeleton::{Part, Skeleton, Track};

/// How far one motion has come in, and where it is.
#[derive(Clone, Copy, Debug, Default)]
struct Play {
    /// Grows and shrinks evenly between zero and one.
    share: f32,
    phase: f32,
}

impl Play {
    /// Start and stop softly.
    fn eased(self) -> f32 {
        self.share * self.share * (3. - 2. * self.share)
    }
}

/// A part on its way through the layers.
#[derive(Clone, Copy)]
struct Bend {
    turn: Quat,
    shift: Vec3,
    gaze: f32,
}

/// Everything that one layer does to a part, with the weights of those that do it.
#[derive(TypedBuilder)]
#[builder(field_defaults(default))]
struct Sum {
    turning: f32,
    turn: Quat,
    gaze: f32,
    shifting: f32,
    shift: Vec3,
}

/// Where the joints were turned in the last frame that somebody has seen, part by part.
#[derive(Default)]
struct Memory {
    /// After each motion within its layer.
    motions: Vec<Vec<Option<Quat>>>,
    /// After each layer, which goes by the first motion that it has, playing or not.
    layers: Vec<Vec<Option<Quat>>>,
}

impl Memory {
    /// Exchange what is remembered about a motion and a part.
    fn swap(
        rows: &mut Vec<Vec<Option<Quat>>>,
        (motion, part): (usize, usize),
        turn: Option<Quat>,
    ) -> Option<Quat> {
        if rows.len() <= motion {
            rows.resize_with(motion + 1, Vec::new);
        }
        let row = rows.get_mut(motion)?;
        if row.len() <= part {
            row.resize(part + 1, None);
        }
        std::mem::replace(row.get_mut(part)?, turn)
    }
}

/// A motion that shows, with its place among all motions.
type Playing<'a> = (usize, (&'a Motion, &'a Play));

/// What must survive between two frames.
#[derive(Default)]
pub(in crate::avatar) struct Playback {
    plays: Vec<Play>,
    /// The part of the present double step, which all motions with a stride share.
    step: f32,
    /// Empty after a frame that nobody has seen.
    memory: Memory,
}

impl Playback {
    /// Go on by some time and some blocks, which are negative on the way back.
    pub(in crate::avatar) fn advance(
        &mut self,
        motions: &Motions,
        signals: &Signals,
        blocks: f32,
        seconds: f32,
    ) {
        // A traveller appears in the pose of the moment and does not have to ease into it.
        let fresh = self.plays.is_empty();
        self.plays.resize_with(motions.0.len(), Play::default);
        let mut strides = [0.; 2];
        for (play, motion) in self.plays.iter_mut().zip(&motions.0) {
            let plays = motion.plays(signals);
            let [rise, fall] = motion.ease;
            let (goal, ease) = if plays { (1., rise) } else { (0., fall) };
            // Whatever takes no time is there at once.
            let step = if fresh || ease == 0. {
                1.
            } else {
                seconds / ease
            };
            // A motion that comes up from nothing starts from its beginning.
            if play.share == 0. {
                play.phase = motion.start.unwrap_or_default();
            }
            play.share += (goal - play.share).clamp(-step, step);
            match motion.pace {
                Pace::Still => {},
                Pace::Seconds(length) if plays => {
                    play.phase = (play.phase + seconds / length).fract();
                },
                Pace::Seconds(_) => {},
                // This one goes by steps of its own.
                Pace::Stride(length) if motion.start.is_some() => {
                    if plays {
                        play.phase =
                            (play.phase + blocks / length).rem_euclid(1.);
                    }
                },
                Pace::Stride(length) => {
                    strides[0] += play.eased() * length;
                    strides[1] += play.eased();
                },
                Pace::Follows(signal) => {
                    let value = signals.get(motion.side, signal);
                    if plays && value.is_finite() {
                        play.phase = value.clamp(0., 1.);
                    }
                },
            }
        }
        // Feet keep their place in the step from a walk to a run. Whatever eases out holds its
        // last pose.
        let [total, weight] = strides;
        if weight > 0. {
            self.step = (self.step + blocks * weight / total).rem_euclid(1.);
        }
        for (play, motion) in self.plays.iter_mut().zip(&motions.0) {
            let joins = motion.start.is_none();
            if matches!(motion.pace, Pace::Stride(_))
                && joins
                && motion.plays(signals)
            {
                play.phase = self.step;
            }
        }
    }

    /// Forget the last frame, because nobody has seen the joints in this one.
    pub(in crate::avatar) fn hide(&mut self) {
        self.memory = Memory::default();
    }

    /// Place every joint relative to its parent, for eyes that look this way from the body.
    pub(in crate::avatar) fn pose(
        &mut self,
        motions: &Motions,
        skeleton: &Skeleton,
        look: Quat,
    ) -> Vec<Transform> {
        let mut bends: Vec<Bend> = skeleton
            .parts
            .iter()
            .map(|part| Bend {
                turn: part.rest,
                shift: Vec3::ZERO,
                gaze: 0.,
            })
            .collect();
        let playing: Vec<_> = motions
            .0
            .iter()
            .zip(&self.plays)
            .enumerate()
            .filter(|(_, (_, play))| play.share > 0.)
            .collect();
        let layers: Vec<_> = playing
            .chunk_by(|(_, (a, _)), (_, (b, _))| a.rank() == b.rank())
            .filter_map(|layer| {
                let rank = layer.first()?.1.0.rank();
                let first = motions.0.partition_point(|it| it.rank() < rank);
                Some((first, layer))
            })
            .collect();
        // Whatever is over leaves nothing behind for the next time.
        let Memory {
            motions: of_motions,
            layers: of_layers,
        } = &mut self.memory;
        for (i, row) in of_motions.iter_mut().enumerate() {
            if !playing.iter().any(|(it, _)| *it == i) {
                row.clear();
            }
        }
        for (i, row) in of_layers.iter_mut().enumerate() {
            if !layers.iter().any(|(it, _)| *it == i) {
                row.clear();
            }
        }
        for layer in layers {
            for (i, part) in skeleton.parts.iter().enumerate() {
                if let Some(bend) = bends.get_mut(i) {
                    bend.cover(layer, (i, part), &mut self.memory);
                }
            }
        }
        // Turn from the root outwards, since eyes and aims do not follow the joints below.
        let mut whole: Vec<Quat> = Vec::with_capacity(bends.len());
        let parts = skeleton.parts.iter().zip(bends);
        parts
            .map(|(part, bend)| {
                let above = part.parent.and_then(|i| whole.get(i).copied());
                let above = above.unwrap_or(Quat::IDENTITY);
                let turn = above.slerp(look, bend.gaze) * bend.turn;
                whole.push(turn);
                let own = if bend.gaze > 0. {
                    above.inverse() * turn
                } else {
                    // Joints at rest stay exactly where they are.
                    bend.turn
                };
                skeleton.joint(part, bend.shift, own)
            })
            .collect()
    }
}

impl Bend {
    /// Lay the motions of one layer over what the layers below do to a part.
    fn cover(
        &mut self,
        (rank, layer): (usize, &[Playing<'_>]),
        (index, part): (usize, &Part),
        memory: &mut Memory,
    ) {
        let mut sum = Sum::builder().build();
        for &(place, (motion, play)) in layer {
            let Some(limb) = motion.limbs.get(index) else {
                continue;
            };
            let weight = limb.weight * play.eased();
            if weight <= 0. {
                continue;
            }
            // The end of a stroke is not the start of the next one.
            let moment = if limb.delay > 0. {
                (play.phase - limb.delay).rem_euclid(1.)
            } else {
                play.phase
            };
            let shift = Track::at(&limb.track.position, moment);
            let angles = Track::at(&limb.track.rotation, moment);
            if motion.blend == Blend::Add {
                let turn = Skeleton::turn(angles);
                self.turn *= Quat::IDENTITY.slerp(turn, weight);
                self.shift += shift * weight;
                continue;
            }
            // A motion that only shifts a part leaves its turns alone, and the other way round.
            if !limb.track.position.is_empty() {
                sum.shifting += weight;
                sum.shift += shift * weight;
            }
            if limb.track.rotation.is_empty() && limb.gaze <= 0. {
                continue;
            }
            sum.turning += weight;
            sum.gaze += limb.gaze * weight;
            let (from, to) = (sum.turn, part.turned(angles));
            let share = weight / sum.turning;
            let last = &mut memory.motions;
            sum.turn = Self::between((from, to), share, last, (place, index));
        }
        if sum.shifting > 0. {
            let share = sum.shifting.min(1.);
            self.shift = self.shift.lerp(sum.shift / sum.shifting, share);
        }
        if sum.turning > 0. {
            let share = sum.turning.min(1.);
            let ends = (self.turn, sum.turn);
            let last = &mut memory.layers;
            self.turn = Self::between(ends, share, last, (rank, index));
            self.gaze = self.gaze.lerp(sum.gaze / sum.turning, share);
        } else {
            Memory::swap(&mut memory.layers, (rank, index), None);
        }
    }

    /// Go a share of the way from one turn to another one, on the side of the last frame.
    ///
    /// An arm that goes around in circles passes the point where the other way becomes the
    /// shorter one. Changing sides there would throw it across the body at once.
    fn between(
        (from, to): (Quat, Quat),
        share: f32,
        memory: &mut Vec<Vec<Option<Quat>>>,
        place: (usize, usize),
    ) -> Quat {
        // Both signs are the same turn, but only one of them is the short way.
        let to = if from.dot(to) < 0. { -to } else { to };
        let short = from.slerp(to, share);
        let way = (to * from.inverse()).to_scaled_axis();
        let angle = way.length();
        let last = Memory::swap(memory, place, None);
        let turn = match last {
            Some(last) if share < 1. && angle > 0. => {
                // The long way round to the same end.
                let back = (angle - TAU) * share;
                let long = Quat::from_axis_angle(way / angle, back) * from;
                if last.angle_between(long) < last.angle_between(short) {
                    long
                } else {
                    short
                }
            },
            _ => short,
        };
        Memory::swap(memory, place, Some(turn));
        turn
    }
}
