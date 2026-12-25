//! Ripe bushes: one harvest a year, shared by all players and saved with the chunk.
use bevy::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, Chunk, Content, GameMode, HeldSlot::Hotbar,
};
use voxelith_protocol::{BlockBatch, BlockChanged, MiningTarget};

use super::harness::{Harness, TestWorld};

impl Harness {
    /// The hour at which the saved bush ripens, in July of year two.
    const JULY: f64 = (18 * 4 * 24) as f64;

    /// Publish a saved green bush in summer with all clients in reach.
    fn berry_patch(count: usize) -> (Self, BlockPos) {
        let world = TestWorld::new();
        let content = Content::load(&world.0.content_root).expect("base pack");
        let pos = Self::target(world.files().expect("new world").spawn());
        // A non-default calendar catches hard-coded nine-day months.
        world.set_metadata("/rules/calendar/days_per_month", 4);
        world.set_hour(Self::JULY);
        let green = content.blocks.id("base:berry-bush-blueberry");
        let mut chunk = Chunk::uniform(BlockId::AIR);
        chunk.set_environment(pos.local(), green.expect("green bush"));
        world.write_chunk(pos.chunk(), &chunk, &content);
        let h = Self::enter(world, count);
        assert_eq!(h.block(pos), h.id("base:berry-bush-blueberry-ripe"));
        assert!(!h.layer(pos).dirty);
        (h, pos)
    }
}

/// The first interaction row broadcasts one edit and pays only for a reachable ripe target.
#[test]
fn interact_harvests_ripe_bush() {
    let (mut h, pos) = Harness::berry_patch(1);
    let far = BlockPos(pos.0 + IVec3::X * 12);
    h.stamp(far, h.id("base:berry-bush-blueberry-ripe"));
    h.interact(0, far, Hotbar(0));
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    let block = h.id("base:berry-bush-blueberry");
    assert_eq!(h.block(pos), block);
    let chunk = h.layer(pos);
    assert_eq!(chunk.harvested.get(&pos.local()), Some(&2));
    assert!(chunk.dirty);
    assert_eq!(
        h.received::<BlockChanged>(0),
        [BlockChanged {
            pos,
            cell: block.into()
        }]
    );
    assert_eq!(h.drops().len(), 1);
    let stack = h.drops()[0].stack;
    assert_eq!(stack.item, h.item("base:blueberry"));
    assert!((2..=4).contains(&stack.count));
    assert_eq!(stack.spoil, Some(0));
}

/// A removed bush must not leave a harvest restriction on its former cell.
#[test]
fn mining_a_picked_bush_clears_its_year() {
    let (mut h, pos) = Harness::berry_patch(1);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert!(h.layer(pos).harvested.contains_key(&pos.local()));
    // Instant mining isolates the edit from automatic berry pickup changing the held item.
    h.player(0).mode = GameMode::Creative;
    h.send(0, MiningTarget(Some(pos)));
    h.pump(2);
    assert_eq!(h.block(pos), BlockId::AIR);
    assert!(!h.layer(pos).harvested.contains_key(&pos.local()));
}

/// Both clients flush before the next server tick, so only the first can win.
#[test]
fn two_players_harvest_same_bush_once() {
    let (mut h, pos) = Harness::berry_patch(2);
    h.interact(0, pos, Hotbar(0));
    h.interact(1, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.drops().len(), 1);
    for client in 0..2 {
        assert_eq!(h.received::<BlockChanged>(client).len(), 1);
    }
}

/// Reloading from disk during the same season must not regenerate the berries.
#[test]
fn harvested_map_persists() {
    let (mut h, pos) = Harness::berry_patch(1);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    let h = h.restart();
    let chunk = h.layer(pos);
    assert_eq!(chunk.harvested.get(&pos.local()), Some(&2));
    assert_eq!(chunk.get(pos.local()), h.id("base:berry-bush-blueberry"));
    assert!(!chunk.dirty);
}

/// Hourly jobs publish a batch for a new bush while leaving a picked one green.
#[test]
fn hourly_bush_refresh_respects_harvest() {
    let (mut h, pos) = Harness::berry_patch(1);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    let other = BlockPos(pos.0 + IVec3::X);
    let green = h.id("base:berry-bush-blueberry");
    let ripe = h.id("base:berry-bush-blueberry-ripe");
    h.stamp(other, green);
    h.jump_to(Harness::JULY + 1.);
    h.pump_until(
        |h| {
            h.received::<BlockBatch>(0).iter().any(|batch| {
                batch.chunk == other.chunk()
                    // A ripe bush has no buried plant in its cell.
                    && batch.changes.contains(&(other.local(), ripe.into()))
            })
        },
        200,
    );
    assert_eq!(h.block(pos), green);
    assert_eq!(h.block(other), ripe);
}
