use bevy::prelude::*;
use voxelith_core::{BlockId, BlockPos};
use voxelith_protocol::*;
use voxelith_server::ChunkMap;

use super::harness::Harness;

/// A successful edit changes the authoritative chunk and reaches both peers.
#[test]
fn place_and_break_broadcast() {
    let mut h = Harness::playing(2);
    let pos = BlockPos(IVec3::new(2, 64, 0));
    let block = h.registry.id("base:stone").expect("stone");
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
    h.move_to(Harness::SPAWN + Vec3::X * 2.);
    let place = EditAction::Place(BlockId(1));
    for (x, y, action) in [
        (2, 384, place),
        (11, 64, place),
        (2, 64, place),
        (0, 65, place),
        (3, 64, EditAction::Break),
        (3, 64, EditAction::Place(BlockId(999))),
        (64, 64, place),
        (3, 64, EditAction::Place(BlockId::AIR)),
        (3, 63, place),
    ] {
        let edit = EditBlock {
            pos: BlockPos(IVec3::new(x, y, 0)),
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
    let pos = BlockPos(IVec3::new(3, 64, 0));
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
