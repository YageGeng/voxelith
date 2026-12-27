use std::time::Duration;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockPos, ChestSlots, ClickButton, DamageCause, GameMode, Inventory,
    InventoryAction, ItemStack, SlotRef, Vitals,
};
use voxelith_protocol::*;
use voxelith_server::{ItemBody, ServerPlugin};

use super::harness::Harness;

impl Harness {
    /// Start on an isolated floor, with a clear shaft for validated falls.
    pub(super) fn shaft() -> Self {
        let mut h = Self::playing(1);
        h.bare_ground();
        h
    }

    /// Climb in accepted increments and land at the shaft floor.
    pub(super) fn fall(&mut self, height: i32) {
        for y in 1..=height {
            self.move_to(self.spawn + DVec3::Y * f64::from(y));
        }
        self.move_to(self.spawn);
        assert!(self.received::<Correction>(0).is_empty());
    }

    /// Give every storage area a distinct count, including the off-hand and the basket.
    fn fill_slots(&mut self) -> Inventory {
        let item = self.item("base:stick");
        let stack =
            |count| Some(ItemStack::builder().item(item).count(count).build());
        let mut inv = Inventory::default();
        inv.hotbar[9] = stack(1);
        inv.backpack[29] = stack(2);
        inv.craft[8] = stack(3);
        inv.cursor = stack(4);
        inv.offhand = stack(5);
        inv.bag[11] = stack(6);
        inv.basket = Some(self.stack("base:basket", 1));
        self.player(0).inventory = inv.clone();
        inv
    }
}

/// Reject spoofed peaks and deliver one private hit while both peers see health.
#[test]
fn fall_from_height_damages_once() {
    let mut h = Harness::playing(2);
    h.bare_ground();
    h.move_to(h.spawn + DVec3::Y * 100.);
    assert_eq!(h.received::<Correction>(0).len(), 1);
    for y in [1., 2., 3., 4., 5., 6., 0., 0.] {
        h.move_to(h.spawn + DVec3::Y * y);
    }
    h.pump(3);
    assert_eq!(
        h.received::<Hurt>(0),
        [Hurt {
            cause: DamageCause::Fall
        }]
    );
    assert!(h.received::<Hurt>(1).is_empty());
    for client in &mut h.clients {
        let world = client.world_mut();
        let (_, vitals) = world
            .query::<(&PlayerName, &ReplicatedVitals)>()
            .iter(world)
            .find(|(name, _)| name.0 == "Player0")
            .unwrap();
        assert!((12.5..=12.6).contains(&vitals.0.health));
    }
}

/// Hunger drains on every tick, but peers only hear about whole points.
#[test]
fn idle_meters_replicate_rarely() {
    let mut h = Harness::shaft();
    let mut meters = h.server.world_mut().query::<Ref<'_, ReplicatedVitals>>();
    let mut changes = std::collections::HashSet::new();
    for _ in 0..Harness::ticks(Duration::from_secs(4)) {
        h.pump(1);
        let meter = meters.single(h.server.world()).unwrap();
        changes.insert(meter.last_changed().get());
    }
    // Two points in four seconds after the state at the start.
    assert_eq!(changes.len(), 3);
    assert!(h.survival().vitals.satiety < Vitals::MAX_SATIETY - 2.);
}

/// A nonlethal landing and lethal hunger tick must both reach the owner in order.
#[test]
fn landing_and_starvation_resolve_together() {
    let mut h = Harness::shaft();
    for y in 1..=6 {
        h.move_to(h.spawn + DVec3::Y * f64::from(y));
    }
    h.fill_slots();
    h.survival().vitals = Vitals::builder()
        .health(3.)
        .satiety(0.)
        .air(Vitals::MAX_AIR)
        .build();
    // The landing consumes the final 2 of 100 ticks before starvation.
    h.pump(98);
    h.move_to(h.spawn);
    assert_eq!(h.survival().vitals.dead, Some(DamageCause::Starvation));
    h.pump(3);
    assert_eq!(
        h.received::<Hurt>(0),
        [
            Hurt {
                cause: DamageCause::Fall
            },
            Hurt {
                cause: DamageCause::Starvation
            },
        ]
    );
    assert_eq!(h.drops().len(), 7);
}

/// Fluid cancels both a wet landing and a peak above a later dry landing.
#[test]
fn landing_in_water_no_damage() {
    let mut h = Harness::shaft();
    let water = h.id("base:water-fresh");
    let feet = BlockPos(h.spawn.floor().as_ivec3());
    h.stamp(feet, water);
    h.fall(8);
    h.stamp(feet, voxelith_core::BlockId::AIR);
    h.stamp(BlockPos(feet.0 + IVec3::Y), water);
    for y in [1., 2., 3., 4., 5., 6., 1., 0.] {
        h.move_to(h.spawn + DVec3::Y * y);
    }
    assert!(h.received::<Hurt>(0).is_empty());
    assert_eq!(
        h.survival().vitals.health.to_bits(),
        Vitals::BASE_HEALTH.to_bits()
    );
}

/// The exposed top eighth is breathable until another fluid cell covers it.
#[test]
fn drowning_after_air_runs_out() {
    let mut h = Harness::shaft();
    let water = h.id("base:water-fresh");
    let eye = (h.spawn + DVec3::Y * PlayerPose::EYE_HEIGHT)
        .floor()
        .as_ivec3();
    h.stamp(BlockPos(eye), water);
    h.move_to(h.spawn + DVec3::Y * 0.3);
    h.pump(5);
    assert_eq!(h.survival().vitals.air.to_bits(), Vitals::MAX_AIR.to_bits());
    h.stamp(BlockPos(eye + IVec3::Y), water);
    h.pump(Harness::ticks(Duration::from_secs(20)));
    assert!(h.survival().vitals.air < 0.001);
    assert!(h.received::<Hurt>(0).is_empty());
    h.pump(21);
    assert_eq!(
        h.received::<Hurt>(0),
        [Hurt {
            cause: DamageCause::Drowning
        }]
    );
}

/// A dead owner cannot pick up their own drops or move away.
#[test]
fn death_drops_inventory_when_configured() {
    let mut h = Harness::shaft();
    h.fill_slots();
    h.fall(20);
    h.move_to(h.spawn + DVec3::Y);
    h.pump(12);
    assert_eq!(h.survival().vitals.dead, Some(DamageCause::Fall));
    // The queued lethal hit is reported once even though passive updates stop.
    assert_eq!(
        h.received::<Hurt>(0),
        [Hurt {
            cause: DamageCause::Fall
        }]
    );
    assert_eq!(h.player(0).inventory, Inventory::default());
    // Every storage area spills once, including the cursor and the crafting grid.
    let mut counts: Vec<_> = h.drops().iter().map(|d| d.stack.count).collect();
    counts.sort_unstable();
    assert_eq!(counts, [1, 1, 2, 3, 4, 5, 6]);
    assert!(h.drops().iter().all(|d| d.pos == h.spawn));
    let world = h.server.world_mut();
    assert_eq!(
        world.query::<&PlayerPose>().single(world).unwrap().position,
        h.spawn
    );
}

/// The death penalty drains the off-hand exactly once and preserves tool wear.
#[test]
fn death_drops_the_offhand() {
    let mut h = Harness::shaft();
    let mut tool = h.stack("base:stone-axe", 1);
    tool.durability = Some(3);
    h.player(0).inventory.offhand = Some(tool);
    h.fall(20);
    h.pump(12);
    assert_eq!(h.survival().vitals.dead, Some(DamageCause::Fall));
    assert_eq!(h.player(0).inventory.offhand, None);
    let [drop] = h.drops() else {
        panic!("expected one off-hand drop")
    };
    assert_eq!(drop.stack, tool);
    assert!(drop.keep_separate);
}

/// Reopen the actual world configuration and reject even cursor throws while dead.
#[test]
fn death_keeps_inventory_when_keep() {
    let h = Harness::connected(1);
    h.save.set_metadata("/rules/death_penalty", "keep");
    drop(h.server);
    let mut h = Harness::enter(h.save, 1);
    h.bare_ground();
    let inv = h.fill_slots();
    h.fall(20);
    h.send(
        0,
        InventoryRequest {
            seq: 1,
            action: InventoryAction::DropCursor { all: true },
            chest: None,
        },
    );
    h.pump(3);
    assert_eq!(h.survival().vitals.dead, Some(DamageCause::Fall));
    assert_eq!(h.player(0).inventory, inv);
    assert!(h.drops().is_empty());
}

/// Merge passes and chunk eviction must preserve separate, long-lived stacks.
#[test]
fn death_drops_do_not_merge_and_last_1800_s() {
    let mut h = Harness::shaft();
    h.fill_slots();
    h.fall(20);
    h.pump(20);
    // Cross the ordinary lifetime before restoring from the chunk snapshot.
    let world = h.server.world_mut();
    for mut body in world.query::<&mut ItemBody>().iter_mut(world) {
        body.age = Duration::from_secs(900);
    }
    h.round_trip();
    h.pump(20);
    let world = h.server.world_mut();
    let mut query = world.query_filtered::<&mut ItemBody, With<DroppedItem>>();
    // The off-hand drop has the same extended lifetime as every other stack.
    assert_eq!(query.iter(world).count(), 7);
    for mut body in query.iter_mut(world) {
        // The server restores the merge policy from the chunk snapshot.
        assert!(body.keep_separate);
        assert!(body.age >= Duration::from_secs(900));
        assert_eq!(body.lifetime(), Duration::from_secs(1800));
        body.age = body.lifetime().checked_sub(ServerPlugin::TICK * 2).unwrap();
    }
    h.pump(1);
    assert_eq!(query.iter(h.server.world()).count(), 7);
    h.pump(1);
    assert_eq!(query.iter(h.server.world()).count(), 0);
}

/// The respawn tick must publish the exact initial meters and one snap.
#[test]
fn respawn_restores_vitals_at_spawn() {
    let mut h = Harness::shaft();
    h.fall(20);
    h.send(0, Respawn);
    h.pump(2);
    assert_eq!(h.survival().vitals, Vitals::fresh().respawned());
    assert_eq!(
        h.received::<Correction>(0),
        [Correction { position: h.spawn }]
    );
    h.send(0, Respawn);
    h.pump(2);
    assert_eq!(h.received::<Correction>(0).len(), 1);
}

/// Starve in midair with a live peak and submit a stale move alongside respawn.
#[test]
fn respawn_teleport_is_not_a_fall() {
    let mut h = Harness::shaft();
    for y in 1..=10 {
        h.move_to(h.spawn + DVec3::Y * f64::from(y));
    }
    h.survival().vitals =
        Vitals::builder().health(0.5).satiety(0.).air(20.).build();
    h.pump(101);
    assert_eq!(h.survival().vitals.dead, Some(DamageCause::Starvation));
    h.send(0, Respawn);
    h.move_to(h.spawn + DVec3::Y * 11.);
    let world = h.server.world_mut();
    assert_eq!(
        world.query::<&PlayerPose>().single(world).unwrap().position,
        h.spawn
    );
    h.move_to(h.spawn);
    assert_eq!(
        h.received::<Correction>(0),
        [Correction { position: h.spawn }]
    );
    assert_eq!(
        h.received::<Hurt>(0),
        [Hurt {
            cause: DamageCause::Starvation
        }]
    );
    assert_eq!(
        h.survival().vitals.health.to_bits(),
        Vitals::BASE_HEALTH.to_bits()
    );
}

/// A disk-backed rejoin preserves the death screen until explicitly dismissed.
#[test]
fn dead_state_persists_across_rejoin() {
    let mut h = Harness::shaft();
    h.fall(20);
    let mut h = h.restart();
    assert_eq!(h.survival().vitals.dead, Some(DamageCause::Fall));
    h.send(0, Respawn);
    h.pump(2);
    assert_eq!(h.survival().vitals, Vitals::fresh().respawned());
}

/// Two server ticks of walking can arrive together without a sprint.
#[test]
fn six_walking_samples_in_one_tick_drain_at_walk_rate() {
    let mut h = Harness::shaft();
    h.survival().vitals = Vitals::fresh();
    let stride = PlayerPose::WALK_SPEED / PlayerPose::MOVEMENT_HZ;
    for step in 1..=6 {
        h.send(
            0,
            PlayerMove(
                PlayerPose::builder()
                    .position(h.spawn + DVec3::X * (stride * f64::from(step)))
                    .yaw(0.)
                    .pitch(0.)
                    .build(),
            ),
        );
    }
    // One transport frame and one server movement tick both cost base hunger.
    h.pump(2);
    assert!(h.received::<Correction>(0).is_empty());
    let world = h.server.world_mut();
    let pose = world.query::<&PlayerPose>().single(world).unwrap();
    assert_eq!(pose.position, h.spawn + DVec3::X * (stride * 6.));
    assert!((h.survival().vitals.satiety - 1499.95).abs() < 0.001);
}

/// Whoever is slow in the cold still pays for sprinting, but not for walking.
#[test]
fn a_frozen_sprint_costs_as_much_as_any() {
    for (speed, satiety) in [
        (PlayerPose::SPRINT_SPEED, 1499.9375),
        (PlayerPose::WALK_SPEED, 1499.95),
    ] {
        // Nobody thaws here, whenever the surroundings are looked at.
        let mut h = Harness::winter_night();
        h.pump(10);
        h.survival().vitals = Vitals::fresh();
        h.survival().vitals.chill_hours = 2. * Vitals::CHILL_GRACE_HOURS;
        let stride =
            speed * h.survival().vitals.pace() / PlayerPose::MOVEMENT_HZ;
        assert!(stride * PlayerPose::MOVEMENT_HZ < speed);
        for step in 1..=3 {
            let position = h.spawn + DVec3::X * (stride * f64::from(step));
            h.send(
                0,
                PlayerMove(
                    PlayerPose::builder()
                        .position(position)
                        .yaw(0.)
                        .pitch(0.)
                        .build(),
                ),
            );
        }
        h.pump(2);
        let left = h.survival().vitals.satiety;
        assert!((left - satiety).abs() < 0.001, "{speed}: {left}");
    }
}

/// Creative movement and prolonged submersion must leave every meter untouched.
#[test]
fn creative_mode_no_damage_no_hunger() {
    let mut h = Harness::shaft();
    // Establish the survival baseline for one sprint sample and one idle tick.
    h.survival().vitals = Vitals::fresh();
    // Each 60 Hz sample alone is below a full server tick's walk threshold.
    for step in 1..=3 {
        h.send(
            0,
            PlayerMove(
                PlayerPose::builder()
                    .position(
                        h.spawn
                            + DVec3::X
                                * (PlayerPose::SPRINT_SPEED * f64::from(step)
                                    / PlayerPose::MOVEMENT_HZ),
                    )
                    .yaw(0.)
                    .pitch(0.)
                    .build(),
            ),
        );
    }
    h.pump(2);
    assert!((h.survival().vitals.satiety - 1499.9375).abs() < 0.001);
    h.pump(1);
    assert!((h.survival().vitals.satiety - 1499.9125).abs() < 0.001);
    h.player(0).mode = GameMode::Creative;
    h.survival().vitals = Vitals::fresh();
    h.fall(20);
    let water = h.id("base:water-fresh");
    h.stamp(BlockPos(h.spawn.floor().as_ivec3() + IVec3::Y), water);
    h.pump(430);
    assert_eq!(h.survival().vitals, Vitals::fresh());
    assert!(h.received::<Hurt>(0).is_empty());
}

/// Death takes what is on the cursor before the chest closes, so it lies there as long as
/// everything else that the player had.
#[test]
fn a_fatal_fall_beats_the_closing_chest() {
    let mut h = Harness::shaft();
    let chest = h.plot();
    h.stamp(chest, h.id("base:chest"));
    let gift = h.stack("base:blueberry", 1);
    let mut slots = ChestSlots::default();
    slots.0[0] = Some(gift);
    h.layer_mut(chest).chests.insert(chest.local(), slots);
    // Nothing on the cursor could go back into this bag.
    let stone = Some(h.stack("base:stone", 64));
    let inventory = &mut h.player(0).inventory;
    inventory.hotbar.fill(stone);
    inventory.backpack.fill(stone);
    for y in 1..=6 {
        h.move_to(h.spawn + DVec3::Y * f64::from(y));
    }
    h.survival().vitals.health = 1.;
    h.survival().vitals.satiety = 10.;
    let take = InventoryAction::Click {
        slot: SlotRef::Chest(0),
        button: ClickButton::Left,
        shift: false,
    };
    for (seq, action, chest) in [
        (1, InventoryAction::OpenChest(chest), None),
        (2, take, Some(chest)),
    ] {
        h.send(0, InventoryRequest { seq, action, chest });
        h.pump(2);
    }
    assert_eq!(h.player(0).inventory.cursor, Some(gift));
    h.move_to(h.spawn);
    assert_eq!(h.survival().vitals.dead, Some(DamageCause::Fall));
    assert!(h.drops().len() > 40);
    assert!(h.drops().iter().all(|drop| drop.keep_separate));
    let world = h.server.world_mut();
    let mut items = world.query::<(&DroppedItem, &ItemBody)>();
    let mut gifts = items
        .iter(world)
        .filter(|(item, _)| item.stack.item == gift.item);
    let (_, body) = gifts.next().expect("the gift");
    assert_eq!(body.lifetime(), Duration::from_mins(30));
}
