//! Turn wheels with the water of a channel, lift water, blow and squeeze by shafts, and look
//! after all of it.
use bevy::{math::DVec3, prelude::*};
use voxelith_climate::{ClimateClock, GameTime};
use voxelith_core::{
    Barrel, BlockId, BlockPos, FarmWater, Feat, FireState, GameMode,
    HeldSlot::Hotbar, Trouble, WORLD_HEIGHT, WaterFlaw,
};
use voxelith_protocol::{
    ColumnClimate, EngineState, Hitch, Noise, ShaftPace, WheelView,
};
use voxelith_server::ChunkMap;

use super::harness::{Harness, TestWorld};

impl Harness {
    /// Lay a lake in the air, with its nearest corner at a cell, that is just large enough.
    fn lake_aloft(&mut self, [x, y, z]: [i32; 3], code: &str) {
        for dx in 0..8 {
            for dz in 0..8 {
                let pos = self.aloft([x - dx, y, z + dz]);
                self.stamp(pos, self.id(&format!("base:{code}")));
            }
        }
    }

    /// Find the first hour after some weeks from which on it snows for so many hours at a place.
    fn snowy_spell(&self, at: BlockPos, hours: u32) -> f64 {
        let generator = self.generator();
        let clock = ClimateClock::new(generator.climate_seed(), default());
        let column = at.column();
        let climate = generator.column_climate(column);
        let climate = ColumnClimate::from((column, &climate));
        let snows = |hours: f64| {
            let time = GameTime { total_hours: hours };
            let weather = climate.weather_at(at, &clock.instant(&time));
            weather.is_snow() && weather.precipitation > 0.05
        };
        let first = self.hours().ceil() + 550.;
        let mut starts = (0..2592).map(|hour| first + f64::from(hour));
        let snowy = |start: &f64| {
            (0..hours).all(|it| snows(start + f64::from(it) + 0.25))
        };
        starts.find(snowy).expect("so much snow")
    }

    /// Enter a village, and find a cell that belongs to it, so high above its roofs, and the
    /// free one east of that.
    pub(crate) fn border(height: i32) -> (Self, BlockPos, BlockPos) {
        let (h, at) = Self::village();
        let claimed =
            |at: BlockPos| h.generator().estate(at.column()).contains(at);
        let mut free = BlockPos(at + IVec3::Y * height);
        while claimed(free) {
            free.0.x += 1;
        }
        let theirs = BlockPos(free.0 - IVec3::X);
        assert!(claimed(theirs));
        (h, theirs, free)
    }

    /// Put a wheel up in the air, with a lake two cells above its shaft, a gate in the channel
    /// and a millstone. Its water comes from the west.
    fn water_mill(&mut self) -> [BlockPos; 2] {
        self.lake_aloft([-5, 32, 0], "water-fresh");
        self.rig(&[
            ([0, 30, 0], "water-wheel"),
            ([0, 30, -1], "angle-gear"),
            ([0, 29, -1], "millstone"),
            ([-4, 32, 0], "water-channel"),
            ([-3, 32, 0], "sluice-gate-open-east"),
            ([-2, 32, 0], "water-channel"),
            ([-1, 32, 0], "water-channel"),
            ([0, 32, 0], "water-channel"),
        ]);
        [[0, 30, 0], [0, 29, -1]].map(|at| self.aloft(at))
    }

    /// Look at the wheels as a client.
    pub(crate) fn wheels(&mut self) -> Vec<WheelView> {
        let world = self.clients.first_mut().expect("a client").world_mut();
        let mut all = world.query::<&ShaftPace>();
        let mut wheels: Vec<_> =
            all.iter(world).flat_map(|it| it.wheels.clone()).collect();
        wheels.sort_by_key(|it| it.pos.0.to_array());
        wheels
    }

    /// Put up a windmill that turns a column of parts below its gear.
    fn tower(&mut self, [x, y, z]: [i32; 3], gear: bool) {
        self.rig(&[
            ([x, y, z + 1], "windmill-rotor-8"),
            ([x, y, z], "angle-gear"),
        ]);
        if gear {
            self.rig(&[
                ([x, y - 1, z], "large-gear-upright"),
                ([x + 2, y - 1, z], "pinion-upright"),
            ]);
        }
    }
}

/// Water falls onto a wheel, which grinds without any wind. A gate stops it, and another wheel
/// behind the same inlet takes half of the water.
#[test]
fn a_channel_turns_a_wheel() {
    let mut h = Harness::windy();
    h.player(0).mode = GameMode::Survival;
    let [wheel, stone] = h.water_mill();
    h.charge(stone, 0, "grain", 64);
    h.wait(12.);
    let seen = h.wheels();
    let [view] = seen[..] else { panic!("{seen:?}") };
    assert_eq!(view.pos, wheel);
    assert!(view.site.over && view.site.top.is_ok(), "{view:?}");
    assert!((1.5..=3.4).contains(&view.kw), "{view:?}");
    let rpm = h.turning().rpm;
    assert!(rpm > 8., "{rpm}");
    assert!(h.holds(stone, "flour") > 0);
    assert!(h.praise().contains(&Feat::Wheel));
    // A second one stands farther up, above the same channel's branch.
    h.rig(&[
        ([-2, 32, -1], "water-channel"),
        ([-2, 32, -2], "water-channel"),
        ([-2, 32, -3], "water-channel"),
        ([-2, 30, -3], "water-wheel-east"),
    ]);
    h.wait(7.);
    let both = h.wheels();
    assert_eq!(both.len(), 2, "{both:?}");
    for it in both {
        assert_eq!(it.site.sharers, 2);
        assert!((it.kw - view.kw / 2.).abs() < 0.1, "{it:?} {view:?}");
    }
    // The gate shuts by hand.
    let gate = h.aloft([-3, 32, 0]);
    let home = h.pose(0).position;
    h.move_player(gate.0.as_dvec3() + DVec3::new(0.5, 1., 2.));
    h.player(0).inventory.hotbar[0] = None;
    h.interact(0, gate, Hotbar(0));
    h.pump(4);
    assert!(h.code(gate).starts_with("sluice-gate"), "{}", h.code(gate));
    assert!(!h.code(gate).contains("open"));
    h.move_player(home);
    h.wait(20.);
    for it in h.wheels() {
        assert_eq!((it.kw, it.site.flaw()), (0., Some(WaterFlaw::Dry)));
    }
    assert_eq!(h.turning().rpm, 0.);
    let left = h.holds(stone, "flour");
    h.wait(5.);
    assert_eq!(h.holds(stone, "flour"), left);
}

/// Water below a wheel gives half as much, and nothing at all once it cannot get away.
#[test]
fn running_water_turns_a_wheel_from_below() {
    let mut h = Harness::windy();
    h.lake_aloft([-5, 28, 0], "water-fresh");
    let mut parts = vec![([0, 30, 0], "water-wheel")];
    parts.extend((-4..=3).map(|x| ([x, 28, 0], "water-channel")));
    h.rig(&parts);
    h.wait(5.);
    let view = h.wheels()[0];
    assert!(!view.site.over && view.site.top.is_ok(), "{view:?}");
    assert!((0.7..=1.7).contains(&view.kw), "{view:?}");
    let end = h.aloft([4, 28, 0]);
    h.set(end, h.id("base:planks").into());
    h.wait(5.);
    let flaw = h.wheels()[0].site.flaw();
    assert_eq!(flaw, Some(WaterFlaw::Still));
}

/// In winter the lake freezes by itself, and the wheel stands still until spring, even if
/// somebody breaks the ice. The windmill beside it goes on alone.
#[test]
fn winter_stops_a_wheel() {
    let mode = Some(GameMode::Creative);
    let save = TestWorld::new().lake(TestWorld::SUMMER, Some(&[]), mode);
    let mut h = Harness::enter(save, 1);
    // High above all trees, in the same column.
    let at = |[x, y, z]: [i32; 3]| {
        let corner = TestWorld::SHORE.origin().0 + IVec3::new(8, 40, 0);
        BlockPos(corner + IVec3::new(x, y, z))
    };
    let mut parts = Vec::new();
    for x in -8..0 {
        parts.extend((-7..=0).map(|z| ([x, 2, z], "water-fresh")));
    }
    parts.extend([
        ([0, 2, 0], "water-channel"),
        ([1, 2, 0], "water-channel"),
        ([1, 0, 0], "water-wheel"),
        ([1, 0, 1], "freewheel-south"),
        ([1, 0, 2], "axle"),
        ([1, 0, 3], "freewheel"),
        ([1, 0, 4], "windmill-rotor-8"),
    ]);
    for (cell, code) in parts {
        h.set(at(cell), h.id(&format!("base:{code}")).into());
    }
    h.wait(8.);
    let summer = h.wheels()[0];
    assert!(summer.kw > 1., "{summer:?}");
    h.jump_to(TestWorld::WINTER + 24. * 108.);
    h.pump_until(|h| h.block(at([-1, 2, 0])) == h.id("base:lake-ice"), 400);
    h.wait(8.);
    let winter = h.wheels()[0];
    assert_eq!(
        (winter.kw, winter.site.flaw()),
        (0., Some(WaterFlaw::Frozen))
    );
    // It has let go of the shaft, which the wind turns without it.
    assert_eq!(h.code(at([1, 0, 1])), "freewheel-loose-south");
    assert!(h.turning().rpm > 3., "{}", h.turning().rpm);
    h.set(at([-1, 2, 0]), h.id("base:water-fresh").into());
    h.wait(4.);
    assert_eq!(h.wheels()[0].site.flaw(), Some(WaterFlaw::Frozen));
}

/// A pump fills the channel of a terrace out of a lake far below, whose fields drink from it. The
/// channel outlives a short lull, but not a mill that stands still for good.
#[test]
fn a_pump_waters_a_terrace() {
    let mut h = Harness::windy();
    h.player(0).mode = GameMode::Survival;
    h.tower([0, 36, 0], true);
    h.lake_aloft([1, 29, 0], "water-fresh");
    let mut parts: Vec<_> =
        (30..=33).map(|y| ([2, y, 0], "screw-pump")).collect();
    parts.extend([
        ([2, 34, 0], "axle-upright"),
        ([3, 33, 0], "water-channel"),
        ([4, 33, 0], "water-channel"),
        ([5, 33, 0], "farmland-medium"),
        ([2, 29, 0], "water-fresh"),
    ]);
    h.rig(&parts);
    let [top, end, field] =
        [[2, 33, 0], [4, 33, 0], [5, 33, 0]].map(|at| h.aloft(at));
    let water = |h: &Harness| h.layer(field).farms[&field.local()].water;
    h.wait(20.);
    assert_eq!(h.engine([2, 33, 0]), EngineState::Working);
    assert_eq!(h.code(top), "screw-pump-pouring");
    assert!(h.code(end).contains("wet"), "{}", h.code(end));
    assert_eq!(water(&h), FarmWater::Fresh(1));
    assert!(h.praise().contains(&Feat::Pump));
    // The water of a pump turns no wheel, or it would lift itself.
    h.rig(&[([4, 31, 0], "water-wheel")]);
    h.wait(5.);
    assert_eq!(h.wheels()[0].site.flaw(), Some(WaterFlaw::Dry));
    // Take the sails off.
    let hub = h.aloft([0, 36, 1]);
    h.set(hub, h.id("base:windmill-rotor").into());
    h.wait(20.);
    assert_eq!(h.code(top), "screw-pump-pouring", "a lull");
    h.wait(40.);
    assert_eq!(h.code(top), "screw-pump");
    assert!(!h.code(end).contains("wet"));
    assert_eq!(water(&h), FarmWater::Dry);
}

/// Every pump says what it is missing, and none of them ever feeds itself.
#[test]
fn pumps_tell_what_they_miss() {
    let mut h = Harness::windy();
    h.rig(&[
        ([0, 40, 0], "screw-pump"),
        ([0, 41, 0], "screw-pump"),
        ([1, 41, 0], "water-channel"),
        ([6, 40, 0], "screw-pump"),
        ([7, 40, 0], "water-channel"),
    ]);
    h.wait(2.);
    let lacks = EngineState::Lacks;
    assert_eq!(h.engine([0, 41, 0]), lacks(Hitch::Thirsty));
    let below = h.aloft([0, 39, 0]);
    h.set(below, h.id("base:water-salt").into());
    h.wait(2.);
    assert_eq!(h.engine([0, 41, 0]), lacks(Hitch::Salty));
    h.set(below, h.id("base:water-fresh").into());
    h.wait(2.);
    // It only waits for a shaft now.
    assert_ne!(h.engine([0, 41, 0]), lacks(Hitch::Thirsty));
    // A full channel beside its own foot is no source.
    let lake = h.aloft([8, 40, 0]);
    h.set(lake, h.id("base:water-fresh").into());
    h.wait(2.);
    assert!(h.code(h.aloft([7, 40, 0])).contains("wet"));
    assert_eq!(h.engine([6, 40, 0]), lacks(Hitch::Thirsty));
    // The highest part counts for all, and nine are too many.
    let more: Vec<_> = (42..=48).map(|y| ([0, y, 0], "screw-pump")).collect();
    h.rig(&more);
    h.wait(2.);
    assert_eq!(h.engine([0, 48, 0]), lacks(Hitch::High));
    let engines = h.turning().engines;
    assert_eq!(engines.len(), 2, "{engines:?}");
}

/// Without any channel a pump empties a pool, the far end of its surface first, but never a
/// lake.
#[test]
fn a_pump_empties_a_pit() {
    let mut h = Harness::windy();
    h.tower([0, 36, 0], true);
    let mut parts: Vec<_> =
        (31..=34).map(|y| ([2, y, 0], "screw-pump")).collect();
    // Two layers of three cells beside the foot of the pump, in a trough.
    for x in 2..=6 {
        for z in -1..=1 {
            for y in 29..=31 {
                let inside = (3..=5).contains(&x) && z == 0 && y > 29;
                let code = if inside { "water-fresh" } else { "planks" };
                if (x, y, z) != (2, 31, 0) {
                    parts.push(([x, y, z], code));
                }
            }
        }
    }
    h.rig(&parts);
    let cells = [(5, 31), (4, 31), (3, 31), (5, 30), (4, 30), (3, 30)];
    let cells = cells.map(|(x, y)| h.aloft([x, y, 0]));
    let water = h.id("base:water-fresh");
    let left = |h: &Harness| cells.map(|at| h.block(at) == water);
    assert_eq!(left(&h), [true; 6]);
    let mut seconds = 0;
    while left(&h) == [true; 6] {
        h.wait(1.);
        seconds += 1;
        assert!(seconds < 60, "{:?}", h.engine([2, 34, 0]));
    }
    assert_eq!(left(&h), [false, true, true, true, true, true]);
    assert_eq!(h.block(cells[0]), BlockId::AIR);
    // The foot does not get down to the lower layer once the upper one is gone.
    while h.engine([2, 34, 0]) == EngineState::Working {
        h.wait(1.);
        seconds += 1;
        assert!(seconds < 120, "{:?}", left(&h));
    }
    assert_eq!(left(&h), [false, false, false, true, true, true]);
    let state = h.engine([2, 34, 0]);
    assert_eq!(state, EngineState::Lacks(Hitch::Thirsty));
    // A lake beside it is too much.
    for x in 0..11 {
        for z in 2..12 {
            for y in 31..37 {
                let pos = h.aloft([x, y, -z]);
                h.stamp(pos, water);
            }
        }
    }
    let gap = h.aloft([2, 31, -1]);
    h.set(gap, water.into());
    h.wait(3.);
    let state = h.engine([2, 34, 0]);
    assert_eq!(state, EngineState::Lacks(Hitch::Endless));
}

/// Bellows on a shaft keep a forge as hot as it gets, for as long as they turn and it burns.
#[test]
fn bellows_on_a_shaft_never_tire() {
    let mut h = Harness::windy();
    h.player(0).mode = GameMode::Survival;
    h.rig(&[
        ([0, 6, 1], "windmill-rotor-8"),
        ([0, 6, 0], "angle-gear"),
        ([0, 5, 0], "large-gear-upright"),
        ([2, 5, 0], "pinion-upright"),
        ([2, 4, 0], "angle-gear"),
        ([3, 3, 0], "planks"),
        ([3, 4, 0], "mill-bellows"),
        ([3, 3, -1], "planks"),
        ([3, 4, -1], "forge"),
        // Rain would put it out.
        ([3, 6, -1], "planks"),
    ]);
    let forge = h.aloft([3, 4, -1]);
    h.wait(3.);
    assert_eq!(h.engine([3, 4, 0]), EngineState::Idle, "a cold forge");
    h.move_player(forge.0.as_dvec3() + DVec3::new(0.5, 0., -1.5));
    for _ in 0..4 {
        h.click_with(forge, "base:charcoal", 1);
    }
    h.click_with(forge, "base:iron-ingot", 1);
    // They give no air before the shaft is fast enough.
    let hub = h.aloft([0, 6, 1]);
    h.set(hub, h.id("base:windmill-rotor").into());
    h.wait(30.);
    h.click_with(forge, "base:torch", 1);
    h.set(hub, h.id("base:windmill-rotor-8").into());
    let coals = |h: &Harness| match h.layer(forge).fires[&forge.local()] {
        FireState::Forge(coals) => coals,
        ref other => panic!("{other:?}"),
    };
    h.pump(6);
    assert_eq!(h.engine([3, 4, 0]), EngineState::Starting);
    assert!(!coals(&h).is_blown(h.hours()));
    h.wait(40.);
    assert_eq!(h.engine([3, 4, 0]), EngineState::Working);
    let heat = coals(&h).heat;
    assert!(heat > 1000., "{heat}");
    assert!(h.praise().contains(&Feat::Draft));
    assert!(!h.praise().contains(&Feat::Blow));
    // The hub stands still, and the last breath does not last long.
    h.set(hub, h.id("base:windmill-rotor").into());
    h.wait(40.);
    assert!(!coals(&h).is_blown(h.hours()));
}

/// A press squeezes berries into the barrel below, and stops when that is full or gone. Hands do
/// the same at the old one.
#[test]
fn juice_runs_into_a_barrel() {
    let mut h = Harness::windy();
    h.player(0).mode = GameMode::Survival;
    h.rig(&[
        ([0, 30, 1], "windmill-rotor-8"),
        ([0, 30, 0], "angle-gear"),
        ([0, 27, 0], "planks"),
        ([0, 28, 0], "planks"),
        ([0, 29, 0], "screw-press"),
    ]);
    let press = h.aloft([0, 29, 0]);
    h.charge(press, 0, "blueberry", 64);
    h.wait(3.);
    let state = h.engine([0, 29, 0]);
    assert_eq!(state, EngineState::Lacks(Hitch::Tub));
    let barrel = h.aloft([0, 28, 0]);
    h.set(barrel, h.id("base:barrel").into());
    h.wait(30.);
    let liquid = h.cask(barrel).liquid.expect("some juice");
    assert_eq!(liquid.item, h.item("base:liquid-juice"));
    let berries = h.holds(press, "blueberry");
    assert_eq!(u32::from(berries) + 2 * u32::from(liquid.count), 64);
    assert!(liquid.count >= 5, "{}", liquid.count);
    assert!(h.praise().contains(&Feat::Press));
    // There is a lid on it now.
    h.charge(press, 0, "blueberry", 9);
    let mut cask = h.cask(barrel);
    cask.seal(h.hours());
    h.put_cask(barrel, cask);
    h.wait(3.);
    let state = h.engine([0, 29, 0]);
    assert_eq!(state, EngineState::Lacks(Hitch::Tub));

    let (mut h, pos) = Harness::workshop("oil-press", "blueberry", 5);
    h.toil(pos, Hotbar(0), 7.);
    assert_eq!(h.owned(0, "base:blueberry"), 5, "nothing catches the juice");
    let below = BlockPos(pos.0 - IVec3::Y);
    h.set(below, h.id("base:barrel").into());
    h.toil(pos, Hotbar(0), 7.);
    assert_eq!(h.owned(0, "base:blueberry"), 1);
    let liters = h.cask(below).liters();
    assert_eq!(liters, 2);
    let mut water = Barrel::default();
    water.fill(h.stack("base:liquid-water", 5), 50);
    h.put_cask(below, water);
    h.in_hand(0, "base:blueberry", 2);
    h.toil(pos, Hotbar(0), 4.);
    assert_eq!(h.cask(below), water, "no juice in the water");
    assert_eq!(h.owned(0, "base:blueberry"), 2);
}

/// Bearings run dry after some days and cost more, until one lump of grease does the nearest of
/// them again. Without the rule of the world nothing ever wears.
#[test]
fn parts_need_some_care() {
    for wears in [true, false] {
        let mut h = Harness::windy();
        h.rules().wear = wears;
        let mut parts = vec![
            ([0, 3, 12], "windmill-rotor-8"),
            ([1, 3, -12], "water-wheel-east"),
            ([0, 3, -12], "angle-gear"),
        ];
        parts.extend(
            (-11..=11).map(|z| {
                ([0, 3, z], if z % 2 == 0 { "bearing" } else { "axle" })
            }),
        );
        parts.extend((-10..=10).step_by(2).map(|z| ([0, 2, z], "planks")));
        h.rig(&parts);
        h.wait(4.);
        let count = |h: &Harness, code: &str| {
            let all = parts.iter().map(|it| h.code(h.aloft(it.0)));
            all.filter(|it| *it == code).count()
        };
        assert_eq!((count(&h, "bearing"), count(&h, "bearing-dry")), (11, 0));
        h.jump_to(h.hours() + 11. * 24.);
        h.wait(4.);
        assert_eq!(count(&h, "bearing"), 11);
        h.jump_to(h.hours() + 2. * 24.);
        h.wait(4.);
        let dry = if wears { 11 } else { 0 };
        assert_eq!(count(&h, "bearing-dry"), dry, "{wears}");
        assert_eq!(h.turning().networks, 1);
        if wears {
            h.player(0).mode = GameMode::Survival;
            let pos = h.aloft([0, 3, 0]);
            h.move_player(pos.0.as_dvec3() + DVec3::new(2., -1., 0.5));
            h.in_hand(0, "base:fat", 3);
            h.toil(pos, Hotbar(0), 0.8);
            assert_eq!(h.owned(0, "base:fat"), 2);
            assert_eq!(count(&h, "bearing-dry"), 3, "eight of eleven");
            assert_eq!(h.code(h.aloft([0, 3, 10])), "bearing-dry");
            assert_eq!(h.heard(Noise::Grease), 1);
            assert!(h.praise().contains(&Feat::Tend));
            h.player(0).mode = GameMode::Creative;
        }
        // The mud in the wheel comes next, and then the sails.
        h.jump_to(h.hours() + 4. * 24.);
        h.wait(4.);
        let wheel = h.aloft([1, 3, -12]);
        let muddy = h.code(wheel) == "water-wheel-silted-east";
        assert_eq!(muddy, wears);
        h.jump_to(h.hours() + 8. * 24.);
        h.wait(4.);
        let hub = h.aloft([0, 3, 12]);
        assert_eq!(h.code(hub) == "windmill-rotor-8-worn", wears);
        if wears {
            h.player(0).mode = GameMode::Survival;
            for (pos, held, fresh) in [
                (wheel, None, "water-wheel-east"),
                (hub, Some("base:windmill-sail"), "windmill-rotor-8"),
            ] {
                let near = DVec3::new(0.5, -1., 2.5);
                h.move_player(pos.0.as_dvec3() + near);
                h.player(0).inventory.hotbar[0] = None;
                match held {
                    Some(code) => {
                        h.in_hand(0, code, 1);
                        h.toil(pos, Hotbar(0), 1.2);
                    },
                    None => {
                        h.interact(0, pos, Hotbar(0));
                        h.pump(3);
                    },
                }
                assert_eq!(h.code(pos), fresh);
            }
        }
    }
}

/// A belt frays on its pulleys and slips sooner then. A click with new ones replaces it, and the
/// old ones are worth something.
#[test]
fn belts_fray_and_get_replaced() {
    let mut h = Harness::windy();
    h.rig(&[([0, 30, 0], "pulley"), ([0, 24, 0], "pulley")]);
    h.tie([[0, 30, 0], [0, 24, 0]], "leather-belt");
    // Nobody goes hungry over the weeks.
    h.player(0).mode = GameMode::Creative;
    let ends = [[0, 30, 0], [0, 24, 0]].map(|at| h.aloft(at));
    let worn = h.item("base:worn-leather-belt");
    let new = h.item("base:leather-belt");
    let strap = |h: &Harness| {
        ends.map(|at| {
            let strung = h.layer(at).strap(at.local()).expect("a belt");
            (strung.stack.item, strung.stack.count)
        })
    };
    h.jump_to(h.hours() + 23. * 24.);
    h.wait(4.);
    assert_eq!(strap(&h), [(new, 2); 2]);
    h.jump_to(h.hours() + 2. * 24.);
    h.wait(4.);
    assert_eq!(strap(&h), [(worn, 2); 2]);
    h.player(0).mode = GameMode::Survival;
    h.move_player(ends[0].0.as_dvec3() + DVec3::new(0.5, -1., 2.5));
    h.in_hand(0, "base:leather-belt", 3);
    h.interact(0, ends[0], Hotbar(0));
    h.pump(3);
    assert_eq!(strap(&h), [(new, 2); 2]);
    let owned = ["base:leather-belt", "base:worn-leather-belt"]
        .map(|code| h.owned(0, code));
    assert_eq!(owned, [1, 2]);
    assert!(h.praise().contains(&Feat::Tend));
    // It is as good as new for as many days again.
    h.player(0).mode = GameMode::Creative;
    h.jump_to(h.hours() + 20. * 24.);
    h.wait(4.);
    assert_eq!(strap(&h), [(new, 2); 2]);
}

/// A pump that fills the far end of the channel below its own wheel keeps nothing going, wherever
/// the wheel stands. The lake has to reach that end by itself.
#[test]
fn a_pump_never_turns_its_own_wheel() {
    for x in [20, 24] {
        let mut h = Harness::windy();
        h.lake_aloft([-25, 34, 0], "water-fresh");
        // A second lake above only starts it.
        h.lake_aloft([x - 5, 38, 0], "water-fresh");
        let mut parts = vec![
            ([x, 36, 0], "water-wheel"),
            ([x, 36, 1], "angle-gear"),
            ([x, 35, 1], "large-gear-upright"),
            ([x + 2, 35, 1], "pinion-upright"),
            ([x + 2, 34, 1], "screw-pump"),
            ([x + 2, 33, 1], "water-fresh"),
        ];
        parts.extend((x - 4..=x).map(|at| ([at, 38, 0], "water-channel")));
        parts.extend((-24..=26).map(|at| ([at, 34, 0], "water-channel")));
        h.rig(&parts);
        h.wait(12.);
        let end = h.aloft([26, 34, 0]);
        assert!(h.code(end).contains("wet"), "{}", h.code(end));
        assert!(h.wheels()[0].site.over);
        h.set(h.aloft([x - 3, 38, 0]), BlockId::AIR.into());
        h.wait(5.);
        // The pump still runs out, but its water counts for nothing.
        assert!(h.code(end).contains("wet"));
        let site = h.wheels()[0].site;
        assert_eq!((site.over, site.flaw()), (false, Some(WaterFlaw::Still)));
        h.wait(50.);
        assert_eq!(h.turning().rpm, 0.);
        assert!(!h.code(end).contains("wet"));
    }
}

/// A wheel stands still while some of its channel is out of memory, instead of living on what
/// it knew before. Beyond the ceiling of the world there is nothing to wait for.
#[test]
fn a_wheel_needs_all_of_its_channel() {
    let mut h = Harness::windy();
    let seam = -(h.aloft([0, 0, 0]).0.x.rem_euclid(32));
    h.lake_aloft([seam + 7, 28, 2], "water-fresh");
    let mut parts = vec![
        ([0, 30, 0], "water-wheel"),
        ([seam, 28, 1], "water-channel"),
    ];
    parts.extend((seam..=4).map(|x| ([x, 28, 0], "water-channel")));
    h.rig(&parts);
    h.wait(8.);
    assert!(h.wheels()[0].kw > 0.);
    let beyond = h.aloft([seam - 1, 28, 0]).chunk();
    let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
    let layer = chunks.0.remove(&beyond).expect("resident layer");
    h.set(h.aloft([5, 28, 0]), h.id("base:planks").into());
    h.wait(8.);
    let blind = h.wheels()[0];
    assert_eq!((blind.kw, blind.site.flaw()), (0., Some(WaterFlaw::Unseen)));
    let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
    chunks.0.insert(beyond, layer);
    h.wait(4.);
    assert_eq!(h.wheels()[0].site.flaw(), Some(WaterFlaw::Still));

    let mut h = Harness::windy();
    let y = WORLD_HEIGHT - 2 - h.aloft([0, 0, 0]).0.y;
    h.lake_aloft([-5, y - 2, 0], "water-fresh");
    let mut parts = vec![([0, y, 0], "water-wheel")];
    parts.extend((-4..=3).map(|x| ([x, y - 2, 0], "water-channel")));
    h.rig(&parts);
    h.wait(6.);
    assert!(h.wheels()[0].kw > 0.);
    h.set(h.aloft([-3, y - 2, 0]), BlockId::AIR.into());
    h.wait(6.);
    assert_eq!(h.wheels()[0].site.flaw(), Some(WaterFlaw::Dry));
}

/// A pump that has got too heavy for its shaft brings no water, however fast that turns without
/// it.
#[test]
fn a_shed_pump_runs_dry() {
    let mut h = Harness::windy();
    h.lake_aloft([-5, 38, 1], "water-fresh");
    let mut parts = vec![
        ([0, 36, 1], "water-wheel"),
        ([0, 36, 0], "angle-gear"),
        ([0, 35, 0], "large-gear-upright"),
        ([2, 35, 0], "pinion-upright"),
        ([2, 34, 0], "large-gear-upright"),
        ([4, 34, 0], "pinion-upright"),
        ([4, 33, 0], "screw-pump"),
        ([5, 33, 0], "water-channel"),
        ([4, 32, 0], "water-fresh"),
    ];
    parts.extend((-4..=0).map(|x| ([x, 38, 1], "water-channel")));
    h.rig(&parts);
    h.wait(12.);
    let [top, end] = [[4, 33, 0], [5, 33, 0]].map(|at| h.aloft(at));
    assert_eq!(h.code(top), "screw-pump-pouring");
    let mut more: Vec<_> =
        (26..33).map(|y| ([4, y, 0], "screw-pump")).collect();
    more.push(([4, 25, 0], "water-fresh"));
    h.rig(&more);
    h.wait(40.);
    assert_eq!(h.engine([4, 33, 0]), EngineState::Slow);
    assert!(h.turning().rpm > 3.);
    assert_eq!(h.code(top), "screw-pump");
    assert!(!h.code(end).contains("wet"));
}

/// Whoever shuts the gate beside a pump keeps the water, even if the pump could pour it out on
/// another side. A single part drinks from a channel below it.
#[test]
fn a_shut_gate_keeps_the_water() {
    let mut h = Harness::windy();
    h.tower([0, 36, 0], true);
    h.rig(&[
        ([2, 34, 0], "screw-pump"),
        ([2, 33, 0], "water-channel"),
        ([1, 33, 0], "water-fresh"),
        ([3, 34, 0], "sluice-gate-open-east"),
        ([4, 34, 0], "water-channel"),
    ]);
    h.wait(10.);
    let [lake, gate, end] =
        [[1, 33, 0], [3, 34, 0], [4, 34, 0]].map(|at| h.aloft(at));
    assert!(h.code(end).contains("wet"), "{:?}", h.engine([2, 34, 0]));
    h.set(gate, h.id("base:sluice-gate-east").into());
    h.wait(18.);
    let state = h.engine([2, 34, 0]);
    assert_eq!(state, EngineState::Lacks(Hitch::Shut));
    assert!(!h.code(end).contains("wet"));
    assert_eq!(h.code(lake), "water-fresh");
    h.set(gate, h.id("base:sluice-gate-open-east").into());
    h.wait(5.);
    assert_eq!(h.engine([2, 34, 0]), EngineState::Working);
    assert!(h.code(end).contains("wet"));
}

/// The water of a pump that stands still does not last longer because somebody saves the world,
/// and nobody learns anything from watching it stop.
#[test]
fn a_lull_ends_after_a_restart() {
    let mut h = Harness::windy();
    h.tower([0, 36, 0], true);
    h.rig(&[
        ([2, 34, 0], "screw-pump"),
        ([2, 33, 0], "water-fresh"),
        ([3, 34, 0], "water-channel"),
    ]);
    h.wait(12.);
    let top = h.aloft([2, 34, 0]);
    assert_eq!(h.code(top), "screw-pump-pouring");
    assert!(!h.praise().contains(&Feat::Pump), "no goals in creative");
    h.set(h.aloft([2, 33, 0]), BlockId::AIR.into());
    h.wait(23.);
    assert_eq!(h.code(top), "screw-pump-pouring");
    let mut h = h.restart();
    h.player(0).mode = GameMode::Survival;
    h.wait(2.);
    assert_eq!(h.code(top), "screw-pump-pouring");
    h.wait(6.);
    assert_eq!(h.code(top), "screw-pump");
    assert!(!h.praise().contains(&Feat::Pump));
    // Whoever only comes along while it pumps learns it.
    h.player(0).mode = GameMode::Creative;
    h.set(h.aloft([2, 33, 0]), h.id("base:water-fresh").into());
    h.wait(8.);
    assert_eq!(h.code(top), "screw-pump-pouring");
    h.player(0).mode = GameMode::Survival;
    h.wait(6.);
    assert!(h.praise().contains(&Feat::Pump));
}

/// Nobody pumps the water of a village away.
#[test]
fn pumps_leave_the_water_of_others() {
    let (mut h, theirs, free) = Harness::border(35);
    h.player(0).mode = GameMode::Creative;
    for ([x, y, z], code) in [
        ([2, 4, 1], "windmill-rotor-8"),
        ([2, 4, 0], "angle-gear"),
        ([2, 3, 0], "large-gear-upright"),
        ([0, 3, 0], "pinion-upright"),
        ([0, 2, 0], "screw-pump"),
        ([0, 1, 0], "screw-pump"),
        ([0, 0, 0], "screw-pump"),
    ] {
        let pos = BlockPos(free.0 + IVec3::new(x, y, z));
        h.put_up(pos, &format!("base:{code}"));
    }
    h.put_up(theirs, "base:water-fresh");
    h.wait(20.);
    assert_eq!(h.code(theirs), "water-fresh");
    let engines = h.turning().engines;
    let states: Vec<_> = engines.iter().map(|it| it.state).collect();
    assert_eq!(states, [EngineState::Lacks(Hitch::Claimed)]);
}

/// Snow comes and goes, and makes the sails below it neither older nor younger.
#[test]
fn snow_keeps_the_age_of_sails() {
    let mut h = Harness::windy();
    let corner = h.aloft([0, 0, 0]).0;
    let at = BlockPos(corner.with_y(WORLD_HEIGHT - 6));
    let start = h.snowy_spell(at, 5);
    h.jump_to(start - 540.);
    h.put_up(at, "base:windmill-rotor-8");
    // No storm takes any sails off while a brake holds them.
    h.put_up(BlockPos(at.0 - IVec3::Z), "base:brake-set");
    h.wait(5.);
    let since = |h: &Harness| h.layer(at).tended.get(&at.local()).copied();
    let built = since(&h).expect("the hour of its sails");
    for hour in 0..=4 {
        h.jump_to(start + f64::from(hour));
        h.wait(4.);
    }
    assert_eq!(h.code(at), "windmill-rotor-8-snowy");
    assert_eq!(since(&h), Some(built));
    h.move_player(at.0.as_dvec3() + DVec3::new(0.5, -1., 2.5));
    h.player(0).inventory.hotbar[0] = None;
    h.interact(0, at, Hotbar(0));
    h.pump(4);
    assert_eq!(h.code(at), "windmill-rotor-8");
    assert_eq!(since(&h), Some(built));
    // What has fallen before does not cover them again right away.
    h.wait(4.);
    assert_eq!(h.code(at), "windmill-rotor-8");
}

/// A pump whose shaft leads into land that is out of memory stands still like any other one, and
/// its water runs out.
#[test]
fn a_pump_at_the_edge_runs_dry() {
    let mut h = Harness::windy();
    h.tower([0, 36, 8], true);
    h.rig(&[
        ([2, 34, 8], "screw-pump"),
        ([2, 33, 8], "water-fresh"),
        ([3, 34, 8], "water-channel"),
    ]);
    h.wait(12.);
    let [top, foot] = [[2, 34, 8], [2, 33, 8]].map(|at| h.aloft(at));
    assert_eq!(h.code(top), "screw-pump-pouring");
    let seam = h.aloft([0, 0, 8]).0.z.rem_euclid(32);
    let beyond = h.aloft([0, 36, 7 - seam]).chunk();
    let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
    chunks.0.remove(&beyond).expect("resident layer");
    let shaft: Vec<_> = (1..=seam).map(|z| ([0, 36, 8 - z], "axle")).collect();
    h.rig(&shaft);
    h.set(foot, BlockId::AIR.into());
    h.wait(20.);
    assert_eq!(h.turning().trouble, Some(Trouble::Edge));
    assert_eq!(h.code(top), "screw-pump-pouring");
    h.wait(15.);
    assert_eq!(h.code(top), "screw-pump");
}

/// Whoever shuts a gate beside a pump keeps every last bit of a pool, even in the moment before
/// the next one goes. Of a pool that goes on out of sight nobody can say how large it is.
#[test]
fn a_gate_stops_a_pump_at_once() {
    let pit = || {
        let mut h = Harness::windy();
        h.tower([0, 36, 0], true);
        h.rig(&[
            ([2, 34, 0], "screw-pump"),
            ([2, 33, 0], "screw-pump"),
            ([2, 32, 0], "water-fresh"),
            ([3, 32, 0], "water-fresh"),
        ]);
        h
    };
    let mut h = pit();
    let last = h.aloft([3, 32, 0]);
    let mut ticks = 0;
    while h.code(last) == "water-fresh" {
        h.pump(1);
        ticks += 1;
        assert!(ticks < 400);
    }
    // A wall on all sides does the same.
    for (code, hitch) in [
        ("sluice-gate-east", Hitch::Shut),
        ("granite", Hitch::Walled),
    ] {
        let mut h = pit();
        for way in [[1, 34, 0], [2, 34, 1], [2, 34, -1]] {
            h.put_up(h.aloft(way), "base:granite");
        }
        h.pump(ticks - 2);
        h.put_up(h.aloft([3, 34, 0]), &format!("base:{code}"));
        h.wait(4.);
        assert_eq!(h.code(last), "water-fresh");
        let state = h.engine([2, 34, 0]);
        assert_eq!(state, EngineState::Lacks(hitch));
    }

    let mut h = Harness::windy();
    let seam = -(h.aloft([0, 0, 0]).0.x.rem_euclid(32));
    h.rig(&[
        ([seam, 40, 0], "screw-pump"),
        ([seam, 39, 0], "water-fresh"),
    ]);
    let beyond = h.aloft([seam - 1, 39, 0]).chunk();
    let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
    chunks.0.remove(&beyond).expect("resident layer");
    h.wait(12.);
    let state = h.engine([seam, 40, 0]);
    assert_eq!(state, EngineState::Lacks(Hitch::Unseen));
}

/// Taking some sails off and putting them back makes the others no younger, and those below snow
/// wear out on the same day as all others.
#[test]
fn sails_keep_their_age() {
    let mut h = Harness::windy();
    let hub = h.aloft([0, 30, 0]);
    h.put_up(hub, "base:windmill-rotor-8");
    h.put_up(BlockPos(hub.0 - IVec3::Z), "base:brake-set");
    h.wait(4.);
    let since = |h: &Harness| h.layer(hub).tended.get(&hub.local()).copied();
    let built = since(&h).expect("the hour of its sails");
    h.player(0).mode = GameMode::Creative;
    h.jump_to(h.hours() + 20. * 24.);
    h.wait(4.);
    h.player(0).mode = GameMode::Survival;
    h.move_player(hub.0.as_dvec3() + DVec3::new(0.5, -1., 2.5));
    h.player(0).inventory.hotbar[0] = None;
    h.interact(0, hub, Hotbar(0));
    h.pump(4);
    assert_eq!(h.code(hub), "windmill-rotor-4");
    assert_eq!(since(&h), Some(built));
    h.in_hand(0, "base:windmill-sail", 4);
    h.toil(hub, Hotbar(0), 2.5);
    assert_eq!(h.code(hub), "windmill-rotor-8");
    assert_eq!(since(&h), Some(built));
    h.put_up(hub, "base:windmill-rotor-8-snowy");
    h.layer_mut(hub).tended.insert(hub.local(), built);
    h.player(0).mode = GameMode::Creative;
    h.jump_to(f64::from(built) + 24. * 24. + 1.);
    h.wait(4.);
    assert_eq!(h.code(hub), "windmill-rotor-8-worn");
}

/// A dry wheel shows nobody how water turns one, even if another one far away on the same shaft
/// does.
#[test]
fn a_dry_wheel_teaches_nothing() {
    let mut h = Harness::windy();
    let far = 68;
    h.lake_aloft([-5, 32, far], "water-fresh");
    let mut parts =
        vec![([0, 30, far], "water-wheel"), ([0, 30, 0], "water-wheel")];
    parts.extend((-4..=0).map(|x| ([x, 32, far], "water-channel")));
    parts.extend((1..far).map(|z| ([0, 30, z], "axle")));
    h.rig(&parts);
    h.wait(8.);
    let kw = h.wheels().iter().map(|it| it.kw).collect::<Vec<_>>();
    assert!(kw[0] == 0. && kw[1] > 1., "{kw:?}");
    h.player(0).mode = GameMode::Survival;
    h.wait(7.);
    assert!(!h.praise().contains(&Feat::Wheel));
}

/// A pump that loses its water before it has ever brought any does not begin with some of its own.
#[test]
fn a_pump_needs_water_to_begin() {
    let mill = || {
        let mut h = Harness::windy();
        h.rig(&[
            ([2, 34, 0], "screw-pump"),
            ([2, 33, 0], "water-fresh"),
            ([3, 34, 0], "water-channel"),
            ([0, 36, 1], "windmill-rotor"),
            ([0, 36, 0], "angle-gear"),
            ([0, 35, 0], "large-gear-upright"),
            ([2, 35, 0], "pinion-upright"),
        ]);
        h.wait(4.);
        h.put_up(h.aloft([0, 36, 1]), "base:windmill-rotor-8");
        h
    };
    let mut h = mill();
    let top = h.aloft([2, 34, 0]);
    let mut ticks = 0;
    while h.code(top) == "screw-pump" {
        h.pump(1);
        ticks += 1;
        assert!(ticks < 200);
    }
    for before in [1, ticks / 2, ticks] {
        let mut h = mill();
        h.pump(ticks - before);
        assert_eq!(h.code(top), "screw-pump");
        h.set(h.aloft([2, 33, 0]), BlockId::AIR.into());
        for _ in 0..40 {
            h.pump(1);
            assert_eq!(h.code(top), "screw-pump", "{before}");
        }
    }
}

/// Sails that somebody mends in the snow have not been out in it before.
#[test]
fn mended_sails_begin_without_snow() {
    let mut h = Harness::windy();
    let corner = h.aloft([0, 0, 0]).0;
    let at = BlockPos(corner.with_y(WORLD_HEIGHT - 6));
    let start = h.snowy_spell(at, 6);
    h.jump_to(start - 30.);
    h.put_up(at, "base:windmill-rotor-8");
    h.put_up(BlockPos(at.0 - IVec3::Z), "base:brake-set");
    h.wait(4.);
    h.put_up(at, "base:windmill-rotor-8-worn");
    h.wait(4.);
    h.jump_to(start + 5.);
    h.wait(4.);
    assert_eq!(h.code(at), "windmill-rotor-8-worn");
    h.player(0).mode = GameMode::Survival;
    h.move_player(at.0.as_dvec3() + DVec3::new(0.5, -1., 2.5));
    h.in_hand(0, "base:windmill-sail", 1);
    h.toil(at, Hotbar(0), 1.2);
    assert_eq!(h.code(at), "windmill-rotor-8");
    h.wait(4.);
    assert_eq!(h.code(at), "windmill-rotor-8");
}

/// The water of a pump only lasts longer once somebody has seen it bring some again: neither a
/// shaft that starts without any, nor another part on top of the pump, begins anew.
#[test]
fn a_dry_pump_never_begins_anew() {
    let mill = || {
        let mut h = Harness::windy();
        h.tower([0, 36, 0], true);
        h.rig(&[
            ([2, 34, 0], "screw-pump"),
            ([2, 33, 0], "water-fresh"),
            ([3, 34, 0], "water-channel"),
        ]);
        h.wait(12.);
        let top = h.aloft([2, 34, 0]);
        assert_eq!(h.code(top), "screw-pump-pouring");
        h
    };
    let mut h = mill();
    let [top, foot, hub] =
        [[2, 34, 0], [2, 33, 0], [0, 36, 1]].map(|at| h.aloft(at));
    h.set(hub, h.id("base:windmill-rotor").into());
    h.wait(22.);
    assert_eq!(h.code(top), "screw-pump-pouring");
    h.set(hub, h.id("base:windmill-rotor-8").into());
    h.pump(2);
    h.set(foot, BlockId::AIR.into());
    h.wait(11.);
    assert_eq!(h.code(top), "screw-pump");

    // It hangs on a shaft from below, so that there is room above.
    let mut h = Harness::windy();
    h.rig(&[
        ([0, 30, 1], "windmill-rotor-8"),
        ([0, 30, 0], "angle-gear"),
        ([0, 31, 0], "large-gear-upright"),
        ([2, 31, 0], "pinion-upright"),
        ([2, 32, 0], "screw-pump"),
        ([1, 32, 0], "water-fresh"),
        ([3, 32, 0], "water-channel"),
    ]);
    h.wait(12.);
    let [old, new, lake] =
        [[2, 32, 0], [2, 33, 0], [1, 32, 0]].map(|at| h.aloft(at));
    assert_eq!(h.code(old), "screw-pump-pouring");
    h.rig(&[([3, 33, 0], "water-channel")]);
    h.set(lake, BlockId::AIR.into());
    h.wait(3.);
    h.put_up(new, "base:screw-pump");
    for _ in 0..100 {
        h.pump(1);
        assert_eq!(h.code(new), "screw-pump");
    }
    assert_eq!(h.code(old), "screw-pump");
    // With real water the new one soon takes over.
    h.set(lake, h.id("base:water-fresh").into());
    h.wait(4.);
    assert_eq!(h.code(new), "screw-pump-pouring");
}

/// A pump that gets its water back in time goes on without a break.
#[test]
fn water_that_comes_back_in_time_goes_on() {
    let mut h = Harness::windy();
    h.tower([0, 36, 0], true);
    h.rig(&[
        ([2, 34, 0], "screw-pump"),
        ([2, 33, 0], "water-fresh"),
        ([3, 34, 0], "water-channel"),
    ]);
    h.wait(12.);
    let [top, foot] = [[2, 34, 0], [2, 33, 0]].map(|at| h.aloft(at));
    h.set(foot, BlockId::AIR.into());
    let mut ticks = 0;
    while h.code(top) == "screw-pump-pouring" {
        h.pump(1);
        ticks += 1;
        assert!(ticks < 700);
    }
    for early in [30, 15, 5] {
        h.set(foot, h.id("base:water-fresh").into());
        h.wait(8.);
        assert_eq!(h.code(top), "screw-pump-pouring");
        h.set(foot, BlockId::AIR.into());
        h.pump(ticks - 20 - early);
        h.set(foot, h.id("base:water-fresh").into());
        for tick in 0..60 {
            h.pump(1);
            assert_eq!(h.code(top), "screw-pump-pouring", "{early} {tick}");
        }
    }
}

/// Two wheels at two lakes never end up at the same one because somebody walks away from the far
/// end of the nearer lake. At most one of them waits until that is back.
#[test]
fn a_wheel_stays_at_its_lake() {
    let mut h = Harness::windy();
    let base = h.aloft([0, 0, 0]).0;
    let [x, z] = [-base.x.rem_euclid(32), 1 - base.z.rem_euclid(32)];
    let mut parts = vec![
        ([x + 28, 30, z], "water-wheel"),
        ([x + 10, 30, z + 12], "water-wheel-east"),
    ];
    for (a, b) in (0..8).flat_map(|a| (0..8).map(move |b| (a, b))) {
        parts.push(([x + 1 + a, 32, z + b], "water-fresh"));
        parts.push(([x + 12 + a, 32, z - 8 + b], "water-fresh"));
    }
    parts.extend((9..=28).map(|a| ([x + a, 32, z], "water-channel")));
    parts.extend((1..=12).map(|b| ([x + 10, 32, z + b], "water-channel")));
    h.rig(&parts);
    h.wait(7.);
    let good = |h: &mut Harness| {
        let wheels = h.wheels();
        let both = wheels.len() == 2;
        both && wheels.iter().all(|it| it.kw > 1. && it.site.sharers == 1)
    };
    assert!(good(&mut h));
    let beyond = h.aloft([x + 14, 32, z - 8]).chunk();
    let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
    let layer = chunks.0.remove(&beyond).expect("resident layer");
    for _ in 0..4 {
        h.wait(3.);
        let wheels = h.wheels();
        assert!(wheels.iter().all(|it| it.site.sharers == 1), "{wheels:?}");
    }
    let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
    chunks.0.insert(beyond, layer);
    h.wait(4.);
    assert!(good(&mut h));
}

/// A pump that has got too heavy for its shaft while it had no water gets none for free once that
/// is back.
#[test]
fn a_weak_shaft_gets_no_water_for_free() {
    // Tell when the water stops if some is back a while before.
    let stops = |back: Option<u32>| {
        let mut h = Harness::windy();
        h.lake_aloft([-5, 38, 1], "water-fresh");
        let mut parts = vec![
            ([0, 36, 1], "water-wheel"),
            ([0, 36, 0], "angle-gear"),
            ([0, 35, 0], "large-gear-upright"),
            ([2, 35, 0], "pinion-upright"),
            ([2, 34, 0], "large-gear-upright"),
            ([4, 34, 0], "pinion-upright"),
            ([4, 33, 0], "screw-pump"),
            ([5, 33, 0], "water-channel"),
            ([4, 29, 0], "water-fresh"),
        ];
        parts.extend((30..33).map(|y| ([4, y, 0], "screw-pump")));
        parts.extend((-4..=0).map(|x| ([x, 38, 1], "water-channel")));
        h.rig(&parts);
        h.wait(12.);
        let [top, foot] = [[4, 33, 0], [4, 29, 0]].map(|at| h.aloft(at));
        assert_eq!(h.code(top), "screw-pump-pouring");
        h.set(foot, BlockId::AIR.into());
        // Another wheel takes half of the water.
        h.rig(&[
            ([-2, 38, 2], "water-channel"),
            ([-2, 38, 3], "water-channel"),
            ([-2, 38, 4], "water-channel"),
            ([-2, 36, 4], "water-wheel-east"),
        ]);
        let mut ticks = 0;
        while h.code(top) == "screw-pump-pouring" {
            if back == Some(ticks) {
                h.set(foot, h.id("base:water-fresh").into());
            }
            h.pump(1);
            ticks += 1;
            assert!(ticks < 900);
        }
        h.wait(2.);
        (ticks, h.engine([4, 33, 0]))
    };
    let (dry, _) = stops(None);
    for early in [3, 8, 15] {
        let (ticks, state) = stops(Some(dry - early));
        assert_eq!(state, EngineState::Slow);
        assert!(ticks <= dry + 4, "{early}: {dry} {ticks}");
    }
}
