//! From nuggets to an anvil of bronze, and repairs on it.
use bevy::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, ClickButton, Feat, GameMode, HeldSlot,
    HeldSlot::Offhand, InventoryAction, ItemStack, SlotRef, Wear,
};
use voxelith_protocol::{
    Hold, HoldUse, Interact, InventoryRequest, InventorySnapshot, Noise,
    Posture, WorldNoise,
};

use super::harness::Harness;

impl Harness {
    /// Work in this place, under a roof that keeps the rain off the coals.
    fn foundry() -> (Self, BlockPos) {
        let mut h = Self::yard(1);
        let forge = h.near(-2, 0, 0);
        h.erect(BlockPos(forge.0 + 3 * IVec3::Y), "base:cobblestone");
        h.erect(forge, "base:forge");
        let tongs = h.stack("base:wooden-tongs", 1);
        h.player(0).inventory.offhand = Some(tongs);
        (h, forge)
    }

    /// Crouch, or stand up again.
    fn crouch(&mut self, low: bool) {
        self.pose(0).posture = if low {
            Posture::Sneaking
        } else {
            Posture::Standing
        };
    }

    /// Fill a crucible in the coals: the additions piece by piece, and copper up to the rim.
    fn mix(&mut self, forge: BlockPos, added: &[(&str, u16)]) {
        self.crouch(true);
        for &(code, count) in added {
            for left in (0..count).rev() {
                assert_eq!(self.click_with(forge, code, left + 1), left);
            }
        }
        self.crouch(false);
        let rest: u16 = 40 - added.iter().map(|it| it.1).sum::<u16>();
        let left = self.click_with(forge, "base:copper-nugget", 60);
        assert_eq!(left, 60 - rest);
    }

    /// Hold on to a repair at an anvil for some ticks.
    fn hammer_at(&mut self, pos: BlockPos, ticks: usize) {
        let hold = Hold {
            slot: HeldSlot::Hotbar(0),
            target: Some(pos),
        };
        self.send(0, HoldUse::Start(hold));
        self.pump(ticks);
    }
}

/// Each of the three ways leads from nuggets to an anvil that is hard enough for iron.
#[test]
fn every_way_ends_at_a_bronze_anvil() {
    for (bronze, added) in [
        ("tin", &[("base:tin-nugget", 4)][..]),
        (
            "bismuth",
            &[("base:zinc-nugget", 9), ("base:bismuth-nugget", 5)],
        ),
        (
            "black",
            &[("base:silver-nugget", 4), ("base:gold-nugget", 4)],
        ),
    ] {
        let (mut h, forge) = Harness::foundry();
        let mould = h.near(1, 0, -2);
        h.erect(mould, "base:mould-anvil");
        let mut crucible = Some(h.stack("base:crucible", 1));
        for round in 1..=5 {
            h.player(0).inventory.hotbar[0] = crucible.take();
            h.interact(0, forge, HeldSlot::Hotbar(0));
            h.pump(2);
            h.mix(forge, added);
            for _ in 0..5 {
                h.click_with(forge, "base:charcoal", 1);
            }
            h.click_with(forge, "base:torch", 1);
            h.pass(2.4);
            let full = h.grab(forge).expect("a full crucible");
            assert_eq!(full.blend().unwrap().parts().count(), added.len() + 1);
            h.player(0).inventory.hotbar[0] = Some(full);
            h.tilt(0, mould);
            h.pump(25);
            assert_eq!(h.units(mould), 200 * round, "{bronze}");
            assert!(h.deeds().feats.contains(&Feat::Alloy));
            crucible = h.player(0).inventory.hotbar[0].take();
        }
        h.pass(1.25);
        let anvil = h.stack(&format!("base:{bronze}-bronze-anvil"), 1);
        assert_eq!(h.grab(mould), Some(anvil));
        // The mould is used up, so there is room for the anvil itself.
        assert_eq!(h.block(mould), BlockId::AIR);
        // Only an anvil that stands somewhere is good for anything.
        assert!(!h.deeds().feats.contains(&Feat::Anvil));
        h.player(0).inventory.hotbar[0] = Some(anvil);
        h.place(0, mould, HeldSlot::Hotbar(0));
        h.pump(2);
        assert!(h.deeds().feats.contains(&Feat::Anvil));
        let placed = h.content.blocks.def(h.block(mould)).unwrap();
        assert_eq!(placed.anvil(), Some(3), "{bronze}");
    }
}

/// A wrong share makes poor bronze and no deed, and a cold crucible gives the last metal back.
#[test]
fn a_wrong_share_can_be_undone() {
    let (mut h, forge) = Harness::foundry();
    h.click_with(forge, "base:crucible", 1);
    h.crouch(true);
    h.click_with(forge, "base:gold-nugget", 1);
    h.crouch(false);
    assert_eq!(h.click_with(forge, "base:copper-nugget", 19), 0);
    // Whoever stands takes the whole crucible.
    h.crouch(true);
    let copper = h.stack("base:copper-bits", 19);
    assert_eq!(h.grab(forge), Some(copper));
    let gold = h.stack("base:gold-nugget", 1);
    assert_eq!(h.grab(forge), Some(gold));
    let empty = h.stack("base:crucible", 1);
    assert_eq!(h.grab(forge), Some(empty));
    h.crouch(false);
    h.click_with(forge, "base:crucible", 1);
    h.click_with(forge, "base:gold-nugget", 1);
    h.click_with(forge, "base:copper-nugget", 19);
    for _ in 0..4 {
        h.click_with(forge, "base:charcoal", 1);
    }
    h.click_with(forge, "base:torch", 1);
    h.pass(1.6);
    // Nobody reaches into the heat, so crouching takes the crucible as well.
    h.crouch(true);
    let full = h.grab(forge).expect("the crucible");
    h.crouch(false);
    assert_eq!(full.blend().unwrap().units(), 100);
    let mould = h.near(1, 0, -2);
    h.erect(mould, "base:mould-pickaxe");
    h.player(0).inventory.hotbar[0] = Some(full);
    h.tilt(0, mould);
    h.pump(25);
    let metal = h.poured(mould).unwrap().melt.unwrap().metal;
    assert_eq!(metal, h.item("base:poor-bronze-ingot"));
    assert!(!h.deeds().feats.contains(&Feat::Alloy));
}

/// Two seconds of hammering make a worn tool whole. Until then nothing is spent.
#[test]
fn an_anvil_repairs_what_the_hand_holds() {
    let mut h = Harness::yard(1);
    let anvil = h.near(1, 0, -2);
    h.erect(anvil, "base:copper-anvil");
    let worn = ItemStack {
        durability: Some(20),
        ..h.stack("base:copper-pickaxe", 1)
    };
    let hammer = h.stack("base:copper-hammer", 1);
    let bits = h.stack("base:copper-bits", 7);
    let mut player = h.player(0);
    player.inventory.hotbar[0] = Some(worn);
    player.inventory.hotbar[5] = Some(bits);
    player.inventory.offhand = Some(hammer);
    h.hammer_at(anvil, 30);
    h.send(0, HoldUse::Cancel);
    h.pump(3);
    assert_eq!(h.player(0).inventory.hotbar[0], Some(worn));
    assert_eq!(h.owned(0, "base:copper-bits"), 7);
    h.hammer_at(anvil, 45);
    let mended = ItemStack {
        durability: Some(380),
        mends: 1,
        ..worn
    };
    assert_eq!(h.player(0).inventory.hotbar[0], Some(mended));
    assert_eq!(h.owned(0, "base:copper-bits"), 2);
    let hammer = h.player(0).inventory.offhand.unwrap();
    assert_eq!(hammer.durability, Some(399));
    assert!(h.deeds().feats.contains(&Feat::Mend));
    // Two before the first one lets go, and four for the whole work.
    let noises = h.received::<WorldNoise>(0).iter();
    let blows = noises.filter(|it| it.noise == Noise::Hammer).count();
    assert!((5..=8).contains(&blows), "{blows}");
    // Without enough metal nothing happens, however long somebody goes on.
    h.player(0).inventory.hotbar[0] = Some(worn);
    h.hammer_at(anvil, 60);
    assert_eq!(h.player(0).inventory.hotbar[0], Some(worn));
    // In creative mode it takes none, and the hammer stays as it is.
    let mut player = h.player(0);
    player.mode = GameMode::Creative;
    player.inventory.hotbar[5] = Some(bits);
    h.hammer_at(anvil, 45);
    assert_eq!(h.player(0).inventory.hotbar[0], Some(mended));
    assert_eq!(h.owned(0, "base:copper-bits"), 7);
    assert_eq!(h.player(0).inventory.offhand, Some(hammer));
    // The off-hand only holds the hammer, even if the main hand has all that it takes.
    let mut player = h.player(0);
    player.mode = GameMode::Survival;
    player.inventory.hotbar[0] = Some(worn);
    // The hammer needs a repair as well, so that only its place forbids one.
    let hammer = ItemStack {
        durability: Some(300),
        ..hammer
    };
    player.inventory.offhand = Some(hammer);
    let hold = Hold {
        slot: Offhand,
        target: Some(anvil),
    };
    h.send(0, HoldUse::Start(hold));
    h.pump(45);
    let bags = &h.player(0).inventory;
    assert_eq!((bags.hotbar[0], bags.offhand), (Some(worn), Some(hammer)));
    assert_eq!(h.owned(0, "base:copper-bits"), 7);
    // A copper anvil is no goal of this age.
    h.player(0).inventory.hotbar[0] = Some(h.stack("base:copper-anvil", 1));
    let beside = h.near(2, 0, -1);
    h.place(0, beside, HeldSlot::Hotbar(0));
    h.pump(2);
    assert_eq!(h.code(beside), "copper-anvil");
    assert!(!h.deeds().feats.contains(&Feat::Anvil));
}

/// Wood on the body is no metal armor, and nothing counts before somebody puts it on.
#[test]
fn only_metal_on_the_body_counts() {
    let mut h = Harness::yard(1);
    for (code, counts) in [
        ("base:wooden-armor", false),
        ("base:copper-scale-armor", true),
    ] {
        h.in_hand(0, code, 1);
        h.pump(2);
        assert!(!h.deeds().feats.contains(&Feat::Armor), "{code}");
        let action = InventoryAction::Click {
            slot: SlotRef::Hotbar(0),
            button: ClickButton::Left,
            shift: true,
        };
        let seq = u32::from(counts) + 1;
        let chest = None;
        h.send(0, InventoryRequest { seq, action, chest });
        h.pump(2);
        assert!(h.player(0).inventory.garments[2].take().is_some(), "{code}");
        assert_eq!(h.deeds().feats.contains(&Feat::Armor), counts, "{code}");
    }
}

/// What a click means is settled when it happens, whatever the feet do until it arrives.
#[test]
fn a_careful_click_stays_careful() {
    let (mut h, forge) = Harness::foundry();
    h.click_with(forge, "base:crucible", 1);
    for (posture, careful, left) in
        [(Posture::Standing, true, 11), (Posture::Sneaking, false, 0)]
    {
        h.pose(0).posture = posture;
        h.in_hand(0, "base:tin-nugget", 12);
        let click = Interact::builder()
            .pos(forge)
            .slot(HeldSlot::Hotbar(0))
            .expected_item(Some(h.item("base:tin-nugget")))
            .careful(careful)
            .build();
        h.send(0, click);
        h.pump(2);
        let rest = h.player(0).inventory.hotbar[0].take();
        assert_eq!(rest.map_or(0, |it| it.count), left, "{posture:?}");
    }
}

/// Whoever puts the hammer away begins again, even if it is back before the next tick.
#[test]
fn a_repair_needs_the_hammer_all_the_time() {
    let mut h = Harness::yard(1);
    let anvil = h.near(1, 0, -2);
    h.erect(anvil, "base:copper-anvil");
    let worn = ItemStack {
        durability: Some(20),
        ..h.stack("base:copper-pickaxe", 1)
    };
    let hammer = h.stack("base:copper-hammer", 1);
    let bits = h.stack("base:copper-bits", 7);
    let mut player = h.player(0);
    player.inventory.hotbar[0] = Some(worn);
    player.inventory.hotbar[5] = Some(bits);
    player.inventory.offhand = Some(hammer);
    h.hammer_at(anvil, 30);
    for seq in 1..=2 {
        let action = InventoryAction::Swap {
            slot: SlotRef::Hotbar(7),
            with: Offhand,
        };
        let chest = None;
        h.send(0, InventoryRequest { seq, action, chest });
    }
    h.pump(30);
    let bags = &h.player(0).inventory;
    assert_eq!((bags.hotbar[0], bags.offhand), (Some(worn), Some(hammer)));
    assert_eq!(h.owned(0, "base:copper-bits"), 7);
}

/// Taking a tool apart is no accident, but the chisel can break over it.
#[test]
fn scrap_is_no_broken_tool() {
    let mut h = Harness::yard(1);
    let chisel = h.stack("base:copper-chisel", 1);
    for (seq, left, news, bits) in [
        (1, 300, None, 14),
        (2, 1, Some(Wear::Broken(chisel.item)), 28),
    ] {
        let pick = h.stack("base:tin-bronze-pickaxe", 1);
        let mut player = h.player(0);
        player.inventory.craft[0] = Some(ItemStack {
            durability: Some(left),
            ..chisel
        });
        player.inventory.craft[1] = Some(pick);
        let action = InventoryAction::Click {
            slot: SlotRef::CraftOutput,
            button: ClickButton::Left,
            shift: true,
        };
        let seen = h.received::<InventorySnapshot>(0).len();
        let chest = None;
        h.send(0, InventoryRequest { seq, action, chest });
        h.pump(3);
        let snapshots = &h.received::<InventorySnapshot>(0)[seen..];
        let worn = snapshots.iter().find_map(|it| it.worn);
        assert_eq!(worn, news);
        assert_eq!(h.owned(0, "base:tin-bronze-bits"), bits);
    }
}
