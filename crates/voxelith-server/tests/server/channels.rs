//! Lead water from a lake to a field, and cut it off in every way.
use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, FarmWater, Flow, GameMode, HeldSlot::Hotbar,
};
use voxelith_protocol::Pause;
use voxelith_server::{ChunkMap, ServerConfig};

use super::harness::{Harness, NOON};

impl Harness {
    /// Dig a ditch in the ground of a meadow to the north, and lay so many channels into it.
    /// The lake is the cell before the first of them.
    fn ditch(&mut self, start: IVec3, count: i32) -> Vec<BlockPos> {
        let ground = BlockPos::from(self.spawn - DVec3::Y);
        let cells: Vec<_> = (0..count)
            .map(|z| BlockPos(ground.0 + start - IVec3::Z * z))
            .collect();
        let lake = BlockPos(ground.0 + start + IVec3::Z);
        self.put_up(lake, "base:water-fresh");
        for &at in &cells {
            self.put_up(at, "base:water-channel");
        }
        self.pump(2);
        cells
    }

    /// Tell whether each of some channels has water in it. All of them have to be channels.
    fn full(&self, cells: &[BlockPos]) -> Vec<bool> {
        let blocks = &self.content.blocks;
        let of = |at: &BlockPos| {
            let def = blocks.def(self.block(*at)).expect("known");
            match def.flow() {
                Some(Flow::Wet(_)) => true,
                Some(Flow::Dry(_) | Flow::Shut) => false,
                None => unreachable!("{} at {at:?}", def.code),
            }
        };
        cells.iter().map(of).collect()
    }

    /// Count the channels with water, which have to be the first ones.
    fn flow(&self, cells: &[BlockPos]) -> usize {
        let full = self.full(cells);
        let count = full.iter().filter(|it| **it).count();
        assert!(full.iter().take(count).all(|it| *it), "{full:?}");
        count
    }
}

/// The water goes so far and no farther, also over the borders of chunks, and both ends of
/// the session see the same blocks.
#[test]
fn a_channel_carries_water_to_its_end() {
    let mut h = Harness::meadow(NOON, 1, &[]);
    let line = h.ditch(IVec3::new(3, 0, 20), 60);
    let chunks = |at: &BlockPos| at.chunk().0.z;
    assert!(chunks(&line[0]) > chunks(&line[47]), "all in one chunk");
    assert_eq!(h.flow(&line), 48);
    // Bends count along the channel, and a second lake at the end fills the rest.
    let end = line[59];
    h.put_up(BlockPos(end.0 - IVec3::Z), "base:water-fresh");
    h.pump(2);
    assert_eq!(h.flow(&line), 60);
    // Channels join only among themselves and with the water.
    let look = |h: &Harness, at: BlockPos| {
        let def = h.content.blocks.def(h.block(at)).unwrap();
        def.code.clone()
    };
    assert_eq!(look(&h, line[0]), "base:water-channel-wet-ns");
    let side = BlockPos(line[30].0 + IVec3::X);
    h.put_up(side, "base:water-channel");
    h.pump(2);
    assert_eq!(look(&h, side), "base:water-channel-wet-w");
    assert_eq!(look(&h, line[30]), "base:water-channel-wet-nes");
    // Without the lakes nothing keeps the water, although the channels touch each other.
    h.put_up(BlockPos(end.0 - IVec3::Z), "base:sand");
    h.put_up(BlockPos(line[0].0 + IVec3::Z), "base:sand");
    h.pump(2);
    assert_eq!(h.flow(&line), 0);
}

/// A ring of channels does not feed itself, and salt water never gets in.
#[test]
fn only_a_lake_feeds_a_channel() {
    let mut h = Harness::meadow(NOON, 1, &[]);
    let ground = BlockPos::from(h.spawn - DVec3::Y);
    let lake = BlockPos(ground.0 + IVec3::new(5, 0, 0));
    let ring = [
        (4, 0),
        (4, 1),
        (4, 2),
        (3, 2),
        (2, 2),
        (2, 1),
        (2, 0),
        (3, 0),
    ];
    let ring = ring.map(|(x, z)| BlockPos(ground.0 + IVec3::new(x, 0, z)));
    for at in ring {
        h.put_up(at, "base:water-channel");
    }
    for (water, full) in [
        ("base:water-salt", false),
        ("base:water-fresh", true),
        ("base:lake-ice", true),
        ("base:granite", false),
    ] {
        h.put_up(lake, water);
        h.pump(2);
        assert_eq!(h.full(&ring), [full; 8], "{water}");
    }
    // Water above or below a channel is not beside it.
    let above = BlockPos(ring[0].0 + IVec3::Y);
    h.put_up(above, "base:water-fresh");
    h.pump(2);
    assert_eq!(h.full(&ring), [false; 8]);
}

/// A gate cuts off all that lies behind it, and a gap does the same until somebody closes
/// it. Whoever breaks a full channel gets it back empty.
#[test]
fn gates_and_gaps_cut_the_water_off() {
    let mut h = Harness::meadow(NOON, 1, &[]);
    let line = h.ditch(IVec3::new(0, 0, 2), 12);
    let gate = line[4];
    h.put_up(gate, "base:sluice-gate");
    h.pump(2);
    assert_eq!(h.flow(&line), 4);
    h.player(0).mode = GameMode::Survival;
    for (open, count) in [(true, 12), (false, 4), (true, 12)] {
        h.interact(0, gate, Hotbar(0));
        h.pump(2);
        assert_eq!(h.flow(&line), count, "{open}");
        let code = h.code(gate);
        assert_eq!(code.contains("open"), open, "{code}");
        assert_eq!(code.contains("wet"), open, "{code}");
    }
    h.break_down(line[2]);
    let left: Vec<_> = [&line[..2], &line[3..]].concat();
    assert_eq!(h.flow(&left), 2);
    assert_eq!(h.spilled(), [("base:water-channel", 1)]);
    h.put_up(line[2], "base:water-channel");
    h.pump(2);
    assert_eq!(h.flow(&line), 12);
}

/// A field beside a full channel is as wet as at a lake, and learns at once when it is not.
#[test]
fn fields_drink_from_channels() {
    let mut h = Harness::meadow(NOON, 1, &[]);
    let line = h.ditch(IVec3::new(0, 0, 2), 12);
    let fields = [1, 3, 4]
        .map(|x| BlockPos(line[9].0 + IVec3::X * x))
        .map(|at| (h.put_up(at, "base:farmland-medium"), at).1);
    let water =
        |h: &Harness| fields.map(|at| h.layer(at).farms[&at.local()].water);
    let wet = [FarmWater::Fresh(1), FarmWater::Fresh(3), FarmWater::Dry];
    assert_eq!(water(&h), wet);
    // The next hour finds as much moisture as a lake would give.
    h.wait_hours(1.);
    for at in fields {
        let farm = h.layer(at).farms[&at.local()];
        assert!(farm.moisture >= farm.water.moisture(), "{farm:?}");
    }
    let lake = BlockPos(line[0].0 + IVec3::Z);
    h.put_up(lake, "base:sand");
    h.pump(2);
    assert_eq!(water(&h), [FarmWater::Dry; 3]);
    h.put_up(lake, "base:water-fresh");
    h.pump(2);
    assert_eq!(water(&h), wet);
}

/// Nobody guesses what lies in a chunk that is not there. The channel stays as it was, and
/// finds out as soon as the land is back.
#[test]
fn channels_wait_for_the_land_upstream() {
    let mut h = Harness::meadow(NOON, 1, &[]);
    // The lake lies at the southern end of the land in view.
    let rim = (h.center().y + 3) * CHUNK_SIZE - 3 - h.spawn.floor().z as i32;
    let line = h.ditch(IVec3::new(0, 0, rim), 48);
    let lake = BlockPos(line[0].0 + IVec3::Z);
    assert_eq!(h.flow(&line), 48);
    let away = |h: &mut Harness, columns: i32| {
        let shift = DVec3::Z * f64::from(columns * CHUNK_SIZE);
        h.move_player(h.spawn - shift);
        let there = |h: &Harness, at: BlockPos| {
            let chunks = h.server.world().resource::<ChunkMap>();
            chunks.0.contains_key(&at.chunk())
        };
        let gone = columns > 0;
        h.pump_until(|h| there(h, lake) != gone && there(h, line[47]), 400);
        h.pump(2);
    };
    let near: Vec<_> = {
        away(&mut h, 2);
        let chunks = h.server.world().resource::<ChunkMap>();
        let there = |at: &&BlockPos| chunks.0.contains_key(&at.chunk());
        line.iter().filter(there).copied().collect()
    };
    assert!(near.len() < 48 && near.len() > 10, "{}", near.len());
    assert_eq!(h.full(&near), vec![true; near.len()]);
    // An edit in between looks at the channel again, and knows no more than before.
    h.put_up(BlockPos(near[4].0 + IVec3::X), "base:water-channel");
    h.pump(2);
    assert_eq!(h.full(&near), vec![true; near.len()]);
    // What a gap cuts off has neither a lake nor any land where one could be.
    h.put_up(near[5], "base:sand");
    h.pump(2);
    assert_eq!(h.full(&near[..5]), [true; 5]);
    assert_eq!(h.full(&near[6..]), vec![false; near.len() - 6]);
    // The gap is closed, but nobody can tell whether water comes from beyond the rim.
    h.put_up(near[5], "base:water-channel");
    h.pump(2);
    assert_eq!(h.full(&near[..5]), [true; 5]);
    assert_eq!(h.full(&near[5..]), vec![false; near.len() - 5]);
    away(&mut h, 0);
    assert_eq!(h.flow(&line), 48);
}

/// Shut gates take the water from the fields behind them at once, however many channels lie
/// above them and however many gates shut together. Nobody waters them on the disk, although the world is saved in the same tick.
#[test]
fn shut_gates_are_saved_with_all_that_they_do() {
    let mut h = Harness::meadow(NOON, 1, &[]);
    h.save.0.view_radius = 3;
    let mut h = h.reopen_at(NOON);
    let rim = (h.center() + IVec2::splat(-3)).origin();
    let height = h.spawn.floor().y as i32 + 20;
    let across = 7 * CHUNK_SIZE;
    // The water comes from the south.
    let at =
        |x, z| BlockPos(IVec3::new(rim.x + x, height, rim.y + across - 1 - z));
    // All of the land is full of channels but for a hole, into which three rows lead.
    let dry = h.id("base:water-channel-nesw");
    let mid = across / 2;
    let hole = |(x, z): &(i32, i32)| {
        (x - mid).abs() <= 9 && (mid..mid + 14).contains(z)
    };
    let land = (0..across).flat_map(|x| (0..across).map(move |z| (x, z)));
    for (x, z) in land.filter(|it| !hole(it)) {
        h.stamp(at(x, z), dry);
    }
    h.put_up(at(mid + 1, mid - 2), "base:water-fresh");
    let lines = [-3, 0, 3].map(|x| {
        let line = (0..12).map(|z| at(mid + x, mid + z));
        line.collect::<Vec<_>>()
    });
    for &at in lines.iter().flatten() {
        h.put_up(at, "base:water-channel");
    }
    let fields = lines.each_ref().map(|line| BlockPos(line[10].0 + IVec3::X));
    for field in fields {
        h.put_up(field, "base:farmland-medium");
        // The rain must not water it.
        h.put_up(BlockPos(field.0 + IVec3::Y * 3), "base:granite");
    }
    h.pump(5);
    h.wait_hours(1.);
    for line in &lines {
        h.put_up(line[0], "base:sluice-gate-open");
    }
    h.pump(2);
    let flows = |h: &Harness| lines.each_ref().map(|line| h.flow(line));
    assert_eq!(flows(&h), [12; 3]);
    let farms =
        |h: &Harness| fields.map(|field| h.layer(field).farms[&field.local()]);
    for farm in farms(&h) {
        assert_eq!(farm.water, FarmWater::Fresh(1));
        assert!(farm.moisture > 0.7, "{farm:?}");
    }
    // The host pauses at the moment when the gates shut.
    h.move_player(lines[1][1].0.as_dvec3() + DVec3::new(0.5, 1., 0.5));
    h.server.world_mut().resource_mut::<ServerConfig>().pausable = true;
    let hour = h.hours();
    h.pump(1);
    for line in &lines {
        h.interact(0, line[0], Hotbar(0));
    }
    h.send(0, Pause(true));
    h.pump_until(|h| h.save.is_younger(hour), 300);
    for line in &lines {
        assert_eq!(h.code(line[0]), "sluice-gate");
    }
    let h = h.reopen_at(hour + 72.);
    for (line, farm) in lines.iter().zip(farms(&h)) {
        assert_eq!(h.flow(&line[1..]), 0);
        assert_eq!(farm.water, FarmWater::Dry);
        assert!(farm.moisture < 0.1, "{farm:?}");
    }
}

/// The disk can be older at one end of a channel than at the other. Loading sorts that out,
/// and what is right stays as it is.
#[test]
fn loading_looks_at_the_channels_again() {
    let mut h = Harness::meadow(NOON, 1, &[]);
    let line = h.ditch(IVec3::new(0, 0, 2), 12);
    let lone = BlockPos(line[0].0 + IVec3::X * 6);
    h.put_up(lone, "base:water-channel");
    h.pump(2);
    let mut h = h.come_back();
    assert_eq!((h.flow(&line), h.full(&[lone])), (12, vec![false]));
    // These two are wrong, without any edit that the simulation could have seen.
    h.stamp(line[11], h.id("base:water-channel-s"));
    h.stamp(lone, h.id("base:water-channel-wet"));
    for at in [line[11], lone] {
        h.layer_mut(at).dirty = true;
    }
    let mut h = h.come_back();
    h.pump(2);
    assert_eq!((h.flow(&line), h.full(&[lone])), (12, vec![false]));
}

/// People and animals walk over a channel as over any ground, however narrow they are.
#[test]
fn nobody_gets_stuck_in_a_channel() {
    let herds = [("base:chicken", &[DVec3::new(1.5, 0., -4.5)][..])];
    let mut h = Harness::meadow(NOON, 1, &herds);
    h.ditch(IVec3::new(1, 0, 2), 20);
    h.pump(60);
    let top = h.spawn.y;
    let found = h.animals();
    assert!(found.iter().all(|it| it.at.y >= top), "{found:?}");
    let channel = h.id("base:water-channel-wet-ns");
    let mut boxes = Vec::new();
    let at = BlockPos(IVec3::ZERO);
    h.content.blocks.collision_boxes(channel, at, &mut boxes);
    assert_eq!(boxes.len(), 1);
    assert_eq!((boxes[0].min, boxes[0].max), (DVec3::ZERO, DVec3::ONE));
    assert!(!h.content.blocks.def(channel).unwrap().is_fence());
    assert_ne!(channel, BlockId::AIR);
}
