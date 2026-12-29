use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, ClickButton, DamageCause, GameMode,
    HeldSlot::{Hotbar, Offhand},
    InventoryAction, ItemStack, SlotRef, Wear,
};
use voxelith_protocol::*;

use super::harness::Harness;

impl Harness {
    /// Start mining granite and advance through the first authoritative tick.
    fn mining(uses: Option<u16>, mode: GameMode) -> (Self, BlockPos) {
        let (mut h, pos) = Self::dry_plot();
        h.stamp(pos, h.id("base:granite"));
        let item = h.item("base:stone-pickaxe");
        h.player(0).mode = mode;
        // Use stack defaults so non-food fixtures carry no spoilage.
        h.player(0).inventory.hotbar[0] = uses.map(|n| {
            ItemStack::builder()
                .item(item)
                .count(1)
                .durability(Some(n))
                .build()
        });
        h.send(0, MiningTarget::from(Some(pos)));
        h.pump(2);
        (h, pos)
    }

    /// Clear the cells around the target of a tiny world, which lies in a lake.
    ///
    /// Water beside a mined block would close the gap.
    fn dry_plot() -> (Self, BlockPos) {
        let mut h = Self::bounded(8);
        let pos = Self::target(h.spawn);
        for x in -1..=1 {
            for y in 0..=1 {
                for z in -1..=1 {
                    let near = BlockPos(pos.0 + IVec3::new(x, y, z));
                    h.stamp(near, BlockId::AIR);
                }
            }
        }
        (h, pos)
    }
}

/// At 20 Hz the pick needs forty ticks; bare hands never satisfy the tier.
#[test]
fn mining_completes_after_required_ticks() {
    let (mut h, pos) = Harness::mining(Some(100), GameMode::Survival);
    let granite = h.id("base:granite");
    h.pump(37);
    assert_eq!(h.block(pos), granite);
    h.pump(3);
    assert_eq!(h.block(pos), BlockId::AIR);
    let (mut h, pos) = Harness::mining(None, GameMode::Survival);
    h.pump(150);
    assert_eq!(h.block(pos), granite);
    assert!(h.drops().is_empty());
}

/// A spare pick neither unlocks granite nor pays for a main-hand break or Q drop.
#[test]
fn mining_ignores_the_offhand() {
    let (mut h, pos) = Harness::mining(None, GameMode::Survival);
    let granite = h.block(pos);
    let pick = h.stack("base:stone-pickaxe", 1);
    h.player(0).inventory.offhand = Some(pick);
    h.send(0, MiningTarget::from(Some(pos)));
    h.pump(45);
    assert_eq!(h.block(pos), granite);
    assert!(h.drops().is_empty());

    let mut worn = pick;
    worn.durability = Some(2);
    h.player(0).inventory.hotbar[0] = Some(worn);
    h.send(0, MiningTarget::from(Some(pos)));
    h.pump(42);
    assert_eq!(h.block(pos), BlockId::AIR);
    worn.durability = Some(1);
    assert_eq!(h.player(0).inventory.hotbar[0], Some(worn));
    assert_eq!(h.player(0).inventory.offhand, Some(pick));
    h.send(
        0,
        InventoryRequest {
            seq: 1,
            action: InventoryAction::Drop { all: true },
            chest: None,
        },
    );
    h.pump(2);
    assert_eq!(h.drops().last().unwrap().stack, worn);
    assert_eq!(h.player(0).inventory.offhand, Some(pick));
}

/// Death cancels the timer even when the player keeps the same tool and respawns in reach.
#[test]
fn death_cancels_mining_before_respawn() {
    let (mut h, pos) = Harness::mining(Some(8), GameMode::Survival);
    let granite = h.block(pos);
    h.pump(20);
    // Isolate target validation from inventory loss and movement.
    h.survival().vitals.dead = Some(DamageCause::Fall);
    h.send(0, Respawn);
    h.pump(45);
    assert!(h.survival().vitals.dead.is_none());
    assert_eq!(h.block(pos), granite);
    assert_eq!(h.player(0).inventory.hotbar[0].unwrap().durability, Some(8));
}

/// A replacement of equal hardness must invalidate the original block identity.
#[test]
fn mining_cancelled_when_target_changes() {
    let (mut h, pos) = Harness::mining(Some(8), GameMode::Survival);
    h.pump(12);
    let other = h.id("base:basalt");
    h.stamp(pos, other);
    h.pump(45);
    assert_eq!(h.block(pos), other);
    assert!(h.drops().is_empty());
    assert_eq!(h.player(0).inventory.hotbar[0].unwrap().durability, Some(8));
}

/// Stopping, moving away or changing the held stack cancels the active timer.
#[test]
fn mining_cancels_on_stop_reach_or_stack_change() {
    for reason in 0..4 {
        let (mut h, pos) = Harness::mining(Some(8), GameMode::Survival);
        let granite = h.block(pos);
        match reason {
            0 => h.send(0, MiningTarget::from(None)),
            1 => {
                // Identical tools in different slots are distinct mining attempts.
                let mut player = h.player(0);
                player.inventory.hotbar[1] = player.inventory.hotbar[0];
                h.send(
                    0,
                    InventoryRequest {
                        seq: 1,
                        action: InventoryAction::Select(1),
                        chest: None,
                    },
                );
            },
            2 => {
                h.player(0).inventory.hotbar[0].as_mut().unwrap().durability =
                    Some(7)
            },
            _ => {
                let world = h.server.world_mut();
                world
                    .query::<&mut PlayerPose>()
                    .single_mut(world)
                    .unwrap()
                    .position
                    .y += 12.;
            },
        }
        // Observe the outcome beyond the completion deadline without exporting Mining.
        h.pump(45);
        assert_eq!(h.block(pos), granite);
        assert!(h.drops().is_empty());
    }
}

/// Drops enter the spawn queue even when every player slot is occupied.
#[test]
fn break_spawns_drops_and_uses_durability() {
    let (mut h, pos) = Harness::mining(Some(8), GameMode::Survival);
    let stone = h.item("base:stone");
    let full = Some(ItemStack::builder().item(stone).count(64).build());
    h.player(0).inventory.backpack.fill(full);
    h.player(0).inventory.hotbar[1..].fill(full);
    h.pump(41);
    let [drop] = h.drops() else {
        panic!("expected one drop")
    };
    assert_eq!(drop.pos, pos.0.as_dvec3() + DVec3::splat(0.5));
    assert_eq!(drop.stack.item, stone);
    assert!((2..=4).contains(&drop.stack.count));
    assert!(drop.velocity.is_finite() && drop.velocity.length() < 4.);
    assert_eq!(drop.pickup_delay.as_millis(), 500);
    let snapshot = &h.received::<InventorySnapshot>(0)[1];
    assert_eq!(snapshot.inventory.hotbar[0].unwrap().durability, Some(7));
}

/// Spend the last use only once the block has actually broken.
#[test]
fn tool_breaking_on_last_use_is_removed() {
    let (mut h, pos) = Harness::mining(Some(1), GameMode::Survival);
    h.pump(41);
    assert_eq!(h.block(pos), BlockId::AIR);
    assert_eq!(h.drops().len(), 1);
    assert!(h.player(0).inventory.held(Hotbar(0)).is_none());
}

/// Creative breaks cost no durability and bypass the survival timer.
#[test]
fn creative_mining_instant_without_drops() {
    let (mut h, pos) = Harness::mining(Some(1), GameMode::Creative);
    assert_eq!(h.block(pos), BlockId::AIR);
    assert!(h.drops().is_empty());
    assert_eq!(h.player(0).inventory.hotbar[0].unwrap().durability, Some(1));
    // Creative breaks leave inventory unchanged.
    assert_eq!(h.received::<InventorySnapshot>(0).len(), 1);
}

/// Only the owner's selected slot is charged and reconciled after placement.
#[test]
fn place_consumes_selected_item() {
    let mut h = Harness::playing(2);
    let pos = Harness::target(h.spawn);
    h.stamp(pos, BlockId::AIR);
    let block = h.id("base:granite");
    h.equip(0, block);
    h.player(0).inventory.hotbar.swap(0, 7);
    h.send(
        0,
        InventoryRequest {
            seq: 1,
            action: InventoryAction::Select(7),
            chest: None,
        },
    );
    h.place(0, pos, Hotbar(7));
    h.pump(2);
    assert_eq!(h.block(pos), block);
    assert!(h.player(0).inventory.hotbar[7].is_none());
    let snaps = h.received::<InventorySnapshot>(0);
    // One snapshot acknowledges selection and shows the result of placement.
    assert_eq!(snaps.len(), 2);
    assert_eq!(snaps[1].ack, 1);
    assert!(snaps[1].inventory.hotbar[7].is_none());
    assert_eq!(h.received::<InventorySnapshot>(1).len(), 1);
}

/// A late request places exactly the predicted block and charges only its named hand.
#[test]
fn placement_charges_the_named_hand() {
    let mut h = Harness::playing(1);
    let torch = h.id("base:torch");
    let granite = h.id("base:granite");
    let planks = h.id("base:planks");
    let pos = BlockPos(Harness::target(h.spawn).0 + 2 * IVec3::X);
    let other = BlockPos(pos.0 + IVec3::X);
    h.stamp(pos, BlockId::AIR);
    h.stamp(other, BlockId::AIR);
    h.stamp(BlockPos(pos.0 - IVec3::Y), planks);
    // The rain would put the torch out.
    h.stamp(BlockPos(pos.0 + IVec3::Y), planks);
    h.equip(0, granite);
    let stone = h.player(0).inventory.hotbar[0];
    h.player(0).inventory.offhand = stone;
    h.equip(0, planks);
    h.player(0).inventory.hotbar.swap(0, 1);
    let slot = h.equip(0, torch);
    let mut expected = h.player(0).inventory.clone();
    h.send(
        0,
        InventoryRequest {
            seq: 1,
            action: InventoryAction::Select(1),
            chest: None,
        },
    );
    h.pump(2);
    expected.selected = 1;
    assert_eq!(h.player(0).inventory, expected);

    h.place(0, pos, slot);
    h.pump(2);
    expected.hotbar[0] = None;
    assert_eq!(h.player(0).inventory, expected);
    assert_eq!(
        h.received::<BlockChanged>(0),
        [BlockChanged {
            pos,
            cell: torch.into()
        }]
    );
    // An occupied target must not charge even the correct off-hand.
    h.place(0, pos, Offhand);
    h.pump(2);
    assert_eq!(h.player(0).inventory, expected);
    h.place(0, other, Offhand);
    h.pump(2);
    expected.offhand = None;
    assert_eq!(h.player(0).inventory, expected);
    assert_eq!(
        h.received::<InventorySnapshot>(0).last().unwrap().inventory,
        expected
    );
    assert_eq!(
        h.received::<BlockChanged>(0),
        [
            BlockChanged {
                pos,
                cell: torch.into()
            },
            BlockChanged {
                pos: other,
                cell: granite.into()
            },
        ]
    );
}

/// A rejected prediction must return the full inventory with the original count.
#[test]
fn rejected_place_does_not_consume() {
    let mut h = Harness::bounded(8);
    let pos = Harness::target(h.spawn);
    let block = h.id("base:granite");
    h.stamp(pos, block);
    h.equip(0, block);
    let before = h.player(0).inventory.clone();
    h.place(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.player(0).inventory, before);
    assert!(h.received::<BlockChanged>(0).is_empty());
    let correction = &h.received::<InventorySnapshot>(0)[1];
    assert_eq!(correction.inventory, before);
    // An empty or stale identity must also reject an otherwise valid, unoccupied target.
    h.stamp(pos, BlockId::AIR);
    for expected_item in [None, h.content.items.id("base:planks")] {
        let replies = h.received::<InventorySnapshot>(0).len();
        h.send(
            0,
            PlaceBlock::builder()
                .pos(pos)
                .face(voxelith_core::Face::Up)
                .slot(Hotbar(0))
                .expected_item(expected_item)
                .build(),
        );
        h.pump(2);
        assert_eq!(h.block(pos), BlockId::AIR);
        assert_eq!(h.player(0).inventory, before);
        assert_eq!(
            h.received::<InventorySnapshot>(0)[replies].inventory,
            before
        );
    }
}

/// Invalid slot indices must elicit an authoritative response only to the sender.
#[test]
fn invalid_inventory_action_rejected_with_snapshot() {
    let mut h = Harness::playing(2);
    h.send(
        0,
        InventoryRequest {
            seq: 1,
            action: InventoryAction::Select(10),
            chest: None,
        },
    );
    h.pump(2);
    let snaps = h.received::<InventorySnapshot>(0);
    assert_eq!(snaps.len(), 2);
    assert_eq!(snaps[1].ack, 1);
    assert_eq!(snaps[0].inventory, snaps[1].inventory);
    assert_eq!(h.received::<InventorySnapshot>(1).len(), 1);
}

/// Closing with no space must preserve all overflow without a throw impulse.
#[test]
fn close_overflow_drops_at_feet() {
    let mut h = Harness::bounded(8);
    let stack = ItemStack::builder()
        .item(h.item("base:stone"))
        .count(64)
        .build();
    let mut player = h.player(0);
    player.inventory.hotbar.fill(Some(stack));
    player.inventory.backpack.fill(Some(stack));
    player.inventory.cursor = Some(stack);
    player.inventory.craft[8] = Some(stack);
    h.send(
        0,
        InventoryRequest {
            seq: 1,
            action: InventoryAction::Close,
            chest: None,
        },
    );
    h.pump(2);
    assert_eq!(h.drops().len(), 2);
    for drop in h.drops() {
        assert_eq!(drop.pos, h.spawn);
        assert_eq!(drop.stack, stack);
        assert_eq!(drop.velocity, Vec3::ZERO);
        assert_eq!(drop.pickup_delay.as_millis(), 500);
    }
    let inventory = &h.received::<InventorySnapshot>(0)[1].inventory;
    assert!(inventory.cursor.is_none() && inventory.craft[8].is_none());
}

/// Q throws one item from the eye with the camera's forward direction.
#[test]
fn drop_uses_eye_and_view_direction() {
    let mut h = Harness::bounded(8);
    h.equip(0, h.id("base:andesite"));
    let world = h.server.world_mut();
    let mut pose = world.query::<&mut PlayerPose>().single_mut(world).unwrap();
    pose.yaw = std::f32::consts::FRAC_PI_2;
    pose.pitch = std::f32::consts::FRAC_PI_6;
    let eye = pose.eye();
    h.send(
        0,
        InventoryRequest {
            seq: 1,
            action: InventoryAction::Drop { all: false },
            chest: None,
        },
    );
    h.pump(2);
    let drop = &h.drops()[0];
    assert_eq!(drop.pos, eye);
    assert!(
        drop.velocity
            .abs_diff_eq(Vec3::new(-3. * 3_f32.sqrt(), 5., 0.), 1e-5)
    );
    assert_eq!(drop.pickup_delay.as_millis(), 1500);
    assert!(h.player(0).inventory.held(Hotbar(0)).is_none());
}

/// Two miners finishing together can earn only one drop without changing inventory.
#[test]
fn simultaneous_mining_rewards_only_one_owner() {
    let mut h = Harness::playing(2);
    let pos = Harness::target(h.spawn);
    h.stamp(pos, h.id("base:loose-stones"));
    for client in 0..2 {
        h.send(client, MiningTarget::from(Some(pos)));
    }
    h.pump(2);
    assert_eq!(h.block(pos), BlockId::AIR);
    assert_eq!(h.drops().len(), 1);
    assert_eq!(h.drops()[0].stack.item, h.item("base:stone"));
    assert_eq!(
        [0, 1].map(|i| h.received::<InventorySnapshot>(i).len()),
        [1, 1]
    );
    for client in 0..2 {
        assert_eq!(h.received::<BlockChanged>(client).len(), 1);
    }
}

/// A creative player must still hold a block, but placement never spends it.
#[test]
fn creative_placement_requires_block_and_keeps_stack() {
    let mut h = Harness::bounded(8);
    let pos = Harness::target(h.spawn);
    h.stamp(pos, BlockId::AIR);
    h.player(0).mode = GameMode::Creative;
    let stone = h.item("base:stone");
    h.player(0).inventory.hotbar[0] =
        Some(ItemStack::builder().item(stone).count(1).build());
    h.place(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.block(pos), BlockId::AIR);
    let block = h.id("base:planks");
    h.equip(0, block);
    let before = h.player(0).inventory.clone();
    h.place(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.block(pos), block);
    assert_eq!(h.player(0).inventory, before);
    // Creative placement is free in either hand, but an empty off-hand cannot
    // substitute the block in the hotbar.
    h.stamp(pos, BlockId::AIR);
    h.place(0, pos, Offhand);
    h.pump(2);
    assert_eq!(h.block(pos), BlockId::AIR);
    h.player(0).inventory.offhand = before.hotbar[0];
    let before = h.player(0).inventory.clone();
    h.place(0, pos, Offhand);
    h.pump(2);
    assert_eq!(h.block(pos), block);
    assert_eq!(h.player(0).inventory, before);
}

/// Pressing and releasing before the tick must cancel even an instant break.
#[test]
fn tap_within_one_tick_does_not_mine() {
    let (mut h, pos) = Harness::dry_plot();
    let loose = h.id("base:loose-stones");
    h.stamp(pos, loose);
    h.send(0, MiningTarget::from(Some(pos)));
    h.send(0, MiningTarget::from(None));
    h.pump(3);
    assert_eq!(h.block(pos), loose);
    assert!(h.drops().is_empty());
    // The opposite order must still start an attempt.
    h.send(0, MiningTarget::from(None));
    h.send(0, MiningTarget::from(Some(pos)));
    h.pump(2);
    assert_eq!(h.block(pos), BlockId::AIR);
    assert_eq!(h.drops().len(), 1);
}

/// Placement must never fall back to the current selection, even on rejection.
#[test]
fn placement_uses_predicted_slot() {
    let mut h = Harness::bounded(8);
    let pos = Harness::target(h.spawn);
    h.stamp(pos, BlockId::AIR);
    let predicted = h.id("base:planks");
    h.equip(0, predicted);
    h.player(0).inventory.hotbar.swap(0, 7);
    h.equip(0, h.id("base:granite"));
    let selected = h.player(0).inventory.hotbar[0];
    for slot in [Hotbar(u8::MAX), Hotbar(6)] {
        h.place(0, pos, slot);
        h.pump(2);
        assert_eq!(h.block(pos), BlockId::AIR);
        assert_eq!(h.player(0).inventory.hotbar[0], selected);
    }
    h.place(0, pos, Hotbar(7));
    h.pump(2);
    assert_eq!(h.block(pos), predicted);
    let player = h.player(0);
    assert_eq!(player.inventory.selected, 0);
    assert_eq!(player.inventory.hotbar[0], selected);
    assert!(player.inventory.hotbar[7].is_none());
}

/// Coalesce accepted and rejected actions and retain the ack on later corrections.
#[test]
fn snapshot_acks_last_seq() {
    let mut h = Harness::playing(2);
    for (client, seq, slot) in [(0, 41, 3), (0, 42, 255), (1, 9, 0)] {
        h.send(
            client,
            InventoryRequest {
                seq,
                action: InventoryAction::Select(slot),
                chest: None,
            },
        );
    }
    h.pump(3);
    let snaps = h.received::<InventorySnapshot>(0);
    assert_eq!(snaps.len(), 2);
    assert_eq!(snaps[0].ack, 0);
    assert_eq!((snaps[1].ack, snaps[1].inventory.selected), (42, 3));
    let other = h.received::<InventorySnapshot>(1);
    assert_eq!(other.len(), 2);
    assert_eq!(other[1].ack, 9);
    h.place(0, Harness::target(h.spawn), Hotbar(3));
    h.pump(2);
    let snaps = h.received::<InventorySnapshot>(0);
    assert_eq!(snaps.len(), 3);
    assert_eq!(snaps[1], snaps[2]);
}

/// Only the owner hears of a worn tool, once for the low mark and once for the end.
#[test]
fn worn_tools_are_announced_once() {
    let news = |h: &Harness| {
        let snapshots = h.received::<InventorySnapshot>(0);
        snapshots
            .iter()
            .filter_map(|it| it.worn)
            .collect::<Vec<_>>()
    };
    let (mut h, pos) = Harness::mining(Some(16), GameMode::Survival);
    let item = h.item("base:stone-pickaxe");
    h.pump(40);
    assert_eq!(h.block(pos), BlockId::AIR);
    assert_eq!(news(&h), [Wear::Low(item)]);
    // Neither the next use nor a change of hands repeats it.
    h.stamp(pos, h.id("base:granite"));
    h.send(0, MiningTarget::from(None));
    h.pump(2);
    h.break_down(pos);
    for index in [1, 0] {
        let request = InventoryRequest {
            seq: 1,
            action: InventoryAction::Select(index),
            chest: None,
        };
        h.send(0, request);
        h.pump(2);
    }
    assert_eq!(news(&h), [Wear::Low(item)]);
    let (mut h, _) = Harness::mining(Some(1), GameMode::Survival);
    h.pump(40);
    assert!(h.player(0).inventory.hotbar[0].is_none());
    assert_eq!(news(&h), [Wear::Broken(item)]);
    // Creative work costs nothing.
    let (mut h, _) = Harness::mining(Some(1), GameMode::Creative);
    h.pump(40);
    assert_eq!(news(&h), []);
}

/// Tools wear down in the crafting grid as well, but taking one out is no news.
#[test]
fn crafting_wears_tools_out_loud() {
    let mut h = Harness::playing(1);
    h.player(0).mode = GameMode::Survival;
    let mut axe = h.stack("base:stone-axe", 1);
    axe.durability = Some(17);
    let mut craft = |tool: Option<ItemStack>, slot, shift| {
        let logs = h.stack("base:log-oak", 32);
        let mut player = h.player(0);
        player.inventory.cursor = None;
        player.inventory.craft[0] = Some(logs);
        if tool.is_some() {
            player.inventory.craft[1] = tool;
        }
        let seen = h.received::<InventorySnapshot>(0).len();
        let request = InventoryRequest {
            seq: 1,
            action: InventoryAction::Click {
                slot,
                button: ClickButton::Left,
                shift,
            },
            chest: None,
        };
        h.send(0, request);
        h.pump(2);
        let news = &h.received::<InventorySnapshot>(0)[seen..];
        news.iter().find_map(|it| it.worn)
    };
    let output = SlotRef::CraftOutput;
    assert_eq!(craft(Some(axe), output, false), None);
    assert_eq!(craft(None, output, false), Some(Wear::Low(axe.item)));
    assert_eq!(craft(None, output, true), Some(Wear::Broken(axe.item)));
    assert_eq!(craft(Some(axe), SlotRef::Craft(1), false), None);
}
