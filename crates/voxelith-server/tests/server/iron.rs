//! Smelt iron, heat it with bellows, and beat the slag out by hand and with the wind.
use std::time::Duration;

use bevy::prelude::*;
use voxelith_core::{
    AnvilAction, Bar, Billet, BlockId, BlockPos, Bloomery, Facing, Feat,
    FireState, GameMode, HammerBlow, HammerMode, HeldSlot, Hot, ItemStack,
    Load,
};
use voxelith_protocol::{
    CraftAction::{Choose, Strike},
    EngineState, FirePit, Noise, ShaftPace,
};

use super::harness::{Harness, NOON};

impl Harness {
    /// Stand beside a furnace with its chimney, with tongs in the off-hand.
    fn ironworks() -> (Self, BlockPos) {
        let mut h = Self::yard(1);
        let furnace = h.near(-2, 0, 0);
        // Real edits, because only these reach the save.
        h.set(furnace, h.id("base:bloomery").into());
        let chimney = BlockPos(furnace.0 + IVec3::Y);
        h.set(chimney, h.id("base:bloomery-chimney").into());
        let tongs = h.stack("base:wooden-tongs", 1);
        h.player(0).inventory.offhand = Some(tongs);
        (h, furnace)
    }

    /// Look into a furnace.
    fn furnace(&self, pos: BlockPos) -> Bloomery {
        match self.layer(pos).fires.get(&pos.local()) {
            Some(FireState::Bloomery(inside)) => Some(*inside),
            _ => None,
        }
        .expect("a furnace")
    }

    /// See the same furnace as a client.
    fn fire_seen(&mut self, pos: BlockPos) -> Option<FirePit> {
        let world = self.clients.first_mut().expect("a client").world_mut();
        let mut pits = world.query::<&FirePit>();
        pits.iter(world).find(|pit| pit.pos == pos).copied()
    }

    /// Make some iron as hot as it should be right now.
    pub(crate) fn glowing(
        &self,
        code: &str,
        count: u16,
        degrees: u16,
    ) -> ItemStack {
        ItemStack {
            hot: Some(Hot::new(degrees, self.hours())),
            ..self.stack(code, count)
        }
    }

    /// Look at the metal on an anvil.
    pub(crate) fn on_anvil(&self, pos: BlockPos) -> Option<ItemStack> {
        self.layer(pos).anvil(pos.local()).copied()
    }

    /// Wait for some real seconds.
    fn linger(&mut self, seconds: f32) {
        self.pump(Self::ticks(Duration::from_secs_f32(seconds)));
    }
}

/// Ore and charcoal go in by hand, a torch lights them, and ten hours later there are blooms.
/// Without its chimney the furnace waits, and nothing gets lost.
#[test]
fn a_furnace_makes_blooms() {
    let (mut h, furnace) = Harness::ironworks();
    assert_eq!(h.click_with(furnace, "base:firewood", 5), 5);
    assert_eq!(h.click_with(furnace, "base:lignite", 5), 5);
    assert_eq!(h.click_with(furnace, "base:iron-nugget", 64), 0);
    assert_eq!(h.click_with(furnace, "base:iron-bits", 20), 20);
    // An empty hand gets everything back before the fire burns.
    assert_eq!(h.grab(furnace), Some(h.stack("base:iron-nugget", 64)));
    assert_eq!(h.click_with(furnace, "base:iron-nugget", 64), 0);
    assert_eq!(h.click_with(furnace, "base:iron-nugget", 64), 8);
    assert_eq!(h.click_with(furnace, "base:torch", 1), 1);
    assert_eq!(h.code(furnace), "bloomery");
    assert_eq!(h.click_with(furnace, "base:charcoal", 9), 3);
    let chimney = BlockPos(furnace.0 + IVec3::Y);
    h.erect(chimney, "core:air");
    h.click_with(furnace, "base:torch", 1);
    assert_eq!(h.code(furnace), "bloomery");
    h.erect(chimney, "base:bloomery-chimney");
    h.click_with(furnace, "base:torch", 1);
    assert_eq!(h.code(furnace), "bloomery-lit");
    assert!(h.deeds().feats.contains(&Feat::Smelt));
    h.pass(6.);
    let left = h.furnace(furnace).hours_left;
    assert!((3.5..=4.).contains(&left), "{left}");
    let shown = h.fire_seen(furnace).unwrap().bloomery.unwrap();
    assert!((shown.hours_left - left).abs() < 0.05);
    // Somebody takes the chimney away, and the fire goes out with it.
    h.set(chimney, BlockId::AIR.into());
    assert_eq!(h.code(furnace), "bloomery");
    h.pass(12.);
    let cold = h.furnace(furnace);
    assert_eq!(
        (cold.ore.unwrap().count, cold.coal.unwrap().count),
        (120, 6)
    );
    h.erect(chimney, "base:bloomery-chimney");
    h.click_with(furnace, "base:torch", 1);
    h.pass(4.25);
    assert_eq!(h.code(furnace), "bloomery");
    let blooms = h.furnace(furnace).blooms.unwrap();
    assert_eq!(blooms, h.stack("base:iron-bloom", 6));
    // They glow, so bare hands leave them in there.
    let tongs = h.player(0).inventory.offhand.take();
    assert_eq!(h.grab(furnace), None);
    h.player(0).inventory.offhand = tongs;
    let taken = h.grab(furnace).unwrap();
    assert_eq!((taken.item, taken.count), (blooms.item, 6));
    let degrees = taken.degrees(h.hours());
    assert!((600. ..900.).contains(&degrees), "{degrees}");
    assert!(h.deeds().feats.contains(&Feat::Bloom));
    assert_eq!(h.furnace(furnace).batch(&h.content), 0);
}

/// Not even the last moment of a fire makes any iron without a chimney.
#[test]
fn a_furnace_needs_its_chimney_to_the_end() {
    let (mut h, furnace) = Harness::ironworks();
    h.click_with(furnace, "base:iron-nugget", 20);
    h.click_with(furnace, "base:charcoal", 1);
    assert!(!h.deeds().feats.contains(&Feat::Fire));
    h.click_with(furnace, "base:torch", 1);
    // Only a fire to sit at counts as the first one.
    assert!(!h.deeds().feats.contains(&Feat::Fire));
    h.pass(9.99);
    let left = h.furnace(furnace).hours_left;
    assert!(left > 0. && left < 0.05, "{left}");
    h.set(BlockPos(furnace.0 + IVec3::Y), BlockId::AIR.into());
    h.linger(3.);
    let inside = h.furnace(furnace);
    assert!(inside.blooms.is_none() && inside.hours_left > 0.);
    assert_eq!(h.code(furnace), "bloomery");
}

/// Whoever breaks a burning furnace gets all of the ore back, and a save keeps the fire.
#[test]
fn a_broken_furnace_returns_its_ore() {
    let (mut h, furnace) = Harness::ironworks();
    h.click_with(furnace, "base:iron-nugget", 64);
    h.click_with(furnace, "base:charcoal", 4);
    h.click_with(furnace, "base:torch", 1);
    h.pass(1.);
    let before = h.furnace(furnace);
    let mut h = h.restart();
    let after = h.furnace(furnace);
    assert_eq!((after.ore, after.coal), (before.ore, before.coal));
    assert!((after.hours_left - before.hours_left).abs() < 0.1);
    assert_eq!(h.code(furnace), "bloomery-lit");
    h.in_hand(0, "base:stone-pickaxe", 1);
    h.break_down(furnace);
    let spilled = h.spilled();
    for piece in [
        ("base:iron-nugget", 64),
        ("base:charcoal", 4),
        ("base:bloomery", 1),
    ] {
        assert!(spilled.contains(&piece), "{piece:?} of {spilled:?}");
    }
}

/// Bellows only help a burning forge right in front of them, and then the iron glows.
#[test]
fn bellows_heat_a_forge() {
    let (mut h, forge) = Harness::foundry();
    let bellows = h.near(-1, 0, 1);
    // They look to the north, where there is nothing.
    h.erect(bellows, "base:hide-bellows");
    let west = BlockPos(forge.0 + IVec3::X);
    h.erect(west, "base:hide-bellows-west");
    for _ in 0..6 {
        h.click_with(forge, "base:charcoal", 1);
    }
    assert_eq!(h.click_with(forge, "base:iron-ingot", 1), 0);
    let main = HeldSlot::Hotbar(0);
    h.interact(0, west, main);
    h.pump(2);
    assert_eq!(h.heard(Noise::Bellows), 0, "the forge is cold");
    h.click_with(forge, "base:torch", 1);
    h.pass(0.75);
    assert_eq!(h.coals(forge).heat, 750.);
    h.interact(0, bellows, main);
    h.pump(2);
    assert_eq!(h.heard(Noise::Bellows), 0, "nothing in front of it");
    assert!(!h.deeds().feats.contains(&Feat::Blow));
    for _ in 0..8 {
        h.interact(0, west, main);
        h.pump(2);
    }
    assert_eq!(h.heard(Noise::Bellows), 8);
    assert!(h.deeds().feats.contains(&Feat::Blow));
    let seen = h.fire_seen(forge).unwrap().forge.unwrap();
    assert!(seen.blown && seen.embers.blown == 1232);
    h.linger(20.);
    let heat = h.coals(forge).heat;
    assert!((1150. ..=1232.).contains(&heat), "{heat}");
    let seen = h.fire_seen(forge).unwrap().forge.unwrap();
    assert!(!seen.blown, "nobody has pushed for a while");
}

/// A bloom becomes an ingot blow by blow, without any scrap and without a choice.
#[test]
fn a_bloom_becomes_an_ingot_by_hand() {
    for (bloom, metal, tools, feat) in [
        ("base:iron-bloom", "iron", "tin-bronze", Feat::Refine),
        ("base:blister-steel", "steel", "iron", Feat::Steel),
    ] {
        let feats = Harness::hammer_out(bloom, metal, tools).deeds().feats;
        // Each metal counts only for itself.
        for other in [Feat::Refine, Feat::Steel, Feat::Forge] {
            assert_eq!(feats.contains(&other), other == feat, "{metal}");
        }
    }
}

impl Harness {
    /// Knock the slag out of a hot bloom, and bring all of its metal into the shape of an ingot.
    fn hammer_out(bloom: &str, metal: &str, tools: &str) -> Self {
        let ingot = format!("base:{metal}-ingot");
        let mut h = Self::yard(1);
        let pos = h.near(2, 0, 0);
        h.set(pos, h.id(&format!("base:{tools}-anvil")).into());
        let tongs = h.stack("base:wooden-tongs", 1);
        h.player(0).inventory.offhand = Some(tongs);
        let bloom = h.glowing(bloom, 2, 950);
        h.player(0).inventory.hotbar[0] = Some(bloom);
        h.interact(0, pos, HeldSlot::Hotbar(0));
        h.pump(2);
        assert_eq!(h.on_anvil(pos), Some(ItemStack { count: 1, ..bloom }));
        let iron = h.item(&ingot);
        // There is nothing to choose, whoever asks for it.
        h.craft(0, pos, Choose(iron));
        h.pump(2);
        assert_eq!(h.on_anvil(pos).expect("a bloom at work").load, None);
        h.in_hand(0, &format!("base:{tools}-hammer"), 1);
        let shape = h
            .content
            .smithing
            .refining(iron)
            .expect("a bloom at work")
            .clone();
        let mut bar = Bar::BLOOM;
        let mut blows = 0;
        while bar != shape.goal {
            let all = HammerMode::ALL.into_iter().rev().flat_map(|mode| {
                Facing::ALL.into_iter().flat_map(move |way| {
                    Bar::columns().map(move |at| HammerBlow { at, mode, way })
                })
            });
            // Bring all metal nearer to the gaps, once the slag is gone.
            let away = |bar: &Bar| -> u32 {
                let gap =
                    |at: &(u8, u8)| bar.height(*at) < shape.goal.height(*at);
                let gaps: Vec<_> = Bar::columns().filter(gap).collect();
                let far = |at: (u8, u8)| {
                    let spare =
                        bar.height(at).saturating_sub(shape.goal.height(at));
                    let ways = gaps.iter().map(|it| {
                        u32::from(it.0.abs_diff(at.0) + it.1.abs_diff(at.1))
                    });
                    u32::from(spare) * ways.min().unwrap_or_default()
                };
                Bar::columns().map(far).sum()
            };
            let next =
                all.filter_map(|blow| Some((blow, shape.strike(bar, blow)?)));
            let (blow, next) = next
                .min_by_key(|(_, next)| {
                    let (missing, slag) = shape.left(next);
                    (slag, missing, away(next))
                })
                .expect("a bloom at work");
            h.craft(0, pos, Strike(blow));
            h.pump(6);
            bar = next;
            blows += 1;
            assert!(blows < 60, "no end");
        }
        assert_eq!(h.on_anvil(pos), None);
        let bags = h.player(0).inventory.clone();
        let made: Vec<_> = bags.stacks().filter(|it| it.item == iron).collect();
        // An ingot like any other one, which stacks with them.
        assert_eq!(made, [&h.stack(&ingot, 1)]);
        assert_eq!(h.owned(0, &format!("base:{metal}-bits")), 0);
        h
    }
}

/// Five glowing ingots join on the anvil, one click after the other, and share their heat.
#[test]
fn half_an_anvil_takes_five_ingots() {
    let mut h = Harness::yard(1);
    let pos = h.near(2, 0, 0);
    h.set(pos, h.id("base:tin-bronze-anvil").into());
    let tongs = h.stack("base:wooden-tongs", 1);
    h.player(0).inventory.offhand = Some(tongs);
    let main = HeldSlot::Hotbar(0);
    let first = h.glowing("base:iron-ingot", 1, 1200);
    h.player(0).inventory.hotbar[0] = Some(first);
    h.interact(0, pos, main);
    h.pump(2);
    let base = h.item("base:iron-anvil-base");
    h.craft(0, pos, Choose(base));
    h.pump(2);
    let more = h.glowing("base:iron-ingot", 6, 800);
    h.player(0).inventory.hotbar[0] = Some(more);
    for count in 2..=5 {
        h.interact(0, pos, main);
        h.pump(2);
        let metal = h.on_anvil(pos).unwrap();
        let Some(Load::Billet(billet)) = metal.load else {
            panic!("no work on the anvil");
        };
        assert_eq!(billet.voxels(), count * Bar::INGOT);
    }
    let degrees = h.on_anvil(pos).unwrap().degrees(h.hours());
    assert!((850. ..890.).contains(&degrees), "{degrees}");
    // There is no room for a sixth one.
    h.interact(0, pos, main);
    h.pump(2);
    let left = h.player(0).inventory.hotbar[0];
    assert_eq!(left.map(|it| it.count), Some(2));
    let bags = h.player(0).inventory.clone();
    let view = h.content.anvil(h.block(pos), h.on_anvil(pos)).unwrap();
    let again = view.used_by(&bags, h.hours());
    assert!(!matches!(again, Some(Ok(AnvilAction::Weld(_)))));
}

/// Ingots that have joined for a shape which a pack has changed since all go into the next
/// shape, or come back.
#[test]
fn a_lost_shape_keeps_its_ingots() {
    let mut h = Harness::yard(1);
    let pos = h.near(2, 0, 0);
    h.set(pos, h.id("base:tin-bronze-anvil").into());
    let tongs = h.stack("base:wooden-tongs", 1);
    h.player(0).inventory.offhand = Some(tongs);
    let half = [u16::MAX, u16::MAX, u16::MAX, u16::MAX, 0xff, 0, 0, 0];
    let bar = Bar::stacked([[u16::MAX; 8], half, [0; 8]]).unwrap();
    let iron = h.item("base:iron-ingot");
    let [top, head] =
        ["base:iron-anvil-top", "base:iron-pickaxe-head"].map(|it| h.item(it));
    for (output, joined, back) in [(top, 5, 0), (head, 1, 4)] {
        // It has lost more voxels than the shape can do without.
        let billet = Billet::builder().output(top).bar(bar).split(10);
        let work = ItemStack {
            load: Some(Load::Billet(billet.struck(true).build())),
            ..h.glowing("base:iron-billet", 1, 1200)
        };
        let note = Some(voxelith_core::CellNote::Anvil(work));
        h.layer_mut(pos).set_note(pos.local(), note);
        h.craft(0, pos, Choose(output));
        h.pump(2);
        let Some(Load::Billet(billet)) = h.on_anvil(pos).unwrap().load else {
            panic!("no work on the anvil");
        };
        assert_eq!(billet.voxels(), joined * Bar::INGOT);
        let drops = h.drops().iter().filter(|it| it.stack.item == iron);
        let ingots: u16 = drops.map(|it| it.stack.count).sum();
        assert_eq!(ingots + h.owned(0, "base:iron-ingot"), back);
    }
}

/// Two hammers at one anvil share the work on a bloom, and make one ingot of it.
#[test]
fn hammers_share_an_anvil() {
    let mut h = Harness::meadow(NOON, 1, &[]);
    let base = BlockPos::from(h.spawn).0 + IVec3::Y * 12;
    let at = |x, z| BlockPos(base + IVec3::new(x, 0, z));
    for (pos, code) in [
        (at(0, 1), "windmill-rotor-8"),
        (at(0, 0), "axle"),
        (at(0, -1), "angle-gear"),
        (at(0, -2), "axle"),
        (at(0, -3), "angle-gear"),
        (at(1, -1), "helve-hammer"),
        (at(1, -3), "helve-hammer-south"),
        (at(1, -2), "tin-bronze-anvil"),
    ] {
        h.put_up(pos, &format!("base:{code}"));
    }
    h.linger(8.);
    let anvil = at(1, -2);
    let bloom = h.glowing("base:iron-bloom", 1, 1200);
    let note = Some(voxelith_core::CellNote::Anvil(bloom));
    h.layer_mut(anvil).set_note(anvil.local(), note);
    let mut seconds = 0;
    while h.on_anvil(anvil).is_some() {
        h.linger(1.);
        seconds += 1;
        assert!(seconds < 60, "no end");
    }
    h.linger(1.);
    let iron = h.item("base:iron-ingot");
    let drops = h.drops().iter().filter(|it| it.stack.item == iron);
    let ingots: u16 = drops.map(|it| it.stack.count).sum();
    assert_eq!(ingots + h.owned(0, "base:iron-ingot"), 1);
    // No blow is for nothing.
    let blows = h.heard(Noise::Helve);
    assert!((10..=12).contains(&blows), "{blows} blows for one");
    // Several ingots whose shape is lost do not become a single plate.
    let bar = Bar::stacked([[u16::MAX; 8], [u16::MAX; 8], [0; 8]]).unwrap();
    let top = h.item("base:iron-anvil-top");
    let billet = Billet::builder().output(top).bar(bar).split(10);
    let work = ItemStack {
        load: Some(Load::Billet(billet.struck(true).build())),
        ..h.glowing("base:iron-billet", 1, 1200)
    };
    let note = Some(voxelith_core::CellNote::Anvil(work));
    h.layer_mut(anvil).set_note(anvil.local(), note);
    h.linger(5.);
    assert_eq!(h.on_anvil(anvil).unwrap().load, work.load);
}

/// Behind a gear the hammer is too heavy for the slow shaft. The short rest between two blooms
/// does not save that one, however quickly each of them is done.
#[test]
fn gears_do_not_make_hammers_cheap() {
    let mut h = Harness::meadow(NOON, 1, &[]);
    let base = BlockPos::from(h.spawn).0 + IVec3::Y * 100;
    let at = |x, z| BlockPos(base + IVec3::new(x, 0, z));
    let slow = [at(0, 0), at(0, -1)];
    for (pos, code) in [
        (at(0, 1), "windmill-rotor-8"),
        (slow[0], "axle"),
        (slow[1], "large-gear"),
        (at(2, -1), "pinion"),
        (at(2, -2), "helve-hammer-east"),
        (at(3, -2), "tin-bronze-anvil"),
    ] {
        h.put_up(pos, &format!("base:{code}"));
    }
    h.linger(12.);
    let anvil = at(3, -2);
    let whole = |h: &Harness| slow.iter().all(|&it| h.code(it) != "air");
    let mut made = 0;
    while whole(&h) {
        let bloom = h.glowing("base:iron-bloom", 1, 900);
        let note = Some(voxelith_core::CellNote::Anvil(bloom));
        h.layer_mut(anvil).set_note(anvil.local(), note);
        let mut ticks = 0;
        while h.on_anvil(anvil).is_some() && whole(&h) {
            h.linger(0.1);
            ticks += 1;
            assert!(ticks < 300, "the hammer does nothing");
        }
        made += i32::from(h.on_anvil(anvil).is_none());
        assert!(made < 4, "the shaft holds for good");
        h.linger(0.5);
    }
}

/// A mill lifts the hammer, which makes ingots out of a whole load of blooms while the player
/// only puts them down. Cold blooms and other metal leave it at rest.
#[test]
fn the_wind_beats_the_slag_out() {
    let mut h = Harness::meadow(NOON, 1, &[]);
    let at = |h: &Harness, [x, y, z]: [i32; 3]| {
        BlockPos(BlockPos::from(h.spawn).0 + IVec3::new(x, y, z))
    };
    for (place, code) in [
        ([0, 12, 1], "base:windmill-rotor-8"),
        ([0, 12, 0], "base:axle"),
        ([0, 12, -1], "base:angle-gear"),
        ([1, 12, -1], "base:helve-hammer"),
        ([1, 12, -2], "base:tin-bronze-anvil"),
    ] {
        let pos = at(&h, place);
        h.put_up(pos, code);
    }
    let anvil = at(&h, [1, 12, -2]);
    let state = |h: &mut Harness| {
        let world = h.clients[0].world_mut();
        let mut all = world.query::<&ShaftPace>();
        let pace = all.iter(world).find(|it| !it.engines.is_empty());
        let pace = pace.expect("a hammer");
        (pace.engines[0].state, pace.rpm)
    };
    h.linger(8.);
    assert_eq!(state(&mut h).0, EngineState::Idle);
    let terrain = |h: &mut Harness, stack| {
        let chunk = h.layer_mut(anvil);
        chunk.set_note(
            anvil.local(),
            Some(voxelith_core::CellNote::Anvil(stack)),
        );
    };
    // A tool takes hands, and copper makes no plates.
    let ingot = h.glowing("base:copper-ingot", 1, 700);
    terrain(&mut h, ingot);
    h.linger(3.);
    assert_eq!((state(&mut h).0, h.on_anvil(anvil)), {
        (EngineState::Idle, Some(ingot))
    });
    let cold = h.stack("base:iron-bloom", 1);
    terrain(&mut h, cold);
    h.linger(3.);
    assert_eq!(state(&mut h).0, EngineState::Cold);
    assert_eq!(h.heard(Noise::Helve), 0);
    let mut longest = 0.;
    for made in 1..=6 {
        let bloom = h.glowing("base:iron-bloom", 1, 1200);
        terrain(&mut h, bloom);
        let mut seconds = 0.;
        while h.on_anvil(anvil).is_some() {
            h.linger(0.5);
            seconds += 0.5;
            assert!(seconds < 60., "{:?}", state(&mut h));
        }
        longest = f32::max(longest, seconds);
        let iron = h.item("base:iron-ingot");
        let drops = h.drops().iter().filter(|it| it.stack.item == iron);
        let ingots: u16 = drops.map(|it| it.stack.count).sum();
        let bags = h.owned(0, "base:iron-ingot");
        assert_eq!(ingots + bags, made);
    }
    // They lie beyond the anvil, away from the hammer, and on it only if nothing else is free.
    let front = |h: &Harness| {
        let iron = h.item("base:iron-ingot");
        let drops = h.drops().iter().filter(|it| it.stack.item == iron);
        drops
            .map(|it| it.pos - anvil.0.as_dvec3())
            .collect::<Vec<_>>()
    };
    assert!(front(&h).iter().all(|it| it.z < 0.), "{:?}", front(&h));
    println!("{longest} s for a bloom at {} rpm", state(&mut h).1);
    // Iron stays soft for longer than that, right out of a forge with bellows.
    assert!(longest < 45., "{longest}");
    let blows = h.heard(Noise::Helve);
    assert!((60..=72).contains(&blows), "{blows} blows for six");
    h.player(0).mode = GameMode::Survival;
    let bloom = h.glowing("base:iron-bloom", 1, 1200);
    terrain(&mut h, bloom);
    h.linger(40.);
    assert!(h.praise().contains(&Feat::Helve));
    // Steel, for which the anvil has to be harder, counts for itself.
    assert!(!h.praise().contains(&Feat::Steel));
    // Nobody has to choose what becomes of a bare ingot, and a plate is no smelting.
    let feats = h.praise().iter().filter(|it| **it == Feat::Helve).count();
    let ingot = h.glowing("base:iron-ingot", 1, 1200);
    terrain(&mut h, ingot);
    h.linger(40.);
    assert_eq!(h.on_anvil(anvil), None);
    let plate = h.item("base:iron-plate");
    let lies = h.drops().iter().any(|it| it.stack.item == plate);
    assert!(lies || h.owned(0, "base:iron-plate") == 1);
    let praise = h.praise();
    assert_eq!(
        praise.iter().filter(|it| **it == Feat::Helve).count(),
        feats
    );
}
