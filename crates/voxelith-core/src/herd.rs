//! Animals as they are saved, and the herds that they live in.
//!
//! A herd costs nothing while nobody is near. Its numbers follow from the hours that have
//! passed, however many those are.
use std::time::Duration;

use fastrand::Rng;
use glam::DVec3;
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    AnimalDef, AnimalId, BlockPos, Chunk, Content, HOURS_PER_DAY,
    content::Quotable,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sex {
    Female,
    Male,
}

/// What an animal passes on to its young, each from zero to one.
#[derive(
    Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TypedBuilder,
)]
pub struct Traits {
    /// Eggs, milk and wool.
    pub output: f32,
    /// How soon it grows up.
    pub growth: f32,
    /// How calm it stays, and how soon it gets used to people.
    pub temper: f32,
    /// How much frost it stands without a roof.
    pub hardiness: f32,
    /// How seldom it falls ill.
    pub resistance: f32,
}

impl Traits {
    /// The least that anybody in the wild has of anything.
    pub(crate) const POOR: f32 = 0.3;

    /// What is left of the mean of two parents that are close relatives.
    const INBRED: f32 = 0.9;
    /// The stars of the best rating.
    pub const STARS: u8 = 5;

    /// Rate one of them for players, from one star to five. Nobody sees the number itself.
    pub fn stars(value: f32) -> u8 {
        #[expect(clippy::cast_sign_loss, reason = "clamped to positive")]
        let stars = (value * f32::from(Self::STARS)).ceil().max(1.) as u8;
        stars.min(Self::STARS)
    }

    /// Turn a trait into a factor that is one for the average, one and a half without any of
    /// it, and a half at its best.
    pub(crate) fn relief(value: f32) -> f32 {
        1.5 - value
    }

    /// Mix those of both parents, with a little chance in it. The young of close relatives
    /// lose a part of whatever comes out of that.
    pub(crate) fn mixed(
        mother: &Self,
        father: &Self,
        inbred: bool,
        rng: &mut Rng,
    ) -> Self {
        const CHANCE: f32 = 0.1;
        let share = if inbred { Self::INBRED } else { 1. };
        let mut mix = |a: f32, b: f32| {
            let luck = CHANCE * (2. * rng.f32() - 1.);
            (f32::midpoint(a, b) + luck).clamp(0., 1.) * share
        };
        Self::builder()
            .output(mix(mother.output, father.output))
            .growth(mix(mother.growth, father.growth))
            .temper(mix(mother.temper, father.temper))
            .hardiness(mix(mother.hardiness, father.hardiness))
            .resistance(mix(mother.resistance, father.resistance))
            .build()
    }

    /// Wild animals are average, more or less.
    fn wild(rng: &mut Rng) -> Self {
        let mut draw = || Self::POOR + 0.4 * rng.f32();
        Self::builder()
            .output(draw())
            .growth(draw())
            .temper(draw())
            .hardiness(draw())
            .resistance(draw())
            .build()
    }

    /// Tell whether every value is a share.
    fn is_valid(&self) -> bool {
        [
            self.output,
            self.growth,
            self.temper,
            self.hardiness,
            self.resistance,
        ]
        .iter()
        .all(|it| (0. ..=1.).contains(it))
    }
}

/// Who an animal is, and whose young. That is all that tells close relatives apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kin {
    /// Drawn at the birth, and never seen by anybody.
    pub own: u64,
    /// The mother and the father. Nobody knows those of a wild animal.
    pub parents: Option<[u64; 2]>,
}

impl Kin {
    /// Draw an animal from the wild, whose parents nobody has seen.
    fn stranger(rng: &mut Rng) -> Self {
        Self {
            own: rng.u64(..),
            parents: None,
        }
    }

    /// Tell whether one is the parent of the other, or both have the same two parents.
    /// Cousins and half brothers count as strangers.
    pub fn is_close(&self, other: &Self) -> bool {
        let child = |young: &Self, old: &Self| {
            young.parents.is_some_and(|it| it.contains(&old.own))
        };
        child(self, other)
            || child(other, self)
            || self.parents.is_some() && self.parents == other.parents
    }
}

/// What a father leaves behind.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Sire {
    pub kin: Kin,
    pub traits: Traits,
}

impl From<&Individual> for Sire {
    /// Remember a male for the time until the birth.
    fn from(own: &Individual) -> Self {
        Self {
            kin: own.kin,
            traits: own.traits,
        }
    }
}

/// Young on the way, or eggs under a hen.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Pregnancy {
    /// The hour of the birth.
    pub due: f64,
    pub father: Sire,
    pub litter: u8,
}

impl Pregnancy {
    /// Tell whether anybody can be born from this. The species limits the number further.
    fn is_valid(&self) -> bool {
        Herd::is_hour(self.due)
            && self.father.traits.is_valid()
            && self.litter > 0
    }
}

/// How an animal fares with people. In the wild all of it stays zero.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, TypedBuilder,
)]
pub struct Care {
    /// The portions of food and water inside of it, which last as long as its appetite at
    /// that time allows. Without any it lacks something.
    #[builder(default)]
    pub food: f32,
    #[builder(default)]
    pub water: f32,
    /// The portions that a female has eaten since she could have young again.
    #[builder(default)]
    pub reserve: f32,
    /// The hour at which there is milk or another egg.
    #[builder(default)]
    pub ready: f64,
    /// The good hours that its wool still needs to grow back. Others do not count.
    #[builder(default)]
    pub bald: f32,
    /// The hour of the last shearing. The wool only grows in those after it, however late
    /// anybody counts them.
    #[builder(default)]
    pub shorn: f64,
    /// She looks after her young until this hour.
    #[builder(default)]
    pub nursing: f64,
    /// The hour at which somebody has last made it tamer by hand.
    #[builder(default)]
    pub patted: f64,
    /// The hour at which it came to its herd or out of a trap. It was nobody's mate before.
    #[builder(default)]
    pub joined: f64,
    /// The days of good care that it still needs to get well. Zero means healthy.
    #[builder(default)]
    pub illness: f32,
    /// The hours in which it fell ill and got well again the last time.
    #[builder(default)]
    pub ailing: f64,
    #[builder(default)]
    pub healed: f64,
    /// What was wrong with its pen in the last hour that passed there.
    #[builder(default)]
    pub crowded: bool,
    #[builder(default)]
    pub foul: bool,
}

impl Care {
    /// Tell whether these are hours and portions at all.
    fn is_valid(&self) -> bool {
        let hours = [
            self.ready,
            self.shorn,
            self.nursing,
            self.patted,
            self.joined,
            self.ailing,
            self.healed,
        ];
        let portions =
            [self.food, self.water, self.reserve, self.illness, self.bald];
        hours.into_iter().all(Herd::is_hour)
            && portions.iter().all(|it| it.is_finite() && *it >= 0.)
    }
}

/// What keeps an animal from doing what it wants.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Plight {
    Free,
    /// Caught in the trap of this cell until this hour.
    Trapped {
        trap: BlockPos,
        until: f64,
    },
    /// Dead since this hour, and still worth a knife.
    Dead {
        since: f64,
    },
}

/// One animal with everything that makes it different from the others of its species.
#[derive(
    Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TypedBuilder,
)]
pub struct Individual {
    pub kin: Kin,
    pub sex: Sex,
    /// The hour of its birth, which can lie before the world began.
    pub born: f64,
    /// It has caught up with this hour. Nobody has been here longer with the others than
    /// since then, however long those were alone.
    pub hour: f64,
    /// How many generations of its ancestors were tame.
    pub generation: u16,
    pub traits: Traits,
    /// Its parents were close relatives, so that it falls ill more easily.
    pub inbred: bool,
    /// From half to all of what it weighs when it is well fed.
    pub weight: f32,
    pub health: f32,
    /// How used it is to people, from zero to one. It is apart from the generation.
    pub tameness: f32,
    #[builder(default)]
    pub pregnancy: Option<Pregnancy>,
    #[builder(default)]
    pub care: Care,
    /// Between its feet.
    pub pos: DVec3,
    pub yaw: f32,
    #[builder(default = Plight::Free)]
    pub plight: Plight,
    /// The place that it stays around for the bell on its neck, if it has one.
    #[builder(default)]
    pub bell: Option<DVec3>,
}

impl Quotable for Individual {
    /// Tell how far one with a bell goes.
    fn rule(field: &str) -> Option<f64> {
        (field == "range").then_some(Self::BELL_RANGE)
    }
}

impl Individual {
    /// One with a bell goes no farther than this from where somebody has left it.
    pub const BELL_RANGE: f64 = 16.;
    /// The weight of an animal that has gone hungry for long.
    pub const LEAN: f32 = 0.5;
    /// A carcass is gone after this many hours.
    pub const CARCASS_HOURS: f64 = 24.;
    /// The share of the full health that comes back in a day.
    const HEALING: f64 = 0.25;
    /// The days after which two thirds of a change of the weight have happened.
    const FATTENING_DAYS: f64 = 8.;
    /// How many of a wild herd are not grown up.
    const YOUNG_SHARE: f32 = 0.25;

    /// Draw a wild animal that lives here now, at the weight of the season.
    pub fn wild(
        def: &AnimalDef,
        pos: DVec3,
        now: f64,
        season: f32,
        rng: &mut Rng,
    ) -> Self {
        let traits = Traits::wild(rng);
        let mature = Self::maturing(def, &traits);
        let age = if rng.f32() < Self::YOUNG_SHARE {
            mature * rng.f64()
        } else {
            mature * (1. + 6. * rng.f64())
        };
        Self::builder()
            .kin(Kin::stranger(rng))
            .generation(0)
            .inbred(false)
            .tameness(0.)
            .sex(if rng.bool() { Sex::Female } else { Sex::Male })
            .born(now - age)
            .hour(now)
            .traits(traits)
            .weight((season + 0.16 * (rng.f32() - 0.5)).clamp(Self::LEAN, 1.))
            .health(def.health)
            .pos(pos)
            .yaw(rng.f32() * std::f32::consts::TAU)
            .build()
    }

    /// Tell how many hours one with these traits takes to grow up.
    fn maturing(def: &AnimalDef, traits: &Traits) -> f64 {
        f64::from(def.mature_days * Traits::relief(traits.growth))
            * HOURS_PER_DAY
    }

    /// Tell the hour at which it has grown up or will have.
    pub fn grown_at(&self, def: &AnimalDef) -> f64 {
        self.born + Self::maturing(def, &self.traits)
    }

    /// Tell from when until when it was ill the last time, which can go on without an end.
    pub fn illness(&self) -> (f64, f64) {
        let end = if self.is_ill() {
            f64::INFINITY
        } else {
            self.care.healed
        };
        (self.care.ailing, end)
    }

    /// Tell whether it is ill, which stops everything that people keep it for.
    pub fn is_ill(&self) -> bool {
        self.care.illness > 0. && self.is_alive()
    }

    /// Tell the hour from which on it lives through whatever its herd does.
    pub(crate) fn since(&self) -> f64 {
        self.hour.max(self.care.joined)
    }

    /// The weight of wild animals over the year: the mean, and how far it goes up and down.
    const YEAR_WEIGHT: f64 = 0.8;
    const YEAR_SWING: f64 = 0.2;
    /// The weight at the end of the winter. Whoever lives where hardly anything grows never
    /// weighs more.
    pub const HUNGRY_WEIGHT: f32 =
        (Self::YEAR_WEIGHT - Self::YEAR_SWING) as f32;

    /// Tell how fat wild animals are, by the part of the local year since January.
    ///
    /// They are heaviest at the end of September and leanest at the end of the winter.
    pub fn season_weight(year: f64) -> f32 {
        let phase = (year - 0.72) * std::f64::consts::TAU;
        (Self::YEAR_WEIGHT + Self::YEAR_SWING * phase.cos()) as f32
    }

    /// Catch up with this hour at once: wounds close, and the weight follows the season.
    pub fn pass(&mut self, def: &AnimalDef, now: f64, season: f32) {
        if matches!(self.plight, Plight::Dead { .. }) {
            return;
        }
        let days = (now - self.hour).max(0.) / HOURS_PER_DAY;
        self.hour = now;
        let healed = f64::from(def.health) * Self::HEALING * days;
        self.health =
            (f64::from(self.health) + healed).min(f64::from(def.health)) as f32;
        let kept = (-days / Self::FATTENING_DAYS).exp() as f32;
        self.weight =
            (season + (self.weight - season) * kept).clamp(Self::LEAN, 1.);
    }

    /// Get into a trap, and stay in there until this hour.
    pub fn get_caught(&mut self, trap: BlockPos, until: f64) {
        self.pos = trap.footing() + DVec3::Y * Self::TRAP_FLOOR;
        self.plight = Plight::Trapped { trap, until };
    }

    /// How thick the floor of every trap is.
    const TRAP_FLOOR: f64 = 1. / 16.;

    /// Tell which trap it sits in.
    pub fn trap(&self) -> Option<BlockPos> {
        match self.plight {
            Plight::Trapped { trap, .. } => Some(trap),
            _ => None,
        }
    }

    /// Get out of a trap, by itself in time or because somebody has opened it now. The time
    /// in there is over, so that only the time after it counts as time at large.
    pub fn get_out(&mut self, def: &AnimalDef, now: f64, season: f32) {
        if let Plight::Trapped { until, .. } = self.plight {
            let out = until.min(now).max(self.hour);
            self.pass(def, out, season);
            self.care.joined = out;
            self.plight = Plight::Free;
        }
    }

    /// Tell how little it still minds people, from zero in the wild to one. Good food only
    /// helps so far, the rest takes generations.
    pub fn trust(&self) -> f32 {
        let bred = f32::from(self.generation) / f32::from(Self::TAME);
        (bred + (1. - bred) * Self::HABIT * self.tameness).min(1.)
    }

    /// From this generation on an animal runs from nobody.
    pub const TAME: u16 = 10;
    /// The largest part of the missing trust that one learns in its own life.
    const HABIT: f32 = 0.8;
    /// From this generation on it lets hands stroke it, because its mother has lived with
    /// people.
    pub const STROKED: u16 = 1;
    /// From this generation on it lets itself be led, milked and slaughtered without a
    /// fight.
    pub const LED: u16 = 2;
    pub const DOCILE: u16 = 3;
    /// Whoever has bred so many generations has chosen the parents.
    pub const LINEAGE: u16 = 3;
    /// A rope slips off beyond this distance.
    pub const ROPE: f64 = 10.;
    /// An animal from the wild fights a rope for so long, and then it gets away.
    pub const STRUGGLE: Duration = Duration::from_secs(90);
    /// Its young fit into a basket from this generation on.
    pub const CARRIED: u16 = 5;
    /// How much tamer a friendly hand makes it, once a day.
    const PAT: f32 = 0.1;

    /// Stroke it, which only those let happen whose mother has lived with people. Tell
    /// whether it did.
    pub fn pat(&mut self, def: &AnimalDef, now: f64) -> bool {
        if self.generation < Self::STROKED || def.husbandry.is_none() {
            return false;
        }
        if now - self.care.patted >= HOURS_PER_DAY {
            self.care.patted = now;
            self.tameness = (self.tameness + Self::PAT).min(1.);
        }
        true
    }

    /// Tell whether somebody may shear it or hang a bell on it. One from the wild has to be on
    /// a rope, and only its young belong to people for good.
    pub fn is_owned(generation: u16, led: bool) -> bool {
        led || generation >= Self::STROKED
    }

    /// Stay around this place from now on, if it has a bell.
    pub fn settle(&mut self) {
        self.bell = self.bell.map(|_| self.pos);
    }

    /// Before these generations it kicks this often when somebody milks or shears it.
    const KICKS: [f32; Self::DOCILE as usize] = [0.5, 0.2, 0.1];

    /// Tell how likely it kicks whoever milks or shears it.
    pub fn kicks(&self) -> f32 {
        let kicks = Self::KICKS.get(usize::from(self.generation));
        kicks.copied().unwrap_or(0.) * Traits::relief(self.traits.temper)
    }

    /// Tell whether nothing is left of it at this hour.
    pub fn is_gone(&self, now: f64) -> bool {
        matches!(self.plight, Plight::Dead { since } if now - since >= Self::CARCASS_HOURS)
    }

    /// Tell whether it is alive.
    pub fn is_alive(&self) -> bool {
        !matches!(self.plight, Plight::Dead { .. })
    }

    /// Tell whether it has grown up by this hour. The dead stay as old as they were.
    pub fn is_grown(&self, def: &AnimalDef, now: f64) -> bool {
        let hour = match self.plight {
            Plight::Dead { since } => since,
            _ => now,
        };
        hour >= self.grown_at(def)
    }

    /// Tell how many good hours are left until a grown one has all of its wool, if its kind
    /// has any.
    pub fn wool_hours(&self, def: &AnimalDef, now: f64) -> Option<f32> {
        def.husbandry.as_ref()?.wool?;
        self.is_grown(def, now).then_some(self.care.bald)
    }

    /// Refuse a damaged file before any of it moves around.
    pub fn is_valid(&self) -> bool {
        let since = match self.plight {
            Plight::Free => 0.,
            Plight::Trapped { until, .. } => until,
            Plight::Dead { since } => since,
        };
        Herd::is_hour(since)
            && self.pos.is_finite()
            && BlockPos::from(self.pos).in_world()
            && self.yaw.is_finite()
            && Herd::is_hour(self.born)
            && Herd::is_hour(self.hour)
            && self.health.is_finite()
            && self.health >= 0.
            && (Self::LEAN..=1.).contains(&self.weight)
            && (0. ..=1.).contains(&self.tameness)
            && self.traits.is_valid()
            && self.bell.is_none_or(|at| {
                at.is_finite() && BlockPos::from(at).in_world()
            })
            && self.pregnancy.is_none_or(|it| it.is_valid())
            && self.care.is_valid()
    }
}

/// Animals of one species with a home, and how many the land around it has room for.
#[derive(Debug, Clone, PartialEq, TypedBuilder)]
pub struct Herd {
    pub species: AnimalId,
    /// The ground that they come back to.
    pub home: BlockPos,
    /// As many as the place can feed. Nobody ever joins a herd without a place.
    pub room: u8,
    /// How many there are, counted in parts so that it grows between two births.
    pub stock: f64,
    /// Everything has caught up with this hour.
    pub hour: f64,
    #[builder(default)]
    pub animals: Vec<Individual>,
}

impl Herd {
    /// How fast a small herd grows, per day.
    const GROWTH: f64 = 0.12;
    /// Strangers keep an empty place at this share of its room.
    const STRANGERS: f64 = 0.05;

    /// Tell whether anything can have happened to an animal at this hour, which may lie as
    /// far before the world began as that can ever last.
    pub(crate) fn is_hour(hour: f64) -> bool {
        hour.abs() <= *Chunk::HOURS.end()
    }

    /// Tell whether it lives on the land. The others were put down by players, so nobody
    /// ever joins them, and they have no home to return to.
    pub fn is_wild(&self) -> bool {
        self.room > 0
    }

    /// Tell whether its animals look after themselves. All others fare as well as people let
    /// them, see [`crate::Pen`].
    pub fn follows_season(&self, def: &AnimalDef) -> bool {
        self.is_wild() || def.husbandry.is_none()
    }

    /// Look up the kind of its animals, which every herd in memory has.
    pub fn def<'a>(&self, content: &'a Content) -> &'a AnimalDef {
        let def = content.animals.def(self.species);
        def.expect("registered animal")
    }

    /// Follow the stock for some hours. Whatever was hunted comes back slowly, and the
    /// fewer are left the longer it takes.
    pub fn grow(&mut self, hours: f64) {
        // Animals that somebody has carried here have no land that feeds newcomers.
        if self.is_wild() {
            let growth = Self::GROWTH * hours / HOURS_PER_DAY;
            self.stock = Self::regrown(self.stock, self.room.into(), growth);
        }
    }

    /// Tell how many there are after some growth, which is the rate per day times the days,
    /// where the land or the water has room for so many, whatever they are.
    pub(crate) fn regrown(stock: f64, room: f64, growth: f64) -> f64 {
        let stock = stock.max(room * Self::STRANGERS);
        let missing = room / stock - 1.;
        let left = (-growth).exp();
        room / (1. + missing * left)
    }

    /// Take one animal out of the stock for good.
    pub fn lose_one(&mut self) {
        self.stock = (self.stock - 1.).max(0.);
    }

    /// Count how many newcomers have found their way to so many living ones.
    pub fn newcomers(&self, living: usize) -> usize {
        #[expect(clippy::cast_sign_loss, reason = "no stock is negative")]
        let stock = self.stock.round() as usize;
        stock.saturating_sub(living)
    }

    /// Catch up with the hours in which nobody was near, at the weight of the season.
    pub fn pass(&mut self, def: &AnimalDef, now: f64, season: f32) {
        self.grow((now - self.hour).max(0.));
        if self.follows_season(def) {
            for animal in &mut self.animals {
                animal.pass(def, now, season);
            }
        }
        self.animals.retain(|animal| !animal.is_gone(now));
        self.hour = now;
    }
}
