//! Fence animals in, lead, feed, breed and milk them, and take their kicks.
use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockPos, Care, DamageCause, Feat, GameMode, HeldSlot::Hotbar,
    HeldSlot::Offhand, Individual, Kin, Pen, Plight, Pregnancy, Sex, Sire,
    Traits,
};
use voxelith_protocol::{
    AnimalAct, AnimalCare, Carrying, Hold, HoldUse, Hurt, LedBy, Pat,
    PlayerPose, Posture, Stab,
};

use voxelith_server::WorldClock;

use super::harness::{Harness, NOON, Seen};

impl Harness {
    /// Clean the ground inside of a fence of this radius.
    fn sweep(&mut self, radius: i32) {
        let side = 1 - radius..radius;
        for (x, z) in
            side.clone().flat_map(|x| side.clone().map(move |z| (x, z)))
        {
            let step = IVec3::new(x, 0, z);
            if self.inside(step) == "dung" {
                self.put_up(BlockPos(self.middle().0 + step), "core:air");
            }
        }
    }

    /// Read a cell of the pen by its offset from the middle.
    fn inside(&self, offset: IVec3) -> &str {
        self.code(BlockPos(self.middle().0 + offset))
    }
}

/// Wild sheep behind a fence with a trough belong to people after an hour, eat what is in
/// there, and leave dung. Without a trough they stay wild.
#[test]
fn a_fence_and_a_trough_tame_wild_sheep() {
    for trough in ["base:trough-hay-8", "base:quern"] {
        let kept = trough == "base:trough-hay-8";
        let places = [Harness::PEN, Harness::PEN + DVec3::X];
        let herds = [("base:sheep", &places[..])];
        let mut h = Harness::meadow(NOON, 1, &herds);
        h.fence_in(3, &[]);
        if kept {
            h.fence_in(3, &[(IVec3::new(2, 0, 2), trough)]);
        }
        assert!(h.cares().iter().all(|(_, care, _)| !care.kept));
        h.wait_hours(1.5);
        h.wait_hours(1.5);
        let cares = h.cares();
        assert_eq!(cares.len(), 2);
        assert!(
            cares.iter().all(|(_, care, _)| care.kept == kept),
            "{cares:?}"
        );
        assert_eq!(
            cares.iter().all(|(_, care, _)| care.fed),
            kept,
            "{cares:?}"
        );
        let middle = h.middle().0.as_dvec3() + DVec3::new(0.5, 0., 0.5);
        for (_, _, at) in cares {
            assert!((at - middle).abs().max_element() < 3.2, "{at}");
        }
        if !kept {
            continue;
        }
        // Each of the two has taken a layer, and both live in the kept herd on the disk.
        assert_eq!(h.inside(IVec3::new(2, 0, 2)), "trough-hay-6");
        let cells = (-2..=2).flat_map(|x| (-2..=2).map(move |z| (x, z)));
        let dung = cells
            .filter(|&(x, z)| h.inside(IVec3::new(x, 0, z)) == "dung")
            .count();
        assert!((1..=2).contains(&dung), "{dung}");
        let h = h.come_back();
        assert!(h.stabled(true).is_empty());
        let herds = h.stabled(false);
        let fed = |it: &Individual| it.care.food > 0. && it.care.reserve >= 8.;
        let animals: Vec<_> = herds.iter().flat_map(|it| &it.animals).collect();
        assert_eq!(animals.len(), 2);
        assert!(animals.into_iter().all(fed));
    }
}

/// A rope leads an animal across the land. One from the wild fights its way out after a
/// while, one of the second generation never does, and nobody follows an empty hand.
#[test]
fn ropes_lead_animals() {
    for generation in [0, Individual::LED] {
        let place = DVec3::new(0., 0., -2.5);
        let herds = [("base:sheep", &[place][..])];
        let mut h = Harness::meadow_with(NOON, 1, &herds, |own| {
            own.generation = generation;
        });
        h.in_hand(0, "base:rope", 1);
        h.follow(0, 2, 2., 0.6);
        // Nobody hands out praise in creative mode.
        h.player(0).mode = GameMode::Survival;
        h.hold_at(0, 25, 2., 0.6);
        // Clients hear of it with the next roll call.
        h.pump(20);
        assert!(h.cares()[0].1.led, "generation {generation}");
        assert!(h.cares()[0].1.kept);
        assert!(h.praise().contains(&Feat::Lead));
        // Walk forty blocks east, which leads into the next column.
        let start = h.pose(0).position;
        for step in 1..=200 {
            let at = start + DVec3::X * (f64::from(step) * 0.2);
            h.pose(0).position = at;
            h.pump(1);
        }
        h.pump(60);
        let (_, care, at) = h.cares()[0].clone();
        let end = start + DVec3::X * 40.;
        assert!(care.led && at.distance(end) < 4., "{at} {end}");
        // The herd lives where the animal is, not where it was found.
        let column = BlockPos::from(at).column();
        assert_ne!(column, h.center());
        h.pump(1800);
        assert_eq!(h.cares()[0].1.led, generation > 0);
        if generation > 0 {
            h.player(0).inventory.hotbar[0] = None;
            h.pump(25);
            assert!(!h.cares()[0].1.led);
        }
        let h = h.come_back();
        assert!(h.stabled(true).is_empty());
        let [herd] = &h.stabled(false)[..] else {
            panic!("expected one herd");
        };
        assert_eq!(herd.animals.len(), 1);
    }
}

/// Every kind that follows a rope keeps up with whoever walks away without a stop.
#[test]
fn animals_on_a_rope_keep_up_with_a_walk() {
    for species in ["sheep", "goat", "cow", "pig"] {
        let place = DVec3::new(-40., 0., -2.5);
        let code = format!("base:{species}");
        let herds = [(code.as_str(), &[place][..])];
        let mut h = Harness::meadow_with(NOON, 1, &herds, |own| {
            own.generation = Individual::LED;
        });
        h.in_hand(0, "base:rope", 1);
        h.follow(0, 2, 2., 0.6);
        h.hold_at(0, 25, 2., 0.6);
        let mut farthest = 0_f64;
        // Twenty seconds without a stop.
        for _ in 0..400 {
            h.pose(0).position.x += PlayerPose::WALK_SPEED / 20.;
            h.pump(1);
            let away = h.animals()[0].at.distance(h.pose(0).position);
            farthest = farthest.max(away);
        }
        println!("{species}: at most {farthest:.2} blocks behind");
        h.pump(20);
        assert!(h.cares()[0].1.led, "{species}: {farthest}");
        assert!(farthest < 6., "{species}: {farthest}");
    }
}

/// An animal on a rope comes in through a gate that is hardly wider than itself, also from
/// around the corner.
#[test]
fn a_rope_leads_through_a_gate() {
    let place = DVec3::new(3., 0., 1.);
    let herds = [("base:sheep", &[place][..])];
    let mut h = Harness::meadow_with(NOON, 1, &herds, |own| {
        own.generation = Individual::LED;
    });
    h.fence_in(3, &[]);
    let gate = BlockPos(h.middle().0 + IVec3::Z * 3);
    h.put_up(gate, "base:fence-gate-open-south");
    h.in_hand(0, "base:rope", 1);
    h.hold_at(0, 25, 2., 0.6);
    // Walk to the gate and in, as a player does.
    let door = gate.0.as_dvec3() + DVec3::new(0.5, 0., 0.5);
    let mut at = h.pose(0).position;
    let inside = door - DVec3::Z * 5.;
    let close = DVec3::Z * 0.43;
    for goal in [door + DVec3::X * 2. + close, door + close, inside] {
        while at.distance(goal) > 0.01 {
            at = at.move_towards(goal, 0.2);
            h.pose(0).position = at;
            h.pump(1);
        }
    }
    h.pump(80);
    let (_, care, sheep) = h.cares()[0].clone();
    assert!(care.led && sheep.distance(inside) < 2.8, "{sheep} {inside}");
}

/// Leading an animal wears down one rope of a bundle. The others go into the bags as they
/// were, or to the ground if there is no room, and no use is lost or won on the way.
#[test]
fn one_rope_of_a_bundle_wears_down() {
    for full in [false, true] {
        let place = DVec3::new(0., 0., -2.5);
        let herds = [("base:sheep", &[place][..])];
        let mut h = Harness::meadow_with(NOON, 1, &herds, |own| {
            own.generation = Individual::LED;
        });
        let mut bundle = h.stack("base:rope", 3);
        bundle.durability = Some(9);
        if full {
            let stone = Some(h.stack("base:granary", 1));
            let bags = &mut h.player(0).inventory;
            bags.hotbar.fill(stone);
            bags.backpack.fill(stone);
        }
        h.player(0).inventory.hotbar[0] = Some(bundle);
        h.player(0).mode = GameMode::Survival;
        h.follow(0, 2, 2., 0.6);
        h.hold_at(0, 25, 2., 0.6);
        h.pump(20);
        assert!(h.cares()[0].1.led);
        let bags = h.player(0).inventory.clone();
        let held = bags.hotbar[0].expect("the rope in use");
        assert_eq!((held.count, held.durability), (1, Some(8)));
        let mut others = bags.hotbar.iter().chain(&bags.backpack).skip(1);
        let rest =
            others.find(|it| it.is_some_and(|it| it.item == bundle.item));
        let ground = h.ground_items();
        let rest = rest.copied().flatten().or(ground.first().map(|it| it.1));
        let rest = rest.expect("the rest of the bundle");
        assert_eq!((rest.count, rest.durability), (2, Some(9)));
        assert_eq!(ground.len(), usize::from(full));
    }
}

/// The last use of a rope lasts for a whole walk, and nobody takes over the animal of
/// somebody else.
#[test]
fn a_rope_belongs_to_its_holder() {
    // All ropes of a bundle are equally worn, but only one of them breaks.
    for count in [1, 3] {
        let place = DVec3::new(0., 0., -2.5);
        let herds = [("base:sheep", &[place][..])];
        let mut h = Harness::meadow_of(NOON, 2, &herds, |herd| {
            herd.animals[0].generation = Individual::LED;
        });
        let holder = |h: &Harness| {
            let world = h.server.world();
            let mut query = world.try_query::<&LedBy>().expect("replicated");
            query.iter(world).next().map(|it| it.0.clone())
        };
        let mut rope = h.stack("base:rope", count);
        h.player(1).inventory.hotbar[0] = Some(rope);
        rope.durability = Some(1);
        h.player(0).inventory.hotbar[0] = Some(rope);
        h.player(0).mode = GameMode::Survival;
        h.follow(0, 2, 2., 0.6);
        h.hold_at(0, 25, 2., 0.6);
        h.pump(60);
        assert_eq!(holder(&h).as_deref(), Some("Player0"));
        // The other one tries it from the same place.
        let slot = Hotbar(0);
        let target = None;
        h.send(
            1,
            HoldUse::Start(Hold {
                slot,
                target,
                press: 1,
            }),
        );
        for _ in 0..30 {
            h.follow(0, 1, 2., 0.6);
            let at = *h.pose(0);
            *h.pose(1) = at;
        }
        h.send(1, HoldUse::Release);
        h.pump(25);
        assert_eq!(holder(&h).as_deref(), Some("Player0"));
        assert_eq!(h.owned(0, "base:rope"), count);
        h.hold_at(0, 25, 2., 0.6);
        h.pump(25);
        rope.count = count - 1;
        let rest = (count > 1).then_some(rope);
        assert_eq!(holder(&h), None);
        assert_eq!(h.player(0).inventory.hotbar[0], rest);
    }
}

/// Animals find each other across the border of two columns, and hours that nobody has
/// worked out yet are still to come after a restart.
#[test]
fn a_pen_reaches_over_the_border_of_columns() {
    let plain = Harness::meadow(NOON, 1, &[]);
    let border = f64::from((plain.center().x + 1) * 32) - plain.spawn.x;
    drop(plain);
    let places = [-2., 2.].map(|x| DVec3::new(border + x, 0., -5.));
    let herds = [("base:sheep", &places[..1]), ("base:sheep", &places[1..])];
    let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
        let own = &mut herd.animals[0];
        let male = own.pos.x.rem_euclid(32.) > 16.;
        own.sex = if male { Sex::Male } else { Sex::Female };
        own.care = Care::builder().food(9.).water(9.).reserve(99.).build();
        own.generation = Individual::TAME;
        herd.home = BlockPos::from(own.pos);
        herd.room = 0;
        herd.stock = 0.;
    });
    let at = h.spawn + (places[0] + places[1]) / 2. - DVec3::Z * 2.;
    h.put_up(BlockPos::from(at), "base:trough-hay-8");
    let begin = h.stabled(false)[0].hour;
    h.wait_hours(0.6);
    let mut h = h.come_back();
    assert_eq!(h.stabled(false).len(), 2);
    for herd in h.stabled(false) {
        assert!((herd.hour - begin).abs() < 0.01, "{} {begin}", herd.hour);
    }
    h.pump_until(|h| h.animals().len() == 2, 100);
    h.wait_hours(0.6);
    assert!(h.cares().iter().any(|(_, care, _)| care.expecting));
}

/// Nobody takes an egg through a wall.
#[test]
fn walls_keep_the_eggs_safe() {
    for wall in [true, false] {
        let mut h = Harness::meadow(NOON, 1, &[]);
        h.player(0).mode = GameMode::Survival;
        let feet = h.spawn.floor().as_ivec3();
        let nest = BlockPos(feet - 3 * IVec3::Z);
        h.put_up(nest, "base:nest-box-3");
        if wall {
            for (x, y) in (-2..=2).flat_map(|x| (0..3).map(move |y| (x, y))) {
                let at = BlockPos(feet + IVec3::new(x, y, -2));
                h.put_up(at, "base:granite");
            }
        }
        let place = h.spawn;
        h.face(0, place, 0.);
        h.pose(0).pitch = -0.5;
        h.interact(0, nest, Hotbar(0));
        h.pump(3);
        assert_eq!(h.owned(0, "base:egg"), u16::from(!wall));
    }
}

/// Whoever holds a rope scares none of those that were caught once, but still the wild ones.
#[test]
fn ropes_calm_those_caught_before() {
    for (room, item, calm) in [
        (0, "base:rope", true),
        (0, "base:stick", false),
        (1, "base:rope", false),
    ] {
        let place = DVec3::new(0., 0., -2.5);
        let herds = [("base:sheep", &[place][..])];
        let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
            herd.room = room;
            herd.stock = f64::from(room);
        });
        h.in_hand(0, item, 1);
        h.player(0).mode = GameMode::Survival;
        let mut scared = false;
        for _ in 0..100 {
            h.pump(1);
            let act = h.animals()[0].act;
            scared |= matches!(act, AnimalAct::Alert | AnimalAct::Flee);
        }
        assert_eq!(scared, !calm, "{room} {item}");
        // Taking a rope out calms down those that run already.
        if scared && room == 0 {
            h.in_hand(0, "base:rope", 1);
            h.pump(400);
            let at = h.animals()[0].at;
            h.face_from(at, 3., 0.6);
            h.pump(60);
            let act = h.animals()[0].act;
            assert!(!matches!(act, AnimalAct::Alert | AnimalAct::Flee));
        }
    }
}

/// A lamb is born in the pen while somebody watches, one generation above its mother. She
/// then fills bowls once a day.
#[test]
fn a_lamb_is_born_and_its_mother_gives_milk() {
    let traits = Traits::builder()
        .output(0.5)
        .growth(0.5)
        .temper(0.5)
        .hardiness(0.5)
        .resistance(0.5)
        .build();
    let herds = [("base:sheep", &[Harness::PEN][..])];
    let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
        herd.room = 0;
        herd.stock = 0.;
        for own in &mut herd.animals {
            Harness::mother(own);
            own.generation = 3;
            own.traits = traits;
            own.pregnancy = Some(Pregnancy {
                due: herd.hour + 3.,
                father: Sire {
                    kin: Kin {
                        own: 0,
                        parents: None,
                    },
                    traits,
                },
                litter: 1,
            });
        }
    });
    h.fence_in(
        3,
        &[
            (IVec3::new(2, 0, 2), "base:trough-hay-8"),
            (IVec3::new(-2, 0, 2), "base:water-trough-4"),
        ],
    );
    h.wait_hours(1.2);
    assert!(h.cares()[0].1.expecting);
    h.player(0).mode = GameMode::Survival;
    assert_eq!(h.inside(IVec3::new(-2, 0, 2)), "water-trough-3");
    h.wait_hours(3.);
    let cares = h.cares();
    assert_eq!(cares.len(), 2, "{cares:?}");
    let young = cares.iter().find(|(look, ..)| !look.grown).expect("a lamb");
    assert_eq!((young.1.generation, young.1.kept), (4, true));
    // The mother herself is of the third generation.
    assert_eq!(h.praise(), [Feat::Birth, Feat::Lineage]);
    h.player(0).mode = GameMode::Creative;
    // The udder is full a day later, and empty again after one milking.
    let ewe = |h: &Harness| {
        let animals = h.cares();
        animals
            .iter()
            .position(|(look, ..)| look.grown)
            .expect("ewe")
    };
    assert!(!h.cares()[ewe(&h)].1.milk);
    h.wait_hours(25.);
    assert!(h.cares()[ewe(&h)].1.milk);
    h.in_hand(0, "base:bowl", 5);
    let at = ewe(&h);
    h.follow(at, 2, 2., 0.6);
    // She may step aside in between.
    for _ in 0..4 {
        if h.owned(0, "base:milk-bowl") == 0 {
            h.hold_at(at, 45, 2., 0.6);
        }
    }
    assert_eq!(h.owned(0, "base:milk-bowl"), 2);
    // A builder keeps the bowls.
    assert_eq!(h.owned(0, "base:bowl"), 5);
    h.pump(25);
    assert!(!h.cares()[ewe(&h)].1.milk);
    h.hold_at(at, 45, 2., 0.6);
    assert_eq!(h.owned(0, "base:milk-bowl"), 2);
    // The lamb grows up in its time, which is a little longer for some.
    h.wait_hours(23. * 24.);
    let cares = h.cares();
    assert!(cares.iter().all(|(look, ..)| look.grown), "{cares:?}");
}

/// Whoever milks an animal from the wild gets a kick now and then, and no milk is lost.
#[test]
fn wild_mothers_kick() {
    let herds = [("base:cow", &[Harness::PEN][..])];
    let mut kicks = 0;
    let mut milkings = 0;
    // The same world in the same minute always decides the same, so begin a little later each
    // time until both have happened.
    for minutes in 0..30 {
        if kicks > 0 && milkings > 0 {
            break;
        }
        let hour = NOON + f64::from(minutes) / 60.;
        let mut h = Harness::meadow_of(hour, 1, &herds, |herd| {
            herd.room = 0;
            herd.stock = 0.;
            for own in &mut herd.animals {
                own.sex = Sex::Female;
                own.care.nursing = herd.hour + 99.;
            }
        });
        h.in_hand(0, "base:bowl", 16);
        h.follow(0, 2, 2., 0.6);
        h.send(
            0,
            HoldUse::Start(Hold {
                slot: Hotbar(0),
                target: None,
                press: 1,
            }),
        );
        // She does not run from a builder, and only survivors get hurt.
        h.follow(0, 30, 2., 0.6);
        h.player(0).mode = GameMode::Survival;
        h.pose(0).posture = Posture::Sneaking;
        h.follow(0, 20, 2., 0.6);
        let health = h.survival().vitals.health;
        let hurts = h.received::<Hurt>(0).iter();
        let kicked = hurts.filter(|it| it.cause == DamageCause::Kick).count();
        let milked = usize::from(h.owned(0, "base:milk-bowl") > 0);
        assert_eq!(kicked + milked, 1);
        // Wounds heal a little even in that time.
        let left = if kicked > 0 { 13. } else { 15. };
        assert!((left..left + 0.2).contains(&health), "{health}");
        kicks += kicked;
        milkings += milked;
    }
    assert!(kicks > 0 && milkings > 0, "{kicks} {milkings}");
}

/// Hens lay into the nest, an empty hand takes the eggs one by one, and with a rooster a
/// hen sits down on three of them until the chicks hatch.
#[test]
fn hens_fill_a_nest_and_hatch_chicks() {
    let places = [
        Harness::PEN,
        Harness::PEN + DVec3::X,
        Harness::PEN - DVec3::X,
        Harness::PEN + DVec3::Z,
    ];
    let herds = [("base:chicken", &places[..])];
    let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
        herd.room = 0;
        herd.stock = 0.;
        herd.animals.iter_mut().for_each(Harness::mother);
        herd.animals[0].sex = Sex::Male;
    });
    let nest = IVec3::new(0, 0, 2);
    h.fence_in(
        4,
        &[
            (IVec3::new(2, 0, 2), "base:trough-mash-8"),
            (IVec3::new(-2, 0, 2), "base:water-trough-4"),
            (nest, "base:nest-box"),
        ],
    );
    let mut hours = 0;
    while h.inside(nest) == "nest-box" {
        h.wait_hours(4.);
        hours += 4;
        assert!(hours < 72, "no egg");
    }
    let level = |h: &Harness| {
        let code = h.inside(nest).to_owned();
        code.trim_start_matches("nest-box-")
            .parse::<u16>()
            .unwrap_or(0)
    };
    let before = level(&h);
    let at = BlockPos(h.middle().0 + nest);
    // From inside of the fence.
    let position = at.0.as_dvec3() + DVec3::new(0.5, 0., -1.);
    h.face(0, position, std::f32::consts::PI);
    h.interact(0, at, Hotbar(0));
    h.pump(3);
    assert_eq!((level(&h), h.owned(0, "base:egg")), (before - 1, 1));
    // Left alone, the nest fills up and a hen takes over.
    for _ in 0..60 {
        h.sweep(4);
        h.wait_hours(4.);
        if h.cares().iter().any(|(_, care, _)| care.expecting) {
            break;
        }
    }
    let resting =
        |h: &Harness| h.animals().iter().any(|it| it.act == AnimalAct::Rest);
    h.pump_until(resting, 1200);
    let sits = h.animals();
    let hen = sits.iter().find(|it| it.act == AnimalAct::Rest);
    let hen = hen.expect("a hen on her nest").at;
    assert!(hen.distance(at.0.as_dvec3() + DVec3::splat(0.5)) < 1.2);
    // She does not slip off, although her body has weight.
    h.pump(60);
    let still = |it: &Seen| it.act == AnimalAct::Rest && it.at == hen;
    assert!(h.animals().iter().any(still), "{hen} {:?}", h.animals());
    // She may have sat there for four hours before anybody looked. An ill hen would stop.
    for _ in 0..16 {
        h.sweep(4);
        h.wait_hours(4.);
    }
    h.player(0).mode = GameMode::Survival;
    h.wait_hours(9.);
    let chicks = h.cares().iter().filter(|(look, ..)| !look.grown).count();
    assert!((3..=15).contains(&chicks), "{chicks}");
    assert!(h.praise().contains(&Feat::Birth));
}

/// A pen that nobody sees for a winter eats its troughs empty and gets thin, but everybody
/// is still alive in spring.
#[test]
fn a_forgotten_pen_gets_thin_but_survives() {
    let places = [Harness::PEN, Harness::PEN + DVec3::X];
    let herds = [("base:goat", &places[..])];
    let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
        herd.room = 0;
        herd.stock = 0.;
        herd.animals.iter_mut().for_each(Harness::mother);
    });
    let trough = IVec3::new(2, 0, 2);
    h.fence_in(4, &[(trough, "base:trough-hay-8")]);
    h.wait_hours(2.);
    let clock = h.server.world().resource::<WorldClock>();
    let now = clock.time().total_hours;
    let mut h = h.come_back().reopen_at(now + 60. * 24.);
    h.pump_until(|h| h.animals().len() == 2, 200);
    h.pump(45);
    assert_eq!(h.inside(trough), "trough");
    for (_, care, _) in h.cares() {
        assert!(!care.fed && care.kept);
        assert!((50..=55).contains(&care.weight), "{care:?}");
    }
    // Full troughs on clean ground bring them back within weeks, even if they were ill.
    h.sweep(4);
    h.put_up(BlockPos(h.middle().0 + trough), "base:trough-hay-8");
    let water = IVec3::new(-2, 0, 2);
    h.put_up(BlockPos(h.middle().0 + water), "base:water-trough-4");
    // It gets foul again on the twelfth day.
    h.wait_hours(11. * 24.);
    let cares = h.cares();
    let fat = |care: &AnimalCare| care.weight > 75;
    assert!(cares.iter().all(|(_, care, _)| fat(care)), "{cares:?}");
}

/// Players fill troughs layer by layer with what belongs in there, and get the pot back.
#[test]
fn hands_fill_the_troughs() {
    let mut h = Harness::meadow(NOON, 1, &[]);
    h.player(0).mode = GameMode::Survival;
    let at = BlockPos(h.spawn.floor().as_ivec3() - 2 * IVec3::Z);
    let fill = |h: &mut Harness, ticks| {
        let slot = Hotbar(0);
        let target = Some(at);
        h.send(
            0,
            HoldUse::Start(Hold {
                slot,
                target,
                press: 1,
            }),
        );
        h.pump(ticks);
        h.send(0, HoldUse::Cancel);
        h.pump(2);
    };
    h.put_up(at, "base:trough");
    h.in_hand(0, "base:dry-grass", 20);
    fill(&mut h, 60);
    assert_eq!(h.code(at), "trough-hay-2");
    assert_eq!(h.owned(0, "base:dry-grass"), 4);
    // Grain does not go on top of hay.
    h.in_hand(0, "base:grain", 6);
    fill(&mut h, 40);
    assert_eq!(h.code(at), "trough-hay-2");
    h.put_up(at, "base:trough");
    fill(&mut h, 60);
    assert_eq!(h.code(at), "trough-mash-3");
    assert_eq!(h.owned(0, "base:grain"), 0);
    h.put_up(at, "base:water-trough");
    h.in_hand(0, "base:cooking-pot-water", 1);
    fill(&mut h, 30);
    assert_eq!(h.code(at), "water-trough-1");
    assert_eq!(h.owned(0, "base:cooking-pot"), 1);
    // Creative players pay for nothing, and get no empty bucket either.
    h.player(0).mode = GameMode::Creative;
    let bucket = h.in_hand(0, "base:bucket-water", 1);
    fill(&mut h, 14);
    assert_ne!(h.code(at), "water-trough-1");
    assert_eq!(h.player(0).inventory.hotbar[0], Some(bucket));
    assert_eq!(h.owned(0, "base:bucket"), 0);
}

/// Hands stroke only animals whose mother has lived with people. A basket holds the young of
/// the fifth generation, and one blow is enough for whoever is docile.
#[test]
fn generations_open_up_step_by_step() {
    let place = DVec3::new(0., 0., -2.);
    for (code, generation, young, basket, lifted) in [
        ("base:goat", 0, true, true, false),
        ("base:goat", 4, true, true, false),
        ("base:goat", 5, true, false, false),
        ("base:goat", 5, false, true, false),
        ("base:goat", 5, true, true, true),
        // Small animals only come along in a trap before that.
        ("base:chicken", 4, true, true, false),
        ("base:chicken", 5, true, true, true),
    ] {
        let herds = [(code, &[place][..])];
        let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
            herd.room = 0;
            herd.stock = 0.;
            for own in &mut herd.animals {
                own.generation = generation;
                own.born = herd.hour - if young { 24. } else { 9999. };
            }
        });
        let pack = h.stack("base:basket", 1);
        h.player(0).inventory.basket = basket.then_some(pack);
        h.act_on(0, [1.5, 0.3], |PlayerPose { yaw, pitch, .. }| Pat {
            yaw,
            pitch,
            bell: false,
        });
        h.pump(2);
        let world = h.server.world_mut();
        let mut loads = world.query::<&Carrying>();
        let arms = loads.iter(world).count();
        assert_eq!(arms, usize::from(lifted), "{generation} {young}");
        assert_eq!(h.animals().len(), usize::from(!lifted));
        let h = h.come_back();
        let herds = h.stabled(false);
        for own in herds.iter().flat_map(|herd| &herd.animals) {
            assert_eq!(own.tameness > 0., generation > 0, "{generation}");
        }
    }
    for (generation, wild, falls) in
        [(2, true, false), (2, false, false), (3, true, true)]
    {
        let herds = [("base:cow", &[place][..])];
        let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
            for own in &mut herd.animals {
                own.generation = generation;
            }
            if !wild {
                (herd.room, herd.stock) = (0, 0.);
            }
        });
        h.in_hand(0, "base:stone-spear", 1);
        h.pump(2);
        // It has no time to notice anybody.
        h.player(0).mode = GameMode::Survival;
        h.act_on(0, [2., 0.7], |_| Stab);
        h.pump(4);
        let dead = h.animals()[0].act == AnimalAct::Dead;
        assert_eq!(dead, falls, "{generation}");
        // Whoever trusts people or lives with them is no game that anybody has crept up to.
        let ambush = h.deeds().feats.contains(&Feat::Ambush);
        assert_eq!(ambush, wild && !falls, "{generation} {wild}");
    }
}

/// A shield stops what comes from the front, more of it from whoever really crouches, and
/// armour softens the rest. Both wear down only by blows that would have counted.
#[test]
fn shields_and_armor_stop_spears() {
    for (behind, low, armor, left) in [
        (false, false, false, 13.),
        (false, true, false, 15.),
        (true, true, false, 12.),
        (true, true, true, 13.),
        (false, false, true, 13.8),
    ] {
        let mut h = Harness::meadow(NOON, 2, &[]);
        let spear = h.stack("base:stone-spear", 1);
        let shield = h.stack("base:wooden-shield", 1);
        let suit = h.stack("base:wooden-armor", 1);
        let place = h.spawn + DVec3::X * 4.;
        h.player(0).inventory.hotbar[0] = Some(spear);
        {
            let mut victim = h.player(1);
            victim.mode = GameMode::Survival;
            victim.inventory.offhand = Some(shield);
            victim.inventory.garments[2] = armor.then_some(suit);
        }
        // The first player looks north at the other one.
        let turn = if behind { 0. } else { std::f32::consts::PI };
        h.face(1, place, turn);
        h.pose(1).posture = if low {
            Posture::Sneaking
        } else {
            Posture::Standing
        };
        h.face(0, place + DVec3::Z * 2., 0.);
        h.pump(12);
        h.send(0, Stab);
        h.pump(2);
        let world = h.server.world_mut();
        let mut all = world.query::<&voxelith_server::PlayerVitals>();
        let health = all.iter(world).map(|it| it.vitals.health);
        let health = health.fold(f32::MAX, f32::min);
        let context = format!("{behind} {low} {armor}");
        assert!((health - left).abs() < 0.02, "{context}: {health}");
        let own = h.player(1).inventory.clone();
        let worn = own.held(Offhand).and_then(|it| it.durability);
        let used = u16::from(!behind);
        assert_eq!(worn, shield.durability.map(|it| it - used), "{context}");
        let worn = own.garments[2].and_then(|it| it.durability);
        let used = suit.durability.map(|it| it - 1);
        assert_eq!(worn, used.filter(|_| armor), "{context}");
    }
}

/// Whatever a player keeps comes back from the disk exactly as it was.
#[test]
fn kept_animals_survive_the_disk() {
    let herds = [("base:cow", &[Harness::PEN][..])];
    let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
        herd.room = 0;
        herd.stock = 0.;
        for own in &mut herd.animals {
            Harness::mother(own);
            own.care.food = 5.;
            own.care.water = 4.;
            own.care.reserve = 12.;
            own.care.nursing = herd.hour + 300.;
            own.care.ready = herd.hour + 200.;
            own.care.patted = herd.hour - 5.;
            own.tameness = 0.75;
        }
    });
    h.pump(5);
    let h = h.come_back();
    let [herd] = &h.stabled(false)[..] else {
        panic!("one cow");
    };
    let own = herd.animals[0];
    assert_eq!(own.plight, Plight::Free);
    assert_eq!((own.generation, own.care.reserve), (10, 12.));
    let care = own.care;
    assert_eq!((care.food, care.water), (5., 4.));
    assert_eq!(care.nursing - care.ready, 100.);
    assert!((own.tameness - 0.75).abs() < 0.01);
}

/// Whoever leaves a pen with chickens for weeks finds them in the traps inside of it, one in
/// each, and never in one that stands on the other side of the fence.
#[test]
fn fences_keep_chickens_out_of_traps() {
    let inside = [IVec3::new(1, 0, 2), IVec3::new(-2, 0, 2)];
    let outside = [IVec3::new(5, 0, 0), IVec3::new(0, 0, -5)];
    // The last ones are fenced in only a moment before everybody leaves.
    for (cages, shut, kept) in [
        (inside, true, true),
        (outside, false, true),
        (outside, false, false),
    ] {
        let places = [-1., 0., 1.].map(|x| Harness::PEN + DVec3::X * x);
        let herds = [("base:chicken", &places[..])];
        let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
            if kept {
                (herd.room, herd.stock) = (0, 0.);
            }
        });
        h.fence_in(3, &[(IVec3::new(2, 0, -2), "base:trough-mash-8")]);
        for cage in cages {
            h.put_up(BlockPos(h.middle().0 + cage), "base:cage-trap-baited");
        }
        let now = h.hours();
        let mut h = h.come_back().reopen_at(now + 500.);
        h.pump_until(|h| h.animals().len() == 3, 200);
        h.pump(5);
        let want = if shut {
            "cage-trap-shut"
        } else {
            "cage-trap-baited"
        };
        assert_eq!(cages.map(|it| h.inside(it)), [want; 2]);
    }
}

/// More traps give more room, but no better chance: in the same world and at the same hour a
/// herd loses somebody to three traps only if it does to a single one.
#[test]
fn more_traps_bring_no_more_luck() {
    let mut outcomes = [0; 2];
    for minutes in 0..8 {
        let hour = NOON + f64::from(minutes) / 60.;
        let caught = [1, 3].map(|count| {
            let herds = [("base:chicken", &[Harness::PEN][..])];
            let mut h = Harness::meadow(hour, 1, &herds);
            let cages: Vec<_> = (0..count)
                .map(|x| BlockPos(h.middle().0 + IVec3::new(x * 2, 0, 3)))
                .collect();
            for &cage in &cages {
                h.put_up(cage, "base:cage-trap-baited");
            }
            // The luck of a session depends on the moment in which it opens, so that must not
            // depend on how long the land has taken to load.
            let next = h.hours().floor() + 17. + f64::from(minutes) / 60.;
            let mut h = h.come_back();
            // The hen wakes up as soon as the columns around are there. While others are
            // still on their way, it could walk into a trap on its own.
            h.save.0.view_radius = 1;
            let mut h = h.reopen_at(next);
            h.pump_until(|h| !h.animals().is_empty(), 200);
            h.pump(5);
            cages.iter().any(|&it| h.code(it) == "cage-trap-shut")
        });
        assert_eq!(caught[0], caught[1], "{minutes}");
        outcomes[usize::from(caught[0])] += 1;
    }
    assert!(outcomes.iter().all(|&count| count > 0), "{outcomes:?}");
}

impl Harness {
    /// Put a fence around a strip of land with a single row of cells, between these ends, and
    /// a trough beside the row, so that it blocks nobody.
    fn strip(&mut self, from: i32, to: i32, trough: &str) {
        let middle = self.middle().0;
        for x in from..=to {
            for z in -1..=2 {
                let at = BlockPos(middle + IVec3::new(x, 0, z));
                if (x, z) == (4, 1) {
                    self.put_up(at, trough);
                } else if z != 0 || x == from || x == to {
                    self.put_up(at, "base:fence-planks");
                }
            }
        }
    }
}

/// What one animal sees from the end of a long pen is wrong for another in its middle, also
/// for one of another species: the middle is fenced in, and its traps are those inside.
#[test]
fn a_long_pen_looks_closed_only_from_its_middle() {
    let places = [-8., 0.].map(|x| Harness::PEN + DVec3::X * x);
    // Wild sheep: the one in the middle belongs to people after an hour.
    let row = [places[0], places[0] + DVec3::X, places[1]];
    let mut h = Harness::meadow(NOON, 1, &[("base:sheep", &row)]);
    h.strip(-12, 12, "base:trough-hay-8");
    h.wait_hours(2.);
    let kept = |h: &Harness| h.cares().iter().filter(|it| it.1.kept).count();
    assert!(kept(&h) > 0, "{:?}", h.cares());

    // A pig at the end and a chicken in the middle, with a cage right behind the fence.
    let herds = [("base:pig", &places[..1]), ("base:chicken", &places[1..])];
    let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
        (herd.room, herd.stock) = (0, 0.);
    });
    h.strip(-12, 12, "base:trough-mash-8");
    let cage = BlockPos(h.middle().0 - IVec3::X * 13);
    h.put_up(cage, "base:cage-trap-baited");
    let now = h.hours();
    let mut h = h.come_back().reopen_at(now + 500.);
    h.pump_until(|h| h.animals().len() == 2, 200);
    h.pump(5);
    assert_eq!(h.code(cage), "cage-trap-baited");
}

/// Animals drop farther than they climb. Whoever has fallen into a pit eats nothing out of a
/// trough above it, although those above could get down there.
#[test]
fn a_pit_is_no_part_of_the_pen_above() {
    let low = DVec3::new(2., 0., 2.);
    // The herd wakes up from its end, so the one above looks around first.
    let places = [Harness::PEN + low, Harness::PEN - low];
    let herds = [("base:sheep", &places[..])];
    let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
        (herd.room, herd.stock) = (0, 0.);
    });
    h.fence_in(4, &[(IVec3::new(-3, 0, 0), "base:trough-hay-8")]);
    let bottom = BlockPos::from(h.spawn + places[0]);
    for down in 1..=2 {
        h.put_up(BlockPos(bottom.0 - IVec3::Y * down), "core:air");
    }
    // Whoever has lost the ground below falls with the next thought, up to a second later.
    h.pump(25);
    h.wait_hours(6.);
    let mut fed: Vec<_> = h.cares();
    fed.sort_by(|(.., a), (.., b)| a.y.total_cmp(&b.y));
    let fed: Vec<_> = fed.iter().map(|(_, care, _)| care.fed).collect();
    assert_eq!(fed, [false, true], "{:?}", h.cares());
}

/// A low roof leaves room for the way up a step, but not for the way back.
#[test]
fn a_low_roof_cuts_off_the_step_below() {
    // The herd wakes up from its end, so the one below looks around first.
    let places = [2., -2.].map(|x| Harness::PEN + DVec3::X * x);
    let herds = [("base:sheep", &places[..])];
    let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
        (herd.room, herd.stock) = (0, 0.);
    });
    h.fence_in(3, &[]);
    // Half of the pen lies a step lower, with just enough room below the roof.
    for (x, z) in (-2..0).flat_map(|x| (-2..=2).map(move |z| (x, z))) {
        let at = |y| BlockPos(h.middle().0 + IVec3::new(x, y, z));
        let (floor, roof) = (at(-1), at(1));
        h.put_up(floor, "core:air");
        h.put_up(roof, "base:planks");
    }
    let trough = BlockPos(h.middle().0 + IVec3::new(-2, -1, 2));
    h.put_up(trough, "base:trough-hay-8");
    // Whoever has lost the ground below falls with the next thought, up to a second later.
    h.pump(25);
    // Whose turn it is to look around depends on the number of its entity, so give both of
    // them more than one.
    for _ in 0..6 {
        h.wait_hours(1.);
    }
    let mut cares = h.cares();
    cares.sort_by(|(.., a), (.., b)| a.y.total_cmp(&b.y));
    let fed: Vec<_> = cares.iter().map(|(_, care, _)| care.fed).collect();
    assert_eq!(fed, [true, false], "{:?}", h.cares());
}

/// The ice on a lake was water before the frost. Whoever drinks there gets well in the autumn,
/// also if somebody comes back to see it only in winter.
#[test]
fn ice_hides_no_water_of_the_autumn() {
    let ends = [false, true].map(|leaves| {
        let herds = [("base:goat", &[Harness::PEN][..])];
        // The frost comes some days later.
        let mut h = Harness::meadow_of(1000., 1, &herds, |herd| {
            (herd.room, herd.stock) = (0, 0.);
            for own in &mut herd.animals {
                Harness::mother(own);
                own.care.illness = Pen::ILLNESS_DAYS;
            }
        });
        let shore = IVec3::new(-3, -1, -3);
        h.fence_in(4, &[(IVec3::new(2, 0, 2), "base:trough-hay-8")]);
        h.put_up(BlockPos(h.middle().0 + shore), "base:water-fresh");
        h.wait_hours(1.);
        let now = h.hours().floor();
        let mut h = if leaves {
            let mut h = h.come_back().reopen_at(now + 240.);
            h.pump_until(|h| h.animals().len() == 1, 200);
            h
        } else {
            for hours in (6..=240).step_by(6) {
                h.jump_to(now + f64::from(hours));
                h.pump(45);
            }
            h
        };
        assert_eq!(h.inside(shore), "lake-ice");
        h.saved();
        let own = h.stabled(false)[0].animals[0];
        assert!(!own.is_ill(), "leaves: {leaves}");
        own.weight
    });
    assert!((ends[0] - ends[1]).abs() < 0.02, "{ends:?}");
}

impl Harness {
    /// Lay another ground as far around the spawn as a herd spreads.
    fn pave(&mut self, code: &str) {
        let ground = self.spawn.floor().as_ivec3() - IVec3::Y;
        for (x, z) in (-14..=14).flat_map(|x| (-14..=14).map(move |z| (x, z))) {
            self.put_up(BlockPos(ground + IVec3::new(x, 0, z)), code);
        }
    }
}

/// Newcomers settle on any natural ground, but nobody grazes on what players have made.
#[test]
fn herds_settle_only_in_the_wild() {
    for (ground, heads) in [
        ("base:soil-medium-grass", 3),
        ("base:sand", 3),
        ("base:rammed-earth", 1),
        ("base:farmland-medium", 1),
    ] {
        let places = [DVec3::new(0., 0., -8.)];
        let herds = [("base:sheep", &places[..])];
        let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
            (herd.room, herd.stock) = (3, 3.);
        });
        // Nobody appears in front of a player, who has to stay for the work.
        h.pave(ground);
        h.face(0, h.spawn + DVec3::X * 40., 0.);
        h.pump(400);
        assert_eq!(h.animals().len(), heads, "{ground}");
    }
}

/// In the desert nobody who lives on grass gets as fat as on a meadow, whether awake or
/// asleep. Hunters do not mind.
#[test]
fn nobody_gets_fat_on_sand() {
    let weigh = |species: &str, ground: &str, leaves: bool| {
        let herds = [(species, &[Harness::PEN][..])];
        let mut h = Harness::meadow(0., 1, &herds);
        h.pave(ground);
        let end = h.hours().floor() + 24. * 40.;
        let mut h = if leaves {
            let mut h = h.come_back().reopen_at(end);
            h.pump_until(|h| !h.animals().is_empty(), 200);
            h
        } else {
            h.jump_to(end);
            h
        };
        h.pump(45);
        h.saved();
        h.stabled(true)[0].animals[0].weight
    };
    for leaves in [false, true] {
        let sheep = ["base:soil-medium-grass", "base:sand"]
            .map(|ground| weigh("base:sheep", ground, leaves));
        assert!(sheep[0] > 0.8 && sheep[1] < 0.65, "{leaves} {sheep:?}");
        let wolf = weigh("base:wolf", "base:sand", leaves);
        assert!((wolf - sheep[0]).abs() < 0.01, "{leaves} {wolf}");
    }
}

/// Grass inside of a fence feeds the sheep, and sand does not.
#[test]
fn sand_is_no_pasture() {
    let ends = ["base:soil-medium-grass", "base:sand"].map(|ground| {
        let herds = [("base:sheep", &[Harness::PEN][..])];
        let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
            (herd.room, herd.stock) = (0, 0.);
        });
        h.pave(ground);
        h.fence_in(4, &[(IVec3::new(2, 0, 2), "base:trough-hay-8")]);
        h.wait_hours(24. * 5.);
        h.inside(IVec3::new(2, 0, 2)).to_owned()
    });
    // The sheep on the grass takes less out of the trough.
    assert!(ends[0] > ends[1], "{ends:?}");
}

/// A pen is not surveyed again while nothing in it changes, but every change counts at once.
#[test]
fn pens_notice_what_somebody_builds() {
    let herds = [("base:sheep", &[Harness::PEN][..])];
    let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
        (herd.room, herd.stock) = (0, 0.);
    });
    let trough = IVec3::new(2, 0, 2);
    let place = BlockPos(h.middle().0 + trough);
    h.fence_in(3, &[]);
    h.wait_hours(3.);
    h.put_up(place, "base:trough-hay-8");
    h.wait_hours(240.);
    let level = h.code(place).to_owned();
    assert_ne!(level, "trough-hay-8");
    // Nobody gets to it behind another fence, unless somebody stands right there.
    let away = |h: &Harness| {
        let way = h.animals()[0].at - (place.0.as_dvec3() + 0.5);
        way.xz().abs().max_element() > 2.
    };
    h.pump_until(away, 1200);
    for side in [IVec3::NEG_X, IVec3::NEG_Z] {
        h.put_up(BlockPos(place.0 + side), "base:fence-planks");
    }
    h.wait_hours(240.);
    assert_eq!(h.code(place), level);
    h.put_up(BlockPos(place.0 + IVec3::NEG_X), "core:air");
    h.wait_hours(240.);
    assert_ne!(h.code(place), level);
}

/// Print what one tick of the server costs with ever more pens around one player, while the
/// hours fly by, and what a whole year costs that nobody has seen.
#[test]
#[ignore = "a measurement for release builds"]
fn measure_kept_animals() {
    for pens in [0, 6, 32] {
        let corner = |n: i32| IVec3::new(n % 8 - 4, 0, n / 8 - 2) * 8;
        let places: Vec<_> = (0..pens * 8)
            .map(|n| {
                let step = IVec3::new(n % 4 + 2, 0, n % 8 / 4 * 2 + 2);
                (corner(n / 8) + step).as_dvec3()
            })
            .collect();
        let herds = [("base:goat", &places[..])];
        let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
            herd.room = 0;
            herd.stock = 0.;
        });
        let floor = h.spawn.floor().as_ivec3();
        for pen in 0..pens {
            for (x, z) in (0..7).flat_map(|x| (0..7).map(move |z| (x, z))) {
                let at = BlockPos(floor + corner(pen) + IVec3::new(x, 0, z));
                if x % 6 == 0 || z % 6 == 0 {
                    h.put_up(at, "base:fence-planks");
                } else if (x, z) == (5, 5) {
                    h.put_up(at, "base:trough-hay-8");
                }
            }
        }
        let hourly = h.spend(1., 600);
        let [.., year] = h.spend(365. * 24., 60);
        eprintln!("{pens} pens: {hourly:?}, a year {year:?}");
    }
}

/// Print what the hourly look for wild animals beside a trough costs, by the land around it,
/// and what kept animals without any fence do.
#[test]
#[ignore = "a measurement for release builds"]
fn measure_open_land() {
    for heads in [0, 6, 24] {
        let spread = |step: f64| -> Vec<_> {
            let places = (0..heads).map(|n| {
                let cell = IVec3::new(n % 5 - 2, 0, n / 5 - 2);
                Harness::PEN + cell.as_dvec3() * step
            });
            places.collect()
        };
        let trough = [(IVec3::new(4, 0, 4), "base:trough-hay-8")];
        for (name, radius, things) in [
            ("no trough", -1, &[][..]),
            ("open", -1, &trough[..]),
            ("fenced", 5, &trough[..]),
        ] {
            let places = spread(1.);
            let herds = [("base:sheep", &places[..])];
            let mut h = Harness::meadow(NOON, 1, &herds);
            h.fence_in(radius, things);
            let spent = h.spend(1.05, 400);
            eprintln!("{heads} wild sheep, {name}: {spent:?}");
        }
        for trough in [None, trough.first()] {
            let places = spread(3.);
            let herds = [("base:sheep", &places[..])];
            let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
                (herd.room, herd.stock) = (0, 0.);
            });
            h.fence_in(-1, trough.map_or(&[][..], std::slice::from_ref));
            let spent = h.spend(1.05, 400);
            let name = if trough.is_some() { "trough" } else { "none" };
            eprintln!("{heads} kept sheep at large, trough {name}: {spent:?}");
        }
    }
}
