//! Clay on the ground: building it up, paying for it, and getting it back.
use bevy::prelude::*;
use voxelith_core::{
    Blank, BlockId, BlockPos, DamageCause, GameMode, HeldSlot::Hotbar,
    ItemStack, Pattern, VoxelLayer,
};
use voxelith_protocol::{
    BlankChanged, ChunkData,
    CraftAction::{Choose, Shape},
    InventorySnapshot, MiningTarget, PROTOCOL_VERSION, TerrainEvent,
};
use voxelith_server::{ChunkMap, PlayerVitals};

use super::harness::Harness;

impl Harness {
    /// Clear a workplace and hand some clay to everybody.
    fn pottery(players: usize, clay: u16) -> (Self, BlockPos) {
        let (mut h, pos) = Self::workplace(players);
        for player in 0..players {
            h.in_hand(player, "base:clay", clay);
        }
        (h, pos)
    }

    /// Lay a lump down and choose its shape.
    fn begin(&mut self, pos: BlockPos, piece: &str) -> Pattern {
        self.lay(0, pos);
        let pattern = self.pattern(piece);
        self.craft(0, pos, Choose(pattern.output));
        self.pump(2);
        assert_eq!(self.work(pos), Some(pattern.start()));
        pattern
    }

    /// Dab at the first missing voxels until this many are left, without checking the result.
    ///
    /// Returns the expected work, which is a finished one if nothing is left.
    fn dab(
        &mut self,
        player: usize,
        pos: BlockPos,
        pattern: &Pattern,
        until: impl Fn(&Blank) -> bool,
    ) -> Blank {
        let mut blank = self.work(pos).expect("work to go on with");
        while !until(&blank) {
            let next = pattern.todo(&blank).voxels().next();
            let (x, z) = next.expect("missing voxel");
            self.craft(player, pos, Shape(x, z));
            blank = pattern.shape(blank, (x, z)).expect("a useful dab");
        }
        self.pump(3);
        blank
    }

    /// Add up everything of one kind that lies around.
    fn loose(&mut self, code: &str) -> u16 {
        let drops = self.spilled();
        assert!(drops.iter().all(|(other, _)| *other == code), "{drops:?}");
        drops.iter().map(|(_, count)| *count).sum()
    }
}

/// Exactly the clay of a pot is enough for it, and the last dab hands the pot over.
#[test]
fn the_exact_clay_makes_a_pot() {
    for (piece, clay) in
        [("base:flowerpot-raw", 9), ("base:storage-vessel-raw", 24)]
    {
        let (mut h, pos) = Harness::pottery(1, clay);
        let pattern = h.begin(pos, piece);
        assert_eq!(h.owned(0, "base:clay"), clay - 1);
        let mut blank = pattern.start();
        let mut dabs = 0;
        while !pattern.is_done(&blank) {
            assert_eq!(h.work(pos), Some(blank), "after {dabs} dabs");
            // The hand and the work always add up to the same amount.
            let used = pattern.material(&blank);
            assert_eq!(h.owned(0, "base:clay") + used, clay);
            let (x, z) = pattern.todo(&blank).voxels().next().unwrap();
            h.craft(0, pos, Shape(x, z));
            h.pump(2);
            blank = pattern.shape(blank, (x, z)).unwrap();
            dabs += 1;
        }
        assert_eq!(h.block(pos), BlockId::AIR);
        assert_eq!(h.work(pos), None);
        assert_eq!(h.owned(0, "base:clay"), 0);
        assert_eq!(h.owned(0, piece), 1);
        assert!(h.drops().is_empty());
        // One change for the choice, and one per dab except for the last.
        assert_eq!(h.received::<BlankChanged>(0).len(), dabs);
        // The pot stands on the ground like any other block.
        h.in_hand(0, piece, 1);
        h.place(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!(h.block(pos), h.id(piece));
    }
}

/// All dabs of one frame count in their order, also across the end of a layer.
#[test]
fn dabs_of_one_tick_add_up() {
    let (mut h, pos) = Harness::pottery(1, 30);
    let pattern = h.begin(pos, "base:storage-vessel-raw");
    let snapshots = h.received::<InventorySnapshot>(0).len();
    let blank = h.dab(0, pos, &pattern, |blank| blank.layer == 2);
    assert_eq!(h.work(pos), Some(blank));
    let changes = h.received::<BlankChanged>(0);
    assert_eq!(changes.last().map(|change| change.blank), Some(blank));
    let used = pattern.material(&blank);
    assert!(used > 1);
    assert_eq!(h.owned(0, "base:clay"), 30 - used);
    // Several pieces of one tick reach the owner as one final state.
    assert_eq!(h.received::<InventorySnapshot>(0).len(), snapshots + 1);
}

/// Nothing changes without a lump, a shape, clay in the main hand and a missing voxel.
#[test]
fn invalid_dabs_change_nothing() {
    let (mut h, pos) = Harness::pottery(1, 5);
    h.lay(0, pos);
    let pattern = h.pattern("base:flowerpot-raw");
    let head = h.pattern("base:stone-axe-head");
    let floor = BlockPos(pos.0 - IVec3::Y);
    let far = BlockPos(pos.0 + IVec3::X * 20);
    for (at, action) in [
        (pos, Shape(7, 7)),
        // The head of an axe comes out of stone only.
        (pos, Choose(head.output)),
        (floor, Choose(pattern.output)),
        (far, Choose(pattern.output)),
        (BlockPos(IVec3::new(0, -5, 0)), Choose(pattern.output)),
    ] {
        h.craft(0, at, action);
        h.pump(2);
        assert_eq!(h.work(pos), None, "{at:?} {action:?}");
    }
    h.craft(0, pos, Choose(pattern.output));
    h.pump(2);
    let work = h.work(pos);
    // Two voxels beside the lowest layer, and nowhere near the cell.
    for (x, z) in [(3, 7), (12, 12), (0, 0), (15, 15), (255, 255)] {
        h.craft(0, pos, Shape(x, z));
    }
    h.pump(2);
    assert_eq!(h.work(pos), work);
    // The off-hand holds clay in vain, and a stone makes no pots.
    let clay = h.player(0).inventory.hotbar[0].take();
    for (main, offhand) in [
        (None, None),
        (None, clay),
        (Some("base:stone"), clay),
        (Some("base:flowerpot-raw"), clay),
    ] {
        let main =
            main.and_then(|code| ItemStack::fresh(h.item(code), 1, &h.content));
        let mut player = h.player(0);
        player.inventory.hotbar[0] = main;
        player.inventory.offhand = offhand;
        h.craft(0, pos, Shape(7, 7));
        h.pump(2);
        assert_eq!(h.work(pos), work, "{main:?} {offhand:?}");
    }
    h.player(0).inventory.offhand = None;
    h.player(0).inventory.hotbar[0] = clay;
    let world = h.server.world_mut();
    let mut vitals = world.query::<&mut PlayerVitals>();
    vitals.single_mut(world).unwrap().vitals.dead = Some(DamageCause::Fall);
    h.craft(0, pos, Shape(7, 7));
    h.pump(2);
    assert_eq!(h.work(pos), work);
    assert_eq!(h.received::<BlankChanged>(0).len(), 1);
    assert_eq!(h.owned(0, "base:clay"), 4);
}

/// Another shape can be chosen until the first dab, even with an empty hand.
#[test]
fn the_choice_is_open_until_the_first_dab() {
    let (mut h, pos) = Harness::pottery(1, 2);
    h.lay(0, pos);
    let [pot, vessel] = ["base:flowerpot-raw", "base:storage-vessel-raw"]
        .map(|piece| h.pattern(piece));
    for pattern in [&pot, &vessel, &pot] {
        h.craft(0, pos, Choose(pattern.output));
        h.pump(2);
        assert_eq!(h.work(pos), Some(pattern.start()));
    }
    // The empty layer in the middle of the work must not pass for an untouched lump.
    let raised = h.dab(0, pos, &pot, |blank| blank.layer == 1);
    assert!(raised.voxels.is_empty());
    h.craft(0, pos, Choose(vessel.output));
    h.pump(2);
    assert_eq!(h.work(pos), Some(raised));
}

/// A second stack goes on where the first one ended.
#[test]
fn another_stack_continues_the_work() {
    let (mut h, pos) = Harness::pottery(1, 3);
    let pattern = h.begin(pos, "base:flowerpot-raw");
    let used = |blank: &Blank| pattern.material(blank);
    let stuck = h.dab(0, pos, &pattern, |blank| used(blank) == 3);
    assert_eq!(h.owned(0, "base:clay"), 0);
    let (x, z) = pattern.todo(&stuck).voxels().next().unwrap();
    h.craft(0, pos, Shape(x, z));
    h.pump(2);
    assert_eq!(h.work(pos), Some(stuck), "an empty hand");
    h.in_hand(0, "base:clay", 6);
    h.dab(0, pos, &pattern, |blank| pattern.is_done(blank));
    assert_eq!(h.owned(0, "base:clay"), 0);
    assert_eq!(h.owned(0, "base:flowerpot-raw"), 1);
}

/// However far the work has come, it falls apart into the clay that went into it.
#[test]
fn unfinished_work_returns_its_clay() {
    for (pieces, ground) in [(1, false), (1, true), (4, false), (4, true)] {
        let (mut h, pos) = Harness::pottery(1, 10);
        let pattern = h.begin(pos, "base:flowerpot-raw");
        let used = |blank: &Blank| pattern.material(blank);
        h.dab(0, pos, &pattern, |blank| {
            used(blank) == pieces && !blank.voxels.is_empty()
        });
        assert_eq!(h.owned(0, "base:clay"), 10 - pieces);
        let held = h.player(0).inventory.hotbar[0].take();
        if ground {
            // The creative player only digs the ground away.
            h.player(0).mode = GameMode::Creative;
        }
        let target = BlockPos(pos.0 - IVec3::Y * i32::from(ground));
        h.send(0, MiningTarget(Some(target)));
        h.pump(if ground { 2 } else { 13 });
        assert_eq!(h.block(pos), BlockId::AIR);
        assert_eq!(h.work(pos), None);
        assert_eq!(h.loose("base:clay"), pieces, "ground {ground}");
        // The next lump here starts from scratch.
        h.player(0).inventory.hotbar[0] = held;
        h.player(0).mode = GameMode::Survival;
        h.stamp(BlockPos(pos.0 - IVec3::Y), h.id("base:planks"));
        h.lay(0, pos);
        assert_eq!(h.work(pos), None);
    }
}

/// Creative players build for nothing and get nothing back.
#[test]
fn creative_players_need_a_single_piece() {
    let (mut h, pos) = Harness::pottery(1, 1);
    h.player(0).mode = GameMode::Creative;
    let pattern = h.begin(pos, "base:flowerpot-raw");
    h.dab(0, pos, &pattern, |blank| blank.layer == 5);
    assert_eq!(h.owned(0, "base:clay"), 1);
    h.send(0, MiningTarget(Some(pos)));
    h.pump(3);
    assert_eq!(h.block(pos), BlockId::AIR);
    h.send(0, MiningTarget(None));
    let pattern = h.begin(pos, "base:flowerpot-raw");
    h.dab(0, pos, &pattern, |blank| pattern.is_done(blank));
    assert_eq!(h.owned(0, "base:flowerpot-raw"), 1);
    assert_eq!(h.owned(0, "base:clay"), 1);
    assert!(h.drops().is_empty());
}

/// A pot without room lands where it was built.
#[test]
fn a_pot_without_room_falls_down() {
    let (mut h, pos) = Harness::pottery(1, 10);
    let pattern = h.begin(pos, "base:flowerpot-raw");
    let stick = h.item("base:stick");
    let sticks = ItemStack::fresh(stick, 64, &h.content);
    let mut player = h.player(0);
    player.inventory.hotbar[1..].fill(sticks);
    player.inventory.backpack.fill(sticks);
    h.dab(0, pos, &pattern, |blank| pattern.is_done(blank));
    assert_eq!(h.block(pos), BlockId::AIR);
    assert_eq!(h.owned(0, "base:clay"), 1);
    assert_eq!(h.spilled(), [("base:flowerpot-raw", 1)]);
    let drop = h.drops()[0].pos.floor().as_ivec3();
    assert_eq!(BlockPos(drop), pos);
}

/// Whoever does a dab pays for it, and whoever does the last one takes the pot.
#[test]
fn every_dab_belongs_to_its_player() {
    for first in [0, 1] {
        let (mut h, pos) = Harness::pottery(2, 9);
        let pattern = h.begin(pos, "base:flowerpot-raw");
        let mut blank = pattern.start();
        let mut left = [8, 9];
        let mut players = [first, 1 - first].into_iter().cycle();
        let last = loop {
            let player = players.next().unwrap();
            let (x, z) = pattern.todo(&blank).voxels().next().unwrap();
            h.craft(player, pos, Shape(x, z));
            h.pump(2);
            let next = pattern.shape(blank, (x, z)).unwrap();
            left[player] -= pattern.material(&next) - pattern.material(&blank);
            assert_eq!([0, 1].map(|p| h.owned(p, "base:clay")), left);
            blank = next;
            if pattern.is_done(&blank) {
                break player;
            }
        };
        assert!(left[0] < 8 && left[1] < 9, "both paid: {left:?}");
        for player in [0, 1] {
            let pots = h.owned(player, "base:flowerpot-raw");
            assert_eq!(pots, u16::from(player == last), "{last} was last");
        }
    }
}

/// Two dabs at the same place in one tick never cost twice or make two pots.
#[test]
fn two_players_share_the_work() {
    let (mut h, pos) = Harness::pottery(2, 9);
    let pattern = h.begin(pos, "base:flowerpot-raw");
    let mut blank = pattern.start();
    let mut turn = 0;
    while !pattern.is_done(&blank) {
        let (x, z) = pattern.todo(&blank).voxels().next().unwrap();
        // Both dab at the same place in the same tick, so only one of them helps.
        h.craft(turn % 2, pos, Shape(x, z));
        h.craft((turn + 1) % 2, pos, Shape(x, z));
        h.pump(2);
        // Whoever comes second may already reach voxels of the next layer.
        let work = h.work(pos);
        let next = pattern.shape(blank, (x, z)).unwrap();
        blank = work.unwrap_or(next);
        let owned = h.owned(0, "base:clay") + h.owned(1, "base:clay");
        let used = if work.is_some() {
            pattern.material(&blank)
        } else {
            9
        };
        assert_eq!(owned + used, 18, "turn {turn}");
        turn += 1;
        if work.is_none() {
            break;
        }
    }
    let pots = [0, 1].map(|player| h.owned(player, "base:flowerpot-raw"));
    assert_eq!(pots.iter().sum::<u16>(), 1);
    assert_eq!(h.block(pos), BlockId::AIR);
    assert!(h.drops().is_empty());
    assert_eq!(h.received::<BlankChanged>(0), h.received::<BlankChanged>(1));
}

/// Whether a pot is finished or torn down first, the clay turns up exactly once.
#[test]
fn mining_and_building_never_double_the_clay() {
    for finished in [true, false] {
        let (mut h, pos) = Harness::pottery(2, 9);
        let pattern = h.begin(pos, "base:flowerpot-raw");
        // Leave one dab, which another player tries to forestall by hand.
        let nearly = h.dab(0, pos, &pattern, |blank| {
            let at = pattern.todo(blank).voxels().next().unwrap();
            let next = pattern.shape(*blank, at).unwrap();
            pattern.is_done(&next)
        });
        assert_eq!(h.work(pos), Some(nearly));
        assert_eq!(h.owned(0, "base:clay"), 1);
        h.player(1).inventory.hotbar[0] = None;
        h.send(1, MiningTarget(Some(pos)));
        h.pump(if finished { 5 } else { 14 });
        let (x, z) = pattern.todo(&nearly).voxels().next().unwrap();
        h.craft(0, pos, Shape(x, z));
        h.pump(12);
        assert_eq!(h.block(pos), BlockId::AIR);
        let pots = h.owned(0, "base:flowerpot-raw");
        assert_eq!(pots, u16::from(finished));
        let clay = h.loose("base:clay") + h.owned(0, "base:clay");
        assert_eq!(clay, if finished { 0 } else { 9 });
    }
}

/// Raw pots need firm ground, leave as themselves and never share a cell with water.
#[test]
fn raw_pots_are_ordinary_blocks() {
    for piece in ["base:flowerpot-raw", "base:storage-vessel-raw"] {
        let (mut h, pos) = Harness::workplace(1);
        let floor = BlockPos(pos.0 - IVec3::Y);
        let planks = h.id("base:planks");
        for (below, cell) in [
            (BlockId::AIR, BlockId::AIR),
            (h.id("base:slab-planks"), BlockId::AIR),
            (h.id(piece), BlockId::AIR),
            (planks, h.id("base:water-fresh")),
        ] {
            h.stamp(floor, below);
            h.stamp(pos, cell);
            h.in_hand(0, piece, 1);
            h.place(0, pos, Hotbar(0));
            h.pump(2);
            assert_eq!(h.block(pos), cell, "{piece} on {below:?}");
            assert_eq!(h.owned(0, piece), 1);
        }
        h.stamp(floor, planks);
        h.stamp(pos, BlockId::AIR);
        h.place(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!((h.block(pos), h.owned(0, piece)), (h.id(piece), 0));
        // It falls out once when the ground goes away under a creative player.
        h.player(0).mode = GameMode::Creative;
        h.send(0, MiningTarget(Some(floor)));
        h.pump(3);
        assert_eq!(h.block(pos), BlockId::AIR);
        assert_eq!(h.spilled(), [(piece, 1)]);
    }
}

/// Clay soils give four pieces each, whatever covers them.
#[test]
fn clay_soil_gives_clay() {
    for soil in ["base:clay-soil", "base:clay-soil-grass"] {
        let (mut h, pos) = Harness::workplace(1);
        h.stamp(pos, h.id(soil));
        h.in_hand(0, "base:stone-shovel", 1);
        h.send(0, MiningTarget(Some(pos)));
        h.pump_until(|h| h.block(pos) == BlockId::AIR, 60);
        h.pump(2);
        assert_eq!(h.loose("base:clay"), 4, "{soil}");
    }
}

/// The layer in work reaches later players with the chunk, and survives a restart.
#[test]
fn layers_reach_late_players_and_saves() {
    let mut h = Harness::connected(2);
    h.hello(0, PROTOCOL_VERSION);
    let chunks = Harness::chunks_for(h.save.0.view_radius);
    h.pump_until(|h| h.received::<ChunkData>(0).len() == chunks, 200);
    let pos = Harness::target(h.spawn);
    let planks = h.id("base:planks");
    for (cell, block) in
        [(BlockPos(pos.0 - IVec3::Y), planks), (pos, BlockId::AIR)]
    {
        assert!(ChunkMap::set_block(h.server.world_mut(), cell, block));
    }
    h.in_hand(0, "base:clay", 30);
    let pattern = h.begin(pos, "base:storage-vessel-raw");
    let work = h.dab(0, pos, &pattern, |blank| {
        blank.layer == 3 && blank.voxels.count() > 5
    });
    assert_ne!(work.voxels, VoxelLayer::default());
    let used = pattern.material(&work);
    let left = h.owned(0, "base:clay");
    assert_eq!(left + used, 30);
    h.hello(1, PROTOCOL_VERSION);
    h.pump_until(|h| h.received::<ChunkData>(1).len() == chunks, 200);
    let sent = |h: &Harness, client: usize| {
        let data = h.received::<ChunkData>(client).iter();
        let mut blanks = data.flat_map(|data| &data.blanks);
        let (_, &blank) = blanks.next().expect("clay in a chunk");
        assert!(blanks.next().is_none());
        blank
    };
    assert_eq!(sent(&h, 1), work);
    // The late player has seen no change on its own, and helps to finish the layer.
    let events = h.received::<TerrainEvent>(1).iter();
    let changes =
        events.filter(|event| matches!(event, TerrainEvent::Blank(_)));
    assert_eq!(changes.count(), 0);
    h.in_hand(1, "base:clay", 9);
    let work = h.dab(1, pos, &pattern, |blank| blank.layer == 4);
    assert_eq!(h.work(pos), Some(work));
    let mut h = h.restart();
    assert_eq!(h.work(pos), Some(work));
    assert_eq!(sent(&h, 0), work);
    assert_eq!(h.owned(0, "base:clay"), left);
    let further = h.dab(0, pos, &pattern, |blank| blank.layer == 5);
    assert_eq!(h.work(pos), Some(further));
}
