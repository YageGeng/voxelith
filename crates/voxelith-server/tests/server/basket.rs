//! Baskets: on the back or on the ground, always with the same contents.
use bevy::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, ChestSlots, ClickButton, GameMode, HeldSlot, Inventory,
    InventoryAction, ItemStack, SlotRef,
};
use voxelith_protocol::{InventoryRequest, InventorySnapshot, MiningTarget};
use voxelith_server::{DropSpawn, ItemBody};

use super::harness::Harness;

impl Harness {
    /// Put a basket with worn tools and old food in it onto a player's back.
    pub(super) fn pack_basket(&mut self, client: usize) -> Inventory {
        let mut axe = self.stack("base:stone-axe", 1);
        axe.durability = Some(3);
        let mut food = self.stack("base:bolete", 4);
        food.spoil = Some(77);
        let basket = self.stack("base:basket", 1);
        let mut player = self.player(client);
        player.inventory.basket = Some(basket);
        player.inventory.bag[0] = Some(axe);
        player.inventory.bag[11] = Some(food);
        player.inventory.clone()
    }

    /// Give the plot a floor, so that a basket can stand there.
    fn stand(&mut self) -> BlockPos {
        let pos = self.plot();
        let granite = self.id("base:granite");
        self.stamp(BlockPos(pos.0 - IVec3::Y), granite);
        self.stamp(pos, BlockId::AIR);
        pos
    }

    /// Read what a container in the world holds.
    fn contents(&self, pos: BlockPos) -> ChestSlots {
        let stored = self.layer(pos).chests.get(&pos.local());
        stored.copied().unwrap_or_default()
    }

    /// Break a block by hand and wait until it is gone.
    fn pull_down(&mut self, client: usize, pos: BlockPos) {
        self.send(client, MiningTarget(Some(pos)));
        self.pump_until(|h| h.block(pos) == BlockId::AIR, 100);
        self.send(client, MiningTarget(None));
        self.pump(2);
    }
}

/// The ground and the back exchange the very same stacks, in either mode.
#[test]
fn baskets_go_down_and_up_unchanged() {
    for mode in [GameMode::Survival, GameMode::Creative] {
        let mut h = Harness::playing(1);
        let pos = h.stand();
        let before = h.pack_basket(0);
        h.player(0).mode = mode;
        h.place(0, pos, HeldSlot::Basket);
        h.pump(2);
        assert_eq!(h.block(pos), h.id("base:basket"));
        assert_eq!(h.contents(pos).0[..12], before.bag);
        assert_eq!(h.player(0).inventory, Inventory::default());
        // It opens like any other container.
        h.send(
            0,
            InventoryRequest {
                seq: 1,
                action: InventoryAction::OpenChest(pos),
                chest: None,
            },
        );
        h.pump(2);
        let shown = |h: &Harness| {
            h.received::<InventorySnapshot>(0).last().unwrap().chest
        };
        let view = shown(&h).expect("open basket");
        assert_eq!(view.slots, h.contents(pos));
        h.pull_down(0, pos);
        assert_eq!(h.player(0).inventory, before, "{mode:?}");
        assert_eq!(h.contents(pos), ChestSlots::default());
        assert_eq!(shown(&h), None);
        assert!(h.drops().is_empty(), "{mode:?}");
        let sent = h.received::<InventorySnapshot>(0).last().unwrap();
        assert_eq!(sent.inventory, before);
    }
}

/// Every reason against a block in a cell also keeps the basket on the back.
#[test]
fn baskets_follow_the_rules_of_blocks() {
    let mut h = Harness::playing(1);
    let pos = h.stand();
    let before = h.pack_basket(0);
    let air = BlockPos(pos.0 + IVec3::Y);
    let far = BlockPos(pos.0 + IVec3::X * 20);
    let deep = BlockPos(IVec3::new(pos.0.x, -1, pos.0.z));
    let below = BlockPos(pos.0 - IVec3::Y);
    let body = BlockPos(h.spawn.floor().as_ivec3());
    for target in [air, far, deep, below, body] {
        h.place(0, target, HeldSlot::Basket);
        h.pump(2);
        assert_eq!(h.player(0).inventory, before, "{target:?}");
    }
    // Neither can it be put down twice, nor by somebody who has none.
    h.place(0, pos, HeldSlot::Basket);
    let second = BlockPos(pos.0 + IVec3::Z);
    h.stamp(BlockPos(second.0 - IVec3::Y), h.id("base:granite"));
    h.stamp(second, BlockId::AIR);
    h.place(0, second, HeldSlot::Basket);
    h.pump(2);
    assert_eq!(h.block(pos), h.id("base:basket"));
    assert_eq!(h.block(second), BlockId::AIR);
}

/// With a basket on the back, or without a floor, the other one falls apart.
#[test]
fn spare_baskets_spill() {
    for support in [false, true] {
        let mut h = Harness::playing(1);
        let pos = h.stand();
        let packed = h.pack_basket(0);
        h.place(0, pos, HeldSlot::Basket);
        h.pump(2);
        let mut expected = vec![
            ("base:basket", 1),
            ("base:bolete", 4),
            ("base:stone-axe", 1),
        ];
        let back = Some(h.stack("base:basket", 1));
        if support {
            h.player(0).mode = GameMode::Creative;
            h.pull_down(0, BlockPos(pos.0 - IVec3::Y));
        } else {
            h.player(0).inventory.basket = back;
            h.pull_down(0, pos);
        }
        assert_eq!(h.block(pos), BlockId::AIR);
        let mut spilled = h.spilled();
        spilled.sort_unstable();
        expected.sort_unstable();
        assert_eq!(spilled, expected, "{support}");
        // The food keeps its age and the tool its wear.
        for stack in packed.bag.into_iter().flatten() {
            assert!(h.drops().iter().any(|drop| drop.stack == stack));
        }
        let worn = h.player(0).inventory.basket;
        assert_eq!(worn, back.filter(|_| !support));
    }
}

/// Two players reach for one basket in the same tick, and only the first gets it.
#[test]
fn two_players_lift_one_basket_once() {
    let mut h = Harness::playing(2);
    let pos = h.stand();
    let before = h.pack_basket(0);
    h.place(0, pos, HeldSlot::Basket);
    h.pump(2);
    for client in 0..2 {
        h.send(client, MiningTarget(Some(pos)));
    }
    h.pump_until(|h| h.block(pos) == BlockId::AIR, 100);
    h.pump(2);
    let mut backs = [0, 1].map(|client| h.player(client).inventory.clone());
    backs.sort_by_key(|inventory| inventory.basket.is_none());
    assert_eq!(backs, [before, Inventory::default()]);
    assert!(h.drops().is_empty());
}

/// An empty basket on the ground is picked up only by a player who has none.
#[test]
fn walking_over_a_basket_wears_it() {
    let mut h = Harness::playing(1);
    h.bare_ground();
    let basket = h.stack("base:basket", 1);
    let spawn = h.spawn;
    h.player(0).inventory.basket = Some(basket);
    h.server.world_mut().write_message(
        DropSpawn::builder()
            .pos(spawn)
            .stack(basket)
            .velocity(Vec3::ZERO)
            .build(),
    );
    h.pump(30);
    let lying = |h: &mut Harness| {
        let world = h.server.world_mut();
        world.query::<&ItemBody>().iter(world).count()
    };
    assert_eq!(lying(&mut h), 1);
    h.player(0).inventory.basket = None;
    h.pump(3);
    assert_eq!(lying(&mut h), 0);
    let expected = Inventory::builder().basket(Some(basket)).build();
    assert_eq!(h.player(0).inventory, expected);
}

/// The basket is saved with its player, or with the chunk in which it stands.
#[test]
fn baskets_survive_a_restart() {
    let mut h = Harness::playing(1);
    let before = h.pack_basket(0);
    let mut h = h.restart();
    assert_eq!(h.player(0).inventory, before);
    // The restart waits for the chunk of this cell.
    let pos = Harness::target(h.spawn);
    h.stamp(BlockPos(pos.0 - IVec3::Y), h.id("base:granite"));
    h.stamp(pos, BlockId::AIR);
    let edge = h.spawn + bevy::math::DVec3::new(2., 0., 0.);
    h.move_player(edge);
    h.place(0, pos, HeldSlot::Basket);
    h.pump(2);
    let mut h = h.restart();
    assert_eq!(h.block(pos), h.id("base:basket"));
    assert_eq!(h.contents(pos).0[..12], before.bag);
    assert_eq!(h.player(0).inventory, Inventory::default());
}

/// Whatever cell a client names, the server answers with the unchanged truth.
#[test]
fn forged_basket_requests_change_nothing() {
    let mut h = Harness::playing(1);
    let before = h.pack_basket(0);
    let click = |slot| InventoryAction::Click {
        slot,
        button: ClickButton::Left,
        shift: false,
    };
    let basket = before.basket.map(|stack: ItemStack| stack.item).unwrap();
    for (seq, action) in [
        click(SlotRef::BasketCell(12)),
        click(SlotRef::BasketCell(255)),
        click(SlotRef::Basket),
        InventoryAction::Throw {
            slot: SlotRef::Basket,
            all: true,
        },
        InventoryAction::Swap {
            slot: SlotRef::Hotbar(0),
            with: HeldSlot::Basket,
        },
        InventoryAction::CreativePick(basket),
    ]
    .into_iter()
    .enumerate()
    {
        let seq = seq as u32 + 1;
        h.send(
            0,
            InventoryRequest {
                seq,
                action,
                chest: None,
            },
        );
        h.pump(2);
        let reply = h.received::<InventorySnapshot>(0).last().unwrap();
        assert_eq!((reply.ack, &reply.inventory), (seq, &before));
        assert_eq!(h.player(0).inventory, before);
    }
    assert!(h.drops().is_empty());
}

/// Creative players get no drops, but a second basket still comes out with its contents.
#[test]
fn spare_baskets_spill_in_creative_mode() {
    let mut h = Harness::playing(1);
    let pos = h.stand();
    h.pack_basket(0);
    h.place(0, pos, HeldSlot::Basket);
    h.pump(2);
    h.player(0).mode = GameMode::Creative;
    let worn = Some(h.stack("base:basket", 1));
    h.player(0).inventory.basket = worn;
    h.pull_down(0, pos);
    let mut spilled = h.spilled();
    spilled.sort_unstable();
    let expected = [
        ("base:basket", 1),
        ("base:bolete", 4),
        ("base:stone-axe", 1),
    ];
    assert_eq!(spilled, expected);
    let inventory = &h.player(0).inventory;
    assert_eq!((inventory.basket, inventory.bag), (worn, default()));
}

/// A changed pack can leave more in a basket than it has slots, or turn a part of it into
/// a basket. All of it falls out.
#[test]
fn odd_baskets_stay_on_the_ground() {
    for (cell, code) in [(12, "base:stone"), (1, "base:basket")] {
        let mut h = Harness::playing(1);
        let pos = h.stand();
        h.pack_basket(0);
        h.place(0, pos, HeldSlot::Basket);
        h.pump(2);
        let odd = h.stack(code, 1);
        let layer = h.layer_mut(pos);
        let chest = layer.chests.get_mut(&pos.local()).unwrap();
        assert_eq!(chest.0[cell].replace(odd), None);
        h.pull_down(0, pos);
        let mut spilled = h.spilled();
        spilled.sort_unstable();
        let mut expected = [
            ("base:basket", 1),
            ("base:bolete", 4),
            ("base:stone-axe", 1),
            (code, 1),
        ];
        expected.sort_unstable();
        assert_eq!(spilled, expected);
        assert_eq!(h.player(0).inventory.basket, None);
    }
}
