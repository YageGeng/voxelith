//! Keep animals through the seasons, without any terrain around them.
use fastrand::Rng;
use glam::DVec3;
use typed_builder::TypedBuilder;
use voxelith_core::{
    AnimalDef, Content, Individual, Kin, Neighbour, Outcome, Pen, Plight,
    Pregnancy, Sex, Sire, Spell, Store, StoreKind, Traits,
};

use super::Shipped;

/// A pen with the shipped species, and the hour that it has got to.
#[derive(TypedBuilder)]
struct Farm {
    content: Content,
    pen: Pen,
    /// Everything that has come out of the pen so far.
    #[builder(default)]
    out: Outcome,
    now: f64,
    winter: bool,
    /// The temperature of the air in Celsius.
    air: f32,
    rng: Rng,
}

impl Farm {
    /// Describe an animal that is neither good nor bad at anything.
    fn average() -> Traits {
        Traits::builder()
            .output(0.5)
            .growth(0.5)
            .temper(0.5)
            .hardiness(0.5)
            .resistance(0.5)
            .build()
    }

    /// Build a pen beside a pond, with any number of full troughs.
    fn new(stores: &[(StoreKind, u8)]) -> Self {
        let content = Shipped::content();
        let stores = stores.iter().map(|&(kind, level)| {
            let most = if kind == StoreKind::Eggs { 5 } else { 8 };
            // The stores of wood hold the least.
            let known = content.blocks.iter();
            let portions = known
                .filter_map(|(id, _)| content.stables.stock(id))
                .filter(|it| it.kind == kind)
                .map(|it| it.portions)
                .reduce(f32::min)
                .expect("store");
            let store = Store::builder().kind(kind).level(level).most(most);
            store.portions(portions).open(false).build()
        });
        let pen = Pen::builder()
            .stores(stores.collect::<Vec<_>>())
            .kept(true)
            .pond(true)
            .roof(0)
            .pasture(0)
            .floor(256)
            .others(Vec::new());
        Self::builder()
            .content(content)
            .pen(pen.build())
            .now(1000.)
            .winter(false)
            .air(10.)
            .rng(Rng::with_seed(3))
            .build()
    }

    /// Look up a shipped species.
    fn def(&self, code: &str) -> AnimalDef {
        let animals = &self.content.animals;
        let id = animals.id(&format!("base:{code}")).expect(code);
        animals.def(id).expect(code).clone()
    }

    /// Take some grown animals out of the wild, the first of them a male.
    fn flock(&mut self, def: &AnimalDef, heads: usize) -> Vec<Individual> {
        let mut flock = Vec::new();
        for i in 0..heads {
            let mut own = Individual::wild(
                def,
                DVec3::new(0., 40., 0.),
                self.now,
                1.,
                &mut self.rng,
            );
            own.sex = if i == 0 { Sex::Male } else { Sex::Female };
            own.born = self.now - 5000.;
            own.weight = 1.;
            // Only the output differs, because most tests count on the average of the rest.
            let output = own.traits.output;
            own.traits = Self::average();
            own.traits.output = output;
            flock.push(own);
        }
        flock
    }

    /// Let some days pass in steps of so many hours.
    fn pass(
        &mut self,
        flock: &mut Vec<Individual>,
        def: &AnimalDef,
        days: f64,
        step: f64,
    ) {
        let end = self.now + days * 24.;
        while self.now < end {
            self.now += step;
            let spell = Spell::builder()
                .now(self.now)
                .hours(step)
                .winter(self.winter)
                .temperature(self.air)
                .rain(false)
                .season(0.8)
                .build();
            self.out += self.pen.pass(flock, def, &spell, &mut self.rng);
        }
    }

    /// Describe a grown animal of another herd that has been here since some hour.
    fn neighbour(born: f64) -> Neighbour {
        let own = Neighbour::builder().born(born).unborn(0);
        own.ill((0., 0.)).build()
    }

    /// Add up the portions in all troughs of a kind.
    fn left(&self, kind: StoreKind) -> f32 {
        let stores = self.pen.stores.iter().filter(|it| it.kind == kind);
        stores.map(|it| f32::from(it.level) * it.portions).sum()
    }
}

/// Ten chickens, four pigs and four sheep eat about 810 portions in a winter, as designed,
/// whether somebody looks after them every hour or only comes back in spring.
#[test]
fn a_winter_takes_as_much_fodder_as_planned() {
    for step in [1., 6.] {
        let mut eaten = 0.;
        for (code, heads, planned) in
            [("chicken", 10, 270.), ("pig", 4, 324.), ("sheep", 4, 216.)]
        {
            let kind = if code == "sheep" {
                StoreKind::Hay
            } else {
                StoreKind::Mash
            };
            let mut farm = Farm::new(&[(kind, 8); 12]);
            farm.winter = true;
            // Pasture is of no use in winter.
            farm.pen.pasture = usize::MAX;
            // Without a father there are no more mouths by the end.
            let def = farm.def(code);
            let mut flock = farm.flock(&def, heads);
            flock[0].sex = Sex::Female;
            let full = farm.left(kind);
            farm.pass(&mut flock, &def, 27., step);
            assert_eq!(flock.len(), heads);
            assert!(flock.iter().all(|own| own.weight > 0.99), "{code}");
            // What is still inside of them counts for the spring.
            let inside: f32 = flock.iter().map(|own| own.care.food).sum();
            let spent = full - farm.left(kind) - inside;
            assert!((spent - planned).abs() < 0.5, "{code}: {spent}");
            eaten += spent;
        }
        assert!((eaten - 810.).abs() < 1., "{eaten} by steps of {step}");
    }
}

/// What the handbook tells people to store is enough for that winter, to the last layer.
#[test]
fn the_stores_of_the_handbook_last_for_a_winter() {
    for (code, heads, kind, layers) in [
        ("chicken", 10, StoreKind::Mash, 40),
        ("pig", 4, StoreKind::Mash, 44),
        ("sheep", 4, StoreKind::Hay, 28),
    ] {
        let mut farm = Farm::new(&vec![(kind, 1); layers]);
        farm.winter = true;
        let def = farm.def(code);
        let mut flock = farm.flock(&def, heads);
        flock[0].sex = Sex::Female;
        farm.pass(&mut flock, &def, 27., 1.);
        assert!(flock.iter().all(|own| own.weight > 0.99), "{code}");
        assert_eq!(farm.left(kind), 0., "{code}");
    }
}

/// Somebody who gets out of a trap does not eat for the time in there.
#[test]
fn time_in_a_trap_is_over_for_good() {
    let mut farm = Farm::new(&[(StoreKind::Mash, 8), (StoreKind::Eggs, 0)]);
    let def = farm.def("chicken");
    let mut flock = farm.flock(&def, 1);
    flock[0].hour = farm.now + 48.;
    farm.pass(&mut flock, &def, 2., 6.);
    assert_eq!(farm.pen.stores[0].level, 8);
    farm.pass(&mut flock, &def, 1., 6.);
    assert_eq!(farm.pen.stores[0].level, 7);
}

/// While the grass grows, pasture saves half of the fodder.
#[test]
fn grass_saves_half_of_the_fodder() {
    let spent = |winter, pasture| {
        let mut farm = Farm::new(&[(StoreKind::Hay, 8); 8]);
        farm.winter = winter;
        farm.pen.pasture = if pasture { usize::MAX } else { 0 };
        let def = farm.def("cow");
        let mut herd = farm.flock(&def, 2);
        herd[0].sex = Sex::Female;
        let full = farm.left(StoreKind::Hay);
        farm.pass(&mut herd, &def, 20., 1.);
        let inside: f32 = herd.iter().map(|own| own.care.food).sum();
        (full - farm.left(StoreKind::Hay) - inside).round()
    };
    assert_eq!(spent(true, true), 160.);
    assert_eq!(spent(false, false), 160.);
    assert_eq!(spent(false, true), 80.);
}

/// Hunger makes thin and stops everything else, but it never kills. Food brings it back.
#[test]
fn hunger_stops_the_farm_but_kills_nobody() {
    let mut farm = Farm::new(&[(StoreKind::Mash, 8), (StoreKind::Eggs, 0)]);
    let def = farm.def("chicken");
    let mut flock = farm.flock(&def, 4);
    flock[0].sex = Sex::Female;
    farm.pass(&mut flock, &def, 6., 1.);
    let laid = farm.pen.stores[1].level;
    assert!(laid > 0);
    farm.pen.stores[0].level = 0;
    farm.pass(&mut flock, &def, 100., 6.);
    assert_eq!(flock.len(), 4);
    for own in &flock {
        assert!(own.is_alive() && own.health >= def.health);
        assert!((own.weight - Individual::LEAN).abs() < 0.01);
        assert_eq!(own.tameness, 0.);
    }
    // They still had something inside when the trough ran out.
    let more = farm.pen.stores[1].level - laid;
    farm.pen.stores[1].level = 0;
    farm.out.loose.clear();
    farm.pass(&mut flock, &def, 30., 1.);
    assert_eq!(farm.pen.stores[1].level, 0, "after {more} more");
    farm.pen.stores[0].level = 8;
    farm.pass(&mut flock, &def, 16., 1.);
    assert!(flock.iter().all(|own| own.weight > 0.9));
    assert!(farm.pen.stores[1].level > 0);
}

/// Every litter is one generation above its mother, comes after the time of its species and
/// takes after both parents. A mother gives milk once a day until it is over.
#[test]
fn young_come_in_time_and_one_generation_up() {
    for (code, days) in [("sheep", 12.), ("goat", 12.), ("cow", 14.)] {
        let mut farm = Farm::new(&[(StoreKind::Hay, 8); 14]);
        let def = farm.def(code);
        let rules = def.husbandry.clone().expect("a farm animal");
        let mut herd = farm.flock(&def, 2);
        herd[0].generation = 7;
        herd[1].generation = 2;
        let start = loop {
            farm.pass(&mut herd, &def, 1. / 24., 1.);
            if herd[1].pregnancy.is_some() {
                break farm.now;
            }
            assert!(farm.now < 2000., "{code} never conceives");
        };
        assert!(!herd[1].has_milk(&def, farm.now));
        while herd.len() == 2 {
            farm.pass(&mut herd, &def, 1. / 24., 1.);
        }
        assert!((farm.now - start - days * 24.).abs() <= 1., "{code}");
        assert!(rules.litter.contains(&(herd.len() as u8 - 2)));
        let [father, mother] = [herd[0].traits, herd[1].traits];
        for young in &herd[2..] {
            assert_eq!(young.generation, 3);
            assert!(!young.is_grown(&def, farm.now));
            assert!(young.is_valid());
            let mean = f32::midpoint(father.output, mother.output);
            assert!((young.traits.output - mean).abs() <= 0.1);
        }
        // One udder a day, however often somebody tries.
        let mut milkings = 0;
        let mut bowls = 0;
        let birth = farm.now;
        while farm.now < birth + 60. * 24. && herd[1].care.nursing > farm.now {
            farm.pass(&mut herd, &def, 1. / 24., 1.);
            let now = farm.now;
            let got = herd[1].milk(&def, now);
            assert!(got == 0 || herd[1].milk(&def, now) == 0);
            milkings += u32::from(got > 0);
            bowls += u32::from(got);
        }
        assert!(
            (rules.nursing_days - 2. ..=rules.nursing_days)
                .contains(&f64::from(milkings)),
            "{code}: {milkings}"
        );
        let count = f32::from(rules.milk.expect("milk").count);
        let mean = bowls as f32 / milkings as f32;
        assert!((count * 0.7..=count * 1.4).contains(&mean), "{code} {mean}");
        // The calf has grown up after its time, not before, give or take its traits.
        let mature = f64::from(def.mature_days) * 24.;
        let grown = herd[2].grown_at(&def);
        assert!((grown - birth - mature).abs() <= mature * 0.1 + 1e-6);
        assert!(!herd[2].is_grown(&def, grown - 1.));
        assert!(herd[2].is_grown(&def, grown));
    }
}

/// Generations add up from mother to daughter, and with them the trust in people.
#[test]
fn each_generation_trusts_people_more() {
    let mut farm = Farm::new(&[(StoreKind::Mash, 8), (StoreKind::Eggs, 0)]);
    let def = farm.def("chicken");
    let mut flock = farm.flock(&def, 5);
    let mut trust = flock[1].trust();
    for generation in 1..=10 {
        while !flock.iter().any(|own| own.generation == generation) {
            farm.pen.stores[0].level = 8;
            farm.pass(&mut flock, &def, 1., 6.);
            assert!(farm.now < 40_000., "no generation {generation}");
        }
        // Go on with one brood of this generation and a fresh father.
        flock.retain(|own| own.generation == generation);
        while !flock.iter().all(|own| own.is_grown(&def, farm.now)) {
            farm.pen.stores[0].level = 8;
            farm.pass(&mut flock, &def, 1., 6.);
        }
        let father = farm.flock(&def, 1);
        flock[0].sex = Sex::Female;
        flock.extend(father);
        assert!(flock[0].trust() > trust, "{generation}");
        trust = flock[0].trust();
        let kicks = [0.2, 0.1].get(usize::from(generation) - 1);
        let calm = 1.5 - flock[0].traits.temper;
        assert_eq!(flock[0].kicks(), kicks.copied().unwrap_or(0.) * calm);
    }
    assert_eq!(trust, 1.);
}

/// Hens brood only with a rooster and three eggs in a nest, and take those eggs.
#[test]
fn hens_need_a_nest_and_a_rooster() {
    for (rooster, nest, broods) in
        [(true, 5, true), (false, 5, false), (true, 2, false)]
    {
        let mut farm = Farm::new(&[(StoreKind::Mash, 8), (StoreKind::Eggs, 0)]);
        farm.pen.stores[1].most = nest;
        let def = farm.def("chicken");
        let mut flock = farm.flock(&def, 4);
        if !rooster {
            flock[0].sex = Sex::Female;
        }
        farm.pass(&mut flock, &def, 14., 1.);
        assert_eq!(flock.len() > 4, broods, "{rooster} {nest}");
        assert_eq!(farm.out.born > 0, broods);
        // Whatever finds no room in the nest lies around.
        assert_eq!(farm.out.loose.is_empty(), broods, "{rooster} {nest}");
    }
}

/// Frost takes weight, eggs and milk from animals without a roof, and rain fills what is
/// open to the sky.
#[test]
fn a_roof_helps_against_the_frost() {
    let weight = |roofed| {
        let hay = [(StoreKind::Hay, 8); 4];
        // The lake is frozen by then.
        let mut farm =
            Farm::new(&[&hay[..], &[(StoreKind::Water, 8)]].concat());
        farm.air = -6.;
        farm.pen.roof = if roofed { usize::MAX } else { 0 };
        let def = farm.def("goat");
        let mut herd = farm.flock(&def, 3);
        farm.pass(&mut herd, &def, 24., 6.);
        (
            herd[1].weight,
            herd[1].pregnancy.is_some() || herd.len() > 3,
        )
    };
    let (outside, young) = weight(false);
    assert!((0.79..0.82).contains(&outside) && !young, "{outside}");
    let (inside, young) = weight(true);
    assert!(inside > 0.99 && young, "{inside}");
}

/// Without water nobody gets thin, but there is nothing to take from them.
#[test]
fn thirst_stops_the_eggs() {
    let mut farm = Farm::new(&[
        (StoreKind::Mash, 8),
        (StoreKind::Eggs, 0),
        (StoreKind::Water, 1),
    ]);
    farm.pen.pond = false;
    let def = farm.def("chicken");
    let mut flock = farm.flock(&def, 1);
    flock[0].sex = Sex::Female;
    // One level is enough for sixteen days.
    farm.pass(&mut flock, &def, 17., 1.);
    let laid = farm.pen.stores[1].level + farm.out.loose.len() as u8;
    assert!((8..=15).contains(&laid), "{laid}");
    farm.pass(&mut flock, &def, 8., 1.);
    let after = farm.pen.stores[1].level + farm.out.loose.len() as u8;
    assert_eq!(after, laid);
    assert!(flock[0].weight > 0.99);
    farm.pen.stores[2].open = true;
    let spell = Spell::builder()
        .now(farm.now + 1.)
        .hours(1.)
        .winter(false)
        .temperature(10.)
        .rain(true)
        .season(0.8);
    farm.pen
        .pass(&mut flock, &def, &spell.build(), &mut farm.rng);
    assert!(flock[0].care.water > 0.);
}

/// Crowded animals have no young, and nobody in a trap eats.
#[test]
fn crowds_and_traps_have_no_young() {
    let mut farm = Farm::new(&[(StoreKind::Hay, 8); 4]);
    farm.pen.floor = 12;
    let def = farm.def("sheep");
    let mut herd = farm.flock(&def, 3);
    farm.pass(&mut herd, &def, 30., 6.);
    assert_eq!(herd.len(), 3);
    let trap = voxelith_core::BlockPos(glam::IVec3::ZERO);
    let until = f64::MAX;
    herd[1].plight = Plight::Trapped { trap, until };
    let fed = herd[1].care.food;
    farm.pass(&mut herd, &def, 10., 6.);
    assert_eq!(herd[1].care.food, fed);
}

/// Whatever an animal has inside lasts only as long as its appetite allows: no longer once
/// the grass is gone or once it has grown up.
#[test]
fn a_full_belly_follows_the_appetite() {
    let days = |winter, pasture| {
        let mut farm = Farm::new(&[(StoreKind::Hay, 1)]);
        farm.pen.pasture = if pasture { usize::MAX } else { 0 };
        let def = farm.def("cow");
        let mut herd = farm.flock(&def, 1);
        farm.pass(&mut herd, &def, 1. / 24., 1.);
        farm.winter = winter;
        let mut hours = 1.;
        while herd[0].care.food > 0. {
            farm.pass(&mut herd, &def, 1. / 24., 1.);
            hours += 1.;
        }
        hours / 24.
    };
    let near = |days: f64, expected: f64| (days - expected).abs() < 0.1;
    assert!(near(days(false, true), 4.));
    assert!(near(days(true, true), 2.) && near(days(false, false), 2.));
}

/// Nothing goes on without a trough: no birth, and no more than the milk of that day.
#[test]
fn nothing_comes_from_animals_without_a_trough() {
    let mut farm = Farm::new(&[(StoreKind::Hay, 8); 8]);
    let def = farm.def("goat");
    let mut herd = farm.flock(&def, 2);
    while herd.len() == 2 {
        farm.pass(&mut herd, &def, 1. / 24., 1.);
    }
    herd.truncate(2);
    herd[1].pregnancy = Some(Pregnancy {
        due: farm.now + 24.,
        father: Sire::from(&herd[0]),
        litter: 1,
    });
    farm.pen.kept = false;
    let mut milkings = 0;
    for _ in 0..10 {
        farm.pass(&mut herd, &def, 1., 6.);
        milkings += usize::from(herd[1].milk(&def, farm.now) > 0);
    }
    assert!(milkings <= 1, "{milkings}");
    assert_eq!(herd.len(), 2);
    farm.pen.kept = true;
    farm.pass(&mut herd, &def, 2., 1.);
    assert_eq!(herd.len(), 3);
}

/// The land never holds more than its limit, whoever is unborn and whatever herd the others
/// belong to. A male of another herd is as good as an own one.
#[test]
fn the_unborn_and_the_neighbours_count() {
    for others in [0, 25] {
        let mut farm = Farm::new(&[(StoreKind::Mash, 8); 30]);
        farm.pen.others = vec![Farm::neighbour(0.); others];
        let def = farm.def("pig");
        let mut herd = farm.flock(&def, 6);
        let boar = herd.remove(0);
        // He grows up on the tenth day.
        let mut father = Farm::neighbour(0.);
        father.sire = Some((farm.now + 240., Sire::from(&boar)));
        farm.pen.others.push(father);
        for _ in 0..40 {
            farm.pen.stores.iter_mut().for_each(|it| it.level = 8);
            farm.pass(&mut herd, &def, 1., 6.);
            assert!(herd.len() + others < Pen::CROWDED, "{}", herd.len());
            let expects = herd.iter().any(|own| own.pregnancy.is_some());
            assert!(!expects || farm.now >= 1240.);
        }
        assert_eq!(herd.len() > 5, others == 0, "{}", herd.len());
    }
    // Nobody can father young in a herd of females alone.
    let mut farm = Farm::new(&[(StoreKind::Mash, 8); 30]);
    let def = farm.def("pig");
    let mut herd = farm.flock(&def, 6);
    herd.remove(0);
    farm.pass(&mut herd, &def, 40., 6.);
    assert!(herd.iter().all(|own| own.pregnancy.is_none()));
}

/// Only a trough for food makes a pen. Behind a fence with nothing but water, animals live
/// like those outside.
#[test]
fn stocks_tell_what_a_block_is_good_for() {
    let farm = Farm::new(&[]);
    let Content {
        blocks, stables, ..
    } = &farm.content;
    let id = |code: &str| blocks.id(&format!("base:{code}")).expect(code);
    for (code, stock, manger) in [
        ("trough", None, true),
        ("trough-hay-8", Some((StoreKind::Hay, 8, 8, 8.)), true),
        ("trough-mash-1", Some((StoreKind::Mash, 1, 8, 8.)), true),
        ("water-trough", Some((StoreKind::Water, 0, 4, 16.)), false),
        ("nest-box-2", Some((StoreKind::Eggs, 2, 5, 1.)), false),
        ("dung", None, false),
        ("quern", None, false),
    ] {
        let found = stables.stock(id(code));
        let found = found.map(|it| (it.kind, it.level, it.most, it.portions));
        assert_eq!(found, stock, "{code}");
        assert_eq!(stables.is_manger(id(code)), manger, "{code}");
    }
}

/// Whoever eats both leaves the grain to those who need it.
#[test]
fn grass_eaters_take_the_hay_first() {
    let mut farm = Farm::new(&[(StoreKind::Mash, 8), (StoreKind::Hay, 2)]);
    let def = farm.def("sheep");
    let mut flock = farm.flock(&def, 1);
    farm.pass(&mut flock, &def, 7., 1.);
    assert_eq!(farm.left(StoreKind::Hay), 0.);
    assert_eq!(farm.left(StoreKind::Mash), 64.);
    farm.pass(&mut flock, &def, 3., 1.);
    assert!(farm.left(StoreKind::Mash) < 64.);
}

/// A rooster in a trap is nobody's father, and the young of another herd need no roof before
/// they are born.
#[test]
fn neighbours_count_only_while_they_are_there() {
    let mut farm = Farm::new(&[(StoreKind::Mash, 8), (StoreKind::Eggs, 5)]);
    let def = farm.def("chicken");
    let mut flock = farm.flock(&def, 2);
    flock[1].care.reserve = 99.;
    // He sits in there for two more days.
    let trap = voxelith_core::BlockPos(glam::IVec3::ZERO);
    let until = farm.now + 48.;
    flock[0].plight = Plight::Trapped { trap, until };
    flock[0].get_out(&def, farm.now + 500., 1.);
    farm.pass(&mut flock, &def, 2., 6.);
    assert!(flock[1].pregnancy.is_none());
    farm.pass(&mut flock, &def, 1., 6.);
    assert!(flock[1].pregnancy.is_some());
    let mut farm = Farm::new(&[(StoreKind::Hay, 8); 2]);
    let def = farm.def("goat");
    let mut herd = farm.flock(&def, 1);
    farm.air = -6.;
    farm.pen.roof = 1;
    farm.pen.others = vec![Farm::neighbour(farm.now + 48.)];
    farm.pass(&mut herd, &def, 1.5, 6.);
    assert!(herd[0].weight > 0.99);
    farm.pass(&mut herd, &def, 4., 6.);
    assert!(herd[0].weight < 0.99);
}

/// Young of another herd that will be born later crowd nobody today.
#[test]
fn unborn_neighbours_leave_room_until_their_birth() {
    let conceives = |born: f64| {
        let mut farm = Farm::new(&[(StoreKind::Hay, 8); 4]);
        farm.pen.floor = 24;
        let mut mother = Farm::neighbour(farm.now + born);
        mother.unborn = 1;
        farm.pen.others = vec![mother; 4];
        let def = farm.def("goat");
        let mut herd = farm.flock(&def, 2);
        herd[1].care.reserve = 99.;
        farm.pass(&mut herd, &def, 1., 6.);
        herd[1].pregnancy.is_some()
    };
    assert!(conceives(96.) && !conceives(-96.));
}

/// Whoever keeps too many in too little room gets ill animals, which give nothing and lose
/// weight, but none of them ever dies. On their own in a good place they are soon well again.
#[test]
fn crowds_fall_ill_and_recover_apart() {
    for step in [1., 6.] {
        let mut farm = Farm::new(&[(StoreKind::Mash, 8), (StoreKind::Eggs, 0)]);
        let def = farm.def("chicken");
        let mut flock = farm.flock(&def, 12);
        flock[0].sex = Sex::Female;
        farm.pen.floor = 24;
        let fill = |farm: &mut Farm, flock: &mut Vec<_>, days: usize| {
            for _ in 0..days {
                farm.pen.stores[0].level = 8;
                farm.pass(flock, &def, 1., step);
            }
        };
        fill(&mut farm, &mut flock, 40);
        let ill = flock.iter().filter(|own| own.is_ill()).count();
        assert!(ill >= 10, "{ill} of 12 by steps of {step}");
        assert_eq!(flock.len(), 12);
        for own in &flock {
            assert!(own.is_alive() && own.health >= def.health);
            assert!(own.care.crowded && !own.care.foul);
        }
        // Whoever is ill lays no eggs, however full the trough is.
        flock.retain(Individual::is_ill);
        assert!(flock.iter().any(|own| own.weight < 0.7));
        farm.pen.stores[1].level = 0;
        fill(&mut farm, &mut flock, 5);
        assert_eq!(farm.pen.stores[1].level, 0);
        assert!(farm.out.loose.len() < 12 * 40);
        // Two of them alone get well within some days, and fat again a little later.
        flock.truncate(2);
        fill(&mut farm, &mut flock, 4);
        assert!(!flock.iter().any(Individual::is_ill), "steps of {step}");
        assert!(!flock[0].care.crowded);
        fill(&mut farm, &mut flock, 16);
        assert!(flock.iter().all(|own| own.weight > 0.85));
        assert!(farm.pen.stores[1].level > 0);
    }
}

/// Foul ground and ill neighbours are a danger as well, and a clean pen with room for all is
/// none at all. Resistance halves the risk at best, and close relatives double it.
#[test]
fn illness_has_its_reasons() {
    // Counts how many of many animals fall ill within a day, each on its own.
    let risk = |change: &dyn Fn(&mut Pen), own: fn(&mut Individual)| {
        let mut farm = Farm::new(&[(StoreKind::Hay, 1)]);
        let def = farm.def("sheep");
        let mut sheep = farm.flock(&def, 1);
        sheep[0].care.food = 50.;
        own(&mut sheep[0]);
        farm.pen.floor = 4;
        change(&mut farm.pen);
        let count = 4000;
        let ill = (0..count).filter(|_| {
            let mut herd = sheep.clone();
            farm.pass(&mut herd, &def, 1., 6.);
            farm.now -= 24.;
            herd[0].is_ill()
        });
        ill.count() as f32 / count as f32
    };
    let near = |got: f32, wanted: f32| (got - wanted).abs() < 0.015;
    let nothing: fn(&mut Individual) = |_| {};
    assert_eq!(risk(&|_| {}, nothing), 0.);
    let crowd: fn(&mut Pen) = |pen| pen.others = vec![Farm::neighbour(0.)];
    assert!(near(risk(&crowd, nothing), Pen::CROWD_RISK));
    assert!(near(
        risk(&|pen| pen.clean = Some(0), nothing),
        Pen::FOUL_RISK
    ));
    // They are somewhere else by now, so that they crowd nobody.
    let ill = |pen: &mut Pen, times: &[(f64, f64)]| {
        let others = times.iter().map(|&ill| Neighbour {
            ill,
            ..Farm::neighbour(f64::MAX)
        });
        pen.others = others.collect();
    };
    let contact = risk(&|pen| ill(pen, &[(0., f64::MAX); 9]), nothing);
    assert!(near(contact, 3. * Pen::CONTACT_RISK), "{contact}");
    // Six of them for half of the day are as bad as three.
    let half = risk(&|pen| ill(pen, &[(0., 1012.); 6]), nothing);
    assert!(near(half, 1.5 * Pen::CONTACT_RISK), "{half}");
    // Nobody catches what others have only been ill with later or before.
    assert_eq!(risk(&|pen| ill(pen, &[(1e9, 2e9), (0., 1.)]), nothing), 0.);
    // A yard for one and three quarters is not twice as full as it may be with two in it.
    let tight = |pen: &mut Pen| {
        (pen.floor, pen.others) = (7, vec![Farm::neighbour(0.)]);
    };
    let tight = risk(&tight, nothing);
    assert!(near(tight, Pen::CROWD_RISK / 7.), "{tight}");
    let strong = risk(&crowd, |own| own.traits.resistance = 1.);
    assert!(near(strong, Pen::CROWD_RISK / 2.), "{strong}");
    let inbred = risk(&crowd, |own| own.inbred = true);
    assert!(near(inbred, Pen::CROWD_RISK * 2.), "{inbred}");
}

/// Dung that nobody removes makes the ground foul in the end, also while nobody is there.
#[test]
fn dung_piles_up_until_the_ground_is_foul() {
    let mut farm = Farm::new(&[(StoreKind::Hay, 8); 4]);
    farm.pen.clean = Some(3);
    let def = farm.def("cow");
    let mut herd = farm.flock(&def, 1);
    farm.pass(&mut herd, &def, 2., 6.);
    assert!(!herd[0].care.foul, "{}", farm.out.dung);
    farm.pass(&mut herd, &def, 6., 6.);
    assert!(herd[0].care.foul, "{}", farm.out.dung);
}

/// Parents with their children and children of the same two parents are close, all others are
/// not. The young of close relatives are a tenth worse than the mean.
#[test]
fn close_relatives_have_poor_young() {
    let kin = |own, parents| Kin { own, parents };
    let [mother, father, other] = [1, 2, 3].map(|own| kin(own, None));
    let child = kin(10, Some([1, 2]));
    let sibling = kin(11, Some([1, 2]));
    let half = kin(12, Some([1, 3]));
    let cousin = kin(13, Some([10, 3]));
    for (a, b, close) in [
        (mother, father, false),
        (child, mother, true),
        (father, child, true),
        (child, sibling, true),
        (child, half, false),
        (child, other, false),
        (cousin, child, true),
        (cousin, sibling, false),
        (half, half, true),
    ] {
        assert_eq!(a.is_close(&b), close, "{a:?} {b:?}");
        assert_eq!(b.is_close(&a), close, "{b:?} {a:?}");
    }
    for close in [false, true] {
        let mut farm = Farm::new(&[(StoreKind::Mash, 8); 20]);
        let def = farm.def("pig");
        let mut herd = farm.flock(&def, 2);
        if close {
            herd[0].kin.parents = Some([herd[1].kin.own, 9]);
        }
        while herd.len() == 2 {
            farm.pass(&mut herd, &def, 1., 6.);
        }
        let mean = if close { 0.45 } else { 0.5 };
        for young in &herd[2..] {
            assert_eq!(young.inbred, close);
            assert!((young.traits.growth - mean).abs() <= 0.1 + 1e-6);
            let parents = [herd[1].kin.own, herd[0].kin.own];
            assert_eq!(young.kin.parents, Some(parents));
        }
    }
}

/// Each trait does what its name says.
#[test]
fn traits_make_a_difference() {
    let mut farm = Farm::new(&[(StoreKind::Hay, 8); 9]);
    let def = farm.def("goat");
    let own = farm.flock(&def, 2)[1];
    let with = |change: &dyn Fn(&mut Traits)| {
        let mut other = own;
        other.traits = Farm::average();
        change(&mut other.traits);
        other
    };
    let [slow, fast] = [0.3, 0.9].map(|it| with(&|own| own.growth = it));
    let days = |own: &Individual| (own.grown_at(&def) - own.born) / 24.;
    assert!(days(&slow) > days(&own) && days(&own) > days(&fast));
    assert!((days(&own) - f64::from(def.mature_days)).abs() < 1e-3);
    let [wild, calm] = [0.2, 0.9].map(|it| with(&|own| own.temper = it));
    assert!(wild.kicks() > own.kicks() && own.kicks() > calm.kicks());
    // The hardier one keeps its weight in the open at the same frost.
    farm.air = -6.;
    let mut herd = [0.2, 0.8]
        .map(|it| with(&|own| own.hardiness = it))
        .to_vec();
    farm.pass(&mut herd, &def, 20., 6.);
    assert!(herd[0].weight < 0.85 && herd[1].weight > 0.99);
    assert!(herd[0].tameness > 0.);
    for (value, stars) in [(0., 1), (0.3, 2), (0.5, 3), (0.7, 4), (1., 5)] {
        assert_eq!(Traits::stars(value), stars, "{value}");
    }
}

/// Somebody who keeps only the best layers of each brood, and no relatives together, gets
/// clearly more eggs after three generations. Without a choice nothing changes.
#[test]
fn three_generations_of_choice_lay_more_eggs() {
    // Counts the eggs of six grown hens in thirty days.
    let lays = |farm: &mut Farm, def: &AnimalDef, mut hens: Vec<Individual>| {
        hens.truncate(6);
        assert_eq!(hens.len(), 6);
        for hen in &mut hens {
            hen.sex = Sex::Female;
            hen.born = farm.now - 5000.;
            hen.care.ready = 0.;
        }
        farm.out.loose.clear();
        farm.pen.stores[1].most = 0;
        for _ in 0..30 {
            farm.pen.stores[0].level = 8;
            farm.pass(&mut hens, def, 1., 6.);
        }
        farm.out.loose.len()
    };
    let (mut chosen, mut random) = (0, 0);
    let mut first = 0;
    for seed in 0..8 {
        for choose in [true, false] {
            let mut farm =
                Farm::new(&[(StoreKind::Mash, 8), (StoreKind::Eggs, 5)]);
            farm.rng = Rng::with_seed(seed);
            let def = farm.def("chicken");
            // Two families that never mix before the end, from two wild flocks.
            let wild = farm.flock(&def, 12);
            first += lays(&mut farm, &def, wild[1..].to_vec());
            let mut families = [wild[..6].to_vec(), wild[6..].to_vec()];
            for _ in 0..3 {
                let mut parents = Vec::new();
                for family in &mut families {
                    if choose {
                        let output = |own: &Individual| own.traits.output;
                        family.sort_by(|a, b| output(b).total_cmp(&output(a)));
                    }
                    let mut best = family.iter().take(3).copied();
                    let hens = [best.next(), best.next()].map(Option::unwrap);
                    parents.push((best.next().unwrap(), hens));
                }
                // The rooster of one family goes to the hens of the other one.
                let [(a, hens_a), (b, hens_b)] = parents[..] else {
                    unreachable!("two families");
                };
                families = [(b, hens_a), (a, hens_b)].map(|(cock, hens)| {
                    let mut flock = vec![cock];
                    flock.extend(hens);
                    for (i, own) in flock.iter_mut().enumerate() {
                        own.sex = [Sex::Female, Sex::Male][usize::from(i == 0)];
                        own.born = farm.now - 5000.;
                        own.care.nursing = 0.;
                    }
                    farm.pen.stores[1].most = 5;
                    while flock.len() < 9 {
                        farm.pen.stores.iter_mut().for_each(|it| {
                            it.level = it.most;
                        });
                        farm.pass(&mut flock, &def, 1., 6.);
                    }
                    let brood = flock.split_off(3);
                    assert!(brood.iter().all(|own| !own.inbred));
                    brood
                });
            }
            let generation = families[0][0].generation;
            assert_eq!(generation, 3);
            let last = families.concat();
            let eggs = lays(&mut farm, &def, last);
            *(if choose { &mut chosen } else { &mut random }) += eggs;
        }
    }
    let first = first / 2;
    assert!(chosen * 100 > first * 118, "{first} -> {chosen}");
    assert!(
        (90..=112).contains(&(random * 100 / first)),
        "{first} {random}"
    );
    println!(
        "eggs of six hens in 8 times 30 days: {first}, {random}, {chosen}"
    );
}

/// Whoever is put into a pen today has not made anybody there ill yesterday, and whoever
/// leaves it for the open land leaves its troubles behind.
#[test]
fn newcomers_bring_no_illness_into_the_past() {
    for (late, ill) in [(true, false), (false, true)] {
        let mut farm = Farm::new(&[(StoreKind::Hay, 8); 4]);
        let def = farm.def("sheep");
        let end = farm.now + 300. * 24.;
        let mut herd = farm.flock(&def, 2);
        herd[1].care.illness = 1e6;
        if late {
            herd[1].hour = end;
        }
        for own in &mut herd {
            (own.care.food, own.care.water) = (5e3, 5e3);
        }
        let caught = (0..300).any(|_| {
            farm.pass(&mut herd, &def, 1., 6.);
            herd[0].is_ill()
        });
        assert_eq!(caught, ill, "late: {late}");
        herd[0].care.crowded = true;
        farm.pen.kept = false;
        farm.pass(&mut herd, &def, 1., 6.);
        assert!(!herd[0].care.crowded && !herd[0].care.foul);
    }
}

/// Nobody gets well in hours before the arrival, and nobody catches anything from somebody
/// who got well before that.
#[test]
fn only_shared_hours_count() {
    let mut farm = Farm::new(&[(StoreKind::Hay, 8); 4]);
    let def = farm.def("sheep");
    let end = farm.now + 6.;
    let mut herd = farm.flock(&def, 1);
    // It comes out of a trap in the middle of all that.
    herd[0].care.joined = end - 2.;
    (herd[0].care.illness, herd[0].care.ailing) = (3., end - 3.);
    farm.pen.kept = false;
    farm.pass(&mut herd, &def, 0.25, 6.);
    assert!((herd[0].care.illness - (3. - 2. / 24.)).abs() < 1e-3);
    farm.pen.kept = true;
    // All of them are gone again an hour before anybody else comes.
    let mut gone = Farm::neighbour(f64::MAX);
    gone.ill = (0., end + 3.);
    farm.pen.others = vec![gone; 9];
    for _ in 0..4000 {
        let mut late = farm.flock(&def, 1);
        late[0].hour = end + 4.;
        farm.pass(&mut late, &def, 0.25, 6.);
        farm.now -= 6.;
        assert!(!late[0].is_ill());
    }
}

/// A lake is good for as many hours as it is open, whatever it looks like when somebody comes
/// back. Whoever stays sees the same as whoever only looks at the end.
#[test]
fn lakes_are_dry_only_in_the_frost() {
    let eggs = |air: f32, step| {
        let mut farm = Farm::new(&[(StoreKind::Mash, 8), (StoreKind::Mash, 8)]);
        farm.pen.roof = usize::MAX;
        farm.air = air;
        let def = farm.def("chicken");
        let mut flock = farm.flock(&def, 2);
        flock[0].sex = Sex::Female;
        farm.pass(&mut flock, &def, 20., step);
        assert!(flock[0].weight > 0.99);
        farm.out.loose.len()
    };
    let open = Spell::LAKE_FREEZES + 0.1;
    let frozen = Spell::LAKE_FREEZES - 0.1;
    for step in [1., 6.] {
        assert!(eggs(open, step) >= 20, "{}", eggs(open, step));
        assert_eq!(eggs(frozen, step), 0);
    }
}

/// Wool grows back in nine days on an average sheep, and the best one has twice as much of it
/// as the poorest in less than half of the time. Nobody notices a shearing but the wool.
#[test]
fn wool_grows_back_by_the_output() {
    let mut farm = Farm::new(&[(StoreKind::Hay, 8); 40]);
    let def = farm.def("sheep");
    let wool = def.husbandry.as_ref().and_then(|it| it.wool);
    let wool = wool.expect("wool");
    assert_eq!((wool.count, wool.days), ([2, 4], 9.));
    for (output, count, days) in [
        // Nobody is poorer than the poorest in the wild.
        (0., 2, 10.8),
        (0.3, 2, 10.8),
        (0.5, 3, 9.),
        (0.7, 3, 7.2),
        (0.85, 4, 5.85),
        (1., 4, 4.5),
    ] {
        let mut flock = farm.flock(&def, 2);
        for own in &mut flock {
            own.traits.output = output;
        }
        let mut twins = flock.clone();
        for own in &mut flock {
            assert_eq!(own.wool_hours(&def, farm.now), Some(0.));
            assert_eq!(own.shear(&def, farm.now), count, "{output}");
            assert_eq!(own.shear(&def, farm.now), 0, "{output}");
        }
        let start = farm.now;
        let (pen, rng) = (farm.pen.clone(), farm.rng.clone());
        while !flock[0].has_wool(&def, farm.now) {
            let left = flock[0].wool_hours(&def, farm.now).expect("a sheep");
            let past = farm.now - start;
            let expected = days * 24. - past;
            assert!((f64::from(left) - expected).abs() < 0.01, "{left}");
            farm.pass(&mut flock, &def, 1. / 24., 1.);
        }
        let past = farm.now - start;
        assert!((0. ..1.).contains(&(past - days * 24.)), "{output}: {past}");
        assert_eq!(flock[0].shear(&def, farm.now), count, "{output}");
        // Milk, young and everything else go on as if nothing had happened.
        (farm.pen, farm.rng, farm.now) = (pen, rng, start);
        farm.pass(&mut twins, &def, past / 24., 1.);
        assert_eq!(flock.len(), twins.len());
        for (own, twin) in flock.iter().zip(&twins) {
            let mut own = *own;
            (own.care.bald, own.care.shorn) = (twin.care.bald, twin.care.shorn);
            assert_eq!(own, *twin, "{output}");
        }
    }
}

/// No wool grows on a day without food or on an ill animal, but on one that looks after itself.
#[test]
fn wool_waits_for_good_days() {
    let shorn = |stores: &[(StoreKind, u8)], ill: bool, kept: bool| {
        let mut farm = Farm::new(stores);
        farm.pen.kept = kept;
        farm.winter = true;
        let def = farm.def("sheep");
        let mut flock = farm.flock(&def, 1);
        flock[0].traits.output = 0.5;
        assert_eq!(flock[0].shear(&def, farm.now), 3);
        if ill {
            // For longer than this test lasts.
            flock[0].care.illness = 99.;
        }
        farm.pass(&mut flock, &def, 9., 6.);
        (flock[0].wool_hours(&def, farm.now), flock[0], farm, def)
    };
    assert_eq!(shorn(&[(StoreKind::Hay, 8); 4], false, true).0, Some(0.));
    assert_eq!(shorn(&[], false, true).0, Some(9. * 24.));
    assert_eq!(shorn(&[], false, false).0, Some(0.));
    // Three days until it is well on the open land, and none of them counts.
    let mut farm = Farm::new(&[]);
    farm.pen.kept = false;
    let def = farm.def("sheep");
    let mut flock = farm.flock(&def, 1);
    flock[0].traits.output = 0.5;
    flock[0].shear(&def, farm.now);
    flock[0].care.illness = Pen::ILLNESS_DAYS;
    farm.pass(&mut flock, &def, 9., 6.);
    assert_eq!(flock[0].wool_hours(&def, farm.now), Some(3. * 24.));
    let (left, own, farm, def) = shorn(&[(StoreKind::Hay, 8); 4], true, true);
    assert_eq!(left, Some(9. * 24.));
    // What an ill one has on it stays there until it is well.
    let mut own = own;
    own.care.bald = 0.;
    assert!(!own.has_wool(&def, farm.now));
    assert_eq!(own.shear(&def, farm.now), 0);
}

/// Wool is never long enough for a moment only to get shorter again. An hour counts once it is
/// over, and only if it was a good one.
#[test]
fn wool_never_shrinks() {
    for (hay, grows) in [(8, true), (0, false)] {
        let mut farm = Farm::new(&[(StoreKind::Hay, hay)]);
        farm.winter = true;
        let def = farm.def("sheep");
        let mut flock = farm.flock(&def, 1);
        flock[0].care.bald = 0.5;
        assert!(!flock[0].has_wool(&def, farm.now));
        assert!(!flock[0].has_wool(&def, farm.now + 0.9));
        assert_eq!(flock[0].shear(&def, farm.now + 0.9), 0);
        farm.pass(&mut flock, &def, 1. / 24., 1.);
        assert_eq!(flock[0].has_wool(&def, farm.now), grows, "{hay}");
    }
}

/// Hours that somebody only counts after a shearing do nothing for the wool of the time after
/// it.
#[test]
fn late_hours_do_not_grow_new_wool() {
    let mut farm = Farm::new(&[(StoreKind::Hay, 8); 4]);
    let def = farm.def("sheep");
    let mut flock = farm.flock(&def, 1);
    flock[0].traits.output = 0.5;
    // Ten days have passed that nobody has settled yet.
    let now = farm.now + 240.;
    assert_eq!(flock[0].shear(&def, now), 3);
    farm.pass(&mut flock, &def, 10., 6.);
    assert_eq!(flock[0].wool_hours(&def, now), Some(9. * 24.));
    farm.pass(&mut flock, &def, 1., 6.);
    assert_eq!(flock[0].wool_hours(&def, farm.now), Some(8. * 24.));
}

/// Shears are of no use on lambs, on the dead and on other species. A shorn one stays bald
/// once it is dead.
#[test]
fn only_grown_living_sheep_have_wool() {
    let mut farm = Farm::new(&[]);
    let def = farm.def("sheep");
    let mut own = farm.flock(&def, 1)[0];
    assert_eq!(own.shear(&def, farm.now), 3);
    own.plight = Plight::Dead { since: farm.now };
    for kept in [true, false] {
        farm.pen.kept = kept;
        let mut flock = vec![own];
        farm.pass(&mut flock, &def, 1., 1.);
        assert_eq!(flock[0].care.bald, own.care.bald, "{kept}");
    }
    let later = farm.now + 30. * 24.;
    let left = own.wool_hours(&def, later).expect("a grown one");
    assert!(left > 0., "{left}");
    own.care.bald = 0.;
    assert_eq!(own.shear(&def, later), 0);
    (own.plight, own.born) = (Plight::Free, farm.now);
    assert_eq!(own.wool_hours(&def, farm.now), None);
    assert_eq!(own.shear(&def, farm.now), 0);
    // It has its first wool as soon as it has grown up.
    let grown = own.grown_at(&def);
    assert_eq!(own.wool_hours(&def, grown), Some(0.));
    for code in ["goat", "cow", "chicken"] {
        let def = farm.def(code);
        let mut own = farm.flock(&def, 1)[0];
        assert_eq!(own.wool_hours(&def, farm.now), None, "{code}");
        assert_eq!(own.shear(&def, farm.now), 0, "{code}");
    }
}
