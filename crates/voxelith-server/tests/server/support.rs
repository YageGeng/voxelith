use bevy::prelude::*;
use voxelith_climate::GameTime;
use voxelith_core::{BlockId, BlockPos, FireState, GameMode, SEA_LEVEL};
use voxelith_protocol::{
    BlockBatch, BlockChanged, DroppedItem, MiningTarget, PROTOCOL_VERSION,
    Pause, PlaceBlock, TimeSync,
};

use super::harness::Harness;

/// Removing the floor must pay each attachment's own table and exactly one rack.
#[test]
fn support_drops_attached_blocks() {
    let mut h = Harness::playing(1);
    let pos = BlockPos(Harness::target(h.spawn).0 + IVec3::X * 2);
    let floor = BlockPos(pos.0 - IVec3::Y);
    // Creative mining suppresses the floor reward, isolating passive drops.
    h.player(0).mode = GameMode::Creative;
    for (code, item) in [
        ("base:torch", "base:torch"),
        ("base:torch-out", "base:torch-out"),
        ("base:fire-pit", "base:fire-pit"),
        ("base:loose-stones", "base:stone"),
        ("base:loose-sticks", "base:stick"),
        ("base:berry-bush-blueberry", "base:stick"),
        ("base:mushroom-bolete", "base:bolete"),
    ] {
        h.stamp(floor, h.content.blocks.id("base:planks").unwrap());
        h.stamp(pos, BlockId::AIR);
        let id = h.content.blocks.id(code).unwrap();
        h.equip(0, id);
        h.send(0, PlaceBlock { pos, slot: 0 });
        h.pump(2);
        assert_eq!(h.layer(pos).get(pos.local()), id, "{code}");
        if code == "base:torch" {
            assert_eq!(
                h.layer(pos).fires[&pos.local()],
                FireState::Torch { hours_left: 48. }
            );
        }
        if code == "base:fire-pit" {
            assert_eq!(h.pit(pos), (0., None));
            let pit = h.raw_pit(2.);
            h.server
                .world_mut()
                .resource_mut::<voxelith_server::ChunkMap>()
                .0
                .get_mut(&pos.chunk())
                .unwrap()
                .fires
                .insert(pos.local(), pit);
        }
        let before = h.drops().len();
        h.send(0, MiningTarget(Some(floor)));
        h.pump(2);
        assert_eq!(h.layer(pos).get(pos.local()), BlockId::AIR);
        assert!(!h.layer(pos).fires.contains_key(&pos.local()));
        let drops = &h.drops()[before..];
        // Bush sticks have an independent 50 percent chance.
        if code == "base:berry-bush-blueberry" && drops.is_empty() {
            continue;
        }
        assert_eq!(drops.len(), if code == "base:fire-pit" { 2 } else { 1 });
        assert!(
            drops
                .iter()
                .any(|d| Some(d.stack.item) == h.content.items.id(item))
        );
        if code == "base:fire-pit" {
            assert!(drops.iter().any(|d| Some(d.stack.item)
                == h.content.items.id("base:bolete")
                && d.stack.count == 3));
        }
    }
}

/// Removing a glass support releases both attachments and exactly one torch.
#[test]
fn glass_supports_torch_and_vine() {
    let mut h = Harness::playing(1);
    h.player(0).mode = GameMode::Creative;
    let support = BlockPos(Harness::target(h.spawn).0 + IVec3::X * 2);
    let above = BlockPos(support.0 + IVec3::Y);
    let below = BlockPos(support.0 - IVec3::Y);
    let glass = h.content.blocks.id("base:glass-red").expect("red glass");
    let torch = h.content.blocks.id("base:torch").unwrap();
    let vine = h.content.blocks.id("base:vine").unwrap();
    h.stamp(above, BlockId::AIR);
    // Vines have no item. Writing their ceiling rechecks the seeded plant.
    h.stamp(below, vine);
    assert!(voxelith_server::ChunkMap::set_block(
        h.server.world_mut(),
        support,
        glass,
    ));
    h.equip(0, torch);
    h.send(
        0,
        PlaceBlock {
            pos: above,
            slot: 0,
        },
    );
    h.pump(2);
    for (pos, id) in [(above, torch), (support, glass), (below, vine)] {
        assert_eq!(h.layer(pos).get(pos.local()), id, "{pos:?}");
    }
    let before = h.drops().len();
    h.send(0, MiningTarget(Some(support)));
    h.pump(2);
    for pos in [above, support, below] {
        assert_eq!(h.layer(pos).get(pos.local()), BlockId::AIR, "{pos:?}");
    }
    assert!(!h.layer(above).fires.contains_key(&above.local()));
    let drops = &h.drops()[before..];
    assert_eq!(drops.len(), 1);
    assert_eq!(
        drops[0].stack.item,
        h.content.items.id("base:torch").unwrap()
    );
    assert_eq!(drops[0].stack.count, 1);
}

/// Loading continues behind a pause, and must not lose what it detaches.
#[test]
fn torch_dropped_by_a_paused_load_survives() {
    let mut h = Harness::connected(1);
    h.server
        .world_mut()
        .resource_mut::<voxelith_server::ServerConfig>()
        .pausable = true;
    let mut pos = Harness::target(h.spawn);
    pos.0.y = SEA_LEVEL;
    let now = GameTime::NEW_WORLD.total_hours;
    let floor = BlockPos(pos.0 - IVec3::Y);
    h.seed_cell(
        pos,
        "base:torch",
        Some(FireState::Torch { hours_left: 48. }),
        now,
    );
    h.seed_cell(BlockPos(pos.0 + 3 * IVec3::Y), "base:planks", None, now);
    h.seed_cell(floor, "base:lake-ice", None, now);
    h.hello(0, PROTOCOL_VERSION);
    h.pump(1);
    h.send(0, Pause(true));
    h.pump(3);
    assert!(h.received::<TimeSync>(0).last().unwrap().paused);
    h.pump_until(|h| !h.drops().is_empty(), 300);
    // The spawn request expires within two updates.
    h.pump(5);
    let world = h.server.world_mut();
    let stacks: Vec<_> = world
        .query::<&DroppedItem>()
        .iter(world)
        .map(|drop| drop.stack.item)
        .collect();
    assert_eq!(stacks, [h.content.items.id("base:torch").unwrap()]);
}

/// A live hourly thaw and a thaw during publication both cross the same chunk seam.
#[test]
fn torch_drops_when_supporting_ice_melts() {
    for offline in [false, true] {
        let mut h = Harness::connected(1);
        let mut pos = Harness::target(h.spawn);
        pos.0.y = SEA_LEVEL;
        let floor = BlockPos(pos.0 - IVec3::Y);
        assert_ne!(floor.chunk(), pos.chunk());
        let now = GameTime::NEW_WORLD.total_hours;
        h.seed_cell(
            pos,
            "base:torch",
            Some(FireState::Torch { hours_left: 48. }),
            now,
        );
        h.seed_cell(BlockPos(pos.0 + 3 * IVec3::Y), "base:planks", None, now);
        if offline {
            h.seed_cell(floor, "base:lake-ice", None, now);
            h.admit_fires();
        } else {
            // The running worker must see the newly frozen floor, not the loader's fixture.
            h.seed_cell(floor, "base:planks", None, now);
            h = h.reopen_at(now + 0.9);
            h.stamp(floor, h.content.blocks.id("base:lake-ice").unwrap());
            h.pump(245);
            h.pump_until(
                |h| h.layer(pos).get(pos.local()) == BlockId::AIR,
                300,
            );
            assert!(
                h.received::<BlockBatch>(0)
                    .iter()
                    .any(|b| b.chunk == floor.chunk()
                        && b.changes.iter().any(|&(i, _)| i == floor.local()))
            );
            assert!(h.received::<BlockChanged>(0).contains(&BlockChanged {
                pos,
                block: BlockId::AIR
            }));
        }
        assert_eq!(
            h.layer(floor).get(floor.local()),
            h.content.blocks.id("base:water-fresh").unwrap()
        );
        assert_eq!(h.layer(pos).get(pos.local()), BlockId::AIR);
        assert!(!h.layer(pos).fires.contains_key(&pos.local()));
        assert_eq!(
            h.drops()
                .iter()
                .filter(
                    |d| Some(d.stack.item) == h.content.items.id("base:torch")
                )
                .count(),
            1
        );
    }
}
