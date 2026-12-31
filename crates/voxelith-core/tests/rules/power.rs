//! Shafts, gears, windmills and machines on the shipped content.
use std::collections::HashMap;

use glam::IVec3;
use voxelith_core::{
    Bench, BlockId, BlockPos, ChestSlots, Content, Drive, ItemStack, Machine,
    PartKind, PowerLand, PowerNetwork, PowerPart, Pull, SEA_LEVEL, SiteFlaw,
    Strap, WindSite, Windmill,
};

use crate::Shipped;

/// A few blocks in the air, and the way in which they turn.
pub(crate) struct Workshop {
    pub(crate) content: Content,
    pub(crate) cells: HashMap<IVec3, BlockId>,
    pub(crate) straps: HashMap<IVec3, Strap>,
}

impl PowerLand for Workshop {
    /// Everything else is air.
    fn block(&self, pos: BlockPos) -> Option<BlockId> {
        Some(self.cells.get(&pos.0).copied().unwrap_or(BlockId::AIR))
    }

    /// Look at the strap of a pulley.
    fn strap(&self, pos: BlockPos) -> Option<Strap> {
        self.straps.get(&pos.0).copied()
    }
}

impl Workshop {
    /// Start in empty land.
    pub(crate) fn new() -> Self {
        Self {
            content: Shipped::content(),
            cells: HashMap::new(),
            straps: HashMap::new(),
        }
    }

    /// Hang a strap around two pulleys.
    pub(crate) fn tie(
        &mut self,
        [a, b]: [[i32; 3]; 2],
        code: &str,
    ) -> &mut Self {
        let item = self.content.items.id(&format!("base:{code}")).expect(code);
        let [a, b] = [a, b].map(|at| IVec3::from(at) + IVec3::Y * 100);
        for (at, way) in [(a, b - a), (b, a - b)] {
            let strap = self.content.straps.strap(item, way).expect(code);
            self.straps.insert(at, strap);
        }
        self
    }

    /// Put a block into a cell, by its code in the shipped pack.
    pub(crate) fn put(&mut self, at: [i32; 3], code: &str) -> &mut Self {
        let id = self.content.blocks.id(&format!("base:{code}"));
        let id = id.expect(code);
        self.cells.insert(IVec3::from(at) + IVec3::Y * 100, id);
        self
    }

    /// Follow the network from a cell.
    pub(crate) fn network(&self, at: [i32; 3]) -> PowerNetwork {
        let start = BlockPos(IVec3::from(at) + IVec3::Y * 100);
        PowerNetwork::explore(start, &self.content.power, self)
            .expect("a part at the start")
    }

    /// Find a part of a network by its cell.
    pub(crate) fn place(network: &PowerNetwork, at: [i32; 3]) -> usize {
        let pos = BlockPos(IVec3::from(at) + IVec3::Y * 100);
        let place = network.nodes.iter().position(|node| node.pos == pos);
        place.expect("a part of the network")
    }

    /// List what the wind gives and what all machines take.
    pub(crate) fn forces(
        network: &PowerNetwork,
        wind: f32,
    ) -> (Vec<Drive>, Vec<Pull>) {
        let (mut drives, mut pulls) = (Vec::new(), Vec::new());
        for (node, it) in network.nodes.iter().enumerate() {
            match it.part.kind {
                PartKind::Rotor(mill) => drives.push(Drive {
                    node,
                    stall: mill.stall(wind),
                    free: mill.free_rpm(wind),
                }),
                PartKind::Machine(it) => pulls.push(it.pull(node)),
                _ => {},
            }
        }
        (drives, pulls)
    }

    /// Find out how many milliseconds something takes on average, which is never one.
    pub(crate) fn clock<T>(work: impl Fn() -> T) -> (f64, T) {
        const RUNS: u32 = 20;
        let start = std::time::Instant::now();
        for _ in 0..RUNS {
            std::hint::black_box(work());
        }
        let each = start.elapsed().as_secs_f64() * 1000. / f64::from(RUNS);
        let most = if cfg!(debug_assertions) { 100. } else { 1. };
        assert!(each < most, "{each} ms");
        (each, work())
    }

    /// Let the wind blow and every machine work.
    pub(crate) fn run(
        network: &PowerNetwork,
        wind: f32,
    ) -> voxelith_core::Balance {
        let (drives, pulls) = Self::forces(network, wind);
        network.balance(&drives, &pulls)
    }

    /// The usual mill: a hub in the north, a shaft down through bevel gears, a large gear
    /// and a millstone below its pinion.
    pub(crate) fn mill(sails: &str) -> Self {
        let mut shop = Self::new();
        // North is ahead of whoever puts the hub down, so its shaft goes on there.
        shop.put([0, 8, 1], sails)
            .put([0, 8, 0], "angle-gear")
            .put([0, 7, 0], "axle-upright")
            .put([0, 6, 0], "axle-upright")
            .put([0, 5, 0], "large-gear-upright")
            .put([2, 5, 0], "pinion-upright")
            .put([2, 4, 0], "millstone");
        shop
    }
}

/// Every shaft holds on to the next one only end to end, and a circle of gears either fits
/// or jams.
#[test]
fn parts_hold_on_by_their_ends() {
    let mut shop = Workshop::new();
    shop.put([0, 0, 0], "axle").put([0, 0, 1], "bearing");
    // Beside, above and across there is no shaft to go on.
    shop.put([1, 0, 0], "axle").put([0, 1, 0], "axle-upright");
    shop.put([0, 0, 2], "axle-east")
        .put([0, 0, -1], "clutch-open");
    let net = shop.network([0, 0, 0]);
    // An open clutch lets go of what is behind it.
    assert_eq!(net.nodes.len(), 2);
    assert_eq!((net.jam, net.edge), (None, None));
    shop.put([0, 0, -2], "axle");
    assert_eq!(shop.network([0, 0, -2]).nodes.len(), 2);
    assert_eq!(shop.network([0, 0, 0]).nodes.len(), 2);
    shop.put([0, 0, -1], "clutch");
    assert_eq!(shop.network([0, 0, -2]).nodes.len(), 4);
    // Bevel gears go on to all sides.
    let mut shop = Workshop::new();
    shop.put([0, 0, 0], "angle-gear");
    for (at, code) in [
        ([1, 0, 0], "axle-east"),
        ([-1, 0, 0], "axle-west"),
        ([0, 0, 1], "axle"),
        ([0, 0, -1], "axle-south"),
        ([0, 1, 0], "axle-upright"),
        ([0, -1, 0], "axle-upright"),
    ] {
        shop.put(at, code);
    }
    assert_eq!(shop.network([1, 0, 0]).nodes.len(), 7);
}

/// A pinion beside a large gear turns five and a half times as fast, and a way around that
/// would need two speeds holds everything.
#[test]
fn gears_change_the_speed_or_jam() {
    let shop = Workshop::mill("windmill-rotor-4");
    let net = shop.network([2, 4, 0]);
    assert_eq!(net.nodes.len(), 7);
    // The search always begins at the windmill.
    assert_eq!(Workshop::place(&net, [0, 8, 1]), 0);
    let stone = &net.nodes[Workshop::place(&net, [2, 4, 0])];
    assert!((stone.turn.abs() - PowerPart::RATIO).abs() < 1e-4);
    // Teeth turn each other around.
    let gear = &net.nodes[Workshop::place(&net, [0, 5, 0])];
    assert!(gear.turn * stone.turn < 0.);
    let mut shop = Workshop::new();
    shop.put([0, 0, 0], "large-gear-upright");
    shop.put([2, 0, 0], "pinion-upright");
    for (at, code) in [
        ([2, 1, 0], "angle-gear"),
        ([1, 1, 0], "axle-east"),
        ([0, 1, 0], "angle-gear"),
    ] {
        shop.put(at, code);
    }
    let jam = shop.network([0, 0, 0]).jam;
    assert!(jam.is_some());
    // Two shafts of the same speed in a circle are fine.
    shop.put([0, 0, 0], "axle-upright")
        .put([2, 0, 0], "axle-upright");
    shop.put([0, -1, 0], "angle-gear")
        .put([2, -1, 0], "angle-gear");
    shop.put([1, -1, 0], "axle-east");
    let net = shop.network([1, 1, 0]);
    assert_eq!((net.nodes.len(), net.jam), (8, None));
}

/// The same mill grinds much faster in the wind of a ridge than in that of a valley, and a
/// large gear is worth more than either.
#[test]
fn wind_and_gears_decide_the_speed() {
    let shop = Workshop::mill("windmill-rotor-4");
    let net = shop.network([0, 5, 0]);
    let rpm = |wind| {
        let balance = Workshop::run(&net, wind);
        assert!(balance.shed.is_empty(), "{wind}: {balance:?}");
        balance.speed * PowerPart::RATIO
    };
    let [valley, ridge] = [5., 9.].map(rpm);
    assert!(valley > 20. && ridge > 65., "{valley} {ridge}");
    assert!(ridge > 2. * valley, "{valley} {ridge}");
    // Right on the shaft of the mill the stone turns as well, but slowly.
    let mut plain = Workshop::new();
    plain
        .put([0, 8, 1], "windmill-rotor-4")
        .put([0, 8, 0], "angle-gear")
        .put([0, 7, 0], "millstone");
    let slow = Workshop::run(&plain.network([0, 7, 0]), 9.).speed;
    assert!((5. ..17.).contains(&slow), "{slow}");
    // Bare arms catch no wind, and sails without wind do nothing.
    let bare = Workshop::mill("windmill-rotor").network([0, 5, 0]);
    assert_eq!(Workshop::run(&bare, 9.).speed, 0.);
    assert_eq!(Workshop::run(&net, 0.).speed, 0.);
}

/// A rated mill gives its rated power at its rated speed.
#[test]
fn a_rated_mill_gives_its_power() {
    let content = Shipped::content();
    let block = content.blocks.id("base:windmill-rotor-8").unwrap();
    let Some(PartKind::Rotor(mill)) =
        content.power.part(block).map(|it| it.kind)
    else {
        panic!("no windmill");
    };
    let (stall, free) = (mill.stall(8.), mill.free_rpm(8.));
    let torque = stall * (1. - 10. / free);
    assert!((Machine::power(torque, 10.) - 4.).abs() < 1e-3);
    assert!((mill.stall(4.) * 4. - stall).abs() < 1.);
    assert!(mill.free_rpm(Windmill::STORM) < 30.);
}

/// A saw behind a single large gear is too slow, lets go and leaves the millstone alone. Its
/// second gear makes it fast enough.
#[test]
fn slow_machines_let_go() {
    let mut shop = Workshop::mill("windmill-rotor-8");
    // The saw hangs on a second pinion by bevel gears.
    shop.put([-2, 5, 0], "pinion-upright")
        .put([-2, 4, 0], "angle-gear")
        .put([-3, 4, 0], "sawmill");
    let net = shop.network([0, 5, 0]);
    let balance = Workshop::run(&net, 8.);
    let saw = Workshop::place(&net, [-3, 4, 0]);
    assert_eq!(balance.shed.len(), 1);
    assert!(balance.strain[saw].abs() < 1e-6);
    let speed = balance.speed;
    assert!(speed * PowerPart::RATIO > 55., "{speed}");
    // Another large gear on that shaft, with room around it.
    let mut shop = Workshop::mill("windmill-rotor-8");
    shop.put([-2, 5, 0], "pinion-upright")
        .put([-2, 4, 0], "large-gear-upright")
        .put([-2, 4, -2], "pinion-upright")
        .put([-2, 3, -2], "angle-gear")
        .put([-1, 3, -2], "sawmill");
    let net = shop.network([0, 5, 0]);
    let mut swept = net.nodes.iter().flat_map(|it| it.swept());
    assert!(swept.all(|at| !shop.cells.contains_key(&at.0)));
    let balance = Workshop::run(&net, 8.);
    assert!(balance.shed.is_empty(), "{balance:?}");
    let saw = &net.nodes[Workshop::place(&net, [-1, 3, -2])];
    let rpm = saw.turn.abs() * balance.speed;
    assert!(rpm > 250., "{rpm}");
}

/// The sails need free land that somebody can see, whether there is a part in it or not.
#[test]
fn sails_depend_on_what_they_sweep() {
    let mut shop = Workshop::new();
    shop.put([29, 5, 9], "windmill-rotor-8");
    let hub = BlockPos(IVec3::new(29, 105, 9));
    let find = |land: i32| {
        let cell = |pos: BlockPos| {
            let block = shop.cells.get(&pos.0).copied();
            (pos.0.x < land).then_some(block.unwrap_or(BlockId::AIR))
        };
        PowerNetwork::explore(hub, &shop.content.power, &cell).unwrap()
    };
    let [whole, cut] = [64, 32].map(find);
    for net in [&whole, &cut] {
        let columns = [0, 1].map(|x| BlockPos(IVec3::new(x * 32, 0, 0)));
        assert!(columns.iter().all(|it| net.columns.contains(&it.column())));
    }
    assert_eq!(whole.edge, None);
    assert_eq!(cut.edge.map(|it| it.0.x), Some(32));
    let node = &whole.nodes[0];
    let near = (-5..=5).flat_map(|x| (-5..=5).map(move |y| (x, y)));
    let near = near.flat_map(|(x, y)| [0, 1].map(|z| IVec3::new(x, y, z)));
    let near = near.map(|it| BlockPos(hub.0 + it));
    let near: Vec<_> = near.filter(|&it| node.sweeps(it)).collect();
    assert!(node.swept().eq(near));
}

/// A saw that is far too heavy for the wind does not take the millstone along when it lets go,
/// although that one needs a faster shaft.
#[test]
fn nobody_lets_go_for_another() {
    let mut shop = Workshop::new();
    shop.put([0, 8, 1], "windmill-rotor-4")
        .put([0, 8, 0], "angle-gear")
        .put([1, 8, 0], "angle-gear")
        .put([1, 7, 0], "millstone")
        .put([0, 7, 0], "axle-upright")
        .put([0, 5, 0], "large-gear-upright")
        .put([0, 6, 0], "axle-upright")
        .put([-2, 5, 0], "pinion-upright")
        .put([-2, 4, 0], "large-gear-upright")
        .put([-2, 4, -2], "pinion-upright")
        .put([-2, 3, -2], "angle-gear")
        .put([-1, 3, -2], "sawmill");
    let net = shop.network([0, 5, 0]);
    let balance = Workshop::run(&net, 6.);
    let saw = Workshop::place(&net, [-1, 3, -2]);
    let stone = Workshop::place(&net, [1, 7, 0]);
    let machines = net.nodes.iter().enumerate();
    let machines: Vec<_> = machines
        .filter(|(_, it)| matches!(it.part.kind, PartKind::Machine(_)))
        .map(|(place, _)| place)
        .collect();
    let shed: Vec<_> = balance.shed.iter().map(|&it| machines[it]).collect();
    assert_eq!(shed, [saw], "the stone is {stone}: {balance:?}");
    assert!(balance.speed > 5.);
}

/// A gear between two pinions bears what both of them take.
#[test]
fn a_gear_bears_all_its_pinions() {
    let mut shop = Workshop::new();
    shop.put([0, 0, 0], "windmill-rotor-8")
        .put([0, 0, -1], "large-gear");
    for x in [-2, 2] {
        shop.put([x, 0, -1], "pinion");
        for z in 2..6 {
            shop.put([x, 0, -z], "angle-gear");
            shop.put([x, -1, -z], "millstone");
        }
    }
    let net = shop.network([0, 0, 0]);
    let balance = Workshop::run(&net, 8.);
    assert!(balance.shed.is_empty(), "{balance:?}");
    let gear = balance.strain[Workshop::place(&net, [0, 0, -1])];
    assert!((1.2..1.45).contains(&gear), "{gear}");
    let pinion = balance.strain[Workshop::place(&net, [2, 0, -1])];
    assert!(pinion < 0.2, "{pinion}");
}

/// However many gears follow each other, every speed stays a number, and nothing works at a
/// speed that no shaft stands.
#[test]
fn endless_gears_jam() {
    let mut shop = Workshop::new();
    let mut at = IVec3::new(0, 0, 0);
    for step in 0..60 {
        shop.put(at.to_array(), "large-gear-upright");
        at += [IVec3::X, IVec3::Z][step % 2] * 2;
        shop.put(at.to_array(), "pinion-upright");
        at.y += 1;
    }
    shop.put(at.to_array(), "axle-upright");
    let net = shop.network([0, 0, 0]);
    assert_eq!(net.nodes.len(), 121);
    assert!(net.jam.is_some());
    assert!(net.nodes.iter().all(|it| {
        it.turn.is_finite() && (1e-5..1e5).contains(&it.turn.abs())
    }));
    let content = &shop.content;
    let saw = content.blocks.id("base:sawmill").unwrap();
    let saw = content.power.machine(saw).unwrap();
    assert_eq!([f32::NAN, f32::INFINITY].map(|it| saw.speed(it)), [0.; 2]);
}

/// Whatever goes through a shaft adds up from its far ends. Behind a large gear the same
/// power takes a fraction of the torque.
#[test]
fn slow_shafts_carry_the_most() {
    let shop = Workshop::mill("windmill-rotor-8");
    let net = shop.network([0, 5, 0]);
    let strain = |net: &PowerNetwork, at| {
        let balance = Workshop::run(net, 8.);
        balance.strain[Workshop::place(net, at)]
    };
    let [slow, fast] = [[0, 7, 0], [2, 5, 0]].map(|at| strain(&net, at));
    assert!((0.15..0.2).contains(&slow), "{slow}");
    assert!(slow > 5. * fast, "{slow} {fast}");
    // Seven stones at one slow shaft are too much for any wood.
    let mut shop = Workshop::new();
    shop.put([0, 0, 0], "windmill-rotor-8")
        .put([0, 0, -1], "axle")
        .put([0, 0, -2], "large-gear");
    for (n, (x, y)) in [(2, 0), (-2, 0), (0, 2), (0, -2)].iter().enumerate() {
        shop.put([*x, *y, -2], "pinion");
        let z = -3;
        shop.put([*x, *y, z], "angle-gear");
        shop.put([*x, y - 1, z], "millstone");
        // A second one further along the same shaft.
        shop.put([*x, *y, z - 1], "angle-gear");
        if n != 2 {
            shop.put([*x, y - 1, z - 1], "millstone");
        }
    }
    let net = shop.network([0, 0, 0]);
    let calm = Workshop::run(&net, 8.);
    let storm = Workshop::run(&net, 13.);
    let shaft = Workshop::place(&net, [0, 0, -1]);
    let stones = net
        .nodes
        .iter()
        .filter(|node| matches!(node.part.kind, PartKind::Machine(_)));
    let stones = stones.count();
    assert_eq!(stones, 7);
    assert!(calm.strain[shaft] > 1.05, "{calm:?}");
    // The wind decides nothing about it, only what hangs on the shaft.
    assert!((storm.strain[shaft] - calm.strain[shaft]).abs() < 1e-3);
    assert!(storm.speed > calm.speed && storm.shed.is_empty());
    // The teeth on that shaft are weaker than the shaft itself.
    let most = storm.strain.iter().copied().fold(0., f32::max);
    let gear = Workshop::place(&net, [0, 0, -2]);
    assert_eq!(most, storm.strain[gear]);
    assert!(most > storm.strain[shaft]);
}

/// Every bare shaft beyond the fourth in a row costs more, and a stand ends the row.
#[test]
fn long_shafts_need_stands() {
    let speed = |stand: Option<i32>| {
        let mut shop = Workshop::new();
        shop.put([0, 0, 0], "windmill-rotor-4");
        for z in 1..12 {
            let part = if stand.is_some_and(|it| z % it == 0) {
                "bearing"
            } else {
                "axle"
            };
            shop.put([0, 0, -z], part);
        }
        shop.put([0, 0, -12], "angle-gear");
        shop.put([0, -1, -12], "millstone");
        let net = shop.network([0, 0, 0]);
        assert_eq!(net.nodes.len(), 14);
        Workshop::run(&net, 8.).speed
    };
    let [bare, carried, often] = [None, Some(5), Some(3)].map(speed);
    assert!(bare < carried, "{bare} {carried}");
    assert!((carried - often).abs() < 1e-4, "{carried} {often}");
}

/// Two mills on one shaft share the work, and a mill in calmer air only turns along.
#[test]
fn mills_share_a_shaft() {
    let mut shop = Workshop::new();
    shop.put([0, 0, 1], "windmill-rotor-4")
        .put([0, 0, 0], "angle-gear")
        .put([0, 0, -1], "windmill-rotor-4-south")
        .put([0, -1, 0], "millstone");
    let net = shop.network([0, 0, 0]);
    let mills = [[0, 0, 1], [0, 0, -1]].map(|at| Workshop::place(&net, at));
    let content = &shop.content;
    let mill = content.blocks.id("base:windmill-rotor-4").unwrap();
    let Some(PartKind::Rotor(mill)) =
        content.power.part(mill).map(|it| it.kind)
    else {
        panic!("no windmill");
    };
    let stone = Pull::builder().node(Workshop::place(&net, [0, -1, 0]));
    let stone = stone.torque(Machine::torque(1., 60.)).least(5.).build();
    let speed = |winds: [f32; 2]| {
        let drives = [0, 1].map(|n| Drive {
            node: mills[n],
            stall: mill.stall(winds[n]),
            free: mill.free_rpm(winds[n]),
        });
        net.balance(&drives, &[stone]).speed
    };
    let alone = speed([8., 0.]);
    assert!(speed([8., 8.]) > alone);
    // Nobody brakes the faster one.
    assert_eq!(speed([8., 2.]), alone);
    assert_eq!(speed([2., 8.]), speed([0., 8.]));
}

/// Machines take whole batches out of the upper row and stop as soon as nothing fits below.
#[test]
fn machines_fill_their_lower_row() {
    let content = Shipped::content();
    let block = content.blocks.id("base:millstone").unwrap();
    let mill = content.power.machine(block).unwrap();
    let layout = content.blocks.def(block).unwrap().container.unwrap();
    let stack = |code: &str, count| {
        let item = content.items.id(&format!("base:{code}")).unwrap();
        ItemStack::fresh(item, count, &content)
    };
    let slots = ChestSlots::default();
    let tub = None;
    let mut bench = Bench { layout, slots, tub };
    bench.slots.0[0] = stack("grain", 1);
    assert!(mill.batch(&bench, &content).is_none());
    bench.slots.0[2] = stack("grain", 5);
    bench.slots.0[4] = stack("bone-meal", 3);
    let mut batches = 0;
    while let Some(batch) = mill.batch(&bench, &content) {
        assert_eq!(batch.0, 2);
        assert!(bench.carry_out(batch, &content));
        batches += 1;
    }
    assert_eq!(batches, 2);
    let counts = bench.slots.0.map(|slot| slot.map_or(0, |it| it.count));
    assert_eq!(counts[..8], [1, 0, 1, 0, 3, 4, 0, 0]);
    // No room is left for flour.
    bench.slots.0[2] = stack("grain", 2);
    let full = stack("bone-meal", 1).unwrap();
    let limit = content.items.def(full.item).unwrap().max_stack;
    for slot in &mut bench.slots.0[4..8] {
        *slot = stack("bone-meal", limit);
    }
    assert!(mill.batch(&bench, &content).is_none());
    bench.slots.0[1] = stack("lime", 1);
    assert!(mill.batch(&bench, &content).is_none());
    // Half the speed does half the work, and a rush counts only up to a limit.
    assert_eq!(mill.speed(30.), 2.);
    assert_eq!(mill.speed(4.), 0.);
    assert_eq!(mill.speed(1000.), mill.speed(90.));
}

/// A ridge, a valley, a wood and a crowd of mills all tell what is wrong with them.
#[test]
fn places_tell_their_flaw() {
    let hub = BlockPos(IVec3::new(0, SEA_LEVEL + 70, 0));
    let open = WindSite::view(hub, |_| false);
    assert_eq!(open, 1.);
    // The slopes of a valley rise as steeply as they are far away.
    let valley = WindSite::view(hub, |at| at.0.y - hub.0.y < at.0.x.abs() - 6);
    let gorge = WindSite::view(hub, |at| {
        at.0.y - hub.0.y < at.0.x.abs().max(at.0.z.abs()) - 4
    });
    assert!(gorge < valley && valley < 0.8, "{gorge} {valley}");
    // The end of the world is no better place than its middle.
    let walled = |x: i32| {
        let hub = BlockPos(IVec3::new(x, SEA_LEVEL + 70, x));
        WindSite::view(hub, |at| {
            let way = (at.0 - hub.0).abs();
            way.x.max(way.z) >= 5
        })
    };
    assert!((walled(0) - walled(29_000_000)).abs() < 1e-6);
    let site = |height, open, crowd, roofed| {
        let site = WindSite::builder().height(SEA_LEVEL + height).open(open);
        site.coast(0.).crowd(crowd).roofed(roofed).build()
    };
    let ridge = site(70, open, 0, false);
    assert_eq!(ridge.flaw(), None);
    assert!(ridge.factor() > 1.);
    for (site, flaw) in [
        (site(70, open, 0, true), SiteFlaw::Roofed),
        (site(70, 0.2, 0, false), SiteFlaw::Hidden),
        (site(5, 0.9, 0, false), SiteFlaw::Low),
        (site(70, open, 2, false), SiteFlaw::Crowded),
    ] {
        assert_eq!(site.flaw(), Some(flaw));
        assert!(site.factor() < 0.8 * ridge.factor(), "{flaw:?}");
    }
    assert!(ridge.factor() > 2. * site(10, 0.3, 0, false).factor());
    assert_eq!(site(70, open, 0, true).factor(), 0.);
}

/// A thousand shafts with two hundred machines come to rest within a millisecond.
#[test]
fn large_networks_settle_quickly() {
    let mut shop = Workshop::new();
    shop.put([0, 0, 1], "windmill-rotor-8");
    // A long shaft with a stone below every fifth part.
    for n in 0..1000 {
        if n % 5 == 0 {
            shop.put([0, 0, -n], "angle-gear");
            shop.put([0, -1, -n], "millstone");
        } else {
            shop.put([0, 0, -n], "axle");
        }
    }
    let net = shop.network([0, 0, 0]);
    assert_eq!(net.nodes.len(), 1201);
    let runs = 200;
    let start = std::time::Instant::now();
    for _ in 0..runs {
        std::hint::black_box(Workshop::run(&net, 8.));
    }
    let each = start.elapsed().as_secs_f64() * 1000. / f64::from(runs);
    println!("one balance takes {each:.4} ms");
    // Whoever has let go does not matter any more to those that go on.
    for wind in [5., 8., 12.] {
        let (drives, mut pulls) = Workshop::forces(&net, wind);
        let all = net.balance(&drives, &pulls);
        assert!(!all.shed.is_empty());
        let mut place = 0;
        pulls.retain(|_| (!all.shed.contains(&place), place += 1).0);
        let rest = net.balance(&drives, &pulls);
        assert!(!pulls.is_empty() && rest.shed.is_empty(), "{wind} m/s");
        assert!((rest.speed - all.speed).abs() < 1e-3, "{wind} m/s");
    }
    // Without optimization everything takes many times as long.
    let most = if cfg!(debug_assertions) { 30. } else { 1. };
    assert!(each < most, "{each} ms");
}
