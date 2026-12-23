use std::time::Duration;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockPos, DamageCause, GameMode, Inventory, InventoryAction, ItemStack,
    Vitals,
};
use voxelith_protocol::*;
use voxelith_server::{ItemBody, PlayerVitals, ServerPlugin};

use super::harness::Harness;

impl Harness {
    /// Start on an isolated floor, with a clear shaft for validated falls.
    fn shaft() -> Self {
        let mut h = Self::playing(1);
        h.movement_fixture();
        h
    }

    /// Inspect the actual authoritative simulation, independent of replication delay.
    // Eating tests also inspect the authoritative meters before replication.
    pub(super) fn survival(&mut self) -> Mut<'_, PlayerVitals> {
        let world = self.server.world_mut();
        world
            .query::<&mut PlayerVitals>()
            .single_mut(world)
            .expect("one survival player")
    }

    /// Climb in accepted increments and land at the shaft floor.
    fn fall(&mut self, height: i32) {
        for y in 1..=height {
            self.move_to(self.spawn + DVec3::Y * f64::from(y));
        }
        self.move_to(self.spawn);
        assert!(self.received::<Correction>(0).is_empty());
    }

    /// Give every storage area a distinct count, including the equipped off-hand.
    fn fill_slots(&mut self) -> Inventory {
        let item = self.content.items.id("base:stick").expect("stick");
        let stack =
            |count| Some(ItemStack::builder().item(item).count(count).build());
        let mut inv = Inventory::default();
        inv.hotbar[9] = stack(1);
        inv.backpack[29] = stack(2);
        inv.craft[8] = stack(3);
        inv.cursor = stack(4);
        inv.offhand = stack(5);
        self.player(0).inventory = inv.clone();
        inv
    }
}

/// Reject spoofed peaks and deliver one private hit while both peers see health.
#[test]
fn fall_from_height_damages_once() {
    let mut h = Harness::playing(2);
    h.movement_fixture();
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
        assert!((12.5..12.6).contains(&vitals.0.health));
    }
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
    assert_eq!(h.drops().len(), 5);
}

/// Fluid cancels both a wet landing and a peak above a later dry landing.
#[test]
fn landing_in_water_no_damage() {
    let mut h = Harness::shaft();
    let water = h.content.blocks.id("base:water-fresh").unwrap();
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
        Vitals::MAX_HEALTH.to_bits()
    );
}

/// The exposed top eighth is breathable until another fluid cell covers it.
#[test]
fn drowning_after_air_runs_out() {
    let mut h = Harness::shaft();
    let water = h.content.blocks.id("base:water-fresh").unwrap();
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
    assert_eq!(h.drops().len(), 5);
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
    let mut tool = ItemStack::fresh(
        h.content.items.id("base:stone-axe").unwrap(),
        1,
        &h.content,
    )
    .unwrap();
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
    let mut meta = h.save.metadata();
    meta["rules"]["death_penalty"] = "keep".into();
    h.save.write_metadata(&meta);
    drop(h.server);
    let mut h = Harness::open(h.save, 1);
    h.hello(0, PROTOCOL_VERSION);
    h.pump_until(
        |h| h.received::<ChunkData>(0).len() == Harness::chunks_for(1),
        300,
    );
    h.movement_fixture();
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
    assert_eq!(query.iter(world).count(), 5);
    for mut body in query.iter_mut(world) {
        // The server restores the merge policy from the chunk snapshot.
        assert!(body.keep_separate);
        assert!(body.age >= Duration::from_secs(900));
        assert_eq!(body.lifetime(), Duration::from_secs(1800));
        body.age = body.lifetime().checked_sub(ServerPlugin::TICK * 2).unwrap();
    }
    h.pump(1);
    assert_eq!(query.iter(h.server.world()).count(), 5);
    h.pump(1);
    assert_eq!(query.iter(h.server.world()).count(), 0);
}

/// The open inventory's transient slots must be drained exactly once.
#[test]
fn death_drops_cursor_and_craft_grid() {
    let mut h = Harness::shaft();
    h.fill_slots();
    h.fall(20);
    let mut counts: Vec<_> = h.drops().iter().map(|d| d.stack.count).collect();
    counts.sort_unstable();
    assert_eq!(counts, [1, 2, 3, 4, 5]);
    let inv = &h.player(0).inventory;
    assert!(inv.cursor.is_none() && inv.craft.iter().all(Option::is_none));
}

/// The respawn tick must publish the exact initial meters and one snap.
#[test]
fn respawn_restores_vitals_at_spawn() {
    let mut h = Harness::shaft();
    h.fall(20);
    h.send(0, Respawn);
    h.pump(2);
    assert_eq!(h.survival().vitals, Vitals::respawned());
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
        Vitals::MAX_HEALTH.to_bits()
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
    assert_eq!(h.survival().vitals, Vitals::respawned());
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
            PlayerMove(PlayerPose {
                position: h.spawn + DVec3::X * (stride * f64::from(step)),
                yaw: 0.,
                pitch: 0.,
            }),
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
            PlayerMove(PlayerPose {
                position: h.spawn
                    + DVec3::X
                        * (PlayerPose::SPRINT_SPEED * f64::from(step)
                            / PlayerPose::MOVEMENT_HZ),
                yaw: 0.,
                pitch: 0.,
            }),
        );
    }
    h.pump(2);
    assert!((h.survival().vitals.satiety - 1499.9375).abs() < 0.001);
    h.pump(1);
    assert!((h.survival().vitals.satiety - 1499.9125).abs() < 0.001);
    h.player(0).mode = GameMode::Creative;
    h.survival().vitals = Vitals::fresh();
    h.fall(20);
    let water = h.content.blocks.id("base:water-fresh").unwrap();
    h.stamp(BlockPos(h.spawn.floor().as_ivec3() + IVec3::Y), water);
    h.pump(430);
    assert_eq!(h.survival().vitals, Vitals::fresh());
    assert!(h.received::<Hurt>(0).is_empty());
}
