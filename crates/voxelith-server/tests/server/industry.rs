//! Fire whole loads in a walled kiln, grow crops below glass, and walk on paved roads.
use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, CellState, ChunkPos, Dome, DomeDef, Feat,
    FireState, GameMode, ItemStack, Task,
};
use voxelith_protocol::{FarmBatch, FarmView, FirePit, MiningTarget};
use voxelith_server::ChunkMap;

use super::harness::Harness;

impl Harness {
    /// Build a kiln of one kind of bricks around a hearth, with its open door to the east, and
    /// stand inside.
    fn kiln_house(brick: &str) -> (Self, BlockPos) {
        let mut h = Self::yard(1);
        let hearth = h.near(-1, 0, 0);
        h.set(hearth, h.id("base:kiln-hearth").into());
        h.wall_in(hearth, h.id(&format!("base:{brick}")));
        (h, hearth)
    }

    /// Put up all walls around a hearth.
    fn wall_in(&mut self, hearth: BlockPos, brick: BlockId) {
        let door = Self::kiln_door(hearth);
        for at in DomeDef::walls_around(hearth) {
            if at != door && at.0 != door.0 + IVec3::Y {
                self.set(at, brick.into());
            }
        }
        self.stamp(door, self.id("base:furnace-door-open-east"));
        let above = BlockPos(door.0 + IVec3::Y);
        self.stamp(above, self.id("base:furnace-door-open-upper-east"));
    }

    /// Name the lower cell of the door.
    fn kiln_door(hearth: BlockPos) -> BlockPos {
        BlockPos(hearth.0 + IVec3::X * 2)
    }

    /// Open or shut the door.
    fn swing_kiln(&mut self, hearth: BlockPos) {
        self.player(0).inventory.hotbar[0] = None;
        self.interact(0, Self::kiln_door(hearth), Self::MAIN);
        self.pump(2);
    }

    /// Look into the hearth.
    fn dome(&self, hearth: BlockPos) -> Dome {
        match self.layer(hearth).fires.get(&hearth.local()) {
            Some(FireState::Dome(inside)) => Some(*inside),
            _ => None,
        }
        .expect("a hearth")
    }

    /// Change what the hearth remembers.
    fn set_dome(&mut self, hearth: BlockPos, inside: Dome) {
        let fires = &mut self.layer_mut(hearth).fires;
        fires.insert(hearth.local(), FireState::Dome(inside));
    }

    /// Fill the first cells of the chamber with raw pieces.
    fn load_kiln(&mut self, hearth: BlockPos, pieces: &[&str]) {
        for (at, code) in DomeDef::chamber_around(hearth).zip(pieces) {
            self.set(at, self.material(code).into());
        }
    }

    /// Look up a block of the pack, or the air.
    fn material(&self, code: &str) -> BlockId {
        if code == "air" {
            BlockId::AIR
        } else {
            self.id(&format!("base:{code}"))
        }
    }

    /// List what stands in the chamber.
    fn chamber(&self, hearth: BlockPos) -> Vec<&str> {
        let cells = DomeDef::chamber_around(hearth);
        cells
            .map(|at| self.code(at))
            .filter(|it| *it != "air")
            .collect()
    }

    /// Stoke and light the hearth, step out and shut the door.
    fn fire_up(&mut self, hearth: BlockPos, coal: &str, count: u16) {
        assert_eq!(self.click_with(hearth, coal, count), 0, "{coal}");
        self.click_with(hearth, "base:torch", 1);
        assert_eq!(self.code(hearth), "kiln-hearth-lit");
        self.move_player(hearth.0.as_dvec3() + DVec3::new(4.5, 0., 0.5));
        self.swing_kiln(hearth);
        assert_eq!(self.code(Self::kiln_door(hearth)), "furnace-door-east");
    }

    /// Count the cracked bricks in the walls.
    fn cracks(&self, hearth: BlockPos) -> usize {
        let walls = DomeDef::walls_around(hearth);
        walls
            .filter(|&at| self.code(at).ends_with("-cracked"))
            .count()
    }
}

/// A full load of bricks takes ten hours with any coal. Glass and cement wait for a hotter
/// fire without any harm, and nothing else in the chamber changes.
#[test]
fn a_kiln_fires_its_whole_load() {
    let (mut h, hearth) = Harness::kiln_house("refractory-bricks-3");
    // Nothing burns in an empty kiln, and firewood is no coal.
    assert_eq!(h.click_with(hearth, "base:firewood", 3), 3);
    assert_eq!(h.click_with(hearth, "base:lignite", 1), 0);
    h.click_with(hearth, "base:torch", 1);
    assert_eq!(h.code(hearth), "kiln-hearth");
    // The upper layer stands on the stacks below it.
    let mut load = vec!["brick-stack-raw"; 17];
    load[0] = "glass-batch";
    load[1] = "cement-meal";
    load[2] = "chest";
    // Neither trays nor chests carry a stack.
    load[8] = "air";
    load[9] = "air";
    load[10] = "air";
    // The last two go in behind the fire, or nobody would get to the hearth.
    let front = [4, 13].map(|it| std::mem::replace(&mut load[it], "air"));
    h.load_kiln(hearth, &load);
    h.fire_up(hearth, "base:lignite", 7);
    [load[4], load[13]] = front;
    h.load_kiln(hearth, &load);
    let before = h.dome(hearth);
    assert_eq!(
        (before.heat, before.whole, before.loaded),
        (1100, true, true)
    );
    h.pass(5.);
    let world = h.clients[0].world_mut();
    let seen = world
        .query::<&FirePit>()
        .iter(world)
        .find_map(|pit| pit.dome);
    assert!((seen.unwrap().baked - h.dome(hearth).baked).abs() < 0.1);
    // Whoever stands beside it learns something.
    let mut inside = h.dome(hearth);
    inside.baked = 9.9999;
    h.set_dome(hearth, inside);
    h.pump(10);
    let mut fired = load.clone();
    fired.retain(|it| *it != "air");
    for it in &mut fired {
        if *it == "brick-stack-raw" {
            *it = "brick-stack";
        }
    }
    assert_eq!(h.chamber(hearth), fired);
    assert!(h.deeds().feats.contains(&Feat::Kiln));
    let bricks = h.content.blocks.def(h.id("base:brick-stack")).unwrap();
    assert_eq!(bricks.mining.drops[0].count, 4..=4);
    // Better coal in a dead hearth sets another heat, and an old one keeps its own.
    h.pass(8.);
    assert_eq!(h.code(hearth), "kiln-hearth");
    for (coal, count, left) in [
        ("base:coal", 6, ["glass-cake", "cement-meal"]),
        ("base:charcoal", 11, ["glass-cake", "clinker-heap"]),
    ] {
        h.swing_kiln(hearth);
        for at in DomeDef::chamber_around(hearth)
            .filter(|at| at.0.x > hearth.0.x && at.0.z == hearth.0.z)
        {
            h.set(at, BlockId::AIR.into());
        }
        h.fire_up(hearth, coal, count);
        h.pass(10.5);
        assert_eq!(h.chamber(hearth)[..2], left, "{coal}");
        // The rest of it burns away before the next coal comes.
        h.pass(4.);
    }
}

/// While the door is open or a wall is missing the coal burns for nothing. Whoever moves a piece
/// begins anew, and cooler coal cools the whole firing.
#[test]
fn heat_stays_only_between_whole_walls() {
    let (mut h, hearth) = Harness::kiln_house("bricks");
    h.load_kiln(hearth, &["glass-batch", "limestone-heap"]);
    h.fire_up(hearth, "base:coal", 8);
    h.pass(4.);
    let baked = h.dome(hearth).baked;
    assert!((baked - 4.).abs() < 0.5, "{baked}");
    h.swing_kiln(hearth);
    h.pass(1.);
    assert!((h.dome(hearth).baked - baked).abs() < 0.1);
    // Lignite is too cool for the glass, whatever burnt before.
    assert_eq!(h.click_with(hearth, "base:lignite", 1), 0);
    assert_eq!(h.dome(hearth).heat, 1100);
    h.swing_kiln(hearth);
    let brick = BlockPos(hearth.0 + IVec3::new(-2, 1, 0));
    h.set(brick, BlockId::AIR.into());
    assert!(!h.dome(hearth).whole);
    h.set(brick, h.id("base:bricks-cracked").into());
    assert!(!h.dome(hearth).whole);
    h.set(brick, h.id("base:bricks").into());
    assert!(h.dome(hearth).whole);
    h.load_kiln(hearth, &["air"]);
    assert!(h.dome(hearth).baked < 0.01);
    h.pass(10.2);
    assert_eq!(h.chamber(hearth), ["quicklime-heap"]);
}

/// Each kind of bricks cracks as often as the handbook says, one by one, and leaves a gap.
#[test]
fn kiln_walls_crack_as_often_as_they_should() {
    // The best bricks take more firings to see one break. The chances of a test are the same in
    // every run.
    for (brick, nominal, rounds, least, most) in [
        ("bricks", 0.2, 50, 0.17, 0.23),
        ("refractory-bricks-1", 0.1, 60, 0.08, 0.12),
        ("refractory-bricks-2", 0.05, 60, 0.035, 0.065),
        ("refractory-bricks-3", 0.001, 200, 0.0002, 0.002),
    ] {
        let (mut h, hearth) = Harness::kiln_house(brick);
        let id = h.id(&format!("base:{brick}"));
        let walls = DomeDef::walls_around(hearth);
        let walls: Vec<_> = walls.filter(|&at| h.block(at) == id).collect();
        assert_eq!(walls.len(), 31);
        let mut broken = 0;
        for _ in 0..rounds {
            let fired = Dome::builder().fired(Some(1100)).build();
            h.set_dome(hearth, fired);
            // A game minute takes two seconds.
            h.pump(Harness::ticks(std::time::Duration::from_millis(2100)));
            assert_eq!(h.dome(hearth).fired, None);
            broken += h.cracks(hearth);
            for &at in &walls {
                h.stamp(at, CellState::from(id));
            }
        }
        let share = broken as f64 / f64::from(rounds * 31);
        println!("takes {brick}: {broken} of {}, {nominal}", rounds * 31);
        assert!((least..=most).contains(&share), "{brick}: {share}");
    }
}

/// A house of glass keeps the warmth in by the share of glass in its roof, also below snow. A
/// roof of stone or a gap does nothing, and neither do windows in the walls.
#[test]
fn glass_warms_the_field_below() {
    let mut h = Harness::yard(1);
    let soil = h.near(3, -1, 3);
    let field = h.id("base:farmland-medium");
    for (x, z) in [(0, 0), (1, 0)] {
        h.set(BlockPos(soil.0 + IVec3::new(x, 0, z)), field.into());
    }
    // Whole degrees are all that anybody sees.
    let warmth = |h: &Harness| FarmView::from(&h.farm(soil)).glass;
    let house = |h: &mut Harness, roof: [&str; 2]| {
        for y in 1..=3 {
            for (x, z) in (-1..=2).flat_map(|x| (-1..=1).map(move |z| (x, z))) {
                let inside = (0..=1).contains(&x) && z == 0;
                let code = match (inside, y) {
                    (true, 1 | 2) => continue,
                    (true, _) => roof[usize::from(x == 1)],
                    _ => "glass",
                };
                let at = BlockPos(soil.0 + IVec3::new(x, y, z));
                h.set(at, h.material(code).into());
            }
        }
        h.pass(1.1);
        warmth(h)
    };
    // What the player has heard of it last.
    let told = |h: &Harness| {
        let news = h.received::<FarmBatch>(0).iter().rev();
        let mut news = news.filter(|it| it.chunk == soil.chunk());
        let view = news
            .find_map(|it| it.farms.iter().find(|(at, _)| *at == soil.local()));
        view.map(|(_, view)| *view)
    };
    assert_eq!(warmth(&h), 0);
    for (roof, expected) in [
        (["glass", "glass"], 10),
        (["glass", "granite"], 5),
        // A window only closes the side at which it stands.
        (["glass-pane", "glass"], 0),
        (["granite", "granite"], 0),
        (["glass", "air"], 0),
        (["glass-red", "glass"], 10),
    ] {
        assert_eq!(house(&mut h, roof), expected, "{roof:?}");
        assert_eq!(told(&h), Some(FarmView::from(&h.farm(soil))), "{roof:?}");
    }
    let window = BlockPos(soil.0 + IVec3::new(0, 1, -1));
    h.set(window, h.id("base:glass-pane").into());
    let snow = BlockPos(soil.0 + IVec3::Y * 4);
    h.stamp(snow, h.id("base:snow-layer-3"));
    h.pass(1.1);
    assert_eq!(warmth(&h), 10);
    // New farmland in there does not have to wait for the next hour.
    h.set(soil, h.id("base:soil-medium").into());
    h.set(soil, field.into());
    assert_eq!(warmth(&h), 10);
    // A harvest counts by the roof of that moment, not by that of the last hour.
    let crop = BlockPos(soil.0 + IVec3::Y);
    h.move_player(crop.0.as_dvec3() + DVec3::new(1.5, 0., 0.5));
    h.player(0).inventory.hotbar[0] = None;
    for (code, praised) in [("granite", false), ("glass", true)] {
        for x in 0..=1 {
            let roof = BlockPos(soil.0 + IVec3::new(x, 3, 0));
            h.set(roof, h.material(code).into());
        }
        h.set(crop, h.id("base:crop-carrot-6").into());
        h.interact(0, crop, Harness::MAIN);
        h.pump(3);
        assert_eq!(h.code(crop), "air");
        assert_eq!(h.praise().contains(&Feat::Glass), praised, "{code}");
    }
    // Whoever changes the roof and leaves at once finds what the new one has done.
    for x in 0..=1 {
        let roof = BlockPos(soil.0 + IVec3::new(x, 3, 0));
        h.set(roof, h.id("base:granite").into());
    }
    let h = h.restart();
    assert_eq!(warmth(&h), 0);
}

/// Saltpeter from a cave feeds two nutrients of a field.
#[test]
fn saltpeter_feeds_a_field() {
    let mut h = Harness::yard(1);
    let soil = h.near(2, -1, 0);
    h.set(soil, h.id("base:farmland-low").into());
    assert_eq!(h.click_with(soil, "base:saltpeter", 3), 2);
    let feed = h.farm(soil).feed;
    assert_eq!(feed, [20., 0., 20.]);
    let more: ItemStack = h.stack("base:bone-meal", 1);
    let def = h.content.items.def(more.item).unwrap();
    assert_eq!(def.fertilizer.unwrap().feed, [0., 30., 0.]);
}

/// The wind spins and weaves on its own. In a day at its rated speed one loom makes several times
/// as much as two hands that never rest, and it feeds on fiber alone.
#[test]
fn the_wind_weaves_cloth() {
    let mut h = Harness::windy();
    h.player(0).mode = GameMode::Survival;
    let y = 30;
    h.rig(&[
        ([0, y, 1], "windmill-rotor-8"),
        ([0, y, 0], "large-gear"),
        ([2, y, 0], "pinion"),
        ([2, y, -1], "power-loom-east"),
    ]);
    let loom = h.aloft([2, y, -1]);
    for (slot, code, count) in [
        (0, "flax-fiber", 7),
        (1, "wool", 2),
        (2, "linen-thread", 20),
        (3, "reed", 4),
    ] {
        h.charge(loom, slot, code, count);
    }
    h.wait(60.);
    for (code, count) in [
        ("linen-cloth", 3),
        ("flax-fiber", 1),
        ("wool-cloth", 1),
        ("windmill-sail", 1),
        ("rope", 1),
    ] {
        assert_eq!(h.holds(loom, code), count, "{code}");
    }
    assert!(h.praise().contains(&Feat::Weave));
    let seconds = |station: &str, input: &str| {
        let station = h.id(&format!("base:{station}"));
        let input = h.stack(&format!("base:{input}"), 64);
        let book = &h.content.processing;
        let process = book.find(station, Some(&input), &h.content.items);
        let process = process.expect("work for hands");
        let made = f32::from(process.outputs[0].1);
        let takes = f32::from(process.input.unwrap().count);
        (process.duration.as_secs_f32(), takes, made)
    };
    // A cloth takes four threads, and hands spin two of them at once.
    let (weaving, threads, _) = seconds("loom", "linen-thread");
    let (spinning, _, spun) = seconds("spinning-wheel", "flax-fiber");
    let by_hand = weaving + spinning * threads / spun;
    let (batch, ..) = seconds("power-loom", "flax-fiber");
    let machine = h.content.power.machine(h.id("base:power-loom")).unwrap();
    let Task::Batches { pace, .. } = machine.task else {
        panic!("a loom works in batches");
    };
    let day = 2880.;
    let [hand, loom] = [day / by_hand, day * pace / batch];
    println!("takes a day: {hand} cloth by hand, {loom} at rated speed");
    assert!((hand - 240.).abs() < 1. && (loom - 960.).abs() < 1.);
}

/// A kiln goes on without anybody near, also across the seam of two columns, each of which
/// comes into memory on its own and sees only half of the walls.
#[test]
fn a_kiln_fires_while_nobody_is_there() {
    let mut h = Harness::connected(1);
    let feet = h.near(0, 0, 0).0;
    let edge = |at: i32| at - at.rem_euclid(CHUNK_SIZE);
    let hearth = BlockPos(IVec3::new(edge(feet.x), feet.y, edge(feet.z) + 2));
    let from = h.hours() - 10.5;
    for (x, z) in (-3..=3).flat_map(|x| (-3..=3).map(move |z| (x, z))) {
        let floor = BlockPos(hearth.0 + IVec3::new(x, -1, z));
        h.seed_cell(floor, "base:granite", None, from);
    }
    for at in DomeDef::walls_around(hearth) {
        let code = match at.0 - hearth.0 {
            IVec3 { x: 2, y: 0, z: 0 } => "base:furnace-door-east",
            IVec3 { x: 2, y: 1, z: 0 } => "base:furnace-door-upper-east",
            _ => "base:refractory-bricks-3",
        };
        h.seed_cell(at, code, None, from);
    }
    let floor = DomeDef::chamber_around(hearth);
    let floor: Vec<_> = floor.filter(|at| at.0.y == hearth.0.y).collect();
    for &at in &floor {
        h.seed_cell(at, "base:tile-stack-raw", None, from);
    }
    let fire = Dome::builder()
        .fuel_hours(20.)
        .heat(1100)
        .whole(true)
        .loaded(true)
        .build();
    let fire = Some(FireState::Dome(fire));
    h.seed_cell(hearth, "base:kiln-hearth-lit", fire, from);
    h.admit();
    h.pump(4);
    for at in floor {
        assert_eq!(h.code(at), "tile-stack", "{at:?}");
    }
    let inside = h.dome(hearth);
    assert_eq!((inside.fired, inside.loaded), (None, false));
    assert!((inside.fuel_hours - 9.5).abs() < 0.1, "{inside:?}");
}

/// While a part of a kiln that is done is not there, nobody puts another piece into it, takes the
/// floor away below one, or buries one like in a pit. What went in comes out.
#[test]
fn nobody_swaps_the_load_of_a_kiln_that_waits() {
    let mut h = Harness::yard(1);
    let feet = h.near(0, 0, 0).0;
    let edge = feet.x - feet.x.rem_euclid(CHUNK_SIZE);
    let hearth = BlockPos(IVec3::new(edge, feet.y, feet.z));
    let at = |x, y, z| BlockPos(hearth.0 + IVec3::new(x, y, z));
    let granite = h.id("base:granite");
    for (x, z) in (-4..=4).flat_map(|x| (-4..=4).map(move |z| (x, z))) {
        h.stamp(at(x, -1, z), granite);
        for y in 0..3 {
            h.stamp(at(x, y, z), BlockId::AIR);
        }
    }
    h.set(hearth, h.id("base:kiln-hearth").into());
    let done = Dome::builder().heat(1300).fired(Some(1300)).build();
    // Some columns to one side of the seam are gone for a while, with the hearth or without.
    let hide = |h: &mut Harness, east: bool| {
        let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
        let far = |it: &&ChunkPos| (it.0.x >= hearth.chunk().0.x) == east;
        let gone: Vec<_> = chunks.0.keys().filter(far).copied().collect();
        gone.into_iter()
            .map(|at| (at, chunks.0.remove(&at).unwrap()))
            .collect::<Vec<(ChunkPos, _)>>()
    };
    let show = |h: &mut Harness, hidden: Vec<(ChunkPos, _)>| {
        let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
        chunks.0.extend(hidden);
    };
    h.set_dome(hearth, done);
    h.move_player(at(-3, 0, 0).0.as_dvec3() + DVec3::new(0.5, 0., 0.5));
    let hidden = hide(&mut h, true);
    let place = |h: &mut Harness, to: BlockPos, code: &str| {
        h.in_hand(0, code, 1);
        let request = h.place(0, to, Harness::MAIN);
        assert_eq!(request.pos, to);
        h.pump(2);
    };
    place(&mut h, at(-1, 0, 0), "base:glass-batch");
    assert_eq!(h.code(at(-1, 0, 0)), "air");
    // Outside of the chamber nothing waits.
    place(&mut h, at(-3, 0, 1), "base:glass-batch");
    assert_eq!(h.code(at(-3, 0, 1)), "glass-batch");
    show(&mut h, hidden);

    let (glass, clay) = (at(0, 0, -1), at(1, 0, 1));
    h.set_dome(hearth, Dome::builder().build());
    h.set(glass, h.id("base:glass-batch").into());
    h.dig_in(clay, "base:brick-stack-raw");
    h.move_player(at(3, 0, 0).0.as_dvec3() + DVec3::new(0.5, 0., 0.5));
    let hidden = hide(&mut h, false);
    h.set_dome(hearth, done);
    let left = h.click_with(clay, "base:dry-grass", 8);
    assert_eq!((left, h.code(clay)), (8, "brick-stack-raw"));
    let pick = h.stack("base:iron-pickaxe", 1);
    h.player(0).inventory.hotbar[0] = Some(pick);
    h.send(0, MiningTarget::from(Some(at(0, -1, -1))));
    h.pump(80);
    h.send(0, MiningTarget::from(None));
    h.pump(5);
    // Not even if something else stands between that and the ground.
    let (pile, base) = (at(1, 0, -1), at(1, -1, -1));
    h.set(base, h.id("base:firewood-pile-4").into());
    h.stamp(at(1, -2, -1), granite);
    h.set(pile, h.id("base:glass-batch").into());
    h.send(0, MiningTarget::from(Some(at(1, -2, -1))));
    h.pump(80);
    h.send(0, MiningTarget::from(None));
    h.pump(5);
    assert_eq!(h.code(pile), "glass-batch");
    // What is no part of the kiln may go. Bricks could belong to another one out of sight.
    h.set(at(1, 1, -1), granite.into());
    h.break_down(at(1, 1, -1));
    // The upper half of the door would take the lower one along.
    h.stamp(at(2, 0, 0), h.id("base:furnace-door-east"));
    h.stamp(at(2, 1, 0), h.id("base:furnace-door-upper-east"));
    h.send(0, MiningTarget::from(Some(at(2, 1, 0))));
    h.pump(80);
    h.send(0, MiningTarget::from(None));
    h.pump(5);
    assert_eq!(h.code(at(2, 1, 0)), "furnace-door-upper-east");
    assert_eq!(h.code(glass), "glass-batch");
    show(&mut h, hidden);
    h.pass(0.1);
    assert_eq!(
        [glass, clay].map(|it| h.code(it)),
        ["glass-cake", "brick-stack"]
    );
}

/// Clinker lies higher than the meal did, so a kiln waits for whoever stands on that.
#[test]
fn a_kiln_holds_nobody_in_its_load() {
    let mut h = Harness::yard(1);
    let hearth = h.near(-2, 0, 0);
    h.set(hearth, h.id("base:kiln-hearth").into());
    let meal = BlockPos(hearth.0 - IVec3::X);
    h.set(meal, h.id("base:cement-meal").into());
    h.move_player(meal.0.as_dvec3() + DVec3::new(0.5, 0.5, 0.5));
    let done = Dome::builder().heat(1300).fired(Some(1300)).build();
    h.set_dome(hearth, done);
    h.pass(0.1);
    assert_eq!(h.code(meal), "cement-meal");
    h.move_player(meal.0.as_dvec3() + DVec3::new(-1.5, 0., 0.5));
    h.pass(0.1);
    assert_eq!(h.code(meal), "clinker-heap");
}
