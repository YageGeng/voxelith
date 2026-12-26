//! Blocks of two halves and blocks that open, on their way through the real transport.
use std::f32::consts::FRAC_PI_2;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, CellState, Face, Facing, GameMode, HeldSlot,
};
use voxelith_protocol::{
    BedNotice, BlockChanged, ItemPosition, MiningTarget, Pause, TerrainEvent,
};
use voxelith_server::{ChunkMap, DropSpawn, ItemBody, ServerConfig};

use super::harness::{Harness, TestWorld};

const HAND: HeldSlot = HeldSlot::Hotbar(0);

impl Harness {
    /// Let the players stand in the open on a floor of granite, with nothing else around.
    pub(super) fn yard(players: usize) -> Self {
        Self::yard_in(TestWorld::new(), players)
    }

    /// Prepare the same floor in a world with rules of its own.
    pub(super) fn yard_in(save: TestWorld, players: usize) -> Self {
        let mut h = Self::enter(save, players);
        h.bare_ground();
        let floor = h.id("base:granite");
        let feet = h.spawn.floor().as_ivec3();
        for x in -6..=6 {
            for z in -6..=6 {
                h.stamp(BlockPos(feet + IVec3::new(x, -1, z)), floor);
            }
        }
        for player in 0..players {
            h.player(player).mode = GameMode::Survival;
        }
        h
    }

    /// Read the code of a cell without the name of the pack.
    pub(super) fn code(&self, pos: BlockPos) -> &str {
        let def = self.content.blocks.def(self.cell(pos).occupant());
        let code = def.expect("known block").code.as_str();
        code.split_once(':').expect("full code").1
    }

    /// Put one block down in front of the first player, who looks in this direction.
    ///
    /// Returns whether it arrived, and checks that the item was charged only then.
    pub(super) fn put_down(
        &mut self,
        code: &str,
        pos: BlockPos,
        facing: Facing,
    ) -> bool {
        let back = Face::from(facing).normal() * -2;
        let feet = pos.0.with_y(self.spawn.floor().as_ivec3().y) + back;
        let position = feet.as_dvec3() + DVec3::new(0.5, 0., 0.5);
        self.face(0, position, -f32::from(facing as u8) * FRAC_PI_2);
        // An older drop could end up in the hand and spoil the count.
        self.clear_ground();
        self.in_hand(0, code, 2);
        let before = self.cell(pos);
        self.place(0, pos, HAND);
        self.pump(2);
        let left = self.player(0).inventory.held(HAND).expect("rest").count;
        let placed = self.cell(pos) != before;
        assert_eq!(left, 2 - u16::from(placed), "{code} at {pos:?}");
        placed
    }

    /// Require that no half anywhere around the spawn lacks the other one.
    #[track_caller]
    fn assert_whole_pairs(&self) {
        let feet = self.spawn.floor().as_ivec3();
        for x in -8..=8 {
            for z in -8..=8 {
                for y in -2..=6 {
                    let pos = BlockPos(feet + IVec3::new(x, y, z));
                    let block = self.cell(pos).occupant();
                    let half = self.content.blocks.def(block);
                    let half = half.expect("known block").partner();
                    if let Some(half) = half {
                        let at = BlockPos(pos.0 + half.side.normal());
                        let other = self.cell(at).occupant();
                        assert_eq!(other, half.block, "{pos:?}");
                    }
                }
            }
        }
    }

    /// Count the items of one kind that lie on the ground.
    pub(super) fn lying(&mut self, code: &str) -> u16 {
        let item = self.item(code);
        self.ground_items()
            .iter()
            .filter(|(_, stack, _)| stack.item == item)
            .map(|(_, stack, _)| stack.count)
            .sum()
    }

    /// Leave a stone at rest in the air of an open doorway.
    fn lay_stone(&mut self, pos: DVec3) {
        self.drop_stone(pos);
        self.pump(20);
    }

    /// Let a stone appear in the next tick, which nobody can collect.
    fn drop_stone(&mut self, pos: DVec3) {
        let drop = DropSpawn::builder()
            .pos(pos)
            .stack(self.stack("base:stone", 1))
            .velocity(Vec3::ZERO)
            // Nobody may collect it while the door moves.
            .pickup_delay(std::time::Duration::from_secs(500))
            .build();
        self.server.world_mut().write_message(drop);
    }
}

/// Pairs turn with the player, and both halves go for one item whichever is broken.
#[test]
fn pairs_arrive_and_leave_together() {
    let mut h = Harness::yard(1);
    let pos = h.plot();
    let pos = BlockPos(pos.0 - 2 * IVec3::Y);
    for facing in Facing::ALL {
        let suffix = match facing {
            Facing::North => String::new(),
            _ => format!("-{}", facing.name()),
        };
        let front = Face::from(facing).normal();
        for (code, head, side) in [
            ("door", "door-upper", IVec3::Y),
            ("hay-bed", "hay-bed-head", front),
        ] {
            let other = BlockPos(pos.0 + side);
            for (mode, target) in [
                (GameMode::Survival, pos),
                (GameMode::Survival, other),
                (GameMode::Creative, pos),
                (GameMode::Creative, other),
            ] {
                let item = format!("base:{code}");
                assert!(h.put_down(&item, pos, facing));
                assert_eq!(h.code(pos), format!("{code}{suffix}"));
                assert_eq!(h.code(other), format!("{head}{suffix}"));
                h.player(0).mode = mode;
                let before = h.drops().len();
                h.break_down(target);
                assert_eq!(
                    [pos, other].map(|at| h.block(at)),
                    [BlockId::AIR; 2]
                );
                let drops = h.spilled().split_off(before);
                let paid = [(item.as_str(), 1)];
                let paid = &paid[..usize::from(mode == GameMode::Survival)];
                assert_eq!(drops, paid, "{target:?} {mode:?}");
                h.player(0).mode = GameMode::Survival;
            }
        }
    }
}

/// One bad half keeps the whole block in the hand.
#[test]
fn pairs_need_room_and_ground() {
    let mut h = Harness::yard(2);
    let pos = BlockPos(h.plot().0 - 2 * IVec3::Y);
    let [up, front] = [IVec3::Y, IVec3::NEG_Z].map(|by| BlockPos(pos.0 + by));
    let away = h.spawn + DVec3::new(-3., 0., 0.);
    h.face(1, away, 0.);
    let [stone, slab, grass, water] = [
        "base:granite",
        "base:slab-cobblestone",
        "base:grass-short",
        "base:water-fresh",
    ]
    .map(|code| h.id(code));
    for (code, other) in [("base:door", up), ("base:hay-bed", front)] {
        for (at, block, fits) in [
            (other, stone, false),
            (other, water, false),
            (other, grass, true),
            (BlockPos(pos.0 - IVec3::Y), slab, false),
            (BlockPos(pos.0 - IVec3::Y), BlockId::AIR, false),
        ] {
            let old = h.cell(at);
            h.stamp(at, block);
            let placed = h.put_down(code, pos, Facing::North);
            assert_eq!(placed, fits, "{code} with {block:?} at {at:?}");
            if fits {
                h.break_down(pos);
            }
            assert_eq!(h.block(pos), BlockId::AIR);
            h.stamp(at, old);
        }
        // Somebody else stands where only the other half goes.
        let body = other.0.as_dvec3() + DVec3::new(0.5, 0., 0.9);
        h.face(1, body, 0.);
        assert!(!h.put_down(code, pos, Facing::North));
        h.face(1, away, 0.);
        assert!(h.put_down(code, pos, Facing::North));
        h.break_down(pos);
    }
    // The head of a bed stands on the ground itself.
    h.stamp(BlockPos(front.0 - IVec3::Y), slab);
    assert!(!h.put_down("base:hay-bed", pos, Facing::North));
    h.assert_whole_pairs();
}

/// Nobody can work on a pair while the other half is out of sight, and nothing gets lost.
#[test]
fn pairs_wait_for_a_missing_layer() {
    let mut h = Harness::yard(1);
    let feet = h.spawn.floor().as_ivec3();
    let ground = h.id("base:planks");
    let layer = feet.y + (CHUNK_SIZE - 1 - feet.y.rem_euclid(CHUNK_SIZE));
    let seam_z = feet.z - feet.z.rem_euclid(CHUNK_SIZE);
    for (code, pos, side) in [
        ("base:door", IVec3::new(feet.x + 2, layer, feet.z), IVec3::Y),
        (
            "base:hay-bed",
            feet.with_z(seam_z) + 2 * IVec3::X,
            IVec3::NEG_Z,
        ),
    ] {
        let halves = [pos, pos + side].map(BlockPos);
        h.spawn = pos.as_dvec3() - DVec3::X * 2.;
        for at in halves {
            h.stamp(BlockPos(at.0 - IVec3::Y), ground);
        }
        // Only the bed has ground below both halves.
        h.stamp(halves[0], BlockId::AIR);
        assert!(h.put_down(code, halves[0], Facing::North));
        let looks = halves.map(|at| h.block(at));
        for (near, far) in [(halves[0], halves[1]), (halves[1], halves[0])] {
            for mode in [GameMode::Survival, GameMode::Creative] {
                h.player(0).mode = mode;
                let world = h.server.world_mut();
                let mut chunks = world.resource_mut::<ChunkMap>();
                let hidden = chunks.0.remove(&far.chunk()).expect("layer");
                let before = h.drops().len();
                h.interact(0, near, HAND);
                // The half would also fall together with the ground below it.
                for target in [near, BlockPos(near.0 - IVec3::Y)] {
                    h.send(0, MiningTarget(Some(target)));
                    h.pump(80);
                    h.send(0, MiningTarget(None));
                    h.pump(2);
                }
                let world = h.server.world_mut();
                let mut chunks = world.resource_mut::<ChunkMap>();
                chunks.0.insert(far.chunk(), hidden);
                assert_eq!(halves.map(|at| h.block(at)), looks, "{code}");
                assert_eq!(h.drops().len(), before, "{code} {mode:?}");
                assert_eq!(h.received::<BedNotice>(0), []);
            }
        }
        h.player(0).mode = GameMode::Survival;
        h.break_down(halves[1]);
        assert_eq!(halves.map(|at| h.block(at)), [BlockId::AIR; 2]);
    }
}

/// Deep snow carries a bed, but a new block in its place may not. That waits as well.
#[test]
fn the_ground_of_a_hidden_half_cannot_be_replaced() {
    for hidden in [true, false] {
        let mut h = Harness::yard(1);
        let feet = h.spawn.floor().as_ivec3();
        let seam_z = feet.z - feet.z.rem_euclid(CHUNK_SIZE);
        let foot = feet.with_z(seam_z) + 2 * IVec3::X;
        let halves = [foot, foot - IVec3::Z].map(BlockPos);
        let [_, ground] = halves.map(|at| BlockPos(at.0 - IVec3::Y));
        h.spawn = foot.as_dvec3() - DVec3::X * 2.;
        h.stamp(BlockPos(foot - IVec3::Y), h.id("base:planks"));
        let snow = h.id("base:snow-layer-8");
        h.stamp(ground, snow);
        assert!(h.put_down("base:hay-bed", halves[0], Facing::North));
        let looks = halves.map(|at| h.block(at));
        h.in_hand(0, "base:slab-planks", 2);
        let layer = hidden.then(|| {
            let world = h.server.world_mut();
            let mut chunks = world.resource_mut::<ChunkMap>();
            chunks.0.remove(&halves[0].chunk()).expect("layer")
        });
        h.place(0, ground, HAND);
        h.pump(2);
        let left = h.player(0).inventory.held(HAND).expect("rest").count;
        let Some(layer) = layer else {
            // With both halves in sight the bed falls as a whole and pays once.
            assert_eq!(halves.map(|at| h.block(at)), [BlockId::AIR; 2]);
            assert_eq!(h.spilled(), [("base:hay-bed", 1)]);
            assert_eq!(left, 1);
            continue;
        };
        let world = h.server.world_mut();
        let mut chunks = world.resource_mut::<ChunkMap>();
        chunks.0.insert(halves[0].chunk(), layer);
        assert_eq!(h.block(ground), snow);
        assert_eq!(halves.map(|at| h.block(at)), looks);
        assert_eq!(left, 2);
    }
}

/// A half that has lost the other one goes without a trace once both chunks are there.
#[test]
fn lone_halves_vanish_on_loading() {
    for kept in 0..3 {
        let mut h = Harness::yard(1);
        let feet = h.spawn.floor().as_ivec3();
        let seam_z = feet.z - feet.z.rem_euclid(CHUNK_SIZE);
        let foot = feet.with_z(seam_z) + 2 * IVec3::X;
        let halves = [foot, foot - IVec3::Z].map(BlockPos);
        let stone = h.id("base:granite");
        for (i, code) in ["base:hay-bed", "base:hay-bed-head"]
            .into_iter()
            .enumerate()
        {
            let at = halves[i];
            let block = if kept == i || kept == 2 {
                h.id(code)
            } else {
                BlockId::AIR
            };
            let layer = h.layer_mut(at);
            layer.set_edited(BlockPos(at.0 - IVec3::Y).local(), stone);
            layer.set_edited(at.local(), block);
        }
        let expected = if kept == 2 {
            halves.map(|at| h.block(at))
        } else {
            [BlockId::AIR; 2]
        };
        let files = halves.map(|at| h.save.chunk_path(at.chunk()));
        assert_ne!(files[0], files[1]);
        h.clients.clear();
        let journal = h.save.journal();
        h.pump_until(
            |_| files.iter().all(|file| file.is_file()) && !journal.exists(),
            300,
        );
        drop(h.server);
        h.save.wait_for_writer();
        let h = Harness::enter(h.save, 1);
        assert_eq!(halves.map(|at| h.block(at)), expected, "{kept}");
        assert_eq!(h.spilled(), []);
        // Whoever has seen the lone half before also hears that it is gone.
        let mut seen = [None; 2];
        for event in h.received::<TerrainEvent>(0) {
            for (at, seen) in halves.into_iter().zip(&mut seen) {
                match event {
                    TerrainEvent::Data(data) if data.pos == at.chunk() => {
                        *seen = Some(data.cells.cell(at.local()).occupant());
                    },
                    TerrainEvent::Edit(edit) if edit.pos == at => {
                        *seen = Some(edit.cell.occupant());
                    },
                    _ => {},
                }
            }
        }
        assert_eq!(seen, expected.map(Some), "{kept}");
    }
}

/// Water closes both gaps of a door, whichever half somebody hits, and the door drops once.
#[test]
fn water_fills_the_place_of_both_halves() {
    for upper in [false, true] {
        for mode in [GameMode::Survival, GameMode::Creative] {
            let mut h = Harness::yard(1);
            let pos = BlockPos(h.plot().0 - 2 * IVec3::Y);
            let halves = [pos, BlockPos(pos.0 + IVec3::Y)];
            assert!(h.put_down("base:door", pos, Facing::North));
            let water = h.id("base:water-fresh");
            for at in halves {
                for side in [IVec3::NEG_X, IVec3::X] {
                    h.stamp(BlockPos(at.0 + side), water);
                }
            }
            h.player(0).mode = mode;
            h.break_down(halves[usize::from(upper)]);
            assert_eq!(halves.map(|at| h.block(at)), [water; 2], "{upper}");
            let paid = [("base:door", 1)];
            let paid = &paid[..usize::from(mode == GameMode::Survival)];
            assert_eq!(h.spilled(), paid);
        }
    }
}

/// Losing the ground under any half drops the block once, also across chunk borders.
#[test]
fn undermined_pairs_drop_once() {
    let mut h = Harness::yard(1);
    let feet = h.spawn.floor().as_ivec3();
    let stone = h.id("base:granite");
    // The first cells from here where the next one up or north is in another chunk.
    let layer = feet.y + (CHUNK_SIZE - 1 - feet.y.rem_euclid(CHUNK_SIZE));
    let seam_z = feet.z - feet.z.rem_euclid(CHUNK_SIZE);
    for (code, pos, side) in [
        ("base:door", IVec3::new(feet.x + 2, layer, feet.z), IVec3::Y),
        (
            "base:hay-bed",
            feet.with_z(seam_z) + 2 * IVec3::X,
            IVec3::NEG_Z,
        ),
    ] {
        let other = BlockPos(pos + side);
        let pos = BlockPos(pos);
        assert_ne!(pos.chunk(), other.chunk(), "{code}");
        h.spawn = pos.0.as_dvec3() - DVec3::X * 2.;
        let grounds = if side == IVec3::Y {
            vec![pos]
        } else {
            vec![pos, other]
        };
        for &over in &grounds {
            for at in &grounds {
                h.stamp(BlockPos(at.0 - IVec3::Y), stone);
            }
            let before = h.drops().len();
            assert!(h.put_down(code, pos, Facing::North));
            h.set(BlockPos(over.0 - IVec3::Y), BlockId::AIR.into());
            assert_eq!([pos, other].map(|at| h.block(at)), [BlockId::AIR; 2]);
            assert_eq!(h.spilled().split_off(before), [(code, 1)]);
        }
        // Digging works from the far side of the border as well.
        for target in [pos, other] {
            for at in &grounds {
                h.stamp(BlockPos(at.0 - IVec3::Y), stone);
            }
            assert!(h.put_down(code, pos, Facing::North));
            let before = h.drops().len();
            h.break_down(target);
            assert_eq!([pos, other].map(|at| h.block(at)), [BlockId::AIR; 2]);
            assert_eq!(h.spilled().split_off(before), [(code, 1)]);
        }
    }
}

/// A click on either half moves both, unless somebody stands where the panel goes.
#[test]
fn doors_open_and_close() {
    let mut h = Harness::yard(2);
    let pos = BlockPos(h.plot().0 - 2 * IVec3::Y);
    let upper = BlockPos(pos.0 + IVec3::Y);
    h.face(1, h.spawn - DVec3::X * 3., 0.);
    assert!(h.put_down("base:door", pos, Facing::East));
    let shut = ["door-east", "door-upper-east"];
    let open = ["door-open-east", "door-open-upper-east"];
    // Planks in the hand change nothing.
    h.in_hand(0, "base:planks", 5);
    for (target, look) in [(pos, open), (upper, shut), (upper, open)] {
        h.interact(0, target, HAND);
        h.pump(2);
        assert_eq!([pos, upper].map(|at| h.code(at)), look);
    }
    assert_eq!(h.player(0).inventory.held(HAND).expect("rest").count, 5);
    // The closed panel would touch this player, whose feet are below the upper half.
    let doorway = pos.0.as_dvec3() + DVec3::new(0.4, 0., 0.5);
    for (body, moves) in [
        (doorway, false),
        (doorway - DVec3::X * 0.65, false),
        (doorway + DVec3::X * 0.15, true),
    ] {
        h.face(1, body, 0.);
        h.interact(0, pos, HAND);
        h.pump(2);
        let look = if moves { shut } else { open };
        assert_eq!([pos, upper].map(|at| h.code(at)), look, "{body}");
    }
    // Now the same player is in the way of the opening panel on the other side.
    h.face(1, pos.0.as_dvec3() + DVec3::new(0.7, 0., 0.2), 0.);
    h.interact(0, upper, HAND);
    h.pump(2);
    assert_eq!([pos, upper].map(|at| h.code(at)), shut);
    // Two clicks in one tick cancel out, and everybody saw both.
    h.face(1, h.spawn + DVec3::Z * 1., 0.);
    let before = h.received::<BlockChanged>(1).len();
    h.interact(0, pos, HAND);
    h.interact(1, upper, HAND);
    h.pump(2);
    assert_eq!([pos, upper].map(|at| h.code(at)), shut);
    let edits = &h.received::<BlockChanged>(1)[before..];
    assert_eq!(edits.len(), 4);
    for (at, code) in [(pos, "door-east"), (upper, "door-upper-east")] {
        let last = edits.iter().rfind(|edit| edit.pos == at).unwrap();
        assert_eq!(last.cell, h.holding(&format!("base:{code}"), None));
    }
}

/// Items in the way of a panel end up beside it, wherever they lay.
#[test]
fn doors_push_items_aside() {
    let mut h = Harness::yard(1);
    let pos = BlockPos(h.plot().0 - 2 * IVec3::Y);
    assert!(h.put_down("base:door", pos, Facing::North));
    h.interact(0, pos, HAND);
    h.pump(2);
    assert_eq!(h.code(pos), "door-open");
    // One lies inside the closed panel and one reaches into it from the next cell. The
    // last one lies on the side where the panel stands while the door is open.
    let corner = pos.0.as_dvec3();
    for offset in [
        DVec3::new(0.6, 0.2, 0.9),
        DVec3::new(0.4, 0.2, 1.05),
        DVec3::new(0.4, 0.2, 0.3),
    ] {
        h.lay_stone(corner + offset);
    }
    let before = h.lying("base:stone");
    assert_eq!(before, 3);
    for closed in [true, false, true] {
        h.interact(0, pos, HAND);
        h.pump(20);
        assert_eq!(h.code(pos) == "door", closed);
        assert_eq!(h.lying("base:stone"), before);
        let half = ItemPosition::HALF;
        for (at, ..) in h.ground_items() {
            let inside = at - corner;
            let panel = if closed {
                inside.z + half > 13. / 16. && inside.z - half < 1.
            } else {
                inside.x - half < 3. / 16.
                    && inside.x + half > 0.
                    && (0. ..1.).contains(&inside.z)
            };
            assert!(!panel, "{inside} while closed={closed}");
            // They come to rest on the floor instead of in the air.
            assert!((inside.y - half).abs() < 1e-6, "{inside}");
        }
    }
    let world = h.server.world_mut();
    let mut bodies = world.query::<&ItemBody>();
    assert!(bodies.iter(world).all(|body| body.velocity == Vec3::ZERO));
}

/// A panel makes room even if the menu opens in the tick in which it moves, and for an
/// item that only appears in that tick.
#[test]
fn doors_push_items_aside_before_a_pause() {
    for (new, paused) in [(false, true), (true, false), (true, true)] {
        let mut h = Harness::yard(1);
        let world = h.server.world_mut();
        world.resource_mut::<ServerConfig>().pausable = true;
        let pos = BlockPos(h.plot().0 - 2 * IVec3::Y);
        assert!(h.put_down("base:door", pos, Facing::North));
        h.interact(0, pos, HAND);
        h.pump(2);
        let corner = pos.0.as_dvec3();
        let place = corner + DVec3::new(0.6, 0.2, 0.9);
        if !new {
            h.lay_stone(place);
        }
        h.interact(0, pos, HAND);
        if paused {
            h.send(0, Pause(true));
        }
        h.clients[0].update();
        if new {
            h.drop_stone(place);
        }
        h.pump(1);
        // Whatever the pause saves is already in its place.
        for ticks in [0, 20] {
            h.pump(ticks);
            assert_eq!(h.code(pos), "door");
            let half = ItemPosition::HALF;
            let inside = h.ground_items()[0].0.z - corner.z;
            assert!(
                inside + half <= 13. / 16. || inside - half >= 1.,
                "new={new} paused={paused}: {inside}"
            );
        }
    }
}

/// Whatever two hands do in any order, no half is ever alone and no item gets lost.
#[test]
fn random_work_keeps_pairs_whole() {
    let mut h = Harness::yard(1);
    let feet = h.spawn.floor().as_ivec3();
    let kinds = ["base:door", "base:hay-bed", "base:fence-gate"];
    let stone = h.id("base:granite");
    let mut rng = fastrand::Rng::with_seed(17);
    let mut placed = [0u16; 3];
    for step in 0..400 {
        let pos = BlockPos(
            feet + IVec3::new(rng.i32(2..5), rng.i32(0..3), rng.i32(-2..2)),
        );
        let ground = BlockPos(pos.0 - IVec3::Y);
        match rng.u8(0..8) {
            0..4 => {
                let kind = rng.usize(..kinds.len());
                let facing = rng.choice(Facing::ALL).unwrap();
                h.face(0, h.spawn, -f32::from(facing as u8) * FRAC_PI_2);
                h.in_hand(0, kinds[kind], 2);
                h.place(0, pos, HAND);
                h.pump(2);
                let left =
                    h.player(0).inventory.held(HAND).expect("rest").count;
                placed[kind] += 2 - left;
            },
            4 => {
                h.player(0).inventory.hotbar[0] = None;
                if ![BlockId::AIR, stone].contains(&h.block(pos)) {
                    h.break_down(pos);
                }
            },
            5 | 6 => {
                h.interact(0, pos, HAND);
                h.pump(2);
            },
            // The ground goes and comes back, unless something stands there itself.
            _ if h.block(ground) == stone => {
                h.set(ground, BlockId::AIR.into());
                h.set(ground, stone.into());
            },
            _ => {},
        }
        h.assert_whole_pairs();
        // Drops are counted as they appear. In the hand they would interrupt the digging.
        h.clear_ground();
        for (at, kind) in kinds.iter().enumerate() {
            let name = kind.split_once(':').unwrap().1;
            let mut standing = 0;
            for cell in 0..5 * 7 * 7 {
                let [x, y, z] = [cell % 5 + 1, cell / 5 % 7 - 1, cell / 35 - 3];
                let code = h.code(BlockPos(feet + IVec3::new(x, y, z)));
                let half = ["-upper", "-head"].iter().any(|s| code.contains(s));
                standing += u16::from(code.starts_with(name) && !half);
            }
            let spilled: u16 = h
                .spilled()
                .iter()
                .filter(|(code, _)| code == kind)
                .map(|(_, count)| *count)
                .sum();
            assert_eq!(placed[at], standing + spilled, "{kind} at step {step}");
        }
    }
    assert!(placed.iter().all(|&count| count > 5), "{placed:?}");
    assert_eq!(h.cell(BlockPos(feet)), CellState::from(BlockId::AIR));
}
