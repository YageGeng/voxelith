//! Goals of the handbook: what counts for them, who hears of it, and how long it lasts.
use bevy::prelude::*;
use voxelith_core::{
    BlockPos, ChestSlots, ClickButton, DamageCause, Deeds, Feat, GameMode,
    HeldSlot, InventoryAction, SlotRef,
};
use voxelith_protocol::{
    Interact, InventoryRequest, PlaceBlock, Progress, Respawn,
};
use voxelith_server::PlayerSave;

use super::harness::{Harness, TestWorld};

impl Harness {
    /// Take one item out of the hand and put it into a container beside the player.
    fn store(&mut self, container: &str, food: &str) {
        let pos = BlockPos(self.spawn.floor().as_ivec3() + IVec3::X * 2);
        self.stamp(pos, self.id(container));
        let stack = self.stack(food, 1);
        self.player(0).inventory.hotbar[0] = Some(stack);
        for (seq, chest, action) in [
            (1, None, InventoryAction::OpenChest(pos)),
            (
                2,
                Some(pos),
                InventoryAction::Click {
                    slot: SlotRef::Hotbar(0),
                    button: ClickButton::Left,
                    shift: true,
                },
            ),
            (3, Some(pos), InventoryAction::Close),
        ] {
            self.send(0, InventoryRequest { seq, action, chest });
            self.pump(2);
        }
        let slots = self.layer(pos).chests.get(&pos.local());
        assert_ne!(slots, None);
        assert_ne!(slots, Some(&ChestSlots::default()));
    }

    /// Put a roof over the head of a player at the spawn.
    fn roof(&mut self) {
        let head = self.spawn.floor().as_ivec3() + IVec3::Y * 4;
        self.stamp(BlockPos(head), self.id("base:thatch"));
    }
}

/// What a player gets counts even if it is out of the bag again within the same tick.
#[test]
fn items_count_when_they_go_at_once() {
    let click = |slot| InventoryAction::Click {
        slot,
        button: ClickButton::Left,
        shift: false,
    };
    for throw in [false, true] {
        let mut h = Harness::yard(1);
        let [chest, door] = [IVec3::X * 2, IVec3::NEG_Z * 2]
            .map(|way| BlockPos(h.spawn.floor().as_ivec3() + way));
        h.stamp(chest, h.id("base:chest"));
        let gift = h.stack("base:door", 1);
        let mut slots = ChestSlots::default();
        slots.0[0] = Some(gift);
        h.layer_mut(chest).chests.insert(chest.local(), slots);
        let ask = |h: &mut Harness, seq, action, chest| {
            h.send(0, InventoryRequest { seq, action, chest });
        };
        ask(&mut h, 1, InventoryAction::OpenChest(chest), None);
        h.pump(2);
        ask(&mut h, 2, click(SlotRef::Chest(0)), Some(chest));
        if throw {
            let action = InventoryAction::DropCursor { all: true };
            ask(&mut h, 3, action, Some(chest));
        } else {
            ask(&mut h, 3, click(SlotRef::Hotbar(0)), Some(chest));
            ask(&mut h, 4, InventoryAction::Close, Some(chest));
            // Only the client knows by now what is in the hand.
            let request = PlaceBlock::builder()
                .pos(door)
                .face(voxelith_core::Face::Up)
                .slot(HeldSlot::Hotbar(0))
                .expected_item(Some(gift.item))
                .build();
            h.send(0, request);
        }
        let news = h.received::<Progress>(0).len();
        h.pump(3);
        assert_eq!(h.code(door) == "door", !throw);
        assert!(h.deeds().items.contains("base:door"), "throw={throw}");
        // However often the server looks, the news go out once.
        assert_eq!(h.received::<Progress>(0).len(), news + 1);
    }
}

/// Food from a rack counts even if it is back on it within the same tick.
#[test]
fn rack_food_counts_when_it_goes_back_at_once() {
    let (mut h, pos) = Harness::pit_scene(false, 1., true);
    let rack = h.pit(pos).1;
    let slot = HeldSlot::Hotbar(0);
    let item = rack.expect("raw food").stack.item;
    for expected_item in [None, Some(item)] {
        let click = Interact::builder()
            .pos(pos)
            .slot(slot)
            .expected_item(expected_item)
            .build();
        h.send(0, click);
    }
    h.pump(3);
    assert_eq!(h.pit(pos).1.map(|rack| rack.stack), rack.map(|r| r.stack));
    assert_eq!(h.player(0).inventory.held(slot), None);
    let code = &h.content.items.def(item).expect("known food").code;
    assert!(h.deeds().items.contains(code));
}

/// Every new kind of item counts once, and only in survival mode.
#[test]
fn items_count_from_the_first_one() {
    let mut h = Harness::playing(1);
    assert_eq!(h.received::<Progress>(0), [Progress::default()]);
    h.player(0).mode = GameMode::Creative;
    h.in_hand(0, "base:stone-axe", 1);
    h.refresh();
    assert_eq!(h.deeds(), Deeds::default());
    h.player(0).mode = GameMode::Survival;
    h.in_hand(0, "base:stone-knife", 1);
    h.refresh();
    // The same kind again is no news.
    h.in_hand(0, "base:stone-knife", 2);
    h.refresh();
    let items = ["base:stone-knife".to_owned()].into();
    let feats = default();
    assert_eq!(h.deeds(), Deeds { items, feats });
    assert_eq!(h.received::<Progress>(0).len(), 2);
}

/// Whoever lights a fire has done it, also if the rain puts it out later.
#[test]
fn lighting_a_fire_counts() {
    let (mut h, pit) = Harness::pit_scene(false, 5., false);
    h.in_hand(0, "base:torch", 1);
    h.interact(0, pit, HeldSlot::Hotbar(0));
    h.pump(2);
    assert_eq!(h.deeds().feats, [Feat::Fire].into());
}

/// A kiln burns as well, but the first fire is the one in the pit.
#[test]
fn firing_a_kiln_is_no_first_fire() {
    let mut h = Harness::yard(1);
    let pos = BlockPos(h.plot().0 - 2 * IVec3::Y);
    let raw = "base:storage-vessel-raw";
    h.dig_in(pos, raw);
    let ready = h.holding("base:kiln-logs", Some(raw));
    h.set(pos, ready);
    h.in_hand(0, "base:torch", 1);
    h.interact(0, pos, HeldSlot::Hotbar(0));
    h.pump(2);
    assert_eq!(h.block(pos), h.id("base:kiln-lit"));
    assert_eq!(h.deeds().feats, default());
}

/// A roof counts from the evening on, and only with a player below it.
#[test]
fn a_roof_counts_after_dark() {
    let mut noon = Harness::evening(1, Harness::START + 6.);
    noon.roof();
    let mut night = Harness::evening(1, Harness::START + 14.);
    // Several game minutes, which take less than half a second each.
    noon.pump(40);
    night.pump(40);
    assert_eq!(noon.deeds().feats, default());
    assert_eq!(night.deeds().feats, default());
    night.roof();
    night.pump(40);
    assert_eq!(night.deeds().feats, [Feat::Roof].into());
}

/// The night has to be over. Getting up before that is only a nap.
#[test]
fn sleeping_until_the_morning_counts() {
    let mut h = Harness::evening(1, Harness::START + 17.);
    let bed = h.make_bed();
    h.lie_down(0, bed);
    h.lie_down(0, bed);
    h.pump(10);
    assert_eq!(h.deeds().feats, default());
    h.lie_down(0, bed);
    h.pump(150);
    assert_eq!(h.deeds().feats, [Feat::Sleep].into());
}

/// Only food counts, and only where it keeps longer.
#[test]
fn storing_food_counts() {
    let mut h = Harness::yard_in(TestWorld::new(), 1);
    h.store("base:chest", "base:blueberry");
    h.store("base:storage-vessel", "base:stick");
    assert_eq!(h.deeds().feats, default());
    h.store("base:storage-vessel", "base:blueberry");
    assert_eq!(h.deeds().feats, [Feat::Preserve].into());
    // The same place with walls takes any container, and its door may stand open or not.
    let center = h.spawn.floor().as_ivec3() + IVec3::new(3, 1, 0);
    for look in ["door-west", "door-open-west"] {
        let mut h = Harness::yard_in(TestWorld::new(), 1);
        h.walls(BlockPos(center), 1, "base:mud-bricks");
        let door = BlockPos(h.spawn.floor().as_ivec3() + IVec3::X);
        h.stamp(door, h.id("base:door-west"));
        h.stamp(BlockPos(door.0 + IVec3::Y), h.id("base:door-upper-west"));
        if h.code(door) != look {
            h.interact(0, door, HeldSlot::Hotbar(0));
            h.pump(2);
        }
        assert_eq!(h.code(door), look);
        h.store("base:chest", "base:stick");
        assert_eq!(h.deeds().feats, default(), "{look}");
        h.store("base:chest", "base:blueberry");
        assert_eq!(h.deeds().feats, [Feat::Cellar].into(), "{look}");
    }
    // Whoever puts a full basket down has stored what is in it.
    let mut h = Harness::yard_in(TestWorld::new(), 1);
    h.walls(BlockPos(center), 1, "base:mud-bricks");
    h.pack_basket(0);
    let floor = BlockPos(h.spawn.floor().as_ivec3() + IVec3::X * 2);
    h.place(0, floor, HeldSlot::Basket);
    h.pump(2);
    assert_eq!(h.block(floor), h.id("base:basket"));
    assert_eq!(h.deeds().feats, [Feat::Cellar].into());
    // One piece of food in exchange for another is stored all the same.
    let mut h = Harness::yard_in(TestWorld::new(), 1);
    h.store("base:storage-vessel", "base:stick");
    let pos = BlockPos(h.spawn.floor().as_ivec3() + IVec3::X * 2);
    let [grain, carrot] =
        ["base:grain", "base:carrot"].map(|it| h.stack(it, 1));
    let mut slots = ChestSlots::default();
    slots.0[0] = Some(carrot);
    h.layer_mut(pos).chests.insert(pos.local(), slots);
    h.player(0).inventory.cursor = Some(grain);
    for (seq, chest, action) in [
        (11, None, InventoryAction::OpenChest(pos)),
        (
            12,
            Some(pos),
            InventoryAction::Click {
                slot: SlotRef::Chest(0),
                button: ClickButton::Left,
                shift: false,
            },
        ),
    ] {
        h.send(0, InventoryRequest { seq, action, chest });
        h.pump(2);
    }
    assert_eq!(h.player(0).inventory.cursor, Some(carrot));
    assert_eq!(h.deeds().feats, [Feat::Preserve].into());
}

/// Half a set of clothes is not enough, and any two that go together are.
#[test]
fn getting_dressed_counts() {
    let mut h = Harness::yard(1);
    for (seq, code) in [(1, "base:reed-coat"), (2, "base:flax-trousers")] {
        assert_eq!(h.deeds().feats, default());
        h.in_hand(0, code, 1);
        let action = InventoryAction::Click {
            slot: SlotRef::Hotbar(0),
            button: ClickButton::Left,
            shift: true,
        };
        let chest = None;
        h.send(0, InventoryRequest { seq, action, chest });
        h.pump(2);
    }
    assert_eq!(h.deeds().feats, [Feat::Dress].into());
}

/// Deeds outlast death and the end of a session, and come back on arrival.
#[test]
fn deeds_are_kept_for_good() {
    let mut h = Harness::yard_in(TestWorld::new(), 1);
    h.store("base:storage-vessel", "base:blueberry");
    let done = h.deeds();
    assert!(done.items.contains("base:blueberry"));
    h.survival().vitals.dead = Some(DamageCause::Fall);
    h.send(0, Respawn);
    h.pump(3);
    assert_eq!(h.survival().vitals.dead, None);
    assert_eq!(h.deeds(), done);
    let mut h = h.restart();
    // One message on arrival, although nothing is new.
    assert_eq!(h.received::<Progress>(0), [Progress(done.clone())]);
    h.in_hand(0, "base:blueberry", 1);
    h.refresh();
    assert_eq!(h.received::<Progress>(0).len(), 1);
    // A save without the record is damaged, not old.
    h.clients.clear();
    h.pump_until(|h| h.save.player_path("Player0").is_file(), 300);
    let data = std::fs::read(h.save.player_path("Player0")).unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&data).unwrap();
    let saved: PlayerSave = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(saved.deeds, done);
    json.as_object_mut().unwrap().remove("deeds");
    serde_json::from_value::<PlayerSave>(json).unwrap_err();
}

/// Only coal out of the rock counts, not the loose stones above it, nor what a trader sells.
#[test]
fn coal_has_to_come_out_of_the_rock() {
    let mut h = Harness::yard(1);
    let pos = BlockPos(h.spawn.floor().as_ivec3() + 2 * IVec3::X);
    let coal = h.stack("base:coal", 4);
    h.player(0).inventory.hotbar[1] = Some(coal);
    for (code, counts) in [
        ("base:ore-stones-coal", false),
        ("base:ore-lignite-poor-sandstone", true),
    ] {
        h.in_hand(0, "base:tin-bronze-pickaxe", 1);
        h.put_up(pos, code);
        h.pump(2);
        h.break_down(pos);
        assert_eq!(h.deeds().feats.contains(&Feat::Coal), counts, "{code}");
    }
}
