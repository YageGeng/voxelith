//! Put up windmills, grind and saw with them, and break them.
use std::time::Duration;

use bevy::{math::DVec3, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, ChestSlots, Feat, GameMode,
    HeldSlot::Hotbar, LocalIndex, PowerPart, SiteFlaw, Trouble,
};
use voxelith_protocol::{
    EngineState, EngineView, Hold, HoldUse, MillView, Noise, ShaftPace,
    ShaftParts,
};

use super::harness::{Harness, NOON, TestWorld};

/// How a mill turns, as a client sees it.
#[derive(TypedBuilder)]
pub(crate) struct Seen {
    #[builder(default)]
    pub(crate) rpm: f32,
    #[builder(default)]
    pub(crate) trouble: Option<Trouble>,
    #[builder(default)]
    pub(crate) mills: Vec<MillView>,
    #[builder(default)]
    pub(crate) engines: Vec<EngineView>,
    /// How many parts there are, in how many networks.
    #[builder(default)]
    pub(crate) parts: usize,
    #[builder(default)]
    pub(crate) networks: usize,
}

impl Harness {
    /// Stand in the middle of flat land in creative mode, with nobody else around.
    pub(crate) fn windy() -> Self {
        Self::meadow(NOON, 1, &[])
    }

    /// Name a cell above the meadow.
    pub(crate) fn aloft(&self, [x, y, z]: [i32; 3]) -> BlockPos {
        BlockPos(BlockPos::from(self.spawn).0 + IVec3::new(x, y, z))
    }

    /// Put several blocks up at once.
    pub(crate) fn rig(&mut self, parts: &[([i32; 3], &str)]) {
        for &(at, code) in parts {
            let pos = self.aloft(at);
            self.put_up(pos, &format!("base:{code}"));
        }
        self.pump(8);
    }

    /// Put up a mill with its gears in the air, and a stone below its pinion.
    fn mill(&mut self, x: i32, height: i32) -> BlockPos {
        let y = height;
        self.rig(&[
            ([x, y, 1], "windmill-rotor-4"),
            ([x, y, 0], "angle-gear"),
            ([x, y - 1, 0], "axle-upright"),
            ([x, y - 2, 0], "large-gear-upright"),
            ([x + 2, y - 2, 0], "pinion-upright"),
            ([x + 2, y - 3, 0], "millstone"),
        ]);
        self.aloft([x + 2, y - 3, 0])
    }

    /// Fill a slot of a machine, or any container.
    pub(crate) fn charge(
        &mut self,
        pos: BlockPos,
        slot: usize,
        code: &str,
        count: u16,
    ) {
        let stack = self.stack(&format!("base:{code}"), count);
        let chests = &mut self.layer_mut(pos).chests;
        let slots: &mut ChestSlots = chests.entry(pos.local()).or_default();
        *slots.0.get_mut(slot).expect("a slot") = Some(stack);
    }

    /// Count the items of a kind in a machine.
    pub(crate) fn holds(&self, pos: BlockPos, code: &str) -> u16 {
        let item = self.item(&format!("base:{code}"));
        let chest = self.layer(pos).chests.get(&pos.local());
        let stacks = chest.into_iter().flat_map(|it| it.0.iter().flatten());
        stacks.filter(|it| it.item == item).map(|it| it.count).sum()
    }

    /// Wait for some real seconds.
    pub(crate) fn wait(&mut self, seconds: f32) {
        self.pump(Self::ticks(Duration::from_secs_f32(seconds)));
    }

    /// Look at everything that turns through the eyes of the client.
    pub(crate) fn turning(&mut self) -> Seen {
        let world = self.clients.first_mut().expect("a client").world_mut();
        let mut all = world.query::<(&ShaftParts, &ShaftPace)>();
        let mut seen = Seen::builder().build();
        let mut networks = std::collections::BTreeSet::new();
        for (parts, pace) in all.iter(world) {
            assert_eq!(parts.parts.len(), pace.strain.len());
            networks.insert(parts.network);
            seen.parts += parts.parts.len();
            seen.rpm = seen.rpm.max(pace.rpm);
            seen.trouble = seen.trouble.or(pace.trouble);
            seen.mills.extend(&pace.mills);
            seen.engines.extend(&pace.engines);
        }
        seen.networks = networks.len();
        seen
    }
}

/// Up in the wind a mill grinds a whole sack of grain while nobody holds any button, and the
/// same mill between walls takes much longer. The client can tell why.
#[test]
fn a_mill_grinds_by_itself() {
    let mut h = Harness::windy();
    h.player(0).mode = GameMode::Survival;
    let ridge = h.mill(0, 40);
    let valley = h.mill(40, 6);
    // Walls on all sides, close to the sails.
    for y in 0..26 {
        for n in -7..=7 {
            for at in [[40 + n, y, 7], [40 + n, y, -7], [33, y, n], [47, y, n]]
            {
                let pos = h.aloft(at);
                h.stamp(pos, h.id("base:granite"));
            }
        }
    }
    for pos in [ridge, valley] {
        h.charge(pos, 0, "grain", 64);
    }
    h.wait(12.);
    let half = [ridge, valley].map(|pos| h.holds(pos, "flour"));
    assert!(half[0] > 8 && half[1] > 0, "{half:?}");
    assert!(half[0] * 2 > half[1] * 3, "{half:?}");
    let seen = h.turning();
    assert_eq!((seen.parts, seen.networks), (12, 2));
    assert_eq!(seen.trouble, None);
    let working = |it: &EngineView| it.state == EngineState::Working;
    assert!(seen.engines.iter().all(working), "{:?}", seen.engines);
    let find = |x: i32| {
        let hub = h.aloft([x, 0, 0]).0.x;
        *seen.mills.iter().find(|it| it.pos.0.x == hub).unwrap()
    };
    let [high, low] = [0, 40].map(find);
    assert!(high.wind > 1.3 * low.wind, "{high:?} {low:?}");
    assert_eq!(low.site.flaw(), Some(SiteFlaw::Hidden));
    // The stone goes on until the last grain, and then lets the shaft run free.
    h.wait(8.);
    assert_eq!((h.holds(ridge, "grain"), h.holds(ridge, "flour")), (0, 64));
    assert!(h.holds(valley, "grain") > 0);
    h.wait(2.);
    let seen = h.turning();
    let idle = seen.engines.iter().find(|it| it.pos == ridge).unwrap();
    assert_eq!(idle.state, EngineState::Idle);
    assert!(h.praise().contains(&Feat::Grind));
}

/// Four sails at a time go onto the hub and off again, which turns the mill on and off.
#[test]
fn sails_go_on_by_hand() {
    let mut h = Harness::windy();
    h.player(0).mode = GameMode::Survival;
    let hub = h.aloft([1, 1, -2]);
    h.put_up(hub, "base:windmill-rotor-east");
    // The ground is in the way of any sails, but not of the hands.
    h.in_hand(0, "base:windmill-sail", 9);
    let hold = Hold {
        slot: Hotbar(0),
        target: Some(hub),
        press: 1,
    };
    h.send(0, HoldUse::Start(hold));
    h.wait(2.2);
    assert_eq!(h.code(hub), "windmill-rotor-4-east");
    h.wait(3.);
    assert_eq!(h.code(hub), "windmill-rotor-8-east");
    assert_eq!(h.owned(0, "base:windmill-sail"), 1);
    let blocked = h.turning().trouble;
    assert!(matches!(blocked, Some(Trouble::Blocked(_))), "{blocked:?}");
    h.player(0).inventory.hotbar[0] = None;
    h.interact(0, hub, Hotbar(0));
    h.pump(2);
    assert_eq!(h.code(hub), "windmill-rotor-4-east");
    assert_eq!(h.owned(0, "base:windmill-sail"), 4);
}

/// A clutch lets the machine behind it rest while the other one goes on, and a brake holds
/// both of them.
#[test]
fn clutch_and_brake_stop_what_they_should() {
    let mut h = Harness::windy();
    let y = 30;
    h.rig(&[
        ([0, y, 1], "windmill-rotor-8"),
        ([0, y, 0], "brake"),
        ([0, y, -1], "angle-gear"),
        ([0, y - 1, -1], "millstone"),
        ([0, y, -2], "clutch-south"),
        ([0, y, -3], "angle-gear"),
        ([0, y - 1, -3], "millstone"),
    ]);
    let [near, far] = [[0, y - 1, -1], [0, y - 1, -3]].map(|at| h.aloft(at));
    for pos in [near, far] {
        h.charge(pos, 0, "grain", 64);
    }
    h.wait(12.);
    let before = [near, far].map(|pos| h.holds(pos, "flour"));
    assert!(before[0] > 0 && before[1] > 0, "{before:?}");
    assert_eq!(h.turning().networks, 1);
    let clutch = h.aloft([0, y, -2]);
    let spot = h.spawn;
    let up = clutch.0.as_dvec3() + DVec3::new(2.5, 0., 0.5);
    h.move_player(up);
    h.player(0).inventory.hotbar[0] = None;
    h.interact(0, clutch, Hotbar(0));
    h.pump(4);
    assert_eq!(h.code(clutch), "clutch-open-south");
    h.wait(8.);
    let after = [near, far].map(|pos| h.holds(pos, "flour"));
    assert!(after[0] > before[0]);
    assert!(after[1] <= before[1] + 2, "{before:?} {after:?}");
    let seen = h.turning();
    assert_eq!((seen.networks, seen.parts), (2, 7));
    h.interact(0, clutch, Hotbar(0));
    let brake = h.aloft([0, y, 0]);
    h.interact(0, brake, Hotbar(0));
    h.wait(4.);
    let seen = h.turning();
    assert_eq!((seen.rpm, seen.trouble), (0., Some(Trouble::Braked)));
    assert_eq!(seen.networks, 1);
    h.move_player(spot);
}

/// One mill serves a stone and a saw behind a clutch each, and whoever lets go of one of them
/// has the other one work alone. The saw faces any way.
#[test]
fn stone_and_saw_take_turns() {
    let mut h = Harness::windy();
    h.player(0).mode = GameMode::Survival;
    let y = 40;
    h.rig(&[
        ([0, y, 1], "windmill-rotor-8"),
        ([0, y, 0], "angle-gear"),
        ([0, y - 1, 0], "axle-upright"),
        ([0, y - 2, 0], "large-gear-upright"),
        ([2, y - 2, 0], "pinion-upright"),
        ([2, y - 3, 0], "clutch-upright"),
        ([2, y - 4, 0], "millstone"),
        ([-2, y - 2, 0], "pinion-upright"),
        ([-2, y - 3, 0], "large-gear-upright"),
        ([-2, y - 3, -2], "pinion-upright"),
        ([-2, y - 4, -2], "clutch-upright-open"),
        ([-2, y - 5, -2], "angle-gear"),
        ([-2, y - 5, -1], "sawmill-east"),
    ]);
    let [stone, saw] = [[2, y - 4, 0], [-2, y - 5, -1]].map(|at| h.aloft(at));
    h.charge(stone, 0, "grain", 64);
    h.charge(saw, 0, "log-oak", 64);
    let made = |h: &Harness| [h.holds(stone, "flour"), h.holds(saw, "planks")];
    h.wait(10.);
    let first = made(&h);
    assert!(first[0] > 0 && first[1] == 0, "{first:?}");
    assert_eq!(h.praise(), [Feat::Grind]);
    // Both clutches change places.
    let [by_stone, by_saw] =
        [[2, y - 3, 0], [-2, y - 4, -2]].map(|at| h.aloft(at));
    h.move_player(by_stone.0.as_dvec3() + DVec3::new(0.5, -1., 2.5));
    h.interact(0, by_stone, Hotbar(0));
    h.interact(0, by_saw, Hotbar(0));
    h.pump(4);
    assert_eq!(h.code(by_stone), "clutch-upright-open");
    assert_eq!(h.code(by_saw), "clutch-upright");
    let first = made(&h);
    h.wait(12.);
    let then = made(&h);
    assert!(
        then[0] <= first[0] + 4 && then[1] >= 8,
        "{first:?} {then:?}"
    );
    assert_eq!(then[1] % 8, 0);
    assert!(h.praise().contains(&Feat::Saw));
}

/// Nothing gets done while a brake holds the shaft, not even while the sails still run out,
/// and whoever comes late to a mill that works still learns from it.
#[test]
fn a_held_mill_does_nothing() {
    let mut h = Harness::windy();
    h.player(0).mode = GameMode::Survival;
    let home = h.spawn;
    let stone = h.mill(0, 40);
    // So far away nobody notices anything.
    h.move_player(home + DVec3::X * 40.);
    h.pump(4);
    let brake = h.aloft([0, 39, 0]);
    h.wait(6.);
    h.put_up(brake, "base:brake-upright-set");
    h.charge(stone, 0, "grain", 64);
    h.wait(3.);
    assert_eq!((h.holds(stone, "grain"), h.holds(stone, "flour")), (64, 0));
    let seen = h.turning();
    assert_eq!(seen.trouble, Some(Trouble::Braked));
    assert!(seen.engines.iter().all(|it| it.state == EngineState::Held));
    h.move_player(home + DVec3::Y * 200.);
    h.put_up(brake, "base:brake-upright");
    h.wait(8.);
    let early = h.holds(stone, "flour");
    assert!(early > 0 && h.praise().is_empty());
    h.move_player(home);
    h.wait(6.);
    assert!(h.holds(stone, "flour") > early);
    assert_eq!(h.praise(), [Feat::Grind]);
}

/// A block between the sails stops the stone at once, although nobody looks around so often,
/// and the mill goes on as soon as the last one is gone.
#[test]
fn sails_stop_at_the_first_block() {
    let mut h = Harness::windy();
    let stone = h.mill(0, 40);
    h.charge(stone, 0, "grain", 64);
    h.wait(6.);
    let [above, below] = [[0, 43, 1], [1, 38, 1]].map(|at| h.aloft(at));
    let granite = h.id("base:granite");
    h.set(above, granite.into());
    h.pump(4);
    let done = h.holds(stone, "flour");
    assert!(done > 0);
    h.set(below, granite.into());
    h.wait(4.);
    assert_eq!(h.holds(stone, "flour"), done);
    h.set(above, BlockId::AIR.into());
    h.wait(4.);
    assert_eq!(h.holds(stone, "flour"), done);
    assert_eq!(h.turning().trouble, Some(Trouble::Blocked(below)));
    h.set(below, BlockId::AIR.into());
    h.wait(5.);
    assert!(h.holds(stone, "flour") > done);
    assert_eq!(h.turning().trouble, None);
}

/// Snow that falls into the way of a gear stops it, and it goes on after the thaw.
#[test]
fn snow_stops_a_gear() {
    let mut h = Harness::enter(TestWorld::winter(true), 1);
    let shore = |x, y| TestWorld::SHORE.block(LocalIndex::new(x, y, 0));
    for (x, y) in (1..=3).flat_map(|x| (1..=3).map(move |y| (x, y))) {
        h.stamp(shore(x, y), BlockId::AIR);
    }
    h.put_up(shore(2, 2), "base:large-gear");
    h.pump(30);
    assert_eq!((h.turning().parts, h.turning().trouble), (1, None));
    h.advance_shore_to(TestWorld::WINTER + 1.);
    h.pump(30);
    let trouble = h.turning().trouble;
    let Some(Trouble::Blocked(at)) = trouble else {
        panic!("{trouble:?}");
    };
    assert!(h.code(at).starts_with("snow-layer-"));
    h.advance_shore_to(TestWorld::SUMMER);
    h.pump(30);
    assert_eq!(h.turning().trouble, None);
}

/// Somebody who plays with a clutch that leads nowhere gives an overloaded shaft no rest.
#[test]
fn clutches_give_no_rest() {
    let mut h = Harness::windy();
    let y = 28;
    let mut parts = vec![
        ([0, y, 1], "windmill-rotor-8"),
        ([0, y, 0], "axle"),
        ([0, y, -1], "large-gear"),
        ([0, y, -2], "clutch"),
        ([0, y, -3], "axle"),
        ([2, y, -1], "pinion"),
    ];
    for z in 1..=7 {
        parts.push(([2, y, -1 - z], "angle-gear"));
        parts.push(([2, y - 1, -1 - z], "millstone"));
    }
    let mut times = Vec::new();
    for toggles in [false, true] {
        h.rig(&parts);
        for z in 1..=7 {
            let stone = h.aloft([2, y - 1, -1 - z]);
            h.charge(stone, 0, "grain", 64);
        }
        // Wait until it bears too much.
        for _ in 0..400 {
            if matches!(h.turning().trouble, Some(Trouble::Strain(_))) {
                break;
            }
            h.pump(1);
        }
        let heard = h.heard(Noise::Strip);
        let clutch = h.aloft([0, y, -2]);
        let mut ticks = 0_u32;
        while h.heard(Noise::Strip) == heard && ticks < 600 {
            if toggles && ticks % 9 == 0 {
                let open = h.code(clutch) == "clutch-open";
                let next = if open { "clutch" } else { "clutch-open" };
                h.put_up(clutch, &format!("base:{next}"));
            }
            h.pump(1);
            ticks += 1;
        }
        times.push(ticks);
        for &(at, _) in &parts {
            let pos = h.aloft(at);
            h.set(pos, BlockId::AIR.into());
        }
        h.pump(8);
    }
    println!("broken after {times:?} ticks");
    let [idle, busy] = [times[0], times[1]];
    assert!(idle < 600 && busy.abs_diff(idle) <= 6, "{times:?}");
}

/// Too many machines on the slow shaft break one part of it after a warning. Everything else
/// stays, and turns again once the gap is closed.
#[test]
fn a_shaft_breaks_alone_after_a_warning() {
    let mut h = Harness::windy();
    h.player(0).mode = GameMode::Survival;
    let y = 28;
    let mut parts = vec![
        ([0, y, 1], "windmill-rotor-8"),
        ([0, y, 0], "axle"),
        ([0, y, -1], "large-gear"),
        ([2, y, -1], "pinion"),
    ];
    let mut stones = Vec::new();
    for z in 1..=7 {
        parts.push(([2, y, -1 - z], "angle-gear"));
        parts.push(([2, y - 1, -1 - z], "millstone"));
        stones.push([2, y - 1, -1 - z]);
    }
    h.rig(&parts);
    for at in stones {
        let pos = h.aloft(at);
        h.charge(pos, 0, "grain", 64);
    }
    let mut warned = None;
    for _ in 0..40 {
        h.wait(1.);
        let seen = h.turning();
        if h.heard(Noise::Strip) > 0 {
            break;
        }
        warned = warned.or(seen.trouble);
    }
    assert!(matches!(warned, Some(Trouble::Strain(_))), "{warned:?}");
    assert_eq!(h.heard(Noise::Strip), 1);
    let gone = |h: &Harness| {
        let cells = parts.iter().map(|&(at, _)| h.aloft(at));
        cells.filter(|&at| h.block(at) == BlockId::AIR).count()
    };
    assert_eq!(gone(&h), 1);
    assert_eq!(h.drops().len(), 1);
}

/// Nothing turns as long as a part of the network lies in land that is not in memory.
#[test]
fn half_a_network_stands_still() {
    let mut h = Harness::windy();
    let hub = h.aloft([0, 30, 1]);
    h.put_up(hub, "base:windmill-rotor-4");
    // The loaded land ends somewhere in the north.
    let mut at = BlockPos(hub.0 - IVec3::Z);
    let mut length = 0;
    while h.is_loaded(at) {
        h.put_up(at, "base:axle");
        at.0.z -= 1;
        length += 1;
    }
    assert!(length > CHUNK_SIZE);
    h.wait(2.);
    let seen = h.turning();
    assert_eq!((seen.rpm, seen.trouble), (0., Some(Trouble::Edge)));
    // Without the last one the rest is whole.
    h.set(BlockPos(at.0 + IVec3::Z), BlockId::AIR.into());
    h.wait(4.);
    let seen = h.turning();
    assert_eq!(seen.trouble, None);
    assert!(seen.rpm > 1., "{}", seen.rpm);
    // Closer parts turn just as fast, through every column.
    let client = h.clients[0].world_mut();
    let mut all = client.query::<&ShaftPace>();
    let speeds: Vec<_> = all.iter(client).map(|it| it.rpm).collect();
    assert!(speeds.len() > 1);
    assert!(
        speeds.windows(2).all(|it| (it[0] - it[1]).abs() < 0.3),
        "{speeds:?}"
    );
}

/// Shafts lie along the side that somebody clicks on, and stand up on the ground.
#[test]
fn shafts_go_on_from_the_clicked_side() {
    use voxelith_core::Face;
    let mut h = Harness::windy();
    let pos = h.aloft([2, 0, 0]);
    for (face, code) in [
        (Face::Up, "axle-upright"),
        (Face::Down, "axle-upright"),
        (Face::South, "axle"),
        (Face::North, "axle-south"),
        (Face::East, "axle-west"),
        (Face::West, "axle-east"),
    ] {
        h.set(pos, BlockId::AIR.into());
        h.in_hand(0, "base:axle", 1);
        h.place_on(0, pos, face, Hotbar(0));
        h.pump(3);
        assert_eq!(h.code(pos), code, "{face:?}");
    }
    // A hub sits on the end of a shaft, wherever the player stands.
    for (face, code) in [
        (Face::South, "windmill-rotor"),
        (Face::North, "windmill-rotor-south"),
        (Face::East, "windmill-rotor-west"),
        (Face::West, "windmill-rotor-east"),
    ] {
        h.set(pos, BlockId::AIR.into());
        h.in_hand(0, "base:windmill-rotor", 1);
        h.place_on(0, pos, face, Hotbar(0));
        h.pump(3);
        assert_eq!(h.code(pos), code, "{face:?}");
    }
    // These give their power onwards, away from the shaft that somebody puts them on.
    for (face, code) in [
        (Face::South, "gearbox-south"),
        (Face::North, "gearbox"),
        (Face::East, "gearbox-east"),
        (Face::West, "gearbox-west"),
        (Face::East, "freewheel-east"),
    ] {
        h.set(pos, BlockId::AIR.into());
        let item = code.split('-').next().unwrap();
        h.in_hand(0, &format!("base:{item}"), 1);
        h.place_on(0, pos, face, Hotbar(0));
        h.pump(3);
        assert_eq!(h.code(pos), code, "{face:?}");
    }
    assert!((PowerPart::RATIO - 5.5).abs() < f32::EPSILON);
}
