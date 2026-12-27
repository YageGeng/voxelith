//! Read the kinds of animals: where they live, how they move, and what a hunter gets.
use std::{collections::HashMap, ops::RangeInclusive, path::PathBuf};

use glam::DVec3;
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use super::{
    ContentError, Habitat, ItemId, ItemRegistry, StoreKind,
    pack::{PackFile, PackLoader},
};
use crate::{
    Aabb, DamageCause, Hull, UseAction,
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

/// The teeth of a hunter.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bite {
    pub damage: f32,
    /// The time between two bites of one animal.
    pub seconds: f32,
    /// What a player reads who died of it.
    pub cause: DamageCause,
}

/// The land around a hunter that lives alone, which attacks by day and by night whoever
/// does not leave it. All other hunters go out at night and look for prey.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Territory {
    /// Whoever comes this near is warned.
    pub warns: f64,
    /// It does not warn anybody who is nearer than this.
    pub charges: f64,
    /// How long it waits for somebody to leave.
    pub seconds: f32,
    /// How far it goes after somebody.
    pub follows: f64,
    /// It lies in its den from December to February.
    #[serde(default)]
    pub sleeps: bool,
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
            && (0. ..=60.).contains(&self.seconds)
    }
}

/// One line of what a knife gets out of a grown animal in full weight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Yield {
    pub item: ItemId,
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Milk {
    pub vessel: ItemId,
    pub filled: ItemId,
    /// How many vessels an average mother in full weight fills in a day.
    pub count: u16,
}

/// The eggs of a species, which breeds on a nest instead of being pregnant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Laying {
    pub item: ItemId,
    /// The hours between two eggs of an average hen.
    pub hours: f64,
}

/// How a species lives with people. Without it, it never breeds in their care.
#[derive(Debug, Clone, PartialEq, TypedBuilder)]
pub struct Husbandry {
    /// What it eats out of a trough.
    pub feeds: Box<[StoreKind]>,
    /// The portions that a grown one needs in a day. See [`StoreKind::portions`].
    pub appetite: f32,
    /// Finds half of its food by itself while the grass grows.
    #[builder(default)]
    pub grazes: bool,
    /// The portions that a female eats before she is ready for young.
    pub breeds_after: f32,
    /// The days until a birth, or until the eggs hatch.
    pub gestation_days: f64,
    pub litter: RangeInclusive<u8>,
    /// The days that a mother then looks after her young, and has milk if any.
    pub nursing_days: f64,
    #[builder(default)]
    pub milk: Option<Milk>,
    #[builder(default)]
    pub laying: Option<Laying>,
    /// How much a kick hurts whoever milks a wild one.
    #[builder(default)]
    pub kick: f32,
}

#[derive(Debug, Clone, TypedBuilder)]
pub struct AnimalDef {
    pub code: String,
    pub health: f32,
    /// The width and the height of a grown one, in blocks.
    pub size: [f32; 2],
    pub speed: Gait,
    /// How far it notices somebody who walks in front of it.
    pub sight: f32,
    /// How many live together.
    pub herd: RangeInclusive<u8>,
    /// Every square of this many columns has at most one herd.
    pub spacing: u8,
    pub chance: f32,
    pub habitat: Habitat,
    /// How dense the forest may be, from open land to closed crowns.
    pub forest: [f32; 2],
    /// The days in which an average one grows up.
    pub mature_days: f32,
    pub yields: Box<[Yield]>,
    /// Hunts players at night instead of running away.
    #[builder(default)]
    pub bite: Option<Bite>,
    #[builder(default)]
    pub territory: Option<Territory>,
    /// Small enough for a trap and for two arms, for this many seconds.
    #[builder(default)]
    pub carried_seconds: Option<f32>,
    /// Eats what grows on farmland.
    #[builder(default)]
    pub eats_crops: bool,
    #[builder(default)]
    pub husbandry: Option<Husbandry>,
    pub model: PathBuf,
    #[builder(default)]
    pub sounds: HashMap<Call, Box<[PathBuf]>>,
}

impl AnimalDef {
    /// The size of a newborn as a part of a grown animal.
    pub const YOUNG_SIZE: f32 = 0.6;
    /// No width and no height exceeds this many blocks.
    const LONGEST: f32 = 3.;
    /// No point of a body is farther from its feet than this, not even an upper corner.
    pub const RADIUS: f64 = 4.;

    /// Name the text with the name of this species.
    pub fn name_key(&self) -> String {
        format!("animal.{}", self.code.replace(':', "."))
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
        (self.husbandry.is_some() && tame && !own.is_grown(self, now))
            .then_some(Self::CUB_SECONDS)
    }

    const CUB_SECONDS: f32 = 90.;

    /// Tell whether a rope is of any use on it.
    pub fn is_led(&self) -> bool {
        self.husbandry.is_some() && self.is_heavy()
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
            _ => false,
        }
    }

    /// Tell whether it breaks through a covered pit.
    pub fn is_heavy(&self) -> bool {
        self.carried_seconds.is_none()
    }
}

/// Every species, in the order of the packs and their files.
#[derive(Debug, Clone, Default)]
pub struct AnimalBook(Vec<AnimalDef>);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnimalFile {
    code: String,
    health: f32,
    size: [f32; 2],
    speed: Gait,
    sight: f32,
    herd: [u8; 2],
    spacing: u8,
    chance: f32,
    habitat: Habitat,
    forest: [f32; 2],
    mature_days: f32,
    yields: Vec<YieldFile>,
    bite: Option<Bite>,
    territory: Option<Territory>,
    carried_seconds: Option<f32>,
    #[serde(default)]
    eats_crops: bool,
    husbandry: Option<HusbandryFile>,
    model: String,
    #[serde(default)]
    sounds: HashMap<Call, Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct YieldFile {
    item: String,
    count: u16,
    only: Option<Sex>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MilkFile {
    vessel: String,
    filled: String,
    count: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LayingFile {
    item: String,
    hours: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HusbandryFile {
    feeds: Vec<StoreKind>,
    appetite: f32,
    #[serde(default)]
    grazes: bool,
    breeds_after: f32,
    gestation_days: f64,
    litter: [u8; 2],
    nursing_days: f64,
    milk: Option<MilkFile>,
    laying: Option<LayingFile>,
    #[serde(default)]
    kick: f32,
}

impl HusbandryFile {
    /// Refuse numbers with which a herd would eat or grow without an end.
    fn check(&self) -> Result<(), (&'static str, &'static str)> {
        let days = |value: f64| (0.1..=1000.).contains(&value);
        let fodder =
            |it: &StoreKind| matches!(it, StoreKind::Hay | StoreKind::Mash);
        [
            (
                !self.feeds.is_empty() && self.feeds.iter().all(fodder),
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
                matches!(self.litter, [least, most] if (1..=most).contains(&least) && most <= 16),
                "husbandry.litter",
                "expected the smallest and the largest litter of up to 16",
            ),
            (
                self.milk.as_ref().is_none_or(|it| (1..=64).contains(&it.count)),
                "husbandry.milk",
                "expected 1 to 64 vessels",
            ),
            (
                self.laying.as_ref().is_none_or(|it| (1. ..=1000.).contains(&it.hours)),
                "husbandry.laying",
                "expected 1 to 1000 hours",
            ),
            (
                (0. ..=100.).contains(&self.kick),
                "husbandry.kick",
                "expected a finite nonnegative value",
            ),
        ]
        .into_iter()
        .find(|(valid, ..)| !valid)
        .map_or(Ok(()), |(_, key, reason)| Err((key, reason)))
    }

    /// Link the products of the living.
    fn resolve(
        self,
        file: &PackFile<'_>,
        items: &ItemRegistry,
    ) -> Result<Husbandry, ContentError> {
        self.check()
            .map_err(|(key, reason)| file.invalid(key, reason))?;
        let item = |key: &str, name: &str| {
            file.item(format!("husbandry.{key}"), name, items)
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
        let [least, most] = self.litter;
        Ok(Husbandry::builder()
            .feeds(self.feeds.into())
            .appetite(self.appetite)
            .grazes(self.grazes)
            .breeds_after(self.breeds_after)
            .gestation_days(self.gestation_days)
            .litter(least..=most)
            .nursing_days(self.nursing_days)
            .milk(milk.transpose()?)
            .laying(laying.transpose()?)
            .kick(self.kick)
            .build())
    }
}

impl AnimalFile {
    /// Refuse numbers that would stop the simulation or make an animal immortal.
    fn check(&self) -> Result<(), (&'static str, &'static str)> {
        let positive = |value: f32| value.is_finite() && value > 0.;
        let bite = self.bite.as_ref();
        [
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
                matches!(self.herd, [least, most] if (1..=most).contains(&least) && most <= 16),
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
                bite.is_none_or(|it| {
                    positive(it.damage)
                        && positive(it.seconds)
                        && it.seconds <= 60.
                }),
                "bite",
                "expected positive values, and up to a minute between two",
            ),
            (
                self.territory
                    .is_none_or(|it| bite.is_some() && it.is_valid()),
                "territory",
                "expected a bite, and 4 blocks or more in rising order up to 64",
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
        ]
        .into_iter()
        .find(|(valid, ..)| !valid)
        .map_or(Ok(()), |(_, key, reason)| Err((key, reason)))
    }

    /// Link the yields and find the files of the model and the sounds.
    fn resolve(
        self,
        file: &PackFile<'_>,
        items: &ItemRegistry,
    ) -> Result<AnimalDef, ContentError> {
        self.check()
            .map_err(|(key, reason)| file.invalid(key, reason))?;
        let yields = self.yields.iter().enumerate().map(|(i, it)| {
            Ok::<_, ContentError>(Yield {
                item: file.item(
                    format!("yields[{i}].item"),
                    &it.item,
                    items,
                )?,
                count: it.count,
                only: it.only,
            })
        });
        let sounds = self.sounds.iter().map(|(&call, names)| {
            let files = names.iter().map(|name| {
                file.asset("sounds", name, "ogg").ok_or_else(|| {
                    file.invalid("sounds", format!("missing sound {name}"))
                })
            });
            Ok::<_, ContentError>((call, files.collect::<Result<_, _>>()?))
        });
        let husbandry = self.husbandry.map(|it| it.resolve(file, items));
        let [least, most] = self.herd;
        Ok(AnimalDef::builder()
            .code(file.code(&self.code))
            .health(self.health)
            .size(self.size)
            .speed(self.speed)
            .sight(self.sight)
            .herd(least..=most)
            .spacing(self.spacing)
            .chance(self.chance)
            .habitat(self.habitat)
            .forest(self.forest)
            .mature_days(self.mature_days)
            .yields(yields.collect::<Result<_, _>>()?)
            .bite(self.bite)
            .territory(self.territory)
            .carried_seconds(self.carried_seconds)
            .eats_crops(self.eats_crops)
            .husbandry(husbandry.transpose()?)
            .model(file.model("model", &self.model)?.path)
            .sounds(sounds.collect::<Result<_, _>>()?)
            .build())
    }
}

impl AnimalBook {
    /// Read the animals of all packs, whose items have IDs.
    pub(super) fn load(
        packs: &[PackLoader],
        items: &ItemRegistry,
    ) -> Result<Self, ContentError> {
        let mut book = Self::default();
        for pack in packs {
            for file in pack.json_files("animals")? {
                let raw: AnimalFile = file.read()?;
                let def = raw.resolve(&file, items)?;
                if book.id(&def.code).is_some() {
                    let reason = format!("duplicate animal {}", def.code);
                    return Err(file.invalid("code", reason));
                }
                if book.0.len() == usize::from(u16::MAX) {
                    return Err(file.invalid("code", "too many animals"));
                }
                book.0.push(def);
            }
        }
        Ok(book)
    }

    /// Follow the items into the registry of a server. Unknown ones yield nothing.
    pub(super) fn remapped(
        &self,
        resolve: impl Fn(ItemId) -> Option<ItemId>,
    ) -> Self {
        let mut book = self.clone();
        for def in &mut book.0 {
            def.yields = def
                .yields
                .iter()
                .filter_map(|it| {
                    Some(Yield {
                        item: resolve(it.item)?,
                        ..*it
                    })
                })
                .collect();
            if let Some(husbandry) = &mut def.husbandry {
                husbandry.milk = husbandry.milk.and_then(|it| {
                    Some(Milk {
                        vessel: resolve(it.vessel)?,
                        filled: resolve(it.filled)?,
                        ..it
                    })
                });
                husbandry.laying = husbandry.laying.and_then(|it| {
                    let item = resolve(it.item)?;
                    Some(Laying { item, ..it })
                });
            }
        }
        book
    }

    /// Tell whether some animal gives milk into this vessel.
    pub fn is_milked_into(&self, item: ItemId) -> bool {
        let milk = |def: &AnimalDef| def.husbandry.as_ref()?.milk;
        let mut vessels = self.0.iter().filter_map(milk);
        vessels.any(|milk| milk.vessel == item)
    }

    /// Look up a species of this session.
    pub fn def(&self, id: AnimalId) -> Option<&AnimalDef> {
        self.0.get(usize::from(id.0))
    }

    /// Look up a fully qualified code.
    pub fn id(&self, code: &str) -> Option<AnimalId> {
        self.iter()
            .find(|(_, def)| def.code == code)
            .map(|(id, _)| id)
    }

    /// Iterate in the order of the IDs.
    pub fn iter(&self) -> impl Iterator<Item = (AnimalId, &AnimalDef)> {
        (0..=u16::MAX).map(AnimalId).zip(&self.0)
    }
}
