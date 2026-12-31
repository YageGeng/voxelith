//! Wear several layers of armor through fights, falls and restarts, and dye clothes.
use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    ClickButton, DamageCause, Dye, Feat, GameMode, GarmentSlot,
    HeldSlot::Hotbar, Inventory, InventoryAction, ItemStack, SlotRef, Vitals,
    Wear,
};
use voxelith_protocol::{Hold, HoldUse, InventorySnapshot, Stab};

use super::harness::{Harness, NOON};

impl Harness {
    /// Leather, chains of bronze and plates of iron, which are a complete suit.
    const SUIT: [&str; 3] = [
        "base:leather-armor",
        "base:tin-bronze-chain-armor",
        "base:iron-plate-armor",
    ];

    /// Put these on a player, each one where it belongs, and return the slots of the body.
    fn dress(
        &mut self,
        player: usize,
        codes: &[&str],
    ) -> [Option<ItemStack>; 5] {
        let mut garments = [None; 5];
        for code in codes {
            let stack = self.stack(code, 1);
            let def = self.content.items.def(stack.item).expect(code);
            let part = def.garment.as_ref().expect(code).slot;
            *garments.get_mut(part.index()).expect("a slot") = Some(stack);
        }
        self.player(player).inventory.garments = garments;
        garments
    }

    /// Let the first player stab the second one from behind with this spear, and tell how much
    /// health that takes.
    fn stab_from_behind(&mut self, spear: &str) -> f32 {
        let place = self.spawn + DVec3::X * 4.;
        self.in_hand(0, spear, 1);
        self.player(1).mode = GameMode::Survival;
        self.face(1, place, 0.);
        self.face(0, place + DVec3::Z * 2., 0.);
        self.pump(20);
        let before = self.vitals(1).health;
        self.send(0, Stab);
        self.pump(2);
        before - self.vitals(1).health
    }

    /// Read how much is left of everything on a body.
    fn layers_left(&mut self, player: usize) -> [Option<u16>; 5] {
        let garments = self.player(player).inventory.garments;
        garments.map(|it| it.and_then(|it| it.durability))
    }
}

/// The plates stop a stab alone if they are good enough. A better spear wears every layer down
/// that it gets through, and the owner hears about the one that breaks.
#[test]
fn stabs_go_through_the_layers() {
    for (spear, lost, used) in [
        // Three points of the first level, and eight of the sixth.
        ("base:stone-spear", (3. - 2.) * (1. - 0.45), [0, 0, 1]),
        ("base:steel-spear", (8. - 2.) * (1. - 0.45 * 0.75), [1; 3]),
    ] {
        let mut h = Harness::meadow(NOON, 2, &[]);
        let new = h.dress(1, &Harness::SUIT);
        let health = h.stab_from_behind(spear);
        // A little of it grows back at once.
        assert!((health - lost).abs() < 0.03, "{spear}: {health}");
        let mut left = new.map(|it| it.and_then(|it| it.durability));
        for (part, used) in GarmentSlot::ARMOR.into_iter().zip(used) {
            let worn = left[part.index()].as_mut().expect("a layer");
            *worn -= used;
        }
        assert_eq!(h.layers_left(1), left, "{spear}");
    }
}

/// Every layer tells when it is about to break and when it does. The others stay.
#[test]
fn every_layer_tells_about_its_end() {
    for part in GarmentSlot::ARMOR {
        let mut h = Harness::meadow(NOON, 2, &[]);
        let new = h.dress(1, &Harness::SUIT);
        let item = new[part.index()].expect("a layer").item;
        let life = new[part.index()].and_then(|it| it.durability).unwrap();
        // The first stab leaves the last sixth or so, and the second one nothing.
        let low = (u32::from(life) * 15 / 100) as u16;
        for (left, news) in
            [(low + 1, Wear::Low(item)), (1, Wear::Broken(item))]
        {
            let garments = &mut h.player(1).inventory.garments;
            garments[part.index()].as_mut().unwrap().durability = Some(left);
            *h.vitals(1) = Vitals::fresh();
            h.stab_from_behind("base:steel-spear");
            let replies = h.received::<InventorySnapshot>(1);
            let last = replies.iter().filter_map(|it| it.worn).next_back();
            assert_eq!(last, Some(news), "{part:?}");
        }
        for other in GarmentSlot::ARMOR {
            let there = h.layers_left(1)[other.index()].is_some();
            assert_eq!(there, other != part, "{part:?} {other:?}");
        }
    }
}

/// A broken layer is bigger news than one that is only worn, whichever comes first.
#[test]
fn broken_layers_come_first_in_the_news() {
    let mut h = Harness::meadow(NOON, 2, &[]);
    let new = h.dress(1, &Harness::SUIT);
    let garments = &mut h.player(1).inventory.garments;
    garments[2].as_mut().unwrap().durability = Some(1);
    garments[4].as_mut().unwrap().durability = Some(73);
    h.stab_from_behind("base:steel-spear");
    let replies = h.received::<InventorySnapshot>(1);
    let news: Vec<_> = replies.iter().filter_map(|it| it.worn).collect();
    assert_eq!(news, [Wear::Broken(new[2].unwrap().item)]);
}

/// The whole suit makes a fifth hungrier.
#[test]
fn heavy_suits_cost_food() {
    let mut h = Harness::meadow(NOON, 2, &[]);
    h.dress(1, &Harness::SUIT);
    for player in 0..2 {
        h.player(player).mode = GameMode::Survival;
        h.vitals(player).satiety = 1000.;
        h.vitals(player).sated_hours = 0.;
    }
    h.pump(200);
    let [bare, laden] = [0, 1].map(|it| 1000. - h.vitals(it).satiety);
    assert!(bare > 1., "{bare}");
    assert!((laden / bare - 1.2).abs() < 0.01, "{bare} {laden}");
}

/// Stiff arms shoot two degrees farther off, and no arrow strays any more than that.
#[test]
fn plates_spoil_the_aim() {
    for (codes, most) in
        [(&Harness::SUIT[..2], 0.5_f32), (&Harness::SUIT[..], 2.5)]
    {
        let mut h = Harness::meadow(NOON, 1, &[]);
        h.dress(0, codes);
        h.in_hand(0, "base:simple-bow", 1);
        let arrows = h.stack("base:arrow", 16);
        h.player(0).inventory.hotbar[1] = Some(arrows);
        h.pump(12);
        for press in 1..=12 {
            let start = Hold {
                slot: Hotbar(0),
                target: None,
                press,
            };
            h.send(0, HoldUse::Start(start));
            h.pump(27);
            h.send(0, HoldUse::Release);
            h.pump(2);
        }
        let look = h.pose(0).look().as_vec3();
        let strays: Vec<_> = h
            .drops()
            .iter()
            .map(|it| it.velocity.angle_between(look).to_degrees())
            .collect();
        assert_eq!(strays.len(), 12);
        let widest = strays.iter().copied().fold(0., f32::max);
        assert!(widest <= most + 0.05, "{strays:?}");
        // Twelve arrows of the stiff arms all go this straight once in a few hundred million.
        assert!(most < 1. || widest > 0.55, "{strays:?}");
    }
}

/// Only three layers with plates of metal over them are a suit, in whatever order they come.
#[test]
fn a_suit_takes_three_layers_with_metal_outside() {
    let mut h = Harness::yard(1);
    let shift = |slot| InventoryAction::Click {
        slot,
        button: ClickButton::Left,
        shift: true,
    };
    let steps = [
        ("base:iron-plate-armor", true, false),
        ("base:gambeson", true, false),
        ("base:tin-bronze-chain-armor", true, true),
    ];
    for (code, metal, suit) in steps {
        h.in_hand(0, code, 1);
        h.act(shift(SlotRef::Hotbar(0)));
        let feats = h.deeds().feats;
        assert_eq!(feats.contains(&Feat::Armor), metal, "{code}");
        assert_eq!(feats.contains(&Feat::Plate), suit, "{code}");
    }
    let mut h = Harness::yard(1);
    for code in ["base:gambeson", "base:copper-scale-armor"] {
        h.in_hand(0, code, 1);
        h.act(shift(SlotRef::Hotbar(0)));
    }
    h.in_hand(0, "base:wooden-armor", 1);
    h.act(shift(SlotRef::Hotbar(0)));
    assert!(h.layers_left(0)[2..].iter().all(Option::is_some));
    assert!(!h.deeds().feats.contains(&Feat::Plate), "wood is no plate");
}

/// Dye a quilt in the grid and wear it. It comes back from the disk like all other layers, each
/// as worn and as colorful as it was.
#[test]
fn dyed_layers_last_beyond_a_restart() {
    let mut h = Harness::yard(1);
    let mut quilt = h.stack("base:gambeson", 1);
    quilt.durability = Some(41);
    let dye = h.stack("base:dye-purple", 2);
    let grid = &mut h.player(0).inventory.craft;
    [grid[0], grid[1]] = [Some(quilt), Some(dye)];
    h.act(InventoryAction::Click {
        slot: SlotRef::CraftOutput,
        button: ClickButton::Left,
        shift: true,
    });
    let dyed = ItemStack {
        tint: Some(Dye::Purple),
        ..quilt
    };
    let bags = h.player(0).inventory.clone();
    assert!(bags.stacks().any(|it| *it == dyed), "{bags:?}");
    assert_eq!(bags.craft[1].map(|it| it.count), Some(1));
    let mut garments = h.dress(
        0,
        &[
            "base:wool-coat",
            "base:wool-trousers",
            Harness::SUIT[0],
            Harness::SUIT[1],
            Harness::SUIT[2],
        ],
    );
    garments[2] = Some(dyed);
    garments[4].as_mut().unwrap().durability = Some(7);
    h.player(0).inventory = Inventory::builder().garments(garments).build();
    let mut h = h.restart();
    assert_eq!(h.player(0).inventory.garments, garments);
}

/// Every layer falls out of the dead by itself, with its wear and its color.
#[test]
fn the_dead_lose_every_layer() {
    let mut h = Harness::shaft();
    let mut garments = h.dress(
        0,
        &[
            "base:wool-coat",
            Harness::SUIT[0],
            Harness::SUIT[1],
            Harness::SUIT[2],
        ],
    );
    garments[0].as_mut().unwrap().tint = Some(Dye::Lime);
    garments[3].as_mut().unwrap().durability = Some(7);
    h.player(0).inventory.garments = garments;
    h.fall(20);
    h.pump(12);
    assert_eq!(h.survival().vitals.dead, Some(DamageCause::Fall));
    assert_eq!(h.player(0).inventory.garments, [None; 5]);
    let dropped: Vec<_> = h.drops().iter().map(|it| it.stack).collect();
    let worn: Vec<_> = garments.into_iter().flatten().collect();
    assert_eq!(dropped, worn);
}
