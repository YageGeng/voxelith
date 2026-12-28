//! Keep bees, catch fish, look after ill animals, and stay out of the way of a bear.
use bevy::{math::DVec3, prelude::*};
use voxelith_climate::{GameTime, Latitude, Season};
use voxelith_core::{
    BlockId, BlockPos, Care, DamageCause, Feat, GameMode, HeldSlot::Hotbar,
    Hive, HiveStage, Plenty,
};
use voxelith_protocol::{
    Angler, AnimalAct, AnimalCare, Hold, HoldUse, PlayerPose, Respawn,
};
use voxelith_server::{ChunkMap, WorldClock};

use super::harness::{Harness, NOON};

impl Harness {
    /// Read what everybody can see of the line of the first player.
    fn angler(&self) -> Option<Angler> {
        let world = self.server.world();
        let mut query = world.try_query::<&Angler>().expect("replicated");
        query.iter(world).next().copied()
    }

    /// Find the next hour from now on with this season around the spawn.
    fn next(&self, season: Season) -> f64 {
        let clock = self.server.world().resource::<WorldClock>();
        let north = Latitude::at(self.spawn.z as i32).northern;
        let start = clock.time().total_hours.ceil();
        let hours = (0..10_000).map(|step| start + f64::from(step));
        let hour = hours.into_iter().find(|&total_hours| {
            let time = GameTime { total_hours };
            time.season(&clock.calendar(), north) == season
        });
        hour.expect("a year has all of them")
    }

    /// Let hours pass that the first player does not have to eat for, and look around then.
    fn leap(&mut self, hours: f64) {
        self.player(0).mode = GameMode::Creative;
        self.wait_hours(hours);
        self.player(0).mode = GameMode::Survival;
        // Whatever counts by the minute has to notice.
        self.pump(45);
    }

    /// Press or release the button with the first hotbar slot in the hand.
    pub(super) fn rod(&mut self, down: bool) {
        let hold = Hold {
            slot: Hotbar(0),
            target: None,
        };
        let request = if down {
            HoldUse::Start(hold)
        } else {
            HoldUse::Release
        };
        self.send(0, request);
        self.pump(3);
    }

    /// Dig a pond of this size into the column of the spawn, stand at its edge with a rod,
    /// and look at the water.
    pub(super) fn pond(size: i32) -> Self {
        let mut h = Self::meadow(NOON, 1, &[]);
        let ground = BlockPos::from(h.spawn - DVec3::Y * 0.5);
        let corner = ground.chunk().origin().0.with_y(ground.0.y);
        for (x, z) in (0..size).flat_map(|x| (0..size).map(move |z| (x, z))) {
            let at = BlockPos(corner + IVec3::new(x, 0, z));
            h.put_up(at, "base:water-fresh");
        }
        h.in_hand(0, "base:fishing-rod", 1);
        let bank = (corner + IVec3::new(size, 1, 3)).as_dvec3();
        h.face(0, bank + DVec3::new(0.5, 0., 0.5), 0.);
        let mut pose = h.pose(0);
        pose.yaw = std::f32::consts::FRAC_PI_2;
        pose.pitch = -0.5;
        h.player(0).mode = GameMode::Survival;
        h
    }

    /// Wait until something pulls at the line, or not.
    pub(super) fn tugs(&mut self, ticks: usize) -> bool {
        for _ in 0..ticks {
            if self.angler().is_some_and(|it| it.bites) {
                return true;
            }
            self.pump(1);
        }
        false
    }
}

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

/// Letting go while something bites brings a fish. Too early there is nothing, too late it
/// is gone, and in the end the pond is empty.
#[test]
fn a_rod_brings_up_fish_until_none_is_left() {
    // Sixteen by sixteen cells feed two of them.
    let mut h = Harness::pond(16);
    h.rod(true);
    let angler = h.angler().expect("a line in the water");
    assert_eq!((angler.plenty, angler.bites), (Plenty::Many, false));
    h.rod(false);
    assert_eq!(h.angler(), None);
    assert_eq!(h.owned(0, "base:raw-fish"), 0);
    // Nobody pulls for two seconds, and the fish is gone, but the line stays.
    h.rod(true);
    assert!(h.tugs(600));
    h.pump(40);
    assert!(h.angler().is_some_and(|it| !it.bites));
    for caught in 1..=2 {
        assert!(h.tugs(1200), "fish {caught}");
        h.rod(false);
        assert_eq!(h.owned(0, "base:raw-fish"), caught);
        let rod = h.player(0).inventory.hotbar[0].expect("the rod");
        assert_eq!(rod.durability, Some(40 - caught));
        h.rod(true);
    }
    assert_eq!(h.angler().expect("a line").plenty, Plenty::None);
    assert!(!h.tugs(1200));
    assert!(h.praise().contains(&Feat::Fish));
    h.rod(false);
    // The water remembers, and fills up again with time.
    let column = h.center();
    let mut h = h.come_back();
    let school = h.save.fauna(column, &h.content).school.expect("fish");
    assert!(school.stock < 0.2, "{school:?}");
    h.rod(true);
    assert_eq!(h.angler().expect("a line").plenty, Plenty::None);
    h.rod(false);
    h.leap(24. * 30.);
    h.rod(true);
    assert!(h.angler().expect("a line").plenty > Plenty::Few);
}

/// A line needs water in sight, and tears when its owner walks off, takes something else
/// into the hand or loses the water.
#[test]
fn lines_tear() {
    for case in ["puddle", "sky", "walk", "swap", "ice"] {
        let mut h = Harness::pond(if case == "puddle" { 8 } else { 16 });
        if case == "sky" {
            h.pose(0).pitch = 0.5;
            h.rod(true);
            assert_eq!(h.angler(), None);
            continue;
        }
        h.rod(true);
        let angler = h.angler().expect(case);
        match case {
            // Not even one fish lives in so little water.
            "puddle" => {
                assert_eq!(angler.plenty, Plenty::None);
                assert!(!h.tugs(1200));
                continue;
            },
            "walk" => {
                let away = angler.float + DVec3::new(13., 1., 0.);
                h.pose(0).position = away;
            },
            "swap" => h.player(0).inventory.hotbar[0] = None,
            _ => {
                let cell = BlockPos::from(angler.float);
                h.put_up(cell, "base:lake-ice");
            },
        }
        h.pump(3);
        assert_eq!(h.angler(), None, "{case}");
        h.rod(false);
        assert_eq!(h.owned(0, "base:raw-fish"), 0);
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
    for _ in 0..120 {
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
    h.pump_until(|h| h.bites("base:bear") > 0, 200);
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

/// Letting go counts for nothing once the line is too long, and another press starts with
/// another line.
#[test]
fn no_fish_hangs_on_an_old_line() {
    let mut h = Harness::pond(16);
    h.rod(true);
    assert!(h.tugs(1200));
    let place = h.pose(0).position;
    let hold = Hold {
        slot: Hotbar(0),
        target: None,
    };
    // The server hears of both in the same tick.
    h.send(0, HoldUse::Release);
    h.clients[0].update();
    h.pose(0).position = place + DVec3::X * 14.;
    h.pump(3);
    assert_eq!(h.owned(0, "base:raw-fish"), 0);
    h.pose(0).position = place;
    h.pump(2);
    h.rod(true);
    assert!(h.tugs(1200));
    h.send(0, HoldUse::Cancel);
    h.send(0, HoldUse::Start(hold));
    h.pump(3);
    assert!(h.angler().is_some_and(|it| !it.bites));
    h.rod(false);
    assert_eq!(h.owned(0, "base:raw-fish"), 0);
}

/// All water of a column has the same fish, also when most of it is below ice.
#[test]
fn ice_keeps_the_fish() {
    let mut h = Harness::pond(16);
    let ground = BlockPos::from(h.spawn - DVec3::Y * 0.5);
    let corner = ground.chunk().origin().0.with_y(ground.0.y);
    for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
        let at = corner + IVec3::new(x, 0, z);
        h.put_up(BlockPos(at - IVec3::Y), "base:water-fresh");
        // One line of cells is open.
        if z != 3 {
            h.put_up(BlockPos(at), "base:lake-ice");
        }
    }
    h.rod(true);
    assert_eq!(h.angler().expect("a line").plenty, Plenty::Many);
    assert!(h.tugs(1200));
    h.rod(false);
    assert_eq!(h.owned(0, "base:raw-fish"), 1);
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
    h.pump_until(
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

/// Somebody can drain the pond while a line is in it. The fish are gone then.
#[test]
fn a_drained_pond_has_no_fish_left() {
    let mut h = Harness::pond(16);
    h.rod(true);
    assert!(h.tugs(1200));
    let cell = BlockPos::from(h.angler().expect("a line").float);
    let corner = cell.chunk().origin().0.with_y(cell.0.y);
    for (x, z) in (0..16).flat_map(|x| (8..16).map(move |z| (x, z))) {
        h.put_up(BlockPos(corner + IVec3::new(x, 0, z)), "base:granite");
    }
    // Half of it still holds one, so one more cell makes the difference.
    h.put_up(BlockPos(corner + IVec3::new(15, 0, 0)), "base:granite");
    h.rod(false);
    assert_eq!(h.owned(0, "base:raw-fish"), 0);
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

/// A pond that somebody has made larger does not come with fish. They need their time, also
/// if nobody has caught anything there before.
#[test]
fn a_larger_pond_has_no_more_fish() {
    let mut h = Harness::pond(16);
    h.rod(true);
    assert_eq!(h.angler().expect("a line").plenty, Plenty::Many);
    h.rod(false);
    let ground = BlockPos::from(h.spawn - DVec3::Y * 0.5);
    let corner = ground.chunk().origin().0.with_y(ground.0.y);
    for (x, z) in (0..32).flat_map(|x| (0..32).map(move |z| (x, z))) {
        // The bank stays, because somebody stands on it.
        if x < 16 || z > 6 {
            let at = BlockPos(corner + IVec3::new(x, 0, z));
            h.put_up(at, "base:water-fresh");
        }
    }
    h.rod(true);
    assert_eq!(h.angler().expect("a line").plenty, Plenty::Few);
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
