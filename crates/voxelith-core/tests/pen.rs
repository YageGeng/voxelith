//! Keep animals through the seasons, without any terrain around them.
use std::path::Path;

use fastrand::Rng;
use glam::DVec3;
use typed_builder::TypedBuilder;
use voxelith_core::{
    AnimalDef, BlockRegistry, Content, Individual, Pen, Plight, Pregnancy, Sex,
    Spell, Store, StoreKind,
};

/// A pen with the shipped species, and the hour that it has got to.
#[derive(TypedBuilder)]
struct Farm {
    content: Content,
    pen: Pen,
    now: f64,
    winter: bool,
    frost: bool,
    rng: Rng,
}

impl Farm {
    /// Build a pen beside a pond, with any number of full troughs.
    fn new(stores: &[(StoreKind, u8)]) -> Self {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let stores = stores.iter().map(|&(kind, level)| {
            let most = if kind == StoreKind::Eggs { 5 } else { 8 };
            Store::builder().kind(kind).level(level).most(most).build()
        });
        let pen = Pen::builder()
            .stores(stores.collect::<Vec<_>>())
            .kept(true)
            .pond(true)
            .room(64);
        Self::builder()
            .content(Content::load(root).expect("base pack"))
            .pen(pen.build())
            .now(1000.)
            .winter(false)
            .frost(false)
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
                .frost(self.frost)
                .season(0.8)
                .build();
            self.pen.pass(flock, def, &spell, &mut self.rng);
        }
    }

    /// Add up the portions in all troughs of a kind.
    fn left(&self, kind: StoreKind) -> f32 {
        let stores = self.pen.stores.iter().filter(|it| it.kind == kind);
        stores.map(|it| f32::from(it.level) * kind.portions()).sum()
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
            farm.pen.grass = usize::MAX;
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
        farm.pen.grass = if pasture { usize::MAX } else { 0 };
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
    farm.pen.loose.clear();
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
            assert!((young.traits.output - mean).abs() <= 0.05);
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
        // The calf has grown up after its time, not before.
        let mature = f64::from(def.mature_days) * 24.;
        assert!(!herd[2].is_grown(&def, birth + mature - 1.));
        assert!(herd[2].is_grown(&def, birth + mature));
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
        assert_eq!(flock[0].kicks(), kicks.copied().unwrap_or(0.));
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
        assert_eq!(farm.pen.born > 0, broods);
        // Whatever finds no room in the nest lies around.
        assert_eq!(farm.pen.loose.is_empty(), broods, "{rooster} {nest}");
    }
}

/// Frost takes weight, eggs and milk from animals without a roof, and rain fills what is
/// open to the sky.
#[test]
fn a_roof_helps_against_the_frost() {
    let weight = |roofed| {
        let mut farm = Farm::new(&[(StoreKind::Hay, 8); 4]);
        farm.frost = true;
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
    let laid = farm.pen.stores[1].level + farm.pen.loose.len() as u8;
    assert!((8..=15).contains(&laid), "{laid}");
    farm.pass(&mut flock, &def, 8., 1.);
    let after = farm.pen.stores[1].level + farm.pen.loose.len() as u8;
    assert_eq!(after, laid);
    assert!(flock[0].weight > 0.99);
    farm.pen.stores[2].open = true;
    let spell = Spell::builder()
        .now(farm.now + 1.)
        .hours(1.)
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
    farm.pen.room = 3;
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
        farm.pen.grass = if pasture { usize::MAX } else { 0 };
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
        father: herd[0].traits,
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
    for others in [0, 26] {
        let mut farm = Farm::new(&[(StoreKind::Mash, 8); 30]);
        farm.pen.others = vec![0.; others];
        let def = farm.def("pig");
        let mut herd = farm.flock(&def, 6);
        let boar = herd.remove(0);
        // He grows up on the tenth day.
        farm.pen.sires = vec![(farm.now + 240., boar.traits)];
        for _ in 0..40 {
            farm.pen.stores.iter_mut().for_each(|it| it.level = 8);
            farm.pass(&mut herd, &def, 1., 6.);
            assert!(herd.len() + others <= Pen::CROWDED, "{}", herd.len());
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
        ("trough-hay-8", Some((StoreKind::Hay, 8, 8)), true),
        ("trough-mash-1", Some((StoreKind::Mash, 1, 8)), true),
        ("water-trough", Some((StoreKind::Water, 0, 4)), false),
        ("nest-box-2", Some((StoreKind::Eggs, 2, 5)), false),
        ("quern", None, false),
    ] {
        assert_eq!(stables.stock(id(code)), stock, "{code}");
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
    farm.frost = true;
    farm.pen.roof = 1;
    farm.pen.others = vec![farm.now + 48.];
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
        farm.pen.room = 6;
        farm.pen.others = vec![farm.now + born; 4];
        farm.pen.unborn = 4;
        let def = farm.def("goat");
        let mut herd = farm.flock(&def, 2);
        herd[1].care.reserve = 99.;
        farm.pass(&mut herd, &def, 1., 6.);
        herd[1].pregnancy.is_some()
    };
    assert!(conceives(96.) && !conceives(-96.));
}
