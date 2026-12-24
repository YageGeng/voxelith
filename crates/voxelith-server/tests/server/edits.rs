use bevy::{math::DVec3, prelude::*};
use voxelith_core::{BlockId, BlockPos};
use voxelith_protocol::*;
use voxelith_server::ChunkMap;

use super::harness::Harness;

/// A successful edit changes the authoritative chunk and reaches both peers.
#[test]
fn place_and_break_broadcast() {
    let mut h = Harness::playing(2);
    let pos = Harness::target(h.spawn);
    // Decorations can extend above the guaranteed body clearance.
    h.stamp(pos, BlockId::AIR);
    let block = h.content.blocks.id("base:granite").expect("granite");
    // Bind each request to the hand holding the block under test.
    let slot = h.equip(0, block);
    h.place(0, pos, slot);
    h.pump(2);
    let chunk = &h.server.world().resource::<ChunkMap>().0[&pos.chunk()];
    assert!(chunk.dirty);
    assert_eq!(chunk.get(pos.local()), block);
    // Exercise instant mining through the same authoritative checks.
    h.player(1).mode = voxelith_core::GameMode::Creative;
    h.send(1, MiningTarget(Some(pos)));
    h.pump(2);
    for i in 0..2 {
        assert_eq!(
            h.received::<BlockChanged>(i),
            [
                BlockChanged {
                    pos,
                    cell: block.into()
                },
                BlockChanged {
                    pos,
                    cell: BlockId::AIR.into()
                }
            ]
        );
    }
}

/// Each invalid request must leave the world clean and both inboxes silent.
#[test]
fn invalid_edits_rejected() {
    let mut h = Harness::playing(2);
    // Separate the players vertically so overlap is tested for both poses.
    let feet = h.spawn.floor().as_ivec3();
    // Keep each rejection independent of trees, water and the surface material.
    for dy in 0..=4 {
        h.stamp(BlockPos(feet + dy * IVec3::Y), BlockId::AIR);
    }
    h.stamp(
        BlockPos(feet - IVec3::Y),
        h.content.blocks.id("base:granite").unwrap(),
    );
    h.move_to(h.spawn + DVec3::Y * 2.);
    assert!(h.received::<Correction>(0).is_empty());
    let clear = feet + 4 * IVec3::Y;
    h.stamp(BlockPos(clear + 10 * IVec3::X), BlockId::AIR);
    // Even an instant request must reject air.
    h.send(0, MiningTarget(Some(BlockPos(clear))));
    h.pump(2);
    for (cell, block) in [
        (feet + IVec3::Y * voxelith_core::WORLD_HEIGHT, BlockId(1)),
        (clear + 10 * IVec3::X, BlockId(1)),
        (feet + 2 * IVec3::Y, BlockId(1)),
        (feet + IVec3::Y, BlockId(1)),
        (clear, BlockId(999)),
        (feet + 2 * voxelith_core::CHUNK_SIZE * IVec3::X, BlockId(1)),
        (clear, BlockId::AIR),
        (feet - IVec3::Y, BlockId(1)),
    ] {
        let slot = h.equip(0, block);
        let edit = h.place(0, BlockPos(cell), slot);
        h.pump(2);
        for i in 0..2 {
            assert!(h.received::<BlockChanged>(i).is_empty(), "{edit:?}");
        }
        assert!(
            h.server
                .world()
                .resource::<ChunkMap>()
                .0
                .values()
                .all(|c| !c.dirty)
        );
    }
    // A silent or disconnected server would also ignore every invalid request.
    let slot = h.equip(0, BlockId(1));
    let pos = BlockPos(clear);
    h.place(0, pos, slot);
    h.pump(2);
    assert_eq!(
        h.received::<BlockChanged>(0),
        [BlockChanged {
            pos,
            cell: BlockId(1).into()
        }]
    );
}

/// A partially generated border chunk still contains inaccessible air cells.
#[test]
fn border_edit_rejected() {
    let mut h = Harness::bounded(2);
    let mut pos = Harness::target(h.spawn);
    pos.0.x = h.received::<Welcome>(0)[0].border;
    let slot = h.equip(0, BlockId(1));
    assert!(
        h.server
            .world()
            .resource::<ChunkMap>()
            .0
            .contains_key(&pos.chunk())
    );
    h.place(0, pos, slot);
    h.pump(2);
    assert!(h.received::<BlockChanged>(0).is_empty());
    // The adjacent cell inside the positive wall remains editable.
    pos.0.x -= 1;
    h.stamp(pos, BlockId::AIR);
    h.place(0, pos, slot);
    h.pump(2);
    assert_eq!(
        h.received::<BlockChanged>(0),
        [BlockChanged {
            pos,
            cell: BlockId(1).into()
        }]
    );
}

impl Harness {
    /// Exercise water rules in a known cell independent of spawn terrain.
    fn submerged() -> Self {
        let mut h = Self::bounded(8);
        let water = h.content.blocks.id("base:water-fresh").expect("water");
        h.stamp(Self::target(h.spawn), water);
        h
    }
}

/// Placement displaces water and broadcasts the replacement.
#[test]
fn place_into_water_replaces_it() {
    let mut h = Harness::submerged();
    let pos = Harness::target(h.spawn);
    let block = h.content.blocks.id("base:granite").unwrap();
    let slot = h.equip(0, block);
    h.place(0, pos, slot);
    h.pump(2);
    assert_eq!(
        h.received::<BlockChanged>(0),
        [BlockChanged {
            pos,
            cell: block.into()
        }]
    );
    assert_eq!(
        h.server.world().resource::<ChunkMap>().0[&pos.chunk()]
            .get(pos.local()),
        block
    );
}

/// Breaking water cannot create an air pocket or a dirty snapshot.
#[test]
fn break_water_rejected() {
    let mut h = Harness::submerged();
    let pos = Harness::target(h.spawn);
    // Exercise instant mining through the same authoritative checks.
    h.player(0).mode = voxelith_core::GameMode::Creative;
    h.send(0, MiningTarget(Some(pos)));
    h.pump(2);
    let chunk = &h.server.world().resource::<ChunkMap>().0[&pos.chunk()];
    assert!(!chunk.dirty);
    assert!(h.content.blocks.def(chunk.get(pos.local())).unwrap().fluid);
    assert!(h.received::<BlockChanged>(0).is_empty());
}
