//! Small plants of the land: picking them, planting them again and keeping them in pots.
use bevy::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, CellState, GameMode,
    HeldSlot::{self, Hotbar, Offhand},
};
use voxelith_protocol::{
    BlockChanged, DroppedItem, InventorySnapshot, MiningTarget,
};

use super::harness::Harness;

impl Harness {
    const POTTED: [&str; 7] = [
        "base:fern",
        "base:flower-cornflower",
        "base:flower-daisy",
        "base:flower-dandelion",
        "base:flower-heather",
        "base:flower-orchid",
        "base:flower-poppy",
    ];

    /// Stand a pot on granite, with a plant or without one.
    fn pot(&mut self, plant: Option<&str>) -> BlockPos {
        let pos = self.plot();
        self.stamp(BlockPos(pos.0 - IVec3::Y), self.id("base:granite"));
        self.stamp(pos, self.holding("base:flowerpot", plant));
        pos
    }

    /// Remove every item that lies around.
    pub(super) fn clear_ground(&mut self) {
        let world = self.server.world_mut();
        let mut items = world.query_filtered::<Entity, With<DroppedItem>>();
        let items: Vec<_> = items.iter(world).collect();
        for item in items {
            world.despawn(item);
        }
    }

    /// Mine one cell to the end and list everything that came out of the world.
    fn uproot(&mut self, target: BlockPos) -> Vec<(String, u16)> {
        let before = self.drops().len();
        let old = self.cell(target);
        self.send(0, MiningTarget(Some(target)));
        self.pump_until(|h| h.cell(target) != old, 300);
        self.send(0, MiningTarget(None));
        self.pump(3);
        let mut found: Vec<_> = self
            .spilled()
            .split_off(before)
            .into_iter()
            .map(|(code, count)| (code.to_owned(), count))
            .collect();
        found.sort_unstable();
        found
    }
}

/// Every small plant fits into the pot from either hand, and only survival costs one.
#[test]
fn pots_take_seven_plants() {
    let mut h = Harness::playing(1);
    for (mode, left) in [(GameMode::Survival, 2), (GameMode::Creative, 3)] {
        h.player(0).mode = mode;
        for code in Harness::POTTED {
            for slot in [Hotbar(0), Offhand] {
                let pos = h.pot(None);
                let stack = Some(h.stack(code, 3));
                let mut player = h.player(0);
                player.inventory.hotbar[0] = stack.filter(|_| slot != Offhand);
                player.inventory.offhand = stack.filter(|_| slot == Offhand);
                h.interact(0, pos, slot);
                h.pump(2);
                let cell = h.holding("base:flowerpot", Some(code));
                assert_eq!(h.cell(pos), cell, "{code} {slot:?}");
                let edits = h.received::<BlockChanged>(0);
                assert_eq!(edits.last(), Some(&BlockChanged { pos, cell }));
                let held = h.player(0).inventory.held(slot).copied();
                assert_eq!(held.unwrap().count, left, "{code} {mode:?}");
                if mode == GameMode::Survival {
                    let reply = h.received::<InventorySnapshot>(0).last();
                    let known = reply.unwrap().inventory.held(slot);
                    assert_eq!(known, held.as_ref());
                }
            }
        }
    }
    assert!(h.drops().is_empty());
}

/// Nothing else fits, and the first plant keeps its place.
#[test]
fn pots_refuse_everything_else() {
    let mut h = Harness::playing(1);
    let pos = h.pot(None);
    for code in [
        "base:bolete",
        "base:berry-bush-blueberry",
        "base:coral-table",
        "base:seashell-conch",
        "base:granite",
        "base:flowerpot",
        "base:dry-grass",
    ] {
        let held = h.in_hand(0, code, 2);
        h.interact(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!(h.cell(pos), h.holding("base:flowerpot", None), "{code}");
        assert_eq!(h.player(0).inventory.hotbar[0], Some(held));
    }
    let pos = h.pot(Some("base:fern"));
    for code in ["base:fern", "base:flower-poppy"] {
        let held = h.in_hand(0, code, 2);
        h.interact(0, pos, Hotbar(0));
        h.pump(2);
        let cell = h.holding("base:flowerpot", Some("base:fern"));
        assert_eq!(h.cell(pos), cell);
        assert_eq!(h.player(0).inventory.hotbar[0], Some(held));
    }
    // An empty stack is no flower, whoever holds it.
    let pos = h.pot(None);
    for mode in [GameMode::Survival, GameMode::Creative] {
        let mut player = h.player(0);
        player.mode = mode;
        player.inventory.hotbar[0].as_mut().unwrap().count = 0;
        h.interact(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!(h.cell(pos), h.holding("base:flowerpot", None), "{mode:?}");
    }
    h.player(0).mode = GameMode::Survival;
    // The raw pot has no soil yet.
    let raw = h.id("base:flowerpot-raw");
    h.stamp(pos, raw);
    let held = h.in_hand(0, "base:flower-poppy", 2);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.cell(pos), raw.into());
    assert_eq!(h.player(0).inventory.hotbar[0], Some(held));
    // Two clicks in one tick plant only one flower.
    let pos = h.pot(None);
    h.in_hand(0, "base:flower-daisy", 5);
    h.interact(0, pos, Hotbar(0));
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.owned(0, "base:flower-daisy"), 4);
}

/// A planted pot outlives the memory of the server.
#[test]
fn planted_pots_survive_a_reload() {
    let mut h = Harness::playing(1);
    let pos = h.pot(None);
    // The plot can lie in a layer that the restart does not wait for.
    let near = BlockPos(Harness::target(h.spawn).0);
    h.stamp(BlockPos(near.0 - IVec3::Y), h.id("base:granite"));
    let empty = h.holding("base:flowerpot", None);
    h.stamp(near, empty);
    for pos in [pos, near] {
        h.in_hand(0, "base:flower-orchid", 1);
        h.interact(0, pos, Hotbar(0));
        h.pump(2);
    }
    let cell = h.holding("base:flowerpot", Some("base:flower-orchid"));
    assert_eq!((h.cell(pos), h.cell(near)), (cell, cell));
    let h = h.restart();
    assert_eq!(h.cell(near), cell);
}

/// The pot and its plant come out once each, also when the ground gives way.
#[test]
fn lost_pots_return_their_plant() {
    let mut h = Harness::playing(1);
    let pot = || ("base:flowerpot".to_owned(), 1);
    for plant in Harness::POTTED {
        let both = [(plant.to_owned(), 1), pot()];
        let pos = h.pot(Some(plant));
        assert_eq!(h.uproot(pos), both, "{plant}");
        assert_eq!(h.cell(pos), BlockId::AIR.into());
        let pos = h.pot(Some(plant));
        // Creative mining suppresses only what the target itself is worth.
        h.player(0).mode = GameMode::Creative;
        assert_eq!(h.uproot(BlockPos(pos.0 - IVec3::Y)), both, "{plant}");
        assert_eq!(h.cell(pos), BlockId::AIR.into());
        let pos = h.pot(Some(plant));
        assert_eq!(h.uproot(pos), []);
        assert_eq!(h.cell(pos), BlockId::AIR.into());
        h.player(0).mode = GameMode::Survival;
    }
    let pos = h.pot(None);
    assert_eq!(h.uproot(pos), [pot()]);
}

/// A command that replaces a pot spares its plant, like the contents of a chest.
#[test]
fn replaced_pots_release_their_plant() {
    let mut h = Harness::playing(1);
    for (block, inner, lost) in [
        ("core:air", None, true),
        ("base:granite", None, true),
        ("base:flowerpot", None, true),
        ("base:flowerpot", Some("base:fern"), true),
        ("base:flowerpot", Some("base:flower-poppy"), false),
    ] {
        let pos = h.pot(Some("base:flower-poppy"));
        let before = h.drops().len();
        let cell = h.holding(block, inner);
        // Flowers from the round before would merge with the new one.
        h.clear_ground();
        h.set(pos, cell);
        assert_eq!(h.cell(pos), cell);
        let expected = [("base:flower-poppy", 1)];
        let expected = if lost { &expected[..] } else { &[] };
        assert_eq!(&h.spilled()[before..], expected, "{block} {inner:?}");
        // The flower itself has to lie clear of the block that took its place.
        let ground = h.ground_items();
        assert_eq!(ground.len(), expected.len(), "{block} {inner:?}");
        let solid = block != "core:air";
        for (at, ..) in ground {
            let inside = BlockPos(at.floor().as_ivec3()) == pos;
            assert_eq!(inside, !solid, "{block} {inner:?}: {at}");
        }
    }
    // An empty pot is only a block, and nobody pays for that.
    let pos = h.pot(None);
    let before = h.drops().len();
    let air = h.holding("core:air", None);
    h.set(pos, air);
    assert_eq!(h.drops().len(), before);
}

/// Bare hands pick each plant, which grows again wherever it is put on the ground.
#[test]
fn picked_plants_can_be_planted_again() {
    let mut h = Harness::playing(1);
    let pos = h.plot();
    let soil = h.id("base:soil-medium");
    let above = BlockPos(pos.0 + IVec3::Y);
    for code in Harness::POTTED {
        // The granite pushes old drops aside, to where the player would collect them.
        h.clear_ground();
        h.stamp(BlockPos(pos.0 - IVec3::Y), soil);
        h.stamp(pos, h.id(code));
        h.player(0).inventory.hotbar[0] = None;
        let own = [(code.to_owned(), 1)];
        assert_eq!(h.uproot(pos), own, "{code}");
        assert_eq!(h.block(pos), BlockId::AIR);
        h.in_hand(0, code, 1);
        h.place(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!(h.cell(pos), CellState::from(h.id(code)));
        assert_eq!(h.player(0).inventory.hotbar[0], None);
        // Another block pushes the plant out, on top of itself.
        let before = h.drops().len();
        let granite = h.id("base:granite");
        let slot: HeldSlot = h.equip(0, granite);
        h.place(0, pos, slot);
        h.pump(2);
        assert_eq!(h.block(pos), granite);
        let [drop] = &h.drops()[before..] else {
            panic!("one {code}");
        };
        assert_eq!((drop.stack.item, drop.stack.count), (h.item(code), 1));
        assert_eq!(drop.pos.floor().as_ivec3(), above.0);
    }
}
