//! Pairs at the edge of the loaded area: one item for both halves, whichever falls first and
//! however the other one comes back.
use std::path::Path;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, CHUNK_SIZE, Content, Facing, GameMode,
};
use voxelith_protocol::BedNotice;
use voxelith_server::{ChunkMap, WorldSave};

use super::harness::{Harness, TestWorld};

impl Harness {
    const BED: &str = "base:hay-bed";

    /// Put a bed down across the border between two columns, foot first.
    ///
    /// The bed is also where the only player returns after death.
    pub(super) fn bed_on_seam() -> (Self, [BlockPos; 2]) {
        let mut h = Self::yard(1);
        let home = h.spawn;
        let feet = home.floor().as_ivec3();
        let seam = feet.z - feet.z.rem_euclid(CHUNK_SIZE);
        let foot = feet.with_z(seam) + 2 * IVec3::X;
        let halves = [foot, foot - IVec3::Z].map(BlockPos);
        assert_ne!(halves[0].chunk(), halves[1].chunk());
        for at in halves {
            h.stamp(BlockPos(at.0 - IVec3::Y), h.id("base:planks"));
        }
        assert!(h.put_down(Self::BED, halves[0], Facing::North));
        h.player(0).inventory.hotbar[0] = None;
        h.lie_down(0, halves[0]);
        assert_eq!(h.received::<BedNotice>(0), [BedNotice::TooEarly]);
        (h, halves)
    }

    /// Put a door down whose halves are in two layers above the yard.
    pub(super) fn door_on_seam(&mut self) -> [BlockPos; 2] {
        let home = self.spawn;
        let feet = home.floor().as_ivec3();
        let seam = feet.y + CHUNK_SIZE - 1 - feet.y.rem_euclid(CHUNK_SIZE);
        let lower = BlockPos(feet.with_y(seam) + 2 * IVec3::X);
        let halves = [lower, BlockPos(lower.0 + IVec3::Y)];
        assert_ne!(halves[0].chunk(), halves[1].chunk());
        self.stamp(BlockPos(lower.0 - IVec3::Y), self.id("base:planks"));
        self.spawn = lower.0.as_dvec3() - DVec3::X * 2.;
        assert!(self.put_down("base:door", lower, Facing::North));
        self.player(0).inventory.hotbar[0] = None;
        self.spawn = home;
        halves
    }

    /// Tell whether the layer of a cell is in memory.
    pub(super) fn is_loaded(&self, pos: BlockPos) -> bool {
        let chunks = self.server.world().resource::<ChunkMap>();
        chunks.0.contains_key(&pos.chunk())
    }

    /// Move the only player away from the border until just one of the halves is in memory.
    ///
    /// Two columns keep what is loaded already, and one column loads it.
    fn keep_only(&mut self, near: BlockPos, far: BlockPos, columns: i32) {
        let away = near.chunk().0 - far.chunk().0;
        let place = near.0 + away * CHUNK_SIZE * columns;
        self.move_player(place.as_dvec3());
        self.pump_until(|h| h.is_loaded(near) && !h.is_loaded(far), 300);
    }

    /// Go so far away that neither half stays in memory.
    fn leave(&mut self, halves: [BlockPos; 2]) {
        let place = halves[0].0 + IVec3::X * 10 * CHUNK_SIZE;
        self.move_player(place.as_dvec3());
        self.pump_until(|h| !halves.iter().any(|&at| h.is_loaded(at)), 300);
    }

    /// Load both halves again, out of reach of anything that lies there.
    fn visit(&mut self, halves: [BlockPos; 2]) {
        self.move_player(halves[0].0.as_dvec3() + DVec3::X * 8.);
        self.pump_until(|h| halves.iter().all(|&at| h.is_loaded(at)), 300);
        self.pump(2);
    }

    /// Take away what one half stands on.
    fn undermine(&mut self, pos: BlockPos) {
        self.set(BlockPos(pos.0 - IVec3::Y), BlockId::AIR.into());
    }
}

/// Whichever half falls while the other one is out of memory, one bed comes out of it. The
/// other half is gone on arrival, and nobody returns to such a bed.
#[test]
fn the_first_half_to_fall_pays_for_both() {
    for first in 0..2 {
        for restarts in [false, true] {
            let (mut h, halves) = Harness::bed_on_seam();
            let home = h.server.world().resource::<WorldSave>().spawn();
            h.keep_only(halves[first], halves[1 - first], 2);
            h.undermine(halves[first]);
            assert_eq!(h.block(halves[first]), BlockId::AIR);
            assert_eq!(h.spilled(), [(Harness::BED, 1)], "half {first}");
            if restarts {
                h = h.restart();
            }
            assert_eq!(h.die(), home, "half {first}, {restarts}");
            let answer = h.received::<BedNotice>(0).last();
            assert_eq!(answer, Some(&BedNotice::Missing));
            h.visit(halves);
            assert_eq!(halves.map(|at| h.block(at)), [BlockId::AIR; 2]);
            assert_eq!(h.lying(Harness::BED), 1, "half {first}, {restarts}");
        }
    }
}

/// The second half can fall as well before both have ever met again, and pays nothing.
#[test]
fn the_second_half_to_fall_pays_nothing() {
    for first in 0..2 {
        for restarts in [false, true] {
            let (mut h, halves) = Harness::bed_on_seam();
            let [near, far] = [halves[first], halves[1 - first]];
            h.keep_only(near, far, 2);
            h.undermine(near);
            h.leave(halves);
            if restarts {
                h = h.restart();
            }
            h.keep_only(far, near, 1);
            // Nobody has told it yet that it is alone.
            assert_ne!(h.block(far), BlockId::AIR);
            let before = h.drops().len();
            h.undermine(far);
            assert_eq!(h.block(far), BlockId::AIR);
            assert_eq!(h.drops().len(), before, "half {first}, {restarts}");
            h.visit(halves);
            assert_eq!(h.lying(Harness::BED), 1, "half {first}, {restarts}");
        }
    }
}

/// A whole bed survives every way of leaving and coming back.
#[test]
fn untouched_pairs_stay_across_borders() {
    let (mut h, halves) = Harness::bed_on_seam();
    let looks = halves.map(|at| h.block(at));
    for (near, far) in [(0, 1), (1, 0)] {
        h.keep_only(halves[near], halves[far], 2);
        h.visit(halves);
        h.leave(halves);
        h.keep_only(halves[near], halves[far], 1);
        h.visit(halves);
        assert_eq!(halves.map(|at| h.block(at)), looks);
    }
    let mut h = h.restart();
    h.visit(halves);
    assert_eq!(halves.map(|at| h.block(at)), looks);
    assert_eq!((h.drops().len(), h.lying(Harness::BED)), (0, 0));
}

/// The ice of a lake melts under one half while nobody sees the other one.
#[test]
fn a_thaw_under_half_a_bed_drops_one_bed() {
    // The bed looks south in the second round, so that its head lies on the ice.
    for (blocks, foot_on_ice) in [
        (["base:hay-bed", "base:hay-bed-head"], true),
        (["base:hay-bed-head-south", "base:hay-bed-south"], false),
    ] {
        // Nobody goes hungry over the months.
        let mode = Some(GameMode::Creative);
        let save = TestWorld::new().lake(TestWorld::WINTER, Some(&[]), mode);
        let mut h = Harness::enter(save, 1);
        let ice = TestWorld::SHORE.origin();
        let near = BlockPos(ice.0 + IVec3::Y);
        let far = BlockPos(near.0 - IVec3::Z);
        assert_eq!(h.block(ice), h.id("base:lake-ice"));
        h.set(BlockPos(far.0 - IVec3::Y), h.id("base:granite").into());
        for (at, code) in [near, far].into_iter().zip(blocks) {
            h.set(at, h.id(code).into());
        }
        h.keep_only(near, far, 2);
        h.advance_shore_to(TestWorld::SUMMER);
        h.pump(2);
        assert_eq!(h.block(ice), h.id("base:water-fresh"));
        assert_eq!(h.block(near), BlockId::AIR);
        assert_eq!(
            h.spilled(),
            [(Harness::BED, 1)],
            "foot on ice: {foot_on_ice}"
        );
        h.visit([near, far]);
        assert_eq!([near, far].map(|at| h.block(at)), [BlockId::AIR; 2]);
        assert_eq!(h.lying(Harness::BED), 1, "foot on ice: {foot_on_ice}");
    }
}

/// The upper half of a door has no ground of its own. It waits in its layer and goes without
/// a second door. If nobody can read that layer, the lower half waits as well.
#[test]
fn a_door_pays_once_without_its_upper_layer() {
    for damaged in [false, true] {
        let mut h = Harness::yard(1);
        let halves = h.door_on_seam();
        let lower = halves[0];
        let mut h = h.restart();
        let path = h.save.chunk_path(halves[1].chunk());
        let intact = std::fs::read(&path).expect("saved upper half");
        if damaged {
            std::fs::write(&path, b"scratched").expect("damage the file");
        }
        let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
        chunks.0.remove(&halves[1].chunk()).expect("upper layer");
        h.undermine(lower);
        assert_eq!(h.block(lower) != BlockId::AIR, damaged);
        assert_eq!(h.spilled().len(), usize::from(!damaged));
        std::fs::write(&path, intact).expect("repair the file");
        h.leave(halves);
        h.visit(halves);
        assert_eq!(halves.map(|at| h.block(at)), [BlockId::AIR; 2]);
        assert_eq!(h.lying("base:door"), 1, "damaged: {damaged}");
    }
}

/// While nobody can tell whether the first half has paid, the second one stays and drops
/// nothing. It goes once the file can be read again.
#[test]
fn a_damaged_layer_puts_the_fall_off() {
    for first in 0..2 {
        let (mut h, halves) = Harness::bed_on_seam();
        let [near, far] = [halves[first], halves[1 - first]];
        h.keep_only(near, far, 2);
        h.undermine(near);
        h.leave(halves);
        let mut h = h.restart();
        h.keep_only(far, near, 1);
        let path = h.save.chunk_path(near.chunk());
        let intact = std::fs::read(&path).expect("saved first half");
        std::fs::write(&path, b"scratched").expect("damage the file");
        let half = h.block(far);
        h.undermine(far);
        assert_eq!(h.block(far), half, "half {first}");
        assert!(h.spilled().is_empty(), "half {first}");
        std::fs::write(&path, intact).expect("repair the file");
        // Any later change beside it asks again.
        h.set(BlockPos(far.0 - IVec3::Y), h.id("base:planks").into());
        h.undermine(far);
        assert_eq!(h.block(far), BlockId::AIR, "half {first}");
        h.visit(halves);
        assert_eq!(h.lying(Harness::BED), 1, "half {first}");
    }
}

/// A layer without a file is still as the generator made it. No pair of the generator
/// reaches into another column, so such a layer never needs a look.
#[test]
fn generated_pairs_stay_within_their_column() {
    let content = Path::new(BlockRegistry::BUNDLED_CONTENT);
    let blocks = Content::load(content).expect("base pack").blocks;
    let mut pairs = 0;
    for file in std::fs::read_dir(content.join("base/worldgen")).unwrap() {
        let rules = std::fs::read_to_string(file.unwrap().path()).unwrap();
        // The generator only knows the blocks that its rules name in quotes.
        for id in rules.split('"').filter_map(|name| blocks.id(name)) {
            if let Some(half) = blocks.def(id).and_then(|def| def.partner()) {
                pairs += 1;
                assert_eq!(half.side.normal().xz(), IVec2::ZERO, "{id:?}");
            }
        }
    }
    assert!(pairs > 0, "tall plants are pairs as well");
}
