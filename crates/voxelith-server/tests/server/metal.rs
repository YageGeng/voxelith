//! From firewood to the first copper heads, alone, in company and after a long absence.
use std::collections::HashSet;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, Cast, Charring, ChunkPos, Feat, FireState, Forge,
    GameMode, HeldSlot, HeldSlot::Offhand, Hot, ItemStack, Load, Melt,
    Smoulder,
};
use voxelith_protocol::{
    CastChanged, FirePit, Hold, HoldUse, Pause, WorkStopped,
};
use voxelith_server::{ChunkMap, ServerConfig};

use super::harness::Harness;

impl Harness {
    /// The slot in which these tests hold their things.
    const MAIN: HeldSlot = HeldSlot::Hotbar(0);

    /// Let some hours pass in one step.
    pub fn pass(&mut self, hours: f64) {
        let hour = self.hours() + hours;
        self.player(0).mode = GameMode::Creative;
        self.jump_to(hour - 0.25);
        self.player(0).mode = GameMode::Survival;
        self.pump(2);
    }

    /// Leave nothing in a cell, with all consequences.
    fn clear(&mut self, pos: BlockPos) {
        let world = self.server.world_mut();
        assert!(ChunkMap::set_block(world, pos, BlockId::AIR));
    }

    /// Click with a stack in the main hand, and tell what is left of it.
    pub fn click_with(&mut self, pos: BlockPos, code: &str, count: u16) -> u16 {
        self.in_hand(0, code, count);
        self.interact(0, pos, Self::MAIN);
        self.pump(2);
        let left = self.player(0).inventory.hotbar[0].take();
        left.map_or(0, |stack| stack.count)
    }

    /// Click with an empty main hand and return what it holds then.
    pub fn grab(&mut self, pos: BlockPos) -> Option<ItemStack> {
        self.player(0).inventory.hotbar[0] = None;
        self.interact(0, pos, Self::MAIN);
        self.pump(2);
        self.player(0).inventory.hotbar[0].take()
    }

    /// Bury some full piles in earth, light them through a hole, and close that at once.
    fn bury(&mut self, piles: &[BlockPos]) {
        for &pile in piles {
            for x in -1..=1 {
                for y in -1..=1 {
                    for z in -1..=1 {
                        let at = BlockPos(pile.0 + IVec3::new(x, y, z));
                        if self.block(at) == BlockId::AIR {
                            self.erect(at, "base:rammed-earth");
                        }
                    }
                }
            }
        }
        for &pile in piles {
            self.erect(pile, "base:firewood-pile-4");
        }
        let first = *piles.first().expect("a pile");
        let eye = self.pose(0).eye();
        let way = first.0.as_dvec3() + DVec3::new(0.5, 0.25, 0.5) - eye;
        let earth = self.id("base:rammed-earth");
        let sight = (0..200)
            .map(|step| BlockPos::from(eye + way * f64::from(step) / 200.));
        let hole: HashSet<_> =
            sight.filter(|&at| self.block(at) == earth).collect();
        for &at in &hole {
            self.clear(at);
        }
        assert_eq!(self.click_with(first, "base:torch", 1), 1);
        for at in hole {
            self.erect(at, "base:rammed-earth");
        }
        let lit = self.id("base:firewood-pile-lit");
        assert!(piles.iter().all(|&at| self.block(at) == lit));
        // Their clocks start with the first look.
        self.pump(2);
    }

    /// Keep the rain off the roofs of some piles.
    fn shelter(&mut self, piles: &[BlockPos]) {
        for pile in piles {
            self.erect(BlockPos(pile.0 + 3 * IVec3::Y), "base:cobblestone");
        }
    }

    /// Look at the state of a burning pile.
    fn smoulder(&self, pos: BlockPos) -> Smoulder {
        match self.layer(pos).fires.get(&pos.local()) {
            Some(FireState::Pile(pile)) => *pile,
            other => unreachable!("{other:?} at {pos:?}"),
        }
    }

    /// Look at a forge.
    fn coals(&self, pos: BlockPos) -> Forge {
        match self.layer(pos).fires.get(&pos.local()) {
            Some(FireState::Forge(forge)) => *forge,
            other => unreachable!("{other:?} at {pos:?}"),
        }
    }

    /// Look at the metal in a mould.
    pub fn poured(&self, pos: BlockPos) -> Option<Cast> {
        self.layer(pos).casts.get(&pos.local()).copied()
    }

    /// Count the metal in a mould.
    pub fn units(&self, pos: BlockPos) -> u16 {
        let melt = self.poured(pos).and_then(|cast| cast.melt);
        melt.map_or(0, |melt| melt.units)
    }

    /// Make a crucible with so much liquid copper.
    fn ladle(&mut self, player: usize, units: u16) -> ItemStack {
        let metal = self.item("base:copper-ingot");
        let stack = ItemStack {
            hot: Some(Hot::new(1290, self.hours())),
            load: Some(Load::Melt(Melt { metal, units }.into())),
            ..self.stack("base:crucible", 1)
        };
        let tongs = self.stack("base:wooden-tongs", 1);
        let mut player = self.player(player);
        player.inventory.hotbar[0] = Some(stack);
        player.inventory.offhand = Some(tongs);
        stack
    }

    /// Count the metal in the crucible of a player.
    fn carried(&mut self, player: usize) -> u16 {
        let held = self.player(player).inventory.hotbar[0];
        held.and_then(|it| it.blend()).map_or(0, |it| it.units())
    }

    /// Hold the crucible over a mould.
    pub fn tilt(&mut self, player: usize, pos: BlockPos) {
        let hold = Hold {
            slot: Self::MAIN,
            target: Some(pos),
        };
        self.send(player, HoldUse::Start(hold));
    }
}

/// A bundle at a time makes a pile, which gives back exactly what went in.
#[test]
fn firewood_piles_up_and_comes_back() {
    let mut h = Harness::yard(1);
    let pos = h.near(1, 0, -1);
    let place = |h: &mut Harness, count| {
        h.in_hand(0, "base:firewood", count);
        h.place(0, pos, Harness::MAIN);
        h.pump(2);
        let left = h.player(0).inventory.hotbar[0].take();
        left.map_or(0, |stack| stack.count)
    };
    // Less than a bundle stays in the hand, whatever a client asks for.
    assert_eq!(place(&mut h, 7), 7);
    assert_eq!(h.block(pos), BlockId::AIR);
    assert_eq!(place(&mut h, 11), 3);
    assert_eq!(h.code(pos), "firewood-pile-1");
    assert_eq!(h.click_with(pos, "base:firewood", 7), 7);
    for level in 2..=4 {
        assert_eq!(h.click_with(pos, "base:firewood", 9), 1);
        assert_eq!(h.code(pos), format!("firewood-pile-{level}"));
    }
    assert_eq!(h.click_with(pos, "base:firewood", 9), 9);
    h.break_down(pos);
    assert_eq!(h.spilled(), [("base:firewood", 32)]);
    // Nobody can be locked up in a pile that grows.
    let below = h.near(0, 0, 0);
    h.put_up(below, "base:firewood-pile-1");
    let on_top = h.spawn + 0.25 * DVec3::Y;
    h.move_player(on_top);
    assert_eq!(h.click_with(below, "base:firewood", 8), 8);
    assert_eq!(h.click_with(below, "base:torch", 1), 1);
    assert_eq!(h.code(below), "firewood-pile-1");
}

/// The whole way of the handbook, with the charcoal of a single small kiln.
#[test]
fn the_first_copper_heads() {
    let mut h = Harness::yard(1);
    let kiln = [h.near(2, 1, 1), h.near(3, 1, 1)];
    h.shelter(&kiln);
    h.bury(&kiln);
    h.pump(2);
    assert_eq!(
        kiln.map(|at| h.code(at).to_owned()),
        [
            "firewood-pile-lit".to_owned(),
            "firewood-pile-lit".to_owned()
        ]
    );
    // It is closed at once, and the client can tell how far it is.
    let new = h.smoulder(kiln[0]);
    assert!(!new.open, "{new:?}");
    h.pass(18.);
    let charred = h.smoulder(kiln[1]);
    assert!((charred.hours() - 18.).abs() < 0.1, "{charred:?}");
    h.clear(BlockPos(kiln[0].0 + IVec3::Y));
    for pile in kiln {
        h.break_down(pile);
    }
    assert_eq!(h.spilled(), [("base:charcoal", 6), ("base:charcoal", 6)]);
    assert!(h.deeds().feats.contains(&Feat::Char));

    let forge = h.near(-2, 0, 0);
    h.shelter(&[forge]);
    h.erect(forge, "base:forge");
    let moulds = [(2, "pickaxe"), (1, "hammer"), (0, "prospecting-pick")].map(
        |(x, shape)| {
            let at = h.near(x, 0, -2);
            h.erect(at, &format!("base:mould-{shape}"));
            at
        },
    );
    let tongs = h.stack("base:wooden-tongs", 1);
    h.player(0).inventory.offhand = Some(tongs);
    let mut coal = 0;
    let mut stoke = |h: &mut Harness, count| {
        for _ in 0..count {
            assert_eq!(h.click_with(forge, "base:charcoal", 1), 0);
        }
        coal += count;
    };
    assert_eq!(h.click_with(forge, "base:crucible", 1), 0);
    // Sixty nuggets make three heads, of which the crucible takes forty at once.
    assert_eq!(h.click_with(forge, "base:copper-nugget", 60), 20);
    stoke(&mut h, 5);
    assert_eq!(h.click_with(forge, "base:torch", 1), 1);
    assert_eq!(h.code(forge), "forge-lit");
    h.pass(2.4);
    let full = h.grab(forge).expect("a full crucible");
    assert!(full.degrees(h.hours()) > 1084., "{full:?}");
    h.player(0).inventory.hotbar[0] = Some(full);
    for mould in [moulds[0], moulds[1]] {
        h.tilt(0, mould);
        h.pump(25);
        assert_eq!(h.units(mould), 100);
    }
    assert_eq!(h.carried(0), 0);
    let empty = h.player(0).inventory.hotbar[0].take().unwrap();
    assert!(empty.degrees(h.hours()) > 1000.);
    h.player(0).inventory.hotbar[0] = Some(empty);
    h.interact(0, forge, Harness::MAIN);
    h.pump(2);
    assert_eq!(h.click_with(forge, "base:copper-nugget", 20), 0);
    stoke(&mut h, 2);
    h.pass(1.);
    let last = h.grab(forge).expect("the crucible again");
    h.player(0).inventory.hotbar[0] = Some(last);
    h.tilt(0, moulds[2]);
    h.pump(25);
    assert_eq!(h.units(moulds[2]), 100);
    // Nothing comes out before it is hard, and then it is cold in the hand.
    assert_eq!(h.grab(moulds[2]), None);
    h.pass(1.25);
    for (mould, head) in moulds.into_iter().zip([
        "copper-pickaxe-head",
        "copper-hammer-head",
        "copper-prospecting-pick-head",
    ]) {
        let head = h.stack(&format!("base:{head}"), 1);
        assert_eq!(h.grab(mould), Some(head));
        assert_eq!(h.poured(mould).unwrap().uses, 4);
    }
    assert!(h.deeds().feats.contains(&Feat::Cast));
    assert!((6..=9).contains(&coal), "{coal} pieces of charcoal");
}

/// Hours in the open cost charcoal, and rain slows down whatever has no second roof.
#[test]
fn an_open_kiln_loses_charcoal() {
    let mut h = Harness::yard(1);
    let kiln = [h.near(2, 1, 1), h.near(3, 1, 1)];
    let lid = BlockPos(kiln[0].0 + IVec3::Y);
    h.shelter(&kiln);
    h.bury(&kiln);
    h.pass(6.);
    h.clear(lid);
    // The next look notices, and nothing counts any more but the loss.
    h.pump(45);
    let before = h.smoulder(kiln[1]);
    assert!(before.open);
    h.pass(3.);
    let after = h.smoulder(kiln[1]);
    assert_eq!(after.charred, before.charred);
    assert!((after.aired - before.aired).abs_diff(3 * 3600) < 120);
    h.erect(lid, "base:planks");
    h.pump(45);
    assert!(h.smoulder(kiln[0]).open, "wood is no lid");
    h.erect(lid, "base:cobblestone");
    h.pass(0.1);
    h.pass(12.5);
    let [pieces, wood] = h.smoulder(kiln[0]).yields();
    assert_eq!((pieces, wood), (4, 0));
    // One pile leaves the other one as it was, but open.
    h.clear(lid);
    h.break_down(kiln[0]);
    h.pump(45);
    let left = h.smoulder(kiln[1]);
    assert!(left.open && left.piles == 2, "{left:?}");
}

/// Nobody has to stay beside a kiln, whatever the weather is like meanwhile.
#[test]
fn a_kiln_smoulders_out_of_sight() {
    let watch = |away: bool| {
        let mut h = Harness::yard(1);
        // Joining takes more or less time, so both begin at the same second.
        h.jump_to(Harness::START + 2.);
        let kiln = [h.near(2, 1, 1), h.near(3, 1, 1)];
        h.bury(&kiln);
        h.pump(45);
        let start = h.hours().floor();
        let spawn = h.spawn;
        if away {
            h.move_player(spawn + 200. * DVec3::Z);
            h.pump(3);
            assert!(!h.is_loaded(kiln[0]));
            h.jump_to(start + 30.);
            h.move_player(spawn);
            h.pump_until(|h| h.is_loaded(kiln[0]), 300);
        } else {
            for hour in 1..=30 {
                h.jump_to(start + f64::from(hour));
                h.pump(3);
            }
        }
        // Both look at the same second in the end.
        h.jump_to(start + 32.);
        let states = kiln.map(|at| h.smoulder(at));
        assert!(states[0].wet, "the test needs some rain on the roof");
        assert_eq!(states[0], states[1]);
        states[0]
    };
    let [there, away] = [watch(false), watch(true)];
    // The clock can differ by the rounding of its last second, and nothing else.
    assert!(
        there.charred.abs_diff(away.charred) <= 10,
        "{there:?} {away:?}"
    );
    let state = |it| Smoulder {
        at: 0,
        charred: 0,
        ..it
    };
    assert_eq!(state(there), state(away));
    // It must have rained, or the comparison means little.
    assert!(there.hours() < 31., "{there:?}");
}

/// Half a kiln in memory waits for the other half instead of blaming it, and both agree once
/// they are together again.
#[test]
fn half_a_kiln_waits() {
    let mut h = Harness::yard(1);
    // Spawns lie on a grid of 16, so the border is a few steps away.
    let mut seam = h.near(0, 1, 1);
    while seam.0.x.rem_euclid(32) != 31 && seam.0.x < h.near(6, 0, 0).0.x {
        seam.0.x += 1;
    }
    if seam.0.x.rem_euclid(32) != 31 {
        while seam.0.x.rem_euclid(32) != 31 {
            seam.0.x -= 1;
        }
    }
    let kiln = [seam, BlockPos(seam.0 + IVec3::X)];
    assert_ne!(kiln[0].chunk(), kiln[1].chunk());
    for &pile in &kiln {
        let floor = h.id("base:granite");
        h.stamp(BlockPos(pile.0 - 2 * IVec3::Y), floor);
    }
    let feet = h.spawn;
    h.move_player(kiln[0].0.as_dvec3().with_y(feet.y) - DVec3::X);
    h.shelter(&kiln);
    h.bury(&kiln);
    h.pump(45);
    h.pass(2.);
    h.pump(45);
    let hide = |h: &mut Harness, x: i32| {
        let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
        let gone: Vec<_> =
            chunks.0.keys().copied().filter(|it| it.0.x == x).collect();
        gone.into_iter()
            .map(|at| (at, chunks.0.remove(&at).unwrap()))
            .collect::<Vec<(ChunkPos, _)>>()
    };
    let before = h.smoulder(kiln[0]);
    let hidden = hide(&mut h, kiln[1].chunk().0.x);
    // Whoever cannot see the other half lets the clock stand still.
    h.pass(2.);
    h.pump(45);
    assert_eq!(h.smoulder(kiln[0]), before);
    let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
    chunks.0.extend(hidden);
    h.pass(2.);
    let [here, there] = kiln.map(|at| h.smoulder(at));
    assert_eq!((here.charred, here.aired), (there.charred, there.aired));
    assert!(here.charred > before.charred + 3 * 36_000);
    assert_eq!((here.piles, here.open), (2, false));
}

/// Whoever changes the cover of a kiln and leaves at once finds what that has done, and not
/// what was true before.
#[test]
fn the_last_change_counts_for_an_absence() {
    for opens in [false, true] {
        let mut h = Harness::yard(1);
        let kiln = [h.near(2, 1, 1), h.near(3, 1, 1)];
        h.shelter(&kiln);
        h.bury(&kiln);
        let lid = BlockPos(kiln[0].0 + IVec3::Y);
        if !opens {
            h.clear(lid);
        }
        h.pump(45);
        let before = h.smoulder(kiln[1]);
        assert_eq!(before.open, !opens);
        // Both happen well within one minute of the game.
        if opens {
            h.clear(lid);
        } else {
            h.erect(lid, "base:cobblestone");
        }
        let (hours, spawn) = (h.hours(), h.spawn);
        h.move_player(spawn + 200. * DVec3::Z);
        h.pump(3);
        assert!(!h.is_loaded(kiln[0]));
        h.jump_to(hours + 4.);
        h.move_player(spawn);
        h.pump_until(|h| h.is_loaded(kiln[0]), 300);
        h.pump(45);
        let gone = h.hours() - hours;
        let after = h.smoulder(kiln[1]);
        let aired = f64::from(after.aired - before.aired) / 3600.;
        let charred = after.hours() - before.hours();
        let expected = if opens { [gone, 0.] } else { [0., gone] };
        for (was, right) in [aired, charred].into_iter().zip(expected) {
            assert!((was - right).abs() < 0.1, "{opens}: {after:?}");
        }
        assert_eq!(after.open, opens);
    }
}

/// Nothing more happens to a kiln that has smouldered for days, so nobody hears of it.
#[test]
fn a_spent_kiln_is_quiet() {
    let mut h = Harness::yard(1);
    let kiln = [h.near(2, 1, 1)];
    h.shelter(&kiln);
    h.bury(&kiln);
    h.pass(49.);
    h.pump(10);
    let shown = |h: &mut Harness| {
        let world = h.clients[0].world_mut();
        *world.query::<&FirePit>().single(world).unwrap()
    };
    let (before, clock) = (shown(&mut h), h.smoulder(kiln[0]).at);
    h.pump(120);
    assert!(h.smoulder(kiln[0]).at > clock + 60);
    assert_eq!(shown(&mut h), before);
}

/// A wall keeps everybody away from the coals, the piles and the moulds.
#[test]
fn nobody_works_through_a_wall() {
    let mut h = Harness::yard(1);
    let place = h.near(2, 0, 0);
    let wall = [h.near(1, 0, 0), h.near(1, 1, 0), h.near(1, 2, 0)];
    let build = |h: &mut Harness, code: Option<&str>| {
        for at in wall {
            match code {
                Some(code) => h.erect(at, code),
                None => h.clear(at),
            }
        }
    };
    build(&mut h, Some("base:cobblestone"));
    for forge in [false, true] {
        let [cold, lit] = if forge {
            ["base:forge", "base:forge-lit"]
        } else {
            ["base:firewood-pile-4", "base:firewood-pile-lit"]
        };
        h.erect(place, cold);
        if forge {
            assert_eq!(h.click_with(place, "base:charcoal", 1), 1);
            build(&mut h, None);
            assert_eq!(h.click_with(place, "base:charcoal", 1), 0);
            build(&mut h, Some("base:cobblestone"));
        }
        h.click_with(place, "base:torch", 1);
        h.in_hand(0, "base:bow-drill", 1);
        h.drill(place);
        h.pump(70);
        assert_eq!(h.block(place), h.id(cold), "{cold}");
        build(&mut h, None);
        h.click_with(place, "base:torch", 1);
        assert_eq!(h.block(place), h.id(lit), "{lit}");
        h.clear(place);
        build(&mut h, Some("base:cobblestone"));
    }
    h.erect(place, "base:mould-hammer");
    h.ladle(0, 100);
    h.tilt(0, place);
    h.pump(30);
    assert_eq!(h.units(place), 0);
    // A wall that somebody builds meanwhile counts as well.
    build(&mut h, None);
    h.tilt(0, place);
    h.pump(12);
    build(&mut h, Some("base:cobblestone"));
    h.pump(30);
    assert_eq!((h.units(place), h.carried(0)), (0, 100));
    build(&mut h, None);
    h.tilt(0, place);
    h.pump(30);
    assert_eq!(h.units(place), 100);
    h.pass(2.);
    build(&mut h, Some("base:cobblestone"));
    assert_eq!(h.grab(place), None);
    build(&mut h, None);
    assert!(h.grab(place).is_some());
}

/// A flame reaches everything that touches, but no more than its share.
#[test]
fn a_flame_runs_through_the_piles() {
    let mut h = Harness::yard(1);
    let row: Vec<_> = (-5..=5)
        .flat_map(|x| (0..4).map(move |z| (x, z)))
        .map(|(x, z)| h.near(x, 0, -3 - z))
        .collect();
    let floor = h.id("base:granite");
    for &at in &row {
        h.stamp(BlockPos(at.0 - IVec3::Y), floor);
        h.erect(at, "base:firewood-pile-2");
    }
    let start = h.near(0, 0, -3);
    h.in_hand(0, "base:bow-drill", 1);
    h.drill(start);
    h.pump(62);
    let lit = |h: &Harness| {
        let lit = h.id("base:firewood-pile-lit");
        row.iter().filter(|&&at| h.block(at) == lit).count()
    };
    assert_eq!(lit(&h), Charring::MOST);
    let drill = h.player(0).inventory.hotbar[0].unwrap();
    assert!(drill.durability < h.stack("base:bow-drill", 1).durability);
    h.pump(45);
    let pile = h.smoulder(start);
    assert_eq!((pile.logs, pile.open, pile.piles), (16, true, 32));
    // The replica carries the same state, by which the clients draw it.
    let world = h.clients[0].world_mut();
    let mut pits = world.query::<&FirePit>();
    let shown = pits.iter(world).find(|pit| pit.pos == start).unwrap();
    assert_eq!(shown.pile, Some(Smoulder { at: 0, ..pile }));
    // Right after the fire has begun all of the wood is still there.
    h.break_down(start);
    assert_eq!(h.spilled(), [("base:firewood", 16)]);
    assert!(!h.deeds().feats.contains(&Feat::Char));
}

/// Nobody touches hot metal without tongs, and a cold fire lets it cool.
#[test]
fn a_forge_keeps_its_heat_to_itself() {
    let mut h = Harness::yard(1);
    let forge = Harness::target(h.spawn);
    h.shelter(&[forge]);
    h.erect(forge, "base:forge");
    assert_eq!(h.click_with(forge, "base:firewood", 5), 5);
    assert_eq!(h.click_with(forge, "base:coal", 9), 8);
    assert_eq!(h.click_with(forge, "base:copper-ingot", 6), 2);
    assert_eq!(h.click_with(forge, "base:crucible", 1), 1);
    // Nothing is hot yet, so bare hands will do.
    let four = h.stack("base:copper-ingot", 4);
    assert_eq!(h.grab(forge), Some(four));
    assert_eq!(h.click_with(forge, "base:copper-ingot", 4), 0);
    h.click_with(forge, "base:torch", 1);
    h.pass(0.5);
    assert_eq!(h.coals(forge).heat, 1034.);
    assert_eq!(h.grab(forge), None);
    assert!(h.coals(forge).work.is_some());
    // The coal runs out after an hour, and from there on everything cools.
    h.pass(0.75);
    assert_eq!(h.code(forge), "forge");
    let warm = h.coals(forge).degrees(false, h.hours());
    assert!((830. ..1034.).contains(&warm), "{warm}");
    // A break and a pause change nothing about that.
    let left = h.coals(forge);
    let mut h = h.restart();
    assert_eq!(h.coals(forge).at.to_bits(), left.at.to_bits());
    h.server.world_mut().resource_mut::<ServerConfig>().pausable = true;
    h.send(0, Pause(true));
    h.pump(3);
    let degrees = h.coals(forge).degrees(false, h.hours());
    h.pump(200);
    assert_eq!(h.coals(forge).degrees(false, h.hours()), degrees);
    h.send(0, Pause(false));
    h.pump(2);
    let tongs = h.stack("base:wooden-tongs", 1);
    h.player(0).inventory.offhand = Some(tongs);
    let hot = h.grab(forge).expect("some hot ingots");
    assert!(hot.degrees(h.hours()) > 500. && hot.count == 4);
    // In a bag the heat is gone after a while, and then it stacks with any other ingot.
    h.player(0).inventory.backpack[3] = Some(hot);
    h.pass(2.);
    h.pump(45);
    assert_eq!(h.player(0).inventory.backpack[3], Some(four));
}

/// A torch works at once, and a burning forge in the rain needs a roof like any fire.
#[test]
fn a_broken_forge_returns_its_metal() {
    let mut h = Harness::yard(1);
    let forge = h.near(1, 0, -1);
    h.erect(forge, "base:forge");
    h.click_with(forge, "base:crucible", 1);
    assert_eq!(h.click_with(forge, "base:copper-bits", 64), 24);
    h.click_with(forge, "base:charcoal", 1);
    h.click_with(forge, "base:torch", 1);
    h.pass(0.25);
    h.in_hand(0, "base:stone-pickaxe", 1);
    h.break_down(forge);
    let spilled = h.spilled();
    assert!(spilled.contains(&("base:forge", 1)), "{spilled:?}");
    let crucible = h.drops().iter().find(|it| it.stack.load.is_some());
    let crucible = crucible.expect("the crucible").stack;
    assert_eq!(crucible.blend().unwrap().units(), 200);
    let heat = crucible.degrees(h.hours());
    assert!((100. ..160.).contains(&heat), "{heat}");
}

/// Two players can never pour more than there is room for, nor get less back.
#[test]
fn two_crucibles_share_a_mould() {
    let mut h = Harness::yard(2);
    let mould = h.near(1, 0, -1);
    h.erect(mould, "base:mould-axe");
    for player in 0..2 {
        h.ladle(player, 70);
        h.tilt(player, mould);
    }
    h.pump(30);
    let left = [h.carried(0), h.carried(1)];
    assert_eq!(h.units(mould), 100);
    assert_eq!(left.iter().sum::<u16>(), 40);
    assert!(left.contains(&0) && left.contains(&40), "{left:?}");
    // Both clients know that it is over and what is in there now.
    for client in 0..2 {
        assert_eq!(h.received::<WorkStopped>(client).len(), 1);
        let shown = h.received::<CastChanged>(client).last().unwrap();
        assert_eq!((shown.pos, Some(shown.cast)), (mould, h.poured(mould)));
    }
}

/// Whatever interrupts a pour leaves the metal in the crucible.
#[test]
fn no_metal_gets_lost_on_the_way() {
    let mut h = Harness::yard(1);
    let mould = h.near(1, 0, -1);
    type Trouble = fn(&mut Harness, BlockPos);
    let troubles: [(&str, Trouble); 8] = [
        ("a blow", |h, _| {
            let feet = h.near(0, 0, 0);
            h.erect(feet, "base:fire-pit-lit");
            let fire = h.raw_pit(3.);
            h.set_pit(feet, fire);
        }),
        ("the button goes up", |h, _| h.send(0, HoldUse::Release)),
        ("the mould is gone", |h, pos| h.clear(pos)),
        ("another mould", |h, pos| h.erect(pos, "base:granite")),
        ("no tongs", |h, _| h.player(0).inventory.offhand = None),
        ("another slot", |h, _| h.player(0).inventory.selected = 1),
        ("too far away", |h, _| {
            let far = h.spawn - 12. * DVec3::X;
            h.move_player(far);
        }),
        ("the metal goes hard", |h, _| h.pass(0.5)),
    ];
    for (case, trouble) in troubles {
        h.erect(mould, "base:mould-knife");
        h.ladle(0, 100);
        h.tilt(0, mould);
        h.pump(12);
        assert_eq!((h.units(mould), h.carried(0)), (0, 100), "{case}");
        trouble(&mut h, mould);
        h.pump(5);
        let feet = h.near(0, 0, 0);
        h.clear(feet);
        h.pump(25);
        h.survival().vitals.health = 20.;
        assert_eq!((h.units(mould), h.carried(0)), (0, 100), "{case}");
        h.player(0).inventory.selected = 0;
        let home = h.spawn;
        h.move_player(home);
        h.clear(mould);
    }
    // Death on the last stretch, with the crucible among the drops.
    h.erect(mould, "base:mould-knife");
    h.ladle(0, 100);
    h.tilt(0, mould);
    h.pump(12);
    h.die();
    h.pump(30);
    assert_eq!(h.units(mould), 0);
    // The new body can stand right on top of them.
    let lying: Vec<_> = h.ground_items().into_iter().map(|it| it.1).collect();
    let picked = h.player(0).inventory.stacks().copied().collect::<Vec<_>>();
    let melts = lying.iter().chain(&picked).filter_map(ItemStack::blend);
    assert_eq!(melts.map(|it| it.units()).collect::<Vec<_>>(), [100]);
}

/// The rules hold against a client that asks for more than it can see.
#[test]
fn moulds_refuse_what_the_rules_forbid() {
    let mut h = Harness::yard(1);
    let mould = h.near(1, 0, -1);
    h.erect(mould, "base:mould-bell");
    h.ladle(0, 100);
    // The other hand pours nothing, and neither does anybody through a wall of numbers.
    let crucible = h.player(0).inventory.hotbar[0].take();
    h.player(0).inventory.offhand = crucible;
    for target in [mould, BlockPos(IVec3::MAX), BlockPos(IVec3::MIN)] {
        let hold = Hold {
            slot: Offhand,
            target: Some(target),
        };
        h.send(0, HoldUse::Start(hold));
        h.pump(25);
    }
    assert_eq!(h.units(mould), 0);
    // A crucible with metal never stands on the ground, an empty one does.
    h.ladle(0, 5);
    let ground = h.near(0, 0, -2);
    h.place(0, ground, Harness::MAIN);
    h.pump(2);
    assert_eq!((h.block(ground), h.carried(0)), (BlockId::AIR, 5));
    h.in_hand(0, "base:crucible", 1);
    h.place(0, ground, Harness::MAIN);
    h.pump(2);
    assert_eq!(h.code(ground), "crucible-fired");
    // A bell is small, so the rest stays where it is.
    h.ladle(0, 65);
    h.tilt(0, mould);
    h.pump(25);
    assert_eq!((h.units(mould), h.carried(0)), (50, 15));
    // One that does not fit any more wears nobody out.
    h.tilt(0, mould);
    h.pump(25);
    assert_eq!((h.units(mould), h.carried(0)), (50, 15));
}

/// A mould takes its marks along through the hands, a restart and a day out of sight, and the
/// metal in it is never worth more or less.
#[test]
fn moulds_wear_and_travel() {
    let mut h = Harness::yard(1);
    let mould = h.near(2, 0, 1);
    // A restart waits for the file of the layer around the spawn.
    h.erect(Harness::target(h.spawn), "base:cobblestone");
    let worn = ItemStack {
        durability: Some(2),
        ..h.stack("base:mould-sword", 1)
    };
    h.player(0).inventory.hotbar[0] = Some(worn);
    h.place(0, mould, Harness::MAIN);
    h.pump(2);
    assert_eq!(h.poured(mould).map(|cast| cast.uses), Some(2));
    h.ladle(0, 35);
    h.tilt(0, mould);
    h.pump(25);
    let half = h.poured(mould).unwrap();
    let mut h = h.restart();
    assert_eq!(h.poured(mould), Some(half));
    h.pass(24.);
    // An unfinished blade never comes out, cold or not.
    h.player(0).inventory.offhand = None;
    assert_eq!(h.grab(mould), None);
    h.break_down(mould);
    let spilled = h.drops();
    assert_eq!(spilled.len(), 2);
    let bits = h.stack("base:copper-bits", 7);
    assert_eq!(spilled[0].stack, bits);
    let once = ItemStack {
        durability: Some(1),
        ..worn
    };
    assert_eq!(spilled[1].stack, once);
    // The last use takes the mould with it.
    h.player(0).inventory.hotbar[0] = Some(once);
    h.place(0, mould, Harness::MAIN);
    h.pump(2);
    h.ladle(0, 100);
    h.tilt(0, mould);
    h.pump(25);
    assert_eq!(h.units(mould), 100);
    h.pass(2.);
    let blade = h.stack("base:copper-sword-blade", 1);
    assert_eq!(h.grab(mould), Some(blade));
    assert_eq!(h.block(mould), BlockId::AIR);
}

/// The bits of a large mould fall down in stacks that a slot can hold.
#[test]
fn a_large_mould_leaves_whole_stacks() {
    let mut h = Harness::yard(1);
    let mould = h.near(1, 0, -1);
    h.erect(mould, "base:mould-anvil");
    let metal = h.item("base:copper-ingot");
    let cast = Cast {
        uses: 1,
        melt: Some(Melt { metal, units: 995 }),
        hot: Some(Hot::new(1000, h.hours())),
    };
    h.layer_mut(mould).casts.insert(mould.local(), cast);
    h.break_down(mould);
    let spilled = h.spilled();
    assert!(
        spilled.iter().all(|&(code, count)| {
            code == "base:copper-bits" && count <= 64
        })
    );
    assert_eq!(spilled.iter().map(|it| it.1).sum::<u16>(), 199);
}
