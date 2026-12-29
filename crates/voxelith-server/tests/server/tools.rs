//! Hoes and hammers, which change the soil with a single click.
use bevy::prelude::*;
use voxelith_core::{
    BlockPos, DamageCause, GameMode,
    HeldSlot::{self, Hotbar, Offhand},
    WORLD_HEIGHT, Wear,
};
use voxelith_protocol::{
    BlockChanged, Interact, InventorySnapshot, TerrainEvent,
};
use voxelith_server::ChunkMap;

use super::harness::Harness;

impl Harness {
    /// Put one block in reach of the only player and a new tool in the first slot.
    fn soil(block: &str, tool: &str) -> (Self, BlockPos) {
        let mut h = Self::shaft();
        let pos = h.plot();
        h.stamp(pos, h.id(block));
        h.in_hand(0, tool, 1);
        (h, pos)
    }

    /// Read how many uses the tool in the first slot of a player has left.
    pub(super) fn uses(&mut self, player: usize) -> Option<u16> {
        self.player(player).inventory.hotbar[0]?.durability
    }
}

/// Clients forget what they know of a field together with its old block, so the state of a
/// new one has to come after it.
#[test]
fn new_fields_announce_their_state_last() {
    let (mut h, pos) = Harness::soil("base:soil-low", "base:stone-hoe");
    let before = h.received::<TerrainEvent>(0).len();
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    let news = &h.received::<TerrainEvent>(0)[before..];
    let edit = news.iter().position(
        |it| matches!(it, TerrainEvent::Edit(edit) if edit.pos == pos),
    );
    let state = news.iter().rposition(|it| {
        matches!(it, TerrainEvent::Farms(batch)
            if batch.chunk == pos.chunk()
                && batch.farms.iter().any(|(at, _)| *at == pos.local()))
    });
    let (edit, state) = (edit.expect("the edit"), state.expect("its state"));
    assert!(edit < state, "{edit} {state}");
}

/// One click changes the block for everybody and costs one use, except in creative mode.
#[test]
fn one_click_works_the_soil() {
    for (tool, uses, block, into) in [
        ("base:stone-hoe", 80, "base:soil-low", "base:farmland-low"),
        (
            "base:stone-hoe",
            80,
            "base:soil-high-grass",
            "base:farmland-high",
        ),
        ("base:stone-hammer", 100, "base:podzol", "base:rammed-earth"),
        (
            "base:stone-hammer",
            100,
            "base:farmland-medium",
            "base:rammed-earth",
        ),
    ] {
        let (mut h, pos) = Harness::soil(block, tool);
        for (mode, left) in
            [(GameMode::Survival, uses - 1), (GameMode::Creative, uses)]
        {
            h.stamp(pos, h.id(block));
            h.in_hand(0, tool, 1);
            h.player(0).mode = mode;
            h.interact(0, pos, Hotbar(0));
            h.pump(2);
            let cell = h.id(into).into();
            assert_eq!(h.cell(pos), cell, "{tool} on {block}");
            let edits = h.received::<BlockChanged>(0);
            assert_eq!(edits.last(), Some(&BlockChanged { pos, cell }));
            assert_eq!(h.uses(0), Some(left));
        }
        assert!(h.drops().is_empty());
    }
}

/// The off-hand works as well, and the last use breaks the tool out loud.
#[test]
fn the_last_use_breaks_the_tool() {
    let (mut h, pos) = Harness::soil("base:soil-low", "base:stick");
    let mut hoe = h.stack("base:stone-hoe", 1);
    hoe.durability = Some(1);
    h.player(0).inventory.offhand = Some(hoe);
    h.interact(0, pos, Offhand);
    h.pump(2);
    assert_eq!(h.block(pos), h.id("base:farmland-low"));
    assert_eq!(h.player(0).inventory.offhand, None);
    let reply = h.received::<InventorySnapshot>(0).last().unwrap();
    assert_eq!(reply.worn, Some(Wear::Broken(hoe.item)));
}

/// Whatever has to stand on soil protects it, and everything else stays where it is.
#[test]
fn cuttings_protect_their_soil() {
    let (mut h, pos) = Harness::soil("base:soil-low", "base:stone-hammer");
    let above = BlockPos(pos.0 + IVec3::Y);
    let cutting = h.id("base:strawberry-cutting");
    h.stamp(above, cutting);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.block(pos), h.id("base:soil-low"));
    assert_eq!(h.block(above), cutting);
    assert_eq!(h.uses(0), Some(100));
    // The farmland carries the same cutting, which a hoe therefore may leave there.
    h.in_hand(0, "base:stone-hoe", 1);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.block(pos), h.id("base:farmland-low"));
    assert_eq!(h.block(above), cutting);
    h.in_hand(0, "base:stone-hammer", 1);
    let grass = h.id("base:grass-short");
    h.stamp(above, grass);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.block(pos), h.id("base:rammed-earth"));
    assert_eq!(h.block(above), grass);
}

/// Neither the wrong hand nor the wrong place changes anything, whatever a client claims.
#[test]
fn forged_work_is_refused() {
    let (mut h, pos) = Harness::soil("base:soil-low", "base:stick");
    let hoe = h.stack("base:stone-hoe", 1);
    let soil = h.block(pos);
    let shovel = h.stack("base:stone-shovel", 1);
    h.player(0).inventory.hotbar[1] = Some(hoe);
    let attempt = |h: &mut Harness, why: &str, slot: HeldSlot| {
        let expected_item = Some(hoe.item);
        h.send(
            0,
            Interact::builder()
                .pos(pos)
                .slot(slot)
                .expected_item(expected_item)
                .build(),
        );
        h.pump(2);
        assert_eq!(h.block(pos), soil, "{why}");
        assert_eq!(h.player(0).inventory.hotbar[1], Some(hoe), "{why}");
    };
    attempt(&mut h, "another item", Hotbar(0));
    h.player(0).inventory.hotbar[0] = Some(shovel);
    attempt(&mut h, "another tool", Hotbar(0));
    h.player(0).inventory.hotbar[0] = None;
    attempt(&mut h, "an empty hand", Hotbar(0));
    attempt(&mut h, "an empty off-hand", Offhand);
    attempt(&mut h, "a slot that is not selected", Hotbar(1));
    attempt(&mut h, "no slot at all", Hotbar(u8::MAX));
    h.player(0).inventory.selected = 1;
    let spawn = h.spawn;
    h.move_player(spawn.with_x(spawn.x + 11.));
    attempt(&mut h, "out of reach", Hotbar(1));
    h.move_player(spawn);
    h.survival().vitals.dead = Some(DamageCause::Fall);
    attempt(&mut h, "a dead player", Hotbar(1));
    h.survival().vitals.dead = None;
    let chunks = |h: &mut Harness| {
        h.server.world_mut().remove_resource::<ChunkMap>().unwrap()
    };
    let mut all = chunks(&mut h);
    let layer = all.0.remove(&pos.chunk()).unwrap();
    h.server.insert_resource(all);
    h.interact(0, pos, Hotbar(1));
    h.pump(2);
    let mut all = chunks(&mut h);
    all.0.insert(pos.chunk(), layer);
    h.server.insert_resource(all);
    assert_eq!(h.block(pos), soil, "a chunk that is not loaded");
    assert_eq!(h.player(0).inventory.hotbar[1], Some(hoe));
    // The very same click works once nothing is wrong with it.
    h.interact(0, pos, Hotbar(1));
    h.pump(2);
    assert_eq!(h.block(pos), h.id("base:farmland-low"));
}

/// Two hoes on the same block within a tick till it once and wear down once.
#[test]
fn two_players_till_one_block_once() {
    let mut h = Harness::playing(2);
    h.bare_ground();
    let pos = h.plot();
    h.stamp(pos, h.id("base:soil-medium"));
    for player in 0..2 {
        h.in_hand(player, "base:stone-hoe", 1);
        h.interact(player, pos, Hotbar(0));
    }
    h.pump(2);
    assert_eq!(h.block(pos), h.id("base:farmland-medium"));
    assert_eq!(h.uses(0).zip(h.uses(1)).map(|(a, b)| a + b), Some(159));
    assert_eq!(h.received::<BlockChanged>(0).len(), 1);
}

/// Digging farmland up gives nothing back, so nobody carries a field away.
#[test]
fn farmland_gives_nothing_back() {
    let (mut h, pos) = Harness::soil("base:farmland-high", "base:stone-hammer");
    h.break_down(pos);
    assert!(h.drops().is_empty());
    assert_eq!(h.uses(0), Some(100));
}

/// A block takes one piece of work per tick, whatever the second tool could make of it.
#[test]
fn two_tools_work_one_block_once() {
    let mut h = Harness::playing(2);
    h.bare_ground();
    let pos = h.plot();
    h.stamp(pos, h.id("base:soil-medium"));
    for (player, tool) in ["base:stone-hoe", "base:stone-hammer"]
        .into_iter()
        .enumerate()
    {
        h.in_hand(player, tool, 1);
        h.interact(player, pos, Hotbar(0));
    }
    h.pump(2);
    assert_eq!(h.block(pos), h.id("base:farmland-medium"));
    assert_eq!([h.uses(0), h.uses(1)], [Some(79), Some(100)]);
    assert_eq!(h.received::<BlockChanged>(0).len(), 1);
    // The hammer gets its turn in any later tick.
    h.interact(1, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.block(pos), h.id("base:rammed-earth"));
    assert_eq!([h.uses(0), h.uses(1)], [Some(79), Some(99)]);
}

/// Nothing but air lies above the world, so its highest block can be worked too.
#[test]
fn the_highest_soil_can_be_tilled() {
    let (mut h, pos) = Harness::soil("base:soil-low", "base:stone-hoe");
    let top = BlockPos(pos.0.with_y(WORLD_HEIGHT - 1));
    h.stamp(top, h.id("base:soil-low"));
    h.move_player(h.spawn.with_y(f64::from(WORLD_HEIGHT - 2)));
    h.interact(0, top, Hotbar(0));
    h.pump(2);
    assert_eq!(h.block(top), h.id("base:farmland-low"));
    assert_eq!(h.uses(0), Some(79));
}
