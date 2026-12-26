use std::collections::HashSet;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, CHUNK_LAYERS, CHUNK_SIZE, ChunkPos, ChunkStorage,
    WORLD_HEIGHT,
};
use voxelith_protocol::*;
use voxelith_server::{ChunkMap, WorldClock};

use super::harness::{Harness, TestWorld};

/// Whole columns arrive nearest first, whatever finishes first and whatever the tick budget.
#[test]
fn streams_nearby_columns() {
    let mut save = TestWorld::new();
    save.0.view_radius = 4;
    let mut h = Harness::open(save, 1);
    h.hello(0, PROTOCOL_VERSION);
    let expected = Harness::chunks_for(h.save.0.view_radius);
    let layers = CHUNK_LAYERS as usize;
    let mut before = 0;
    h.pump_until(
        |h| {
            let data = h.received::<ChunkData>(0);
            // A layer of a single block is free. The last column may exceed the budget.
            let heavy = data[before..]
                .iter()
                .filter(|chunk| {
                    !matches!(*chunk.cells.storage, ChunkStorage::Uniform(_))
                })
                .count();
            assert!(heavy < 128 + layers);
            assert_eq!(data.len() % layers, 0);
            before = data.len();
            before >= expected
        },
        500,
    );
    h.pump(3);
    let data = h.received::<ChunkData>(0);
    assert_eq!(data.len(), expected);
    let center = BlockPos(h.spawn.floor().as_ivec3()).chunk().0.xz();
    let mut seen = HashSet::new();
    let mut last = 0;
    for column in data.chunks(layers) {
        let own = column[0].pos.0.xz();
        assert!(seen.insert(own));
        assert!(
            column
                .iter()
                .map(|chunk| chunk.pos)
                .eq(ChunkPos::column_layers(own))
        );
        let distance = own.distance_squared(center);
        assert!(distance >= last);
        last = distance;
    }
}

/// Compare every spawn layer with independent terrain, including fallback spawns.
#[test]
fn streams_generated_terrain() {
    let h = Harness::playing(1);
    let data = h.received::<ChunkData>(0);
    assert_eq!(data.len(), Harness::chunks_for(h.save.0.view_radius));
    let generator = h.generator();
    assert_eq!(h.spawn, generator.spawn_point());
    let feet = BlockPos(h.spawn.floor().as_ivec3());
    assert_eq!(feet.0.y, generator.surface_height(feet.0.x, feet.0.z) + 1);
    let column = feet.chunk().0.xz();
    for (pos, expected) in
        ChunkPos::column_layers(column).zip(generator.generate_column(column))
    {
        let chunk = data.iter().find(|c| c.pos == pos).expect("spawn layer");
        // The first look at a wild crop can find it young, while a new world has ripe ones.
        assert_eq!(h.as_generated(&chunk.cells), expected.storage.to_cells());
        assert_eq!(chunk.cells.inner, expected.inner);
    }
}

/// Include partially clipped columns on both sides while skipping wholly remote ones.
#[test]
fn no_columns_beyond_border() {
    let border = CHUNK_SIZE + 1;
    let mut h = Harness::bounded(border);
    // One complete chunk and a single extra cell on each side of the origin.
    let mut expected = HashSet::new();
    for z in -2..=1 {
        for x in -2..=1 {
            expected.extend(ChunkPos::column_layers(IVec2::new(x, z)));
        }
    }
    h.pump(3);
    // The client must receive the same custom limit used to clip this set.
    assert_eq!(h.received::<Welcome>(0)[0].border, border);
    let actual = h.received::<ChunkData>(0);
    assert_eq!(actual.len(), expected.len());
    assert_eq!(
        actual.iter().map(|c| c.pos).collect::<HashSet<_>>(),
        expected
    );
    assert_eq!(
        h.server.world().resource::<ChunkMap>().0.len(),
        expected.len()
    );
}

impl Harness {
    /// Start horizontal travel above every possible hill without crossing vegetation.
    fn above_terrain(&mut self, player: &str) -> DVec3 {
        let world = self.server.world_mut();
        let mut players = world.query::<(&PlayerName, &mut PlayerPose)>();
        let (_, mut pose) = players
            .iter_mut(world)
            .find(|(name, _)| name.0 == player)
            .expect("moving player");
        pose.position.y = f64::from(WORLD_HEIGHT);
        pose.position
    }
}

/// Columns have no height, so a vertical move changes no demand and evicts nothing.
#[test]
fn vertical_motion_keeps_subscriptions() {
    let mut h = Harness::playing(1);
    let changed = h.server.world().resource_ref::<ChunkMap>().last_changed();
    h.above_terrain("Player0");
    h.pump(3);
    assert_eq!(
        h.server.world().resource_ref::<ChunkMap>().last_changed(),
        changed
    );
    assert!(h.received::<ColumnUnload>(0).is_empty());
    assert_eq!(h.received::<ChunkData>(0).len(), Harness::chunks_for(1));
}

/// Retain the extra ring until the original column lies beyond R + 1.
#[test]
fn moving_away_unloads() {
    let mut h = Harness::playing(2);
    let old = Harness::target(h.spawn).chunk();
    let unload = ColumnUnload(old.0.xz());
    let start = h.above_terrain("Player0");
    let distance = (old.0.x + 3) * CHUNK_SIZE - start.x.floor() as i32;
    for step in (1..=distance).step_by(2) {
        h.send(
            0,
            PlayerMove(PlayerPose {
                position: start
                    + DVec3::X * f64::from((step + 1).min(distance)),
                yaw: 0.,
                pitch: 0.,
            }),
        );
        h.pump(1);
    }
    assert!(!h.received::<ColumnUnload>(0).contains(&unload));
    assert!(h.server.world().resource::<ChunkMap>().0.contains_key(&old));
    h.pump(2);
    assert!(h.received::<Correction>(0).is_empty());
    assert!(h.received::<ColumnUnload>(0).contains(&unload));
    // The stationary client still owns the old column. Deltas go only there.
    let pos = Harness::target(h.spawn);
    h.stamp(pos, BlockId::AIR);
    let block = h.id("base:andesite");
    // Use the editing client’s own hand, independent of the other viewer.
    let slot = h.equip(1, block);
    h.place(1, pos, slot);
    h.pump(2);
    assert_eq!(
        h.received::<BlockChanged>(1),
        [BlockChanged {
            pos,
            cell: block.into()
        }]
    );
    assert!(h.received::<BlockChanged>(0).is_empty());
    drop(h.clients.pop());
    h.pump(2);
    assert!(!h.server.world().resource::<ChunkMap>().0.contains_key(&old));
}

/// Removing one subscriber must preserve the other's authoritative storage.
#[test]
fn shared_chunk_survives_one_client_leaving() {
    let mut h = Harness::playing(2);
    let pos = Harness::target(h.spawn);
    h.stamp(pos, BlockId::AIR);
    let block = h.id("base:andesite");
    let slot = h.equip(1, block);
    h.place(1, pos, slot);
    h.pump(2);
    drop(h.clients.pop());
    h.pump(2);
    let world = h.server.world_mut();
    assert_eq!(world.query::<&PlayerName>().iter(world).count(), 1);
    assert_eq!(
        world.resource::<ChunkMap>().0[&pos.chunk()].get(pos.local()),
        block
    );
    // Instant mining keeps this test focused on the surviving subscription.
    h.player(0).mode = voxelith_core::GameMode::Creative;
    h.send(0, MiningTarget(Some(pos)));
    h.pump(2);
    assert_eq!(
        h.received::<BlockChanged>(0),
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
    let wide = Harness::chunks_for(2);
    let narrow = Harness::chunks_for(1);
    h.pump_until(|h| h.received::<ChunkData>(0).len() >= wide, 300);
    h.pump(3);
    assert_eq!(h.received::<Welcome>(0)[0].view_radius, 2);
    assert_eq!(h.received::<Welcome>(1)[0].view_radius, 1);
    assert_eq!(h.received::<ChunkData>(0).len(), wide);
    assert_eq!(h.received::<ChunkData>(1).len(), narrow);
    // Sharing cached arrays must not suppress either client's first delivery.
    for (client, layers) in [wide, narrow].into_iter().enumerate() {
        assert_eq!(
            h.received::<ColumnClimate>(client).len(),
            layers / voxelith_core::CHUNK_LAYERS as usize
        );
    }
    // Disconnect the wider subscriber to exercise server-side eviction.
    drop(h.clients.remove(0));
    h.pump(3);
    assert_eq!(h.server.world().resource::<ChunkMap>().0.len(), narrow);
    // The narrower client's buffer must end at two columns despite the cap of two.
    let old = ChunkPos(Harness::target(h.spawn).chunk().0 - IVec3::X);
    let unload = ColumnUnload(old.0.xz());
    // The remaining client changed vector slots but kept its original name.
    let start = h.above_terrain("Player1");
    let distance = (old.0.x + 3) * CHUNK_SIZE - start.x.floor() as i32;
    for step in (2..distance).step_by(2) {
        h.move_to(start + DVec3::X * f64::from(step));
    }
    assert!(!h.received::<ColumnUnload>(0).contains(&unload));
    h.move_to(start + DVec3::X * f64::from(distance));
    assert!(h.received::<ColumnUnload>(0).contains(&unload));
    assert!(!h.server.world().resource::<ChunkMap>().0.contains_key(&old));
}

/// A column's climate must arrive once and before any of its layers.
#[test]
fn column_climate_precedes_chunk_data_once() {
    let mut save = TestWorld::new();
    save.0.view_radius = 2;
    let mut h = Harness::open(save, 1);
    h.hello(0, PROTOCOL_VERSION);
    let count = Harness::chunks_for(h.save.0.view_radius);
    h.pump_until(|h| h.received::<ChunkData>(0).len() >= count, 500);
    let mut seen = HashSet::new();
    let mut chunks = 0;
    for event in h.received::<TerrainEvent>(0) {
        match event {
            TerrainEvent::Climate(data) => {
                assert!(seen.insert(data.column));
                // Compare every quantised cell using the same wire format as the loader.
                assert_eq!(
                    *data,
                    ColumnClimate::from((
                        data.column,
                        &h.generator().column_climate(data.column)
                    ))
                );
            },
            TerrainEvent::Data(data) => {
                assert!(seen.contains(&data.pos.0.xz()));
                chunks += 1;
            },
            // The hourly update can already touch the first columns.
            _ => {},
        }
    }
    assert_eq!(seen.len(), count / voxelith_core::CHUNK_LAYERS as usize);
    assert_eq!(chunks, count);
}

/// A returning subscription receives its climate again after the last layer leaves.
#[test]
fn resubscribed_column_resends_climate() {
    let mut h = Harness::playing(1);
    let column = Harness::target(h.spawn).chunk().0.xz();
    h.round_trip();
    let received: Vec<_> = h
        .received::<ColumnClimate>(0)
        .iter()
        .filter(|c| c.column == column)
        .collect();
    assert_eq!(received.len(), 2);
    assert_eq!(received[0], received[1]);
}

/// A radius change rebuilds demand even if the player never moves.
#[test]
fn view_distance_clamps_and_streams() {
    let mut save = TestWorld::new();
    save.0.view_radius = 16;
    let mut h = Harness::open(save, 1);
    h.send(
        0,
        Hello {
            protocol_version: PROTOCOL_VERSION,
            player_name: "Player0".into(),
            view_radius: 1,
        },
    );
    h.pump_until(
        |h| h.received::<ChunkData>(0).len() == Harness::chunks_for(1),
        300,
    );
    h.send(0, ViewDistance(20));
    h.pump_until(
        |h| h.received::<ChunkData>(0).len() >= Harness::chunks_for(2),
        500,
    );
    assert_eq!(
        h.received::<ViewDistanceConfirmed>(0),
        [ViewDistanceConfirmed(16)]
    );
    h.send(0, ViewDistance(0));
    h.pump(4);
    assert_eq!(
        h.received::<ViewDistanceConfirmed>(0),
        [ViewDistanceConfirmed(16), ViewDistanceConfirmed(1)]
    );
    let sent = h.received::<ChunkData>(0);
    let removed: HashSet<_> =
        h.received::<ColumnUnload>(0).iter().map(|c| c.0).collect();
    let layers = CHUNK_LAYERS as usize;
    assert_eq!(sent.len() - removed.len() * layers, Harness::chunks_for(1));
    let center = BlockPos(h.spawn.floor().as_ivec3()).chunk().0.xz();
    assert!(sent.iter().map(|c| c.pos.0.xz()).all(|column| {
        removed.contains(&column) == (column.chebyshev_distance(center) > 1)
    }));
    h.send(0, ViewDistance(2));
    let expected = removed.len() * layers + Harness::chunks_for(2);
    h.pump_until(|h| h.received::<ChunkData>(0).len() == expected, 500);
}

/// Coalesce each peer's burst before planning, including while simulation is frozen.
#[test]
fn view_distance_latest_request_wins() {
    let mut save = TestWorld::new();
    save.0.view_radius = 2;
    save.0.pausable = true;
    let mut h = Harness::open(save, 1);
    h.send(
        0,
        Hello {
            protocol_version: PROTOCOL_VERSION,
            player_name: "Player0".into(),
            view_radius: 1,
        },
    );
    h.pump_until(
        |h| h.received::<ChunkData>(0).len() == Harness::chunks_for(1),
        300,
    );
    h.send(0, Pause(true));
    h.pump(2);
    for radius in [2, 1, 20] {
        h.send(0, ViewDistance(radius));
    }
    h.pump(3);
    assert!(h.received::<TimeSync>(0).last().unwrap().paused);
    assert_eq!(
        h.received::<ViewDistanceConfirmed>(0),
        [ViewDistanceConfirmed(2)]
    );
    let frozen = h.received::<TimeSync>(0).last().unwrap().time;
    h.pump_until(
        |h| h.received::<ChunkData>(0).len() >= Harness::chunks_for(2),
        500,
    );
    h.pump(4);
    // A confirmation must never be retransmitted as a fresh request.
    assert_eq!(
        h.received::<ViewDistanceConfirmed>(0),
        [ViewDistanceConfirmed(2)]
    );
    let sent = h.received::<ChunkData>(0);
    assert_eq!(sent.len(), Harness::chunks_for(2));
    assert_eq!(
        sent.iter().map(|c| c.pos).collect::<HashSet<_>>().len(),
        sent.len()
    );
    assert!(h.received::<ColumnUnload>(0).is_empty());
    // Both the wire subscription and the resident map shrink before resuming.
    h.send(0, ViewDistance(1));
    h.pump(3);
    assert_eq!(
        h.received::<ColumnUnload>(0).len(),
        5_usize.pow(2) - 3_usize.pow(2)
    );
    assert_eq!(
        h.server.world().resource::<ChunkMap>().0.len(),
        Harness::chunks_for(1)
    );
    assert_eq!(h.server.world().resource::<WorldClock>().time(), frozen);
}
