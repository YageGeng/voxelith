//! What a herd is up to, and what makes it change its mind.
use std::time::Duration;

use bevy::{math::DVec3, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{AnimalDef, Call, Habit, Predator, Prowl, Ray, Territory};
use voxelith_protocol::AnimalAct;

use super::Thought;
use crate::wildlife::{Animal, Hunter, Pack};

/// Somebody whom a herd runs away from, and where that was last.
#[derive(Clone, Copy, Debug)]
pub(in crate::wildlife) struct Threat {
    pub(in crate::wildlife) who: Entity,
    pub(in crate::wildlife) at: DVec3,
}

impl From<&Hunter> for Threat {
    /// Remember where a player is now.
    fn from(hunter: &Hunter) -> Self {
        Self {
            who: hunter.who,
            at: hunter.at,
        }
    }
}

impl Threat {
    /// Follow somebody. Whoever has died or left frightens nobody any more.
    /// Nor does whoever takes a rope into the hand frighten those caught before.
    fn refresh(&mut self, hunters: &[Hunter], wild: bool) -> bool {
        let mut hunters = hunters.iter();
        let found = hunters.find(|it| it.who == self.who && it.scares(wild));
        if let Some(hunter) = found {
            self.at = hunter.at;
        }
        found.is_some()
    }
}

/// What a whole herd is up to. One member notices something for all of them.
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::wildlife) enum Mood {
    #[default]
    Calm,
    /// Everybody looks up until this moment, and then runs.
    Alert {
        threat: Threat,
        until: Duration,
    },
    /// Goes on until nobody has been too near for a while.
    Flee {
        threat: Threat,
        until: Duration,
    },
    /// A hunter that lives alone stands up and growls. Whoever is still there at this moment
    /// has it coming.
    Warn {
        threat: Threat,
        until: Duration,
        /// Where the one stands that does, whoever else is on that land.
        post: DVec3,
    },
    Hunt(Hunt),
}

impl Mood {
    /// A herd stands and looks for so long before it runs.
    const STARING: Duration = Duration::from_secs(2);
    /// A herd goes on running for so long after it has got away.
    const CALMING: Duration = Duration::from_secs(2);

    /// Look at somebody first.
    fn alert(threat: Threat, now: Duration) -> Self {
        let until = now + Self::STARING;
        Self::Alert { threat, until }
    }

    /// Run at once.
    pub(in crate::wildlife) fn flee(threat: Threat, now: Duration) -> Self {
        let until = now + Self::CALMING;
        Self::Flee { threat, until }
    }
}

/// A pack of wolves on one player, or a bear.
#[derive(Clone, Copy, Debug, TypedBuilder)]
pub(in crate::wildlife) struct Hunt {
    pub(in crate::wildlife) quarry: Entity,
    /// They only circle until this moment.
    pub(super) strikes: Duration,
    /// They give up some time after this one, which is the last bite.
    pub(super) bitten: Duration,
    /// Where it left its place, if it only defends that.
    #[builder(default)]
    post: Option<DVec3>,
}

impl Hunt {
    /// Bite from some moment on, and go back to this place if there is one.
    fn strike_at(
        quarry: Entity,
        strikes: Duration,
        post: Option<DVec3>,
    ) -> Self {
        Self::builder()
            .quarry(quarry)
            .strikes(strikes)
            .bitten(strikes)
            .post(post)
            .build()
    }

    /// Go for somebody at once. A pack that is already at it only stops circling, so nobody
    /// makes it bite faster by hitting back, and only another one makes it stay longer.
    ///
    /// Whoever has a place to defend does not leave it for that either.
    pub(in crate::wildlife) fn revenge(
        mood: Mood,
        quarry: Entity,
        now: Duration,
        post: Option<DVec3>,
    ) -> Self {
        match mood {
            Mood::Hunt(hunt) => Self::builder()
                .quarry(quarry)
                .strikes(hunt.strikes.min(now))
                .bitten(if hunt.quarry == quarry {
                    hunt.bitten.min(now)
                } else {
                    now
                })
                .post(hunt.post.or(post))
                .build(),
            _ => Self::strike_at(quarry, now, post),
        }
    }
}

impl Pack {
    /// Let the herd run from somebody, unless it is after somebody itself.
    pub(in crate::wildlife) fn scare(&mut self, threat: Threat, now: Duration) {
        if !matches!(self.mood, Mood::Hunt(_)) {
            self.mood = Mood::flee(threat, now);
        }
    }

    /// Tell whether nobody in the pack is hurt badly, and it has rested since the last hunt.
    fn is_eager(&self, hour: f64) -> bool {
        !self.weak && hour >= self.truce_until
    }
}

impl Animal {
    /// Tell whether somebody at this place is too near for it. Whoever trusts people lets
    /// them come closer, and does not run as far.
    pub(super) fn minds(&self, def: &AnimalDef, at: DVec3) -> bool {
        let wary = f64::from(1. - self.own.trust());
        let safe = f64::from(def.sight) * Self::SAFE * wary;
        at.distance(self.own.pos) < safe
    }

    /// A herd that has noticed somebody feels safe beyond this many times its sight.
    const SAFE: f64 = 1.5;
    /// Whoever turns up nearer than this part of the sight scares a herd at once.
    const SCARE: f64 = 0.3;
}

impl Thought<'_, '_, '_> {
    /// Behind an animal means this much away from where it looks, as a cosine.
    const BEHIND: f64 = -0.5;
    /// What is left of the sight by a wall, from behind and in the dark.
    const HALF: f64 = AnimalDef::UNSEEN;
    const DARK: f64 = 0.7;
    /// How near hunters let anybody come in the first night.
    const TRUCE: f64 = 20.;

    /// Let a herd that is up to something decide once for all of its members whether that
    /// goes on. No straggler decides that for the others.
    pub(super) fn review<'a>(
        &mut self,
        pack: &mut Pack,
        def: &AnimalDef,
        members: impl Iterator<Item = &'a Animal>,
    ) {
        let now = self.now;
        let wild = pack.herd.is_wild();
        let mut members = members.filter(|it| it.own.is_alive());
        match &mut pack.mood {
            Mood::Calm => {
                if let Some(predator) = def.predator
                    && let Habit::Prowl(prowl) = predator.habit
                    && self.prowls(pack)
                    && let Some((quarry, from)) = self.quarry(&prowl, members)
                {
                    tracing::debug!("{} go for {quarry}", def.code);
                    // It starts with a growl and a circle.
                    let stalks = Duration::from_secs_f32(prowl.stalks);
                    let hunt = Hunt::strike_at(quarry, now + stalks, None);
                    pack.mood = Mood::Hunt(hunt);
                    self.voices.call(def, Call::Growl, from);
                }
            },
            Mood::Alert { threat, until } => {
                let there = threat.refresh(self.hunters, wild);
                if now >= *until {
                    let threat = *threat;
                    let near =
                        there && members.any(|it| it.minds(def, threat.at));
                    pack.mood = if near {
                        Mood::flee(threat, now)
                    } else {
                        Mood::Calm
                    };
                }
            },
            Mood::Flee { threat, until } => {
                let there = threat.refresh(self.hunters, wild);
                let at = threat.at;
                if there && members.any(|it| it.minds(def, at)) {
                    *until = now + Mood::CALMING;
                } else if now >= *until {
                    pack.mood = Mood::Calm;
                }
            },
            Mood::Warn {
                threat,
                until,
                post,
            } => {
                let there = threat.refresh(self.hunters, wild);
                let away = threat.at.distance(*post);
                let land = def.territory();
                let land =
                    land.filter(|it| there && away <= it.reach(pack.cubs));
                let Some(land) = land else {
                    pack.mood = Mood::Calm;
                    return;
                };
                if now >= *until || away < land.charges {
                    let (quarry, post) = (threat.who, *post);
                    let hunt = Hunt::strike_at(quarry, now, Some(post));
                    pack.mood = Mood::Hunt(hunt);
                    self.voices.call(def, Call::Growl, post);
                }
            },
            Mood::Hunt(hunt) => {
                let goes_on = def.predator.is_some_and(|predator| {
                    self.is_worth_it(hunt, &predator, members)
                });
                if !goes_on {
                    tracing::debug!("{} gave up on {}", def.code, hunt.quarry);
                    let rests = def.predator.map_or(0., |it| it.rests);
                    pack.truce_until = self.hour + rests;
                    pack.mood = Mood::Calm;
                }
            },
        }
    }

    /// Tell whether this pack looks for prey right now, which keeps it from being shy.
    fn prowls(&self, pack: &Pack) -> bool {
        self.night && !self.truce && pack.is_eager(self.hour)
    }

    /// Tell whether a hunt still has any prospects.
    fn is_worth_it<'a>(
        &self,
        hunt: &Hunt,
        predator: &Predator,
        members: impl Iterator<Item = &'a Animal>,
    ) -> bool {
        let mut hunters = self.hunters.iter();
        let quarry = hunters.find(|it| it.who == hunt.quarry && it.minded);
        let Some(quarry) = quarry else {
            return false;
        };
        // Whoever only defends a place goes back to it. A pack goes on as long as anybody
        // in it is near enough.
        let away = match hunt.post {
            Some(post) => quarry.at.distance(post),
            None => members
                .map(|it| quarry.at.distance(it.own.pos))
                .fold(f64::INFINITY, f64::min),
        };
        let patience = Duration::from_secs_f32(predator.patience);
        away <= predator.follows() && self.now < hunt.bitten + patience
    }

    /// Find the nearest player to anybody in a pack who is alone, and where that wolf is.
    fn quarry<'a>(
        &self,
        prowl: &Prowl,
        members: impl Iterator<Item = &'a Animal>,
    ) -> Option<(Entity, DVec3)> {
        let hunters = self.hunters.iter().filter(|it| it.minded);
        let mut near: Vec<_> = hunters
            .map(|it| (prowl.searches, DVec3::ZERO, it))
            .collect();
        if near.is_empty() {
            return None;
        }
        for Animal { own, .. } in members {
            for (least, from, hunter) in &mut near {
                let away = hunter.at.distance(own.pos);
                if away < *least {
                    (*least, *from) = (away, own.pos);
                }
            }
        }
        near.retain(|(away, ..)| *away < prowl.searches);
        near.sort_unstable_by(|(a, ..), (b, ..)| a.total_cmp(b));
        let found = near.into_iter().find(|(.., hunter)| {
            !self.hunters.iter().any(|other| {
                other.who != hunter.who
                    && other.minded
                    && other.at.distance(hunter.at) < prowl.company
            })
        });
        found.map(|(_, from, hunter)| (hunter.who, from))
    }

    /// Change the mood of a calm herd by what this member notices.
    pub(super) fn feel(
        &mut self,
        animal: &Animal,
        pack: &mut Pack,
        def: &AnimalDef,
    ) {
        if !matches!(pack.mood, Mood::Calm) {
            return;
        }
        let (now, at) = (self.now, animal.own.pos);
        // Not even a hunter starts anything when it is hurt, or in the first night.
        let habit = def.predator.map(|it| it.habit);
        let habit = habit.filter(|_| !pack.weak && !self.truce);
        match habit {
            // The pack looks for prey as a whole.
            Some(Habit::Prowl(_)) if self.prowls(pack) => {},
            Some(Habit::Territory(land)) => {
                if pack.is_eager(self.hour)
                    && let Some(threat) =
                        self.intruder(animal, pack, &land, def)
                {
                    tracing::debug!("a {} minds {}", def.code, threat.who);
                    pack.mood = if threat.at.distance(at) < land.charges {
                        // Without any circles.
                        let hunt = Hunt::strike_at(threat.who, now, Some(at));
                        Mood::Hunt(hunt)
                    } else {
                        Mood::Warn {
                            threat,
                            until: now + Duration::from_secs_f32(land.waits),
                            post: at,
                        }
                    };
                    self.voices.call(def, Call::Growl, at);
                }
            },
            _ => {
                if now >= animal.eased
                    && let Some(threat) = self.notice(animal, def)
                {
                    let wary = f64::from(1. - animal.own.trust());
                    let scare = f64::from(def.sight) * Animal::SCARE * wary;
                    pack.mood = if threat.at.distance(at) < scare {
                        Mood::flee(threat, now)
                    } else {
                        Mood::alert(threat, now)
                    };
                    self.voices.call(def, Call::Alarm, at);
                }
            },
        }
    }

    /// Find somebody on the land of an animal that shares it with nobody. One that sleeps
    /// only wakes when somebody almost steps on it.
    fn intruder(
        &self,
        animal: &Animal,
        pack: &Pack,
        land: &Territory,
        def: &AnimalDef,
    ) -> Option<Threat> {
        let asleep = pack.dormant || animal.act == AnimalAct::Rest;
        let reach = if asleep {
            Territory::WAKES
        } else {
            land.reach(pack.cubs)
        };
        self.hunters
            .iter()
            .filter(|it| it.minded)
            .map(|it| (it.at.distance(animal.own.pos), it))
            .filter(|&(away, _)| away < reach)
            .filter(|(_, it)| asleep || self.notices(animal, def, it))
            .min_by(|(a, _), (b, _)| a.total_cmp(b))
            .map(|(_, hunter)| Threat::from(hunter))
    }

    /// Notice the first player who stands out enough at that distance.
    fn notice(&self, animal: &Animal, def: &AnimalDef) -> Option<Threat> {
        let mut hunters = self.hunters.iter();
        let found = hunters.find(|it| self.notices(animal, def, it));
        found.map(Threat::from)
    }

    /// Tell whether this player stands out enough at that distance.
    fn notices(
        &self,
        animal: &Animal,
        def: &AnimalDef,
        hunter: &Hunter,
    ) -> bool {
        if !hunter.scares(animal.pack.wild) {
            return false;
        }
        let dark = self.night && !def.night_vision;
        let light = if dark { Self::DARK } else { 1. };
        let light = light * f64::from(1. - animal.own.trust());
        let way = hunter.at - animal.own.pos;
        let away = way.length();
        if self.truce && def.predator.is_some() && away < Self::TRUCE {
            return true;
        }
        let mut range = f64::from(def.sight * hunter.bearing) * light;
        if away > range {
            return false;
        }
        let ahead = way.xz().normalize_or_zero();
        if animal.sight().dot(ahead) < Self::BEHIND {
            range *= Self::HALF;
        }
        // Only a wall can still hide somebody at this distance.
        away <= range * Self::HALF
            || away <= range && self.sees(animal, def, hunter.at)
    }

    /// Tell whether nothing solid is between the eyes of an animal and a body.
    pub(super) fn sees(
        &self,
        animal: &Animal,
        def: &AnimalDef,
        feet: DVec3,
    ) -> bool {
        let [_, height] = def.body(animal.grown);
        let origin = animal.own.pos + DVec3::Y * height * 0.9;
        let way = feet + DVec3::Y - origin;
        let line = Ray {
            origin,
            dir: way,
            max_dist: way.length(),
        };
        self.world.wall(&line).is_none()
    }
}

#[cfg(test)]
mod tests {
    use voxelith_core::{AnimalId, BlockPos, Herd};

    use super::*;

    /// Whoever joins a herd in fear, or comes off its rope, does not call a hunt off.
    #[test]
    fn scares_do_not_end_a_hunt() {
        let herd = Herd::builder()
            .species(AnimalId(0))
            .home(BlockPos(IVec3::ZERO))
            .room(1)
            .stock(1.)
            .hour(0.)
            .build();
        let mut pack = Pack::from(herd);
        let (who, now) = (Entity::PLACEHOLDER, Duration::from_secs(9));
        let threat = Threat {
            who,
            at: DVec3::ZERO,
        };
        pack.scare(threat, now);
        assert!(matches!(pack.mood, Mood::Flee { until, .. } if until > now));
        pack.mood = Mood::Hunt(Hunt::strike_at(who, now, None));
        pack.scare(threat, now);
        assert!(matches!(pack.mood, Mood::Hunt(_)));
    }
}
