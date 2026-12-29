//! Open chests and storage vessels: authority, sharing, spilling and persistence.
use bevy::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, ChestSlots, ClickButton, DamageCause, GameMode,
    HeldSlot, InventoryAction, ItemStack, SlotRef,
};
use voxelith_protocol::{
    ChestView, DroppedItem, InventoryRequest, InventorySnapshot, MiningTarget,
    Pause, PlayerPose,
};
use voxelith_server::{ChunkMap, PlayerVitals, ServerConfig, WorldClock};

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
        let block = self.id("base:chest");
        self.stamp(pos, block);
        pos
    }

    /// Stand a storage vessel on the ground within reach.
    fn vessel(&mut self) -> BlockPos {
        let pos = self.plot();
        let [granite, vessel] =
            ["base:granite", "base:storage-vessel"].map(|code| self.id(code));
        self.stamp(BlockPos(pos.0 - IVec3::Y), granite);
        self.stamp(pos, vessel);
        pos
    }

    /// Read which container the newest snapshot shows, with its contents.
    fn shown(&self, client: usize) -> Option<(BlockPos, ChestSlots)> {
        self.view(client).map(|view| (view.pos, view.slots))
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
        let item = self.item("base:stone");
        ItemStack::fresh(item, count, &self.content)
    }
}

/// Metal that goes cold in an open chest stacks again, and everybody who looks sees it.
#[test]
fn hot_metal_cools_in_an_open_chest() {
    let mut h = Harness::playing(2);
    let pos = h.chest_at(0);
    let ingot = h.stack("base:copper-ingot", 2);
    let hot = ItemStack {
        hot: Some(voxelith_core::Hot::new(200, h.hours())),
        ..ingot
    };
    let mut slots = ChestSlots::default();
    slots.0[0] = Some(hot);
    h.layer_mut(pos).chests.insert(pos.local(), slots);
    for client in 0..2 {
        h.request(client, 1, None, InventoryAction::OpenChest(pos));
    }
    h.pump(2);
    let first = |h: &Harness, client| h.shown(client).unwrap().1.0[0];
    assert_eq!([0, 1].map(|it| first(&h, it)), [Some(hot); 2]);
    let later = h.hours() + 0.5;
    h.jump_to(later);
    h.pump(2);
    assert_eq!([0, 1].map(|it| first(&h, it)), [Some(ingot); 2]);
    // Whoever opens it clears the heat for those who look already.
    h.request(1, 2, Some(pos), InventoryAction::Close);
    h.pump(2);
    let gone = ItemStack {
        hot: Some(voxelith_core::Hot::new(20, h.hours())),
        ..ingot
    };
    slots.0[0] = Some(gone);
    h.layer_mut(pos).chests.insert(pos.local(), slots);
    // The first one still sees what was there at the last reply.
    let seen = h.received::<InventorySnapshot>(0).len();
    h.request(1, 3, None, InventoryAction::OpenChest(pos));
    h.pump(2);
    assert!(h.received::<InventorySnapshot>(0).len() > seen);
    assert_eq!([0, 1].map(|it| first(&h, it)), [Some(ingot); 2]);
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
    assert_eq!(h.shown(0), Some((pos, empty)));
    assert_eq!(h.view(1), None);
    h.request(1, 1, None, InventoryAction::OpenChest(pos));
    h.pump(2);
    h.request(0, 2, Some(pos), Harness::STORE);
    h.pump(2);
    let slots = h.stored(pos).expect("stored chest");
    assert_eq!(slots.0[0], stone);
    assert!(h.layer(pos).dirty);
    for client in 0..2 {
        assert_eq!(h.shown(client), Some((pos, slots)));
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
    assert_eq!(h.shown(1), Some((pos, empty)));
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

/// Reading the handbook over an open chest pauses the world, but the chest stays open.
#[test]
fn pause_keeps_the_chest_open() {
    let mut h = Harness::playing(1);
    h.server.world_mut().resource_mut::<ServerConfig>().pausable = true;
    let pos = h.chest_at(0);
    h.player(0).inventory.hotbar[0] = h.stone(9);
    h.request(0, 1, None, InventoryAction::OpenChest(pos));
    h.request(0, 2, Some(pos), Harness::STORE);
    h.pump(2);
    h.player(0).inventory.cursor = h.stone(3);
    let shown = h.shown(0);
    assert!(shown.is_some());
    h.send(0, Pause(true));
    h.pump(40);
    h.send(0, Pause(false));
    h.pump(2);
    assert_eq!(h.shown(0), shown);
    let taken = h.stone(3);
    assert_eq!(h.player(0).inventory.cursor, taken);
    // The next request still reaches the same chest.
    let next = InventoryAction::Close;
    h.request(0, 3, Some(pos), next);
    h.pump(2);
    assert_eq!(h.shown(0), None);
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
    let item = h.item("base:stick");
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

/// A chest in water names itself on the screen, not the water around it.
#[test]
fn sunken_chests_name_themselves() {
    let mut h = Harness::playing(1);
    let pos = h.vessel();
    let sunken = h.holding("base:water-fresh", Some("base:chest"));
    h.stamp(pos, sunken);
    h.request(0, 1, None, InventoryAction::OpenChest(pos));
    h.pump(2);
    let view = h.view(0).expect("open chest");
    assert_eq!((view.pos, Some(view.block)), (pos, sunken.inner));
}

/// A vessel names itself on the screen and never fills or empties a hidden slot.
#[test]
fn vessels_offer_twelve_slots() {
    let mut h = Harness::playing(1);
    let pos = h.vessel();
    let mut hidden = ChestSlots::default();
    // Only a changed pack could have left anything behind the last slot.
    hidden.0[12] = h.stone(5);
    h.layer_mut(pos).chests.insert(pos.local(), hidden);
    let full = h.stone(64);
    h.player(0).inventory.backpack[..14].fill(full);
    h.request(0, 1, None, InventoryAction::OpenChest(pos));
    h.pump(2);
    let view = h.view(0).expect("open vessel");
    assert_eq!((view.pos, view.block), (pos, h.id("base:storage-vessel")));
    assert_eq!(view.slots, hidden);
    // A forged slot is refused, but the answer still corrects the prediction.
    let before = h.player(0).inventory.clone();
    let slot = SlotRef::Chest(12);
    for (seq, action) in (2..).zip([
        InventoryAction::Click {
            slot,
            button: ClickButton::Left,
            shift: false,
        },
        InventoryAction::Throw { slot, all: true },
        InventoryAction::Swap {
            slot,
            with: HeldSlot::Offhand,
        },
    ]) {
        h.request(0, seq, Some(pos), action);
        h.pump(2);
        assert_eq!(h.stored(pos), Some(hidden));
        assert_eq!(h.player(0).inventory, before);
        let snapshot = h.received::<InventorySnapshot>(0).last().unwrap();
        assert_eq!((snapshot.ack, snapshot.chest), (seq, Some(view)));
    }
    let store = InventoryAction::QuickMoveAll {
        slot: SlotRef::Backpack(0),
        item: h.item("base:stone"),
    };
    h.request(0, 5, Some(pos), store);
    h.pump(2);
    let slots = h.stored(pos).expect("filled vessel");
    assert_eq!(slots.0[..12], [full; 12]);
    assert_eq!(slots.0[12..], hidden.0[12..]);
    assert_eq!(h.player(0).inventory.backpack[12..14], [full; 2]);
    assert_eq!(h.view(0).unwrap().slots, slots);
}

/// A screen dies with its container, even if another one is there before the next request.
#[test]
fn lost_screens_never_reach_the_next_container() {
    for next in ["base:chest", "base:storage-vessel"] {
        let mut h = Harness::playing(2);
        let pos = h.vessel();
        for client in 0..2 {
            h.request(client, 1, None, InventoryAction::OpenChest(pos));
        }
        h.pump(2);
        let stone = h.stone(9);
        h.player(0).inventory.hotbar[0] = stone;
        h.player(1).inventory.hotbar[0] = stone;
        // The request is already on its way, so the next tick finds the new container.
        h.request(0, 2, Some(pos), Harness::STORE);
        h.pump(1);
        for code in ["core:air", next] {
            let cell = h.id(code);
            assert!(ChunkMap::set_block(h.server.world_mut(), pos, cell));
        }
        h.pump(2);
        assert_eq!(h.stored(pos), None, "{next}");
        assert_eq!(h.player(0).inventory.hotbar[0], stone);
        assert_eq!((h.view(0), h.view(1)), (None, None));
        // Whoever opens the new one in that same tick can use it at once.
        h.request(1, 2, None, InventoryAction::OpenChest(pos));
        h.request(1, 3, Some(pos), Harness::STORE);
        h.pump(1);
        for code in ["core:air", next] {
            let cell = h.id(code);
            assert!(ChunkMap::set_block(h.server.world_mut(), pos, cell));
        }
        h.pump(2);
        assert_eq!(h.stored(pos).expect("new container").0[0], stone);
        assert_eq!(h.view(1).expect("open").block, h.id(next));
    }
}

/// Food that ages in an open vessel reaches its viewer, who carries none.
#[test]
fn viewers_see_stored_food_spoil() {
    let mut h = Harness::playing(1);
    let pos = h.vessel();
    let mut slots = ChestSlots::default();
    slots.0[3] = Some(h.stack("base:blueberry", 2));
    h.layer_mut(pos).chests.insert(pos.local(), slots);
    h.request(0, 1, None, InventoryAction::OpenChest(pos));
    h.pump(2);
    assert_eq!(h.shown(0), Some((pos, slots)));
    let known = h.received::<InventorySnapshot>(0).len();
    let hour = h.server.world().resource::<WorldClock>().time();
    h.jump_to(hour.total_hours.floor() + 1.);
    h.pump(2);
    let aged = h.stored(pos).expect("stored food");
    assert_ne!(aged, slots);
    assert_eq!(h.received::<InventorySnapshot>(0).len(), known + 1);
    assert_eq!(h.shown(0), Some((pos, aged)));
}

/// Whatever takes a vessel away, it and its contents come out once and the screen closes.
#[test]
fn lost_vessels_spill_once() {
    let vessel = ("base:storage-vessel", 1);
    let stone = ("base:stone", 9);
    for (mode, below, expected) in [
        (GameMode::Survival, false, vec![vessel, stone]),
        // Creative players get no blocks, but the contents belong to the world.
        (GameMode::Creative, false, vec![stone]),
        (GameMode::Creative, true, vec![vessel, stone]),
    ] {
        let mut h = Harness::playing(2);
        let pos = h.vessel();
        h.player(0).inventory.hotbar[0] = h.stone(9);
        for client in 0..2 {
            h.request(client, 1, None, InventoryAction::OpenChest(pos));
        }
        h.request(0, 2, Some(pos), Harness::STORE);
        h.pump(2);
        assert!(h.view(1).is_some());
        h.player(0).mode = mode;
        let target = BlockPos(pos.0 - IVec3::Y * i32::from(below));
        h.send(0, MiningTarget::from(Some(target)));
        h.pump_until(|h| h.block(pos) == BlockId::AIR, 300);
        h.send(0, MiningTarget::from(None));
        h.pump(3);
        let mut spilled = h.spilled();
        spilled.sort_unstable_by_key(|(code, _)| *code != vessel.0);
        assert_eq!(spilled, expected, "{mode:?} {below}");
        assert_eq!(h.stored(pos), None);
        assert_eq!((h.view(0), h.view(1)), (None, None));
    }
    // A command puts something else there, which leaves only the contents.
    let mut h = Harness::playing(1);
    let pos = h.vessel();
    h.player(0).inventory.hotbar[0] = h.stone(9);
    h.request(0, 1, None, InventoryAction::OpenChest(pos));
    h.request(0, 2, Some(pos), Harness::STORE);
    h.pump(2);
    let cell = h.holding("base:granite", None);
    h.set(pos, cell);
    assert_eq!(h.spilled(), [stone]);
    assert_eq!(h.view(0), None);
    // A changed pack can leave contents in a block that is no container any more.
    let mut slots = ChestSlots::default();
    slots.0[0] = h.stone(9);
    h.layer_mut(pos).chests.insert(pos.local(), slots);
    let air = h.holding("core:air", None);
    h.set(pos, air);
    assert_eq!(h.spilled(), [stone, stone]);
}
