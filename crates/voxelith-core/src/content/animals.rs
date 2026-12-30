//! Read the kinds of animals: where they live, how they move, and what a hunter gets.
use std::{
    collections::HashMap, ops::RangeInclusive, path::PathBuf, sync::Arc,
    time::Duration,
};

use glam::DVec3;
use serde::{Deserialize, Deserializer, Serialize};
use typed_builder::TypedBuilder;

use super::{
    ContentError, Habitat, ItemId, ItemRegistry, Quotable, StoreKind,
    Translations,
    def::Remap,
    pack::{Known, PackBook, PackFile, PackLoader},
};
use crate::{
    Aabb, Hull, UseAction,
    herd::{Individual, Sex},
};

/// The place of a species in the book of this session. Saves and messages use its code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AnimalId(pub u16);

/// The occasions on which an animal makes a sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Call {
    Idle,
    Alarm,
    Hurt,
    Death,
    /// A warning right before an attack.
    Growl,
    /// Heard from far away, always from where the pack really is.
    Howl,
}

impl Quotable for Call {
    /// Tell how far a howl carries.
    fn rule(field: &str) -> Option<f64> {
        (field == "reach").then(|| Self::Howl.reach())
    }
}

impl Call {
    /// How many blocks away anybody can hear it.
    pub fn reach(self) -> f64 {
        match self {
            Self::Idle => 24.,
            Self::Growl => 32.,
            Self::Alarm | Self::Hurt | Self::Death => 48.,
            Self::Howl => 250.,
        }
    }
}

/// Blocks per second on open ground.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gait {
    pub walk: f32,
    pub run: f32,
}

/// An animal that attacks players: its teeth, how long it goes on, and what makes it start.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Predator {
    /// The health that one bite takes.
    pub damage: f32,
    /// How well the teeth get through armor.
    pub level: u8,
    /// The time between two bites of one animal.
    pub seconds: f32,
    /// It gives up after so many seconds without a bite.
    pub patience: f32,
    /// And then leaves everybody alone for so many hours.
    pub rests: f64,
    pub habit: Habit,
}

impl Quotable for Predator {
    /// Tell how it hunts somebody, whatever makes it start.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match (field, self.habit) {
            ("bite", _) => self.damage.to_string(),
            ("patience", _) => self.patience.to_string(),
            ("follows", _) => self.follows().to_string(),
            ("stalks", Habit::Prowl(it)) => it.stalks.to_string(),
            ("company", Habit::Prowl(it)) => it.company.to_string(),
            (_, Habit::Territory(it)) => return it.quote(field),
            _ => return None,
        })
    }
}

impl Predator {
    /// Tell the time between two bites of one animal.
    pub fn pause(&self) -> Duration {
        Duration::from_secs_f32(self.seconds)
    }

    /// Tell how far it goes after somebody.
    pub fn follows(&self) -> f64 {
        match self.habit {
            Habit::Prowl(it) => it.follows,
            Habit::Territory(it) => it.follows,
        }
    }

    /// Refuse teeth that never bite, and hunts without a beginning or an end.
    fn is_valid(&self) -> bool {
        let times = [self.seconds, self.patience];
        let habit = match self.habit {
            Habit::Prowl(it) => it.is_valid(),
            Habit::Territory(it) => it.is_valid(),
        };
        self.damage.is_finite()
            && self.damage > 0.
            && times.iter().all(|it| *it > 0. && *it <= 60.)
            && (0. ..=24.).contains(&self.rests)
            && habit
    }
}

/// What makes a predator attack.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Habit {
    /// Goes out at night and looks for somebody who is alone.
    Prowl(Prowl),
    /// Attacks by day and by night whoever does not leave its land.
    Territory(Territory),
}

/// The way of a pack that goes out at night, in blocks and seconds.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prowl {
    /// It circles its prey for so long, so that anybody can see it coming.
    pub stalks: f32,
    /// The distance of that circle.
    pub ring: f64,
    /// How far it looks for prey.
    pub searches: f64,
    /// How far the nearest of the pack may fall behind.
    pub follows: f64,
    /// Nobody with company this near is prey.
    pub company: f64,
}

impl Prowl {
    /// Refuse distances that contradict each other.
    fn is_valid(&self) -> bool {
        0. < self.ring
            && self.ring <= self.searches
            && self.searches <= self.follows
            && self.follows <= 64.
            && (0. ..=64.).contains(&self.company)
            && (0. ..=60.).contains(&self.stalks)
    }
}

/// The land around an animal that lives alone, in blocks and seconds.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Territory {
    /// Whoever comes this near is warned.
    pub warns: f64,
    /// It does not warn anybody who is nearer than this.
    pub charges: f64,
    /// How long it waits for somebody to leave.
    pub waits: f32,
    /// How far it goes after somebody.
    pub follows: f64,
    /// It lies in its den from December to February.
    #[serde(default)]
    pub sleeps: bool,
}

impl Quotable for Territory {
    /// Tell what wakes any of them.
    fn rule(field: &str) -> Option<f64> {
        (field == "wakes").then_some(Self::WAKES)
    }

    /// Tell how one of them defends its land.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match field {
            "warns" => self.warns.to_string(),
            "charges" => self.charges.to_string(),
            "waits" => self.waits.to_string(),
            _ => return None,
        })
    }
}

impl Territory {
    /// Somebody this near wakes it in winter.
    pub const WAKES: f64 = 4.;
    /// Young ones beside it make it so many times as jealous.
    pub const CUBS: f64 = 1.5;

    /// Tell how near somebody may come, with young ones around or without.
    pub fn reach(&self, cubs: bool) -> f64 {
        self.warns * if cubs { Self::CUBS } else { 1. }
    }

    /// Refuse distances that contradict each other.
    fn is_valid(&self) -> bool {
        Self::WAKES <= self.charges
            && self.charges <= self.warns
            && self.warns <= self.follows
            && self.follows <= 64.
            && (0. ..=60.).contains(&self.waits)
    }
}

/// One line of what a knife gets out of a grown animal in full weight. A file names the
/// item by its code, as in all types here that leave the kind of an item open.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Yield<I = ItemId> {
    pub item: I,
    pub count: u16,
    /// Only animals of this sex have it.
    pub only: Option<Sex>,
}

impl Yield {
    /// Tell how many pieces this very animal gives. The last piece of something small can
    /// be missing from a lean or a young one.
    pub fn amount(&self, animal: &Individual, grown: bool) -> u16 {
        if self.only.is_some_and(|sex| sex != animal.sex) {
            return 0;
        }
        let size = if grown { 1. } else { Self::YOUNG };
        self.scaled(animal.weight * size)
    }

    /// Tell what a hunter can expect, from the leanest young to a fat grown one.
    pub fn range(&self) -> RangeInclusive<u16> {
        let least = if self.only.is_some() {
            0
        } else {
            self.scaled(Individual::LEAN * Self::YOUNG)
        };
        least..=self.count
    }

    /// Round a share of the full amount.
    fn scaled(&self, share: f32) -> u16 {
        #[expect(clippy::cast_sign_loss, reason = "no factor is negative")]
        let amount = (f32::from(self.count) * share).round() as u16;
        amount
    }

    /// A young animal gives this share of a grown one.
    const YOUNG: f32 = 0.5;
}

/// What an animal gives to whoever comes with an empty vessel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Milk<I = ItemId> {
    pub vessel: I,
    pub filled: I,
    /// How many vessels an average mother in full weight fills in a day.
    pub count: u16,
}

/// What comes off a grown animal with shears.
///
/// The way from the sheep to the coat leads through these places:
///
/// 1. `Care::bald` and `Care::shorn` in `herd.rs` hold the state: the good hours that are still
///    missing, and when they began. Without any the wool is there.
/// 2. `Individual::grow_wool` in `pen.rs` counts these hours down, `has_wool` tells when shears
///    get something, and `shear` is the only one that starts them again.
/// 3. [`crate::UseAction::Shear`] is the hold, which the server ends in
///    `wildlife/handling.rs`.
/// 4. `AnimalLook::shorn` of the protocol picks the model without wool.
/// 5. The wheel and the loom are stations like any other, see [`crate::Process`], and clothes
///    come out of recipes. Neither has any state of its own.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wool<I = ItemId> {
    pub item: I,
    /// From the poorest animal in the wild to the best one that anybody can breed.
    pub count: [u16; 2],
    /// The days until an average one has all of it back.
    pub days: f32,
}

/// The eggs of a species, which breeds on a nest instead of being pregnant.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Laying<I = ItemId> {
    pub item: I,
    /// The hours between two eggs of an average hen.
    pub hours: f64,
}

/// How a species lives with people. Without it, it never breeds in their care.
#[derive(Debug, Clone, PartialEq, TypedBuilder, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Husbandry<I = ItemId> {
    /// What it eats out of a trough.
    pub feeds: Box<[StoreKind]>,
    /// The portions that a grown one needs in a day. See [`crate::Store::portions`].
    pub appetite: f32,
    /// Finds half of its food by itself while the grass grows.
    #[serde(default)]
    pub grazes: bool,
    /// Follows somebody who holds a rope.
    #[serde(default)]
    pub led: bool,
    /// The portions that a female eats before she is ready for young.
    pub breeds_after: f32,
    /// The days until a birth, or until the eggs hatch.
    pub gestation_days: f64,
    #[serde(deserialize_with = "AnimalBook::span")]
    pub litter: RangeInclusive<u8>,
    /// The days that a mother then looks after her young, and has milk if any.
    pub nursing_days: f64,
    #[builder(default)]
    pub milk: Option<Milk<I>>,
    #[builder(default)]
    pub laying: Option<Laying<I>>,
    #[builder(default)]
    pub wool: Option<Wool<I>>,
    /// What people hang on its neck, so that they hear and find it.
    #[builder(default)]
    pub bell: Option<I>,
    /// How much a kick hurts whoever milks a wild one.
    #[serde(default)]
    pub kick: f32,
    /// How many seconds a tame young one stays in the arms of somebody.
    pub cub_seconds: f32,
}

/// A species. Its file has the same fields, but names items and assets instead of linking
/// them.
#[derive(Debug, Clone, TypedBuilder, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnimalDef<I = ItemId, P = PathBuf> {
    /// Messages and saves use this instead of an ID, so many of them share it.
    pub code: Arc<str>,
    pub health: f32,
    /// The width and the height of a grown one, in blocks.
    pub size: [f32; 2],
    pub speed: Gait,
    /// How far it notices somebody who walks in front of it.
    pub sight: f32,
    /// Sees as far at night as by day.
    #[serde(default)]
    pub night_vision: bool,
    /// How many live together.
    #[serde(deserialize_with = "AnimalBook::span")]
    pub herd: RangeInclusive<u8>,
    /// Every square of this many columns has at most one herd.
    pub spacing: u8,
    pub chance: f32,
    pub habitat: Habitat,
    /// How dense the forest may be, from open land to closed crowns.
    pub forest: [f32; 2],
    /// The days in which an average one grows up.
    pub mature_days: f32,
    pub yields: Box<[Yield<I>]>,
    /// Attacks players.
    #[builder(default)]
    pub predator: Option<Predator>,
    /// Goes for whoever hits it instead of running away, which takes a predator.
    #[serde(default)]
    pub fights_back: bool,
    /// Stays this many blocks away from any flame.
    #[builder(default)]
    pub shuns_fire: Option<f64>,
    /// Has nothing to do with grass.
    #[serde(default)]
    pub carnivore: bool,
    /// Goes after the bait of traps.
    #[serde(default)]
    pub eats_bait: bool,
    /// Eats what grows on farmland.
    #[serde(default)]
    pub eats_crops: bool,
    /// Walks over a covered pit without breaking in.
    #[serde(default)]
    pub light: bool,
    /// Fits from a trap into two arms, for this many seconds.
    #[builder(default)]
    pub carried_seconds: Option<f32>,
    #[builder(default)]
    pub husbandry: Option<Husbandry<I>>,
    pub model: P,
    #[serde(default)]
    pub sounds: HashMap<Call, Box<[P]>>,
}

impl Quotable for Husbandry {
    /// Tell what it needs and gives in the care of people.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match field {
            "appetite" => self.appetite.to_string(),
            "gestation" => self.gestation_days.to_string(),
            "nursing" => self.nursing_days.to_string(),
            "litter" => Self::range(self.litter.clone()),
            "least" => self.litter.start().to_string(),
            "bowls" => self.milk?.count.to_string(),
            "laying" => self.laying?.hours.to_string(),
            "wool" => {
                let [least, most] = self.wool?.count;
                Self::range(least..=most)
            },
            "fleece" => self.wool?.days.to_string(),
            "kick" => self.kick.to_string(),
            _ => return None,
        })
    }
}

impl Husbandry {
    /// Translate the products of the living, and forget what the server lacks.
    fn remap(&mut self, ids: &Remap<'_>) {
        let Self {
            milk,
            laying,
            wool,
            bell,
            feeds: _,
            appetite: _,
            grazes: _,
            breeds_after: _,
            gestation_days: _,
            litter: _,
            nursing_days: _,
            kick: _,
            led: _,
            cub_seconds: _,
        } = self;
        *milk = milk.and_then(|it| {
            let Milk {
                vessel,
                filled,
                count,
            } = it;
            Some(Milk {
                vessel: (ids.item)(vessel)?,
                filled: (ids.item)(filled)?,
                count,
            })
        });
        *laying = laying.and_then(|Laying { item, hours }| {
            let item = (ids.item)(item)?;
            Some(Laying { item, hours })
        });
        *wool = wool.and_then(|Wool { item, count, days }| {
            let item = (ids.item)(item)?;
            Some(Wool { item, count, days })
        });
        *bell = bell.and_then(ids.item);
    }
}

impl Quotable for AnimalDef {
    /// Tell what a hunter or a herder has to know.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match field {
            "health" => self.health.to_string(),
            "sight" => self.sight.to_string(),
            "sneaking" => (self.sight * Self::SNEAKS).round().to_string(),
            "behind" => {
                let range = f64::from(self.sight * Self::SNEAKS);
                (range * Self::UNSEEN).round().to_string()
            },
            "herd" => Self::range(self.herd.clone()),
            "held" => self.carried_seconds?.to_string(),
            "flames" => self.shuns_fire?.to_string(),
            "grown" => self.mature_days.to_string(),
            _ => {
                let hunt = self.predator.quote(field);
                return hunt.or_else(|| self.husbandry.quote(field));
            },
        })
    }
}

impl AnimalDef {
    /// What is left of the sight of an animal if somebody sneaks.
    pub const SNEAKS: f32 = 0.35;
    /// What is left of it once more by a wall and from behind.
    pub const UNSEEN: f64 = 0.5;

    /// Translate everything that comes from it, alive or dead.
    fn remap(&mut self, ids: &Remap<'_>) {
        let Self {
            yields,
            husbandry,
            code: _,
            health: _,
            size: _,
            speed: _,
            sight: _,
            herd: _,
            spacing: _,
            chance: _,
            habitat: _,
            forest: _,
            mature_days: _,
            night_vision: _,
            predator: _,
            fights_back: _,
            shuns_fire: _,
            carnivore: _,
            eats_bait: _,
            eats_crops: _,
            light: _,
            carried_seconds: _,
            model: _,
            sounds: _,
        } = self;
        let known = yields.iter().filter_map(|&Yield { item, count, only }| {
            let item = (ids.item)(item)?;
            Some(Yield { item, count, only })
        });
        *yields = known.collect();
        if let Some(husbandry) = husbandry {
            husbandry.remap(ids);
        }
    }

    /// The size of a newborn as a part of a grown animal.
    pub const YOUNG_SIZE: f32 = 0.6;
    /// No width and no height exceeds this many blocks.
    const LONGEST: f32 = 3.;
    /// No point of a body is farther from its feet than this, not even an upper corner.
    pub const RADIUS: f64 = 4.;

    /// Name the text with the name of this species.
    pub fn name_key(&self) -> String {
        Translations::key("animal", &self.code)
    }

    /// Give the width and the height of this animal at its age.
    pub fn body(&self, grown: bool) -> [f64; 2] {
        let scale = if grown { 1. } else { Self::YOUNG_SIZE };
        self.size.map(|side| f64::from(side * scale))
    }

    /// Bound one that stands with its feet here, or lies there on its side once it is dead.
    pub fn bounds(&self, feet: DVec3, grown: bool, dead: bool) -> Aabb {
        let [width, height] = self.body(grown);
        let [width, height] = if dead {
            [height.max(width), width]
        } else {
            [width, height]
        };
        Hull::standing(feet, [width, height]).bounds()
    }

    /// Tell how many seconds somebody can carry this very animal without a trap, which it only
    /// allows while it is small, and after generations with people.
    pub fn cub_seconds(&self, own: &Individual, now: f64) -> Option<f32> {
        let tame = own.generation >= Individual::CARRIED;
        let rules = self.husbandry.as_ref()?;
        (tame && !own.is_grown(self, now)).then_some(rules.cub_seconds)
    }

    /// Tell whether a rope is of any use on it.
    pub fn is_led(&self) -> bool {
        self.husbandry.as_ref().is_some_and(|it| it.led)
    }

    /// Name the bell for its neck.
    pub fn bell(&self) -> Option<ItemId> {
        self.husbandry.as_ref()?.bell
    }

    /// Tell whether this can be done to one of its kind at all.
    pub fn takes(&self, action: UseAction) -> bool {
        let milk = || self.husbandry.as_ref()?.milk;
        match action {
            UseAction::Butcher(_) => true,
            UseAction::Tether(_) => self.is_led(),
            UseAction::Milk(vessel) => {
                milk().is_some_and(|milk| milk.vessel == vessel)
            },
            UseAction::Shear(_) => {
                self.husbandry.as_ref().is_some_and(|it| it.wool.is_some())
            },
            UseAction::Hang(bell) => self.bell() == Some(bell),
            _ => false,
        }
    }

    /// Look up the land that it defends, if it does that.
    pub fn territory(&self) -> Option<&Territory> {
        match &self.predator.as_ref()?.habit {
            Habit::Territory(land) => Some(land),
            Habit::Prowl(_) => None,
        }
    }
}

/// Every species, in the order of the packs and their files.
#[derive(Debug, Clone, Default)]
pub struct AnimalBook(Vec<AnimalDef>);

/// What a pack writes about a species.
type AnimalFile = AnimalDef<String, String>;
type HusbandryFile = Husbandry<String>;

impl HusbandryFile {
    /// Refuse numbers with which a herd would eat or grow without an end.
    fn check(&self, file: &PackFile<'_>) -> Result<(), ContentError> {
        let days = |value: f64| (0.1..=1000.).contains(&value);
        file.check([
            (
                !self.feeds.is_empty()
                    && self.feeds.iter().all(|it| it.is_feed()),
                "husbandry.feeds",
                "expected hay, mash or both",
            ),
            (
                (0.1..=100.).contains(&self.appetite),
                "husbandry.appetite",
                "expected 0.1 to 100 portions a day",
            ),
            (
                (0. ..=1000.).contains(&self.breeds_after),
                "husbandry.breeds_after",
                "expected up to 1000 portions",
            ),
            (
                days(self.gestation_days) && days(self.nursing_days),
                "husbandry.gestation_days",
                "expected 0.1 to 1000 days, also for nursing_days",
            ),
            (
                AnimalBook::is_group(&self.litter),
                "husbandry.litter",
                "expected the smallest and the largest litter of up to 16",
            ),
            (
                self.milk
                    .as_ref()
                    .is_none_or(|it| (1..=64).contains(&it.count)),
                "husbandry.milk",
                "expected 1 to 64 vessels",
            ),
            (
                self.laying
                    .as_ref()
                    .is_none_or(|it| (1. ..=1000.).contains(&it.hours)),
                "husbandry.laying",
                "expected 1 to 1000 hours",
            ),
            (
                self.wool.as_ref().is_none_or(|it| {
                    let [least, most] = it.count;
                    (1..=most).contains(&least)
                        && most <= 64
                        && days(it.days.into())
                }),
                "husbandry.wool",
                "expected 1 to 64 pieces in rising order, and 0.1 to 1000 days",
            ),
            (
                self.bell.is_none() || self.led,
                "husbandry.bell",
                "expected an animal that people lead",
            ),
            (
                (0. ..=100.).contains(&self.kick),
                "husbandry.kick",
                "expected a finite nonnegative value",
            ),
            (
                self.cub_seconds > 0. && self.cub_seconds <= 3600.,
                "husbandry.cub_seconds",
                "expected up to an hour",
            ),
        ])
    }

    /// Link the products of the living.
    fn resolve(
        self,
        file: &PackFile<'_>,
        items: &ItemRegistry,
    ) -> Result<Husbandry, ContentError> {
        self.check(file)?;
        let item = |key: &str, name: &str| {
            file.product(&format!("husbandry.{key}"), name, items)
        };
        let milk = self.milk.map(|it| {
            Ok::<_, ContentError>(Milk {
                vessel: item("milk.vessel", &it.vessel)?,
                filled: item("milk.filled", &it.filled)?,
                count: it.count,
            })
        });
        let laying = self.laying.map(|it| {
            Ok::<_, ContentError>(Laying {
                item: item("laying.item", &it.item)?,
                hours: it.hours,
            })
        });
        let wool = self.wool.map(|it| {
            Ok::<_, ContentError>(Wool {
                item: item("wool.item", &it.item)?,
                count: it.count,
                days: it.days,
            })
        });
        Ok(Husbandry::builder()
            .feeds(self.feeds)
            .appetite(self.appetite)
            .grazes(self.grazes)
            .led(self.led)
            .breeds_after(self.breeds_after)
            .gestation_days(self.gestation_days)
            .litter(self.litter)
            .nursing_days(self.nursing_days)
            .milk(milk.transpose()?)
            .laying(laying.transpose()?)
            .wool(wool.transpose()?)
            .bell(self.bell.map(|it| item("bell", &it)).transpose()?)
            .kick(self.kick)
            .cub_seconds(self.cub_seconds)
            .build())
    }
}

impl AnimalFile {
    /// Refuse numbers that would stop the simulation or make an animal immortal.
    fn check(&self, file: &PackFile<'_>) -> Result<(), ContentError> {
        let positive = |value: f32| value.is_finite() && value > 0.;
        self.habitat.check(file, "habitat")?;
        file.check([
            (positive(self.health), "health", "expected a positive value"),
            (
                self.size.into_iter().all(|side| positive(side) && side <= AnimalDef::LONGEST),
                "size",
                "expected a width and a height of up to 3 blocks",
            ),
            (
                positive(self.speed.walk)
                    && self.speed.run >= self.speed.walk
                    && self.speed.run <= 16.,
                "speed",
                "expected to run faster than to walk, up to 16 blocks per second",
            ),
            (
                positive(self.sight) && self.sight <= 64.,
                "sight",
                "expected up to 64 blocks",
            ),
            (
                AnimalBook::is_group(&self.herd),
                "herd",
                "expected the smallest and the largest herd of up to 16",
            ),
            (self.spacing > 0, "spacing", "expected at least one column"),
            (
                (0. ..=1.).contains(&self.chance),
                "chance",
                "expected a share",
            ),
            (
                matches!(self.forest, [low, high] if 0. <= low && low <= high && high <= 1.),
                "forest",
                "expected a range of shares",
            ),
            (
                positive(self.mature_days),
                "mature_days",
                "expected a positive value",
            ),
            (
                self.predator.is_none_or(|it| it.is_valid()),
                "predator",
                "expected positive values up to a minute and a day, and distances \
                 in rising order up to 64 blocks",
            ),
            (
                !self.fights_back || self.predator.is_some(),
                "fights_back",
                "expected a predator, or it has nothing to fight with",
            ),
            (
                self.shuns_fire.is_none_or(|it| (0. ..=32.).contains(&it)),
                "shuns_fire",
                "expected up to 32 blocks",
            ),
            (
                self.carried_seconds
                    .is_none_or(|it| positive(it) && it <= 3600.),
                "carried_seconds",
                "expected up to an hour",
            ),
            (
                self.yields.iter().all(|it| it.count > 0),
                "yields",
                "expected at least one piece of each",
            ),
            (
                self.sounds.values().all(|it| (1..=4).contains(&it.len())),
                "sounds",
                "expected one to four files for each call",
            ),
        ])
    }

    /// Link the yields and find the files of the model and the sounds.
    fn resolve(
        self,
        file: &PackFile<'_>,
        items: &ItemRegistry,
    ) -> Result<AnimalDef, ContentError> {
        self.check(file)?;
        let yields = self.yields.iter().enumerate().map(|(i, it)| {
            Ok::<_, ContentError>(Yield {
                item: file.product(
                    &format!("yields[{i}].item"),
                    &it.item,
                    items,
                )?,
                count: it.count,
                only: it.only,
            })
        });
        let sounds = self.sounds.iter().map(|(&call, names)| {
            let files = names.iter().map(|name| {
                file.asset(PackLoader::SOUNDS, name, "ogg").ok_or_else(|| {
                    file.invalid("sounds", format!("missing sound {name}"))
                })
            });
            Ok::<_, ContentError>((call, files.collect::<Result<_, _>>()?))
        });
        let husbandry = self.husbandry.map(|it| it.resolve(file, items));
        Ok(AnimalDef::builder()
            .code(file.define("code", &self.code)?.into())
            .health(self.health)
            .size(self.size)
            .speed(self.speed)
            .sight(self.sight)
            .herd(self.herd)
            .spacing(self.spacing)
            .chance(self.chance)
            .habitat(self.habitat)
            .forest(self.forest)
            .mature_days(self.mature_days)
            .yields(yields.collect::<Result<_, _>>()?)
            .night_vision(self.night_vision)
            .predator(self.predator)
            .fights_back(self.fights_back)
            .shuns_fire(self.shuns_fire)
            .carnivore(self.carnivore)
            .eats_bait(self.eats_bait)
            .eats_crops(self.eats_crops)
            .light(self.light)
            .carried_seconds(self.carried_seconds)
            .husbandry(husbandry.transpose()?)
            .model(file.model("model", &self.model)?.path)
            .sounds(sounds.collect::<Result<_, _>>()?)
            .build())
    }
}

impl PackBook for AnimalBook {
    const DIRECTORY: &'static str = "animals";

    /// Add one species.
    fn read(
        &mut self,
        file: &PackFile<'_>,
        known: Known<'_>,
    ) -> Result<(), ContentError> {
        let raw: AnimalFile = file.read()?;
        let def = raw.resolve(file, known.items)?;
        if self.id(&def.code).is_some() {
            let reason = format!("duplicate animal {}", def.code);
            return Err(file.invalid("code", reason));
        }
        if self.0.len() == usize::from(u16::MAX) {
            return Err(file.invalid("code", "too many animals"));
        }
        self.0.push(def);
        Ok(())
    }

    /// Every species stays. Items that the server does not know are never seen.
    fn remapped(&self, ids: &Remap<'_>) -> Self {
        let mut book = self.clone();
        for def in &mut book.0 {
            def.remap(ids);
        }
        book
    }
}

impl AnimalBook {
    /// Read the smallest and the largest number of a group.
    fn span<'de, D: Deserializer<'de>>(
        file: D,
    ) -> Result<RangeInclusive<u8>, D::Error> {
        <[u8; 2]>::deserialize(file).map(|[least, most]| least..=most)
    }

    /// Tell whether so many can live together.
    fn is_group(count: &RangeInclusive<u8>) -> bool {
        let (least, most) = (*count.start(), *count.end());
        (1..=most).contains(&least) && most <= 16
    }

    /// Tell whether some animal gives milk into this vessel.
    pub fn is_milked_into(&self, item: ItemId) -> bool {
        let milk = |def: &AnimalDef| def.husbandry.as_ref()?.milk;
        let mut vessels = self.0.iter().filter_map(milk);
        vessels.any(|milk| milk.vessel == item)
    }

    /// Tell whether some animal wears this item on its neck.
    pub fn is_bell(&self, item: ItemId) -> bool {
        self.0.iter().any(|def| def.bell() == Some(item))
    }

    /// Look up a species of this session.
    pub fn def(&self, id: AnimalId) -> Option<&AnimalDef> {
        self.0.get(usize::from(id.0))
    }

    /// Look up a fully qualified code.
    pub fn id(&self, code: &str) -> Option<AnimalId> {
        self.iter()
            .find(|(_, def)| &*def.code == code)
            .map(|(id, _)| id)
    }

    /// Iterate in the order of the IDs.
    pub fn iter(&self) -> impl Iterator<Item = (AnimalId, &AnimalDef)> {
        (0..=u16::MAX).map(AnimalId).zip(&self.0)
    }
}
