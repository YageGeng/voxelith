use bevy::{math::DVec3, prelude::*};
use voxelith_climate::{ClimateClock, GameTime};
use voxelith_core::{
    BlockPos, DamageCause, FoodDef, GameMode, HeldSlot, InventoryAction,
    ItemStack, LocalIndex, SlotRef, Vitals,
};
use voxelith_protocol::*;
use voxelith_server::{DropSpawn, WorldClock, WorldSave};

use super::harness::Harness;

impl Harness {
    /// Untargeted main-hand holds still use the selected hotbar stack.
    fn eat(slot: u8) -> HoldUse {
        HoldUse(Some(Hold {
            slot: HeldSlot::Hotbar(slot),
            target: None,
        }))
    }

    /// Put two berries in the selected slot with a known hunger deficit.
    fn berries(spoil: u32) -> Self {
        let mut h = Self::playing(1);
        h.survival().vitals.satiety = 500.;
        let item = h
            .content
            .items
            .id("base:blueberry")
            .expect("berry definition");
        h.player(0).inventory.hotbar[0] = Some(
            ItemStack::builder()
                .item(item)
                .count(2)
                .spoil(Some(spoil))
                .build(),
        );
        h
    }

    /// Persist a real departure before changing the world time on disk.
    fn offline(mut self, hours: f64) -> Self {
        let time = self.server.world().resource::<WorldClock>().time();
        self.clients.clear();
        self.pump_until(
            |h| h.save.0.world_dir.join("players/Player0.json").is_file(),
            300,
        );
        let saved = self
            .server
            .world()
            .resource::<WorldSave>()
            .load_player("Player0")
            .expect("read player save")
            .expect("departure saved");
        assert_eq!(saved.last_spoil_hour, time.whole_hours());
        self.reopen_at(time.total_hours + hours)
    }
}

/// One transport frame precedes exactly thirty fixed ticks and one private update.
#[test]
fn eating_still_works_via_holduse() {
    let mut h = Harness::berries(0);
    h.send(0, HoldUse(None));
    h.send(0, Harness::eat(0));
    h.pump(30);
    assert_eq!(h.player(0).inventory.hotbar[0].unwrap().count, 2);
    assert_eq!(h.received::<InventorySnapshot>(0).len(), 1);
    h.pump(1);
    assert!((h.survival().vitals.satiety - (600. - 31. * 0.025)).abs() < 0.001);
    assert_eq!(h.player(0).inventory.hotbar[0].unwrap().count, 1);
    h.pump(3);
    assert_eq!(h.received::<InventorySnapshot>(0).len(), 2);
    assert_eq!(
        h.received::<InventorySnapshot>(0)[1].inventory.hotbar[0]
            .unwrap()
            .count,
        1
    );

    // Creative mode consumes food without restoring a deficit or requiring one.
    h.player(0).mode = GameMode::Creative;
    let before = h.survival().vitals.satiety;
    h.player(0).inventory.hotbar[0].as_mut().unwrap().count = 2;
    h.send(0, Harness::eat(0));
    h.pump(31);
    assert_eq!(h.player(0).inventory.hotbar[0].unwrap().count, 1);
    assert_eq!(h.survival().vitals.satiety.to_bits(), before.to_bits());
    h.survival().vitals.satiety = Vitals::MAX_SATIETY;
    h.send(0, Harness::eat(0));
    h.pump(31);
    assert!(h.player(0).inventory.hotbar[0].is_none());
    assert_eq!(
        h.survival().vitals.satiety.to_bits(),
        Vitals::MAX_SATIETY.to_bits()
    );
}

/// Eating uses off-hand freshness, repeats until empty and never switches hands.
#[test]
fn eating_from_the_offhand() {
    let mut h = Harness::berries(0);
    let main = h.player(0).inventory.hotbar[0].unwrap();
    let mut stale = main;
    stale.spoil = Some((72 + 24) * 60);
    h.player(0).inventory.offhand = Some(stale);
    h.send(
        0,
        HoldUse(Some(Hold {
            slot: HeldSlot::Offhand,
            target: None,
        })),
    );
    let bite = Harness::ticks(FoodDef::BITE_DURATION);
    h.pump(1 + bite);
    assert_eq!(h.player(0).inventory.offhand.unwrap().count, 1);
    assert!((h.survival().vitals.satiety - (550. - 31. * 0.025)).abs() < 0.001);
    h.pump(2 * bite);
    assert_eq!(h.player(0).inventory.offhand, None);
    assert_eq!(h.player(0).inventory.hotbar[0], Some(main));
    assert_eq!(
        h.received::<InventorySnapshot>(0)
            .last()
            .unwrap()
            .inventory
            .offhand,
        None
    );
}

/// Selection and use travel separately, but a bite may only advance in the selected cell.
#[test]
fn hold_checks_the_selection_applied_this_tick() {
    let mut h = Harness::berries(0);
    h.player(0).inventory.hotbar.swap(0, 1);
    let bite = Harness::ticks(FoodDef::BITE_DURATION);
    // An unselected stack is not usable and cannot leave a dormant hold behind.
    h.send(0, Harness::eat(1));
    h.pump(2);
    h.player(0).inventory.selected = 1;
    h.pump(bite);
    assert_eq!(h.player(0).inventory.hotbar[1].unwrap().count, 2);
    // A real selection and press arriving together should work on the first try.
    h.player(0).inventory.selected = 0;
    h.send(
        0,
        InventoryRequest {
            seq: 1,
            action: InventoryAction::Select(1),
            chest: None,
        },
    );
    h.send(0, Harness::eat(1));
    h.pump(1 + bite);
    assert_eq!(h.player(0).inventory.selected, 1);
    assert_eq!(h.player(0).inventory.hotbar[1].unwrap().count, 1);
}

/// Only changing the held item or its selected slot interrupts a bite.
#[test]
fn hold_follows_its_own_hand() {
    let mut h = Harness::berries(0);
    let berries = h.player(0).inventory.hotbar[0];
    h.player(0).inventory.offhand = berries;
    let eat = HoldUse(Some(Hold {
        slot: HeldSlot::Offhand,
        target: None,
    }));
    let swap = InventoryAction::Swap {
        slot: SlotRef::Backpack(0),
        with: HeldSlot::Offhand,
    };
    h.send(0, eat);
    h.pump(16);
    // Two inventory requests within one tick still interrupt the original hold.
    for seq in [1, 2] {
        h.send(
            0,
            InventoryRequest {
                seq,
                action: swap.clone(),
                chest: None,
            },
        );
    }
    h.pump(32);
    assert_eq!(h.player(0).inventory.offhand, berries);
    assert_eq!(h.player(0).inventory.backpack[0], None);
    assert_eq!(h.received::<InventorySnapshot>(0).last().unwrap().ack, 2);

    h.send(0, eat);
    h.pump(16);
    h.send(
        0,
        InventoryRequest {
            seq: 3,
            action: InventoryAction::Select(1),
            chest: None,
        },
    );
    h.pump(15);
    assert_eq!(h.player(0).inventory.offhand.unwrap().count, 1);
    assert_eq!(h.player(0).inventory.hotbar[0], berries);
    // Replacing the other hand during a main-hand bite also leaves progress intact.
    h.player(0).inventory.selected = 0;
    h.send(0, Harness::eat(0));
    h.pump(16);
    h.send(
        0,
        InventoryRequest {
            seq: 4,
            action: swap,
            chest: None,
        },
    );
    h.pump(15);
    assert_eq!(h.player(0).inventory.hotbar[0].unwrap().count, 1);
    assert_eq!(h.player(0).inventory.offhand, None);
    assert_eq!(h.player(0).inventory.backpack[0].unwrap().count, 1);
}

/// The off-hand is aged across a real save and rejoin just like the hotbar.
#[test]
fn offhand_food_spoils() {
    let mut h = Harness::berries(120 * 60 - 1);
    let inv = &mut h.player(0).inventory;
    inv.offhand = inv.hotbar[0].take();
    let h = h.offline(2.);
    let inv = &h.received::<InventorySnapshot>(0)[0].inventory;
    let rot = ItemStack::fresh(
        h.content.items.id("base:rot").unwrap(),
        2,
        &h.content,
    );
    assert_eq!(inv.offhand, rot);
    assert_eq!(inv.hotbar[0], None);
}

/// A single press lasts until the selected food runs out.
#[test]
fn one_hold_eats_successive_bites() {
    let mut h = Harness::berries(0);
    h.player(0).inventory.hotbar[0].as_mut().unwrap().count = 3;
    h.send(0, Harness::eat(0));
    let bite = Harness::ticks(FoodDef::BITE_DURATION);
    h.pump(1 + bite);
    assert_eq!(h.player(0).inventory.hotbar[0].unwrap().count, 2);
    h.pump(bite);
    assert_eq!(h.player(0).inventory.hotbar[0].unwrap().count, 1);
    h.pump(bite);
    assert!(h.player(0).inventory.hotbar[0].is_none());
    assert!((h.survival().vitals.satiety - (800. - 91. * 0.025)).abs() < 0.001);
}

/// Retransmitting a hold must neither reset progress nor override a later release.
#[test]
fn repeated_hold_keeps_progress_until_release() {
    let mut h = Harness::berries(0);
    let bite = Harness::ticks(FoodDef::BITE_DURATION);
    for _ in 0..bite {
        h.send(0, Harness::eat(0));
        h.pump(1);
    }
    h.send(0, HoldUse(None));
    h.pump(1);
    assert_eq!(h.player(0).inventory.hotbar[0].unwrap().count, 1);
    h.pump(bite);
    assert_eq!(h.player(0).inventory.hotbar[0].unwrap().count, 1);
}

/// Switching between identical stacks still cancels the first attempt.
#[test]
fn eating_cancelled_when_slot_changes() {
    let mut h = Harness::berries(0);
    let berries = h.player(0).inventory.hotbar[0];
    h.player(0).inventory.hotbar[1] = berries;
    h.send(0, Harness::eat(0));
    h.pump(20);
    h.send(
        0,
        InventoryRequest {
            seq: 1,
            action: InventoryAction::Select(1),
            chest: None,
        },
    );
    h.pump(20);
    assert_eq!(h.player(0).inventory.hotbar[..2], [berries; 2]);
    h.send(0, Harness::eat(1));
    h.send(0, HoldUse(None));
    h.pump(32);
    assert_eq!(h.player(0).inventory.hotbar[1], berries);
    // Replacing the food in place must not transfer progress.
    h.send(0, Harness::eat(1));
    h.pump(20);
    let bolete = h.content.items.id("base:bolete").unwrap();
    h.player(0).inventory.hotbar[1].as_mut().unwrap().item = bolete;
    h.pump(20);
    assert_eq!(h.player(0).inventory.hotbar[1].unwrap().count, 2);
    // A kept stack may outlive its owner, but an attempt must not survive death.
    h.send(0, Harness::eat(1));
    h.pump(20);
    h.survival().vitals.dead = Some(DamageCause::Fall);
    h.send(0, Respawn);
    h.pump(20);
    assert_eq!(h.player(0).inventory.hotbar[1].unwrap().count, 2);
}

/// The final few points of hunger still cost a whole berry.
#[test]
fn eating_clamps_to_max() {
    let mut h = Harness::berries(0);
    h.survival().vitals.satiety = Vitals::MAX_SATIETY - 1.;
    h.send(0, Harness::eat(0));
    h.pump(31);
    assert_eq!(
        h.survival().vitals.satiety.to_bits(),
        Vitals::MAX_SATIETY.to_bits()
    );
    assert_eq!(h.player(0).inventory.hotbar[0].unwrap().count, 1);
    // Filling the meter releases the hold even when hunger resumes next tick.
    h.pump(30);
    assert_eq!(h.player(0).inventory.hotbar[0].unwrap().count, 1);
    // Fill the meter immediately before the request reaches the server.
    h.send(0, Harness::eat(0));
    h.pump(1);
    h.survival().vitals.satiety = Vitals::MAX_SATIETY;
    h.pump(31);
    assert_eq!(h.player(0).inventory.hotbar[0].unwrap().count, 1);
}

/// Halfway through the decay period a berry restores only fifty points.
#[test]
fn stale_food_gives_reduced_satiety() {
    let mut h = Harness::berries((72 + 24) * 60);
    h.send(0, Harness::eat(0));
    h.pump(31);
    assert!((h.survival().vitals.satiety - (550. - 31. * 0.025)).abs() < 0.001);
}

/// Admission includes every storage area in the very first private snapshot.
#[test]
fn offline_inventory_spoils_on_rejoin() {
    let mut h = Harness::berries(7);
    let inv = &mut h.player(0).inventory;
    inv.backpack[29] = inv.hotbar[0];
    inv.craft[8] = inv.hotbar[0];
    inv.cursor = inv.hotbar[0];
    // Offline aging must use the same sampled temperature in either hand.
    inv.offhand = inv.hotbar[0];
    let h = h.offline(2.);
    let [snapshot] = h.received::<InventorySnapshot>(0) else {
        panic!("expected one snapshot")
    };
    let inv = &snapshot.inventory;
    let berry = inv.hotbar[0].unwrap();
    // Independently sample the saved pose using the weather inputs from admission.
    let welcome = &h.received::<Welcome>(0)[0];
    let clock = ClimateClock::new(
        welcome.climate_seed,
        welcome.calendar,
        welcome.polar_equator_distance,
    );
    let pos = BlockPos(welcome.pose.position.floor().as_ivec3());
    let grid = h.generator().column_climate(pos.chunk().0.xz());
    let (x, _, z) = pos.local().xyz();
    let index = LocalIndex::column_index(x, z);
    let temperature = clock.instant(&welcome.time).temperature(
        ClimateClock::mean_at(grid.temperature[index], pos.0.y),
        grid.rainfall[index],
        &clock.latitude(pos.0.z),
    );
    assert_eq!(
        berry.spoil.unwrap() as i32 - 7,
        (120. * FoodDef::rate(temperature)).round() as i32
    );
    assert_eq!(
        [inv.backpack[29], inv.craft[8], inv.cursor, inv.offhand],
        [Some(berry); 4]
    );
}

/// Reload a high-altitude drop from its saved hour and preserve the stack size.
#[test]
fn unloaded_drops_spoil_on_load() {
    let mut h = Harness::berries(11);
    let pos = DVec3::new(h.spawn.x, 380., h.spawn.z);
    let layer = BlockPos(pos.floor().as_ivec3()).chunk();
    let stack = h.player(0).inventory.hotbar[0].unwrap();
    h.server.world_mut().write_message(
        DropSpawn::builder()
            .pos(pos)
            .stack(stack)
            .velocity(Vec3::ZERO)
            .build(),
    );
    h.pump(1);
    h.clients.clear();
    h.pump_until(
        |h| {
            h.save.chunk_path(layer).is_file()
                && h.save.0.world_dir.join("players/Player0.json").is_file()
        },
        300,
    );
    let chunk = h
        .server
        .world()
        .resource::<WorldSave>()
        .load_chunk(layer, &h.content)
        .unwrap()
        .unwrap();
    // Fractional save time must not advance food before the next hour.
    assert_eq!(
        chunk.saved_time.floor() as i64,
        GameTime::NEW_WORLD.whole_hours()
    );
    let mut h = h.reopen_at(GameTime::NEW_WORLD.total_hours + 3.);
    let world = h.server.world_mut();
    let drop = world.query::<&DroppedItem>().single(world).unwrap();
    assert_eq!(drop.stack.spoil, Some(11 + 3 * 6));
    assert_eq!(drop.stack.count, 2);
}

/// Even the coldest possible elapsed minutes exceed u32 without wrapping.
#[test]
fn long_offline_spoils_to_rot_without_overflow() {
    let mut h = Harness::berries(5).offline(f64::from(u32::MAX) + 1.);
    let stack = h.player(0).inventory.hotbar[0].unwrap();
    assert_eq!(stack.item, h.content.items.id("base:rot").unwrap());
    assert_eq!((stack.count, stack.spoil), (2, None));
}

/// A polar drop and a temperate inventory cross the same single hour boundary.
#[test]
fn cold_column_spoils_slower() {
    // Use fifty fixed ticks per hour so two boundaries fit before any autosave.
    let initial = Harness::connected(1);
    let mut metadata = initial.save.metadata();
    metadata["rules"]["calendar"]["minutes_per_day"] = 1.0.into();
    initial.save.write_metadata(&metadata);
    drop(initial.server);
    let mut h = Harness::open(initial.save, 1);
    h.hello(0, PROTOCOL_VERSION);
    h.pump(3);
    let stack = ItemStack::builder()
        .item(h.content.items.id("base:blueberry").unwrap())
        .count(2)
        .spoil(Some(0))
        .build();
    h.player(0).inventory.hotbar[0] = Some(stack);
    // Extra stacks, including the off-hand, must not cause another snapshot.
    let mut stale = stack;
    stale.spoil = Some(120 * 60 - 1);
    h.player(0).inventory.cursor = Some(stale);
    h.player(0).inventory.offhand = Some(stale);
    // Outside the subscription the entity waits for terrain and stays at this site.
    h.server.world_mut().write_message(
        DropSpawn::builder()
            .pos(DVec3::new(0., 380., -30_000.))
            .stack(stack)
            .velocity(Vec3::ZERO)
            .build(),
    );
    h.pump(50);
    let warm = h.player(0).inventory.hotbar[0].unwrap().spoil.unwrap();
    let world = h.server.world_mut();
    let cold = world
        .query::<&DroppedItem>()
        .single(world)
        .unwrap()
        .stack
        .spoil
        .unwrap();
    assert_eq!(cold, 6);
    assert!(warm > cold);
    let rot = h.content.items.id("base:rot").unwrap();
    assert_eq!(h.player(0).inventory.cursor.unwrap().item, rot);
    assert_eq!(
        h.received::<InventorySnapshot>(0)[1]
            .inventory
            .offhand
            .unwrap()
            .item,
        rot
    );
    assert_eq!(h.received::<InventorySnapshot>(0).len(), 2);
    // Only the nonperishable rot remains at the second hour.
    h.player(0).inventory.hotbar[0] = None;
    h.pump(50);
    assert_eq!(h.received::<InventorySnapshot>(0).len(), 2);
}
