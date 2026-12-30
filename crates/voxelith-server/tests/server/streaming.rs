use std::collections::HashSet;

use bevy::{math::DVec3, prelude::*, time::TimeUpdateStrategy};
use voxelith_core::{
    BlockId, BlockPos, CHUNK_LAYERS, CHUNK_SIZE, ChunkPos, ColumnPos,
    WORLD_HEIGHT,
};
use voxelith_protocol::*;
use voxelith_server::{ChunkMap, ServerPlugin, WorldClock};

use super::harness::{Damaged, Harness, TestWorld};

/// Whole columns arrive nearest first, whatever finishes first and whatever the tick budget.
#[test]
fn streams_nearby_columns() {
    let mut save = TestWorld::new();
    save.0.view_radius = 4;
    let mut h = Harness::open(save, 1);
    h.hello(0, PROTOCOL_VERSION);
    let expected = Harness::chunks_for(h.save.0.view_radius);
    let layers = CHUNK_LAYERS as usize;
    let (mut before, mut events) = (0, 0);
    h.pump_until(
        |h| {
            // Everything about a column counts. The last one may exceed the budget.
            let sizes = h.received::<TerrainEvent>(0)[events..]
                .iter()
                .map(TerrainEvent::size);
            let sizes: Vec<_> = sizes.collect();
            let last = sizes.len().saturating_sub(layers + 1);
            assert!(sizes[..last].iter().sum::<usize>() < 2 << 20);
            events += sizes.len();
            let data = h.received::<ChunkData>(0);
            assert_eq!(data.len() % layers, 0);
            before = data.len();
            before >= expected
        },
        500,
    );
    h.pump(3);
    let data = h.received::<ChunkData>(0);
    assert_eq!(data.len(), expected);
    let center = BlockPos::from(h.spawn).column();
    let mut seen = HashSet::new();
    let mut last = 0;
    for column in data.chunks(layers) {
        let own = column[0].pos.column();
        assert!(seen.insert(own));
        assert!(
            column
                .iter()
                .map(|chunk| chunk.pos)
                .eq(ChunkPos::column_layers(own))
        );
        let distance = own.distance_squared(center.0);
        assert!(distance >= last);
        last = distance;
    }
}

/// A gap has a name, so that the client can finish its column. It does not keep anybody out
/// who only passes, and a repaired file brings the layer back.
#[test]
fn damaged_layers_are_named_until_they_load() {
    let mut h = Harness::connected(1);
    let spawn = BlockPos::from(h.spawn).chunk();
    // The sky far above the neighbouring column.
    let gap = ChunkPos((spawn.0 + IVec3::X).with_y(CHUNK_LAYERS - 1));
    assert!(gap.0.y > spawn.0.y + 1);
    let path = h.save.chunk_path(gap);
    std::fs::write(&path, b"damaged").unwrap();
    h.hello(0, PROTOCOL_VERSION);
    let expected = Harness::chunks_for(1) - 1;
    h.pump_until(|h| h.received::<ChunkData>(0).len() == expected, 300);
    h.pump(3);
    assert_eq!(h.received::<Damaged>(0), [Damaged(gap)]);
    // The gap takes the place of its data, so the column is complete after all.
    let layers = h.received::<TerrainEvent>(0).iter();
    let layers: Vec<_> = layers
        .filter_map(|event| match event {
            TerrainEvent::Data(data) => Some(data.pos),
            &TerrainEvent::Damaged(pos) => Some(pos),
            _ => None,
        })
        .filter(|pos| pos.0.xz() == gap.0.xz())
        .collect();
    assert!(layers.into_iter().eq(ChunkPos::column_layers(gap.column())));
    h.move_player(h.spawn + DVec3::X * f64::from(CHUNK_SIZE));
    h.pump(4);
    assert!(h.received::<Rejected>(0).is_empty());
    assert!(!h.server.world().resource::<ChunkMap>().0.contains_key(&gap));
    // Nothing that has been made up for the gap may end up in the save.
    assert_eq!(std::fs::read(&path).unwrap(), b"damaged");
    std::fs::remove_file(&path).unwrap();
    h.move_player(h.spawn);
    h.pump(2);
    h.round_trip();
    h.pump_until(
        |h| h.received::<ChunkData>(0).iter().any(|it| it.pos == gap),
        300,
    );
    assert_eq!(h.received::<Damaged>(0).len(), 1);
}

/// Whoever can walk into a column is let in there again, whatever is missing above or below.
#[test]
fn a_gap_away_from_the_body_lets_everybody_back_in() {
    let mut h = Harness::connected(2);
    let there = h.spawn + DVec3::X * f64::from(CHUNK_SIZE);
    let own = BlockPos::from(there).chunk();
    for y in [own.0.y - 1, CHUNK_LAYERS - 1] {
        let gap = h.save.chunk_path(ChunkPos(own.0.with_y(y)));
        std::fs::write(gap, b"damaged").unwrap();
    }
    h.hello(0, PROTOCOL_VERSION);
    h.pump_until(|h| h.received::<Damaged>(0).len() == 2, 300);
    h.move_player(there);
    h.pump(4);
    assert!(h.received::<Rejected>(0).is_empty());
    // The next connection takes the place of the first one, and its name.
    drop(h.clients.remove(0));
    h.pump(4);
    h.hello(0, PROTOCOL_VERSION);
    h.pump_until(|h| h.received::<Damaged>(0).len() == 2, 300);
    h.pump(4);
    assert!(h.received::<Rejected>(0).is_empty());
    assert_eq!(h.received::<Welcome>(0)[0].pose.position, there);
}

/// A swimmer gets closer to a gap above than anybody who stands, and is let in there again.
#[test]
fn a_swimmer_right_below_a_gap_comes_back() {
    let mut h = Harness::connected(2);
    let spawn = BlockPos::from(h.spawn).chunk();
    let gap = ChunkPos(spawn.0 + IVec3::Y);
    std::fs::write(h.save.chunk_path(gap), b"damaged").unwrap();
    h.hello(0, PROTOCOL_VERSION);
    h.pump_until(|h| h.received::<Damaged>(0).len() == 1, 300);
    let roof = gap.origin().0.y;
    let water = h.id("base:water-fresh");
    let column = h.spawn.floor().as_ivec3();
    for y in column.y..roof {
        h.stamp(BlockPos(column.with_y(y)), water);
    }
    // The body fits below the gap, but nobody could stand up here.
    let below = h.spawn.with_y(f64::from(roof) - 0.75);
    *h.pose(0) = PlayerPose::builder()
        .position(below - DVec3::Y * 0.125)
        .yaw(0.)
        .pitch(0.)
        .posture(Posture::Swimming)
        .build();
    h.pump(2);
    let pose = PlayerPose::builder()
        .position(below)
        .yaw(0.)
        .pitch(0.)
        .posture(Posture::Swimming)
        .build();
    h.send(0, PlayerMove(pose));
    h.pump(2);
    assert!(h.received::<Correction>(0).is_empty());
    assert_eq!(h.pose(0).position, below);
    // The body stays flat without any water as well, since nobody can stand up into the gap.
    for y in column.y..roof {
        h.stamp(BlockPos(column.with_y(y)), BlockId::AIR);
    }
    let mut lower = pose;
    lower.position.y -= 0.0625;
    h.send(0, PlayerMove(lower));
    h.pump(2);
    assert!(h.received::<Correction>(0).is_empty());
    assert_eq!(*h.pose(0), lower);
    drop(h.clients.remove(0));
    h.pump(4);
    h.hello(0, PROTOCOL_VERSION);
    h.pump_until(|h| h.received::<Damaged>(0).len() == 1, 300);
    h.pump(4);
    assert!(h.received::<Rejected>(0).is_empty());
    assert_eq!(h.received::<Welcome>(0)[0].pose, lower);
}

/// Nobody can be inside of a gap, because nothing there lets anybody move.
#[test]
fn a_gap_around_the_body_refuses_entry() {
    let mut h = Harness::connected(1);
    let gap = BlockPos::from(h.spawn).chunk();
    std::fs::write(h.save.chunk_path(gap), b"damaged").unwrap();
    h.hello(0, PROTOCOL_VERSION);
    h.pump_until(|h| !h.received::<Rejected>(0).is_empty(), 300);
    let reasons = h.received::<Rejected>(0).iter().map(|it| &it.reason);
    assert!(reasons.eq(["failed.damaged_chunk"]));
}

/// No part of a body gets into a gap, on whichever side it lies, and whoever only touches one
/// is let in there again.
#[test]
fn a_body_stops_in_front_of_a_gap() {
    let mut h = Harness::connected(2);
    // High above the ground, so that nothing else is in the way.
    let own = BlockPos::from(h.spawn).chunk().0.with_y(CHUNK_LAYERS - 2);
    let gaps = [own + IVec3::Y, own + IVec3::X].map(ChunkPos);
    for gap in gaps {
        std::fs::write(h.save.chunk_path(gap), b"damaged").unwrap();
    }
    h.hello(0, PROTOCOL_VERSION);
    h.pump_until(|h| h.received::<Damaged>(0).len() == 2, 300);
    let size = f64::from(CHUNK_SIZE);
    let edge = (own + IVec3::ONE).as_dvec3() * size;
    let body = Posture::Standing.bounds(DVec3::ZERO);
    let middle = edge - DVec3::splat(size / 2.);
    let mut refused = 0;
    for axis in [DVec3::Y, DVec3::X] {
        // The head just touches the one gap from below, a shoulder the other from the side.
        let reach = (edge - body.max) * axis;
        let touching = middle * (DVec3::ONE - axis) + reach;
        h.move_player(touching);
        h.move_to(touching + axis / 16.);
        h.pump(2);
        refused += 1;
        let corrections = h.received::<Correction>(0);
        assert_eq!(corrections.len(), refused, "{axis}");
        assert_eq!(corrections[refused - 1].position, touching);
        // The way along the gap stays open.
        let aside = touching - (DVec3::ONE - axis) / 16.;
        h.move_to(aside);
        h.pump(2);
        assert_eq!(h.received::<Correction>(0).len(), refused, "{axis}");
        assert_eq!(h.pose(0).position, aside);
    }
    let last = h.pose(0).position;
    // The next connection takes the place of the first one, and its name.
    drop(h.clients.remove(0));
    h.pump(4);
    h.hello(0, PROTOCOL_VERSION);
    h.pump_until(|h| h.received::<Damaged>(0).len() == 2, 300);
    h.pump(4);
    assert!(h.received::<Rejected>(0).is_empty());
    assert_eq!(h.received::<Welcome>(0)[0].pose.position, last);
    // A shoulder in there is stuck like the whole body.
    h.move_player(last + DVec3::X / 16.);
    h.pump_until(|h| !h.received::<Rejected>(0).is_empty(), 20);
}

/// Nobody can tell yet whether a layer that is still on its way is damaged, so everybody
/// waits in front of it.
#[test]
fn a_body_waits_for_a_layer_on_its_way() {
    let mut h = Harness::playing(1);
    let own = BlockPos::from(h.spawn).chunk().0.with_y(CHUNK_LAYERS - 2);
    let edge = (own + IVec3::ONE).as_dvec3() * f64::from(CHUNK_SIZE);
    let reach = Posture::Standing.bounds(DVec3::ZERO).max.x;
    let touching = edge - DVec3::new(reach, 16., 16.);
    // The next column goes, as if nobody had ever loaded it. Its files are intact.
    let column = ChunkPos::column_layers(ColumnPos(own.xz() + IVec2::X));
    h.move_player(touching);
    for pos in column {
        h.server
            .world_mut()
            .resource_mut::<ChunkMap>()
            .0
            .remove(&pos);
    }
    h.send(
        0,
        PlayerMove(
            PlayerPose::builder()
                .position(touching + DVec3::X / 16.)
                .yaw(0.)
                .pitch(0.)
                .build(),
        ),
    );
    h.pump(3);
    assert!(h.received::<Damaged>(0).is_empty());
    assert_eq!(h.received::<Correction>(0).len(), 1);
    assert_eq!(h.pose(0).position, touching);
}

/// The server holds back the rest of the view while a client stands still. Afterwards every
/// layer arrives once, before any edit in it.
#[test]
fn stalled_client_holds_new_columns_back() {
    let mut save = TestWorld::new();
    save.0.view_radius = 5;
    let mut h = Harness::open(save, 1);
    h.hello(0, PROTOCOL_VERSION);
    h.clients[0].update();
    let mut most = 0;
    let mut edit = None;
    // The generator takes as long as it needs for the first columns. Afterwards there is
    // time for more than the limit allows.
    let mut rest = 60;
    for _ in 0..5000 {
        h.server.update();
        let world = h.server.world_mut();
        let backlogs = world.query::<&Backlog>().single(world).unwrap();
        most = most.max(backlogs.bytes());
        // The first columns are on their way long before the others are.
        let at = Harness::target(h.spawn);
        if edit.is_none() && most > 1 << 20 {
            h.put_up(at, "base:granite");
            edit = Some(at);
        }
        rest -= i32::from(edit.is_some());
        if rest == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // The last column may exceed the limit, and the cells of others take less on the wire.
    assert!((1 << 20..3 << 20).contains(&most), "{most} bytes");
    h.clients[0].update();
    let expected = Harness::chunks_for(5);
    let first = h.received::<ChunkData>(0).len();
    assert!((1..expected).contains(&first));
    h.pump_until(|h| h.received::<ChunkData>(0).len() >= expected, 500);
    let data = h.received::<ChunkData>(0);
    assert_eq!(data.len(), expected);
    let unique: HashSet<_> = data.iter().map(|it| it.pos).collect();
    assert_eq!(unique.len(), expected);
    let edit = edit.expect("an edit during the pause");
    let events = h.received::<TerrainEvent>(0);
    let place = |wanted: &dyn Fn(&TerrainEvent) -> bool| {
        events.iter().position(wanted).expect("delivered event")
    };
    let data = place(
        &|event| matches!(event, TerrainEvent::Data(it) if it.pos == edit.chunk()),
    );
    let edit = place(
        &|event| matches!(event, TerrainEvent::Edit(it) if it.pos == edit),
    );
    assert!(data < edit);
}

/// A server that was late catches up with several ticks at once. They must not flood a client
/// that has just worked off everything else.
#[test]
fn ticks_of_one_update_share_a_budget() {
    let mut save = TestWorld::new();
    save.0.view_radius = 8;
    let mut h = Harness::open(save, 1);
    h.hello(0, PROTOCOL_VERSION);
    h.clients[0].update();
    let expected = Harness::chunks_for(8);
    // The land comes in while the client stands still.
    let start = std::time::Instant::now();
    while h.server.world().resource::<ChunkMap>().0.len() < expected {
        h.server.update();
        assert!(start.elapsed() < std::time::Duration::from_secs(20));
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    h.clients[0].update();
    h.server.insert_resource(TimeUpdateStrategy::ManualDuration(
        ServerPlugin::TICK * 5,
    ));
    h.server.update();
    let world = h.server.world_mut();
    let bytes = world.query::<&Backlog>().single(world).unwrap().bytes();
    assert!((1 << 20..3 << 20).contains(&bytes), "{bytes} bytes at once");
}

/// Compare every spawn layer with independent terrain, including fallback spawns.
#[test]
fn streams_generated_terrain() {
    let h = Harness::playing(1);
    let data = h.received::<ChunkData>(0);
    assert_eq!(data.len(), Harness::chunks_for(h.save.0.view_radius));
    let generator = h.generator();
    assert_eq!(h.spawn, generator.spawn_point());
    let feet = BlockPos::from(h.spawn);
    assert_eq!(feet.0.y, generator.surface_height(feet.0.x, feet.0.z) + 1);
    let column = feet.column();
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
            expected.extend(ChunkPos::column_layers(ColumnPos::new(x, z)));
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
    let unload = ColumnUnload(old.column());
    let start = h.above_terrain("Player0");
    let distance = (old.0.x + 3) * CHUNK_SIZE - start.x.floor() as i32;
    // Faster than any player could run.
    for step in (1..distance).step_by(2) {
        h.face(0, start + DVec3::X * f64::from(step), 0.);
        h.pump(1);
    }
    assert!(!h.received::<ColumnUnload>(0).contains(&unload));
    assert!(h.server.world().resource::<ChunkMap>().0.contains_key(&old));
    h.face(0, start + DVec3::X * f64::from(distance), 0.);
    h.pump(2);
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
    h.send(0, MiningTarget::from(Some(pos)));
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
    let unload = ColumnUnload(old.column());
    // The remaining client changed vector slots but kept its original name.
    let start = h.above_terrain("Player1");
    let distance = (old.0.x + 3) * CHUNK_SIZE - start.x.floor() as i32;
    for step in (2..distance).step_by(2) {
        h.move_player(start + DVec3::X * f64::from(step));
        h.pump(2);
    }
    assert!(!h.received::<ColumnUnload>(0).contains(&unload));
    h.move_player(start + DVec3::X * f64::from(distance));
    h.pump(2);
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
                assert!(seen.contains(&data.pos.column()));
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
    let column = Harness::target(h.spawn).column();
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
    let center = BlockPos::from(h.spawn).column();
    assert!(sent.iter().map(|c| c.pos.column()).all(|column| {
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
