//! What happens to animals behind a fence: they eat and drink out of the troughs, get fat or
//! lean, fall ill, give milk and eggs, and have young.
//!
//! Hours that nobody saw pass in the same steps as those that somebody did, only in longer
//! ones. Everything here is arithmetic, so a year is over in a moment.
use fastrand::Rng;
use glam::DVec3;
use typed_builder::TypedBuilder;

use crate::{
    AnimalDef, Care, Husbandry, Individual, Kin, Plight, Pregnancy, Sex, Sire,
    StoreKind, Traits,
};

/// A trough or a nest that the animals of a pen can reach.
#[derive(Debug, Clone, Copy, PartialEq, TypedBuilder)]
pub struct Store {
    pub kind: StoreKind,
    pub level: u8,
    /// The level of a full one.
    pub most: u8,
    /// Rain falls into it.
    #[builder(default)]
    pub open: bool,
}

/// The land that some animals share, and what its next hours make of it.
#[derive(Debug, Clone, TypedBuilder)]
pub struct Pen {
    #[builder(default)]
    pub stores: Vec<Store>,
    /// Somebody has put up a trough for food, even an empty one. Without any, animals look
    /// after themselves, whether they can get out or not.
    #[builder(default)]
    pub kept: bool,
    /// There is fresh water that nobody has to carry.
    #[builder(default)]
    pub pond: bool,
    /// How many of them find room under a roof.
    #[builder(default)]
    pub roof: usize,
    /// How many cells of grass there are.
    #[builder(default)]
    pub grass: usize,
    /// The cells of ground, on which a number of animals find room.
    pub floor: usize,
    /// The hours of birth of all animals of other herds that live here as well, and how many
    /// of theirs are unborn.
    #[builder(default)]
    pub others: Vec<f64>,
    #[builder(default)]
    pub unborn: usize,
    /// The males among them that belong to the same species, with the hour at which each of
    /// them has grown up and is around.
    #[builder(default)]
    pub sires: Vec<(f64, Sire)>,
    /// From when until when each animal of other herds was ill in here the last time.
    #[builder(default)]
    pub ill: Vec<(f64, f64)>,
    /// How much more can be left behind before the ground is foul.
    #[builder(default = usize::MAX)]
    pub clean: usize,
    /// Eggs without a nest, where they lie.
    #[builder(default)]
    pub loose: Vec<DVec3>,
    /// How many times somebody has left something behind.
    #[builder(default)]
    pub dung: u32,
    /// How many were born or hatched.
    #[builder(default)]
    pub born: u32,
}

/// Some hours that end now, and their weather.
#[derive(Debug, Clone, Copy, TypedBuilder)]
pub struct Spell {
    pub now: f64,
    pub hours: f64,
    /// Nothing grows from December to February.
    #[builder(default)]
    pub winter: bool,
    /// The temperature of the air in Celsius.
    #[builder(default = 10.)]
    pub temperature: f32,
    #[builder(default)]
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
        Some(store.kind.portions())
    }

    /// Let some hours pass for all of them together, so that nobody eats everything before
    /// the others get their turn. The young of these hours come at the end of the list.
    pub fn pass(
        &mut self,
        animals: &mut Vec<Individual>,
        def: &AnimalDef,
        spell: &Spell,
        rng: &mut Rng,
    ) {
        let rules = def.husbandry.as_ref();
        let Some(rules) = rules.filter(|_| self.kept) else {
            for own in animals {
                // On a rope between two herds nothing goes on in it, not even an illness.
                let whole = spell.since(own.hour);
                let Some(spell) = &spell.since(own.since()) else {
                    continue;
                };
                own.pass(def, spell.now, spell.season);
                own.get_used(-Self::HABIT, spell.hours);
                own.wait(whole.as_ref().unwrap_or(spell));
                // The open land is as good as any other place to get well.
                own.recover(spell);
                (own.care.crowded, own.care.foul) = (false, false);
            }
            return;
        };
        for store in &mut self.stores {
            if spell.rain && store.open && store.kind == StoreKind::Water {
                store.level = (store.level + 1).min(store.most);
            }
        }
        let grown = |own: &Individual| own.is_grown(def, spell.now);
        // The unborn have their place already, or many litters at once would be too many.
        let living = animals.iter().filter(|own| own.is_alive());
        let unborn = |own: &Individual| own.pregnancy.map_or(0, |it| it.litter);
        let mut heads: usize =
            living.map(|own| 1 + usize::from(unborn(own))).sum();
        // Whoever still has room can have a whole litter, up to the limit of the land.
        // That one keeps a place for everybody in other herds who is born by the end, or is
        // still unborn then. Until they are there, they crowd nobody.
        let there = self.others.iter().filter(|&&born| born <= spell.now);
        let there = there.count();
        let kept = self.others.len() + self.unborn;
        let limit = Self::CROWDED.saturating_sub(kept);
        let room = self.room().saturating_sub(there).min(limit);
        let mut fathers = Vec::new();
        if heads < room {
            let free = animals.iter().filter(|own| own.plight == Plight::Free);
            // Whoever was in a trap at that time is no father.
            let males = free
                .filter(|own| own.sex == Sex::Male && grown(own))
                .filter(|own| own.care.joined < spell.now);
            fathers.extend(males.map(Sire::from));
            let sires =
                self.sires.iter().filter(|(since, _)| *since < spell.now);
            fathers.extend(sires.map(|&(_, sire)| sire));
        }
        // Whoever comes only later is no danger to those who are here now.
        let here =
            |own: &&Individual| own.is_alive() && own.since() < spell.now;
        let living = animals.iter().filter(here);
        let around = living.clone().count() + there;
        // From when until when each of the ill ones is around.
        let own = living.filter(|own| own.is_ill());
        let own = own.map(|own| (own.since(), f64::INFINITY));
        let ill: Vec<_> = own.chain(self.ill.iter().copied()).collect();
        let mut young = Vec::new();
        for own in &mut *animals {
            if own.plight != Plight::Free {
                // Whoever sits in a trap has nothing to eat, but it is not for long.
                own.pass(def, spell.now, own.weight);
                continue;
            }
            // Whoever has just come out of a trap has its time in there behind it.
            let whole = spell.since(own.hour);
            let Some(spell) = &spell.since(own.since()) else {
                continue;
            };
            let ill = spell.contacts(&ill);
            // Whoever gets well in these hours is still ill for all of them.
            let healthy = !own.is_ill();
            let fed = self.feed(own, def, spell, around);
            own.care.crowded = around > self.room();
            own.care.foul = self.is_foul();
            let fine =
                healthy && !self.ail(own, spell, (around, ill), rng) && fed;
            if own.sex == Sex::Male || !grown(own) {
                continue;
            }
            if !fine {
                own.wait(whole.as_ref().unwrap_or(spell));
                continue;
            }
            self.produce(own, rules, spell);
            if let Some(pregnancy) = &own.pregnancy {
                if spell.now >= pregnancy.due {
                    let litter = own.give_birth(def, rules, spell.now, rng);
                    young.extend(litter);
                }
                continue;
            }
            let ready = own.weight >= Self::THIN
                && own.care.reserve >= rules.breeds_after
                && own.care.nursing <= spell.now
                && heads < room;
            if ready && let Some(father) = rng.choice(&fathers) {
                let Some(litter) = self.litter(rules, limit - heads, rng)
                else {
                    continue;
                };
                heads += usize::from(litter);
                own.care.reserve = 0.;
                own.pregnancy = Some(Pregnancy {
                    due: spell.now + rules.gestation_days * 24.,
                    father: *father,
                    litter,
                });
            }
        }
        self.born += young.len() as u32;
        animals.extend(young);
    }

    /// Let one animal eat, drink and get fat or lean beside all those around. Tell whether
    /// it lacks nothing.
    ///
    /// A whole level goes inside at once, and lasts for as long as the appetite of each
    /// coming hour allows.
    fn feed(
        &mut self,
        own: &mut Individual,
        def: &AnimalDef,
        spell: &Spell,
        around: usize,
    ) -> bool {
        let Some(rules) = &def.husbandry else {
            return false;
        };
        let grown = own.is_grown(def, spell.now);
        let pasture = self.grass >= around * Self::PASTURE_EACH;
        let grazes = rules.grazes && pasture && !spell.winter;
        let days = (spell.hours / 24.) as f32;
        let mut thirst = rules.appetite * days;
        if !grown {
            thirst *= Self::YOUNG_APPETITE;
        }
        let hunger = if grazes {
            thirst * Self::GRAZING
        } else {
            thirst
        };
        let care = &mut own.care;
        while care.food < hunger {
            // What it likes best comes first, so that grass eaters leave the grain alone.
            let mut feeds = rules.feeds.iter();
            let Some(portions) = feeds.find_map(|&kind| self.take(kind)) else {
                break;
            };
            care.food += portions;
            // What she eats before she can have young again does not count.
            if own.pregnancy.is_none() && care.nursing <= spell.now {
                care.reserve += portions;
            }
            self.dung += 1;
        }
        if self.pond {
            care.water = care.water.max(2. * thirst);
        }
        while care.water < thirst {
            let Some(portions) = self.take(StoreKind::Water) else {
                break;
            };
            care.water += portions;
        }
        let fed = care.food >= hunger;
        let watered = care.water >= thirst;
        care.food = (care.food - hunger).max(0.);
        care.water = (care.water - thirst).max(0.);
        let freezes = self.roof < around && spell.freezes(own);
        let weight = match (fed && !own.is_ill(), freezes) {
            (true, false) => 1.,
            (true, true) => Self::FREEZING,
            (false, _) => Individual::LEAN,
        };
        // Nobody gets well with an empty stomach.
        if fed && watered && !self.is_foul() && around <= self.room() {
            own.recover(spell);
        }
        own.pass(def, spell.now, weight);
        let habit = if fed { Self::HABIT } else { -Self::HABIT };
        own.get_used(habit, spell.hours);
        fed && !freezes && watered
    }

    /// Tell whether nobody has cleaned up in here for long.
    fn is_foul(&self) -> bool {
        self.dung as usize >= self.clean
    }

    /// Let a healthy animal catch something from the place or its neighbours, of whom so many
    /// are around and so many of those ill for all of the time. Tell whether it did. Nobody
    /// ever dies of it.
    fn ail(
        &self,
        own: &mut Individual,
        spell: &Spell,
        (around, ill): (usize, f64),
        rng: &mut Rng,
    ) -> bool {
        // The risk begins where the room ends, and that is no whole number of animals.
        let needed = (around * Self::CELLS_EACH) as f32;
        let crowd = needed / self.floor.max(1) as f32 - 1.;
        let mut risk = Self::CROWD_RISK * crowd.clamp(0., 1.)
            + Self::CONTACT_RISK * ill as f32;
        if own.care.foul {
            risk += Self::FOUL_RISK;
        }
        risk *= Traits::relief(own.traits.resistance);
        if own.inbred {
            risk *= Self::INBRED_RISK;
        }
        // A long step has the same chance as the short ones that it stands for.
        let spared = (1. - f64::from(risk.min(1.))).powf(spell.hours / 24.);
        if rng.f64() < spared {
            return false;
        }
        own.care.illness = Self::ILLNESS_DAYS;
        own.care.ailing = spell.now;
        true
    }

    /// Let a grown female work on her next egg or fill her udder.
    fn produce(
        &mut self,
        own: &mut Individual,
        rules: &Husbandry,
        spell: &Spell,
    ) {
        let care = &mut own.care;
        if own.weight < Self::THIN {
            spell.hold(&mut care.ready);
            return;
        }
        let Some(laying) = rules.laying.filter(|_| own.pregnancy.is_none())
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
            let nest = self
                .stores
                .iter_mut()
                .find(|it| it.kind == StoreKind::Eggs && it.level < it.most);
            match nest {
                Some(nest) => nest.level += 1,
                None => self.loose.push(own.pos),
            }
        }
    }

    /// Settle how many young there will be, if there is room for a whole litter. A hen needs
    /// so many eggs in one nest.
    fn litter(
        &mut self,
        rules: &Husbandry,
        room: usize,
        rng: &mut Rng,
    ) -> Option<u8> {
        let least = *rules.litter.start();
        let most = usize::from(*rules.litter.end()).min(room) as u8;
        if most < least {
            return None;
        }
        if rules.laying.is_none() {
            return Some(rng.u8(least..=most));
        }
        // She takes all eggs of a nest, or looks for another one.
        let brood = |level: u8| level.min(*rules.litter.end());
        let nest = self.stores.iter_mut().find(|it| {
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
    /// Get a little better in some hours of good care.
    fn recover(&mut self, spell: &Spell) {
        if self.is_ill() {
            let days = (spell.hours / 24.) as f32;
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
        let change = daily * pace * (hours / 24.) as f32;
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
        self.care.nursing = now + rules.nursing_days * 24.;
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
