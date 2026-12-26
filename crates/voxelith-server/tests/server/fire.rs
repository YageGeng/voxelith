use std::time::Duration;

use bevy::{math::DVec3, prelude::*};
use voxelith_climate::{CalendarConfig, ClimateClock, GameTime};
use voxelith_core::{
    BlockId, BlockPos, Chunk, DamageCause, FireState, Hearth, PitTop,
    SEA_LEVEL, WORLD_HEIGHT,
};
use voxelith_protocol::{
    BlockChanged, ColumnClimate, FirePit, Hurt, MiningTarget, PlayerPose,
};
use voxelith_server::{ChunkMap, ServerPlugin, WorldClock, WorldSave};

use super::harness::Harness;

impl Harness {
    /// Select a deterministic wet interval using the exact fields sent to a client.
    pub(super) fn wet_scene(
        snow: bool,
    ) -> (Self, BlockPos, BlockPos, BlockPos) {
        let h = Self::connected(1);
        let mut cell = h.spawn.floor().as_ivec3();
        cell.y = if snow {
            WORLD_HEIGHT - 6
        } else {
            SEA_LEVEL + 4
        };
        let exposed = BlockPos(cell);
        let sheltered = BlockPos(cell + IVec3::X);
        let torch = BlockPos(cell + IVec3::Z);
        let generator = h.generator();
        let clock = ClimateClock::new(generator.climate_seed(), default());
        let sites = [exposed, sheltered, torch].map(|p| {
            let col = p.chunk().0.xz();
            (
                p,
                ColumnClimate::from((col, &generator.column_climate(col))),
            )
        });
        let now = (0..2592)
            .map(f64::from)
            .find(|&start| {
                sites.iter().all(|(p, grid)| {
                    // Find a wet interval on the same decoded grid as both peers.
                    (0..=10).all(|minute| {
                        let time = GameTime {
                            total_hours: start + f64::from(minute) / 60.,
                        };
                        let weather =
                            grid.weather_at(*p, &clock.instant(&time));
                        weather.precipitation > 0.05
                            && weather.is_snow() == snow
                    })
                })
            })
            .expect("wet interval");
        for (p, _) in sites {
            // Clear the whole shaft, including any tree canopy in a higher layer.
            for layer in
                voxelith_core::ChunkPos::column_layers(p.chunk().0.xz())
                    .filter(|layer| layer.0.y > p.chunk().0.y)
            {
                h.seed_cell(layer.origin(), "core:air", None, now);
            }
            h.seed_cell(BlockPos(p.0 - IVec3::Y), "base:planks", None, now);
        }
        for pos in [exposed, sheltered] {
            h.seed_cell(pos, "base:fire-pit-lit", Some(h.raw_pit(3.)), now);
        }
        h.seed_cell(
            BlockPos(sheltered.0 + 3 * IVec3::Y),
            "base:planks",
            None,
            now,
        );
        h.seed_cell(
            torch,
            "base:torch",
            Some(FireState::Torch { hours_left: 48. }),
            now,
        );
        let mut h = h.reopen_at(now);
        h.pump(Self::ticks(Duration::from_secs(2)) + 1);
        (h, exposed, sheltered, torch)
    }
}

/// One game hour is 120 seconds on the default calendar, so a twentieth burns in six.
#[test]
fn lit_pit_burns_fuel_then_goes_out() {
    let (mut h, pos) = Harness::pit_scene(true, 1., false);
    // Measure from now on, because loading the view takes any number of ticks.
    let fuel = FireState::Pit {
        ash: 0.,
        fuel_hours: 0.05,
        top: None,
    };
    h.set_pit(pos, fuel);
    h.pump(Harness::ticks(Duration::from_secs(5)));
    assert_eq!(h.block(pos), h.id("base:fire-pit-lit"));
    // One more tick, because the fuel does not end exactly on one.
    h.pump(Harness::ticks(Duration::from_secs(1)) + 1);
    let out = h.id("base:fire-pit");
    assert_eq!(h.block(pos), out);
    assert_eq!(h.pit(pos), (0., None));
    assert!(h.received::<BlockChanged>(0).contains(&BlockChanged {
        pos,
        cell: out.into()
    }));
}

/// Verify both heating and the paused rack over the same elapsed interval.
#[test]
fn rack_cooks_only_while_lit() {
    for lit in [false, true] {
        let (mut h, pos) = Harness::pit_scene(lit, 1., true);
        h.pump(Harness::ticks(Duration::from_secs(30)));
        let rack = h.pit(pos).1.unwrap();
        let code = if lit {
            "base:roasted-bolete"
        } else {
            "base:bolete"
        };
        assert_eq!(rack.stack.item, h.item(code));
        assert_eq!(rack.stack.count, 3);
        assert_eq!(rack.stack.spoil, Some(if lit { 0 } else { 17 }));
        assert_eq!(h.layer(pos).dirty, lit);
        // Only the pit replica changes when cooking completes.
        assert!(h.received::<BlockChanged>(0).is_empty());
        let client = h.clients[0].world_mut();
        let replica = client.query::<&FirePit>().single(client).unwrap();
        let Some(PitTop::Rack(shown)) = replica.top else {
            unreachable!("a rack in {replica:?}")
        };
        assert_eq!(shown.stack, rack.stack);
        let percent = shown.percent(Hearth::Pit, &h.content.items);
        assert_eq!(percent, if lit { 100 } else { 0 });
    }
}

/// A full-duration offline burn changes the block before its first packet.
#[test]
fn torch_burns_out_after_48_hours() {
    let h = Harness::connected(1);
    let pos = Harness::target(h.spawn);
    let now = CalendarConfig::default().new_world().total_hours;
    h.seed_cell(
        pos,
        "base:torch",
        Some(FireState::Torch { hours_left: 48. }),
        now,
    );
    let h = h.reopen_at(now + 48.);
    assert_eq!(h.block(pos), h.id("base:torch-out"));
    assert!(!h.layer(pos).fires.contains_key(&pos.local()));
    assert!(h.layer(pos).dirty);
}

/// Replacing a burning block through the public entry must retire its fire.
#[test]
fn set_block_retires_a_burning_torch() {
    let h = Harness::connected(1);
    let pos = Harness::target(h.spawn);
    let now = CalendarConfig::default().new_world().total_hours;
    h.seed_cell(
        pos,
        "base:torch",
        Some(FireState::Torch { hours_left: 48. }),
        now,
    );
    let mut h = h.reopen_at(now);
    let world = h.server.world_mut();
    assert!(ChunkMap::set_block(world, pos, BlockId::AIR));
    // An unloaded cell must be refused rather than half applied.
    let far = BlockPos(pos.0 + IVec3::X * 4096);
    assert!(!ChunkMap::set_block(world, far, BlockId(1)));
    h.pump(5);
    let chunks = h.server.world().resource::<ChunkMap>();
    assert_eq!(chunks.block(pos), Some(BlockId::AIR));
    assert_eq!(chunks.block(far), None);
    assert!(h.layer(pos).fires.is_empty());
    assert!(h.received::<BlockChanged>(0).contains(&BlockChanged {
        pos,
        cell: BlockId::AIR.into()
    }));
}

/// Rain spares a roofed pit, preserves raw food and fuel, and spends an exposed torch.
#[test]
fn rain_extinguishes_exposed_not_sheltered() {
    let (h, exposed, sheltered, torch) = Harness::wet_scene(false);
    for (pos, code) in [
        (exposed, "base:fire-pit"),
        (sheltered, "base:fire-pit-lit"),
        (torch, "base:torch-out"),
    ] {
        assert_eq!(h.block(pos), h.id(code));
    }
    let (fuel, rack) = h.pit(exposed);
    assert!(fuel > 2.9 && fuel < 3.);
    assert_eq!(rack.unwrap().stack.count, 3);
    assert!(!h.layer(torch).fires.contains_key(&torch.local()));
}

/// Precipitation below the shared threshold leaves both exposed fire types burning.
#[test]
fn snow_does_not_extinguish() {
    let (h, exposed, sheltered, torch) = Harness::wet_scene(true);
    for pos in [exposed, sheltered] {
        assert_eq!(h.block(pos), h.id("base:fire-pit-lit"));
    }
    assert!(h.layer(torch).fires.contains_key(&torch.local()));
}

/// Standing on the logs intersects the cell even though it clears the solid boxes.
#[test]
fn standing_in_lit_pit_burns_and_kills() {
    for lit in [false, true] {
        let (mut h, pos) = Harness::pit_scene(lit, 3., false);
        let world = h.server.world_mut();
        world
            .query::<&mut PlayerPose>()
            .single_mut(world)
            .unwrap()
            .position = pos.0.as_dvec3() + DVec3::new(0.5, 7. / 16., 0.5);
        h.survival().vitals.satiety = 100.;
        h.survival().vitals.health = 3.;
        h.pump(20);
        assert_eq!(
            h.survival().vitals.health.to_bits(),
            (if lit { 1_f32 } else { 3_f32 }).to_bits()
        );
        h.pump(5);
        assert_eq!(h.survival().vitals.dead, lit.then_some(DamageCause::Fire));
        assert_eq!(h.received::<Hurt>(0).len(), if lit { 3 } else { 0 });
    }
}

/// A fractional timestamp is consumed before the food catch-up updates it.
#[test]
fn catch_up_after_unload() {
    let h = Harness::connected(1);
    let pos = Harness::target(h.spawn);
    let now = CalendarConfig::default().new_world().total_hours + 50.375;
    h.seed_cell(pos, "base:fire-pit-lit", Some(h.raw_pit(3.)), now - 2.);
    // A different layer can have an independent save instant.
    let torch = BlockPos(pos.0 + IVec3::Y * voxelith_core::CHUNK_SIZE);
    h.seed_cell(
        torch,
        "base:torch",
        Some(FireState::Torch { hours_left: 48. }),
        now - 50.,
    );
    let h = h.reopen_at(now);
    let (fuel, rack) = h.pit(pos);
    let elapsed =
        h.server.world().resource::<WorldClock>().time().total_hours - now;
    assert!((fuel - (1. - elapsed as f32)).abs() < 1e-5);
    let rack = rack.unwrap();
    assert_eq!(rack.stack.item, h.item("base:roasted-bolete"));
    assert!(rack.stack.spoil.unwrap() > 0);
    assert_eq!(h.block(torch), h.id("base:torch-out"));
}

/// The same clean disk snapshot can be reused without compounding earlier catch-up.
#[test]
fn reload_without_save_matches_continuous_burn() {
    let (mut h, pos) = Harness::pit_scene(true, 3., false);
    let path = h.save.chunk_path(pos.chunk());
    let initial = std::fs::read(&path).unwrap();
    for _ in 0..3 {
        h.pump(20);
        h.round_trip();
        h.pump_until(
            |h| {
                h.server
                    .world()
                    .resource::<ChunkMap>()
                    .0
                    .contains_key(&pos.chunk())
            },
            300,
        );
        let now = h.server.world().resource::<WorldClock>().time();
        let elapsed = (now.total_hours
            - CalendarConfig::default().new_world().total_hours)
            as f32;
        assert!((h.pit(pos).0 - (3. - elapsed)).abs() <= 1. / 2400.);
        assert!(!h.layer(pos).dirty);
        assert_eq!(std::fs::read(&path).unwrap(), initial);
    }
}

/// A client can still request ignition during the last fifteen seconds of fuel.
#[test]
fn partial_minute_of_fuel_remains_visible() {
    let (mut h, pos) = Harness::pit_scene(false, 0.25 / 60., false);
    h.pump(2);
    let client = h.clients[0].world_mut();
    let pit = client.query::<&FirePit>().single(client).unwrap();
    assert_eq!(pit.pos, pos);
    assert_eq!(pit.fuel_minutes, 1);
}

/// Bevy change detection must stay silent between whole-minute countdown boundaries.
#[test]
fn fire_pit_component_updates_on_minute_change_only() {
    let (mut h, pos) = Harness::pit_scene(true, 3., false);
    let read = |h: &mut Harness| {
        let world = h.server.world_mut();
        let pit = world.query::<Ref<'_, FirePit>>().single(world).unwrap();
        (*pit, pit.last_changed())
    };
    let initial = read(&mut h);
    h.pump_until(
        |h| h.pit(pos).0 * 60. < f32::from(initial.0.fuel_minutes) - 1.,
        50,
    );
    let next = read(&mut h);
    assert_eq!(next.0.fuel_minutes, initial.0.fuel_minutes - 1);
    assert_ne!(next.1, initial.1);
    h.pump(5);
    assert_eq!(read(&mut h), next);
    let client = h.clients[0].world_mut();
    assert_eq!(client.query::<&FirePit>().single(client).unwrap(), &next.0);
}

/// The lit block has no item of its own and must spill exactly its existing rack.
#[test]
fn mining_pit_returns_item_and_rack() {
    let (mut h, pos) = Harness::pit_scene(true, 3., true);
    let stack = h.pit(pos).1.unwrap().stack;
    h.send(0, MiningTarget(Some(pos)));
    h.pump(15);
    assert_eq!(h.block(pos), BlockId::AIR);
    assert_eq!(h.drops().len(), 2);
    assert!(h.drops().iter().any(|d| d.stack == stack));
    assert!(
        h.drops()
            .iter()
            .any(|d| Some(d.stack.item) == h.content.items.id("base:fire-pit"))
    );
    let world = h.server.world_mut();
    assert!(world.query::<&FirePit>().iter(world).next().is_none());
}

/// A completed cook persists the rack and exact remaining fuel at the save instant.
#[test]
fn fires_survive_save() {
    let (mut h, pos) = Harness::pit_scene(true, 3., true);
    let elapsed = h.server.world().resource::<Time<Fixed>>().elapsed();
    h.pump(Harness::ticks(
        ServerPlugin::AUTOSAVE.checked_sub(elapsed).unwrap(),
    ));
    let at_save = h.server.world().resource::<WorldClock>().time().total_hours;
    let (fuel, rack) = h.pit(pos);
    assert_eq!(rack.unwrap().stack.item, h.item("base:roasted-bolete"));
    h.pump_until(|h| h.save.player_path("Player0").is_file(), 300);
    let disk = h
        .server
        .world()
        .resource::<WorldSave>()
        .load_chunk(pos.chunk(), &h.content)
        .unwrap()
        .unwrap();
    // Fractional fire timers must survive a save in the current world format.
    assert_eq!(h.save.metadata()["format_version"], Chunk::SAVE_FORMAT);
    Harness::assert_hours(disk.saved_time, at_save);
    let FireState::Pit {
        fuel_hours,
        top,
        ash,
    } = disk.fires[&pos.local()]
    else {
        unreachable!("a pit")
    };
    assert_eq!((fuel_hours, top), (fuel, rack.map(PitTop::Rack)));
    let burnt = 3. - fuel;
    assert!(
        (ash as f32 * FireState::ASH_HOURS - burnt).abs() < 1e-3,
        "{ash}"
    );
    let h = h.reopen_at(at_save);
    let elapsed =
        h.server.world().resource::<WorldClock>().time().total_hours - at_save;
    assert!((h.pit(pos).0 - (fuel - elapsed as f32)).abs() < 1e-5);
}

/// A cold pit ages the same stack at the same rate as a drop in its cell.
#[test]
fn rack_spoils_with_ground_food() {
    let h = Harness::connected(1);
    let pos = Harness::target(h.spawn);
    let now = CalendarConfig::default().new_world().total_hours + 0.9;
    h.seed_cell(pos, "base:fire-pit", Some(h.raw_pit(1.)), now);
    h.seed_cell(BlockPos(pos.0 - IVec3::Y), "base:planks", None, now);
    let mut h = h.reopen_at(now);
    let stack = h.pit(pos).1.unwrap().stack;
    h.server.world_mut().write_message(
        voxelith_server::DropSpawn::builder()
            .pos(pos.0.as_dvec3() + 0.5)
            .stack(stack)
            .velocity(Vec3::ZERO)
            .build(),
    );
    h.pump(245);
    let rack = h.pit(pos).1.unwrap();
    assert!(rack.stack.spoil > stack.spoil);
    let world = h.server.world_mut();
    let item = world
        .query::<&voxelith_protocol::DroppedItem>()
        .single(world)
        .unwrap();
    assert_eq!(item.stack, rack.stack);
}
