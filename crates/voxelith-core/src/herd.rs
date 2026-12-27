//! Animals as they are saved, and the herds that they live in.
//!
//! A herd costs nothing while nobody is near. Its numbers follow from the hours that have
//! passed, however many those are.
use std::borrow::Cow;

use fastrand::Rng;
use glam::{DVec3, IVec2, Vec3Swizzles};
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{AnimalDef, AnimalId, BlockPos, CodecError, Content};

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
    pub growth: f32,
    /// How calm it stays.
    pub temper: f32,
    pub hardiness: f32,
    pub resistance: f32,
}

impl Traits {
    /// The least that anybody in the wild has of anything.
    pub(crate) const POOR: f32 = 0.3;

    /// Mix those of both parents, with a little chance in it.
    pub(crate) fn mixed(mother: &Self, father: &Self, rng: &mut Rng) -> Self {
        const CHANCE: f32 = 0.05;
        let mut mix = |a: f32, b: f32| {
            let luck = CHANCE * (2. * rng.f32() - 1.);
            (f32::midpoint(a, b) + luck).clamp(0., 1.)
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

/// Young on the way, or eggs under a hen.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Pregnancy {
    /// The hour of the birth.
    pub due: f64,
    pub father: Traits,
    pub litter: u8,
}

impl Pregnancy {
    /// Tell whether anybody can be born from this. The species limits the number further.
    fn is_valid(&self) -> bool {
        self.due.is_finite() && self.father.is_valid() && self.litter > 0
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
    /// She looks after her young until this hour.
    #[builder(default)]
    pub nursing: f64,
    /// The hour at which somebody has last made it tamer by hand.
    #[builder(default)]
    pub patted: f64,
    /// The hour at which it came to its herd or out of a trap. It was nobody's mate before.
    #[builder(default)]
    pub joined: f64,
}

impl Care {
    /// Tell whether these are hours and portions at all.
    fn is_valid(&self) -> bool {
        let hours = [self.ready, self.nursing, self.patted, self.joined];
        let portions = [self.food, self.water, self.reserve];
        hours.iter().all(|hour| hour.is_finite())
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
    pub sex: Sex,
    /// The hour of its birth, which can lie before the world began.
    pub born: f64,
    /// It has caught up with this hour. Nobody has been here longer with the others than
    /// since then, however long those were alone.
    pub hour: f64,
    /// How many generations of its ancestors were tame.
    #[builder(default)]
    pub generation: u16,
    pub traits: Traits,
    /// From half to all of what it weighs when it is well fed.
    pub weight: f32,
    pub health: f32,
    /// How used it is to people, from zero to one. It is apart from the generation.
    #[builder(default)]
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
}

impl Individual {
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
        let mature = f64::from(def.mature_days) * 24.;
        let age = if rng.f32() < Self::YOUNG_SHARE {
            mature * rng.f64()
        } else {
            mature * (1. + 6. * rng.f64())
        };
        Self::builder()
            .sex(if rng.bool() { Sex::Female } else { Sex::Male })
            .born(now - age)
            .hour(now)
            .traits(Traits::wild(rng))
            .weight((season + 0.16 * (rng.f32() - 0.5)).clamp(Self::LEAN, 1.))
            .health(def.health)
            .pos(pos)
            .yaw(rng.f32() * std::f32::consts::TAU)
            .build()
    }

    /// Tell how fat wild animals are, by the part of the local year since January.
    ///
    /// They are heaviest at the end of September and leanest at the end of the winter.
    pub fn season_weight(year: f64) -> f32 {
        let phase = (year - 0.72) * std::f64::consts::TAU;
        (0.8 + 0.2 * phase.cos()) as f32
    }

    /// Catch up with this hour at once: wounds close, and the weight follows the season.
    pub fn pass(&mut self, def: &AnimalDef, now: f64, season: f32) {
        if matches!(self.plight, Plight::Dead { .. }) {
            return;
        }
        let days = (now - self.hour).max(0.) / 24.;
        self.hour = now;
        let healed = f64::from(def.health) * Self::HEALING * days;
        self.health =
            (f64::from(self.health) + healed).min(f64::from(def.health)) as f32;
        let kept = (-days / Self::FATTENING_DAYS).exp() as f32;
        self.weight =
            (season + (self.weight - season) * kept).clamp(Self::LEAN, 1.);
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
    /// From this generation on it lets itself be led, milked and slaughtered without a
    /// fight.
    pub const LED: u16 = 2;
    pub const DOCILE: u16 = 3;
    /// Its young fit into a basket from this generation on.
    pub const CARRIED: u16 = 5;
    /// How much tamer a friendly hand makes it, once a day.
    const PAT: f32 = 0.1;

    /// Stroke it, which only those let happen whose mother has lived with people. Tell
    /// whether it did.
    pub fn pat(&mut self, def: &AnimalDef, now: f64) -> bool {
        if self.generation == 0 || def.husbandry.is_none() {
            return false;
        }
        if now - self.care.patted >= 24. {
            self.care.patted = now;
            self.tameness = (self.tameness + Self::PAT).min(1.);
        }
        true
    }

    /// Before these generations it kicks this often when somebody milks it.
    const KICKS: [f32; Self::DOCILE as usize] = [0.5, 0.2, 0.1];

    /// Tell how likely it kicks whoever milks it.
    pub fn kicks(&self) -> f32 {
        let kicks = Self::KICKS.get(usize::from(self.generation));
        kicks.copied().unwrap_or(0.)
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
        def.is_grown(self.born, hour)
    }

    /// Refuse a damaged file before any of it moves around.
    pub fn is_valid(&self) -> bool {
        let since = match self.plight {
            Plight::Free => 0.,
            Plight::Trapped { until, .. } => until,
            Plight::Dead { since } => since,
        };
        since.is_finite()
            && self.pos.is_finite()
            && BlockPos(self.pos.floor().as_ivec3()).in_world()
            && self.yaw.is_finite()
            && self.born.is_finite()
            && self.hour.is_finite()
            && self.health.is_finite()
            && self.health >= 0.
            && (Self::LEAN..=1.).contains(&self.weight)
            && (0. ..=1.).contains(&self.tameness)
            && self.traits.is_valid()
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
        let room = f64::from(self.room);
        // Animals that somebody has carried here have no land that feeds newcomers.
        if !self.is_wild() {
            return;
        }
        let stock = self.stock.max(room * Self::STRANGERS);
        let missing = room / stock - 1.;
        let left = (-Self::GROWTH * hours / 24.).exp();
        self.stock = room / (1. + missing * left);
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

/// The herds of one column on the disk. Codes replace the IDs of the session.
#[derive(Serialize, Deserialize, TypedBuilder)]
struct SavedHerd<'a> {
    species: &'a str,
    home: BlockPos,
    room: u8,
    stock: f64,
    hour: f64,
    animals: Cow<'a, [Individual]>,
}

impl SavedHerd<'_> {
    /// Refuse numbers that no herd of this column could ever have.
    fn is_valid(&self, column: IVec2) -> bool {
        self.home.in_world()
            && self.home.chunk().0.xz() == column
            && (0. ..=f64::from(self.room)).contains(&self.stock)
            && self.hour.is_finite()
            && self.animals.iter().all(|own| {
                // Animals in traps move to the column of the trap.
                let trap = match own.plight {
                    Plight::Trapped { trap, .. } => trap,
                    _ => self.home,
                };
                own.is_valid() && trap.chunk().0.xz() == column
            })
    }
}

impl Herd {
    /// Freeze the herds of a column.
    pub fn to_saved_bytes(herds: &[Self], content: &Content) -> Vec<u8> {
        let saved: Vec<_> = herds
            .iter()
            .map(|herd| {
                SavedHerd::builder()
                    .species(&herd.def(content).code)
                    .home(herd.home)
                    .room(herd.room)
                    .stock(herd.stock)
                    .hour(herd.hour)
                    .animals(Cow::Borrowed(&herd.animals))
                    .build()
            })
            .collect();
        postcard::to_stdvec(&saved).expect("herds serialize into a vector")
    }

    /// Restore the herds of a column. Species that the packs no longer have are gone.
    pub fn from_saved_bytes(
        bytes: &[u8],
        column: IVec2,
        content: &Content,
    ) -> Result<Vec<Self>, CodecError> {
        let saved: Vec<SavedHerd<'_>> = postcard::from_bytes(bytes)?;
        let mut herds: Vec<Self> = Vec::with_capacity(saved.len());
        for it in saved {
            if !it.is_valid(column) {
                return Err(CodecError::Corrupt(format!(
                    "invalid herd of {}",
                    it.species
                )));
            }
            let Some(species) = content.animals.id(it.species) else {
                tracing::warn!(
                    "a saved herd of unknown {} is gone",
                    it.species
                );
                continue;
            };
            let herd = Self::builder()
                .species(species)
                .home(it.home)
                .room(it.room)
                .stock(it.stock)
                .hour(it.hour)
                .animals(it.animals.into_owned())
                .build();
            // Animals find their herd by its species and by whether it is wild.
            let twin = |old: &Self| {
                old.species == species && old.is_wild() == herd.is_wild()
            };
            if herds.iter().any(twin) {
                return Err(CodecError::Corrupt(format!(
                    "two herds of {}",
                    it.species
                )));
            }
            herds.push(herd);
        }
        Ok(herds)
    }
}
