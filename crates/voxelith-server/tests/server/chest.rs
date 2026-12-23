//! Open chests: authority, sharing, spilling and persistence.
use bevy::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, ChestSlots, ClickButton, DamageCause, HeldSlot,
    InventoryAction, ItemStack, SlotRef,
};
use voxelith_protocol::{
    ChestView, DroppedItem, InventoryRequest, InventorySnapshot, PlayerPose,
};
use voxelith_server::{ChunkMap, PlayerVitals};

use super::harness::Harness;

impl Harness {
    /// Shift-click the first hotbar slot into whatever is open.
    const STORE: InventoryAction = InventoryAction::Click {
        slot: SlotRef::Hotbar(0),
        button: ClickButton::Left,
        shift: true,
    };

    /// Stamp a chest within reach and return its position.
    fn chest_at(&mut self, offset: i32) -> BlockPos {
        let pos = BlockPos(Self::target(self.spawn).0 + IVec3::Z * offset);
        let block = self.content.blocks.id("base:chest").expect("chest");
        self.stamp(pos, block);
        pos
    }

    /// Send one ordered request from a screen that shows this chest, if any.
    fn request(
        &mut self,
        client: usize,
        seq: u32,
        chest: Option<BlockPos>,
        action: InventoryAction,
    ) {
        self.send(client, InventoryRequest { seq, action, chest });
    }

    /// Read the chest shown by the newest snapshot of a client.
    fn view(&self, client: usize) -> Option<ChestView> {
        let snapshots = self.received::<InventorySnapshot>(client);
        snapshots.last().expect("inventory snapshot").chest
    }

    /// Look up the stored contents directly.
    fn stored(&self, pos: BlockPos) -> Option<ChestSlots> {
        self.layer(pos).chests.get(&pos.local()).copied()
    }

    /// Build a stack of stone, which neither spoils nor wears.
    fn stone(&self, count: u16) -> Option<ItemStack> {
        let item = self.content.items.id("base:stone").expect("stone");
        ItemStack::fresh(item, count, &self.content)
    }
}

/// Every viewer sees each change, and only viewers receive the contents.
#[test]
fn shared_chest_updates_every_viewer() {
    let mut h = Harness::playing(2);
    let pos = h.chest_at(0);
    let stone = h.stone(9);
    h.player(0).inventory.hotbar[0] = stone;
    h.request(0, 1, None, InventoryAction::OpenChest(pos));
    h.pump(2);
    let empty = ChestSlots::default();
    assert_eq!(h.view(0), Some(ChestView { pos, slots: empty }));
    assert_eq!(h.view(1), None);
    h.request(1, 1, None, InventoryAction::OpenChest(pos));
    h.pump(2);
    h.request(0, 2, Some(pos), Harness::STORE);
    h.pump(2);
    let slots = h.stored(pos).expect("stored chest");
    assert_eq!(slots.0[0], stone);
    assert!(h.layer(pos).dirty);
    for client in 0..2 {
        assert_eq!(h.view(client), Some(ChestView { pos, slots }));
    }
    assert_eq!(h.player(0).inventory.hotbar[0], None);
    // Both take the same stack in one tick, and only the first can have it.
    let take = InventoryAction::Click {
        slot: SlotRef::Chest(0),
        button: ClickButton::Left,
        shift: true,
    };
    h.request(0, 3, Some(pos), take.clone());
    h.request(1, 2, Some(pos), take);
    h.pump(2);
    let held: Vec<_> = (0..2)
        .filter_map(|i| h.player(i).inventory.hotbar[0])
        .collect();
    assert_eq!(held, [stone.unwrap()]);
    assert_eq!(h.stored(pos), None);
    h.request(0, 4, Some(pos), InventoryAction::Close);
    h.pump(2);
    assert_eq!(h.view(0), None);
    assert_eq!(h.view(1), Some(ChestView { pos, slots: empty }));
}

/// Requests for a missing, distant or unopened chest change nothing.
#[test]
fn invalid_chest_requests_are_rejected() {
    let mut h = Harness::playing(1);
    let pos = h.chest_at(0);
    let plain = BlockPos(pos.0 + IVec3::Z);
    h.stamp(plain, BlockId::AIR);
    let stone = h.stone(5);
    h.player(0).inventory.cursor = stone;
    for (seq, action) in [
        InventoryAction::OpenChest(plain),
        InventoryAction::OpenChest(BlockPos(pos.0 + IVec3::X * 40)),
        InventoryAction::Click {
            slot: SlotRef::Chest(0),
            button: ClickButton::Left,
            shift: false,
        },
    ]
    .into_iter()
    .enumerate()
    {
        h.request(0, seq as u32 + 1, None, action);
        h.pump(2);
        assert_eq!(h.view(0), None);
        assert_eq!(h.player(0).inventory.cursor, stone);
    }
    assert_eq!(h.stored(pos), None);
}

/// Requests that switch chests stay in order, so none writes into the old one.
#[test]
fn switching_chests_keeps_order() {
    let mut h = Harness::playing(1);
    let (first, second) = (h.chest_at(0), h.chest_at(1));
    h.player(0).inventory.hotbar[0] = h.stone(4);
    for (seq, chest, action) in [
        (1, None, InventoryAction::OpenChest(first)),
        (2, Some(first), InventoryAction::Close),
        (3, None, InventoryAction::OpenChest(second)),
        (4, Some(second), Harness::STORE),
    ] {
        h.request(0, seq, chest, action);
    }
    h.pump(2);
    assert_eq!(h.stored(first), None);
    assert_eq!(h.stored(second).expect("second chest").0[0], h.stone(4));
}

/// Breaking an open chest spills it once and closes the screen without losing the cursor.
#[test]
fn broken_chest_spills_and_closes() {
    let mut h = Harness::playing(1);
    let pos = h.chest_at(0);
    h.player(0).inventory.hotbar[0] = h.stone(9);
    h.request(0, 1, None, InventoryAction::OpenChest(pos));
    h.request(0, 2, Some(pos), Harness::STORE);
    h.pump(2);
    h.player(0).inventory.cursor = h.stone(3);
    let world = h.server.world_mut();
    assert!(ChunkMap::set_block(world, pos, BlockId::AIR));
    h.pump(2);
    let drops: Vec<_> = h.drops().iter().map(|drop| drop.stack).collect();
    assert_eq!(drops, [h.stone(9).unwrap()]);
    assert_eq!(h.stored(pos), None);
    assert_eq!(h.view(0), None);
    let inventory = h.player(0).inventory.clone();
    assert_eq!(inventory.cursor, None);
    assert_eq!(inventory.backpack[0], h.stone(3));
}

/// Walking away closes the chest and leaves its contents in place.
#[test]
fn distance_closes_chest() {
    let mut h = Harness::playing(1);
    let pos = h.chest_at(0);
    h.player(0).inventory.hotbar[0] = h.stone(2);
    h.request(0, 1, None, InventoryAction::OpenChest(pos));
    h.request(0, 2, Some(pos), Harness::STORE);
    h.pump(2);
    let world = h.server.world_mut();
    let mut pose = world.query::<&mut PlayerPose>();
    pose.single_mut(world).unwrap().position.y += 12.;
    h.pump(2);
    assert_eq!(h.view(0), None);
    assert!(h.stored(pos).is_some());
    assert!(h.drops().is_empty());
}

/// Leaving with the screen open keeps every item exactly once, on the right side.
#[test]
fn chest_survives_restart_while_open() {
    let mut h = Harness::playing(1);
    let pos = h.chest_at(0);
    h.player(0).inventory.hotbar[0] = h.stone(9);
    h.request(0, 1, None, InventoryAction::OpenChest(pos));
    h.request(0, 2, Some(pos), Harness::STORE);
    h.pump(2);
    h.player(0).inventory.cursor = h.stone(3);
    let mut h = h.restart();
    h.pump(2);
    assert_eq!(h.stored(pos).expect("chest").0[0], h.stone(9));
    assert_eq!(h.view(0), None);
    let inventory = h.player(0).inventory.clone();
    assert_eq!(inventory.cursor, h.stone(3));
    assert_eq!(inventory.hotbar[0], None);
}

/// A click on a screen that is one answer behind must not reach the newer chest.
#[test]
fn stale_screen_cannot_reach_another_chest() {
    let mut h = Harness::playing(1);
    let (first, second) = (h.chest_at(0), h.chest_at(1));
    let stone = h.stone(4);
    h.player(0).inventory.hotbar[0] = stone;
    h.request(0, 1, None, InventoryAction::OpenChest(first));
    h.request(0, 2, None, InventoryAction::OpenChest(second));
    h.request(0, 3, Some(first), Harness::STORE);
    h.request(0, 4, None, Harness::STORE);
    h.pump(2);
    assert_eq!((h.stored(first), h.stored(second)), (None, None));
    assert_eq!(h.player(0).inventory.hotbar[0], stone);
    assert_eq!(h.view(0).expect("newer chest").pos, second);
    h.request(0, 5, Some(second), Harness::STORE);
    h.pump(2);
    assert_eq!(h.stored(second).expect("second chest").0[0], stone);
    // An off-hand swap must honor the same screen identity as a shift-click.
    let swap = InventoryAction::Swap {
        slot: SlotRef::Chest(0),
        with: HeldSlot::Offhand,
    };
    h.request(0, 6, Some(first), swap.clone());
    h.pump(2);
    assert_eq!(h.player(0).inventory.offhand, None);
    assert_eq!(h.view(0).unwrap().slots.0[0], stone);
    h.request(0, 7, Some(second), swap);
    h.pump(2);
    let snapshot = h.received::<InventorySnapshot>(0).last().unwrap();
    assert_eq!((snapshot.ack, snapshot.inventory.offhand), (7, stone));
    assert_eq!(snapshot.chest.unwrap().slots.0[0], None);
    assert_eq!(h.stored(second), None);
}

/// A stack without room becomes a saved drop in the very tick that closes the chest.
#[test]
fn forced_close_never_loses_overflow() {
    for death in [false, true] {
        let mut h = Harness::playing(1);
        let pos = h.chest_at(0);
        h.request(0, 1, None, InventoryAction::OpenChest(pos));
        h.pump(2);
        let (full, carried) = (h.stone(64), h.stone(9));
        h.player(0).inventory.hotbar.fill(full);
        h.player(0).inventory.backpack.fill(full);
        h.player(0).inventory.cursor = carried;
        let world = h.server.world_mut();
        if death {
            let mut vitals = world.query::<&mut PlayerVitals>();
            vitals.single_mut(world).unwrap().vitals.dead =
                Some(DamageCause::Starvation);
        } else {
            assert!(ChunkMap::set_block(world, pos, BlockId::AIR));
        }
        // No later tick may be needed, since the next step can be a shutdown.
        h.server.update();
        assert_eq!(h.player(0).inventory.cursor, None);
        let world = h.server.world_mut();
        let stacks: Vec<_> = world
            .query::<&DroppedItem>()
            .iter(world)
            .map(|drop| drop.stack)
            .collect();
        assert_eq!(stacks, [carried.unwrap()], "death: {death}");
    }
}

/// A dragged item stays in the hand when someone else filled the cell first.
#[test]
fn racing_drip_keeps_both_stacks() {
    let mut h = Harness::playing(2);
    let pos = h.chest_at(0);
    for client in 0..2 {
        h.request(client, 1, None, InventoryAction::OpenChest(pos));
    }
    h.pump(2);
    let item = h.content.items.id("base:stick").expect("stick");
    let sticks = ItemStack::fresh(item, 5, &h.content);
    let stone = h.stone(9);
    h.player(0).inventory.hotbar[0] = sticks;
    h.player(1).inventory.cursor = stone;
    h.request(0, 2, Some(pos), Harness::STORE);
    h.pump(1);
    let drip = InventoryAction::Drip(SlotRef::Chest(0));
    h.request(1, 2, Some(pos), drip);
    h.pump(2);
    assert_eq!(h.stored(pos).expect("chest").0[0], sticks);
    assert_eq!(h.player(1).inventory.cursor, stone);
}
