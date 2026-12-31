//! Let hoppers and chutes empty and fill containers, and stop them in every way.
use std::collections::HashMap;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, CellNote, ChestSlots, Conveyor, Feat, GameMode, Hot,
    InventoryAction, ItemStack,
};
use voxelith_protocol::{InventoryRequest, InventorySnapshot, Noise};
use voxelith_server::{ChunkMap, DropSpawn, WorldClock};

use super::harness::Harness;

impl Harness {
    /// Build a few blocks around a player who stands away from them, by their distances from
    /// the spawn.
    fn slide(parts: &[([i32; 3], &str)]) -> Self {
        let mut h = Self::yard(1);
        h.assemble(parts);
        h
    }

    /// Put more blocks up.
    fn assemble(&mut self, parts: &[([i32; 3], &str)]) {
        for &([x, y, z], code) in parts {
            let pos = self.near(x, y, z);
            self.put_up(pos, &format!("base:{code}"));
        }
        self.pump(1);
    }

    /// Put a stack into a slot as it is.
    fn stow(&mut self, pos: BlockPos, slot: usize, stack: ItemStack) {
        let chests = &mut self.layer_mut(pos).chests;
        let slots: &mut ChestSlots = chests.entry(pos.local()).or_default();
        *slots.0.get_mut(slot).expect("a slot") = Some(stack);
    }

    /// List everything in a container.
    fn stowed(&self, pos: BlockPos) -> Vec<(usize, ItemStack)> {
        let slots = self.layer(pos).chests.get(&pos.local());
        let slots = slots.into_iter().flat_map(|it| it.0.iter().enumerate());
        slots.filter_map(|(at, it)| Some((at, (*it)?))).collect()
    }

    /// Drop something in the middle of a cell without any speed.
    fn let_fall(&mut self, pos: BlockPos, stack: ItemStack, separate: bool) {
        let drop = DropSpawn::builder()
            .pos(pos.0.as_dvec3() + DVec3::splat(0.5))
            .stack(stack)
            .velocity(Vec3::ZERO)
            .keep_separate(separate)
            .build();
        self.server.world_mut().write_message(drop);
    }
}

/// A hopper takes only the products out of a machine, one in a second, and puts them into the
/// chest below. Whoever looks into that chest sees them come.
#[test]
fn products_go_into_a_chest() {
    let mut h = Harness::slide(&[
        ([2, 0, 0], "chest"),
        ([2, 1, 0], "hopper"),
        ([2, 2, 0], "millstone"),
    ]);
    let [chest, hopper, stone] = [0, 1, 2].map(|y| h.near(2, y, 0));
    h.charge(stone, 0, "grain", 5);
    h.charge(stone, 4, "flour", 6);
    let action = InventoryAction::OpenChest(chest);
    let (seq, open) = (1, None);
    h.send(
        0,
        InventoryRequest {
            seq,
            action,
            chest: open,
        },
    );
    h.wait(4.);
    let half = h.holds(chest, "flour");
    assert!((2..=4).contains(&half), "{half} in four seconds");
    h.wait(5.);
    assert_eq!(h.stowed(chest).len(), 1);
    assert_eq!(h.holds(chest, "flour"), 6);
    assert_eq!((h.holds(stone, "grain"), h.holds(stone, "flour")), (5, 0));
    assert!(h.stowed(hopper).is_empty());
    let view = h.received::<InventorySnapshot>(0).last().unwrap();
    let shown = view.chest.expect("an open chest").slots.0[0];
    assert_eq!(shown.expect("flour").count, 6);
    // Six pieces in a row are only heard every three seconds.
    assert_eq!(h.heard(Noise::Hopper), 2);
    assert!(h.deeds().feats.contains(&Feat::Haul));
}

/// Out of a chest with all kinds of things only the material gets into a machine, and never
/// more than fits.
#[test]
fn material_goes_into_a_machine() {
    let mut h = Harness::slide(&[
        ([2, 0, 0], "millstone"),
        ([2, 1, 0], "hopper"),
        ([2, 2, 0], "chest"),
    ]);
    let [stone, hopper, chest] = [0, 1, 2].map(|y| h.near(2, y, 0));
    h.charge(chest, 0, "stone", 2);
    h.charge(chest, 3, "flour", 1);
    h.charge(chest, 9, "grain", 6);
    for slot in 0..3 {
        h.charge(stone, slot, "grain", 64);
    }
    h.charge(stone, 3, "grain", 60);
    h.wait(15.);
    assert_eq!(h.holds(stone, "grain"), 4 * 64);
    assert!(h.stowed(stone).iter().all(|(slot, _)| *slot < 4));
    // The rest waits in the hopper, and nothing of it is lost.
    let left = |code| h.holds(hopper, code) + h.holds(chest, code);
    assert_eq!(["stone", "flour", "grain"].map(left), [2, 1, 2]);
    assert!(h.drops().is_empty());
    h.layer_mut(stone).chests.remove(&stone.local());
    h.wait(4.);
    assert_eq!(h.stowed(stone).len(), 1);
    assert_eq!(h.holds(stone, "grain"), 2);
}

/// Hoppers on top of each other pass things down one after the other, no faster than one.
#[test]
fn hoppers_make_a_chain() {
    let mut h = Harness::slide(&[
        ([2, 0, 0], "chest"),
        ([2, 1, 0], "hopper"),
        ([2, 2, 0], "hopper"),
        ([2, 3, 0], "chest"),
    ]);
    let [below, above] = [h.near(2, 0, 0), h.near(2, 3, 0)];
    h.charge(above, 0, "stone", 20);
    h.wait(10.);
    let come = h.holds(below, "stone");
    assert!((6..=9).contains(&come), "{come}");
    h.wait(14.);
    assert_eq!(h.holds(below, "stone"), 20);
}

/// Chutes lead around corners and fall open where nothing is ahead. A way in a circle, up or
/// past its longest length leads nowhere.
#[test]
fn chutes_lead_on() {
    let mut h = Harness::slide(&[
        ([2, 4, 0], "hopper"),
        ([2, 3, 0], "chute-east"),
        ([3, 3, 0], "chute-south"),
        ([3, 3, 1], "chute-west"),
        ([3, 2, 1], "chute"),
        ([3, 2, 0], "chest"),
    ]);
    let [hopper, chest] = [h.near(2, 4, 0), h.near(3, 2, 0)];
    h.charge(hopper, 0, "stone", 3);
    h.wait(5.);
    assert_eq!(h.holds(chest, "stone"), 3);
    // One more chute closes the circle before anything falls open.
    h.assemble(&[([2, 3, 1], "chute")]);
    h.charge(hopper, 0, "stone", 3);
    h.wait(4.);
    assert_eq!(h.holds(hopper, "stone"), 3);
    assert_eq!(h.holds(chest, "stone"), 3);
    // Two of them against each other are a circle as well.
    h.assemble(&[([3, 3, 0], "chute-west")]);
    h.wait(3.);
    assert_eq!(h.holds(hopper, "stone"), 3);
    assert!(h.drops().is_empty());
    // A chest ahead comes before the one below.
    h.assemble(&[([3, 3, 0], "chest"), ([2, 2, 0], "chest")]);
    h.wait(5.);
    assert_eq!(h.holds(h.near(3, 3, 0), "stone"), 3);
    assert!(h.stowed(h.near(2, 2, 0)).is_empty());
}

/// Sixteen chutes in a row lead to a chest, and one more does not.
#[test]
fn a_way_has_an_end() {
    let most = Conveyor::LENGTH as i32;
    let mut parts = vec![([-6, 4, 2], "hopper")];
    parts.extend((0..most).map(|x| ([x - 6, 3, 2], "chute-east")));
    parts.push(([most - 6, 3, 2], "chest"));
    let mut h = Harness::slide(&parts);
    let hopper = h.near(-6, 4, 2);
    h.charge(hopper, 0, "stone", 2);
    h.wait(4.);
    assert_eq!(h.holds(h.near(most - 6, 3, 2), "stone"), 2);
    h.assemble(&[
        ([most - 6, 3, 2], "chute-east"),
        ([most - 5, 3, 2], "chest"),
    ]);
    h.charge(hopper, 0, "stone", 2);
    h.wait(4.);
    assert!(h.stowed(h.near(most - 5, 3, 2)).is_empty());
    assert_eq!(h.holds(hopper, "stone"), 2);
}

/// Without any room below everything stays where it is, until there is some again.
#[test]
fn a_full_chest_loses_nothing() {
    let mut h = Harness::slide(&[
        ([2, 0, 0], "chest"),
        ([2, 1, 0], "hopper"),
        ([2, 2, 0], "chest"),
    ]);
    let [below, hopper, above] = [0, 1, 2].map(|y| h.near(2, y, 0));
    for slot in 0..27 {
        h.charge(below, slot, "stone", 64);
    }
    for slot in 0..6 {
        h.charge(above, slot, "stick", 1);
        h.charge(above, slot + 6, "stone", 64);
    }
    let count =
        |h: &Harness, code| [below, hopper, above].map(|at| h.holds(at, code));
    h.wait(12.);
    let sticks: u16 = count(&h, "stick").iter().sum();
    let stones: u16 = count(&h, "stone").iter().sum();
    assert_eq!((sticks, stones), (6, 33 * 64));
    assert_eq!(count(&h, "stick")[0], 0);
    assert!(h.drops().is_empty());
    assert_eq!(h.heard(Noise::Hopper), 0);
    assert!(!h.deeds().feats.contains(&Feat::Haul));
    h.layer_mut(below).chests.remove(&below.local());
    h.wait(3.);
    assert!(!h.stowed(below).is_empty());
    // Breaking the hopper gives back what is still in there.
    // With a lid on it, it gets nothing new in that very moment.
    h.set(above, BlockId::AIR.into());
    h.set(below, h.id("base:granite").into());
    h.wait(2.);
    let mut held = HashMap::<_, u16>::new();
    for (_, stack) in h.stowed(hopper) {
        *held.entry(stack.item).or_default() += stack.count;
    }
    assert!(!held.is_empty());
    let known: Vec<_> = h.drops().iter().map(|it| it.stack).collect();
    h.set(hopper, BlockId::AIR.into());
    h.pump(1);
    let mut fell = HashMap::<_, u16>::new();
    for stack in h.drops().iter().map(|it| it.stack) {
        *fell.entry(stack.item).or_default() += stack.count;
    }
    for stack in known {
        *fell.get_mut(&stack.item).expect("the same drops") -= stack.count;
    }
    fell.retain(|_, count| *count > 0);
    assert_eq!(fell, held);
}

/// A hopper rests as long as any part of its way is out of memory, and makes up for nothing.
#[test]
fn unloaded_land_stops_a_hopper() {
    let mut h = Harness::yard(1);
    // Right on the seam between two chunks.
    let far = h.near(2, 3, 0).0;
    let last = (far.x | 31).min(far.x + 31);
    let x = last - h.near(0, 0, 0).0.x;
    h.assemble(&[
        ([x, 5, 0], "chest"),
        ([x, 4, 0], "hopper"),
        ([x, 3, 0], "chute-east"),
        ([x + 1, 3, 0], "chest"),
    ]);
    let [source, hopper] = [5, 4].map(|y| h.near(x, y, 0));
    let goal = h.near(x + 1, 3, 0);
    assert_ne!(goal.chunk(), hopper.chunk());
    h.charge(source, 0, "stone", 40);
    h.wait(3.);
    let before = h.holds(goal, "stone");
    assert!(before > 0);
    let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
    let layer = chunks.0.remove(&goal.chunk()).expect("resident layer");
    let state = [source, hopper].map(|at| h.stowed(at));
    h.wait(6.);
    assert_eq!([source, hopper].map(|at| h.stowed(at)), state);
    let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
    chunks.0.insert(goal.chunk(), layer);
    h.wait(3.);
    let after = h.holds(goal, "stone");
    assert!((before + 2..=before + 4).contains(&after), "{after}");
}

/// Things that fall into a hopper go in as whole stacks, as soon as somebody could pick them
/// up. The dead get their things back, and baskets fit into no container.
#[test]
fn drops_fall_into_a_hopper() {
    let mut h =
        Harness::slide(&[([4, 0, 0], "granite"), ([4, 1, 0], "hopper")]);
    let hopper = h.near(4, 1, 0);
    let above = h.near(4, 2, 0);
    let [bones, basket] =
        ["bone", "basket"].map(|it| h.stack(&format!("base:{it}"), 1));
    let stones = h.stack("base:stone", 64);
    h.let_fall(above, bones, true);
    h.let_fall(above, basket, false);
    h.let_fall(above, stones, false);
    h.pump(8);
    // Nobody could catch them in the air.
    assert!(h.stowed(hopper).is_empty());
    h.wait(3.);
    assert_eq!(h.holds(hopper, "stone"), 64);
    assert_eq!(h.lying("base:stone"), 0);
    assert_eq!([h.lying("base:bone"), h.lying("base:basket")], [1, 1]);
    // Only ten more find room.
    for slot in 0..4 {
        h.charge(hopper, slot, "stone", 64);
    }
    h.charge(hopper, 2, "stone", 54);
    h.let_fall(above, stones, false);
    h.wait(4.);
    assert_eq!(h.holds(hopper, "stone"), 4 * 64);
    assert_eq!(h.lying("base:stone"), 54);
}

/// Whatever moves keeps its age, its heat and its wear, and mixes like in any other hands.
#[test]
fn things_stay_what_they_are() {
    let mut h = Harness::slide(&[([2, 0, 0], "chest"), ([2, 1, 0], "hopper")]);
    let [chest, hopper] = [0, 1].map(|y| h.near(2, y, 0));
    let mut old = h.stack("base:bolete", 1);
    old.spoil = Some(100);
    let mut axe = h.stack("base:stone-axe", 1);
    axe.durability = Some(3);
    let mut hot = h.stack("base:copper-ingot", 1);
    hot.hot = Some(Hot::new(900, h.hours()));
    let cold = h.stack("base:copper-ingot", 1);
    let mut gone = cold;
    gone.hot = Some(Hot::new(20, h.hours()));
    for (slot, stack) in [old, axe, hot, cold].into_iter().enumerate() {
        h.stow(hopper, slot, stack);
    }
    h.stow(chest, 0, h.stack("base:bolete", 1));
    h.stow(chest, 1, gone);
    h.wait(6.);
    assert!(h.stowed(hopper).is_empty());
    let stock = h.stowed(chest);
    let [(0, mushrooms), (1, metal), (2, tool), (3, glowing)] = stock[..]
    else {
        panic!("{stock:?}");
    };
    // An hour of the game can pass meanwhile, but no more.
    let age = mushrooms.spoil.unwrap();
    assert!(mushrooms.count == 2 && (50..110).contains(&age), "{age}");
    assert_eq!((metal.count, metal.hot), (2, None));
    assert_eq!(tool, axe);
    assert_eq!(glowing, hot);
}

/// A basket on the ground is as good as a chest, but fires and pots are nothing for a hopper.
#[test]
fn only_containers_take_part() {
    let mut h = Harness::slide(&[
        ([2, 0, 0], "basket"),
        ([2, 1, 0], "hopper"),
        ([4, 0, 0], "fire-pit"),
        ([4, 1, 0], "hopper"),
        ([-2, 0, 0], "barrel"),
        ([-2, 1, 0], "hopper"),
    ]);
    for x in [2, 4, -2] {
        h.charge(h.near(x, 1, 0), 0, "bolete", 2);
    }
    h.wait(4.);
    assert_eq!(h.holds(h.near(2, 0, 0), "bolete"), 2);
    for x in [4, -2] {
        assert_eq!(h.holds(h.near(x, 1, 0), "bolete"), 2);
        assert!(h.stowed(h.near(x, 0, 0)).is_empty());
    }
}

/// A skipped night counts second by second like any other time, but nobody hears it all at once.
#[test]
fn hoppers_work_through_the_night() {
    let mut h = Harness::evening(1, Harness::START + 16.);
    h.assemble(&[
        ([-3, 0, 0], "chest"),
        ([-3, 1, 0], "hopper"),
        ([-3, 2, 0], "chest"),
    ]);
    let [below, above] = [0, 2].map(|y| h.near(-3, y, 0));
    for slot in 0..27 {
        h.charge(above, slot, "stone", 64);
    }
    let bed = h.make_bed();
    h.lie_down(0, bed);
    let (hours, before) = (h.hours(), h.holds(below, "stone"));
    h.sleep_in(0);
    let clock = h.server.world().resource::<WorldClock>();
    let pace = clock.calendar().game_hours_per_real_second();
    let seconds = (h.hours() - hours) / pace;
    let come = f64::from(h.holds(below, "stone") - before);
    assert!(seconds > 100.);
    assert!((come - seconds).abs() < 3., "{come} in {seconds} seconds");
    assert!(h.heard(Noise::Hopper) < 10);
}

/// Nobody steals from the houses of others with a hopper.
#[test]
fn hoppers_do_not_steal() {
    // High above the roofs, where nothing else is in the way.
    let (mut h, theirs, free) = Harness::border(24);
    for pos in [theirs, free] {
        h.put_up(pos, "base:chest");
        h.put_up(BlockPos(pos.0 - IVec3::Y), "base:hopper");
        h.charge(pos, 0, "stone", 5);
    }
    h.wait(4.);
    let left = [theirs, free].map(|pos| h.holds(pos, "stone"));
    assert_eq!(left[0], 5);
    assert!(left[1] < 5);
    // Nobody fills them either.
    let (mut h, theirs, free) = Harness::border(24);
    let own = BlockPos(free.0 + IVec3::Y);
    h.put_up(theirs, "base:chest");
    h.put_up(free, "base:chute-west");
    h.put_up(own, "base:hopper");
    h.charge(own, 0, "stone", 3);
    h.wait(5.);
    assert_eq!([theirs, own].map(|it| h.holds(it, "stone")), [0, 3]);
}

/// Whatever falls right through the middle of a hopper stays in there, no matter what is below.
/// So the ingot of a helve hammer gets through a chute as well.
#[test]
fn nothing_falls_through_a_hopper() {
    for below in ["granite", "chute-east", "air"] {
        let mut h = Harness::slide(&[([4, 3, 0], "hopper")]);
        if below != "air" {
            h.assemble(&[([4, 2, 0], below)]);
        }
        let stones = h.stack("base:stone", 3);
        h.let_fall(h.near(4, 4, 0), stones, false);
        h.wait(4.);
        assert_eq!(h.holds(h.near(4, 3, 0), "stone"), 3, "{below}");
    }
    let mut h = Harness::windy();
    h.rig(&[
        ([0, 12, 1], "windmill-rotor-8"),
        ([0, 12, 0], "axle"),
        ([0, 12, -1], "angle-gear"),
        ([1, 12, -1], "helve-hammer"),
        ([1, 12, -2], "tin-bronze-anvil"),
        ([1, 11, -3], "hopper"),
        ([1, 10, -3], "chute-east"),
        ([2, 10, -3], "chest"),
    ]);
    h.wait(8.);
    let anvil = h.aloft([1, 12, -2]);
    let bloom = h.glowing("base:iron-bloom", 1, 1200);
    let note = Some(CellNote::Anvil(bloom));
    h.layer_mut(anvil).set_note(anvil.local(), note);
    h.wait(30.);
    assert_eq!(h.on_anvil(anvil), None);
    assert_eq!(h.holds(h.aloft([2, 10, -3]), "iron-ingot"), 1);
}

/// The next session goes on with the same things in the same hopper.
#[test]
fn hoppers_survive_a_restart() {
    let mut h = Harness::slide(&[
        ([0, 2, 0], "hopper"),
        ([1, 2, 0], "granite"),
        ([0, 1, 1], "granite"),
    ]);
    h.player(0).mode = GameMode::Creative;
    let hopper = h.near(0, 2, 0);
    h.charge(hopper, 2, "stone", 7);
    let known = h.stowed(hopper);
    let mut h = h.restart();
    h.pump(2);
    assert_eq!(h.stowed(hopper), known);
    let below = BlockPos(hopper.0 - IVec3::Y);
    h.put_up(below, "base:chest");
    h.wait(9.);
    assert_eq!(h.holds(below, "stone"), 7);
}
