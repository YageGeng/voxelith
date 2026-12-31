//! Channels that turn wheels, and what juice, straps and care do, on the shipped content.
use std::collections::HashMap;

use glam::IVec3;
use voxelith_core::{
    Barrel, Bed, Bench, BlockPos, ChestSlots, Drive, Flow, ItemStack, Labor,
    Machine, PartKind, Race, Strap, StrapAction, StrapStop, Task, Tub,
    WORLD_HEIGHT, WaterFlaw, WaterSite, Windmill,
};

use crate::{Shipped, power::Workshop};

/// A lake with channels, around a wheel at the origin whose buckets go from the west to the
/// east.
#[derive(Default)]
struct Land(HashMap<IVec3, Bed>);

impl Land {
    /// High above the bottom of the world.
    const HUB: IVec3 = IVec3::new(0, 100, 0);

    /// Fill a box, with both of its corners.
    fn fill(mut self, from: [i32; 3], to: [i32; 3], bed: Bed) -> Self {
        let [from, to] = [from, to].map(IVec3::from);
        for x in from.x..=to.x {
            for y in from.y..=to.y {
                for z in from.z..=to.z {
                    self.0.insert(Self::HUB + IVec3::new(x, y, z), bed);
                }
            }
        }
        self
    }

    /// Put a lake that is large enough at some height, west of a cell.
    fn lake(self, x: i32, y: i32) -> Self {
        self.fill([x - 8, y, -4], [x - 1, y, 4], Bed::Lake)
    }

    /// Begin with the same land.
    fn copy(&self) -> Self {
        Self(self.0.clone())
    }

    /// Look into a cell. Everything else is air.
    fn bed(&self, pos: BlockPos) -> Bed {
        self.0.get(&pos.0).copied().unwrap_or(Bed::Gap)
    }

    /// Look for the water of the wheel.
    fn find(&self) -> (bool, Result<Race, WaterFlaw>) {
        let look = |pos: BlockPos| self.bed(pos);
        Race::find(BlockPos(Self::HUB), IVec3::X, &mut None, look)
    }

    /// Name what is wrong with it.
    fn flaw(&self) -> Option<WaterFlaw> {
        self.find().1.err()
    }
}

/// A channel that ends right above the shaft lets its water fall into the buckets, from either
/// side, and moves the top of the wheel on.
#[test]
fn water_from_above_fills_the_buckets() {
    let west = Land::default().lake(-10, 2);
    let west = west.fill([-10, 2, 0], [0, 2, 0], Bed::Run);
    let race = Race {
        inlet: BlockPos(Land::HUB + IVec3::new(-10, 2, 0)),
        lake: BlockPos(Land::HUB + IVec3::new(-11, 2, 0)),
        top: IVec3::X,
    };
    assert_eq!(west.find(), (true, Ok(race)));
    let east = Land::default().lake(12, 2);
    let east = east.fill([0, 2, 0], [3, 2, 0], Bed::Run);
    let top = east.find().1.map(|it| it.top);
    assert_eq!(top, Ok(IVec3::NEG_X));
    // It has to get there, and to end there.
    for (end, flaw) in [(-1, WaterFlaw::Dry), (1, WaterFlaw::Passing)] {
        let land = Land::default().lake(-10, 2);
        let land = land.fill([-10, 2, 0], [end, 2, 0], Bed::Run);
        assert_eq!(land.flaw(), Some(flaw), "{end}");
    }
    // From the side it would only wet the shaft.
    let side = Land::default().fill([-4, 2, -18], [4, 2, -10], Bed::Lake);
    let side = side.fill([0, 2, -9], [0, 2, 0], Bed::Run);
    assert_eq!(side.find(), (true, Err(WaterFlaw::Passing)));
    // One layer too low is no fall, and in the way of the wheel besides.
    let low = Land::default().lake(-10, 1);
    let low = low.fill([-10, 1, 0], [0, 1, 0], Bed::Run);
    assert_eq!(low.flaw(), Some(WaterFlaw::Dry));
}

/// A channel below the wheel only turns it if the water comes from one side and falls away on
/// the other.
#[test]
fn water_below_has_to_run() {
    let race = |end| {
        let land = Land::default().lake(-10, -2);
        land.fill([-10, -2, 0], [end, -2, 0], Bed::Run)
    };
    let (over, found) = race(6).find();
    assert_eq!((over, found.map(|it| it.top)), (false, Ok(IVec3::NEG_X)));
    assert_eq!(race(0).flaw(), None);
    // It ends in front of a wall, or on flat ground.
    let wall = race(6).fill([7, -2, 0], [7, -2, 0], Bed::Solid);
    assert_eq!(wall.flaw(), Some(WaterFlaw::Still));
    let flat = race(6).fill([-20, -3, -9], [20, -3, 9], Bed::Solid);
    assert_eq!(flat.flaw(), Some(WaterFlaw::Still));
    // The sea is as high as the lake, but water can fall into it from above.
    let level = race(6).fill([7, -2, 0], [9, -2, 0], Bed::Sea);
    assert_eq!(level.flaw(), Some(WaterFlaw::Still));
    let above = race(6).fill([7, -3, 0], [9, -3, 0], Bed::Sea);
    assert_eq!(above.flaw(), None);
    // A hole beside the channel drains nothing, because its sides are walls.
    let beside = race(6).fill([7, -3, 0], [7, -2, 0], Bed::Solid);
    let beside = beside.fill([3, -3, 1], [3, -2, 1], Bed::Gap);
    assert_eq!(beside.flaw(), Some(WaterFlaw::Still));
    // Whatever runs across below the wheel only wets it.
    let across = Land::default().fill([-4, -2, -18], [4, -2, -10], Bed::Lake);
    let across = across.fill([0, -2, -9], [0, -2, 6], Bed::Run);
    assert_eq!(across.flaw(), Some(WaterFlaw::Dry));
    // A blind arm to the side makes no difference.
    let blind = across.fill([1, -2, 0], [2, -2, 0], Bed::Run);
    assert_eq!(blind.flaw(), Some(WaterFlaw::Dry));
    // The whole channel can be the one cell below the wheel, whichever way it goes.
    for (x, lake, top) in [(-1, -8, IVec3::NEG_X), (1, 1, IVec3::X)] {
        let one = Land::default().fill([0, -2, 0], [0, -2, 0], Bed::Run);
        let one = one.fill([lake, -2, -4], [lake + 7, -2, 4], Bed::Lake);
        let found = one.find().1.map(|it| it.top);
        assert_eq!(found, Ok(top), "{x}");
    }
    // The water takes a turn in front of the wheel, which stands above a dead end.
    let dead = race(3).fill([4, -3, 0], [4, -2, 0], Bed::Solid);
    let dead = dead.fill([-5, -2, 1], [-5, -2, 9], Bed::Run);
    assert_eq!(dead.flaw(), Some(WaterFlaw::Still));
}

/// A puddle is no lake, and nobody knows about land that is not in memory.
#[test]
fn small_and_unknown_water_turns_nothing() {
    let puddle = Land::default().fill([-10, 2, 0], [0, 2, 0], Bed::Run);
    let puddle = puddle.fill([-17, 2, -4], [-11, 2, 4], Bed::Lake);
    assert_eq!(puddle.0.len(), 11 + 63);
    assert_eq!(puddle.find(), (true, Err(WaterFlaw::Puddle)));
    let lake = puddle.fill([-18, 2, 0], [-18, 2, 0], Bed::Lake);
    assert_eq!(lake.flaw(), None);
    // Another puddle on the way takes nothing away.
    let lake = lake.fill([-3, 2, 1], [-3, 2, 1], Bed::Lake);
    assert_eq!(lake.flaw(), None);
    // The lake lies in the next column, which has just gone.
    let look = |pos: BlockPos| {
        if pos.0.x > -11 {
            lake.bed(pos)
        } else {
            Bed::Unseen
        }
    };
    let hub = BlockPos(Land::HUB);
    let unseen = (true, Err(WaterFlaw::Unseen));
    assert_eq!(Race::find(hub, IVec3::X, &mut None, look), unseen);
    // Above the world there is nothing that anybody could wait for.
    let top = BlockPos(IVec3::Y * (WORLD_HEIGHT - 2));
    let look = |pos: BlockPos| {
        if pos.in_world() {
            Bed::Gap
        } else {
            Bed::Unseen
        }
    };
    let dry = (false, Err(WaterFlaw::Dry));
    assert_eq!(Race::find(top, IVec3::X, &mut None, look), dry);
    // Nothing but the channel is as far as water gets.
    let most = Flow::LENGTH as i32;
    for (long, flaw) in [(most, None), (most + 1, Some(WaterFlaw::Dry))] {
        let land = Land::default().lake(1 - long, 2);
        let land = land.fill([1 - long, 2, 0], [0, 2, 0], Bed::Run);
        assert_eq!(land.flaw(), flaw, "{long}");
    }
    // Below a wheel the lake has to reach the end by itself, or a pump at the far end could keep
    // up the water that turns it, wherever along the channel the wheel stands.
    for end in [0, 1, 20, most - 1] {
        let land = |to: i32| {
            let land = Land::default().lake(end - most + 1, -2);
            land.fill([end - most + 1, -2, 0], [to, -2, 0], Bed::Run)
        };
        assert_eq!(land(end).flaw(), None, "{end}");
        assert_eq!(land(end + 1).flaw(), Some(WaterFlaw::Still), "{end}");
    }
}

/// Ice stops everything, other wheels take their part, and dry land has less water.
#[test]
fn water_is_shared_and_freezes() {
    let site = WaterSite::builder().over(true).top(Ok(IVec3::X));
    let good = site.clone().build();
    assert_eq!((good.factor(), good.flaw()), (1., None));
    let shared = site.clone().sharers(3).build();
    assert!((shared.factor() - 1. / 3.).abs() < 1e-6);
    assert_eq!(shared.flaw(), Some(WaterFlaw::Shared));
    let frozen = site.clone().sharers(3).frozen(true).build();
    assert_eq!(
        (frozen.factor(), frozen.flaw()),
        (0., Some(WaterFlaw::Frozen))
    );
    let [spring, summer, ..] = WaterSite::SEASONS;
    assert_eq!(WaterSite::level_at(spring, 0.8), spring);
    let low = WaterSite::level_at(summer, 0.1);
    assert!((low - summer * 0.7).abs() < 1e-6);
    let low = site.level(low).build();
    assert_eq!(low.flaw(), Some(WaterFlaw::Low));
}

/// A wheel gives what its file says at its rated speed, and turns as fast as a windmill in a fair
/// wind, so that both can push the same shaft.
#[test]
fn wheels_match_windmills() {
    let content = Shipped::content();
    let part = |code: &str| {
        let id = content.blocks.id(&format!("base:{code}")).unwrap();
        content.power.part(id).unwrap().kind
    };
    let PartKind::Wheel(wheel) = part("water-wheel") else {
        panic!("no wheel");
    };
    let PartKind::Rotor(mill) = part("windmill-rotor-8") else {
        panic!("no mill");
    };
    assert_eq!((wheel.over_kw, wheel.under_kw), (3., 1.5));
    let at_rated = wheel.stall(3.) * (1. - wheel.rated_rpm / wheel.free_rpm());
    let kw = Machine::power(at_rated, wheel.rated_rpm);
    assert!((kw - 3.).abs() < 1e-4, "{kw}");
    assert_eq!(wheel.free_rpm(), mill.free_rpm(8.));
    assert!((wheel.peak(3.) - 3.375).abs() < 1e-3);
}

/// The sum in the paper about mechanical power: a windmill of eight sails and a wheel below a
/// fall drive a millstone, a sawmill and a helve hammer together. In a weaker wind the windmill
/// alone cannot, and lets the sawmill wait.
#[test]
fn wind_and_water_share_the_work() {
    let mut shop = Workshop::new();
    // The wheel and the hub push the same shaft, each through its own freewheel.
    shop.put([0, 0, 0], "iron-large-gear")
        .put([0, 0, 1], "freewheel")
        .put([0, 0, 2], "windmill-rotor-8")
        .put([0, 0, -1], "iron-axle")
        .put([0, 0, -2], "iron-angle-gear")
        .put([1, 0, -2], "freewheel-west")
        .put([2, 0, -2], "iron-axle-east")
        .put([3, 0, -2], "water-wheel-east")
        .put([-1, 0, -2], "helve-hammer")
        // A step up for the two that need a faster shaft.
        .put([2, 0, 0], "iron-pinion")
        .put([2, 0, 1], "axle")
        .put([2, 0, 2], "angle-gear")
        .put([2, -1, 2], "millstone")
        .put([3, 0, 2], "gearbox-high-east")
        .put([4, 0, 2], "sawmill-south");
    let net = shop.network([0, 0, 0]);
    assert_eq!(net.nodes.len(), 15, "every part hangs on the others");
    assert_eq!(net.jam, None);
    let rest = |wind: f32, water: f32| {
        let (mut drives, mut pulls) = (Vec::new(), Vec::new());
        for (node, it) in net.nodes.iter().enumerate() {
            match it.part.kind {
                PartKind::Rotor(mill) => drives.push(Drive {
                    node,
                    stall: mill.stall(wind),
                    free: mill.free_rpm(wind),
                }),
                PartKind::Wheel(wheel) => drives.push(Drive {
                    node,
                    stall: wheel.stall(3. * water),
                    free: wheel.free_rpm(),
                }),
                PartKind::Machine(machine) => pulls.push(machine.pull(node)),
                _ => {},
            }
        }
        net.balance(&drives, &pulls)
    };
    let both = rest(6.5, 1.);
    assert!(both.shed.is_empty(), "all three work: {both:?}");
    let most = both.strain.iter().copied().fold(0., f32::max);
    assert!(most < 1., "nothing breaks: {most}");
    assert!(rest(8., 1.).speed > rest(8., 0.).speed + 1.);
    let alone = rest(6.5, 0.);
    assert_eq!(alone.shed.len(), 1, "one has to wait for its turn");
    // Whoever needs the fastest shaft waits, and the slow hammer goes on.
    let place = net.nodes.iter().position(|it| {
        let PartKind::Machine(machine) = it.part.kind else {
            return false;
        };
        machine.labor == Labor::Saw
    });
    let machines = net
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, it)| matches!(it.part.kind, PartKind::Machine(_)));
    let machines: Vec<_> = machines.map(|it| it.0).collect();
    assert_eq!(Some(machines[alone.shed[0]]), place);
}

/// Parts of iron lose half as much and stand twice as much, and the order in which they give way
/// is the old one.
#[test]
fn iron_stands_twice_as_much() {
    let content = Shipped::content();
    let part = |code: &str| {
        let id = content.blocks.id(&format!("base:{code}")).expect(code);
        *content.power.part(id).expect(code)
    };
    for code in ["axle", "bearing", "large-gear", "pinion", "angle-gear"] {
        let (wood, iron) = (part(code), part(&format!("iron-{code}")));
        assert!((iron.loss - wood.loss / 2.).abs() < 1e-6, "{code}");
        assert_eq!(iron.limit, wood.limit.map(|it| it * 2.), "{code}");
    }
    let strap = |code: &str| {
        let item = content.items.id(&format!("base:{code}")).unwrap();
        content.straps.strap(item, IVec3::X * 4).unwrap().limit
    };
    let order = [
        strap("worn-leather-belt"),
        strap("leather-belt"),
        strap("iron-chain"),
        strap("steel-chain"),
        part("iron-large-gear").limit.unwrap(),
        part("iron-gearbox").limit.unwrap(),
        part("iron-axle").limit.unwrap(),
    ];
    assert!(order.is_sorted_by(|a, b| a < b), "{order:?}");
}

/// Juice only runs into an open barrel below that has room for it, and everything else goes into
/// the slots as before.
#[test]
fn juice_needs_a_barrel() {
    let content = Shipped::content();
    let block = content.blocks.id("base:screw-press").unwrap();
    let press = content.power.machine(block).unwrap();
    let layout = content.blocks.def(block).unwrap().container.unwrap();
    let stack = |code: &str, count| {
        let item = content.items.id(&format!("base:{code}")).unwrap();
        ItemStack::fresh(item, count, &content)
    };
    let mut slots = ChestSlots::default();
    slots.0[0] = stack("blueberry", 5);
    slots.0[1] = stack("soybean", 4);
    let holds = Barrel::MOST;
    let bench = |barrel: Option<Barrel>| Bench {
        layout,
        slots,
        tub: barrel.map(|barrel| Tub { barrel, holds }),
    };
    let first = |bench: &Bench| press.batch(bench, &content).map(|it| it.0);
    // Without a barrel only the oil is worth the work.
    assert_eq!(first(&bench(None)), Some(1));
    let full = |code: &str, liters| Barrel {
        liquid: stack(code, liters),
        ..Barrel::default()
    };
    for (barrel, slot) in [
        (Barrel::default(), 0),
        (full("liquid-juice", 49), 0),
        (full("liquid-juice", 50), 1),
        (full("liquid-water", 5), 1),
        (
            Barrel {
                goods: stack("honey", 1),
                ..Barrel::default()
            },
            1,
        ),
        (
            Barrel {
                sealed: Some(9),
                ..Barrel::default()
            },
            1,
        ),
    ] {
        assert_eq!(first(&bench(Some(barrel))), Some(slot), "{barrel:?}");
    }
    let mut bench = bench(Some(Barrel::default()));
    while let Some(batch) = press.batch(&bench, &content) {
        assert!(bench.carry_out(batch, &content));
    }
    let barrel = bench.tub.unwrap().barrel;
    assert_eq!(barrel.liters(), 2);
    let counts = bench.slots.0.map(|it| it.map_or(0, |it| it.count));
    assert_eq!(counts[..8], [1, 0, 0, 0, 1, 1, 0, 0]);
    // Below a lid it becomes wine without any water.
    let mut barrel = barrel;
    barrel.seal(0.);
    assert_eq!(barrel.hours_left(0., &content), Some(120.));
    assert!(barrel.open(120., &content));
    let wine = content.items.id("base:liquid-fruit-wine");
    assert_eq!(barrel.liquid.map(|it| it.item), wine);
}

/// Whatever wears turns into the same part in a worse state, and hands bring it back.
#[test]
fn care_leads_back_to_the_start() {
    let content = Shipped::content();
    let id = |code: &str| content.blocks.id(&format!("base:{code}")).unwrap();
    let power = &content.power;
    for (code, days) in [
        ("bearing", 12),
        ("shaft-hanger", 12),
        ("iron-bearing-west", 12),
        ("iron-hanger", 12),
        ("windmill-rotor-4", 24),
        ("windmill-rotor-8-east", 24),
        ("water-wheel", 16),
    ] {
        let wear = power.wears(id(code)).expect(code);
        assert_eq!(wear.days, days, "{code}");
        assert_eq!(power.mended(wear.into), Some(id(code)));
        let [new, old] = [id(code), wear.into].map(|it| power.part(it));
        let (new, old) = (new.unwrap(), old.unwrap());
        assert!(new.is_same_piece(old), "{code}");
        let worse = old.loss > new.loss || old.kind.gives() < new.kind.gives();
        assert!(worse, "{code}");
        let mut ways = content.processing.at(wear.into);
        assert!(
            ways.any(|it| it.next(wear.into, &content.blocks) == Some(id(code)))
        );
    }
    let snowy = power.snowy(id("windmill-rotor-8")).unwrap();
    assert_eq!(power.mended(snowy), Some(id("windmill-rotor-8")));
    let PartKind::Rotor(Windmill { sail_kw, .. }) =
        power.part(snowy).unwrap().kind
    else {
        panic!("no sails");
    };
    assert_eq!(sail_kw, 0.3);
    // Nothing else ever wears.
    assert_eq!(power.wears(id("axle")), None);
}

/// A new belt takes the place of a worn one with a single click, if there is enough of it.
#[test]
fn new_belts_replace_worn_ones() {
    let mut shop = Workshop::new();
    let ends = [[0, 0, 0], [6, 0, 0]];
    shop.put(ends[0], "pulley").put(ends[1], "pulley");
    let hand = |shop: &Workshop, code: &str, count| {
        let item = shop.content.items.id(&format!("base:{code}")).unwrap();
        ItemStack::fresh(item, count, &shop.content)
    };
    let click = |shop: &Workshop, code: &str, count| {
        let pos = BlockPos(IVec3::Y * 100);
        let held = hand(shop, code, count);
        Strap::click(held.as_ref(), pos, &shop.content, shop)
    };
    shop.tie(ends, "worn-leather-belt");
    let renew = StrapAction::Renew { pieces: 2 };
    assert_eq!(click(&shop, "leather-belt", 2), Some(Ok(renew)));
    let short = Some(Err(StrapStop::Short));
    assert_eq!(click(&shop, "leather-belt", 1), short);
    let taken = Some(Err(StrapStop::Taken));
    assert_eq!(click(&shop, "iron-chain", 2), taken);
    shop.tie(ends, "leather-belt");
    assert_eq!(click(&shop, "leather-belt", 2), taken);
}

/// A pump pulls as hard as it lifts high, a hand cannot make it pour, and only the top of it does.
#[test]
fn pumps_change_by_themselves() {
    let content = Shipped::content();
    let id = |code: &str| content.blocks.id(&format!("base:{code}")).unwrap();
    let (dry, wet) = (id("screw-pump"), id("screw-pump-pouring"));
    let power = &content.power;
    assert_eq!((power.next(dry), power.next(wet)), (Some(wet), Some(dry)));
    assert_eq!(power.shifted(dry), None);
    let [dry, wet] = [dry, wet].map(|it| *power.part(it).unwrap());
    assert!(dry.through && dry.turns_into(&wet));
    let PartKind::Machine(pump) = wet.kind else {
        panic!("no pump");
    };
    assert!(pump.pours() && matches!(pump.task, Task::Lift { .. }));
    // Eight of them take what the largest pump in the paper does.
    assert_eq!(pump.kw * Machine::LIFT as f32, 2.);
}

/// Land that goes out of sight never makes a race good that was none before.
#[test]
fn land_out_of_sight_turns_nothing() {
    let find = |land: &Land, hidden: &dyn Fn(IVec3) -> bool| {
        let look = |pos: BlockPos| {
            if hidden(pos.0 - Land::HUB) {
                Bed::Unseen
            } else {
                land.bed(pos)
            }
        };
        Race::find(BlockPos(Land::HUB), IVec3::X, &mut None, look).1
    };
    // The channel turns a corner before it ends at a wall, or below a wheel goes on past it.
    let below = Land::default().lake(-10, -2);
    let below = below.fill([-10, -2, 0], [6, -2, 0], Bed::Run);
    let bent = below.copy().fill([6, -2, 1], [6, -2, 4], Bed::Run);
    let bent = bent.fill([5, -2, 5], [7, -2, 5], Bed::Solid);
    assert_eq!(find(&bent, &|_| false), Err(WaterFlaw::Still));
    assert_eq!(find(&bent, &|at| at.z > 0), Err(WaterFlaw::Unseen));
    let above = Land::default().lake(-10, 2);
    let above = above.fill([-10, 2, 0], [3, 2, 0], Bed::Run);
    assert_eq!(find(&above, &|_| false), Err(WaterFlaw::Passing));
    assert_eq!(find(&above, &|at| at.x > 0), Err(WaterFlaw::Unseen));
    // Two channels that both get lost there can be the same one.
    let round = Land::default().lake(-10, -2);
    let round = round.fill([-10, -2, 0], [6, -2, 0], Bed::Run);
    let round = round.fill([-4, -2, 1], [-4, -2, 6], Bed::Run);
    let round = round.fill([4, -2, 1], [4, -2, 6], Bed::Run);
    let round = round.fill([-3, -2, 6], [3, -2, 6], Bed::Run);
    assert_eq!(find(&round, &|_| false), Err(WaterFlaw::Still));
    assert_eq!(find(&round, &|at| at.z > 5), Err(WaterFlaw::Unseen));
    // Neither do puddles beside the channel tell anything about it, wherever they go on.
    let pools = below.fill([-3, -2, 1], [-3, -2, 6], Bed::Lake);
    let pools = pools.fill([3, -2, 1], [3, -2, 6], Bed::Lake);
    let race = find(&pools, &|at| at.z > 5);
    assert_eq!(race.map(|it| it.top), Ok(IVec3::NEG_X));
    // Something else out of sight does not matter.
    let plain = Land::default().lake(-10, -2);
    let plain = plain.fill([-10, -2, 0], [6, -2, 0], Bed::Run);
    let race = find(&plain, &|at| at.z.abs() > 4);
    assert_eq!(race.map(|it| it.top), Ok(IVec3::NEG_X));
}

/// With water from both sides the shortest race counts, whichever way the wheel looks.
#[test]
fn both_ways_through_are_worth_a_look() {
    let land = Land::default().lake(-30, -2);
    let land = land.fill([-30, -2, 0], [22, -2, 0], Bed::Run);
    // The other lake and its own end are near.
    let land = land.fill([2, -2, 1], [9, -2, 9], Bed::Lake);
    let land = land.fill([-3, -2, 1], [-3, -2, 1], Bed::Run);
    for along in [IVec3::X, IVec3::NEG_X] {
        let look = |pos: BlockPos| land.bed(pos);
        let race = Race::find(BlockPos(Land::HUB), along, &mut None, look).1;
        assert_eq!(race.map(|it| it.top), Ok(IVec3::X), "{along}");
    }
}

/// Channels that lead everywhere stop a wheel as soon as one of them gets around it, so that a
/// look at them stays short.
#[test]
fn a_sheet_of_water_is_quickly_seen_through() {
    let land = Land::default().fill([-37, -2, -37], [37, -2, 37], Bed::Run);
    let reads = std::cell::Cell::new(0);
    let look = |pos: BlockPos| {
        reads.set(reads.get() + 1);
        land.bed(pos)
    };
    let race = Race::find(BlockPos(Land::HUB), IVec3::X, &mut None, look).1;
    assert_eq!(race, Err(WaterFlaw::Still));
    assert!(reads.get() < 200, "{}", reads.get());
}

/// Water that has a way around the wheel leaves it alone, however long it is to walk that way from
/// one side of the wheel to the other.
#[test]
fn water_takes_the_way_around() {
    for depth in [18, 21, 24, 43, 80] {
        let ring = |through: bool| {
            let land = Land::default().fill([-3, -2, 0], [3, -2, 0], Bed::Run);
            let land = land.fill([-3, -2, 0], [-3, -2, depth], Bed::Run);
            let land = land.fill([3, -2, 0], [3, -2, depth], Bed::Run);
            let end = if through { 3 } else { -1 };
            let land = land.fill([-3, -2, depth], [end, -2, depth], Bed::Run);
            // The lake and the drop lie half way along both sides.
            let land = land.fill([-12, -2, 8], [-4, -2, 16], Bed::Lake);
            land.fill([4, -2, 12], [6, -2, 12], Bed::Run)
        };
        assert_eq!(ring(false).flaw(), None, "{depth}");
        assert_eq!(ring(true).flaw(), Some(WaterFlaw::Still), "{depth}");
    }
}

/// A way around that only one side of the channel gets to see counts as well once a part of it is
/// out of sight.
#[test]
fn half_a_way_around_is_enough_to_wait() {
    let run = |land: Land, from: [i32; 2], to: [i32; 2]| {
        let [from, to] = [from, to].map(|[x, z]| [x, -2, z]);
        land.fill(from, to, Bed::Run)
    };
    let land = Land::default().lake(-3, -2);
    let land = run(land, [-3, 0], [26, 0]);
    let around = run(land.copy(), [-3, -7], [-3, 0]);
    let around = run(around, [-3, -7], [0, -7]);
    let around = run(around, [0, -7], [0, -4]);
    let around = run(around, [0, -4], [23, -4]);
    let around = run(around, [23, -4], [23, 0]);
    // The lake of the helper would touch the way around.
    let around = around.fill([-11, -2, -9], [-4, -2, -2], Bed::Gap);
    let around = around.fill([-11, -2, -1], [-4, -2, 6], Bed::Lake);
    assert_eq!(around.flaw(), Some(WaterFlaw::Still));
    let look = |pos: BlockPos| {
        if pos.0.z < -5 {
            Bed::Unseen
        } else {
            around.bed(pos)
        }
    };
    let race = Race::find(BlockPos(Land::HUB), IVec3::X, &mut None, look).1;
    assert_eq!(race, Err(WaterFlaw::Unseen));
    assert_eq!(land.flaw(), None);
}

/// A wheel goes on with its own lake when only the far end of that goes out of sight, and does not
/// take the water of another one.
#[test]
fn a_known_lake_stays_one() {
    let land = Land::default().lake(-20, 2);
    let land = land.fill([-20, 2, 0], [0, 2, 0], Bed::Run);
    // The near lake is just large enough.
    let land = land.fill([-5, 2, 1], [-5, 2, 65], Bed::Lake);
    let near = |pos: BlockPos| {
        if pos.0.z > 40 {
            Bed::Unseen
        } else {
            land.bed(pos)
        }
    };
    let hub = BlockPos(Land::HUB);
    let find = |mut known, look: &dyn Fn(BlockPos) -> Bed| {
        let race = Race::find(hub, IVec3::X, &mut known, look).1;
        race.unwrap()
    };
    let own = find(None, &|pos| land.bed(pos));
    assert_eq!(own.inlet.0.x, -5);
    assert_eq!(find(Some(own), &near), own);
    assert_eq!(find(None, &near).inlet.0.x, -20);
    // Even if nothing of it is left to see.
    let gone = |pos: BlockPos| {
        if pos.0.z > 0 && pos.0.x < -1 {
            Bed::Unseen
        } else {
            land.bed(pos)
        }
    };
    assert_eq!(find(Some(own), &gone), own);
    // Another puddle beside the same inlet is not the lake, wherever it ends.
    let land = land.fill([-5, 2, 1], [-5, 2, 65], Bed::Gap);
    let land = land.fill([-5, 2, -9], [-5, 2, -1], Bed::Lake);
    let look = |pos: BlockPos| {
        if pos.0.z < -5 {
            Bed::Unseen
        } else {
            land.bed(pos)
        }
    };
    assert_eq!(find(Some(own), &look).inlet.0.x, -20);
}

/// One side with more channels than anybody follows does no harm, as long as the other one ends in
/// sight.
#[test]
fn a_vast_side_is_no_way_around() {
    let land = Land::default().lake(-60, -2);
    let land = land.fill([-60, -2, -45], [-3, -2, 45], Bed::Run);
    let land = land.fill([-2, -2, 0], [3, -2, 0], Bed::Run);
    assert_eq!(land.flaw(), Some(WaterFlaw::Dry), "the lake is too far");
    let land = land.fill([-12, -2, 40], [-3, -2, 49], Bed::Lake);
    assert_eq!(land.flaw(), None);
    let both = land.copy().fill([4, -2, 0], [60, -2, 0], Bed::Run);
    let both = both.fill([5, -2, -45], [60, -2, 45], Bed::Run);
    // Its water falls away right beside the wheel.
    let both = both.fill([1, -2, 1], [1, -2, 1], Bed::Run);
    assert_eq!(both.flaw(), Some(WaterFlaw::Still));
    // With one of them out of sight nobody can tell.
    let look = |pos: BlockPos| {
        if pos.0.x > 40 {
            Bed::Unseen
        } else {
            land.bed(pos)
        }
    };
    let race = Race::find(BlockPos(Land::HUB), IVec3::X, &mut None, look).1;
    assert_eq!(race.map(|it| it.top), Ok(IVec3::NEG_X));
    let part = land.copy().fill([4, -2, 0], [60, -2, 0], Bed::Run);
    let part = part.fill([1, -2, 1], [1, -2, 1], Bed::Run);
    let look = |pos: BlockPos| {
        if pos.0.x > 40 {
            Bed::Unseen
        } else {
            part.bed(pos)
        }
    };
    let race = Race::find(BlockPos(Land::HUB), IVec3::X, &mut None, look).1;
    assert_eq!(race, Err(WaterFlaw::Unseen));
}

/// Nobody trusts a lake any more that has got too small, whatever else is out of sight in that
/// moment or later.
#[test]
fn a_drained_lake_is_forgotten() {
    let land = Land::default().fill([-20, 2, 0], [0, 2, 0], Bed::Run);
    let full = land.copy().fill([-5, 2, 1], [-5, 2, 65], Bed::Lake);
    let hub = BlockPos(Land::HUB);
    let mut known = None;
    let mut find = |look: &dyn Fn(BlockPos) -> Bed| {
        Race::find(hub, IVec3::X, &mut known, look)
            .1
            .map(|it| it.top)
    };
    assert_eq!(find(&|pos| full.bed(pos)), Ok(IVec3::X));
    let small = full.fill([-5, 2, 60], [-5, 2, 65], Bed::Gap);
    // First the far end of the channel goes, and then some of the water.
    let far = |pos: BlockPos| {
        if pos.0.x < -12 {
            Bed::Unseen
        } else {
            small.bed(pos)
        }
    };
    assert_eq!(find(&far), Err(WaterFlaw::Unseen));
    let more = |pos: BlockPos| {
        if pos.0.z > 40 { Bed::Unseen } else { far(pos) }
    };
    assert_eq!(find(&more), Err(WaterFlaw::Unseen));
}
