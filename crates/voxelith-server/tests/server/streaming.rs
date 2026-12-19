use std::collections::HashSet;

use bevy::prelude::*;
use voxelith_core::{BlockId, BlockPos, ChunkPos, ChunkStorage, LocalIndex};
use voxelith_protocol::*;
use voxelith_server::{ChunkMap, Interest};

use super::harness::{Harness, TestWorld};

/// Generation completion order must not bypass priority or the tick budget.
#[test]
fn streams_nearby_chunks() {
    // A radius of one fits inside a single batch with the larger budget.
    let mut save = TestWorld::new();
    save.0.view_radius = 2;
    let mut h = Harness::open(save, 1);
    h.send(
        0,
        Hello {
            protocol_version: PROTOCOL_VERSION,
            player_name: "Player0".into(),
            view_radius: 2,
        },
    );
    for _ in 0..200 {
        let before = h.received::<ChunkData>(0).len();
        h.pump(1);
        let count = h.received::<ChunkData>(0).len();
        assert!(count - before <= Interest::BUDGET);
        if count >= 300 {
            break;
        }
    }
    h.pump(3);
    let data = h.received::<ChunkData>(0);
    assert_eq!(data.len(), 300);
    let mut seen = HashSet::new();
    let mut last = 0;
    for chunk in data {
        let p = chunk.pos.0;
        assert!(seen.insert(p));
        assert!(p.x.abs() <= 2 && p.z.abs() <= 2 && (0..12).contains(&p.y));
        let distance = (p - IVec3::new(0, 2, 0)).length_squared();
        assert!(distance >= last);
        last = distance;
    }
    let storage = |y| {
        &data
            .iter()
            .find(|c| c.pos.0 == IVec3::new(0, y, 0))
            .expect("spawn layer")
            .storage
    };
    assert!(matches!(storage(1), ChunkStorage::Paletted { .. }));
    for (y, code) in [
        (27, "base:stone"),
        (28, "base:dirt"),
        (30, "base:dirt"),
        (31, "base:grass"),
    ] {
        assert_eq!(
            storage(1).get(LocalIndex::new(0, y, 0)),
            h.registry.id(code).expect("terrain block")
        );
    }
    assert_eq!(storage(11), &ChunkStorage::Uniform(BlockId::AIR));
}

/// Retain the extra ring until the original column lies beyond R + 1.
#[test]
fn moving_away_unloads() {
    let mut h = Harness::playing(2);
    let old = ChunkPos(IVec3::new(0, 2, 0));
    for step in 1..=48 {
        h.send(
            0,
            PlayerMove {
                position: Harness::SPAWN + Vec3::X * (2 * step) as f32,
                yaw: 0.,
                pitch: 0.,
            },
        );
        h.pump(1);
    }
    assert!(!h.received::<ChunkUnload>(0).iter().any(|u| u.pos == old));
    assert!(h.server.world().resource::<ChunkMap>().0.contains_key(&old));
    h.pump(2);
    assert!(h.received::<Correction>(0).is_empty());
    assert!(h.received::<ChunkUnload>(0).iter().any(|u| u.pos == old));
    // The stationary client still owns the old column. Deltas go only there.
    let pos = BlockPos(IVec3::new(2, 64, 0));
    let block = BlockId(1);
    h.send(
        1,
        EditBlock {
            pos,
            action: EditAction::Place(block),
        },
    );
    h.pump(2);
    assert_eq!(h.received::<BlockChanged>(1), [BlockChanged { pos, block }]);
    assert!(h.received::<BlockChanged>(0).is_empty());
    drop(h.clients.pop());
    h.pump(2);
    assert!(!h.server.world().resource::<ChunkMap>().0.contains_key(&old));
}

/// Removing one subscriber must preserve the other's authoritative storage.
#[test]
fn shared_chunk_survives_one_client_leaving() {
    let mut h = Harness::playing(2);
    let pos = BlockPos(IVec3::new(2, 64, 0));
    let block = BlockId(1);
    h.send(
        1,
        EditBlock {
            pos,
            action: EditAction::Place(block),
        },
    );
    h.pump(2);
    drop(h.clients.pop());
    h.pump(2);
    let world = h.server.world_mut();
    assert_eq!(world.query::<&PlayerName>().iter(world).count(), 1);
    assert_eq!(
        world.resource::<ChunkMap>().0[&pos.chunk()].get(pos.local()),
        block
    );
    h.send(
        0,
        EditBlock {
            pos,
            action: EditAction::Break,
        },
    );
    h.pump(2);
    assert_eq!(
        h.received::<BlockChanged>(0),
        [
            BlockChanged { pos, block },
            BlockChanged {
                pos,
                block: BlockId::AIR
            }
        ]
    );
    assert!(
        h.server
            .world()
            .resource::<ChunkMap>()
            .0
            .contains_key(&pos.chunk())
    );
    drop(h.clients.pop());
    h.pump(2);
    assert!(h.server.world().resource::<ChunkMap>().0.is_empty());
}

/// Independent requests must control both the welcome and retained terrain.
#[test]
fn view_radius_clamped() {
    let mut save = TestWorld::new();
    save.0.view_radius = 2;
    let mut h = Harness::open(save, 2);
    for (client, view_radius) in [5, 1].into_iter().enumerate() {
        h.send(
            client,
            Hello {
                protocol_version: PROTOCOL_VERSION,
                player_name: format!("Player{client}"),
                view_radius,
            },
        );
    }
    h.pump_until(|h| h.received::<ChunkData>(0).len() >= 300, 300);
    h.pump(3);
    assert_eq!(h.received::<Welcome>(0)[0].view_radius, 2);
    assert_eq!(h.received::<Welcome>(1)[0].view_radius, 1);
    assert_eq!(h.received::<ChunkData>(0).len(), 300);
    assert_eq!(h.received::<ChunkData>(1).len(), 108);
    // Disconnect the wider subscriber to exercise server-side eviction.
    drop(h.clients.remove(0));
    h.pump(3);
    assert_eq!(h.server.world().resource::<ChunkMap>().0.len(), 108);
    // The narrower client's buffer must end at two columns despite the cap of two.
    let old = ChunkPos(IVec3::new(-1, 2, 0));
    for step in 1..=31 {
        h.move_to(Harness::SPAWN + Vec3::X * (step * 2) as f32);
    }
    assert!(!h.received::<ChunkUnload>(0).iter().any(|u| u.pos == old));
    h.move_to(Harness::SPAWN + Vec3::X * 64.);
    assert!(h.received::<ChunkUnload>(0).iter().any(|u| u.pos == old));
    assert!(!h.server.world().resource::<ChunkMap>().0.contains_key(&old));
}
