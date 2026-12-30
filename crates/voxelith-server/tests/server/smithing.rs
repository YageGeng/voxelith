//! Anvils: hot metal on them, the blows of a hammer, and what becomes of it.
use bevy::prelude::*;
use voxelith_core::{
    Bar, Billet, BlockId, BlockPos, CellNote, DamageCause, Facing, Feat,
    GameMode, HammerBlow, HammerMode,
    HeldSlot::{Hotbar, Offhand},
    Hot, ItemId, ItemStack, Load, Quality, Smithing,
};
use voxelith_protocol::{
    AnvilChanged, ChunkData,
    CraftAction::{Choose, Shape, Strike},
    MiningTarget, Noise, WorldNoise,
};

use super::harness::Harness;

impl Harness {
    /// The degrees of an ingot fresh out of the fire.
    const FRESH_HEAT: u16 = 1000;
    /// The ticks between two blows of a steady arm.
    const ARM_REST: usize = 6;

    /// Put an anvil within reach, and give everybody a hammer and tongs.
    fn smithy(players: usize) -> (Self, BlockPos) {
        let mut h = Self::yard(players);
        let pos = BlockPos(h.spawn.floor().as_ivec3() + 2 * IVec3::X);
        // A real edit, because only these reach the save.
        h.set(pos, h.id("base:copper-anvil").into());
        let tongs = h.stack("base:wooden-tongs", 1);
        for player in 0..players {
            h.in_hand(player, "base:copper-hammer", 1);
            h.player(player).inventory.offhand = Some(tongs);
        }
        (h, pos)
    }

    /// Take an ingot out of an imaginary fire.
    fn hot_ingot(&self, degrees: u16) -> ItemStack {
        ItemStack {
            hot: Some(Hot::new(degrees, self.hours())),
            ..self.stack("base:copper-ingot", 1)
        }
    }

    /// Lay a hot ingot on the anvil and choose its shape, through the usual requests.
    fn heat_up(&mut self, pos: BlockPos, piece: &str) -> Smithing {
        let ingot = self.hot_ingot(Self::FRESH_HEAT);
        let hammer = self.player(0).inventory.hotbar[0].replace(ingot);
        self.interact(0, pos, Hotbar(0));
        self.pump(2);
        assert_eq!(self.metal(pos), Some(ingot));
        let mut player = self.player(0);
        assert_eq!(player.inventory.hotbar[0], None);
        player.inventory.hotbar[0] = hammer;
        let [metal, output] =
            ["base:copper-ingot", piece].map(|it| self.item(it));
        self.craft(0, pos, Choose(output));
        self.pump(2);
        let shape = self.content.smithing.get(metal, output);
        let shape = shape.expect(piece).clone();
        assert_eq!(self.billet(pos), shape.start());
        shape
    }

    /// Look at what lies on the anvil.
    fn metal(&self, pos: BlockPos) -> Option<ItemStack> {
        self.layer(pos).anvil(pos.local()).copied()
    }

    /// Read the work on the anvil.
    fn billet(&self, pos: BlockPos) -> Billet<ItemId> {
        let stack = self.metal(pos).expect("metal on the anvil");
        assert_eq!(stack.item, self.item("base:copper-billet"));
        match stack.load {
            Some(Load::Billet(billet)) => Some(billet),
            _ => None,
        }
        .expect("a chosen shape")
    }

    /// Hit the metal, and rest the arm.
    fn strike(&mut self, player: usize, pos: BlockPos, blow: HammerBlow) {
        self.craft(player, pos, Strike(blow));
        self.pump(Self::ARM_REST);
    }

    /// Find a blow that helps, first flat ones and then cuts, which is enough for a saw.
    fn blow(shape: &Smithing, bar: Bar) -> Option<(HammerBlow, Bar)> {
        let blows = |mode| {
            Bar::columns()
                .map(move |at| {
                    let way = Facing::North;
                    HammerBlow { at, mode, way }
                })
                .filter_map(|blow| Some((blow, shape.strike(bar, blow)?)))
                .min_by_key(|(_, next)| shape.left(next).0)
        };
        blows(HammerMode::Flatten).or_else(|| blows(HammerMode::Split))
    }
}

/// A hot ingot, a choice and a few blows make a saw that lasts longer than a cast one.
#[test]
fn an_ingot_becomes_a_saw() {
    let (mut h, pos) = Harness::smithy(2);
    let shape = h.heat_up(pos, "base:copper-saw-blade");
    let mut bar = Bar::WHOLE;
    let mut news = h.received::<AnvilChanged>(1).to_vec();
    assert_eq!(news.len(), 2);
    let mut blows = 0;
    while let Some((blow, next)) = Harness::blow(&shape, bar) {
        assert_eq!(h.billet(pos).bar, bar);
        h.strike(0, pos, blow);
        bar = next;
        blows += 1;
        news.push(AnvilChanged {
            pos,
            stack: h.metal(pos),
        });
    }
    assert_eq!(bar, shape.goal);
    // Everybody has seen each blow, and the last one clears the anvil.
    assert_eq!(h.metal(pos), None);
    for client in 0..2 {
        assert_eq!(h.received::<AnvilChanged>(client), news);
        let heard = h.received::<WorldNoise>(client);
        let heard = heard.iter().filter(|it| it.noise == Noise::Hammer);
        assert_eq!(heard.count(), usize::from(blows));
    }
    let hammer = h.player(0).inventory.hotbar[0].unwrap();
    assert_eq!(hammer.durability, Some(400 - blows));
    let blade = h.item("base:copper-saw-blade");
    let bags = h.player(0).inventory.clone();
    let made = bags.stacks().find(|it| it.item == blade).unwrap();
    assert_eq!((made.quality, made.count), (Quality::Forged, 1));
    // Nobody burns their fingers on the finished piece.
    assert_eq!(made.hot, None);
    // Eight voxels are worth three bits and a rest that is lost.
    assert_eq!(h.owned(0, "base:copper-bits"), 3);
    assert!(h.drops().is_empty());
    assert!(h.deeds().feats.contains(&Feat::Forge));
}

/// Hot metal needs tongs on its way to the anvil and back, and cold metal does not.
#[test]
fn only_tongs_move_hot_metal() {
    let (mut h, pos) = Harness::smithy(1);
    let tongs = h.player(0).inventory.offhand;
    for (degrees, has_tongs, moves) in [
        (Harness::FRESH_HEAT, false, false),
        (Harness::FRESH_HEAT, true, true),
        (100, false, false),
        (50, false, true),
        (20, false, true),
    ] {
        let ingot = h.hot_ingot(degrees);
        let mut player = h.player(0);
        player.inventory.hotbar[0] = Some(ingot);
        player.inventory.offhand = tongs.filter(|_| has_tongs);
        h.interact(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!(h.metal(pos).is_some(), moves, "{degrees} {has_tongs}");
        // The same rule on the way back.
        h.layer_mut(pos)
            .notes
            .insert(pos.local(), CellNote::Anvil(ingot));
        h.player(0).inventory.hotbar[0] = None;
        h.interact(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!(h.metal(pos).is_none(), moves, "{degrees} {has_tongs}");
        let taken = h.player(0).inventory.hotbar[0];
        assert_eq!(taken, moves.then_some(ingot));
        h.layer_mut(pos).notes.clear();
    }
    assert!(h.drops().is_empty());
}

/// Only one piece of metal lies on an anvil, and nothing else ever does.
#[test]
fn an_anvil_holds_a_single_piece() {
    let (mut h, pos) = Harness::smithy(1);
    let two = ItemStack {
        count: 2,
        ..h.stack("base:copper-ingot", 2)
    };
    h.player(0).inventory.hotbar[0] = Some(two);
    for _ in 0..3 {
        h.interact(0, pos, Hotbar(0));
    }
    h.pump(2);
    assert_eq!(h.metal(pos).map(|it| it.count), Some(1));
    assert_eq!(h.owned(0, "base:copper-ingot"), 1);
    h.layer_mut(pos).notes.clear();
    for code in ["base:stone", "base:copper-nugget", "base:copper-hammer"] {
        h.in_hand(0, code, 1);
        h.interact(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!(h.metal(pos), None, "{code}");
        assert_eq!(h.owned(0, code), 1);
    }
    // The off-hand is there for the tongs.
    h.player(0).inventory.offhand = Some(h.stack("base:copper-ingot", 1));
    h.interact(0, pos, Offhand);
    h.pump(2);
    assert_eq!(h.metal(pos), None);
}

/// The shape stays open until the first blow, which nothing can take back.
#[test]
fn the_choice_is_open_until_the_first_blow() {
    let (mut h, pos) = Harness::smithy(1);
    let saw = h.heat_up(pos, "base:copper-saw-blade");
    let knife = h.item("base:copper-knife-blade");
    h.craft(0, pos, Choose(knife));
    h.pump(2);
    assert_eq!(h.billet(pos).output, knife);
    h.craft(0, pos, Choose(saw.output));
    // Nobody forges these out of copper.
    h.craft(0, pos, Choose(h.item("base:stone-axe-head")));
    h.craft(0, pos, Choose(h.item("base:tin-bronze-axe-head")));
    h.pump(2);
    let (blow, next) = Harness::blow(&saw, Bar::WHOLE).unwrap();
    h.strike(0, pos, blow);
    h.craft(0, pos, Choose(knife));
    h.pump(2);
    let billet = h.billet(pos);
    assert_eq!((billet.output, billet.bar), (saw.output, next));
    // It goes into the hand and back with all of that.
    let hammer = h.player(0).inventory.hotbar[0].take();
    let on_anvil = h.metal(pos);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.player(0).inventory.hotbar[0], on_anvil);
    assert_eq!(h.metal(pos), None);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.metal(pos), on_anvil);
    h.player(0).inventory.hotbar[0] = hammer;
    h.craft(0, pos, Choose(knife));
    h.pump(2);
    assert_eq!(h.metal(pos), on_anvil);
}

/// The server believes no client about the metal, the hammer, the heat or the place.
#[test]
fn invalid_blows_change_nothing() {
    let (mut h, pos) = Harness::smithy(1);
    let shape = h.heat_up(pos, "base:copper-saw-blade");
    let (blow, _) = Harness::blow(&shape, Bar::WHOLE).unwrap();
    let before = h.metal(pos).unwrap();
    let hammer = h.player(0).inventory.hotbar[0];
    let far = BlockPos(pos.0 + IVec3::X * 20);
    let floor = BlockPos(pos.0 - IVec3::Y);
    for (at, action) in [
        (far, Strike(blow)),
        (floor, Strike(blow)),
        (pos, Shape(5, 5)),
        (pos, Strike(HammerBlow { at: (0, 0), ..blow })),
        (
            pos,
            Strike(HammerBlow {
                at: (255, 3),
                ..blow
            }),
        ),
        (
            pos,
            Strike(HammerBlow {
                at: (3, 255),
                ..blow
            }),
        ),
    ] {
        h.craft(0, at, action);
        h.pump(Harness::ARM_REST);
        assert_eq!(h.metal(pos), Some(before), "{at:?} {action:?}");
    }
    assert_eq!(h.player(0).inventory.hotbar[0], hammer);
    let mut worn = h.stack("base:copper-hammer", 1);
    worn.durability = Some(0);
    for held in [
        None,
        Some(h.stack("base:stone-hammer", 1)),
        Some(h.stack("base:stone-pickaxe", 1)),
        Some(worn),
    ] {
        h.player(0).inventory.hotbar[0] = held;
        h.strike(0, pos, blow);
        assert_eq!(h.metal(pos), Some(before), "{held:?}");
        assert_eq!(h.player(0).inventory.hotbar[0], held);
    }
    h.player(0).inventory.hotbar[0] = hammer;
    // Half of the melting point still is soft enough, and nothing below that.
    for (degrees, moves) in [(541, false), (20, false), (560, true)] {
        let cold = ItemStack {
            hot: Some(Hot::new(degrees, h.hours())),
            ..before
        };
        h.layer_mut(pos)
            .notes
            .insert(pos.local(), CellNote::Anvil(cold));
        h.strike(0, pos, blow);
        assert_eq!(h.metal(pos) != Some(cold), moves, "{degrees}");
    }
    let never_hot = ItemStack {
        hot: None,
        ..before
    };
    for stack in [
        never_hot,
        // Nobody has chosen a shape for these two.
        h.hot_ingot(Harness::FRESH_HEAT),
        ItemStack {
            load: None,
            ..before
        },
    ] {
        h.layer_mut(pos)
            .notes
            .insert(pos.local(), CellNote::Anvil(stack));
        h.strike(0, pos, blow);
        assert_eq!(h.metal(pos), Some(stack));
    }
    h.layer_mut(pos)
        .notes
        .insert(pos.local(), CellNote::Anvil(before));
    h.survival().vitals.dead = Some(DamageCause::Fall);
    h.strike(0, pos, blow);
    assert_eq!(h.metal(pos), Some(before));
}

/// However many blows a client sends, the arm does not get any faster.
#[test]
fn blows_keep_the_pace_of_an_arm() {
    let (mut h, pos) = Harness::smithy(1);
    let shape = h.heat_up(pos, "base:copper-knife-blade");
    let hits = |h: &mut Harness| {
        400 - h.player(0).inventory.hotbar[0].unwrap().durability.unwrap()
    };
    let ticks = 5 * Harness::ARM_REST;
    for _ in 0..ticks {
        for _ in 0..3 {
            let (blow, _) = Harness::blow(&shape, h.billet(pos).bar).unwrap();
            h.craft(0, pos, Strike(blow));
        }
        h.pump(1);
    }
    let done = usize::from(hits(&mut h));
    assert!((5..=6).contains(&done), "{done} blows in {ticks} ticks");
}

/// Whoever breaks the anvil, or its ground, gets the anvil and the metal once.
#[test]
fn a_broken_anvil_returns_everything() {
    for (creative, ground) in [(false, false), (true, false), (false, true)] {
        let (mut h, pos) = Harness::smithy(1);
        let shape = h.heat_up(pos, "base:copper-saw-blade");
        let (blow, _) = Harness::blow(&shape, Bar::WHOLE).unwrap();
        h.strike(0, pos, blow);
        let metal = h.metal(pos).unwrap();
        h.in_hand(0, "base:stone-pickaxe", 1);
        let floor = BlockPos(pos.0 - IVec3::Y);
        if creative || ground {
            h.player(0).mode = GameMode::Creative;
            let target = if ground { floor } else { pos };
            h.send(0, MiningTarget::from(Some(target)));
            h.pump(3);
        } else {
            h.break_down(pos);
        }
        assert_eq!(h.block(pos), BlockId::AIR);
        let drops: Vec<_> = h.drops().iter().map(|it| it.stack).collect();
        assert_eq!(drops.iter().filter(|it| **it == metal).count(), 1);
        let anvil = h.item("base:copper-anvil");
        let anvils = drops.iter().filter(|it| it.item == anvil).count();
        // Creative players get no blocks out of their own edits.
        assert_eq!(anvils, usize::from(!creative || ground));
        assert_eq!(drops.len(), 1 + anvils);
        assert!(h.layer(pos).notes.is_empty());
    }
}

/// Two players at one anvil never end up with two pieces, or with none.
#[test]
fn a_piece_has_one_owner() {
    for taken_first in [true, false] {
        let (mut h, pos) = Harness::smithy(2);
        let shape = h.heat_up(pos, "base:copper-saw-blade");
        let mut bar = Bar::WHOLE;
        let mut last = None;
        while let Some((blow, next)) = Harness::blow(&shape, bar) {
            if next == shape.goal {
                last = Some(blow);
                break;
            }
            h.strike(0, pos, blow);
            bar = next;
        }
        h.player(1).inventory.hotbar[0] = None;
        let last = Strike(last.unwrap());
        if taken_first {
            h.interact(1, pos, Hotbar(0));
            h.pump(1);
            h.craft(0, pos, last);
        } else {
            h.craft(0, pos, last);
            h.pump(1);
            h.interact(1, pos, Hotbar(0));
        }
        h.pump(Harness::ARM_REST);
        assert_eq!(h.metal(pos), None);
        let blades = h.owned(0, "base:copper-saw-blade");
        let billets = h.owned(1, "base:copper-billet");
        let expected = if taken_first { (0, 1) } else { (1, 0) };
        assert_eq!((blades, billets), expected);
    }
}

/// The work is part of the chunk for later players and after a restart, and cools meanwhile.
#[test]
fn work_on_an_anvil_outlasts_a_restart() {
    let (mut h, pos) = Harness::smithy(1);
    let shape = h.heat_up(pos, "base:copper-saw-blade");
    let (blow, _) = Harness::blow(&shape, Bar::WHOLE).unwrap();
    h.strike(0, pos, blow);
    let metal = h.metal(pos);
    assert!(h.layer(pos).dirty);
    let mut h = h.restart();
    assert_eq!(h.metal(pos), metal);
    let sent = h.received::<ChunkData>(0).iter();
    let mut sent = sent.flat_map(|data| {
        data.notes.values().filter_map(|note| match note {
            CellNote::Anvil(stack) => Some(stack),
            _ => None,
        })
    });
    assert_eq!((sent.next(), sent.next()), (metal.as_ref(), None));
    assert!(!h.layer(pos).dirty);
    let (next, _) = Harness::blow(&shape, h.billet(pos).bar).unwrap();
    // An hour later nobody has to touch it to know that it is too cold.
    h.jump_to(h.hours() + 1.);
    h.strike(0, pos, next);
    assert_eq!(h.metal(pos), metal);
}

/// A wall between a player and the anvil stops every step of the work, and a gap lets it on.
#[test]
fn walls_keep_hands_off_the_anvil() {
    let (mut h, pos) = Harness::smithy(1);
    let shape = h.heat_up(pos, "base:copper-saw-blade");
    let (blow, struck) = Harness::blow(&shape, Bar::WHOLE).unwrap();
    let whole = h.metal(pos).unwrap();
    let hammer = h.player(0).inventory.hotbar[0];
    let ingot = h.hot_ingot(Harness::FRESH_HEAT);
    let knife = h.item("base:copper-knife-blade");
    let wall = [0, 1, 2].map(|y| BlockPos(pos.0 + IVec3::new(-1, y, 0)));
    let (granite, air) = (h.id("base:granite"), BlockId::AIR);
    // The same four steps, first in front of the wall and then without it.
    for (block, open) in [(granite, false), (air, true)] {
        for at in wall {
            h.stamp(at, block);
        }
        h.layer_mut(pos)
            .notes
            .insert(pos.local(), CellNote::Anvil(whole));
        h.craft(0, pos, Choose(knife));
        h.pump(2);
        let chosen = h.billet(pos).output;
        assert_eq!(chosen, if open { knife } else { shape.output });
        h.layer_mut(pos)
            .notes
            .insert(pos.local(), CellNote::Anvil(whole));
        h.player(0).inventory.hotbar[0] = hammer;
        h.strike(0, pos, blow);
        assert_eq!(h.billet(pos).bar == struck, open, "a blow");
        let on_anvil = h.metal(pos);
        h.player(0).inventory.hotbar[0] = None;
        h.interact(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!(h.metal(pos), on_anvil.filter(|_| !open), "taken");
        h.layer_mut(pos).notes.clear();
        h.player(0).inventory.hotbar[0] = Some(ingot);
        h.interact(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!(h.metal(pos), open.then_some(ingot), "laid down");
    }
}

/// Two pushes can bring every voxel back to its place, but nobody can take a blow back.
#[test]
fn a_blow_settles_the_shape_for_good() {
    let (mut h, pos) = Harness::smithy(1);
    let copper = h.item("base:copper-ingot");
    let shapes: Vec<_> = h.content.smithing.of(copper).cloned().collect();
    let pushes = |shape: &Smithing, bar: Bar| -> Vec<(HammerBlow, Bar)> {
        let mode = HammerMode::Push;
        let blows = Bar::columns()
            .flat_map(|at| Facing::ALL.map(|way| HammerBlow { at, mode, way }));
        blows
            .filter_map(|blow| Some((blow, shape.strike(bar, blow)?)))
            .collect()
    };
    let there_and_back = shapes.iter().find_map(|shape| {
        pushes(shape, Bar::WHOLE)
            .iter()
            .find_map(|&(there, moved)| {
                let back = pushes(shape, moved);
                let back = back.iter().find(|(_, bar)| *bar == Bar::WHOLE)?;
                Some((shape.output, there, back.0))
            })
    });
    let (output, there, back) = there_and_back.expect("a way back");
    let code = h.content.items.def(output).unwrap().code.clone();
    h.heat_up(pos, &code);
    h.strike(0, pos, there);
    h.strike(0, pos, back);
    let settled = h.metal(pos).unwrap();
    assert_eq!(h.billet(pos).bar, Bar::WHOLE);
    let mut others = shapes.iter().map(|shape| shape.output);
    let other = others.find(|&it| it != output).unwrap();
    h.craft(0, pos, Choose(other));
    h.pump(2);
    assert_eq!(h.metal(pos), Some(settled), "right away");
    let hammer = h.player(0).inventory.hotbar[0].take();
    for _ in 0..2 {
        h.interact(0, pos, Hotbar(0));
        h.pump(2);
    }
    h.player(0).inventory.hotbar[0] = hammer;
    h.craft(0, pos, Choose(other));
    h.pump(2);
    assert_eq!(h.metal(pos), Some(settled), "off the anvil and back");
    let mut h = h.restart();
    h.craft(0, pos, Choose(other));
    h.pump(2);
    assert_eq!(h.metal(pos), Some(settled), "after a restart");
}
