//! Reeds: a knife cuts them, and their stubs grow back after a few days.
use bevy::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, CellState, GameMode, SEA_LEVEL,
};
use voxelith_protocol::MiningTarget;

use super::harness::{Harness, TestWorld};

impl Harness {
    /// Root a whole reed in the given ground cell, which can hold water or ice.
    fn reed(&mut self, lower: BlockPos, around: Option<&str>) {
        let soil = self.id("base:soil-medium-grass");
        self.stamp(BlockPos(lower.0 - IVec3::Y), soil);
        let root = self.around(around, "base:reed-lower");
        self.stamp(lower, root);
        let upper = self.id("base:reed-upper");
        self.stamp(BlockPos(lower.0 + IVec3::Y), upper);
    }

    /// Name a cell in which a plant stands in the water, in the ice or in the open.
    fn around(&self, around: Option<&str>, plant: &str) -> CellState {
        around.map_or_else(
            || self.id(plant).into(),
            |block| self.holding(block, Some(plant)),
        )
    }

    /// Break one cell and count the reeds, the only thing that may fall out.
    fn reap(&mut self, target: BlockPos) -> u16 {
        let before = self.drops().len();
        for aim in [Some(target), None] {
            self.send(0, MiningTarget(aim));
            self.pump(2);
        }
        let drops = self.spilled().split_off(before);
        assert!(drops.iter().all(|(code, _)| *code == "base:reed"));
        assert!(drops.len() < 2, "{drops:?}");
        drops.iter().map(|(_, count)| *count).sum()
    }

    /// Read both cells of a reed.
    fn halves(&self, lower: BlockPos) -> [CellState; 2] {
        [lower, BlockPos(lower.0 + IVec3::Y)].map(|pos| self.cell(pos))
    }

    /// Require that a stub is a whole plant again, in the same surroundings.
    fn assert_grown(&self, lower: BlockPos, around: Option<&str>) {
        let root = self.around(around, "base:reed-lower");
        let upper = self.id("base:reed-upper");
        assert_eq!(self.halves(lower), [root, upper.into()], "{lower:?}");
        let layer = self.layer(lower);
        assert!(!layer.tended.contains_key(&lower.local()));
        assert!(layer.dirty);
    }

    /// Read the running clock.
    #[expect(clippy::cast_sign_loss, reason = "the clock starts at zero")]
    pub(super) fn hour(&self) -> u32 {
        let clock = self
            .server
            .world()
            .resource::<voxelith_server::WorldClock>();
        clock.time().total_hours.floor() as u32
    }
}

/// Either half gives the same reeds once, and only to a knife in the main hand.
#[test]
fn a_knife_cuts_reeds() {
    let mut h = Harness::playing(1);
    // The second place has its halves in different layers.
    let mut seam = Harness::target(h.spawn);
    seam.0.y = SEA_LEVEL - 1;
    assert_eq!((seam.0.y + 1) % CHUNK_SIZE, 0);
    let knife = Some(h.stack("base:stone-knife", 1));
    let axe = Some(h.stack("base:stone-axe", 1));
    for lower in [h.plot(), seam] {
        h.move_player((lower.0 - 2 * IVec3::X).as_dvec3());
        let upper = BlockPos(lower.0 + IVec3::Y);
        for around in [None, Some("base:water-fresh"), Some("base:lake-ice")] {
            for target in [upper, lower] {
                for (tool, mode, pays) in [
                    (knife, GameMode::Survival, true),
                    (axe, GameMode::Survival, false),
                    (None, GameMode::Survival, false),
                    (knife, GameMode::Creative, false),
                ] {
                    // Ice shields what stands inside against a hit from the side.
                    if around == Some("base:lake-ice") && target == lower {
                        continue;
                    }
                    let mut player = h.player(0);
                    player.mode = mode;
                    player.inventory.hotbar = default();
                    player.inventory.hotbar[0] = tool;
                    h.reed(lower, around);
                    let count = h.reap(target);
                    let place =
                        format!("{around:?} {target:?} {tool:?} {mode:?}");
                    assert_eq!((1..=2).contains(&count), pays, "{place}");
                    let stub = h.around(around, "base:reed-cut");
                    assert_eq!(
                        h.halves(lower),
                        [stub, BlockId::AIR.into()],
                        "{place}"
                    );
                    let hour = h.hour();
                    let layer = h.layer(lower);
                    assert_eq!(layer.tended.get(&lower.local()), Some(&hour));
                }
            }
        }
    }
    // Reeds never wear the blade.
    h.player(0).inventory.hotbar[0] = knife;
    h.reed(seam, None);
    h.reap(seam);
    assert_eq!(h.player(0).inventory.hotbar[0], knife);
}

/// A second blow takes the stub, its record and every hope of a new plant.
#[test]
fn a_stub_can_be_dug_out() {
    let mut h = Harness::playing(1);
    h.in_hand(0, "base:stone-knife", 1);
    let lower = h.plot();
    h.reed(lower, None);
    assert!(h.reap(lower) > 0);
    assert_eq!(h.reap(lower), 0);
    assert_eq!(h.halves(lower), [BlockId::AIR.into(); 2]);
    assert!(h.layer(lower).tended.is_empty());
}

/// Stubs grow back within two to three days, across layers and in the water.
#[test]
fn stubs_grow_back_after_days() {
    let mut h = Harness::playing(1);
    let base = h.plot();
    let mut seam = BlockPos(base.0 + IVec3::Z);
    seam.0.y = SEA_LEVEL - 1;
    let wet = BlockPos(base.0 + 2 * IVec3::Z);
    let blocked = BlockPos(base.0 - IVec3::Z);
    let places = [
        (base, None),
        (seam, None),
        (wet, Some("base:water-fresh")),
        (blocked, None),
    ];
    h.player(0).mode = GameMode::Creative;
    for (lower, around) in places {
        h.move_player((lower.0 - 2 * IVec3::X).as_dvec3());
        h.reed(lower, around);
        h.reap(lower);
    }
    let lid = BlockPos(blocked.0 + IVec3::Y);
    h.stamp(lid, h.id("base:planks"));
    let cut = h.hour();
    h.jump_to(f64::from(cut) + 47.);
    h.pump(40);
    for (lower, around) in places {
        assert_eq!(h.cell(lower), h.around(around, "base:reed-cut"));
    }
    h.jump_to(f64::from(cut) + 73.);
    h.pump_until(|h| h.cell(base) == h.id("base:reed-lower").into(), 200);
    for (lower, around) in &places[..3] {
        h.assert_grown(*lower, *around);
    }
    // Without room the stub waits, and comes back within an hour of getting it.
    assert_eq!(h.cell(blocked), h.id("base:reed-cut").into());
    assert_eq!(h.block(lid), h.id("base:planks"));
    h.stamp(lid, BlockId::AIR);
    let now = h.hour();
    h.jump_to(f64::from(now) + 1.);
    h.pump_until(|h| h.cell(blocked) != h.id("base:reed-cut").into(), 200);
    h.assert_grown(blocked, None);
}

/// Time also passes for a stub in a world that nobody plays.
#[test]
fn stubs_grow_while_the_world_is_closed() {
    let mut h = Harness::enter(TestWorld::new(), 1);
    h.player(0).mode = GameMode::Creative;
    let lower = Harness::target(h.spawn);
    h.reed(lower, None);
    h.reap(lower);
    let cut = h.hour();
    let h = h.restart();
    let stub = h.id("base:reed-cut");
    assert_eq!(h.halves(lower), [stub.into(), BlockId::AIR.into()]);
    assert_eq!(h.layer(lower).tended.get(&lower.local()), Some(&cut));
    let mut h = h;
    // Write the departure before the hour changes on disk.
    h.clients.clear();
    h.pump(5);
    let h = h.reopen_at(f64::from(cut) + 73.);
    h.assert_grown(lower, None);
}

/// A bush in the place of a stub has never been picked.
#[test]
fn bushes_do_not_inherit_the_cut_of_a_reed() {
    let mut h = Harness::playing(1);
    let pos = h.plot();
    h.reed(pos, None);
    h.reap(pos);
    assert!(h.layer(pos).tended.contains_key(&pos.local()));
    let bush = h.id("base:berry-bush-blueberry");
    let slot = h.equip(0, bush);
    h.place(0, pos, slot);
    h.pump(3);
    assert_eq!(h.block(pos), bush);
    assert_eq!(h.layer(pos).tended.get(&pos.local()), None);
}

/// Digging out the stub of a cattail gives its root. Reeds have none.
#[test]
fn cattail_stubs_give_one_root() {
    let mut h = Harness::playing(1);
    let pos = h.plot();
    let soil = h.id("base:soil-medium-grass");
    h.stamp(BlockPos(pos.0 - IVec3::Y), soil);
    for (stub, around, tool, root) in [
        ("base:cattail-cut", None, None, true),
        ("base:cattail-cut", None, Some("base:stone-shovel"), true),
        ("base:cattail-cut", Some("base:water-fresh"), None, true),
        ("base:reed-cut", None, None, false),
    ] {
        let cell = h.around(around, stub);
        h.stamp(pos, cell);
        h.clear_ground();
        let tool = tool.map(|code| h.stack(code, 1));
        h.player(0).inventory.hotbar[0] = tool;
        let before = h.drops().len();
        h.break_down(pos);
        h.pump(1);
        let left = around.map_or(BlockId::AIR, |water| h.id(water));
        assert_eq!(h.cell(pos), left.into(), "{stub} {around:?}");
        let expected: &[_] = if root {
            &[("base:cattail-root", 1)]
        } else {
            &[]
        };
        assert_eq!(h.spilled()[before..], *expected, "{stub} {around:?}");
    }
}
