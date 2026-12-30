//! Keep bees, look after ill animals, and stay out of the way of a bear.
use std::collections::HashSet;

use bevy::{
    math::{DVec3, IVec2, Vec3Swizzles},
    prelude::*,
};
use voxelith_climate::Season;
use voxelith_core::{
    BlockId, BlockPos, CHUNK_LAYERS, Care, ChunkPos, DamageCause, Feat,
    GameMode, HeldSlot::Hotbar, Hive, HiveStage,
};
use voxelith_protocol::{
    AnimalAct, AnimalCare, BlockChanged, PlayerPose, Respawn,
};
use voxelith_server::{ChunkMap, WorldClock};

use super::harness::{Harness, Inbox, NOON, TestWorld};

/// A swarm moves from one hive into the next, fills it, and starts over once somebody has
/// taken the honey. A straw man takes the stings.
#[test]
fn a_swarm_moves_in_and_fills_the_hive() {
    for (guarded, stings) in [(false, 1), (true, 0)] {
        let mut h = Harness::meadow(NOON, 1, &[]);
        let feet = h.spawn.floor().as_ivec3();
        let hive = BlockPos(feet - IVec3::Z * 2);
        h.put_up(hive, "base:skep");
        h.put_up(BlockPos(feet - IVec3::Z * 7), "base:skep-bees");
        for x in -3..=4 {
            let flower = BlockPos(feet + IVec3::new(x, 0, -4));
            h.put_up(flower, "base:flower-daisy");
        }
        if guarded {
            h.put_up(BlockPos(hive.0 + IVec3::X * 3), "base:straw-dummy");
        }
        // The first look at a hive starts its time.
        h.wait_hours(1.);
        h.wait_hours(24. * 5.);
        assert_eq!(h.code(hive), "skep");
        h.wait_hours(25.);
        assert_eq!(h.code(hive), "skep-bees");
        // Half of the way is not lost with the server.
        h.wait_hours(24. * 6.);
        let mut h = h.come_back();
        h.wait_hours(1.);
        assert_eq!(h.code(hive), "skep-bees");
        h.wait_hours(24. * 6.);
        assert_eq!(h.code(hive), "skep-full");
        h.player(0).mode = GameMode::Survival;
        h.player(0).inventory.hotbar[0] = None;
        let place = h.spawn;
        h.face(0, place, 0.);
        h.pose(0).pitch = -0.6;
        h.interact(0, hive, Hotbar(0));
        h.pump(5);
        assert_eq!(h.code(hive), "skep-bees");
        assert_eq!(h.owned(0, "base:honeycomb"), 2);
        assert_eq!(h.hits(DamageCause::Bees), stings, "guarded: {guarded}");
        let health = h.survival().vitals.health;
        assert_eq!(health < 15., !guarded, "{health}");
    }
}

/// Without a colony around, too few flowers or in the cold, a hive stays what it is. One
/// that somebody has moved starts anew.
#[test]
fn hives_need_flowers_and_company() {
    let mut h = Harness::meadow(NOON, 1, &[]);
    let feet = h.spawn.floor().as_ivec3();
    let [lonely, poor] = [-20, 12].map(|x| BlockPos(feet + IVec3::X * x));
    let around =
        |hive: BlockPos, x: i32| BlockPos(hive.0 + IVec3::new(x, 0, 2));
    h.put_up(lonely, "base:skep");
    h.put_up(poor, "base:skep");
    h.put_up(BlockPos(poor.0 + IVec3::Z * 5), "base:skep-bees");
    for x in -5..=5 {
        h.put_up(around(lonely, x), "base:flower-poppy");
    }
    // Eight would do.
    for x in 0..7 {
        h.put_up(around(poor, x), "base:flower-poppy");
    }
    h.wait_hours(1.);
    h.wait_hours(24. * 14.);
    assert_eq!([lonely, poor].map(|at| h.code(at)), ["skep", "skep"]);
    let column = poor.column();
    let mut h = h.come_back();
    let saved = h.save.fauna(column, &h.content);
    let hive = saved.hives.iter().find(|it| it.pos == poor).expect("hive");
    assert_eq!((hive.stage, hive.progress), (HiveStage::Empty, 0.));
    // One more flower, and it goes on.
    h.put_up(around(poor, -1), "base:flower-poppy");
    h.wait_hours(24. * 4.);
    h.wait_hours(1.);
    let mut h = h.come_back();
    let saved = h.save.fauna(column, &h.content);
    let progress = |hives: &[Hive]| {
        let hive = hives.iter().find(|it| it.pos == poor);
        hive.map(|it| it.progress)
    };
    let half = progress(&saved.hives).expect("hive");
    assert!((0.6..0.75).contains(&half), "{half}");
    let place = poor.0.as_dvec3() + DVec3::new(0.5, 0., 2.5);
    h.face(0, place, 0.);
    h.break_down(poor);
    h.wait_hours(1.);
    let h = h.come_back();
    let saved = h.save.fauna(column, &h.content);
    assert_eq!(progress(&saved.hives), None);
}

/// Whoever breaks a wild nest gets its combs and its stings, but not from bees that sleep.
#[test]
fn wild_nests_sting_only_while_it_is_warm() {
    for winter in [false, true] {
        let mut h = Harness::meadow(NOON, 1, &[]);
        if winter {
            // The coldest hour of a night in January.
            let hour = h.next(Season::Winter) + 24. * 13. + 5.;
            h.jump_to(hour);
            h.pump(5);
        }
        let feet = h.spawn.floor().as_ivec3();
        let nest = BlockPos(feet + IVec3::new(0, 1, -2));
        h.put_up(BlockPos(nest.0 + IVec3::Y), "base:granite");
        h.put_up(nest, "base:wild-beehive");
        let bees = h.content.bees.clone().expect("bees");
        assert!(bees.is_colony(h.block(nest)));
        h.player(0).mode = GameMode::Survival;
        h.pump(2);
        h.break_down(nest);
        assert_eq!(h.code(nest), "air");
        h.pump(3);
        let stings = h.hits(DamageCause::Bees);
        assert_eq!(stings, usize::from(!winter), "winter: {winter}");
        let combs = h.owned(0, "base:honeycomb")
            + h.spilled()
                .iter()
                .filter(|(code, _)| *code == "base:honeycomb")
                .map(|(_, count)| count)
                .sum::<u16>();
        assert!((2..=3).contains(&combs), "{combs}");
    }
}

/// Six sheep on nine cells of ground fall ill, tell why, and still live after a long time.
#[test]
fn a_crowded_pen_is_ill() {
    let places: Vec<_> = (0..6)
        .map(|i| {
            let [x, z] = [i % 3, i / 3].map(f64::from);
            Harness::PEN + DVec3::new(x * 0.9 - 0.9, 0., z * 0.9 - 0.5)
        })
        .collect();
    let herds = [("base:sheep", &places[..])];
    let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
        (herd.room, herd.stock) = (0, 0.);
        for own in &mut herd.animals {
            Harness::mother(own);
            own.care = Care::builder().food(60.).water(60.).build();
        }
        // The others may catch it or not, but nobody gets well in here.
        herd.animals[0].care.illness = 0.5;
    });
    h.fence_in(2, &[(IVec3::new(1, 0, 1), "base:trough-hay-8")]);
    h.wait_hours(24. * 20.);
    h.wait_hours(2.);
    let cares = h.cares();
    assert_eq!(cares.len(), 6);
    let crowded = |care: &AnimalCare| care.kept && care.crowded;
    assert!(cares.iter().all(|(_, care, _)| crowded(care)), "{cares:?}");
    let ill = cares.iter().filter(|(_, care, _)| care.ill).count();
    assert!(ill > 0);
    let h = h.come_back();
    let herds = h.stabled(false);
    let saved = herds.iter().flat_map(|herd| &herd.animals);
    assert_eq!(saved.filter(|own| own.is_ill()).count(), ill);
}

/// A bear stands up and growls at whoever comes near. It leaves those alone who go away in
/// time, and kills those who do not.
#[test]
fn a_bear_warns_before_it_attacks() {
    for leaves in [true, false] {
        let place = DVec3::new(0., 0., -9.);
        let herds = [("base:bear", &[place][..])];
        let mut h = Harness::meadow_with(NOON, 1, &herds, |own| {
            own.yaw = std::f32::consts::PI;
            own.born = -1e5;
        });
        h.hunter(0, false);
        // It can look the other way at first, but nobody walks around unnoticed, as long as it
        // does not stroll off itself.
        for step in 0..400 {
            let bear = h.animals()[0].clone();
            if bear.act == AnimalAct::Alert {
                break;
            }
            let side = f64::from((step % 20 - 10_i32).abs()) * 0.2;
            h.face(0, bear.at.with_y(h.spawn.y) + DVec3::new(side, 0., 9.), 0.);
            h.pump(1);
        }
        // It gives three more seconds, at the least.
        h.pump(60);
        assert_eq!(h.bites("base:bear"), 0);
        assert_eq!(h.animals()[0].act, AnimalAct::Alert);
        if leaves {
            h.pose(0).position.z += 14.;
            h.pump(400);
            assert_eq!(h.bites("base:bear"), 0);
            assert_ne!(h.animals()[0].act, AnimalAct::Alert);
            continue;
        }
        for _ in 0..600 {
            h.pump(1);
            if h.survival().vitals.dead.is_some() {
                break;
            }
        }
        assert_eq!(
            h.survival().vitals.dead,
            Some(DamageCause::Bite("base:bear".into()))
        );
        // Fifteen points of health, five at a time, and a little that heals in between.
        assert!((3..=4).contains(&h.bites("base:bear")));
    }
}

/// A bear gives up on whoever runs far enough, and goes for nobody in the first day of a
/// world.
#[test]
fn a_bear_follows_nobody_far() {
    let place = DVec3::new(0., 0., -5.);
    let herds = [("base:bear", &[place][..])];
    let ready = |own: &mut voxelith_core::Individual| own.born = -1e5;
    let mut h = Harness::meadow_with(NOON, 1, &herds, ready);
    h.hunter(0, false);
    // Stay close, whether it strolls or looks away.
    for _ in 0..400 {
        if h.animals()[0].act == AnimalAct::Stalk {
            break;
        }
        h.follow(0, 1, 5., 0.5);
    }
    assert_eq!(h.animals()[0].act, AnimalAct::Stalk);
    let start = h.animals()[0].at;
    // Run south as fast as any player can.
    let step = PlayerPose::SPRINT_SPEED / 20.;
    for _ in 0..160 {
        h.pose(0).position.z += step;
        h.pump(1);
    }
    h.pump(100);
    assert_eq!(h.bites("base:bear"), 0);
    let far = h.animals()[0].at.distance(start);
    assert!((8. ..40.).contains(&far), "{far}");
    assert_ne!(h.animals()[0].act, AnimalAct::Stalk);

    let mut h = Harness::meadow_with(14., 1, &herds, ready);
    h.hunter(0, false);
    h.pump(400);
    assert_eq!(h.bites("base:bear"), 0);
}

impl Harness {
    /// Continue the flat land of the meadow to the south, for whoever runs far.
    fn long_meadow(&self) {
        let center = BlockPos::from(self.spawn).chunk().0;
        for y in 0..CHUNK_LAYERS {
            let like = ChunkPos(center.with_y(y) + IVec3::Z * 2).origin();
            let layer = self.layer(like).clone();
            for (x, z) in (-2..=2).flat_map(|x| (3..=11).map(move |z| (x, z))) {
                let pos = ChunkPos(IVec3::new(center.x + x, y, center.z + z));
                self.save.write_chunk(pos, &layer, &self.content);
            }
        }
    }

    /// Go south in a straight line at this speed, until a hunter bites or gives up. Returns the
    /// nearest that it has been on the way, and how long that took.
    ///
    /// After fifteen seconds the way bends into a wide circle, because the hunters are gone
    /// as soon as their home is no longer in memory.
    fn escape(&mut self, speed: f64) -> (f64, f64) {
        let mut nearest = f64::INFINITY;
        let mut tick = 0_i32;
        loop {
            tick += 1;
            assert!(tick <= 1000, "it never gives up");
            let bend = f64::from((tick - 300).max(0)) * speed / 20. / 35.;
            let way = DVec3::new(-bend.sin(), 0., bend.cos());
            self.pose(0).position += way * speed / 20.;
            self.pump(1);
            // Land loads in real time.
            std::thread::sleep(std::time::Duration::from_millis(1));
            let me = self.pose(0).position;
            let gaps = self.animals().into_iter().map(|it| it.at.distance(me));
            nearest = gaps.fold(nearest, f64::min);
            let acts: Vec<_> = self.animals().iter().map(|it| it.act).collect();
            let hunts = acts
                .iter()
                .any(|act| matches!(act, AnimalAct::Stalk | AnimalAct::Attack));
            if !hunts || self.hits_of_all() > 0 {
                return (nearest, f64::from(tick) / 20.);
            }
        }
    }

    /// Count all bites of the hunters.
    fn hits_of_all(&self) -> usize {
        self.bites("base:bear") + self.bites("base:wolf")
    }
}

/// Whoever sprints in a straight line gets away from a bear that charges and from wolves that
/// have begun to bite. Whoever only walks does not.
#[test]
fn only_a_sprint_outruns_hunters() {
    // Wolves circle for six seconds at first.
    for (species, hour, from, wait) in
        [("base:bear", NOON, 6.9, 0), ("base:wolf", 70., 10., 125)]
    {
        for (speed, escapes) in [
            (PlayerPose::SPRINT_SPEED, true),
            (PlayerPose::WALK_SPEED, false),
        ] {
            let places = [DVec3::new(0., 0., -from)];
            let herds = [(species, &places[..])];
            let mut h = Harness::meadow_with(hour, 1, &herds, |own| {
                own.born = -1e5;
                own.yaw = std::f32::consts::PI;
            });
            h.long_meadow();
            // Whoever has just been loaded needs the time of one bite first.
            h.pump(100);
            h.hunter(0, false);
            for _ in 0..400 {
                let hunter = h.animals()[0].clone();
                if hunter.act == AnimalAct::Stalk {
                    break;
                }
                h.face_from(hunter.at, from, 0.5);
                h.pump(1);
            }
            h.pump(wait);
            assert_eq!(h.hits_of_all(), 0);
            let start = h.animals()[0].at.distance(h.pose(0).position);
            let (nearest, seconds) = h.escape(speed);
            let bites = h.hits_of_all();
            println!(
                "{species} at {speed}: from {start:.2} to {nearest:.2} blocks, \
                 {bites} bites, over after {seconds:.1} s"
            );
            assert_eq!(bites == 0, escapes, "{species} {speed}");
            assert!(!escapes || nearest > 4., "{species}: {nearest}");
            // Out of its range the bear turns back, and wolves run out of patience.
            let range = if species == "base:bear" {
                5. ..8.
            } else {
                38. ..41.
            };
            assert!(!escapes || range.contains(&seconds), "{seconds}");
        }
    }
}

/// In winter a bear sleeps on while somebody walks by, and wakes up when somebody steps
/// right next to it.
#[test]
fn a_bear_sleeps_through_the_winter() {
    let place = DVec3::new(0., 0., -7.);
    let herds = [("base:bear", &[place][..])];
    let mut h = Harness::meadow_with(NOON, 1, &herds, |own| own.born = -1e5);
    let winter = h.next(Season::Winter) + 100.;
    h.jump_to(winter);
    h.pump(60);
    h.hunter(0, false);
    h.pump(60);
    let bear = h.animals()[0].clone();
    assert_eq!(bear.act, AnimalAct::Rest);
    // Six blocks are far enough, however long.
    h.face_from(bear.at, 6., 0.5);
    h.pump(400);
    assert_eq!(h.animals()[0].act, AnimalAct::Rest);
    assert_eq!(h.animals()[0].at, bear.at);
    assert_eq!(h.bites("base:bear"), 0);
    h.face_from(bear.at, 2.5, 0.5);
    h.run_until(|h| h.bites("base:bear") > 0, 200);
}

/// Sleep only stops the will of a bear. When the ground below it is gone, it falls.
#[test]
fn a_sleeping_bear_falls_into_a_hole() {
    let place = DVec3::new(0., 0., -7.);
    let herds = [("base:bear", &[place][..])];
    let mut h = Harness::meadow_with(NOON, 1, &herds, |own| own.born = -1e5);
    let winter = h.next(Season::Winter) + 100.;
    h.jump_to(winter);
    h.pump(60);
    let bear = h.animals()[0].clone();
    assert_eq!(bear.act, AnimalAct::Rest);
    let below = BlockPos::from(bear.at - DVec3::Y * 0.5);
    for x in -2..=2 {
        for z in -2..=2 {
            let at = BlockPos(below.0 + IVec3::new(x, 0, z));
            let world = h.server.world_mut();
            assert!(ChunkMap::set_block(world, at, BlockId::AIR));
        }
    }
    h.pump(40);
    let fallen = h.animals()[0].clone();
    assert_eq!(fallen.act, AnimalAct::Rest);
    assert!(bear.at.y - fallen.at.y > 0.9, "{bear:?} {fallen:?}");
}

/// Whoever is there from the beginning of a winter to its end has lived through it. A death
/// in between starts over.
#[test]
fn a_winter_counts_only_as_a_whole() {
    for dies in [false, true] {
        let mut h = Harness::meadow(NOON, 1, &[]);
        let now = h.server.world().resource::<WorldClock>().time();
        let winter = h.next(Season::Winter) - now.total_hours;
        h.leap(winter + 5.);
        h.leap(24. * 15.);
        if dies {
            h.survival().vitals.dead = Some(DamageCause::Cold);
            h.pump(45);
            h.send(0, Respawn);
            h.pump(5);
        }
        // The disk knows how long it has been winter.
        let mut h = h.come_back();
        assert!(!h.praise().contains(&Feat::Winter));
        h.leap(24. * 13.);
        assert_eq!(h.praise().contains(&Feat::Winter), !dies, "{dies}");
    }
}

/// Whoever comes too late for a winter, or gets a new life in it, has not lived through it.
#[test]
fn newcomers_have_missed_the_winter() {
    let mut h = Harness::meadow(NOON, 1, &[]);
    let now = h.server.world().resource::<WorldClock>().time();
    let winter = h.next(Season::Winter) - now.total_hours;
    h.leap(winter - 5.);
    h.survival().vitals.dead = Some(DamageCause::Cold);
    h.pump(5);
    h.jump_to(now.total_hours + winter + 24. * 2.);
    // Somebody who died in the fall and gets up only now has not lived through it either.
    h.survival().vitals.dead = Some(DamageCause::Cold);
    h.pump(45);
    h.send(0, Respawn);
    // The next minute has to find a living player in the middle of the winter.
    h.pump(85);
    assert!(h.survival().vitals.dead.is_none());
    h.leap(24. * 26.);
    assert!(!h.praise().contains(&Feat::Winter));
}

/// A hive that somebody has only just put up is no secret to the disk, so its colony moves
/// in and fills it while nobody is there at all.
#[test]
fn hives_go_on_alone_from_the_first_moment() {
    let mut h = Harness::meadow(NOON, 1, &[]);
    let feet = h.spawn.floor().as_ivec3();
    h.put_up(BlockPos(feet - IVec3::Z * 7), "base:skep-bees");
    for x in -3..=4 {
        let flower = BlockPos(feet + IVec3::new(x, 0, -4));
        h.put_up(flower, "base:flower-daisy");
    }
    h.wait_hours(1.);
    let hive = BlockPos(feet - IVec3::Z * 2);
    h.in_hand(0, "base:skep", 1);
    h.pose(0).pitch = -0.6;
    h.place(0, hive, Hotbar(0));
    // There is no time for any roll call.
    h.pump(2);
    assert_eq!(h.code(hive), "skep");
    let now = h.hours();
    // Six days for the swarm and twelve for the honey.
    let mut h = h.come_back().reopen_at(now + 24. * 20.);
    h.pump(45);
    assert_eq!(h.code(hive), "skep-full");
}

/// Bees do not care which block somebody has broken to bring their home down. Nor does
/// anybody take honey through a wall.
#[test]
fn colonies_fall_and_hide_like_any_other() {
    let mut h = Harness::meadow(NOON, 1, &[]);
    let feet = h.spawn.floor().as_ivec3();
    let nest = BlockPos(feet + IVec3::new(0, 1, -2));
    let bough = BlockPos(nest.0 + IVec3::Y);
    h.put_up(bough, "base:thatch");
    h.put_up(nest, "base:wild-beehive");
    h.player(0).mode = GameMode::Survival;
    h.pump(2);
    h.break_down(bough);
    h.pump(3);
    assert_eq!(h.code(nest), "air");
    assert_eq!(h.hits(DamageCause::Bees), 1);

    let full = BlockPos(feet - IVec3::Z * 3);
    h.put_up(full, "base:skep-full");
    for (x, y) in (-2..=2).flat_map(|x| (0..3).map(move |y| (x, y))) {
        h.put_up(BlockPos(feet + IVec3::new(x, y, -2)), "base:granite");
    }
    h.player(0).inventory.hotbar[0] = None;
    h.interact(0, full, Hotbar(0));
    h.pump(5);
    assert_eq!(h.code(full), "skep-full");
}

/// A sleeping bear that has only just come into memory does not wake up any sooner.
#[test]
fn a_bear_is_asleep_from_the_first_moment() {
    let place = DVec3::new(0., 0., -5.);
    let herds = [("base:bear", &[place][..])];
    let mut h = Harness::meadow_with(NOON, 1, &herds, |own| own.born = -1e5);
    let winter = h.next(Season::Winter) + 100.;
    h.jump_to(winter);
    h.pump(60);
    h.hunter(0, false);
    let mut h = h.come_back();
    // It lies down with its first thought, not with the next look at the whole herd.
    h.run_until(
        |h| h.animals().iter().any(|it| it.act == AnimalAct::Rest),
        40,
    );
    for _ in 0..200 {
        h.pump(1);
        assert_eq!(h.animals()[0].act, AnimalAct::Rest);
    }
    assert_eq!(h.bites("base:bear"), 0);
}

/// Of two bears only one minds a visitor, and the other does not make it forget that. It
/// goes for whoever is close, not for whoever came first.
#[test]
fn bears_mind_the_nearest() {
    let places = [DVec3::new(0., 0., -9.), DVec3::new(0., 0., -24.)];
    let herds = [("base:bear", &places[..])];
    let ready = |own: &mut voxelith_core::Individual| {
        own.yaw = std::f32::consts::PI;
        own.born = -1e5;
    };
    let mut h = Harness::meadow_with(NOON, 1, &herds, ready);
    h.hunter(0, false);
    let mut seen = 0;
    for step in 0..700 {
        let side = if step / 10 % 2 == 0 { 0.2 } else { -0.2 };
        h.pose(0).position.x += side;
        h.pump(1);
        let animals = h.animals();
        let mut acts = animals.iter().map(|it| it.act);
        if acts.any(|act| act == AnimalAct::Alert) {
            seen += 1;
        }
        if h.bites("base:bear") > 0 {
            break;
        }
    }
    // One warning of four seconds, and then it comes.
    assert!((60..=110).contains(&seen), "{seen}");
    assert!(h.bites("base:bear") > 0);
}

/// Hives next to each other share their flowers, also while nobody is there: both get a
/// swarm, but then there are too few flowers for any honey.
#[test]
fn absent_neighbours_share_their_flowers() {
    let mut h = Harness::meadow(NOON, 1, &[]);
    let feet = h.spawn.floor().as_ivec3();
    let hives = [0, 1].map(|x| BlockPos(feet + IVec3::new(x, 0, -2)));
    h.put_up(BlockPos(feet - IVec3::Z * 7), "base:skep-bees");
    for x in -3..=4 {
        let flower = BlockPos(feet + IVec3::new(x, 0, -4));
        h.put_up(flower, "base:flower-daisy");
    }
    for hive in hives {
        h.put_up(hive, "base:skep");
    }
    h.pump(2);
    let now = h.hours();
    let mut h = h.come_back().reopen_at(now + 24. * 25.);
    h.pump(45);
    assert_eq!(hives.map(|at| h.code(at)), ["skep-bees"; 2]);
}

/// Dung lies only on bare ground. Where flowers cover all of it, nothing gets foul, because
/// nobody could clean that up.
#[test]
fn flowers_leave_no_room_for_dung() {
    for flowers in [false, true] {
        let places = [Harness::PEN, Harness::PEN + DVec3::X];
        let herds = [("base:sheep", &places[..])];
        let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
            (herd.room, herd.stock) = (0, 0.);
            herd.animals.iter_mut().for_each(Harness::mother);
        });
        let trough = IVec3::new(1, 0, 1);
        h.fence_in(2, &[(trough, "base:trough-hay-8")]);
        for (x, z) in (-1..=1).flat_map(|x| (-1..=1).map(move |z| (x, z))) {
            let step = IVec3::new(x, 0, z);
            if flowers && step != trough {
                let at = BlockPos(h.middle().0 + step);
                h.put_up(at, "base:flower-daisy");
            }
        }
        h.wait_hours(1.2);
        h.wait_hours(24. * 6.);
        let cares = h.cares();
        let foul = cares.iter().filter(|(_, care, _)| care.foul).count();
        assert_eq!(foul, if flowers { 0 } else { 2 }, "{cares:?}");
    }
}

/// A straw man on the ground protects whoever robs a nest high above it.
#[test]
fn a_straw_man_lures_bees_from_above() {
    let mut h = Harness::meadow(NOON, 1, &[]);
    let feet = h.spawn.floor().as_ivec3();
    let nest = BlockPos(feet + IVec3::new(0, 5, -2));
    h.put_up(BlockPos(nest.0 + IVec3::Y), "base:thatch");
    h.put_up(nest, "base:wild-beehive");
    h.put_up(BlockPos(feet - IVec3::Z * 2), "base:straw-dummy");
    h.player(0).mode = GameMode::Survival;
    h.pump(2);
    h.break_down(nest);
    h.pump(3);
    assert_eq!(h.hits(DamageCause::Bees), 0);
}

/// Bees make their honey as long as it is warm, also if snow covers the flowers by the time
/// that somebody comes back to see it.
#[test]
fn snow_hides_no_flowers() {
    for (hours, buried) in [(600., false), (1440., true)] {
        let mut h = Harness::meadow(NOON, 1, &[]);
        let feet = h.spawn.floor().as_ivec3();
        let hive = BlockPos(feet - IVec3::Z * 2);
        h.put_up(hive, "base:skep-bees");
        h.pump(45);
        let now = h.hours();
        let h = h.come_back();
        // Only what grows wild lies under the snow, so nobody may have planted it.
        let daisy = h.id("base:flower-daisy");
        let flowers = [-3, -2, -1, 0, 1, 2, 3, 4]
            .map(|x| BlockPos(feet + IVec3::new(x, 0, -4)));
        drop(h.server);
        h.save.wait_for_writer();
        for at in flowers {
            h.save.edit_chunk(at.chunk(), &h.content, |chunk| {
                chunk.set_environment(at.local(), daisy);
            });
        }
        h.save.set_hour(now + hours);
        let mut h = Harness::enter(h.save, 1);
        h.pump(45);
        for at in flowers {
            let cell = h.cell(at);
            assert_eq!(cell.occupant(), daisy);
            assert_eq!(cell.inner.is_some(), buried, "{}", h.hours());
        }
        assert_eq!(h.code(hive), "skep-full", "buried: {buried}");
    }
}

/// Print what one tick of the server costs with ever more hives around one player, while the
/// hours fly by, and what a whole year costs that nobody has seen.
#[test]
#[ignore = "a measurement for release builds"]
fn measure_hives() {
    for side in [0, 8, 32, 64] {
        let mut h = Harness::meadow(NOON, 1, &[]);
        let floor = h.spawn.floor().as_ivec3();
        for (x, z) in (0..side).flat_map(|x| (0..side).map(move |z| (x, z))) {
            let at = floor + IVec3::new(x - side / 2, 0, z - side / 2);
            h.put_up(BlockPos(at), "base:skep");
        }
        // Something has to happen, or the work would be too easy.
        h.put_up(BlockPos(floor + IVec3::Y * 2), "base:wild-beehive");
        h.pump(25);
        let hourly = h.spend(1., 600);
        let [.., year] = h.spend(365. * 24., 60);
        eprintln!("{} hives: {hourly:?}, a year {year:?}", side * side);
    }
}

/// Whoever lives in a cave appears on its floor, below a roof and in the middle of rock, but
/// neither on the land above nor in the cellar that somebody has dug next to it. It keeps off
/// the fire there, and stays when time passes.
#[test]
fn herds_of_a_cave_keep_to_its_floor() {
    let mut save = TestWorld::new();
    save.0.view_radius = 2;
    let mut h = Harness::enter(save, 1);
    // Find a cave that is home to somebody.
    let near = IVec2::splat(4000);
    let middle = h.spawn.floor().as_ivec3().xz();
    let (cave, home, size) = {
        let world = h.generator();
        let mut caves = world.caves_in(middle - near, middle + near);
        let found = caves.find_map(|cave| {
            let floor = BlockPos(cave.halls[0].0 - IVec3::Y);
            let mut dens = world.dens(&h.content.animals, floor.column());
            let den = dens.find(|den| den.ground == floor && den.size > 1)?;
            Some((cave, floor.0, usize::from(den.size)))
        });
        found.expect("a cave with a den")
    };
    let open: HashSet<_> = cave.cells().map(|it| it.0).collect();
    // Nobody is in sight, and the land stays loaded.
    let watch = home.as_dvec3() + DVec3::Y * 60.;
    h.pose(0).position = watch;
    // Up to four columns share it, and they come in any order.
    let rim = [(-15, -15), (-15, 15), (15, -15), (15, 15)]
        .map(|(x, z)| home + IVec3::new(x, 0, z));
    h.pump_until(|h| rim.iter().all(|&at| h.is_loaded(BlockPos(at))), 600);
    // Dig cellars everywhere around, with a wall of rock between them and the cave.
    let planks = h.id("base:planks");
    for (x, z) in (-14..=14).flat_map(|x| (-14..=14).map(move |z| (x, z))) {
        let line = home + IVec3::new(x, 0, z);
        let walled = (-2..=5).all(|y| {
            [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .all(|side| {
                    let at = line + IVec3::new(side.0, y, side.1);
                    !open.contains(&at)
                })
        });
        if walled {
            h.stamp(BlockPos(line), planks);
            for y in 1..=3 {
                h.stamp(BlockPos(line + IVec3::Y * y), BlockId::AIR);
            }
        }
    }
    // Other herds graze on the land above.
    let high = home.as_dvec3().y + 8.;
    let near = |h: &Harness| -> Vec<_> {
        let all = h.animals().into_iter().map(|it| it.at);
        let away = |at: &DVec3| at.distance(home.as_dvec3());
        all.filter(|at| at.y < high && away(at) < 40.).collect()
    };
    let inside = |all: &[DVec3]| {
        all.iter().all(|at| open.contains(&at.floor().as_ivec3()))
    };
    h.pump_until(|h| near(h).len() >= size, 600);
    let before = near(&h);
    assert!(inside(&before), "{before:?}");
    // They stroll, and nobody walks through the rock.
    h.pump(600);
    let after = near(&h);
    assert!(inside(&after), "{after:?}");
    assert!(before.iter().zip(&after).any(|(old, new)| old != new));
    // Fire keeps them at a distance here as well.
    let torch = home + IVec3::Y;
    h.put_up(BlockPos(torch), "base:torch");
    let flame = torch.as_dvec3() + DVec3::splat(0.5);
    // They get up one after the other, and some have to find a way around the light.
    h.run_until(|h| near(h).iter().all(|at| at.distance(flame) > 6.), 2400);
    // Whoever comes back after half a day finds them in new places, but still in the cave,
    // although nothing but the columns in use tells the server where that is.
    h.set(BlockPos(torch), BlockId::AIR.into());
    let hour = h.hours();
    // A restart takes every edit for one at the spawn, and would wait for the chunk there.
    let client = h.clients[0].world_mut();
    client.resource_mut::<Inbox<BlockChanged>>().0.clear();
    let mut h = h.restart().reopen_at(hour + 12.);
    h.pose(0).position = watch;
    h.pump_until(|h| rim.iter().all(|&at| h.is_loaded(BlockPos(at))), 600);
    h.pump_until(|h| near(h).len() >= size, 600);
    let back = near(&h);
    assert!(inside(&back), "{back:?}");
    assert!(back.iter().any(|at| !after.contains(at)));
}
