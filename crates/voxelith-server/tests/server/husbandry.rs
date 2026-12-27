//! Fence animals in, lead, feed, breed and milk them, and take their kicks.
use std::time::Duration;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockPos, Care, DamageCause, Feat, GameMode, HeldSlot::Hotbar,
    HeldSlot::Offhand, Herd, Individual, ItemStack, Kin, Plight, Pregnancy,
    Sex, Sire, Traits,
};
use voxelith_protocol::{
    AnimalAct, AnimalCare, AnimalLook, AnimalPose, Carrying, Hold, HoldUse,
    Hurt, LedBy, Pat, PlayerPose, Progress, Stab,
};

use voxelith_server::{ServerConfig, WorldClock};

use super::{harness::Harness, hunting::NOON};

impl Harness {
    /// The middle of a pen, a few blocks north of the player.
    pub(super) const PEN: DVec3 = DVec3::new(0., 0., -5.);

    /// Make a grown female that is tame, fat and calm.
    pub(super) fn mother(own: &mut Individual) {
        own.sex = Sex::Female;
        own.generation = Individual::TAME;
    }

    /// Put a fence of this radius around the pen, with things on the ground inside.
    pub(super) fn fence_in(&mut self, radius: i32, things: &[(IVec3, &str)]) {
        let middle = self.middle();
        for x in -radius..=radius {
            for z in -radius..=radius {
                if x.abs().max(z.abs()) == radius {
                    let at = BlockPos(middle.0 + IVec3::new(x, 0, z));
                    self.put_up(at, "base:fence-planks");
                }
            }
        }
        for &(offset, code) in things {
            self.put_up(BlockPos(middle.0 + offset), code);
        }
    }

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

    /// Measure so many ticks of the server, while some hours pass at once in every twentieth.
    /// Returns the median, the slowest hundredth and the slowest of them.
    pub(super) fn spend(&mut self, hours: f64, count: usize) -> [Duration; 3] {
        let mut hour = self.server.world().resource::<WorldClock>().time();
        let mut ticks: Vec<_> = (0..count)
            .map(|tick| {
                self.clients.iter_mut().for_each(App::update);
                let start = std::time::Instant::now();
                if tick % 20 == 0 {
                    // The jump is a tick of its own, in which the hours pass.
                    hour.total_hours += hours;
                    self.jump_to(hour.total_hours);
                }
                self.server.update();
                start.elapsed()
            })
            .collect();
        ticks.sort_unstable();
        let at = |index: usize| ticks.get(index).copied().unwrap_or_default();
        [at(count / 2), at(count * 99 / 100), at(count - 1)]
    }

    /// Leave, and come back once all blocks and herds are on the disk.
    pub(super) fn come_back(mut self) -> Self {
        let world = self.server.world_mut();
        world.resource_mut::<ServerConfig>().pausable = true;
        self.saved();
        self.restart()
    }

    /// Name the cell in the middle of the pen.
    pub(super) fn middle(&self) -> BlockPos {
        BlockPos((self.spawn + Harness::PEN).floor().as_ivec3())
    }

    /// Read a cell of the pen by its offset from the middle.
    fn inside(&self, offset: IVec3) -> &str {
        self.code(BlockPos(self.middle().0 + offset))
    }

    /// Let some game hours pass at once.
    pub(super) fn wait_hours(&mut self, hours: f64) {
        let clock = self.server.world().resource::<WorldClock>();
        let now = clock.time().total_hours;
        self.jump_to(now + hours);
        // The next roll call lets the pens catch up, and the one after it shows that.
        self.pump(45);
    }

    /// List how the animals fare, with their looks.
    pub(super) fn cares(&self) -> Vec<(AnimalLook, AnimalCare, DVec3)> {
        let world = self.server.world();
        let mut query = world
            .try_query::<(&AnimalLook, &AnimalCare, &AnimalPose)>()
            .expect("replicated components");
        let found = query.iter(world);
        found
            .map(|(look, care, pose)| (look.clone(), *care, pose.position))
            .collect()
    }

    /// Read all herds of the kept or of the wild animals around the spawn from the disk.
    pub(super) fn stabled(&self, wild: bool) -> Vec<Herd> {
        let mut herds = self.herds_on_disk();
        herds.retain(|it| it.is_wild() == wild && !it.animals.is_empty());
        herds
    }

    /// List what the first player has been praised for.
    pub(super) fn praise(&self) -> Vec<Feat> {
        let news = self.received::<Progress>(0).iter();
        news.flat_map(|it| it.0.feats.iter().copied()).collect()
    }

    /// Give the first player something in the first hotbar slot.
    pub(super) fn hold(&mut self, code: &str, count: u16) -> ItemStack {
        let stack = self.stack(code, count);
        let mut player = self.player(0);
        player.inventory.hotbar[0] = Some(stack);
        player.inventory.selected = 0;
        stack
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
        assert!(cares.iter().all(|(_, care, _)| care.kept == kept));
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
        h.hold("base:rope", 1);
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
        let column = BlockPos(at.floor().as_ivec3()).chunk().0.xz();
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
    h.hold("base:rope", 1);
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

/// The last use of a rope lasts for a whole walk, and nobody takes over the animal of
/// somebody else.
#[test]
fn a_rope_belongs_to_its_holder() {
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
    let mut rope = h.stack("base:rope", 1);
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
    h.send(1, HoldUse::Start(Hold { slot, target }));
    for _ in 0..30 {
        h.follow(0, 1, 2., 0.6);
        let at = *h.pose(0);
        *h.pose(1) = at;
    }
    h.send(1, HoldUse::Release);
    h.pump(25);
    assert_eq!(holder(&h).as_deref(), Some("Player0"));
    assert_eq!(h.owned(0, "base:rope"), 1);
    h.hold_at(0, 25, 2., 0.6);
    h.pump(25);
    assert_eq!((holder(&h), h.owned(0, "base:rope")), (None, 0));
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
        herd.home = BlockPos(own.pos.floor().as_ivec3());
        herd.room = 0;
        herd.stock = 0.;
    });
    let at = h.spawn + (places[0] + places[1]) / 2. - DVec3::Z * 2.;
    h.put_up(BlockPos(at.floor().as_ivec3()), "base:trough-hay-8");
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
        h.hold(item, 1);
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
            h.hold("base:rope", 1);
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
                    kin: Kin::default(),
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
    h.hold("base:bowl", 5);
    let at = ewe(&h);
    h.follow(at, 2, 2., 0.6);
    // She may step aside in between.
    for _ in 0..4 {
        if h.owned(0, "base:milk-bowl") == 0 {
            h.hold_at(at, 45, 2., 0.6);
        }
    }
    assert_eq!(h.owned(0, "base:milk-bowl"), 2);
    assert_eq!(h.owned(0, "base:bowl"), 3);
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
    // Chance decides each time, so go on until both have happened.
    for _ in 0..30 {
        if kicks > 0 && milkings > 0 {
            break;
        }
        let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
            herd.room = 0;
            herd.stock = 0.;
            for own in &mut herd.animals {
                own.sex = Sex::Female;
                own.care.nursing = herd.hour + 99.;
            }
        });
        h.hold("base:bowl", 16);
        h.follow(0, 2, 2., 0.6);
        h.send(
            0,
            HoldUse::Start(Hold {
                slot: Hotbar(0),
                target: None,
            }),
        );
        // She does not run from a builder, and only survivors get hurt.
        h.follow(0, 30, 2., 0.6);
        h.player(0).mode = GameMode::Survival;
        h.pose(0).sneaking = true;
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
        h.send(0, HoldUse::Start(Hold { slot, target }));
        h.pump(ticks);
        h.send(0, HoldUse::Cancel);
        h.pump(2);
    };
    h.put_up(at, "base:trough");
    h.hold("base:dry-grass", 20);
    fill(&mut h, 60);
    assert_eq!(h.code(at), "trough-hay-2");
    assert_eq!(h.owned(0, "base:dry-grass"), 4);
    // Grain does not go on top of hay.
    h.hold("base:grain", 6);
    fill(&mut h, 40);
    assert_eq!(h.code(at), "trough-hay-2");
    h.put_up(at, "base:trough");
    fill(&mut h, 60);
    assert_eq!(h.code(at), "trough-mash-3");
    assert_eq!(h.owned(0, "base:grain"), 0);
    h.put_up(at, "base:water-trough");
    h.hold("base:cooking-pot-water", 1);
    fill(&mut h, 30);
    assert_eq!(h.code(at), "water-trough-1");
    assert_eq!(h.owned(0, "base:cooking-pot"), 1);
}

/// Hands stroke only animals whose mother has lived with people. A basket holds the young of
/// the fifth generation, and one blow is enough for whoever is docile.
#[test]
fn generations_open_up_step_by_step() {
    let place = DVec3::new(0., 0., -2.);
    let pat = |h: &mut Harness| {
        let at = h.animals()[0].at;
        h.face_from(at, 1.5, 0.3);
        let PlayerPose { yaw, pitch, .. } = *h.pose(0);
        h.send(0, Pat { yaw, pitch });
        h.pump(3);
    };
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
        // It may step aside just then, and only the first time of a day counts.
        for _ in 0..4 {
            if !h.animals().is_empty() {
                pat(&mut h);
            }
        }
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
    for (generation, falls) in [(2, false), (3, true)] {
        let herds = [("base:cow", &[place][..])];
        let mut h = Harness::meadow_with(NOON, 1, &herds, |own| {
            own.generation = generation;
        });
        h.hold("base:stone-spear", 1);
        h.pump(2);
        let at = h.animals()[0].at;
        h.face_from(at, 2., 0.7);
        h.send(0, Stab);
        h.pump(5);
        let dead = h.animals()[0].act == AnimalAct::Dead;
        assert_eq!(dead, falls, "{generation}");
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
        h.pose(1).sneaking = low;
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
