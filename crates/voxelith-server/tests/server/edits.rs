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
    let block = h.registry.id("base:granite").expect("granite");
    h.send(
        0,
        EditBlock {
            pos,
            action: EditAction::Place(block),
        },
    );
    h.pump(2);
    let chunk = &h.server.world().resource::<ChunkMap>().0[&pos.chunk()];
    assert!(chunk.dirty);
    assert_eq!(chunk.get(pos.local()), block);
    h.send(
        1,
        EditBlock {
            pos,
            action: EditAction::Break,
        },
    );
    h.pump(2);
    for i in 0..2 {
        assert_eq!(
            h.received::<BlockChanged>(i),
            [
                BlockChanged { pos, block },
                BlockChanged {
                    pos,
                    block: BlockId::AIR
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
        h.registry.id("base:granite").unwrap(),
    );
    h.move_to(h.spawn + DVec3::Y * 2.);
    assert!(h.received::<Correction>(0).is_empty());
    let place = EditAction::Place(BlockId(1));
    let clear = feet + 4 * IVec3::Y;
    h.stamp(BlockPos(clear + 10 * IVec3::X), BlockId::AIR);
    for (cell, action) in [
        (feet + IVec3::Y * voxelith_core::WORLD_HEIGHT, place),
        (clear + 10 * IVec3::X, place),
        (feet + 2 * IVec3::Y, place),
        (feet + IVec3::Y, place),
        (clear, EditAction::Break),
        (clear, EditAction::Place(BlockId(999))),
        (feet + 2 * voxelith_core::CHUNK_SIZE * IVec3::X, place),
        (clear, EditAction::Place(BlockId::AIR)),
        (feet - IVec3::Y, place),
    ] {
        let edit = EditBlock {
            pos: BlockPos(cell),
            action,
        };
        h.send(0, edit);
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
    let pos = BlockPos(clear);
    h.send(0, EditBlock { pos, action: place });
    h.pump(2);
    assert_eq!(
        h.received::<BlockChanged>(0),
        [BlockChanged {
            pos,
            block: BlockId(1)
        }]
    );
}

/// A partially generated border chunk still contains inaccessible air cells.
#[test]
fn border_edit_rejected() {
    let mut h = Harness::bounded(2);
    let mut pos = Harness::target(h.spawn);
    pos.0.x = h.save.0.border;
    let action = EditAction::Place(BlockId(1));
    assert!(
        h.server
            .world()
            .resource::<ChunkMap>()
            .0
            .contains_key(&pos.chunk())
    );
    h.send(0, EditBlock { pos, action });
    h.pump(2);
    assert!(h.received::<BlockChanged>(0).is_empty());
    // The adjacent cell inside the positive wall remains editable.
    pos.0.x -= 1;
    h.stamp(pos, BlockId::AIR);
    h.send(0, EditBlock { pos, action });
    h.pump(2);
    assert_eq!(
        h.received::<BlockChanged>(0),
        [BlockChanged {
            pos,
            block: BlockId(1)
        }]
    );
}

impl Harness {
    /// Exercise water rules in a known cell independent of spawn terrain.
    fn submerged() -> Self {
        let mut h = Self::bounded(8);
        let water = h.registry.id("base:water-fresh").expect("water");
        h.stamp(Self::target(h.spawn), water);
        h
    }
}

/// Placement displaces water and broadcasts the replacement.
#[test]
fn place_into_water_replaces_it() {
    let mut h = Harness::submerged();
    let pos = Harness::target(h.spawn);
    let block = h.registry.id("base:granite").unwrap();
    h.send(
        0,
        EditBlock {
            pos,
            action: EditAction::Place(block),
        },
    );
    h.pump(2);
    assert_eq!(h.received::<BlockChanged>(0), [BlockChanged { pos, block }]);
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
    h.send(
        0,
        EditBlock {
            pos,
            action: EditAction::Break,
        },
    );
    h.pump(2);
    let chunk = &h.server.world().resource::<ChunkMap>().0[&pos.chunk()];
    assert!(!chunk.dirty);
    assert!(h.registry.def(chunk.get(pos.local())).unwrap().fluid);
    assert!(h.received::<BlockChanged>(0).is_empty());
}
