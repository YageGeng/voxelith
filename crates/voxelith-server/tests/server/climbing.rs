//! Ladders on walls and ropes down shafts: hung up, climbed, and lost with whatever held them.
use std::f32::consts::FRAC_PI_2;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, CHUNK_SIZE, Face, HeldSlot::Hotbar,
    WORLD_HEIGHT,
};
use voxelith_protocol::MiningTarget;

use super::harness::Harness;

impl Harness {
    const ROPE: &str = "base:rope-hanging";

    /// Build a wall of granite three blocks east of the player, and name the cell in front
    /// of its foot.
    fn cliff(&mut self, height: i32) -> BlockPos {
        let foot = BlockPos(self.spawn.floor().as_ivec3() + IVec3::X * 2);
        for y in 0..height {
            let wall = BlockPos(foot.0 + IVec3::new(1, y, 0));
            self.stamp(wall, self.id("base:granite"));
        }
        foot
    }

    /// Hang so many parts of a rope into the air, the highest one here.
    fn trail(&mut self, top: BlockPos, parts: i32) {
        for y in 0..parts {
            let part = BlockPos(top.0 - IVec3::Y * y);
            self.stamp(part, self.id("base:rope-hanging-east"));
        }
    }

    /// Count the parts of a rope that hang below each other from here.
    fn trailing(&self, top: BlockPos) -> i32 {
        let parts = (0..).map(|y| BlockPos(top.0 - IVec3::Y * y));
        let blocks = &self.content.blocks;
        let rope = Some(blocks.kind(self.id(Self::ROPE)));
        parts
            .take_while(|&at| {
                at.in_world()
                    && Some(blocks.kind(self.cell(at).occupant())) == rope
            })
            .count() as i32
    }

    /// Click with whatever is in the hand, and tell whether it was charged.
    fn hang(&mut self, pos: BlockPos, face: Face) -> bool {
        let before = self.player(0).inventory.hotbar[0].map(|it| it.count);
        self.place_on(0, pos, face, Hotbar(0));
        self.pump(2);
        self.player(0).inventory.hotbar[0].map(|it| it.count) != before
    }
}

/// A ladder leans on the wall that was clicked, wherever the player looks. A click on the
/// ground leaves the choice to the eyes, and without a complete wall nothing happens.
#[test]
fn ladders_go_onto_the_clicked_wall() {
    let mut h = Harness::shaft();
    let foot = h.cliff(3);
    h.stamp(BlockPos(foot.0 - IVec3::Y), h.id("base:granite"));
    h.in_hand(0, "base:ladder", 9);
    let up = |y| BlockPos(foot.0 + IVec3::Y * y);
    let (home, north, east) = (h.spawn, 0., -FRAC_PI_2);
    for (y, face, yaw, lands) in [
        (0, Face::West, north, true),
        (1, Face::Up, north, false),
        (1, Face::Up, east, true),
        // The wall behind the click does not hold it, but the one ahead does.
        (2, Face::North, east, true),
        // Nothing is as high as this.
        (3, Face::West, east, false),
    ] {
        h.face(0, home, yaw);
        assert_eq!(h.hang(up(y), face), lands, "{y} {face:?}");
        let code = if lands { "ladder-east" } else { "air" };
        assert_eq!(h.code(up(y)), code, "{y} {face:?}");
    }
    // A slab has no complete side.
    let beside = BlockPos(foot.0 + IVec3::Z);
    h.stamp(BlockPos(beside.0 + IVec3::X), h.id("base:slab-planks"));
    assert!(!h.hang(beside, Face::West));
    // A ladder has no top for another one.
    assert!(!h.hang(up(3), Face::Up));
}

/// Whatever takes the wall away takes the ladder along, and exactly one comes back.
#[test]
fn ladders_fall_with_their_wall() {
    for way in ["mined", "a slab", "nothing", "opened"] {
        let mut h = Harness::shaft();
        let foot = h.cliff(1);
        let wall = BlockPos(foot.0 + IVec3::X);
        h.stamp(wall, h.id("base:planks"));
        if way == "opened" {
            // The panel of a shut door is a wall until somebody opens it.
            h.stamp(BlockPos(wall.0 - IVec3::Y), h.id("base:granite"));
            h.stamp(wall, h.id("base:door-east"));
            let upper = BlockPos(wall.0 + IVec3::Y);
            h.stamp(upper, h.id("base:door-upper-east"));
        }
        h.in_hand(0, "base:ladder", 1);
        assert!(h.hang(foot, Face::West), "{way}");
        match way {
            "mined" => h.break_down(wall),
            "a slab" => h.set(wall, h.id("base:slab-planks").into()),
            "nothing" => h.set(wall, BlockId::AIR.into()),
            _ => {
                h.interact(0, wall, Hotbar(0));
                h.pump(2);
                assert_eq!(h.code(wall), "door-open-east");
            },
        }
        assert_eq!(h.block(foot), BlockId::AIR, "{way}");
        let mut spilled = h.spilled();
        spilled.retain(|(code, _)| *code != "base:planks");
        assert_eq!(spilled, [("base:ladder", 1)], "{way}");
    }
}

/// The wall can be in another column. While nobody sees that one the ladder stays, and falls
/// as soon as both are in memory again.
#[test]
fn walls_count_across_columns() {
    let mut h = Harness::yard(1);
    let home = h.spawn;
    let feet = home.floor().as_ivec3();
    let seam = feet.x - feet.x.rem_euclid(CHUNK_SIZE);
    let wall = BlockPos(feet.with_x(seam) + IVec3::Y);
    let ladder = BlockPos(wall.0 - IVec3::X);
    assert_ne!(wall.column(), ladder.column());
    h.set(wall, h.id("base:granite").into());
    h.move_player(ladder.0.as_dvec3() - DVec3::X * 2.);
    h.in_hand(0, "base:ladder", 2);
    assert!(h.hang(ladder, Face::West));
    assert_eq!(h.code(ladder), "ladder-east");
    // Next to nothing at all it does not fall, but a new one has to wait.
    h.keep_only(ladder, wall, 2);
    h.move_player(ladder.0.as_dvec3() - DVec3::X * 2.);
    let below = BlockPos(ladder.0 - IVec3::Y);
    assert!(!h.hang(below, Face::West));
    h.set(below, h.id("base:granite").into());
    assert_eq!(h.code(ladder), "ladder-east");
    h.visit([ladder, wall]);
    assert_eq!(h.code(ladder), "ladder-east");
    h.keep_only(wall, ladder, 2);
    h.set(wall, BlockId::AIR.into());
    h.visit([ladder, wall]);
    assert_eq!(h.block(ladder), BlockId::AIR);
    assert_eq!(h.lying("base:ladder"), 1);
}

/// Any click on a rope adds one part to its end, however far down that is. A click that
/// cannot costs nothing.
#[test]
fn ropes_grow_at_the_end() {
    let most = BlockRegistry::LONGEST_ROPE as i32;
    let mut h = Harness::shaft();
    let mut top = h.cliff(3);
    top.0.y += 2;
    h.in_hand(0, "base:rope", 16);
    // The first one needs a hold. Under a block it looks the way of the player.
    assert!(!h.hang(BlockPos(top.0 + 2 * IVec3::Y), Face::West));
    assert!(h.hang(top, Face::West));
    assert_eq!(h.code(top), "rope-hanging-east");
    let ceiling = BlockPos(top.0 + IVec3::new(-1, 1, 0));
    h.stamp(ceiling, h.id("base:granite"));
    assert!(h.hang(BlockPos(ceiling.0 - IVec3::Y), Face::Down));
    // Its hold is the one above, not the wall behind.
    for (y, parts) in [(0, 2), (0, 3), (-2, 4), (0, 5)] {
        let part = BlockPos(top.0 + IVec3::Y * y);
        assert!(h.hang(part, Face::South), "{y}");
        assert_eq!(h.trailing(top), parts);
    }
    let end = |parts: i32| BlockPos(top.0 - IVec3::Y * parts);
    assert_eq!(h.code(end(4)), "rope-hanging-east");
    // Only the part under the hand has to be within reach.
    h.trail(top, most - 1);
    assert!(!h.hang(end(most - 2), Face::South));
    assert_eq!(h.trailing(top), most - 1);
    h.stamp(end(most - 1), h.id("base:granite"));
    assert!(!h.hang(top, Face::South));
    h.stamp(end(most - 1), BlockId::AIR);
    assert!(h.hang(top, Face::South));
    assert_eq!(h.trailing(top), most);
    assert!(!h.hang(top, Face::South), "it is long enough");
    // Neither the dead nor somebody far away can do it.
    h.trail(top, 3);
    h.stamp(end(3), BlockId::AIR);
    let home = h.spawn;
    h.move_player(home - DVec3::X * 9.);
    assert!(!h.hang(top, Face::South));
    h.move_player(home);
    assert!(h.hang(top, Face::South));
}

/// Two players at one rope in the same tick both get their part, one below the other.
#[test]
fn two_players_extend_one_rope() {
    let mut h = Harness::playing(2);
    h.bare_ground();
    let mut top = h.cliff(3);
    top.0.y += 2;
    h.trail(top, 2);
    for player in 0..2 {
        h.in_hand(player, "base:rope", 3);
        h.place(player, top, Hotbar(0));
    }
    h.pump(2);
    assert_eq!(h.trailing(top), 4);
    for player in 0..2 {
        let rest = h.player(player).inventory.hotbar[0].unwrap();
        assert_eq!(rest.count, 2);
    }
}

/// A cut takes everything below it along, also in front of a wall that could hold the rest
/// and across layers. Every part comes back once, and what hangs above stays.
#[test]
fn a_cut_drops_the_rest_of_a_rope() {
    for (cut, walled) in [(0, false), (0, true), (2, true), (31, true)] {
        let mut h = Harness::shaft();
        let feet = h.spawn;
        let mut top = BlockPos(feet.floor().as_ivec3() + IVec3::X * 2);
        top.0.y = 5 * CHUNK_SIZE + 4;
        if walled {
            for y in 0..32 {
                let wall = BlockPos(top.0 + IVec3::new(1, -y, 0));
                h.stamp(wall, h.id("base:granite"));
            }
        }
        h.stamp(BlockPos(top.0 + IVec3::Y), h.id("base:granite"));
        h.trail(top, 32);
        let part = BlockPos(top.0 - IVec3::Y * cut);
        h.move_player(part.0.as_dvec3() - DVec3::X * 2.);
        h.send(0, MiningTarget::from(Some(part)));
        h.pump_until(|h| h.trailing(top) < 32, 9);
        assert_eq!(h.trailing(top), cut, "{cut} {walled}");
        let spilled = h.spilled();
        assert_eq!(spilled.len() as i32, 32 - cut);
        assert!(spilled.iter().all(|&it| it == ("base:rope", 1)));
        for y in cut..32 {
            let part = BlockPos(top.0 - IVec3::Y * y);
            assert_eq!(h.block(part), BlockId::AIR);
        }
    }
}

/// The first part holds on to a ceiling or a wall, and falls only without both.
#[test]
fn a_rope_needs_one_hold() {
    for wall_first in [false, true] {
        let mut h = Harness::shaft();
        let mut top = h.cliff(3);
        top.0.y += 2;
        let mut holds = [IVec3::Y, IVec3::X].map(|step| BlockPos(top.0 + step));
        if wall_first {
            holds.reverse();
        }
        for hold in holds {
            h.stamp(hold, h.id("base:granite"));
        }
        h.trail(top, 3);
        h.set(holds[0], BlockId::AIR.into());
        assert_eq!((h.trailing(top), h.spilled().len()), (3, 0));
        h.set(holds[1], BlockId::AIR.into());
        assert_eq!(h.trailing(top), 0);
        assert_eq!(h.spilled(), [("base:rope", 1); 3]);
    }
}

/// A part of a rope that has led animals before is no new one for having hung somewhere,
/// whatever brings it down, in the water and after a restart as well.
#[test]
fn ropes_come_down_as_worn_as_they_went_up() {
    for way in ["a cut", "no hold", "a restart"] {
        let mut h = Harness::shaft();
        let foot = h.cliff(3);
        let top = BlockPos(foot.0 + IVec3::Y * 2);
        h.stamp(foot, h.id("base:water-fresh"));
        // A restart waits for the file of this layer.
        h.set(Harness::target(h.spawn), h.id("base:granite").into());
        let worn = [1, 60, 17];
        for (left, face) in
            worn.into_iter().zip([Face::West, Face::South, Face::South])
        {
            h.in_hand(0, "base:rope", 1);
            let rope = &mut h.player(0).inventory.hotbar[0];
            rope.as_mut().expect("a rope").durability = Some(left);
            assert!(h.hang(top, face), "{way}: {left}");
        }
        assert_eq!(h.trailing(top), 3, "{way}");
        if way == "a restart" {
            h = h.restart();
            assert_eq!(h.trailing(top), 3);
        }
        if way == "no hold" {
            h.set(BlockPos(top.0 + IVec3::X), BlockId::AIR.into());
        } else {
            h.break_down(top);
        }
        assert_eq!(h.trailing(top), 0, "{way}");
        let drops = h.drops().iter().map(|it| it.stack.durability);
        let drops: Vec<_> = drops.collect();
        assert_eq!(drops, worn.map(Some), "{way}");
        // The next one there has nothing to do with it.
        assert!(h.layer(top).notes.is_empty(), "{way}");
    }
}

/// Ropes and ladders go down into water, which closes behind them.
#[test]
fn ropes_and_ladders_hang_in_water() {
    let mut h = Harness::shaft();
    let mut top = h.cliff(3);
    let water = h.id("base:water-fresh");
    for y in 0..2 {
        h.stamp(BlockPos(top.0 + IVec3::Y * y), water);
    }
    top.0.y += 2;
    h.trail(top, 1);
    h.in_hand(0, "base:rope", 3);
    assert!(h.hang(top, Face::South) && h.hang(top, Face::South));
    assert_eq!(h.trailing(top), 3);
    let wet = BlockPos(top.0 - IVec3::Y);
    assert_eq!(h.cell(wet).block, water);
    // The part above hangs there, although water surrounds it.
    let last = BlockPos(top.0 - IVec3::Y * 2);
    h.set(BlockPos(last.0 + IVec3::X), BlockId::AIR.into());
    assert_eq!(h.trailing(top), 3);
    h.send(0, MiningTarget::from(Some(wet)));
    h.pump_until(|h| h.trailing(top) < 3, 9);
    assert_eq!(h.trailing(top), 1);
    for at in [wet, last] {
        assert_eq!(h.cell(at), water.into());
    }
    assert_eq!(h.spilled(), [("base:rope", 1); 2]);
    h.in_hand(0, "base:ladder", 1);
    assert!(h.hang(wet, Face::West));
    assert_eq!(
        h.cell(wet),
        h.holding("base:water-fresh", Some("base:ladder-east"))
    );
}

/// Whoever meets a rope or a ladder in the middle of a fall gets away unharmed. Only
/// brushing against it is no help, and neither is a scaffold.
#[test]
fn ropes_and_ladders_catch_a_fall() {
    for (code, aside, damage) in [
        ("base:rope-hanging", 0., 0.),
        ("base:ladder", 0., 0.),
        // The body still touches the cell, but its middle is in the next one.
        ("base:rope-hanging", 0.7, 6.),
        ("base:ladder", 0.7, 6.),
        ("base:scaffold", 0., 3.),
    ] {
        let mut h = Harness::shaft();
        let feet = h.spawn;
        let base = BlockPos::from(feet);
        let beside = BlockPos(base.0 + IVec3::new(1, -1, 0));
        h.stamp(beside, h.id("base:granite"));
        let start = feet + DVec3::X * aside;
        h.move_player(start);
        h.glide(start, start + DVec3::Y * 10., 0.5);
        for y in 0..3 {
            let part = BlockPos(base.0 + IVec3::Y * y);
            h.stamp(part, h.id(code));
        }
        h.glide(start + DVec3::Y * 10., start, 1.);
        assert_eq!(h.bruises(), damage, "{code} {aside}");
    }
}

/// Climbing a ladder over the edge of a wall and back costs nothing.
#[test]
fn ladders_lead_onto_the_wall() {
    let mut h = Harness::shaft();
    let foot = h.cliff(12);
    for y in 0..12 {
        let part = BlockPos(foot.0 + IVec3::Y * y);
        h.stamp(part, h.id("base:ladder-east"));
    }
    let start = foot.0.as_dvec3() + DVec3::new(0.5, 0., 0.5);
    h.move_player(start);
    let top = start + DVec3::Y * 12.;
    let roof = top + DVec3::X;
    for (from, to) in [(start, top), (top, roof), (roof, top), (top, start)] {
        h.glide(from, to, 0.15);
    }
    assert_eq!(h.bruises(), 0.);
}

/// The world has no room for a rope below its floor, and no hold above its last layer.
#[test]
fn a_rope_ends_with_the_world() {
    let mut h = Harness::shaft();
    let mut top = h.cliff(0);
    top.0.y = 1;
    h.stamp(BlockPos(top.0 + IVec3::Y), h.id("base:granite"));
    h.trail(top, 1);
    h.move_player(top.0.as_dvec3() - DVec3::X * 2.);
    h.in_hand(0, "base:rope", 5);
    assert!(h.hang(top, Face::South));
    assert!(!h.hang(top, Face::South));
    assert_eq!(h.trailing(top), 2);
    // Nothing above the world holds one, but a wall beside its last layer does.
    let high = BlockPos(top.0.with_y(WORLD_HEIGHT - 1));
    h.move_player(high.0.as_dvec3() - DVec3::X * 2.);
    assert!(!h.hang(high, Face::Down));
    let wall = BlockPos(high.0 + IVec3::X);
    h.stamp(wall, h.id("base:granite"));
    h.trail(high, 2);
    h.set(wall, BlockId::AIR.into());
    assert_eq!(h.trailing(high), 0);
    assert_eq!(h.spilled(), [("base:rope", 1); 2]);
}

/// Ice closes around a rope in the water, but does not make it any shorter.
#[test]
fn ice_does_not_hide_a_part_of_a_rope() {
    let most = BlockRegistry::LONGEST_ROPE as i32;
    let mut h = Harness::shaft();
    let mut top = h.cliff(3);
    top.0.y += 2;
    h.trail(top, most);
    let ice = h.holding("base:lake-ice", Some("base:rope-hanging-east"));
    h.stamp(BlockPos(top.0 - IVec3::Y), ice);
    h.in_hand(0, "base:rope", 3);
    assert!(!h.hang(top, Face::South), "it is long enough");
    // One part more on the wall above would join the rope as well.
    h.stamp(BlockPos(top.0 + IVec3::new(1, 1, 0)), h.id("base:granite"));
    assert!(!h.hang(BlockPos(top.0 + IVec3::Y), Face::West));
    assert_eq!(h.trailing(top), most);
    // A shorter one goes on below the ice.
    h.stamp(BlockPos(top.0 - IVec3::Y * (most - 1)), BlockId::AIR);
    assert!(h.hang(top, Face::South));
    assert_eq!(h.trailing(top), most);
}

/// A rope whose hold went away with another layer falls once both of them are there again.
#[test]
fn a_rope_falls_when_the_layer_above_comes_back_empty() {
    let mut h = Harness::shaft();
    let mut top = BlockPos(h.spawn.floor().as_ivec3() + IVec3::X * 2);
    top.0.y = (top.0.y / CHUNK_SIZE + 2) * CHUNK_SIZE - 1;
    let hold = BlockPos(top.0 + IVec3::Y);
    h.set(hold, h.id("base:granite").into());
    // A restart waits for the file of this layer.
    h.set(Harness::target(h.spawn), h.id("base:granite").into());
    for y in 0..2 {
        let part = BlockPos(top.0 - IVec3::Y * y);
        h.set(part, h.id("base:rope-hanging-east").into());
    }
    let h = h.restart();
    assert_eq!(h.trailing(top), 2);
    let file = h.save.chunk_path(hold.chunk());
    drop(h.server);
    h.save.wait_for_writer();
    std::fs::remove_file(&file).expect("saved layer");
    let mut h = Harness::enter(h.save, 1);
    h.pump(5);
    assert_eq!(h.block(hold), BlockId::AIR);
    assert_eq!(h.trailing(top), 0);
    assert_eq!(h.lying("base:rope"), 2);
}
