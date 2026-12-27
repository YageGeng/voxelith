use bevy::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, FireState, GameMode,
    HeldSlot::{Hotbar, Offhand},
};
use voxelith_protocol::{
    Hold, HoldUse, Interact, InventorySnapshot, MiningTarget, PlayerPose,
};

use super::harness::Harness;

impl Harness {
    /// Seed a real placed pit before both clients submit actions in the same frame.
    fn shared_pit(hours: f32) -> (Self, BlockPos) {
        let mut h = Self::playing(2);
        let pos = BlockPos(Self::target(h.spawn).0 + IVec3::X * 2);
        h.stamp(BlockPos(pos.0 - IVec3::Y), h.id("base:planks"));
        h.stamp(pos, BlockId::AIR);
        h.in_hand(0, "base:fire-pit", 1);
        h.place(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!(h.pit(pos), (0., None));
        h.set_pit(pos, h.raw_pit(hours));
        (h, pos)
    }

    /// Start the targeted action on the first hotbar slot.
    pub(super) fn drill(&mut self, pos: BlockPos) {
        self.send(
            0,
            HoldUse::Start(Hold {
                slot: Hotbar(0),
                target: Some(pos),
            }),
        );
    }
}

/// Fuel, drill wear, torch inputs and whole rack batches all come from the named hand.
#[test]
fn offhand_feeds_lights_and_ignites_the_pit() {
    let (mut h, pos) = Harness::pit_scene(false, 0., false);
    let main = h.in_hand(0, "base:stone-axe", 1);
    let [log, drill, stick, torch, mushrooms] = [
        ("base:log-oak", 1),
        ("base:bow-drill", 1),
        ("base:stick", 2),
        ("base:torch", 1),
        ("base:bolete", 6),
    ]
    .map(|(code, count)| h.stack(code, count));
    let slot = Offhand;
    h.player(0).inventory.offhand = Some(log);
    h.interact(0, pos, slot);
    h.pump(2);
    assert_eq!(h.pit(pos), (3., None));
    assert_eq!(h.player(0).inventory.offhand, None);

    let ignite = HoldUse::Start(Hold {
        slot,
        target: Some(pos),
    });
    h.player(0).inventory.offhand = Some(drill);
    h.send(0, ignite);
    h.pump(30);
    // Removing and restoring the drill must end this attempt permanently.
    h.player(0).inventory.offhand = Some(stick);
    h.pump(1);
    h.player(0).inventory.offhand = Some(drill);
    h.pump(61);
    assert_eq!(h.block(pos), h.id("base:fire-pit"));
    assert_eq!(h.player(0).inventory.offhand, Some(drill));
    h.send(0, ignite);
    h.pump(30);
    h.player(0).inventory.selected = 1;
    h.pump(31);
    assert_eq!(h.block(pos), h.id("base:fire-pit-lit"));
    assert_eq!(h.player(0).inventory.offhand.unwrap().durability, Some(9));

    h.player(0).inventory.selected = 0;
    h.player(0).inventory.offhand = Some(stick);
    h.interact(0, pos, slot);
    h.pump(2);
    assert_eq!(h.player(0).inventory.offhand.unwrap().count, 1);
    assert_eq!(h.player(0).inventory.hotbar[1], Some(torch));
    h.player(0).inventory.offhand = Some(mushrooms);
    h.interact(0, pos, slot);
    h.pump(2);
    assert_eq!(h.pit(pos).1.unwrap().stack.count, 4);
    assert_eq!(h.player(0).inventory.offhand.unwrap().count, 2);
    assert_eq!(h.player(0).inventory.hotbar[0], Some(main));
}

/// Only the selected slot and a filled off-hand count, whatever else a client names.
#[test]
fn forged_hand_is_rejected() {
    let (mut h, pos) = Harness::pit_scene(false, 1., true);
    let before = h.pit(pos);
    let log = h.in_hand(0, "base:log-oak", 1);
    let drill = h.stack("base:bow-drill", 1);
    let mut player = h.player(0);
    player.inventory.hotbar[1] = Some(log);
    player.inventory.hotbar[2] = Some(drill);
    player.inventory.selected = 3;
    let inventory = player.inventory.clone();
    for slot in [Hotbar(0), Hotbar(1), Hotbar(u8::MAX), Offhand] {
        h.interact(0, pos, slot);
    }
    for slot in [Hotbar(2), Hotbar(u8::MAX)] {
        h.send(
            0,
            HoldUse::Start(Hold {
                slot,
                target: Some(pos),
            }),
        );
        h.pump(1 + Harness::ticks(FireState::IGNITE_DURATION));
    }
    assert_eq!(h.pit(pos), before);
    assert_eq!(h.block(pos), h.id("base:fire-pit"));
    assert_eq!(h.player(0).inventory, inventory);
}

/// A whole log must fit, even if the pit has room for another plank.
#[test]
fn add_fuel_until_cap() {
    let (mut h, pos) = Harness::pit_scene(false, 10., false);
    for (code, hours, count) in [
        ("base:stick", 10., 2),
        ("base:log-oak", 10., 2),
        ("base:planks", 11., 1),
        ("base:log-birch", 11., 2),
        ("base:planks", 12., 1),
        ("base:planks", 12., 2),
    ] {
        h.in_hand(0, code, 2);
        h.interact(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!(h.pit(pos), (hours, None));
        assert_eq!(h.player(0).inventory.hotbar[0].unwrap().count, count);
    }
    assert!(h.layer(pos).dirty);
    let (mut h, pos) = Harness::pit_scene(false, 9., false);
    h.in_hand(0, "base:log-pine", 1);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.pit(pos), (12., None));
    assert!(h.player(0).inventory.hotbar[0].is_none());
}

/// At eleven hours only one plank fits. At eleven and a half neither fits.
#[test]
fn fuel_cap_applies_per_action() {
    for (hours, final_hours, remaining) in [(11., 12., 1), (11.5, 11.5, 2)] {
        let (mut h, pos) = Harness::shared_pit(hours);
        for player in 0..2 {
            h.in_hand(player, "base:planks", 1);
            h.interact(player, pos, Hotbar(0));
        }
        h.pump(2);
        assert_eq!(h.pit(pos).0.to_bits(), f32::to_bits(final_hours));
        assert_eq!(
            (0..2)
                .filter(|&i| h.player(i).inventory.hotbar[0].is_some())
                .count(),
            remaining
        );
    }
}

/// Both torch inputs consume a single unit and overflow at the player's feet.
#[test]
fn light_torch_from_lit_pit() {
    for code in ["base:stick", "base:torch-out"] {
        let (mut h, pos) = Harness::pit_scene(false, 1., false);
        let stack = h.in_hand(0, code, 2);
        h.interact(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!(h.player(0).inventory.hotbar[0], Some(stack));
        assert!(h.drops().is_empty());

        let (mut h, pos) = Harness::pit_scene(true, 1., false);
        let torch = h.stack("base:torch", 1);
        h.in_hand(0, code, 2);
        h.interact(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!(h.player(0).inventory.hotbar[0].unwrap().count, 1);
        assert_eq!(h.player(0).inventory.hotbar[1], Some(torch));
        assert!(h.drops().is_empty());

        let filler = h.in_hand(0, "base:planks", 64);
        h.player(0).inventory.hotbar.fill(Some(filler));
        h.player(0).inventory.backpack.fill(Some(filler));
        h.in_hand(0, code, 2);
        h.interact(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!(h.player(0).inventory.hotbar[0].unwrap().count, 1);
        assert_eq!(h.drops().len(), 1);
        assert_eq!(h.drops()[0].stack, torch);
        assert_eq!(h.drops()[0].pos, h.spawn);
    }
}

/// A torch in either hand sets a fueled pit on fire at once, and is not used up. A drill
/// takes rubbing, whatever a client sends.
#[test]
fn one_click_of_a_torch_lights_a_fueled_pit() {
    for (code, count, fuel, block) in [
        ("base:torch", 2, 0., "base:fire-pit"),
        ("base:torch", 2, 1., "base:fire-pit-lit"),
        ("base:bow-drill", 1, 1., "base:fire-pit"),
    ] {
        for slot in [Hotbar(0), Offhand] {
            let (mut h, pos) = Harness::pit_scene(false, fuel, true);
            let held = h.stack(code, count);
            let mut player = h.player(0);
            match slot {
                Hotbar(_) => player.inventory.hotbar[0] = Some(held),
                _ => player.inventory.offhand = Some(held),
            }
            let inventory = player.inventory.clone();
            // The second click finds the pit burning and changes nothing.
            for _ in 0..2 {
                h.interact(0, pos, slot);
                h.pump(2);
                assert_eq!(h.block(pos), h.id(block), "{code} in {slot:?}");
            }
            let (left, rack) = h.pit(pos);
            assert!(left <= fuel && left > fuel - 0.01, "{left}");
            assert_eq!(rack.unwrap().stack.count, 3);
            assert_eq!(h.player(0).inventory, inventory);
        }
    }
}

/// A rack accepts only compatible raw food and merges only the transferred units.
#[test]
fn rack_put_and_take() {
    let (mut h, pos) = Harness::pit_scene(false, 1., false);
    h.in_hand(0, "base:bolete", 6);
    h.interact(0, pos, Hotbar(0));
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    let batch = h.pit(pos).1.unwrap();
    assert_eq!(batch.stack.count, 4);
    assert_eq!(h.player(0).inventory.hotbar[0].unwrap().count, 2);
    h.player(0).inventory.hotbar[0] = None;
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.pit(pos).1, None);
    assert_eq!(h.player(0).inventory.hotbar[0], Some(batch.stack));

    let (mut h, pos) = Harness::pit_scene(false, 1., true);
    let roasted = h.in_hand(0, "base:roasted-bolete", 1);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.player(0).inventory.hotbar[0], Some(roasted));
    assert_eq!(h.pit(pos).1.unwrap().stack.count, 3);
    h.in_hand(0, "base:bolete", 1);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    let batch = h.pit(pos).1.unwrap();
    assert_eq!((batch.stack.count, batch.stack.spoil), (4, Some(12)));
    assert!(h.player(0).inventory.hotbar[0].is_none());
}

/// A stale empty-hand click needs its own correction even without a simultaneous swap.
#[test]
fn stale_rack_click_corrects_the_hand_and_accepts_aged_food() {
    let (mut h, pos) = Harness::pit_scene(false, 1., false);
    let slot = Hotbar(0);
    let mut food = h.in_hand(0, "base:bolete", 2);
    let replies = h.received::<InventorySnapshot>(0).len();
    h.send(
        0,
        Interact {
            pos,
            slot,
            expected_item: None,
        },
    );
    h.pump(2);
    assert_eq!(h.pit(pos), (1., None));
    let snapshots = h.received::<InventorySnapshot>(0);
    assert_eq!(snapshots.len(), replies + 1);
    assert_eq!(snapshots[replies].inventory.hotbar[0], Some(food));

    // A pickup and a spoilage tick after this click must not invalidate the same item.
    h.interact(0, pos, slot);
    food.count = 3;
    food.spoil = Some(17);
    h.player(0).inventory.hotbar[0] = Some(food);
    h.pump(2);
    assert_eq!(h.pit(pos).1.unwrap().stack, food);
    assert_eq!(h.player(0).inventory.hotbar[0], None);
}

/// Immediate mutation must prevent duplicate payouts across sessions.
#[test]
fn two_players_take_rack_once() {
    let (mut h, pos) = Harness::shared_pit(1.);
    let stack = h.pit(pos).1.unwrap().stack;
    for player in 0..2 {
        h.interact(player, pos, Hotbar(0));
    }
    h.pump(2);
    assert!(h.pit(pos).1.is_none());
    assert_eq!(
        (0..2)
            .filter_map(|i| h.player(i).inventory.hotbar[0])
            .collect::<Vec<_>>(),
        [stack]
    );
    assert!(h.drops().is_empty());
}

/// The transport frame is extra. Retransmission must preserve elapsed time.
#[test]
fn ignite_after_three_seconds() {
    let (mut h, pos) = Harness::pit_scene(false, 1., true);
    let pit = h.pit(pos);
    let drill = h.in_hand(0, "base:bow-drill", 1);
    h.drill(pos);
    h.pump(30);
    h.drill(pos);
    h.pump(29);
    assert_eq!(h.block(pos), h.id("base:fire-pit"));
    assert_eq!(h.player(0).inventory.hotbar[0], Some(drill));
    h.pump(2);
    assert_eq!(h.block(pos), h.id("base:fire-pit-lit"));
    assert_eq!(h.pit(pos), pit);
    h.pump(60);
    assert_eq!(h.player(0).inventory.hotbar[0].unwrap().durability, Some(9));
}

/// Restoring the old conditions after a single invalid tick must not resume ignition.
#[test]
fn ignite_interrupts() {
    for cause in [
        "slot", "reach", "mined", "fuel", "release", "target", "wear",
    ] {
        let (mut h, pos) = Harness::pit_scene(false, 1., false);
        let drill = h.in_hand(0, "base:bow-drill", 1);
        h.drill(pos);
        h.pump(30);
        match cause {
            "slot" => h.player(0).inventory.selected = 1,
            "reach" => {
                let world = h.server.world_mut();
                world
                    .query::<&mut PlayerPose>()
                    .single_mut(world)
                    .unwrap()
                    .position
                    .x += 12.;
            },
            "mined" => {
                h.player(0).mode = GameMode::Creative;
                h.send(0, MiningTarget(Some(pos)));
            },
            "fuel" => h.set_pit(
                pos,
                FireState::Pit {
                    ash: 0.,
                    fuel_hours: 0.,
                    top: None,
                },
            ),
            "release" => h.send(0, HoldUse::Release),
            "target" => h.drill(BlockPos(pos.0 + IVec3::Y)),
            "wear" => {
                h.player(0).inventory.hotbar[0].as_mut().unwrap().durability =
                    Some(8)
            },
            _ => unreachable!(),
        }
        h.pump(3);
        h.player(0).inventory.selected = 0;
        h.player(0).inventory.hotbar[0] = Some(drill);
        let world = h.server.world_mut();
        world
            .query::<&mut PlayerPose>()
            .single_mut(world)
            .unwrap()
            .position = h.spawn;
        if cause == "fuel" {
            h.set_pit(
                pos,
                FireState::Pit {
                    ash: 0.,
                    fuel_hours: 1.,
                    top: None,
                },
            );
        }
        h.pump(65);
        let expected = if cause == "mined" {
            BlockId::AIR
        } else {
            h.id("base:fire-pit")
        };
        assert_eq!(h.block(pos), expected, "{cause}");
        assert_eq!(h.player(0).inventory.hotbar[0], Some(drill), "{cause}");
    }
}

/// Successful creative ignition must leave the entire selected stack intact.
#[test]
fn creative_ignition_preserves_drill() {
    let (mut h, pos) = Harness::pit_scene(false, 1., false);
    h.player(0).mode = GameMode::Creative;
    let drill = h.in_hand(0, "base:bow-drill", 1);
    h.drill(pos);
    h.pump(1 + Harness::ticks(FireState::IGNITE_DURATION));
    assert_eq!(h.block(pos), h.id("base:fire-pit-lit"));
    assert_eq!(h.player(0).inventory.hotbar[0], Some(drill));
}

/// The final point of wear pays for a successful transition before removing the drill.
#[test]
fn bow_drill_last_use_breaks_after_lighting() {
    let (mut h, pos) = Harness::pit_scene(false, 1., false);
    h.in_hand(0, "base:bow-drill", 1);
    h.player(0).inventory.hotbar[0].as_mut().unwrap().durability = Some(1);
    h.drill(pos);
    h.pump(1 + Harness::ticks(FireState::IGNITE_DURATION));
    assert_eq!(h.block(pos), h.id("base:fire-pit-lit"));
    assert!(h.player(0).inventory.hotbar[0].is_none());
}

/// Attachment rejection must leave both the destination and the item untouched.
#[test]
fn support_blocks_reject_fluid_and_partial_tops() {
    let mut h = Harness::playing(1);
    let pos = BlockPos(Harness::target(h.spawn).0 + IVec3::X * 2);
    for code in ["base:torch", "base:fire-pit"] {
        let item = h.in_hand(0, code, 1);
        for (floor, cell) in [
            ("base:granite", "base:water-fresh"),
            ("base:granite", "base:water-salt"),
            ("base:slab-planks", "core:air"),
            ("base:loose-stones", "core:air"),
            ("core:air", "core:air"),
        ] {
            let current = h.id(cell);
            h.stamp(pos, current);
            h.stamp(BlockPos(pos.0 - IVec3::Y), h.id(floor));
            h.place(0, pos, Hotbar(0));
            h.pump(2);
            assert_eq!(h.block(pos), current, "{floor} / {cell}");
            assert_eq!(h.player(0).inventory.hotbar[0], Some(item));
        }
    }
}

/// A simultaneous finish costs wear only to the player who lit the pit.
#[test]
fn simultaneous_ignitions_spend_one_use() {
    let (mut h, pos) = Harness::shared_pit(2.);
    for i in 0..2 {
        h.in_hand(i, "base:bow-drill", 1);
        h.send(
            i,
            HoldUse::Start(Hold {
                slot: Hotbar(0),
                target: Some(pos),
            }),
        );
    }
    h.pump(1 + Harness::ticks(FireState::IGNITE_DURATION));
    assert_eq!(h.block(pos), h.id("base:fire-pit-lit"));
    let mut wear =
        [0, 1].map(|i| h.player(i).inventory.hotbar[0].unwrap().durability);
    wear.sort();
    assert_eq!(wear, [Some(9), Some(10)]);
}

/// A real release between identical presses starts a fresh three-second attempt.
#[test]
fn release_and_repress_same_tick_restarts_ignition() {
    let (mut h, pos) = Harness::pit_scene(false, 1., false);
    let drill = h.in_hand(0, "base:bow-drill", 1);
    h.drill(pos);
    h.pump(31);
    h.send(0, HoldUse::Release);
    h.drill(pos);
    h.pump(60);
    assert_eq!(h.player(0).inventory.hotbar[0], Some(drill));
    h.pump(1);
    assert_eq!(h.player(0).inventory.hotbar[0].unwrap().durability, Some(9));
}
