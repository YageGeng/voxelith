//! Scaffolds: built up from anywhere, climbed, and taken down as a whole.
use std::ops::Range;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, GameMode, HeldSlot::Hotbar, Vitals, WORLD_HEIGHT,
};
use voxelith_protocol::{Correction, MiningTarget};
use voxelith_server::ChunkMap;

use super::harness::Harness;

impl Harness {
    /// Ticks until a part gives way to bare hands, with one more for the transport.
    const PART: usize = 8;

    /// Stamp a column beside the players onto its own piece of ground.
    fn column(&mut self, height: i32) -> BlockPos {
        let base = BlockPos(self.spawn.floor().as_ivec3() + IVec3::X * 2);
        self.stamp(BlockPos(base.0 - IVec3::Y), self.id("base:granite"));
        self.pile(base, 0..height);
        base
    }

    /// Stamp the named parts of a column.
    fn pile(&mut self, base: BlockPos, parts: Range<i32>) {
        for y in parts {
            let part = BlockPos(base.0 + IVec3::Y * y);
            self.stamp(part, self.id("base:scaffold"));
        }
    }

    /// Count the parts that still stand in the layers in memory.
    fn standing(&self, base: BlockPos, height: i32) -> i32 {
        let chunks = self.server.world().resource::<ChunkMap>();
        let part = Some(self.id("base:scaffold"));
        (0..height)
            .filter(|y| chunks.block(BlockPos(base.0 + IVec3::Y * *y)) == part)
            .count() as i32
    }

    /// Count the parts that fell down, which must have come one by one.
    fn fallen(&self) -> i32 {
        let spilled = self.spilled();
        let fallen =
            spilled.iter().filter(|(code, _)| *code == "base:scaffold");
        fallen
            .map(|(_, count)| {
                assert_eq!(*count, 1);
                1
            })
            .sum()
    }

    /// Break one part by hand.
    fn dismantle(&mut self, player: usize, base: BlockPos, y: i32) {
        let part = BlockPos(base.0 + IVec3::Y * y);
        self.send(player, MiningTarget(Some(part)));
    }

    /// Climb or fall in the steps that a client reports, and stay without correction.
    fn glide(&mut self, from: DVec3, to: DVec3, step: f64) {
        let steps = (from.distance(to) / step).ceil();
        for i in 1..=steps as i32 {
            self.move_to(from.lerp(to, f64::from(i) / steps));
        }
        assert!(self.received::<Correction>(0).is_empty());
    }

    /// Read how much health the only player has lost, in whole points.
    fn bruises(&mut self) -> f32 {
        (Vitals::BASE_HEALTH - self.survival().vitals.health).round()
    }
}

/// Every click adds one part on top, and a click that cannot costs nothing.
#[test]
fn scaffolds_grow_at_the_top() {
    let mut h = Harness::shaft();
    let base = h.column(0);
    let part = |y| BlockPos(base.0 + IVec3::Y * y);
    h.in_hand(0, "base:scaffold", 10);
    let mut left = 10;
    let mut click = |h: &mut Harness, y, grows: bool, height| {
        h.place(0, part(y), Hotbar(0));
        h.pump(2);
        left -= u16::from(grows);
        let stack = h.player(0).inventory.hotbar[0].unwrap();
        assert_eq!(stack.count, left, "after a click on {y}");
        assert_eq!(h.standing(base, 20), height, "after a click on {y}");
    };
    // Nothing holds the first part in the air.
    click(&mut h, 3, false, 0);
    for (y, height) in [(0, 1), (0, 2), (1, 3), (0, 4)] {
        click(&mut h, y, true, height);
    }
    h.stamp(part(4), h.id("base:granite"));
    click(&mut h, 0, false, 4);
    h.stamp(part(4), h.id("base:loose-stones"));
    click(&mut h, 0, true, 5);
    // The eye is too far below the next top. It has to come along first.
    h.pile(base, 5..9);
    click(&mut h, 0, false, 9);
    h.move_player(h.spawn + DVec3::Y * 6.);
    click(&mut h, 0, true, 10);
    // The world ends right above the last column.
    let high = BlockPos(base.0.with_y(WORLD_HEIGHT - 2));
    h.stamp(BlockPos(high.0 - IVec3::Y), h.id("base:granite"));
    h.pile(high, 0..2);
    h.move_player(h.spawn.with_y(f64::from(WORLD_HEIGHT - 3)));
    h.place(0, high, Hotbar(0));
    h.pump(2);
    assert_eq!(h.player(0).inventory.hotbar[0].unwrap().count, left);
}

/// Two players who extend a column in one tick both succeed, one above the other.
#[test]
fn two_players_build_one_column() {
    let mut h = Harness::playing(2);
    h.bare_ground();
    let base = h.column(2);
    for player in 0..2 {
        h.in_hand(player, "base:scaffold", 3);
        h.place(player, BlockPos(base.0 + IVec3::Y * 2), Hotbar(0));
    }
    h.pump(2);
    assert_eq!(h.standing(base, 9), 4);
    for player in 0..2 {
        let stack = h.player(player).inventory.hotbar[0].unwrap();
        assert_eq!(stack.count, 2);
    }
}

/// A broken part takes everything above it along, and nothing below it.
#[test]
fn parts_fall_from_the_broken_one_up() {
    for broken in [0, 2, 5] {
        let mut h = Harness::shaft();
        let base = h.column(6);
        h.dismantle(0, base, broken);
        h.pump(Harness::PART);
        assert_eq!(h.standing(base, 6), broken);
        assert_eq!(h.fallen(), 6 - broken);
    }
}

/// Two players at the same column in the same tick get every part exactly once.
#[test]
fn two_players_take_down_one_column() {
    for hits in [[1, 4], [4, 1], [0, 0], [3, 4]] {
        let mut h = Harness::playing(2);
        h.bare_ground();
        let base = h.column(6);
        for (player, y) in hits.into_iter().enumerate() {
            h.dismantle(player, base, y);
        }
        h.pump(Harness::PART);
        let lowest = hits.into_iter().min().unwrap();
        assert_eq!(h.standing(base, 6), lowest, "{hits:?}");
        assert_eq!(h.fallen(), 6 - lowest, "{hits:?}");
    }
}

/// Without its ground the whole column comes down, whoever takes the ground away.
#[test]
fn scaffolds_fall_without_ground() {
    let mut h = Harness::shaft();
    let base = h.column(5);
    let ground = BlockPos(base.0 - IVec3::Y);
    h.player(0).mode = GameMode::Creative;
    h.send(0, MiningTarget(Some(ground)));
    h.pump(3);
    assert_eq!((h.standing(base, 5), h.fallen()), (0, 5));
    // A slab in place of the ground leaves no complete face.
    h.column(5);
    h.set(ground, h.id("base:slab-planks").into());
    assert_eq!((h.standing(base, 5), h.fallen()), (0, 10));
}

/// A tall column across three layers comes down within a single tick, without any loss.
#[test]
fn tall_scaffolds_fall_across_layers() {
    let mut h = Harness::shaft();
    let mut base = h.column(0);
    base.0.y = 5 * 32 - 3;
    h.stamp(BlockPos(base.0 - IVec3::Y), h.id("base:granite"));
    h.pile(base, 0..64);
    h.move_player(base.0.as_dvec3() - DVec3::X * 2.);
    h.dismantle(0, base, 0);
    h.pump_until(|h| h.standing(base, 64) < 64, Harness::PART);
    assert_eq!((h.standing(base, 64), h.fallen()), (0, 64));
}

/// Parts in a layer that is not in memory wait there, neither lost nor paid out early.
#[test]
fn missing_layers_keep_their_parts() {
    let mut h = Harness::shaft();
    let mut base = h.column(0);
    base.0.y = 5 * 32 - 3;
    h.stamp(BlockPos(base.0 - IVec3::Y), h.id("base:granite"));
    h.pile(base, 0..7);
    h.move_player(base.0.as_dvec3() - DVec3::X * 2.);
    let upper = BlockPos(base.0 + IVec3::Y * 3).chunk();
    let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
    let layer = chunks.0.remove(&upper).unwrap();
    // Nobody knows whether there is room above, so nothing goes there.
    h.in_hand(0, "base:scaffold", 1);
    h.place(0, base, Hotbar(0));
    h.pump(2);
    assert!(h.player(0).inventory.hotbar[0].is_some());
    h.dismantle(0, base, 0);
    h.pump(Harness::PART);
    assert_eq!((h.standing(base, 7), h.fallen()), (0, 3));
    // Whoever finds the rest later gets exactly that.
    let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
    chunks.0.insert(upper, layer);
    h.pump(2);
    assert_eq!((h.standing(base, 7), h.fallen()), (4, 3));
    h.dismantle(0, base, 3);
    h.pump(Harness::PART);
    assert_eq!((h.standing(base, 7), h.fallen()), (0, 7));
}

/// Climbing up, resting and climbing down cost no health and no correction.
#[test]
fn climbing_is_no_fall() {
    let mut h = Harness::shaft();
    let feet = h.spawn;
    let base = BlockPos(feet.floor().as_ivec3());
    h.pile(base, 0..12);
    let top = feet + DVec3::Y * 12.;
    // The client leaves the last part a little above its top and drops onto it.
    h.glide(feet, top + DVec3::Y * 0.05, 0.15);
    h.move_to(top);
    h.pump(5);
    h.glide(top, feet, 0.15);
    assert_eq!(h.bruises(), 0.);
    // Even a direct drop inside a column never adds up.
    h.glide(feet, top, 0.3);
    h.glide(top, feet + DVec3::Y * 6., 1.);
    h.glide(feet + DVec3::Y * 6., feet, 1.);
    assert_eq!(h.bruises(), 0.);
}

/// Whoever leaves a scaffold falls from there, and grabbing one ends a fall painfully.
#[test]
fn scaffolds_cancel_no_fall() {
    // The column stands on the X axis. Its neighbour is out of touch at 1.5 blocks.
    let beside = DVec3::X * 1.5;
    for (parts, up, down, damage) in [
        // Climb inside, step off at the top and land beside the column.
        (10, DVec3::ZERO, beside, 6.),
        // Rising beside a short column is no climb, whatever stands there.
        (2, beside, beside, 6.),
        // Come down from the same place into the column instead.
        (2, beside, DVec3::ZERO, 6.),
        // A landing on top hurts by the height above the top.
        (4, beside, DVec3::Y * 4., 2.),
    ] {
        let mut h = Harness::shaft();
        let feet = h.spawn;
        let base = BlockPos(feet.floor().as_ivec3());
        for x in 0..3 {
            let ground = BlockPos(base.0 + IVec3::new(x, -1, 0));
            h.stamp(ground, h.id("base:granite"));
        }
        h.pile(base, 0..parts);
        let start = feet + up;
        h.move_player(start);
        let peak = start + DVec3::Y * 10.;
        h.glide(start, peak, 0.5);
        let over = feet + down.with_y(10.);
        h.glide(peak, over, 0.5);
        h.glide(over, feet + down, 4.);
        assert_eq!(h.bruises(), damage, "{parts} parts, {up} to {down}");
    }
}

/// A player can hang in a column and work on the blocks around it.
#[test]
fn hands_stay_free_while_climbing() {
    let mut h = Harness::shaft();
    let feet = h.spawn;
    let base = BlockPos(feet.floor().as_ivec3());
    h.pile(base, 0..4);
    h.glide(feet, feet + DVec3::Y * 2.5, 0.15);
    let wall = BlockPos(base.0 + IVec3::new(1, 3, 0));
    h.in_hand(0, "base:thatch", 1);
    h.place(0, wall, Hotbar(0));
    h.pump(2);
    assert_eq!(h.block(wall), h.id("base:thatch"));
    h.break_down(wall);
    assert_eq!(h.block(wall), BlockId::AIR);
    // Another part even fits around the player's own body.
    h.pile(base, 0..3);
    h.stamp(BlockPos(base.0 + IVec3::Y * 3), BlockId::AIR);
    h.in_hand(0, "base:scaffold", 1);
    h.place(0, base, Hotbar(0));
    h.pump(2);
    assert_eq!(h.standing(base, 5), 4);
}
