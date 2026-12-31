//! Gearboxes, straps, flywheels and freewheels on the shipped content.
use glam::IVec3;
use voxelith_core::{
    Balance, BlockPos, PartKind, PowerNetwork, PowerPart, Strap,
};

use crate::power::Workshop;

impl Workshop {
    /// Read the speed of a part, whichever way it turns.
    fn turn(network: &PowerNetwork, at: [i32; 3]) -> f32 {
        let node = network.nodes.get(Self::place(network, at));
        node.expect("a part").turn.abs()
    }

    /// Read what a part bears.
    fn strain(network: &PowerNetwork, balance: &Balance, at: [i32; 3]) -> f32 {
        let share = balance.strain.get(Self::place(network, at));
        *share.expect("a part")
    }

    /// Put a mill up with so many stones on frames of bevel gears, one after the other behind
    /// some parts, all in a row to the north.
    fn row(parts: &[&str], stones: i32) -> Self {
        let mut shop = Self::new();
        shop.put([0, 0, 0], "windmill-rotor-8");
        for (z, code) in (1..).zip(parts) {
            shop.put([0, 0, -z], code);
        }
        let first = parts.len() as i32 + 1;
        for z in first..first + stones {
            shop.put([0, 0, -z], "angle-gear");
            shop.put([0, -1, -z], "millstone");
        }
        shop
    }
}

/// The front of a gearbox turns three times as fast as its back or a third as fast, from
/// whichever end the power comes, and the slower end bears the most.
#[test]
fn gearboxes_change_the_speed_both_ways() {
    for (code, front) in [
        ("gearbox", 1.),
        ("gearbox-high", 3.),
        ("bronze-gearbox-low", 1. / 3.),
    ] {
        // Its front looks away from the mill, and then towards it.
        for (code, ratio) in [
            (code.to_owned(), front),
            (format!("{code}-south"), 1. / front),
        ] {
            let shop = Workshop::row(&["axle", &code, "axle"], 1);
            let net = shop.network([0, 0, 0]);
            assert_eq!(net.jam, None, "{code}");
            let behind = Workshop::turn(&net, [0, 0, -3]);
            assert!((behind - ratio).abs() < 1e-3, "{code}: {behind}");
            let balance = Workshop::run(&net, 9.);
            // Its limit is lower than that of the shafts beside it.
            let box_ = net.nodes[Workshop::place(&net, [0, 0, -2])].part;
            // With equal ends the one where the power comes in pays for the loss.
            let slow = if ratio >= 1. { [0, 0, -1] } else { [0, 0, -3] };
            let share = 6000. / box_.limit.unwrap();
            let expected = Workshop::strain(&net, &balance, slow) * share;
            let borne = Workshop::strain(&net, &balance, [0, 0, -2]);
            assert!(
                (borne / expected - 1.).abs() < 0.0102,
                "{code}: {borne} {expected}"
            );
        }
    }
    // Two of them in a circle only fit in the same gear.
    let mut shop = Workshop::new();
    for (x, code) in [(0, "gearbox"), (2, "gearbox-high")] {
        shop.put([x, 0, 0], code);
    }
    for z in [-1, 1] {
        shop.put([0, 0, z], "angle-gear")
            .put([1, 0, z], "axle-east")
            .put([2, 0, z], "angle-gear");
    }
    assert!(shop.network([0, 0, 0]).jam.is_some());
    shop.put([0, 0, 0], "gearbox-high");
    assert_eq!(shop.network([0, 0, 0]).jam, None);
}

/// A strap joins two parallel shafts at any slant, as long as both pulleys know of it, and
/// needs the cells in between.
#[test]
fn straps_join_parallel_shafts() {
    let mut shop = Workshop::new();
    shop.put([0, 0, 1], "windmill-rotor-8")
        .put([0, 0, 0], "pulley")
        .put([3, -2, 0], "pulley-south")
        .put([3, -2, -1], "axle");
    assert_eq!(shop.network([0, 0, 0]).nodes.len(), 2);
    shop.tie([[0, 0, 0], [3, -2, 0]], "leather-belt");
    let net = shop.network([3, -2, -1]);
    assert_eq!(net.nodes.len(), 4);
    assert!((Workshop::turn(&net, [3, -2, -1]) - 1.).abs() < 1e-6);
    let near = BlockPos(IVec3::new(1, 99, 0));
    let far = BlockPos(IVec3::new(1, 101, 0));
    let sweeps = |at| net.nodes.iter().any(|it| it.sweeps(at));
    assert!(sweeps(near) && !sweeps(far));
    assert!(net.nodes.iter().any(|it| it.swept().any(|at| at == near)));
    // One end alone holds nothing.
    let lone = IVec3::new(3, 98, 0);
    shop.straps.remove(&lone);
    assert_eq!(shop.network([0, 0, 0]).nodes.len(), 2);
}

/// Both ends of a strap find the same cells in between, and never their own.
#[test]
fn straps_take_the_same_way_back() {
    let most = 8;
    for x in -most..=most {
        for y in -most..=most {
            let way = IVec3::new(x, y, 0);
            if !Strap::is_way(way) {
                continue;
            }
            assert!((1..=Strap::MOST_PIECES).contains(&Strap::pieces(way)));
            let mut there: Vec<_> = Strap::path(way).collect();
            let mut back: Vec<_> =
                Strap::path(-way).map(|it| it + way).collect();
            let key = |it: &IVec3| it.to_array();
            there.sort_unstable_by_key(key);
            back.sort_unstable_by_key(key);
            assert_eq!(there, back, "{way}");
            assert!(!there.is_empty(), "{way}");
            // Many looks along the line find the same cells, apart from mere corners.
            let mut seen: Vec<_> = (0..=20_000)
                .map(|step| way.as_dvec3() * f64::from(step) / 20_000. + 0.5)
                .filter(|at| {
                    let off = (at.fract_gl() - 0.5).abs();
                    off.x.max(off.y) < 0.4999
                })
                .map(|at| at.floor().as_ivec3())
                .filter(|&it| it != IVec3::ZERO && it != way)
                .collect();
            seen.dedup();
            seen.sort_unstable_by_key(key);
            assert_eq!(there, seen, "{way}");
            assert!(!there.contains(&IVec3::ZERO) && !there.contains(&way));
            there.dedup();
            assert_eq!(there.len(), back.len());
        }
    }
    assert!(!Strap::is_way(IVec3::X) && !Strap::is_way(IVec3::splat(i32::MIN)));
}

/// A new strap goes to the nearest free pulley in the same plane that it can reach.
#[test]
fn straps_find_the_nearest_pulley() {
    let mut shop = Workshop::new();
    let above = |at: [i32; 3]| BlockPos(IVec3::from(at) + IVec3::Y * 100);
    shop.put([0, 0, 0], "pulley")
        // Too close, across, in another plane, too far away.
        .put([1, 0, 0], "pulley")
        .put([0, 3, 0], "pulley-upright")
        .put([0, -3, 1], "pulley")
        .put([0, 9, 0], "pulley")
        .put([0, -6, 0], "pulley")
        .put([-4, 0, 0], "pulley-south");
    let find = |shop: &Workshop| {
        Strap::partner(above([0, 0, 0]), &shop.content, shop)
            .map(|way| way.to_array())
    };
    assert_eq!(find(&shop), Some([-4, 0, 0]));
    shop.put([-2, 0, 0], "axle");
    assert_eq!(find(&shop), Some([0, -6, 0]));
    // A pulley with a strap has no room for another one.
    shop.put([0, -9, 0], "pulley");
    shop.tie([[0, -6, 0], [0, -9, 0]], "iron-chain");
    assert_eq!(find(&shop), None);
    shop.straps.clear();
    shop.put([0, -3, 0], "grass-short");
    assert_eq!(find(&shop), Some([0, -6, 0]));
    // Nobody hangs anything around a bare shaft.
    let shaft = above([-2, 0, 0]);
    assert_eq!(Strap::partner(shaft, &shop.content, &shop), None);
}

/// A belt lets machines go that are too much for it and keeps the others at work. Nothing
/// else breaks behind it.
#[test]
fn belts_slip_before_anything_breaks() {
    let shop = |stones: i32, strap: &str| {
        let mut shop = Workshop::new();
        shop.put([0, 0, 1], "windmill-rotor-8")
            .put([0, 0, 0], "pulley")
            .put([4, 0, 0], "pulley");
        for n in 1..=stones {
            shop.put([4, 0, -n], "angle-gear");
            shop.put([4, -1, -n], "millstone");
        }
        shop.tie([[0, 0, 0], [4, 0, 0]], strap);
        shop
    };
    // Each stone takes 160 N·m, so a dozen of them are just enough for the belt.
    let few = shop(9, "leather-belt").network([0, 0, 0]);
    let balance = Workshop::run(&few, 9.);
    assert!(balance.slipping().is_empty() && balance.slipped.is_empty());
    let many = shop(16, "leather-belt").network([0, 0, 0]);
    let balance = Workshop::run(&many, 9.);
    let belt = Workshop::place(&many, [4, 0, 0]);
    assert_eq!(balance.slipping().into_iter().collect::<Vec<_>>(), [belt]);
    assert!((2..9).contains(&balance.slipped.len()), "{balance:?}");
    assert!(balance.shed.is_empty());
    let [(node, share)] = balance.links[..] else {
        panic!("{balance:?}");
    };
    assert!(node == belt && (0.7..=1.).contains(&share), "{share}");
    assert!(balance.strain.iter().all(|&it| it < 0.5), "{balance:?}");
    // Whoever has let go does not matter to the others any more.
    let (drives, mut pulls) = Workshop::forces(&many, 9.);
    let mut place = 0;
    pulls.retain(|_| {
        (!balance.slipped.iter().any(|it| it.0 == place), place += 1).0
    });
    let rest = many.balance(&drives, &pulls);
    assert!(rest.slipping().is_empty());
    assert!((rest.speed - balance.speed).abs() < 1e-3);
    // One more of them would be too much again.
    let (_, all) = Workshop::forces(&many, 9.);
    pulls.push(all[balance.slipped[0].0]);
    assert!(!many.balance(&drives, &pulls).slipping().is_empty());
    // A chain bears all of that.
    let chain = shop(16, "iron-chain").network([0, 0, 0]);
    let balance = Workshop::run(&chain, 9.);
    assert!(balance.slipped.is_empty());
    let [(node, share)] = balance.links[..] else {
        panic!("{balance:?}");
    };
    assert_eq!(node, Workshop::place(&chain, [4, 0, 0]));
    assert!((0.6..1.).contains(&share), "{share} {balance:?} {pulls:?}");
    // The pulley itself stands more than its chain.
    assert!(balance.strain[node] < share, "{balance:?}");
}

/// A mill beyond its own belt drives machines on this side of it, and slips all the same.
#[test]
fn belts_slip_in_both_directions() {
    let mut shop = Workshop::new();
    // The one in the south leads, and has no wind.
    shop.put([0, 0, 1], "windmill-rotor-8")
        .put([0, 0, 0], "pulley")
        .put([4, 0, 0], "pulley")
        .put([4, 0, -1], "windmill-rotor-4-south");
    for n in 1..=16 {
        shop.put([0, 0, -n], "angle-gear");
        shop.put([0, -1, -n], "millstone");
    }
    shop.tie([[0, 0, 0], [4, 0, 0]], "leather-belt");
    let net = shop.network([0, 0, 0]);
    let (mut drives, pulls) = Workshop::forces(&net, 14.);
    assert_eq!(net.nodes[0].pos.0.x, 0);
    drives.retain(|it| it.node != 0);
    let balance = net.balance(&drives, &pulls);
    assert_eq!(balance.slipping().len(), 1, "{balance:?}");
    assert!((2..14).contains(&balance.slipped.len()), "{balance:?}");
}

/// With the same torque through all of them a belt gives way first, then a chain, the teeth
/// of a gear, and a shaft at last.
#[test]
fn parts_give_way_in_order() {
    let mut shop = Workshop::row(&["axle", "gearbox", "pulley"], 0);
    shop.put([4, 0, -3], "pulley").put([4, 0, -4], "axle");
    for n in 0..60 {
        shop.put([4, 0, -5 - n], "angle-gear");
        shop.put([4, -1, -5 - n], "millstone");
    }
    let share = |shop: &Workshop, stones: usize| {
        let net = shop.network([0, 0, 0]);
        let (_, mut pulls) = Workshop::forces(&net, 12.);
        // Only the torque counts here, so the stones all pull at the same place.
        let end = Workshop::place(&net, [4, 0, -4]);
        pulls.truncate(stones);
        pulls.iter_mut().for_each(|it| it.node = end);
        let (drives, _) = Workshop::forces(&net, 40.);
        let balance = net.balance(&drives, &pulls);
        let at = |at| Workshop::strain(&net, &balance, at);
        let link = balance.links.first().map_or(0., |it| it.1);
        let slips = !balance.slipping().is_empty();
        (slips, link, at([0, 0, -2]), at([0, 0, -1]))
    };
    shop.tie([[0, 0, -3], [4, 0, -3]], "leather-belt");
    let (slips, _, teeth, shaft) = share(&shop, 14);
    assert!(slips && teeth < 0.5 && shaft < 0.5);
    let (slips, _, teeth, shaft) = share(&shop, 60);
    assert!(slips && teeth < 0.5 && shaft < 0.5);
    shop.tie([[0, 0, -3], [4, 0, -3]], "iron-chain");
    let mut first = [None; 3];
    for stones in 10..60 {
        let (_, link, teeth, shaft) = share(&shop, stones);
        for (first, share) in first.iter_mut().zip([link, teeth, shaft]) {
            if share > 1. {
                first.get_or_insert(stones);
            }
        }
    }
    let [chain, teeth, shaft] = first.map(Option::unwrap);
    assert!(chain < teeth && teeth < shaft, "{chain} {teeth} {shaft}");
}

/// Hammers whose cams sit half a stroke apart make up for the jerks of each other, and a
/// flywheel makes them smaller, most of all on a fast shaft.
#[test]
fn cams_jerk_at_their_shaft() {
    let build = |second: &str, wheel: Option<&str>| {
        let mut shop = Workshop::new();
        shop.put([0, 0, 0], "windmill-rotor-8-west")
            .put([-1, 0, 0], "axle-east")
            .put([-2, 0, 0], "helve-hammer")
            .put([-3, 0, 0], second);
        if let Some(code) = wheel {
            // The box before it can make the wheel three times as fast.
            shop.put([-4, 0, 0], code).put([-5, 0, 0], "flywheel-west");
        }
        shop
    };
    let shaft = |shop: &Workshop| {
        let net = shop.network([-1, 0, 0]);
        assert!(net.nodes.len() > 3, "{:?}", net.nodes);
        Workshop::strain(&net, &Workshop::run(&net, 11.), [-1, 0, 0])
    };
    let same = shaft(&build("helve-hammer", None));
    let apart = shaft(&build("helve-hammer-late", None));
    assert!((same / apart - 1. - PowerNetwork::JERK).abs() < 0.01);
    let slow = shaft(&build("helve-hammer", Some("gearbox-west")));
    let fast = shaft(&build("helve-hammer", Some("gearbox-high-west")));
    assert!(apart < fast && fast < slow && slow < same);
    let heft = |shop: &Workshop| shop.network([-1, 0, 0]).heft;
    let wheels = ["gearbox-west", "gearbox-high-west"]
        .map(|it| heft(&build("helve-hammer", Some(it))));
    let [slow, fast] = wheels;
    assert!((slow - 1.2).abs() < 1e-3, "{slow}");
    // More than that changes nothing any more.
    assert!((fast - 5.).abs() < 1e-3, "{fast}");
    assert_eq!(heft(&build("helve-hammer", None)), 0.);
}

/// A freewheel passes the power of a slower mill on as long as that helps, and nobody else's
/// power back to it.
#[test]
fn freewheels_turn_nothing_back() {
    let mut shop = Workshop::new();
    // The second mill comes in from the side through the freewheel, which looks to the west.
    shop.put([0, 0, 1], "windmill-rotor-8")
        .put([0, 0, 0], "angle-gear")
        .put([1, 0, 0], "freewheel-west")
        .put([2, 0, 0], "windmill-rotor-4-west")
        .put([0, -1, 0], "millstone");
    let net = shop.network([0, 0, 0]);
    assert_eq!(net.nodes.len(), 5);
    let at = |at| Workshop::place(&net, at);
    let wheel = at([1, 0, 0]);
    assert_eq!(net.count_behind([at([2, 0, 0])]), [(wheel, 1)]);
    for near in [[0, 0, 1], [0, 0, 0], [0, -1, 0]] {
        assert_eq!(net.count_behind([at(near)]), [(wheel, 0)], "{near:?}");
    }
    // The same mills, with the search coming through the wheel from behind.
    let mut turned = Workshop::new();
    turned
        .put([0, 0, 1], "windmill-rotor-8")
        .put([0, 0, 0], "freewheel")
        .put([0, 0, -1], "angle-gear")
        .put([0, -1, -1], "millstone");
    let ahead = turned.network([0, 0, 0]);
    let place = |at| Workshop::place(&ahead, at);
    let count = |at| ahead.count_behind([place(at)])[0].1;
    assert_eq!([[0, 0, 1], [0, -1, -1]].map(count), [1, 0]);
    let loose = |winds: [f32; 2], stone: bool| {
        let (mut drives, mut pulls) = Workshop::forces(&net, 8.);
        for (drive, wind) in drives.iter_mut().zip(winds) {
            let PartKind::Rotor(mill) = net.nodes[drive.node].part.kind else {
                panic!("no mill");
            };
            drive.stall = mill.stall(wind);
            drive.free = mill.free_rpm(wind);
        }
        pulls.truncate(usize::from(stone));
        !net.balance(&drives, &pulls).loose.is_empty()
    };
    // The leading mill comes first in the list.
    assert_eq!(net.nodes[0].pos.0.z, 1);
    assert!(!loose([8., 8.], true) && !loose([8., 8.], false));
    assert!(loose([8., 4.], true) && loose([8., 0.], true));
    assert!(!loose([4., 8.], true) && !loose([0., 8.], false));
    assert!(!loose([0., 0.], true));
    // Whoever has let go belongs to the front only.
    shop.put([1, 0, 0], "freewheel-loose-west");
    assert_eq!(shop.network([0, 0, 0]).nodes.len(), 4);
    assert_eq!(shop.network([2, 0, 0]).nodes.len(), 1);
    // A machine behind it takes nothing from the front.
    shop.put([1, 0, 0], "freewheel-west")
        .put([2, 0, 0], "angle-gear")
        .put([2, -1, 0], "millstone");
    let net = shop.network([0, 0, 0]);
    assert_eq!(Workshop::run(&net, 8.).loose.len(), 1);
}

/// Twice the parts of the largest workshop, half of them behind belts, come to rest within a
/// millisecond.
#[test]
fn line_shafts_settle_quickly() {
    let mut shop = Workshop::new();
    shop.put([0, 0, 1], "windmill-rotor-8");
    for n in 0..400 {
        let z = -n * 5;
        shop.put([0, 0, z], "pulley").put([0, -4, z], "pulley");
        shop.tie([[0, 0, z], [0, -4, z]], "leather-belt");
        shop.put([0, -4, z - 1], "angle-gear");
        shop.put([0, -5, z - 1], "millstone");
        shop.put([0, 0, z - 1], "shaft-hanger");
        for step in 2..5 {
            shop.put([0, 0, z - step], "axle");
        }
    }
    let net = shop.network([0, 0, 0]);
    assert_eq!(net.nodes.len(), 3201);
    let (each, _) = Workshop::clock(|| Workshop::run(&net, 9.));
    println!("one balance takes {each:.4} ms");
}

/// In a storm hundreds of hammers want more than their belts can pass on, along one long shaft
/// and side by side on many. Whoever lets go of one belt changes the speed for all others, and
/// still nobody is asked again and again.
#[test]
fn slipping_belts_settle_quickly() {
    for rows in [1, 20] {
        let mut shop = Workshop::new();
        for n in 0..400 {
            let [x, z] = [n % rows * 20, -(n / rows) * 9];
            shop.put([x, 0, z], "angle-gear")
                .put([x + 1, 0, z], "windmill-rotor-8-west");
            for step in [1, 2, 3, 5, 6, 7, 8] {
                shop.put([x, 0, z - step], "axle");
            }
            shop.put([x, 0, z - 4], "pulley")
                .put([x, -4, z - 4], "pulley");
            shop.tie([[x, 0, z - 4], [x, -4, z - 4]], "leather-belt");
            shop.put([x, -4, z - 5], "angle-gear");
            shop.put([x + 1, -4, z - 5], "helve-hammer");
        }
        // One shaft across joins all rows.
        for x in 0..(rows - 1) * 20 {
            if x % 20 > 0 {
                shop.put([x, 1, 0], "axle-east");
            }
        }
        for x in 0..rows * i32::from(rows > 1) {
            shop.put([x * 20, 1, 0], "angle-gear");
        }
        let net = shop.network([0, 0, 0]);
        let joints = if rows > 1 { rows + (rows - 1) * 19 } else { 0 };
        assert_eq!(net.nodes.len() as i32, 400 * 13 + joints);
        for wind in [4., 8., 14., 20.] {
            let (each, balance) = Workshop::clock(|| Workshop::run(&net, wind));
            println!("{rows} rows at {wind} m/s settle in {each:.3} ms");
            // No belt bears a hammer, however much wind there is. Nobody at the end of a long
            // shaft gets as far as that.
            assert_eq!(balance.slipping().len(), balance.slipped.len());
            assert_eq!(balance.slipped.len() + balance.shed.len(), 400);
            assert!(balance.slipped.len() > 10);
        }
    }
}

/// Hundreds of mills that each feed a common shaft through a belt of their own settle as fast,
/// even if all of these belts have too much to do.
#[test]
fn mills_behind_belts_settle_quickly() {
    let mut shop = Workshop::new();
    for n in 0..400 {
        let [x, z] = [n % 20 * 20, -(n / 20) * 9];
        shop.put([x, 0, z], "angle-gear")
            .put([x + 1, 0, z], "helve-hammer")
            .put([x, 0, z - 4], "pulley")
            .put([x, 4, z - 4], "pulley")
            .put([x, 4, z - 3], "windmill-rotor-8");
        for step in [1, 2, 3, 5, 6, 7, 8] {
            shop.put([x, 0, z - step], "axle");
        }
        shop.tie([[x, 0, z - 4], [x, 4, z - 4]], "leather-belt");
        // One shaft across joins all rows.
        if n < 20 {
            shop.put([x, 1, 0], "angle-gear");
            for step in (1..20).filter(|_| n < 19) {
                shop.put([x + step, 1, 0], "axle-east");
            }
        }
    }
    let net = shop.network([0, 0, 0]);
    assert_eq!(net.nodes.len(), 400 * 12 + 20 * 20 - 19);
    for wind in [7., 8., 14., 20.] {
        let (each, balance) = Workshop::clock(|| Workshop::run(&net, wind));
        println!("mills behind belts at {wind} m/s settle in {each:.3} ms");
        assert!(balance.links.iter().all(|it| it.1 <= 1.));
        let rests = balance.slipped.len() + balance.shed.len();
        assert!((100..400).contains(&rests), "{rests}");
    }
}

/// A machine at the end of a long row of belts asks each of them only as far as nobody helps
/// from behind.
#[test]
fn rows_of_belts_settle_quickly() {
    let mut shop = Workshop::new();
    shop.put([0, 0, 1], "windmill-rotor-8")
        .put([0, 0, 0], "pulley")
        .put([0, -3, 0], "pulley")
        .put([0, -3, -1], "helve-hammer-east");
    shop.tie([[0, 0, 0], [0, -3, 0]], "leather-belt");
    // Around four shafts in turns, so that each belt only meets the next one.
    let mut at = [0, 0, -2];
    shop.put([0, 0, -1], "axle");
    for n in 0..1600 {
        let next = match n % 4 {
            0 => [at[0], 3, at[2]],
            1 => [at[0] + 3, 3, at[2]],
            2 => [at[0], 0, at[2]],
            _ => [at[0] - 3, 0, at[2]],
        };
        shop.put(at, "pulley").put(next, "pulley");
        shop.tie([at, next], "leather-belt");
        at = [next[0], next[1], next[2] - 1];
    }
    for _ in 0..400 {
        shop.put(at, "angle-gear")
            .put([at[0], at[1] - 1, at[2]], "millstone");
        at[2] -= 1;
    }
    let mut net = shop.network([0, 0, 0]);
    for helped in [false, true] {
        if helped {
            shop.put(at, "windmill-rotor-4-south");
            net = shop.network([0, 0, 0]);
        }
        let (each, balance) = Workshop::clock(|| Workshop::run(&net, 12.));
        println!("1600 belts in a row settle in {each:.3} ms");
        assert_eq!(net.nodes.len(), 4005 + usize::from(helped));
        assert_eq!(balance.links.len(), 1601);
        // The hammer is too much for the first belt, and hardly anything gets to the far end.
        assert_eq!(balance.slipped.len(), 1, "{:?}", balance.slipped);
        assert!(balance.shed.len() > 380);
    }
}

/// Mills beyond a belt feed hundreds of machines on the other side of it. The machines that it
/// cannot turn let go, and it takes no search through the whole shaft for each of them.
#[test]
fn belts_from_the_mills_settle_quickly() {
    let mut shop = Workshop::new();
    // This one comes first, and has no wind.
    shop.put([50, 0, 1], "windmill-rotor-8");
    for z in 0..4000 {
        let code = match z % 10 {
            0 => "angle-gear",
            5 => "bearing",
            _ => "axle",
        };
        shop.put([50, 0, -z], code);
        if z % 10 == 0 && z > 0 {
            shop.put([50, -1, -z], "millstone");
        }
    }
    shop.put([50, 0, -6], "pulley").put([46, 0, -6], "pulley");
    shop.tie([[50, 0, -6], [46, 0, -6]], "leather-belt");
    shop.put([46, 0, -5], "windmill-rotor-8");
    let net = shop.network([50, 0, 0]);
    assert_eq!(net.nodes.len(), 4000 + 399 + 4 - 1);
    let (mut drives, pulls) = Workshop::forces(&net, 12.);
    drives.retain(|it| net.nodes[it.node].pos.0.x == 46);
    let (each, balance) = Workshop::clock(|| net.balance(&drives, &pulls));
    println!("machines beyond a belt settle in {each:.3} ms");
    let let_go = balance.slipped.len() + balance.shed.len();
    assert!(let_go > 380 && let_go < 399, "{let_go}");
    assert!(balance.links[0].1 <= 1.);
}

/// A chain only bears what goes over it, and not what a mill and its machines pass on to each
/// other on the shaft at one of its ends.
#[test]
fn chains_bear_only_their_own_load() {
    let mut shop = Workshop::new();
    // The one in the east leads and has no wind. The other one does all the work.
    shop.put([4, 0, 1], "windmill-rotor-8")
        .put([4, 0, 0], "pulley")
        .put([4, 0, -1], "angle-gear")
        .put([4, -1, -1], "millstone")
        .put([0, 0, 0], "pulley")
        .put([0, 0, -1], "angle-gear")
        .put([-1, 0, -1], "helve-hammer")
        .put([0, 0, -2], "windmill-rotor-8-south");
    shop.tie([[0, 0, 0], [4, 0, 0]], "iron-chain");
    let net = shop.network([0, 0, 0]);
    assert_eq!(net.nodes[0].pos.0.x, 4);
    let (mut drives, pulls) = Workshop::forces(&net, 12.);
    drives.retain(|it| it.node != 0);
    let balance = net.balance(&drives, &pulls);
    assert!(balance.shed.is_empty(), "{balance:?}");
    let [(_, share)] = balance.links[..] else {
        panic!("{balance:?}");
    };
    // One stone takes 160 N·m, and the hammer about twenty times as much.
    assert!((0.035..0.04).contains(&share), "{share} {balance:?}");
    let gear = Workshop::strain(&net, &balance, [0, 0, -1]);
    assert!(gear > 0.5, "{gear} {balance:?}");
}

/// Two hammers that come down together tear at a belt with more than it stands, and it slips.
/// With half a stroke between them it holds.
#[test]
fn belts_slip_under_jerks() {
    let slips = |second: &str| {
        let mut shop = Workshop::new();
        shop.put([0, 0, 1], "windmill-rotor-8")
            .put([0, 0, 0], "pulley")
            .put([4, 0, 0], "pulley")
            .put([4, 0, -1], "bronze-gearbox-low")
            .put([4, 0, -2], "angle-gear")
            .put([5, 0, -2], "helve-hammer")
            .put([6, 0, -2], second);
        shop.tie([[0, 0, 0], [4, 0, 0]], "leather-belt");
        let net = shop.network([0, 0, 0]);
        let balance = Workshop::run(&net, 20.);
        assert!(balance.shed.is_empty(), "{balance:?}");
        balance.slipped.len()
    };
    assert_eq!(slips("helve-hammer"), 1);
    assert_eq!(slips("helve-hammer-late"), 0);
}

/// Losses, limits and ratios stay what the handbook promises.
#[test]
fn shipped_parts_keep_their_order() {
    let content = &Workshop::new().content;
    let part = |code: &str| -> &PowerPart {
        let id = content.blocks.id(&format!("base:{code}")).expect(code);
        content.power.part(id).expect(code)
    };
    let limit = |code| part(code).limit.unwrap();
    let strap = |code: &str| {
        let item = content.items.id(&format!("base:{code}")).unwrap();
        content.straps.strap(item, IVec3::X * 4).unwrap()
    };
    let [belt, chain] = ["leather-belt", "iron-chain"].map(strap);
    assert!(belt.slips && !chain.slips && belt.loss > chain.loss);
    assert!(belt.limit < chain.limit);
    for code in ["gearbox", "bronze-gearbox", "large-gear", "pinion"] {
        assert!(chain.limit < limit(code) && limit(code) < limit("axle"));
    }
    for code in ["pulley", "clutch", "freewheel", "flywheel", "shaft-hanger"] {
        assert_eq!(limit(code), limit("axle"), "{code}");
    }
    let next = |code: &str| {
        let id = content.blocks.id(&format!("base:{code}")).expect(code);
        let next = content.power.shifted(id)?;
        Some(content.blocks.def(next)?.code.clone())
    };
    let gears = ["", "-high", "-low", ""];
    for pair in gears.windows(2) {
        let code = format!("bronze-gearbox{}-east", pair[0]);
        let other = format!("base:bronze-gearbox{}-east", pair[1]);
        assert_eq!(next(&code), Some(other));
    }
    // Nobody but the storm and the shafts themselves change these.
    assert_eq!(next("storm-brake").or(next("freewheel")), None);
    assert_eq!(next("axle"), None);
}

/// No wooden gear bears two hammers, but two mills on a fast shaft drive them, as the handbook
/// says. Right on the shaft of a single mill they work as well, if only just and half a stroke
/// apart.
#[test]
fn second_hammers_take_a_second_mill() {
    let hammers = |shop: &mut Workshop| {
        shop.put([0, 0, 0], "angle-gear")
            .put([-1, 0, 0], "bronze-gearbox-low-west")
            .put([-2, 0, 0], "helve-hammer-late-south")
            .put([1, 0, 0], "bronze-gearbox-low-east")
            .put([2, 0, 0], "helve-hammer-south")
            .put([0, 0, 1], "gearbox-high")
            .put([0, 0, 2], "freewheel")
            .put([0, 0, 3], "windmill-rotor-8");
    };
    let mut one = Workshop::new();
    hammers(&mut one);
    let mut two = Workshop::new();
    hammers(&mut two);
    two.put([0, 0, -1], "gearbox-high-south")
        .put([0, 0, -2], "freewheel-south")
        .put([0, 0, -3], "windmill-rotor-8-south");
    let row = |second: &str| {
        let mut shop = Workshop::new();
        shop.put([0, 0, 0], "windmill-rotor-8")
            .put([0, 0, -1], "axle")
            .put([0, 0, -2], "helve-hammer-east")
            .put([0, 0, -3], second);
        shop
    };
    let [alike, apart] =
        ["helve-hammer-east", "helve-hammer-late-east"].map(row);
    for (shop, bears) in
        [(one, false), (two, true), (alike, false), (apart, true)]
    {
        let balance = Workshop::run(&shop.network([0, 0, 0]), 14.);
        assert!(balance.shed.is_empty(), "{balance:?}");
        let holds = balance.strain.iter().all(|&it| it < 1.);
        assert_eq!(holds, bears, "{balance:?}");
    }
}

/// A strap feels the jerks of two hammers from whichever end the power comes, and half a stroke
/// between them saves it just the same.
#[test]
fn straps_feel_jerks_both_ways() {
    let share = |leads: bool, second: &str| {
        let mut shop = Workshop::new();
        shop.put([0, 0, 1], "windmill-rotor-8")
            .put([0, 0, 0], "pulley")
            .put([4, 0, 0], "pulley")
            .put([4, 0, -1], "bronze-gearbox-low")
            .put([4, 0, -2], "angle-gear")
            .put([3, 0, -2], "helve-hammer")
            .put([5, 0, -2], second);
        if leads {
            // Among equals the one in the east comes first. It has no wind.
            shop.put([4, 0, 1], "windmill-rotor-8");
        }
        shop.tie([[0, 0, 0], [4, 0, 0]], "iron-chain");
        let net = shop.network([0, 0, 0]);
        assert_eq!(net.nodes[0].pos.0.x, if leads { 4 } else { 0 });
        let (mut drives, pulls) = Workshop::forces(&net, 10.);
        drives.retain(|it| net.nodes[it.node].pos.0.x == 0);
        let balance = net.balance(&drives, &pulls);
        assert!(balance.shed.is_empty(), "{balance:?}");
        balance.links[0].1
    };
    let [near, far] = [false, true].map(|leads| {
        let [both, turns] =
            ["helve-hammer", "helve-hammer-late"].map(|it| share(leads, it));
        // A quarter more for the jerks, which make up for each other half a stroke apart.
        assert!((1.2..1.3).contains(&(both / turns)), "{both} {turns}");
        both
    });
    assert!((near / far - 1.).abs() < 0.02, "{near} {far}");
}

/// A light machine comes back as soon as the belt has let go of the heavy one that made the
/// shaft too slow for it.
#[test]
fn light_work_comes_back() {
    let mut shop = Workshop::new();
    shop.put([0, 0, 1], "windmill-rotor-8")
        .put([0, 0, 0], "pulley")
        .put([4, 0, 0], "pulley")
        .put([4, 0, -1], "angle-gear")
        .put([4, -1, -1], "millstone")
        .put([5, 0, -1], "helve-hammer");
    shop.tie([[0, 0, 0], [4, 0, 0]], "leather-belt");
    let net = shop.network([0, 0, 0]);
    for wind in [5.5, 5.6, 5.7, 5.8] {
        let balance = Workshop::run(&net, wind);
        assert!(balance.shed.is_empty(), "{balance:?}");
        assert_eq!(balance.slipped.len(), 1, "{balance:?}");
    }
}

/// A flywheel that runs out pushes from where it is, so a belt between it and the work slips as
/// under a mill, wherever the hub without any wind stands.
#[test]
fn flywheels_push_from_where_they_are() {
    for hub in [0, 5] {
        for heavy in [0, 5] {
            let mut shop = Workshop::new();
            shop.put([hub, 0, 1], "windmill-rotor-8")
                .put([0, 0, 0], "pulley")
                .put([5, 0, 0], "pulley")
                .put([0, 0, -1], "angle-gear")
                .put([-1, 0, -1], "helve-hammer")
                .put([heavy, 0, if heavy > 0 { -1 } else { -2 }], "flywheel");
            shop.tie([[0, 0, 0], [5, 0, 0]], "leather-belt");
            let net = shop.network([0, 0, 0]);
            let (drives, mut pulls) = Workshop::forces(&net, 0.);
            // The flywheel keeps it at work for as long as the shaft is fast enough.
            pulls[0].least = 0.;
            let balance = net.coast(16., &drives, &pulls);
            let slips = usize::from(heavy > 0);
            assert_eq!(balance.slipped.len(), slips, "{hub} {heavy}");
            assert_eq!(balance.shed.len(), 0, "{hub} {heavy}");
        }
    }
}

/// A flywheel at the front never helps a hammer behind a freewheel, not even together with the
/// mill there. One behind it may, and then the one at the front only stays out of that.
#[test]
fn flywheels_push_nothing_backwards() {
    // The search begins at the larger mill, so both ways matter.
    for mills in [
        ["windmill-rotor-8", "windmill-rotor-4-south"],
        ["windmill-rotor-4", "windmill-rotor-8-south"],
    ] {
        for (front, back) in [(true, false), (true, true), (false, true)] {
            let mut shop = Workshop::new();
            let wheel = |it: bool| if it { "flywheel" } else { "axle" };
            shop.put([0, 0, 1], mills[0])
                .put([0, 0, 0], wheel(front))
                .put([0, 0, -1], "freewheel-south")
                .put([0, 0, -2], "helve-hammer-east")
                .put([0, 0, -3], "axle")
                .put([0, 0, -4], wheel(back))
                .put([0, 0, -5], mills[1]);
            let net = shop.network([0, 0, 0]);
            let (mut drives, mut pulls) = Workshop::forces(&net, 3.);
            drives.retain(|it| net.nodes[it.node].pos.0.z < 0);
            pulls[0].least = 0.;
            let balance = net.coast(9.3, &drives, &pulls);
            assert_eq!(balance.loose.is_empty(), back, "{balance:?}");
            let behind = net.behind(&balance.loose);
            assert_eq!(behind[pulls[0].node], !back);
            assert!(balance.slipped.is_empty());
        }
    }
}

/// The teeth of a gear bear all that its pinions take, whether one mill turns it or two from
/// both ends of its shaft.
#[test]
fn two_mills_make_no_gear_stronger() {
    let strain = |second: bool| {
        let mut shop = Workshop::new();
        shop.put([0, 0, 0], "large-gear")
            .put([0, 0, 1], "windmill-rotor-8")
            .put([0, 0, -1], "axle");
        if second {
            shop.put([0, 0, -2], "windmill-rotor-8-south");
        }
        for x in [-2, 2] {
            shop.put([x, 0, 0], "pinion");
            for z in 1..=4 {
                shop.put([x, 0, -z], "angle-gear")
                    .put([x, -1, -z], "millstone");
            }
        }
        let net = shop.network([0, 0, 0]);
        let balance = Workshop::run(&net, 12.);
        assert!(balance.shed.is_empty(), "{balance:?}");
        Workshop::strain(&net, &balance, [0, 0, 0])
    };
    let [one, two] = [false, true].map(strain);
    assert!(one > 1.3, "{one}");
    assert!((two / one - 1.).abs() < 0.03, "{one} {two}");
}

/// Whatever a long shaft costs, the jerks are always a quarter of what goes through it.
#[test]
fn jerks_pay_for_the_way_as_well() {
    let mut shop = Workshop::new();
    shop.put([0, 0, 1], "windmill-rotor-8")
        .put([0, 0, 0], "pulley")
        .put([4, 0, 0], "pulley")
        .put([4, 0, -11], "angle-gear")
        .put([5, 0, -11], "helve-hammer");
    for z in 1..=10 {
        shop.put([4, 0, -z], "axle");
    }
    shop.tie([[0, 0, 0], [4, 0, 0]], "iron-chain");
    let net = shop.network([0, 0, 0]);
    let (drives, mut pulls) = Workshop::forces(&net, 14.);
    let jerks = net.balance(&drives, &pulls).links[0].1;
    pulls[0].jerk = glam::Vec2::ZERO;
    let steady = net.balance(&drives, &pulls).links[0].1;
    assert!((jerks / steady - 1.25).abs() < 1e-3, "{jerks} {steady}");
    assert!(jerks > 1., "{jerks}");
}

/// If a hammer behind two belts lets go of the inner one, the outer one has room again, and
/// nobody else there has to rest.
#[test]
fn inner_belts_slip_first() {
    let mut shop = Workshop::new();
    shop.put([0, 0, 1], "windmill-rotor-8")
        .put([0, 0, 0], "pulley")
        .put([4, 0, 0], "pulley")
        .put([4, 0, -1], "angle-gear")
        .put([4, -1, -1], "millstone")
        .put([4, 0, -2], "pulley")
        .put([8, 0, -2], "pulley")
        .put([8, 0, -3], "bronze-gearbox-low")
        .put([8, 0, -4], "angle-gear")
        .put([7, 0, -4], "helve-hammer")
        .put([9, 0, -4], "helve-hammer");
    shop.tie([[0, 0, 0], [4, 0, 0]], "leather-belt")
        .tie([[4, 0, -2], [8, 0, -2]], "leather-belt");
    let balance = Workshop::run(&shop.network([0, 0, 0]), 12.);
    assert!(balance.shed.is_empty(), "{balance:?}");
    assert_eq!(balance.slipped.len(), 1, "{balance:?}");
    assert!(balance.links.iter().all(|it| it.1 <= 1.));
}

/// A machine that was only in the way of a heavier one gets its turn once that has let go.
#[test]
fn light_work_outlasts_heavy_work() {
    let mut shop = Workshop::new();
    shop.put([0, 0, 0], "windmill-rotor-4")
        .put([0, 0, -1], "angle-gear")
        .put([1, 0, -1], "helve-hammer")
        .put([0, 0, -2], "gearbox-high")
        .put([0, 0, -3], "angle-gear")
        .put([1, 0, -3], "frame-saw");
    let net = shop.network([0, 0, 0]);
    let (drives, pulls) = Workshop::forces(&net, 5.);
    let balance = net.balance(&drives, &pulls);
    let hammer = Workshop::place(&net, [1, 0, -1]);
    let [shed] = balance.shed[..] else {
        panic!("{balance:?}");
    };
    assert_eq!(pulls[shed].node, hammer);
}

/// Two mills share the jerks of a hammer between them just like its work.
#[test]
fn mills_share_the_jerks() {
    let strain = |second: bool| {
        let mut shop = Workshop::new();
        shop.put([0, 0, 1], "windmill-rotor-8")
            .put([0, 0, 0], "axle")
            .put([0, 0, -1], "angle-gear")
            .put([1, 0, -1], "helve-hammer")
            .put([0, 0, -2], "axle");
        if second {
            shop.put([0, 0, -3], "windmill-rotor-8-south");
        }
        let net = shop.network([0, 0, 0]);
        let balance = Workshop::run(&net, 10.);
        let [near, far] =
            [0, -2].map(|z| Workshop::strain(&net, &balance, [0, 0, z]));
        assert!(!second || (near / far - 1.).abs() < 0.1, "{near} {far}");
        near + far
    };
    let [one, both] = [false, true].map(strain);
    assert!((both / one - 1.).abs() < 0.05, "{one} {both}");
}

/// Of three hammers behind a belt only the last one has to rest, because the jerks of the first
/// two make up for each other.
#[test]
fn belts_keep_whoever_goes_together() {
    let mut shop = Workshop::new();
    shop.put([0, 0, 1], "windmill-rotor-8")
        .put([0, 0, 0], "pulley")
        .put([4, 0, 0], "pulley")
        .put([4, 0, -1], "bronze-gearbox-low")
        .put([4, 0, -2], "helve-hammer-east")
        .put([4, 0, -3], "helve-hammer-late-east")
        .put([4, 0, -4], "helve-hammer-east");
    shop.tie([[0, 0, 0], [4, 0, 0]], "leather-belt");
    let net = shop.network([0, 0, 0]);
    for wind in [9., 10., 12., 14.] {
        let balance = Workshop::run(&net, wind);
        assert!(balance.shed.is_empty(), "{balance:?}");
        assert_eq!(balance.slipped.len(), 1, "{balance:?}");
        assert_eq!(balance.slipped[0].0, 2, "{balance:?}");
    }
}

/// Two flywheels share the work by their weight and their speed, however long the shaft to a hub
/// without any wind is.
#[test]
fn flywheels_share_their_work() {
    let mut shares = Vec::new();
    for shafts in [0, 6, 14, 24, 39] {
        let mut shop = Workshop::new();
        shop.put([0, 0, shafts + 1], "windmill-rotor-8")
            .put([0, 0, 0], "flywheel")
            .put([0, 0, -1], "pulley")
            .put([0, 0, -2], "helve-hammer-east")
            .put([5, 0, -1], "pulley")
            .put([5, 0, -2], "flywheel");
        for z in 1..=shafts {
            shop.put([0, 0, z], "axle");
        }
        shop.tie([[0, 0, -1], [5, 0, -1]], "leather-belt");
        let net = shop.network([0, 0, 0]);
        let (drives, mut pulls) = Workshop::forces(&net, 0.);
        pulls[0].least = 0.;
        let balance = net.coast(12., &drives, &pulls);
        assert!(balance.slipped.is_empty(), "{shafts}: {balance:?}");
        shares.push(balance.links[0].1);
    }
    assert!((0.6..0.9).contains(&shares[0]), "{shares:?}");
    let same = |it: &f32| (it / shares[0] - 1.).abs() < 1e-3;
    assert!(shares.iter().all(same), "{shares:?}");
}

/// If the mill beyond a belt cannot help two hammers enough, one of them goes on. With less work
/// the shafts turn faster, and the belt has another part in it.
#[test]
fn belts_let_nobody_go_in_vain() {
    let mut shop = Workshop::new();
    shop.put([0, 0, 1], "windmill-rotor-8")
        .put([0, 0, 0], "axle")
        .put([0, 0, -1], "pulley")
        .put([6, 0, -1], "pulley")
        .put([6, 0, 0], "windmill-rotor-4")
        .put([6, 0, -2], "helve-hammer-east")
        .put([6, 0, -3], "helve-hammer-late-east");
    shop.tie([[0, 0, -1], [6, 0, -1]], "leather-belt");
    let net = shop.network([0, 0, 0]);
    for wind in [6., 7., 8., 9., 10.] {
        let (_, pulls) = Workshop::forces(&net, wind);
        let (mut drives, _) = Workshop::forces(&net, wind);
        let (stronger, _) = Workshop::forces(&net, wind + 0.5);
        for (drive, other) in drives.iter_mut().zip(stronger) {
            if net.nodes[drive.node].pos.0.x == 6 {
                *drive = other;
            }
        }
        let balance = net.balance(&drives, &pulls);
        assert!(balance.links[0].1 <= 1., "{wind}: {balance:?}");
        let rests = balance.slipped.len() + balance.shed.len();
        assert_eq!(rests, 1, "{wind}: {balance:?}");
    }
}

/// A hammer that is a little too much for a belt does not keep a millstone from it, even if
/// another mill helps both of them.
#[test]
fn light_work_fits_where_heavy_work_does_not() {
    let mut shop = Workshop::new();
    shop.put([0, 0, 1], "windmill-rotor-4")
        .put([0, 0, 0], "axle")
        .put([0, 0, -1], "pulley")
        .put([7, 0, -1], "pulley")
        .put([7, 0, 0], "windmill-rotor-4")
        .put([7, 0, -2], "helve-hammer-east")
        .put([7, 0, -3], "angle-gear")
        .put([7, -1, -3], "millstone");
    shop.tie([[0, 0, -1], [7, 0, -1]], "leather-belt");
    let net = shop.network([0, 0, 0]);
    let stone = Workshop::place(&net, [7, -1, -3]);
    let mut rested = 0;
    for near in 10..=24 {
        for far in 10..=24 {
            let [(mut drives, pulls), (other, _)] =
                [near, far].map(|it| Workshop::forces(&net, it as f32 / 2.));
            for (drive, other) in drives.iter_mut().zip(other) {
                if net.nodes[drive.node].pos.0.x == 7 {
                    *drive = other;
                }
            }
            let balance = net.balance(&drives, &pulls);
            assert!(balance.slipped.len() < 2, "{near} {far}: {balance:?}");
            let heavy = |it: &&(usize, usize)| pulls[it.0].node != stone;
            rested += balance.slipped.iter().filter(heavy).count();
        }
    }
    assert!(rested > 0);
}

/// Of two hammers that a belt can hardly turn, the one with the cheaper way goes on.
#[test]
fn the_cheaper_way_wins() {
    let mut shop = Workshop::new();
    shop.put([0, 0, 0], "windmill-rotor-8")
        .put([0, 0, -1], "pulley")
        .put([7, 0, -1], "pulley")
        .put([7, 0, 0], "windmill-rotor-4")
        .put([7, 0, -2], "angle-gear")
        .put([8, 0, -2], "axle-east")
        .put([9, 0, -2], "helve-hammer")
        .put([7, 0, -3], "gearbox")
        .put([7, 0, -4], "helve-hammer-east");
    shop.tie([[0, 0, -1], [7, 0, -1]], "leather-belt");
    let net = shop.network([0, 0, 0]);
    let costly = Workshop::place(&net, [7, 0, -4]);
    let [(mut drives, pulls), (far, _)] =
        [8., 8.5].map(|it| Workshop::forces(&net, it));
    for (drive, other) in drives.iter_mut().zip(far) {
        if net.nodes[drive.node].pos.0.x == 7 {
            *drive = other;
        }
    }
    let balance = net.balance(&drives, &pulls);
    let [(slips, _)] = balance.slipped[..] else {
        panic!("{balance:?}");
    };
    assert_eq!(pulls[slips].node, costly);
}

/// The same hammer asks a belt for a third behind a gearbox, so it can go on where the other one
/// cannot.
#[test]
fn gears_make_the_same_work_lighter() {
    let mut shop = Workshop::new();
    shop.put([0, 0, 1], "windmill-rotor-4")
        .put([0, 0, 0], "axle")
        .put([0, 0, -1], "pulley")
        .put([7, 0, -1], "pulley")
        .put([7, 0, 0], "windmill-rotor-4")
        .put([7, 0, -2], "helve-hammer-east")
        .put([7, 0, -3], "bronze-gearbox-low")
        .put([7, 0, -4], "helve-hammer-east");
    shop.tie([[0, 0, -1], [7, 0, -1]], "leather-belt");
    let net = shop.network([0, 0, 0]);
    let light = Workshop::place(&net, [7, 0, -4]);
    let [(mut drives, pulls), (far, _)] =
        [10., 9.5].map(|it| Workshop::forces(&net, it));
    for (drive, other) in drives.iter_mut().zip(far) {
        if net.nodes[drive.node].pos.0.x == 7 {
            *drive = other;
        }
    }
    let balance = net.balance(&drives, &pulls);
    let [(slips, _)] = balance.slipped[..] else {
        panic!("{balance:?}");
    };
    assert!(pulls[slips].node != light && balance.shed.is_empty());
}

/// A strong workshop does not grind for a small mill behind a freewheel, however little that is
/// next to all of its own work.
#[test]
fn strong_shafts_help_nobody_backwards() {
    let mut shop = Workshop::new();
    shop.put([0, 0, 1], "windmill-rotor-8")
        .put([0, 0, 0], "angle-gear")
        .put([0, 0, -1], "gearbox-high")
        .put([0, 0, -2], "gearbox-high");
    for z in 3..=6 {
        shop.put([0, 0, -z], "angle-gear")
            .put([1, 0, -z], "sawmill");
    }
    // Three times as slow at the far end, where the small mill hangs.
    for x in 1..=7 {
        shop.put([x, 0, 0], if x == 4 { "bearing-east" } else { "axle-east" });
    }
    shop.put([8, 0, 0], "bronze-gearbox-low-east")
        .put([9, 0, 0], "freewheel-west")
        .put([10, 0, 0], "angle-gear")
        .put([10, -1, 0], "millstone")
        .put([11, 0, 0], "windmill-rotor-4-west");
    let net = shop.network([0, 0, 0]);
    let wheel = Workshop::place(&net, [9, 0, 0]);
    let [(mut drives, pulls), (far, _)] =
        [10., 3.1].map(|it| Workshop::forces(&net, it));
    assert_eq!(pulls.len(), 5);
    for (drive, other) in drives.iter_mut().zip(far) {
        if net.nodes[drive.node].pos.0.x == 11 {
            *drive = other;
        }
    }
    let balance = net.balance(&drives, &pulls);
    assert_eq!(balance.loose, [wheel], "{balance:?}");
}
