//! Fences that reach for their neighbours, on their way through the real transport.
use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    Aabb, BlockId, BlockPos, CHUNK_SIZE, Face, Facing, GameMode, HeldSlot,
};
use voxelith_protocol::{BlockChanged, ItemPosition, Posture};
use voxelith_server::DropSpawn;

use super::harness::{Harness, NOON};

impl Harness {
    /// Work out the look of a fence with neighbours on these sides.
    fn joined(name: &str, sides: &[Facing]) -> String {
        let letters: String = sides
            .iter()
            .filter_map(|side| side.name().chars().next())
            .collect();
        if letters.is_empty() {
            return name.into();
        }
        format!("{name}-{letters}")
    }

    /// Put down one block of an endless supply next to the player.
    fn build(&mut self, code: &str, pos: BlockPos) {
        let slot = self.equip(0, self.id(code));
        self.place(0, pos, slot);
        self.pump(2);
    }
}

/// Neighbours join in every combination and let go again, whatever they are made of.
#[test]
fn fences_follow_their_neighbours() {
    let mut h = Harness::yard(1);
    h.player(0).mode = GameMode::Creative;
    let pos = BlockPos(h.plot().0 - 2 * IVec3::Y);
    h.build("base:fence-sticks", pos);
    let at = |side: Facing| BlockPos(pos.0 + Face::from(side).normal());
    for (neighbor, alone) in [
        ("base:fence-planks", "fence-planks"),
        ("base:fence-gate", "fence-gate"),
        ("base:granite", "granite"),
        ("base:mud-bricks", "mud-bricks"),
    ] {
        for mask in 0..16 {
            let sides: Vec<_> = Facing::ALL
                .into_iter()
                .filter(|&side| mask & (1 << side as u8) != 0)
                .collect();
            for &side in &sides {
                h.build(neighbor, at(side));
            }
            assert_eq!(h.code(pos), Harness::joined("fence-sticks", &sides));
            for &side in &sides {
                // The neighbour reaches back, unless it always looks the same.
                let back = Facing::ALL[(side as usize + 2) % 4];
                let look = if alone == "fence-planks" {
                    Harness::joined(alone, &[back])
                } else {
                    alone.into()
                };
                assert_eq!(h.code(at(side)), look, "{side:?}");
            }
            for &side in &sides {
                h.break_down(at(side));
            }
            assert_eq!(h.code(pos), "fence-sticks");
        }
    }
    // Neither plants nor low blocks hold a fence.
    for other in ["base:slab-planks", "base:torch"] {
        h.build(other, at(Facing::East));
        assert_eq!(h.code(pos), "fence-sticks", "{other}");
        h.break_down(at(Facing::East));
    }
    // Opening a gate leaves its neighbours as they are.
    let gate = at(Facing::East);
    h.build("base:fence-gate", gate);
    for look in ["fence-gate-open", "fence-gate"] {
        h.interact(0, gate, HeldSlot::Hotbar(0));
        h.pump(2);
        assert_eq!([gate, pos].map(|at| h.code(at)), [look, "fence-sticks-e"]);
    }
    // Every look pays with the one item.
    h.player(0).mode = GameMode::Survival;
    let before = h.drops().len();
    for (target, item) in
        [(pos, "base:fence-sticks"), (gate, "base:fence-gate")]
    {
        h.break_down(target);
        assert_eq!(h.spilled().last(), Some(&(item, 1)));
    }
    assert_eq!(h.drops().len(), before + 2);
}

/// A fence across the border of two chunks joins at both ends, also after a reload.
#[test]
fn fences_join_across_chunks_and_restarts() {
    let mut h = Harness::playing(1);
    h.player(0).mode = GameMode::Creative;
    // The first column east of the player that begins another chunk may be far away, so
    // walk there through the air above all trees.
    let feet = h.spawn.floor().as_ivec3();
    let edge = feet.x - feet.x.rem_euclid(CHUNK_SIZE);
    let near = BlockPos(IVec3::new(edge, 340, feet.z));
    let far = BlockPos(near.0 - IVec3::X);
    assert_ne!(near.chunk(), far.chunk());
    h.move_player(near.0.as_dvec3() + DVec3::Z * 2.);
    let before = h.received::<BlockChanged>(0).len();
    h.build("base:fence-planks", near);
    h.build("base:fence-planks", far);
    let looks = ["fence-planks-w", "fence-planks-e"];
    assert_eq!([near, far].map(|at| h.code(at)), looks);
    // The players see the new arm of the older fence as well.
    let last = |h: &Harness, pos| {
        let edits = &h.received::<BlockChanged>(0)[before..];
        edits.iter().rfind(|edit| edit.pos == pos).unwrap().cell
    };
    for (pos, look) in [(near, looks[0]), (far, looks[1])] {
        let cell = h.holding(&format!("base:{look}"), None);
        assert_eq!(last(&h, pos), cell);
    }
    // The last player leaves, which saves both chunks before the server stops.
    h.clients.clear();
    let mut files =
        [near, far].map(|at| h.save.chunk_path(at.chunk())).to_vec();
    files.push(h.save.player_path("Player0"));
    let journal = h.save.journal();
    let saved = || files.iter().all(|file| file.is_file()) && !journal.exists();
    h.pump_until(|_| saved(), 300);
    drop(h.server);
    h.save.wait_for_writer();
    let mut h = Harness::enter(h.save, 1);
    assert_eq!([near, far].map(|at| h.code(at)), looks);
    h.move_player(near.0.as_dvec3() + DVec3::Z * 2.);
    h.break_down(far);
    assert_eq!(h.code(near), "fence-planks");
    assert_eq!(h.block(far), BlockId::AIR);
}

/// A new neighbour lets a fence reach out, but never into a player or over an item.
#[test]
fn new_arms_need_room() {
    let mut h = Harness::yard(2);
    let fence = BlockPos(h.plot().0 - 2 * IVec3::Y);
    let next = BlockPos(fence.0 - IVec3::Z);
    h.stamp(fence, h.id("base:fence-planks"));
    // This body stands just beside the post, where the arm to the north would go.
    let feet = fence.0.as_dvec3() + DVec3::new(0.5, 0., 0.055);
    h.face(1, feet, 0.);
    let reaches = |h: &Harness| {
        Posture::Standing.bounds(feet).intersects(|at, out| {
            h.content.blocks.collision_boxes(h.cell(at), at, out);
        })
    };
    assert!(!reaches(&h));
    for code in ["base:fence-gate", "base:granite", "base:fence-planks"] {
        h.in_hand(0, code, 1);
        h.place(0, next, HeldSlot::Hotbar(0));
        h.pump(2);
        assert_eq!(h.code(fence), "fence-planks", "{code}");
        assert_eq!(h.block(next), BlockId::AIR, "{code}");
        assert!(h.player(0).inventory.hotbar[0].is_some(), "{code}");
    }
    h.face(1, h.spawn - DVec3::X * 3., 0.);
    let stone = DropSpawn::builder()
        .pos(fence.0.as_dvec3() + DVec3::new(0.5, 0.45, 0.2))
        .stack(h.stack("base:stone", 1))
        .velocity(Vec3::ZERO)
        .pickup_delay(std::time::Duration::from_secs(500))
        .build();
    h.server.world_mut().write_message(stone);
    h.pump(1);
    h.place(0, next, HeldSlot::Hotbar(0));
    while h.code(fence) == "fence-planks" {
        h.pump(1);
    }
    assert_eq!(h.code(fence), "fence-planks-n");
    // Left alone, it would fall out of the arm by itself after a few ticks.
    for _ in 0..3 {
        h.pump(1);
        let (pos, ..) = h.ground_items()[0];
        let half = DVec3::splat(ItemPosition::HALF);
        let body = Aabb {
            min: pos - half,
            max: pos + half,
        };
        assert!(
            !body.intersects(|at, out| {
                h.content.blocks.collision_boxes(h.cell(at), at, out);
            }),
            "{pos}"
        );
    }
}

/// A fence and a channel on the rim of a chunk see what has become of their neighbours while
/// they were away, and what has changed while the neighbours were.
#[test]
fn joints_on_a_seam_follow_unseen_edits() {
    for (code, look) in [
        ("fence-planks", "fence-planks-ns"),
        ("water-channel", "water-channel-ns"),
    ] {
        let mut h = Harness::meadow(NOON, 1, &[]);
        // The last chunk in view to the south, and the one before it.
        let seam = (h.center().y + 2) * CHUNK_SIZE;
        let ground = h.spawn.floor().as_ivec3() - IVec3::Y;
        let line = [-2, -1, 0, 1]
            .map(|z| BlockPos(IVec3::new(ground.x, ground.y, seam + z)));
        // Nothing else around may join.
        for at in line {
            for x in [-1, 1] {
                h.put_up(BlockPos(at.0 + IVec3::X * x), "core:air");
            }
            h.put_up(at, &format!("base:{code}"));
        }
        h.pump(2);
        assert_eq!([line[1], line[2]].map(|at| h.code(at)), [look; 2]);
        let away = |h: &mut Harness, columns: i32| {
            let shift = DVec3::Z * f64::from(columns * CHUNK_SIZE);
            h.move_player(h.spawn - shift);
            h.pump_until(|h| h.is_loaded(line[2]) == (columns == 0), 400);
            h.pump(2);
        };
        away(&mut h, 2);
        assert!(h.is_loaded(line[1]));
        h.put_up(line[1], "core:air");
        h.pump(2);
        away(&mut h, 0);
        assert_eq!(h.code(line[2]), look.replace("ns", "s"), "{code}");
    }
}
