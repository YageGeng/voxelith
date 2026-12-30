//! What happens to animals behind a fence: they eat and drink out of the troughs, get fat or
//! lean, fall ill, give milk and eggs, and have young.
//!
//! Hours that nobody saw pass in the same steps as those that somebody did, only in longer
//! ones. Everything here is arithmetic, so a year is over in a moment.
use std::ops::AddAssign;

use fastrand::Rng;
use glam::DVec3;
use typed_builder::TypedBuilder;

use crate::{
    AnimalDef, Care, HOURS_PER_DAY, Husbandry, Individual, Kin, Plight,
    Pregnancy, Sex, Sire, StoreKind, Traits, content::Quotable,
};

/// A trough or a nest that the animals of a pen can reach.
#[derive(Debug, Clone, Copy, PartialEq, TypedBuilder)]
pub struct Store {
    pub kind: StoreKind,
    pub level: u8,
    /// The level of a full one.
    pub most: u8,
    /// How many portions one level is worth. A portion is one piece of dry grass, or a
    /// quarter of a piece of grain. Nobody counts those of eggs and dung.
    pub portions: f32,
    /// Rain falls into it.
    pub open: bool,
}

/// An animal of another herd that lives on the same land.
#[derive(Debug, Clone, Copy, PartialEq, TypedBuilder)]
pub struct Neighbour {
    /// The hour from which on it is here, by its birth or by hand.
    pub born: f64,
    /// How many young it is going to have.
    pub unborn: u8,
    /// What a male of the same species passes on, from the hour at which he has grown up and
    /// is around.
    #[builder(default)]
    pub sire: Option<(f64, Sire)>,
    /// From when until when it was ill in here the last time.
    pub ill: (f64, f64),
}

/// The land that some animals share, for as long as nobody else changes it.
#[derive(Debug, Clone, TypedBuilder)]
pub struct Pen {
    pub stores: Vec<Store>,
    /// Somebody has put up a trough for food, even an empty one. Without any, animals look
    /// after themselves, whether they can get out or not.
    pub kept: bool,
    /// There is a lake with fresh water that nobody has to carry, frozen or not.
    pub pond: bool,
    /// How many of them find room under a roof.
    pub roof: usize,
    /// How many cells of pasture there are.
    pub pasture: usize,
    /// The cells of ground, on which a number of animals find room.
    pub floor: usize,
    /// How much more can be left behind before the ground is foul. Without a number nobody
    /// expects it to be clean.
    #[builder(default)]
    pub clean: Option<usize>,
    pub others: Vec<Neighbour>,
}

/// What some hours in a pen bring besides the animals themselves.
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    /// Eggs without a nest, where they lie.
    pub loose: Vec<DVec3>,
    /// How many times somebody has left something behind.
    pub dung: u32,
    /// How many were born or hatched.
    pub born: u32,
}

impl AddAssign for Outcome {
    /// Go on with the hours that come next.
    fn add_assign(&mut self, next: Self) {
        self.loose.extend(next.loose);
        self.dung += next.dung;
        self.born += next.born;
    }
}

/// Some hours that end now, and their weather.
#[derive(Debug, Clone, Copy, TypedBuilder)]
pub struct Spell {
    pub now: f64,
    pub hours: f64,
    /// Nothing grows from December to February.
    pub winter: bool,
    /// The temperature of the air in Celsius.
    pub temperature: f32,
    pub rain: bool,
    /// The weight of wild animals at this time of the year.
    pub season: f32,
}

impl Spell {
    /// Wild animals behind a fence with a trough belong to people after so many hours.
    pub const SHORTEST: f64 = 1.;
    /// Unseen hours pass in steps of this many.
    pub const LONGEST: f64 = 6.;
    /// The temperature in Celsius below which an average animal needs a roof, and how much
    /// the hardiest and the weakest differ from it.
    pub const FROST: f32 = -5.;
    const HARDINESS: f32 = 10.;
    /// The ice of a lake grows below this temperature in Celsius and melts above it. Animals
    /// drink out of a lake only above it, whether somebody looks at the ice or not.
    pub const LAKE_FREEZES: f32 = -4.;

    /// Tell whether it is so cold that some animal could need a roof.
    pub fn is_cold(&self) -> bool {
        self.temperature < Self::FROST + Self::HARDINESS
    }

    /// Tell whether this one freezes outside.
    fn freezes(&self, own: &Individual) -> bool {
        let hardy = (2. * own.traits.hardiness - 1.) * Self::HARDINESS;
        self.temperature < Self::FROST - hardy
    }

    /// Leave out what an animal has lived through by this hour, if anything is left then.
    fn since(&self, hour: f64) -> Option<Self> {
        let mut rest = *self;
        rest.hours = rest.hours.min(self.now - hour);
        (rest.hours > 0.).then_some(rest)
    }

    /// Tell how many ill ones are around on average, by the times of each. More than some of
    /// them at once make no difference.
    fn contacts(&self, ill: &[(f64, f64)]) -> f64 {
        let clip = |hour: f64| hour.clamp(self.now - self.hours, self.now);
        let real = ill.iter().filter(|(from, until)| from < until);
        let mut turns: Vec<_> = real
            .flat_map(|&(from, until)| [(clip(from), 1), (clip(until), -1)])
            .collect();
        turns.sort_by(|(a, _), (b, _)| a.total_cmp(b));
        let (mut count, mut last, mut sum) = (0, self.now, 0.);
        for (hour, by) in turns {
            sum += f64::from(count.min(Pen::CONTACTS)) * (hour - last);
            (count, last) = (count + by, hour);
        }
        sum / self.hours
    }

    /// Tell what is left to wait for something that made no progress in these hours.
    fn hold(&self, until: &mut f64) {
        if *until > self.now - self.hours {
            *until += self.hours;
        }
    }
}

impl Quotable for Pen {
    /// Tell what animals need in a pen, and how they get used to people.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "cells" => Self::CELLS_EACH as f64,
            "pasture" => Self::PASTURE_EACH as f64,
            "frost" => Spell::FROST.into(),
            "led" => Individual::LED.into(),
            "docile" => Individual::DOCILE.into(),
            "carried" => Individual::CARRIED.into(),
            "tame" => Individual::TAME.into(),
            "ill" => Self::ILLNESS_DAYS.into(),
            "grazing" => Self::percent(Self::GRAZING),
            "young" => Self::percent(Self::YOUNG_APPETITE),
            "stars" => Traits::STARS.into(),
            "lineage" => Individual::LINEAGE.into(),
            "rope" => Individual::ROPE,
            "struggle" => Individual::STRUGGLE.as_secs_f64(),
            _ => return None,
        })
    }
}

impl Pen {
    /// Tell how many animals can live here before they are too crowded for young ones.
    fn room(&self) -> usize {
        self.floor / Self::CELLS_EACH
    }

    /// An animal needs so many cells to itself.
    pub const CELLS_EACH: usize = 4;
    /// No herd grows beyond this by itself.
    pub const CROWDED: usize = 32;
    /// So many cells of grass feed a grazing animal in summer.
    pub const PASTURE_EACH: usize = 8;
    /// The share of the food that it then still takes out of the trough.
    const GRAZING: f32 = 0.5;
    const YOUNG_APPETITE: f32 = 0.5;
    /// The weight that a well-fed animal keeps out in the frost.
    const FREEZING: f32 = 0.8;
    /// Leaner animals give nothing and have no young.
    const THIN: f32 = 0.7;
    /// How much a day of good or bad care changes the tameness, and the most it does.
    const HABIT: f32 = 0.03;
    const HABIT_MOST: f32 = 0.5;
    /// How likely an average animal falls ill in a day: where twice as many live as there is
    /// room for, on foul ground, and for each ill neighbour up to some number.
    pub const CROWD_RISK: f32 = 0.1;
    pub const FOUL_RISK: f32 = 0.02;
    pub const CONTACT_RISK: f32 = 0.03;
    const CONTACTS: i32 = 3;
    /// The young of close relatives fall ill so many times as often.
    const INBRED_RISK: f32 = 2.;
    /// The days of good care that an illness takes.
    pub const ILLNESS_DAYS: f32 = 3.;

    /// Take one level of this kind out of the first store that has some.
    fn take(&mut self, kind: StoreKind) -> Option<f32> {
        let mut stores = self.stores.iter_mut();
        let store = stores.find(|it| it.level > 0 && it.kind == kind)?;
        store.level -= 1;
        Some(store.portions)
    }

    /// Tell whether nobody has cleaned up in here for long.
    fn is_foul(&self) -> bool {
        self.clean == Some(0)
    }

    /// Let some hours pass for all of them together, so that nobody eats everything before
    /// the others get their turn. The young of these hours come at the end of the list.
    pub fn pass(
        &mut self,
        animals: &mut Vec<Individual>,
        def: &AnimalDef,
        spell: &Spell,
        rng: &mut Rng,
    ) -> Outcome {
        let rules = def.husbandry.as_ref();
        let Some(rules) = rules.filter(|_| self.kept) else {
            for own in animals {
                own.roam(def, spell);
            }
            return Outcome::default();
        };
        for store in &mut self.stores {
            if spell.rain && store.open && store.kind == StoreKind::Water {
                store.level = (store.level + 1).min(store.most);
            }
        }
        let crowd = Crowd::new(self, animals, def, spell);
        let mut round = Round::builder()
            .pen(self)
            .def(def)
            .rules(rules)
            .crowd(crowd)
            .rng(rng)
            .build();
        let mut young = Vec::new();
        for own in &mut *animals {
            young.extend(round.tend(own, spell));
        }
        let mut outcome = round.outcome;
        outcome.born = young.len() as u32;
        animals.extend(young);
        outcome
    }
}

/// Everybody on the land of a pen in one step, as each of them meets the others.
#[derive(TypedBuilder)]
struct Crowd {
    /// The living and the unborn of this herd. The unborn have their place already, or many
    /// litters at once would be too many.
    heads: usize,
    /// The most of them that the land bears, and up to how many of them are ready for more.
    /// Whoever still has room can have a whole litter, up to the limit.
    limit: usize,
    room: usize,
    /// How many live here now, whatever herd they belong to.
    around: usize,
    /// From when until when each of the ill ones is around.
    ill: Vec<(f64, f64)>,
    /// How many of them somebody meets on average who is here for all hours of the step, as
    /// nearly everybody is.
    contacts: f64,
    hours: f64,
    fathers: Vec<Sire>,
}

impl Crowd {
    /// Count this herd and all others.
    fn new(
        pen: &Pen,
        animals: &[Individual],
        def: &AnimalDef,
        spell: &Spell,
    ) -> Self {
        let others = &pen.others;
        // The limit keeps a place for everybody in other herds who is born by the end, or is
        // still unborn then. Until they are there, they crowd nobody.
        let there = others.iter().filter(|it| it.born <= spell.now).count();
        let unborn = others.iter().map(|it| usize::from(it.unborn));
        let kept = others.len() + unborn.sum::<usize>();
        let limit = Pen::CROWDED.saturating_sub(kept);
        // Whoever comes only later is no danger to those who are here now.
        let here = animals
            .iter()
            .filter(|own| own.is_alive() && own.since() < spell.now);
        let ill = here.clone().filter(|own| own.is_ill());
        let ill = ill.map(|own| (own.since(), f64::INFINITY));
        let ill: Vec<_> = ill.chain(others.iter().map(|it| it.ill)).collect();
        let living = animals.iter().filter(|own| own.is_alive());
        // Whoever was in a trap at that time is no father.
        let males = animals.iter().filter(|own| {
            own.plight == Plight::Free
                && own.sex == Sex::Male
                && own.is_grown(def, spell.now)
                && own.care.joined < spell.now
        });
        let sires = others.iter().filter_map(|it| it.sire);
        let sires = sires.filter(|(since, _)| *since < spell.now);
        let fathers = males.map(Sire::from).chain(sires.map(|(_, it)| it));
        Self::builder()
            .heads(living.map(|own| 1 + usize::from(own.unborn())).sum())
            .limit(limit)
            .room(pen.room().saturating_sub(there).min(limit))
            .around(here.count() + there)
            .contacts(spell.contacts(&ill))
            .hours(spell.hours)
            .ill(ill)
            .fathers(fathers.collect())
            .build()
    }
}

/// One step of a pen, in which all animals of a herd have their turn one after another.
#[derive(TypedBuilder)]
struct Round<'a> {
    pen: &'a mut Pen,
    def: &'a AnimalDef,
    rules: &'a Husbandry,
    crowd: Crowd,
    rng: &'a mut Rng,
    #[builder(default)]
    outcome: Outcome,
}

impl Round<'_> {
    /// Let some hours pass for one animal, and return its young if it gives birth in them.
    fn tend(&mut self, own: &mut Individual, spell: &Spell) -> Vec<Individual> {
        if own.plight != Plight::Free {
            // Whoever sits in a trap has nothing to eat, but it is not for long.
            own.pass(self.def, spell.now, own.weight);
            return Vec::new();
        }
        // Whoever has just come out of a trap has its time in there behind it.
        let whole = spell.since(own.hour);
        let Some(spell) = &spell.since(own.since()) else {
            return Vec::new();
        };
        // Whoever gets well in these hours is still ill for all of them.
        let healthy = !own.is_ill();
        let fed = self.feed(own, spell);
        own.care.crowded = self.crowd.around > self.pen.room();
        own.care.foul = self.pen.is_foul();
        let fine = healthy && !self.ail(own, spell) && fed;
        if fine {
            own.grow_wool(spell);
        }
        if own.sex == Sex::Male || !own.is_grown(self.def, spell.now) {
            return Vec::new();
        }
        if !fine {
            own.wait(whole.as_ref().unwrap_or(spell));
            return Vec::new();
        }
        self.produce(own, spell);
        match &own.pregnancy {
            Some(pregnancy) if spell.now >= pregnancy.due => {
                own.give_birth(self.def, self.rules, spell.now, self.rng)
            },
            Some(_) => Vec::new(),
            None => {
                self.mate(own, spell.now);
                Vec::new()
            },
        }
    }

    /// Let a female conceive, if she is ready and there is room for her young.
    fn mate(&mut self, own: &mut Individual, now: f64) {
        let ready = own.weight >= Pen::THIN
            && own.care.reserve >= self.rules.breeds_after
            && own.care.nursing <= now
            && self.crowd.heads < self.crowd.room;
        if !ready {
            return;
        }
        let Some(&father) = self.rng.choice(&self.crowd.fathers) else {
            return;
        };
        let Some(litter) = self.litter(self.crowd.limit - self.crowd.heads)
        else {
            return;
        };
        self.crowd.heads += usize::from(litter);
        own.care.reserve = 0.;
        own.pregnancy = Some(Pregnancy {
            due: now + self.rules.gestation_days * HOURS_PER_DAY,
            father,
            litter,
        });
    }

    /// Let one animal eat, drink and get fat or lean beside all those around. Tell whether
    /// it lacks nothing.
    ///
    /// A whole level goes inside at once, and lasts for as long as the appetite of each
    /// coming hour allows.
    fn feed(&mut self, own: &mut Individual, spell: &Spell) -> bool {
        let Self {
            pen, def, rules, ..
        } = self;
        let around = self.crowd.around;
        let grown = own.is_grown(def, spell.now);
        let pasture = pen.pasture >= around * Pen::PASTURE_EACH;
        let grazes = rules.grazes && pasture && !spell.winter;
        let days = (spell.hours / HOURS_PER_DAY) as f32;
        let mut thirst = rules.appetite * days;
        if !grown {
            thirst *= Pen::YOUNG_APPETITE;
        }
        let hunger = if grazes {
            thirst * Pen::GRAZING
        } else {
            thirst
        };
        let care = &mut own.care;
        while care.food < hunger {
            // What it likes best comes first, so that grass eaters leave the grain alone.
            let mut feeds = rules.feeds.iter();
            let Some(portions) = feeds.find_map(|&kind| pen.take(kind)) else {
                break;
            };
            care.food += portions;
            // What she eats before she can have young again does not count.
            if own.pregnancy.is_none() && care.nursing <= spell.now {
                care.reserve += portions;
            }
            self.outcome.dung += 1;
            if let Some(clean) = &mut pen.clean {
                *clean = clean.saturating_sub(1);
            }
        }
        if pen.pond && spell.temperature >= Spell::LAKE_FREEZES {
            care.water = care.water.max(2. * thirst);
        }
        while care.water < thirst {
            let Some(portions) = pen.take(StoreKind::Water) else {
                break;
            };
            care.water += portions;
        }
        let fed = care.food >= hunger;
        let watered = care.water >= thirst;
        care.food = (care.food - hunger).max(0.);
        care.water = (care.water - thirst).max(0.);
        let freezes = pen.roof < around && spell.freezes(own);
        let weight = match (fed && !own.is_ill(), freezes) {
            (true, false) => 1.,
            (true, true) => Pen::FREEZING,
            (false, _) => Individual::LEAN,
        };
        // Nobody gets well with an empty stomach.
        if fed && watered && !pen.is_foul() && around <= pen.room() {
            own.recover(spell);
        }
        own.pass(def, spell.now, weight);
        let habit = if fed { Pen::HABIT } else { -Pen::HABIT };
        own.get_used(habit, spell.hours);
        fed && !freezes && watered
    }

    /// Let a healthy animal catch something from the place or its neighbours. Tell whether it
    /// did. Nobody ever dies of it.
    fn ail(&mut self, own: &mut Individual, spell: &Spell) -> bool {
        let ill = if spell.hours < self.crowd.hours {
            spell.contacts(&self.crowd.ill)
        } else {
            self.crowd.contacts
        };
        // The risk begins where the room ends, and that is no whole number of animals.
        let needed = (self.crowd.around * Pen::CELLS_EACH) as f32;
        let crowd = needed / self.pen.floor.max(1) as f32 - 1.;
        let mut risk = Pen::CROWD_RISK * crowd.clamp(0., 1.)
            + Pen::CONTACT_RISK * ill as f32;
        if own.care.foul {
            risk += Pen::FOUL_RISK;
        }
        risk *= Traits::relief(own.traits.resistance);
        if own.inbred {
            risk *= Pen::INBRED_RISK;
        }
        // A long step has the same chance as the short ones that it stands for.
        let spared =
            (1. - f64::from(risk.min(1.))).powf(spell.hours / HOURS_PER_DAY);
        if self.rng.f64() < spared {
            return false;
        }
        own.care.illness = Pen::ILLNESS_DAYS;
        own.care.ailing = spell.now;
        true
    }

    /// Let a grown female work on her next egg or fill her udder.
    fn produce(&mut self, own: &mut Individual, spell: &Spell) {
        let care = &mut own.care;
        if own.weight < Pen::THIN {
            spell.hold(&mut care.ready);
            return;
        }
        let Some(laying) =
            self.rules.laying.filter(|_| own.pregnancy.is_none())
        else {
            return;
        };
        // No hen is lazier than the laziest in the wild, whatever her parents were.
        let output = own.traits.output.max(Traits::POOR);
        let pause = laying.hours / f64::from(0.5 + output);
        // The first egg takes as long as any other.
        if care.ready + pause < spell.now {
            care.ready = spell.now + pause;
        }
        while care.ready <= spell.now {
            care.ready += pause;
            let nest =
                self.pen.stores.iter_mut().find(|it| {
                    it.kind == StoreKind::Eggs && it.level < it.most
                });
            match nest {
                Some(nest) => nest.level += 1,
                None => self.outcome.loose.push(own.pos),
            }
        }
    }

    /// Settle how many young there will be, if there is room for a whole litter. A hen needs
    /// so many eggs in one nest.
    fn litter(&mut self, room: usize) -> Option<u8> {
        let rules = self.rules;
        let least = *rules.litter.start();
        let most = usize::from(*rules.litter.end()).min(room) as u8;
        if most < least {
            return None;
        }
        if rules.laying.is_none() {
            return Some(self.rng.u8(least..=most));
        }
        // She takes all eggs of a nest, or looks for another one.
        let brood = |level: u8| level.min(*rules.litter.end());
        let nest = self.pen.stores.iter_mut().find(|it| {
            it.kind == StoreKind::Eggs
                && it.level >= least
                && brood(it.level) <= most
        })?;
        let eggs = brood(nest.level);
        nest.level -= eggs;
        Some(eggs)
    }
}

impl Individual {
    /// Count the young that it is going to have.
    pub fn unborn(&self) -> u8 {
        self.pregnancy.map_or(0, |it| it.litter)
    }

    /// Let some hours pass without anybody who looks after it.
    pub fn roam(&mut self, def: &AnimalDef, spell: &Spell) {
        // On a rope between two herds nothing goes on in it, not even an illness.
        let whole = spell.since(self.hour);
        let Some(spell) = &spell.since(self.since()) else {
            return;
        };
        self.pass(def, spell.now, spell.season);
        self.get_used(-Pen::HABIT, spell.hours);
        self.wait(whole.as_ref().unwrap_or(spell));
        self.grow_wool(spell);
        // The open land is as good as any other place to get well.
        self.recover(spell);
        (self.care.crowded, self.care.foul) = (false, false);
    }

    /// Get a little better in some hours of good care.
    fn recover(&mut self, spell: &Spell) {
        if self.is_ill() {
            let days = (spell.hours / HOURS_PER_DAY) as f32;
            self.care.illness = (self.care.illness - days).max(0.);
            self.care.healed = spell.now;
        }
    }

    /// Change the tameness by so much per day, for some hours of the same care. A calm one
    /// gets used to people sooner, and forgets later.
    fn get_used(&mut self, daily: f32, hours: f64) {
        let pace = if daily > 0. {
            0.5 + self.traits.temper
        } else {
            Traits::relief(self.traits.temper)
        };
        let change = daily * pace * (hours / HOURS_PER_DAY) as f32;
        // Whoever is tamer by hand does not lose that over a full trough.
        let most = self.tameness.max(Pen::HABIT_MOST);
        self.tameness = (self.tameness + change).clamp(0., most);
    }

    /// Let hours pass that bring neither young nor milk nor eggs any nearer. Whatever is
    /// ready by now stays so.
    fn wait(&mut self, spell: &Spell) {
        if let Some(pregnancy) = &mut self.pregnancy {
            pregnancy.due += spell.hours;
        }
        spell.hold(&mut self.care.ready);
    }

    /// Let the wool grow for some hours in which the animal has lacked nothing. None grows on
    /// the ill and the dead.
    fn grow_wool(&mut self, spell: &Spell) {
        let healthy = self.plight == Plight::Free && !self.is_ill();
        if let Some(spell) = spell.since(self.care.shorn).filter(|_| healthy) {
            self.care.bald = (self.care.bald - spell.hours as f32).max(0.);
        }
    }

    /// End a pregnancy, and return the young beside their mother.
    fn give_birth(
        &mut self,
        def: &AnimalDef,
        rules: &Husbandry,
        now: f64,
        rng: &mut Rng,
    ) -> Vec<Self> {
        let Some(pregnancy) = self.pregnancy.take() else {
            return Vec::new();
        };
        self.care.nursing = now + rules.nursing_days * HOURS_PER_DAY;
        self.care.ready = now + Self::MILKING_HOURS;
        // The file of a world can tell anything.
        let count = pregnancy.litter.min(*rules.litter.end());
        let meal = rules.appetite * Pen::YOUNG_APPETITE;
        let father = pregnancy.father;
        let inbred = self.kin.is_close(&father.kin);
        let litter = (0..count).map(|_| {
            Self::builder()
                .kin(Kin {
                    own: rng.u64(..),
                    parents: Some([self.kin.own, father.kin.own]),
                })
                .inbred(inbred)
                .sex(if rng.bool() { Sex::Female } else { Sex::Male })
                .born(now)
                .hour(now)
                .generation(self.generation.saturating_add(1))
                .traits(Traits::mixed(
                    &self.traits,
                    &father.traits,
                    inbred,
                    rng,
                ))
                .weight(1.)
                .health(def.health)
                .tameness(self.tameness)
                .care(Care::builder().food(meal).water(meal).build())
                .pos(self.pos)
                .yaw(rng.f32() * std::f32::consts::TAU)
                .build()
        });
        litter.collect()
    }

    /// An udder is full again after so many hours.
    const MILKING_HOURS: f64 = 24.;

    /// Tell whether there is milk in her at this hour.
    pub fn has_milk(&self, def: &AnimalDef, now: f64) -> bool {
        let milk = def.husbandry.as_ref().and_then(|it| it.milk);
        milk.is_some()
            && !self.is_ill()
            && self.sex == Sex::Female
            && self.plight == Plight::Free
            && self.care.nursing > now
            && self.care.ready <= now
    }

    /// Tell whether somebody can shear it at this hour, who may lead it on a rope.
    pub fn can_shear(&self, def: &AnimalDef, now: f64, led: bool) -> bool {
        Self::is_owned(self.generation, led) && self.has_wool(def, now)
    }

    /// Tell whether shears get anything off it at this hour, whoever it belongs to.
    pub fn has_wool(&self, def: &AnimalDef, now: f64) -> bool {
        !self.is_ill()
            && self.plight == Plight::Free
            && self.wool_hours(def, now) == Some(0.)
    }

    /// Take the wool off, and tell how many pieces that makes. The next one grows sooner on an
    /// animal that also gives more.
    pub fn shear(&mut self, def: &AnimalDef, now: f64) -> u16 {
        let wool = def.husbandry.as_ref().and_then(|it| it.wool);
        let Some(wool) = wool.filter(|_| self.has_wool(def, now)) else {
            return 0;
        };
        // Nothing has less wool than the poorest in the wild, whatever its parents were.
        let output = self.traits.output.max(Traits::POOR);
        self.care.bald =
            wool.days * HOURS_PER_DAY as f32 * Traits::relief(output);
        self.care.shorn = now;
        let [least, most] = wool.count.map(f32::from);
        let share = (output - Traits::POOR) / (1. - Traits::POOR);
        #[expect(clippy::cast_sign_loss, reason = "no count is negative")]
        let count = (least + (most - least) * share).round() as u16;
        count
    }

    /// Empty the udder, and tell how many vessels that fills.
    pub fn milk(&mut self, def: &AnimalDef, now: f64) -> u16 {
        let milk = def.husbandry.as_ref().and_then(|it| it.milk);
        let Some(milk) = milk.filter(|_| self.has_milk(def, now)) else {
            return 0;
        };
        self.care.ready = now + Self::MILKING_HOURS;
        let share = self.weight * (0.5 + self.traits.output);
        #[expect(clippy::cast_sign_loss, reason = "no factor is negative")]
        let count = (f32::from(milk.count) * share).round() as u16;
        count.max(1)
    }
}
