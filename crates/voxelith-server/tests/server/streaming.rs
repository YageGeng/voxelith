use std::collections::HashSet;

use bevy::{math::DVec3, prelude::*};
use bevy_replicon::{
    prelude::{ServerMessages, ServerSystems},
    shared::message::registry::RemoteMessageRegistry,
};
use voxelith_core::{BlockId, BlockPos, CHUNK_SIZE, ChunkPos, WORLD_HEIGHT};
use voxelith_protocol::*;
use voxelith_server::{ChunkMap, WorldClock};

use super::harness::{Harness, TestWorld};

/// Generation completion order must not bypass priority or the tick budget.
#[test]
fn streams_nearby_chunks() {
    // A radius of one fits inside a single batch with the larger budget.
    let mut save = TestWorld::new();
    save.0.view_radius = 2;
    let mut h = Harness::open(save, 1);
    h.hello(0, PROTOCOL_VERSION);
    let expected = Harness::chunks_for(h.save.0.view_radius);
    let mut before = 0;
    h.pump_until(
        |h| {
            let count = h.received::<ChunkData>(0).len();
            // Assert the observable wire budget independently of the internal queue.
            assert!(count - before <= 128);
            before = count;
            count >= expected
        },
        500,
    );
    h.pump(3);
    let data = h.received::<ChunkData>(0);
    assert_eq!(data.len(), expected);
    // Sort relative to the actual spawn chunk, including its vertical layer.
    let center = BlockPos(h.spawn.floor().as_ivec3()).chunk().0;
    let mut seen = HashSet::new();
    let mut last = (0, 0);
    for chunk in data {
        let p = chunk.pos.0;
        assert!(seen.insert(p));
        assert!(
            (p - center).xz().abs().max_element() <= 2 && chunk.pos.in_world()
        );
        // Complete nearer columns before trading vertical proximity across columns.
        let delta = p - center;
        let distance = (delta.xz().length_squared(), delta.y.abs());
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
        assert_eq!(*chunk.storage, expected);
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

/// Crossing a vertical boundary reprioritizes demand without scanning for evictions.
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
    assert!(h.received::<ChunkUnload>(0).is_empty());
    assert_eq!(h.received::<ChunkData>(0).len(), Harness::chunks_for(1));
}

/// Retain the extra ring until the original column lies beyond R + 1.
#[test]
fn moving_away_unloads() {
    let mut h = Harness::playing(2);
    let old = Harness::target(h.spawn).chunk();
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
    assert!(!h.received::<ChunkUnload>(0).iter().any(|u| u.pos == old));
    assert!(h.server.world().resource::<ChunkMap>().0.contains_key(&old));
    h.pump(2);
    assert!(h.received::<Correction>(0).is_empty());
    assert!(h.received::<ChunkUnload>(0).iter().any(|u| u.pos == old));
    // The stationary client still owns the old column. Deltas go only there.
    let pos = Harness::target(h.spawn);
    h.stamp(pos, BlockId::AIR);
    let block = BlockId(1);
    h.equip(1, block);
    h.send(1, PlaceBlock { pos, slot: 0 });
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
    let pos = Harness::target(h.spawn);
    h.stamp(pos, BlockId::AIR);
    let block = BlockId(1);
    h.equip(1, block);
    h.send(1, PlaceBlock { pos, slot: 0 });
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
    // The remaining client changed vector slots but kept its original name.
    let start = h.above_terrain("Player1");
    let distance = (old.0.x + 3) * CHUNK_SIZE - start.x.floor() as i32;
    for step in (2..distance).step_by(2) {
        h.move_to(start + DVec3::X * f64::from(step));
    }
    assert!(!h.received::<ChunkUnload>(0).iter().any(|u| u.pos == old));
    h.move_to(start + DVec3::X * f64::from(distance));
    assert!(h.received::<ChunkUnload>(0).iter().any(|u| u.pos == old));
    assert!(!h.server.world().resource::<ChunkMap>().0.contains_key(&old));
}

/// Preserve cross-channel order before the local transport drains the packets.
#[derive(Resource, Default)]
struct StreamOrder(Vec<usize>);

impl StreamOrder {
    /// Record only column and chunk envelopes, leaving their payloads to the client.
    fn record(
        messages: Res<'_, ServerMessages>,
        registry: Res<'_, RemoteMessageRegistry>,
        mut order: ResMut<'_, Self>,
    ) {
        let climate = registry
            .server_message_channel::<ColumnClimate>()
            .expect("climate channel");
        let chunk = registry
            .server_message_channel::<ChunkData>()
            .expect("chunk channel");
        order
            .0
            .extend(messages.iter_sent().filter_map(|(_, channel, _)| {
                (channel == climate || channel == chunk).then_some(channel)
            }));
    }
}

/// Match actual packet order to the two ordered client inboxes across batches.
#[test]
fn column_climate_precedes_chunk_data_once() {
    let mut save = TestWorld::new();
    save.0.view_radius = 2;
    let mut h = Harness::open(save, 1);
    h.server.init_resource::<StreamOrder>().add_systems(
        PostUpdate,
        StreamOrder::record
            .after(ServerSystems::Send)
            .before(ServerSystems::SendPackets),
    );
    h.hello(0, PROTOCOL_VERSION);
    let count = Harness::chunks_for(h.save.0.view_radius);
    h.pump_until(|h| h.received::<ChunkData>(0).len() >= count, 500);
    let world = h.server.world();
    let climate = world
        .resource::<RemoteMessageRegistry>()
        .server_message_channel::<ColumnClimate>()
        .unwrap();
    let mut columns = h.received::<ColumnClimate>(0).iter();
    let mut chunks = h.received::<ChunkData>(0).iter();
    let mut seen = HashSet::new();
    for &channel in &world.resource::<StreamOrder>().0 {
        if channel == climate {
            let data = columns.next().expect("delivered climate");
            assert!(seen.insert(data.column));
            // Compare every quantised cell using the same wire format as the loader.
            assert_eq!(
                *data,
                ColumnClimate::from((
                    data.column,
                    &h.generator().column_climate(data.column)
                ))
            );
        } else {
            assert!(
                seen.contains(
                    &chunks.next().expect("delivered chunk").pos.0.xz()
                )
            );
        }
    }
    assert_eq!(seen.len(), count / voxelith_core::CHUNK_LAYERS as usize);
    assert!(columns.next().is_none() && chunks.next().is_none());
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
        h.received::<ChunkUnload>(0).iter().map(|c| c.pos).collect();
    assert_eq!(sent.len() - removed.len(), Harness::chunks_for(1));
    let center = BlockPos(h.spawn.floor().as_ivec3()).chunk().0.xz();
    assert!(sent.iter().all(|c| removed.contains(&c.pos)
        == ((c.pos.0.xz() - center).abs().max_element() > 1)));
    h.send(0, ViewDistance(2));
    let expected = removed.len() + Harness::chunks_for(2);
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
    assert!(h.received::<ChunkUnload>(0).is_empty());
    // Both the wire subscription and the resident map shrink before resuming.
    h.send(0, ViewDistance(1));
    h.pump(3);
    assert_eq!(
        h.received::<ChunkUnload>(0).len(),
        Harness::chunks_for(2) - Harness::chunks_for(1)
    );
    assert_eq!(
        h.server.world().resource::<ChunkMap>().0.len(),
        Harness::chunks_for(1)
    );
    assert_eq!(h.server.world().resource::<WorldClock>().time(), frozen);
}
