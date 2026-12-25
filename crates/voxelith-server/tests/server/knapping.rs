//! Blanks: laying them down, shaping them together, and what is left of them.
use bevy::prelude::*;
use voxelith_core::{
    Blank, BlockId, BlockPos, CellState, DamageCause, GameMode,
    HeldSlot::Hotbar, ItemStack, Pattern,
};
use voxelith_protocol::{
    BlankChanged, BlockChanged, ChunkData, Craft,
    CraftAction::{self, Choose, Shape},
    InventorySnapshot, MiningTarget, PROTOCOL_VERSION,
};

use super::harness::Harness;

impl Harness {
    /// Clear a cell above planks within reach and give everybody five stones.
    pub(super) fn workplace(players: usize) -> (Self, BlockPos) {
        let mut h = Self::playing(players);
        let pos = h.plot();
        h.stamp(BlockPos(pos.0 - IVec3::Y), h.id("base:planks"));
        h.stamp(pos, BlockId::AIR);
        for player in 0..players {
            h.in_hand(player, "base:stone", 5);
        }
        (h, pos)
    }

    /// Prepare a cell for one player, while a second one has not joined yet.
    pub(super) fn early_workplace() -> (Self, BlockPos) {
        let mut h = Self::connected(2);
        h.join(0);
        let pos = Self::target(h.spawn);
        // Use real edits, because only these reach the save.
        h.set(BlockPos(pos.0 - IVec3::Y), h.id("base:planks").into());
        h.set(pos, BlockId::AIR.into());
        (h, pos)
    }

    /// Let one player in and wait until the whole view has arrived.
    pub(super) fn join(&mut self, client: usize) {
        self.hello(client, PROTOCOL_VERSION);
        let chunks = Self::chunks_for(self.save.0.view_radius);
        self.pump_until(
            |h| h.received::<ChunkData>(client).len() == chunks,
            200,
        );
    }

    /// Find the only work on a blank in all the chunks that a client has got.
    pub(super) fn sent_work(&self, client: usize) -> (BlockPos, Blank) {
        let chunks = self.received::<ChunkData>(client).iter();
        let mut blanks = chunks.flat_map(|data| {
            let blanks = data.blanks.iter();
            blanks.map(|(&index, &work)| (data.pos.block(index), work))
        });
        let sent = blanks.next().expect("work in a chunk");
        assert!(blanks.next().is_none(), "a second blank");
        sent
    }

    /// Lay a stone or clay down through the ordinary placement of blocks.
    pub(super) fn lay(&mut self, player: usize, pos: BlockPos) {
        let held = self.place(player, pos, Hotbar(0)).expected_item;
        self.pump(2);
        let blank = if held == Some(self.item("base:clay")) {
            self.id("base:clay-lump")
        } else {
            self.blank()
        };
        assert_eq!(self.block(pos), blank);
    }

    /// Send one step of the work without waiting for it.
    pub(super) fn craft(
        &mut self,
        player: usize,
        pos: BlockPos,
        action: CraftAction,
    ) {
        self.send(player, Craft { pos, action });
    }

    /// Name the only shipped blank of stone.
    fn blank(&self) -> BlockId {
        self.id("base:stone-blank")
    }

    /// Find a shipped pattern by its finished piece.
    pub(super) fn pattern(&self, piece: &str) -> Pattern {
        let output = self.item(piece);
        let blanks = [self.blank(), self.id("base:clay-lump")];
        let mut patterns = blanks.into_iter().filter_map(|blank| {
            self.content.patterns.get(blank, output).cloned()
        });
        patterns.next().expect("shape of a blank")
    }

    /// List the fewest strikes for a pattern: everything that touches the shape.
    pub(super) fn rim(pattern: &Pattern) -> Vec<(u8, u8)> {
        let waste = pattern.todo(&pattern.start());
        let shape = Pattern::WHOLE - waste;
        waste
            .voxels()
            .filter(|&(x, z)| {
                shape.has(x - 1, z)
                    || shape.has(x + 1, z)
                    || shape.has(x, z - 1)
                    || shape.has(x, z + 1)
            })
            .collect()
    }

    /// Read the live work on a blank.
    pub(super) fn work(&self, pos: BlockPos) -> Option<Blank> {
        self.layer(pos).blanks.get(&pos.local()).copied()
    }

    /// Count the items of one kind over the whole inventory of a player.
    pub(super) fn owned(&mut self, player: usize, code: &str) -> u16 {
        let item = self.item(code);
        let inventory = &self.player(player).inventory;
        inventory
            .hotbar
            .iter()
            .chain(&inventory.backpack)
            .flatten()
            .filter(|stack| stack.item == item)
            .map(|stack| stack.count)
            .sum()
    }
}

/// One stone, one choice and a strike per voxel of the rim make a head.
#[test]
fn a_stone_becomes_the_head_of_an_axe() {
    let (mut h, pos) = Harness::workplace(1);
    h.lay(0, pos);
    assert_eq!(h.owned(0, "base:stone"), 4);
    assert_eq!(h.work(pos), None);
    assert!(h.received::<BlankChanged>(0).is_empty());
    let pattern = h.pattern("base:stone-axe-head");
    h.craft(0, pos, Choose(pattern.output));
    h.pump(2);
    let mut blank = pattern.start();
    assert_eq!(blank.voxels, Pattern::WHOLE);
    assert_eq!(h.work(pos), Some(blank));
    assert!(h.layer(pos).dirty);
    let mut expected = vec![BlankChanged { pos, blank }];
    let rim = Harness::rim(&pattern);
    let (last, first) = rim.split_last().unwrap();
    for &at in first {
        h.craft(0, pos, Shape(at.0, at.1));
        blank = pattern.shape(blank, at).unwrap();
        expected.push(BlankChanged { pos, blank });
    }
    // Every strike of one frame counts, and each of them is published in order.
    h.pump(2);
    assert_eq!(h.work(pos), Some(blank));
    assert_eq!(h.received::<BlankChanged>(0), expected);
    assert_eq!(h.owned(0, "base:stone-axe-head"), 0);
    let snapshots = h.received::<InventorySnapshot>(0).len();
    h.craft(0, pos, Shape(last.0, last.1));
    h.pump(2);
    assert_eq!(h.block(pos), BlockId::AIR);
    assert_eq!(h.work(pos), None);
    assert_eq!(h.owned(0, "base:stone-axe-head"), 1);
    assert_eq!(h.received::<InventorySnapshot>(0).len(), snapshots + 1);
    // The hammerstone is as good as new, and nothing fell to the ground.
    assert_eq!(h.owned(0, "base:stone"), 4);
    assert!(h.drops().is_empty());
    assert_eq!(h.received::<BlankChanged>(0), expected);
}

/// A shape can still change while the blank is whole.
#[test]
fn the_choice_is_open_until_the_first_strike() {
    let (mut h, pos) = Harness::workplace(1);
    h.lay(0, pos);
    let [axe, knife] = ["base:stone-axe-head", "base:stone-knife-blade"]
        .map(|piece| h.pattern(piece));
    for pattern in [&axe, &knife, &axe] {
        h.craft(0, pos, Choose(pattern.output));
        h.pump(2);
        assert_eq!(h.work(pos).unwrap().output, pattern.output);
    }
    h.craft(0, pos, Shape(3, 3));
    h.craft(0, pos, Choose(knife.output));
    h.pump(2);
    let work = h.work(pos).unwrap();
    assert_eq!(work.output, axe.output);
    assert_eq!(work.voxels.count(), 99);
}

/// Nothing changes without a blank, a shape, a hammerstone in the right hand and waste.
#[test]
fn invalid_steps_change_nothing() {
    let (mut h, pos) = Harness::workplace(1);
    h.lay(0, pos);
    let pattern = h.pattern("base:stone-axe-head");
    let choose = Choose(pattern.output);
    let floor = BlockPos(pos.0 - IVec3::Y);
    let far = BlockPos(pos.0 + IVec3::X * 20);
    let axe = h.item("base:stone-axe");
    for (at, action) in [
        // No shape has been chosen yet, or there is no such shape.
        (pos, Shape(3, 3)),
        (pos, Choose(axe)),
        (floor, choose),
        (BlockPos(pos.0 + IVec3::Y), choose),
        (far, choose),
        (BlockPos(IVec3::new(0, -5, 0)), choose),
    ] {
        h.craft(0, at, action);
        h.pump(2);
        assert_eq!(h.work(pos), None, "{at:?} {action:?}");
    }
    h.craft(0, pos, choose);
    h.pump(2);
    let work = h.work(pos);
    assert!(work.is_some());
    let shape = Pattern::WHOLE - pattern.todo(&pattern.start());
    let kept = shape.voxels().next().unwrap();
    for (x, z) in [kept, (2, 3), (13, 3), (16, 3), (255, 255)] {
        h.craft(0, pos, Shape(x, z));
    }
    h.pump(2);
    assert_eq!(h.work(pos), work);
    // Only the main hand strikes, and only with a stone.
    let stone = h.player(0).inventory.hotbar[0].take();
    for (main, offhand) in [
        (None, None),
        (None, stone),
        (h.content.items.id("base:stick"), stone),
        (Some(axe), stone),
    ] {
        let main = main.and_then(|item| ItemStack::fresh(item, 1, &h.content));
        let mut player = h.player(0);
        player.inventory.hotbar[0] = main;
        player.inventory.offhand = offhand;
        h.craft(0, pos, Shape(3, 3));
        h.pump(2);
        assert_eq!(h.work(pos), work, "{main:?} {offhand:?}");
    }
    h.player(0).inventory.hotbar[0] = stone;
    // The dead rest.
    h.survival().vitals.dead = Some(DamageCause::Fall);
    h.craft(0, pos, Shape(3, 3));
    h.pump(2);
    assert_eq!(h.work(pos), work);
    assert_eq!(h.received::<BlankChanged>(0).len(), 1);
}

/// Strikes of two players add up, a voxel falls once, and the last one takes the head.
#[test]
fn two_players_share_a_blank() {
    let (mut h, pos) = Harness::workplace(2);
    h.lay(0, pos);
    let [axe, knife] = ["base:stone-axe-head", "base:stone-knife-blade"]
        .map(|piece| h.pattern(piece));
    // Both choose in the same tick. The later choice counts for both.
    h.craft(0, pos, Choose(axe.output));
    h.craft(1, pos, Choose(knife.output));
    h.pump(2);
    let pattern = if h.work(pos).unwrap().output == axe.output {
        axe
    } else {
        knife
    };
    let rim = Harness::rim(&pattern);
    let (last, first) = rim.split_last().unwrap();
    for (i, &(x, z)) in first.iter().enumerate() {
        h.craft(i % 2, pos, Shape(x, z));
        // The same voxel again, from the other side.
        h.craft((i + 1) % 2, pos, Shape(x, z));
        h.pump(1);
    }
    h.pump(2);
    assert_eq!(h.received::<BlankChanged>(0), h.received::<BlankChanged>(1));
    assert_eq!(h.received::<BlankChanged>(1).len(), 2 + first.len());
    let code = h.content.items.def(pattern.output).unwrap().code.clone();
    h.craft(1, pos, Shape(last.0, last.1));
    h.pump(1);
    h.craft(0, pos, Shape(last.0, last.1));
    h.pump(2);
    assert_eq!([h.owned(0, &code), h.owned(1, &code)], [0, 1]);
    assert_eq!(h.block(pos), BlockId::AIR);
    assert!(h.drops().is_empty());
}

/// Whether a blank is finished or mined first, exactly one thing comes out of it.
#[test]
fn mining_and_striking_yield_one_thing() {
    for finished in [true, false] {
        let (mut h, pos) = Harness::workplace(2);
        h.lay(0, pos);
        let pattern = h.pattern("base:stone-knife-blade");
        h.craft(0, pos, Choose(pattern.output));
        let rim = Harness::rim(&pattern);
        let (last, first) = rim.split_last().unwrap();
        for &(x, z) in first {
            h.craft(0, pos, Shape(x, z));
        }
        h.player(1).inventory.hotbar[0] = None;
        h.send(1, MiningTarget(Some(pos)));
        h.pump(if finished { 5 } else { 14 });
        h.craft(0, pos, Shape(last.0, last.1));
        h.pump(12);
        assert_eq!(h.block(pos), BlockId::AIR);
        let heads = h.owned(0, "base:stone-knife-blade");
        assert_eq!(heads, u16::from(finished));
        let stones: &[_] = if finished { &[] } else { &[("base:stone", 1)] };
        assert_eq!(h.spilled(), stones);
    }
}

/// A head without room falls down, and creative players keep their stones and the head.
#[test]
fn the_head_reaches_every_kind_of_player() {
    for creative in [false, true] {
        let (mut h, pos) = Harness::workplace(1);
        if creative {
            h.player(0).mode = GameMode::Creative;
        }
        h.lay(0, pos);
        assert_eq!(h.owned(0, "base:stone"), if creative { 5 } else { 4 });
        let pattern = h.pattern("base:stone-shovel-head");
        h.craft(0, pos, Choose(pattern.output));
        if !creative {
            let item = h.item("base:stick");
            let sticks = ItemStack::fresh(item, 64, &h.content);
            let mut player = h.player(0);
            player.inventory.hotbar[1..].fill(sticks);
            player.inventory.backpack.fill(sticks);
        }
        for (x, z) in Harness::rim(&pattern) {
            h.craft(0, pos, Shape(x, z));
        }
        h.pump(2);
        assert_eq!(h.block(pos), BlockId::AIR);
        let heads = h.owned(0, "base:stone-shovel-head");
        assert_eq!(heads, u16::from(creative));
        if creative {
            assert!(h.drops().is_empty());
        } else {
            assert_eq!(h.spilled(), [("base:stone-shovel-head", 1)]);
            let drop = h.drops()[0].pos.floor().as_ivec3();
            assert_eq!(BlockPos(drop), pos);
        }
    }
}

/// Mining a blank or its ground returns the whole stone, however much was struck off.
#[test]
fn a_removed_blank_returns_its_stone() {
    for (creative, ground) in [(false, false), (false, true), (true, false)] {
        let (mut h, pos) = Harness::workplace(1);
        h.lay(0, pos);
        let pattern = h.pattern("base:stone-axe-head");
        h.craft(0, pos, Choose(pattern.output));
        h.craft(0, pos, Shape(3, 3));
        h.pump(2);
        assert!(h.work(pos).is_some());
        if creative || ground {
            h.player(0).mode = GameMode::Creative;
        } else {
            h.player(0).inventory.hotbar[0] = None;
        }
        let target = BlockPos(pos.0 - IVec3::Y * i32::from(ground));
        h.send(0, MiningTarget(Some(target)));
        // Half a second by hand, nothing at all for a creative player.
        h.pump(if creative || ground { 2 } else { 9 });
        assert_eq!(h.block(pos) == h.blank(), !creative && !ground);
        h.pump(5);
        assert_eq!(h.block(pos), BlockId::AIR);
        assert_eq!(h.work(pos), None);
        let stones: &[_] = if creative { &[] } else { &[("base:stone", 1)] };
        assert_eq!(h.spilled(), stones, "creative {creative} ground {ground}");
        // The next blank here starts from scratch.
        h.stamp(BlockPos(pos.0 - IVec3::Y), h.id("base:planks"));
        h.in_hand(0, "base:stone", 5);
        h.lay(0, pos);
        assert_eq!(h.work(pos), None);
    }
}

/// A blank needs a free dry cell on firm ground, and a refusal keeps the stone.
#[test]
fn blanks_need_dry_firm_ground() {
    let (mut h, pos) = Harness::workplace(1);
    let floor = BlockPos(pos.0 - IVec3::Y);
    let planks = h.id("base:planks");
    let cases = [
        (BlockId::AIR, BlockId::AIR),
        (h.id("base:slab-planks"), BlockId::AIR),
        (h.blank(), BlockId::AIR),
        (planks, planks),
        (planks, h.id("base:water-fresh")),
        (planks, h.id("base:torch-out")),
        (planks, h.blank()),
    ];
    for (below, cell) in cases {
        h.stamp(floor, below);
        h.stamp(pos, cell);
        let snapshots = h.received::<InventorySnapshot>(0).len();
        h.place(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!(h.cell(pos), CellState::from(cell));
        assert_eq!(h.owned(0, "base:stone"), 5);
        // The client predicted the loss and needs the correction.
        assert_eq!(h.received::<InventorySnapshot>(0).len(), snapshots + 1);
    }
    assert!(h.received::<BlockChanged>(0).is_empty());
    h.stamp(pos, BlockId::AIR);
    h.lay(0, pos);
}

/// A new block pushes the things in its cell out instead of swallowing them.
#[test]
fn placing_releases_what_the_cell_held() {
    let (mut h, pos) = Harness::workplace(1);
    let [shell, fern] = ["base:seashell-conch", "base:fern"];
    for (block, inner, held, item) in [
        ("base:loose-stones", None, "base:stone", Some("base:stone")),
        ("base:loose-stones", None, "base:planks", Some("base:stone")),
        ("base:loose-sticks", None, "base:stone", Some("base:stick")),
        (shell, None, "base:planks", Some(shell)),
        // Things below snow come out too, but grass and the snow leave nothing.
        ("base:snow-layer-3", Some(shell), "base:stone", Some(shell)),
        ("base:snow-layer-3", Some(shell), "base:planks", Some(shell)),
        ("base:snow-layer-3", Some(fern), "base:planks", Some(fern)),
        (
            "base:snow-layer-3",
            Some("base:grass-tall"),
            "base:planks",
            None,
        ),
        ("base:grass-short", None, "base:stone", None),
        // A slab keeps the water, but not what stood in it.
        (
            "base:water-salt",
            Some(shell),
            "base:slab-planks",
            Some(shell),
        ),
        ("base:water-salt", Some(shell), "base:planks", Some(shell)),
        ("base:water-salt", None, "base:planks", None),
    ] {
        for mode in [GameMode::Survival, GameMode::Creative] {
            let old = h.holding(block, inner);
            h.stamp(pos, old);
            h.in_hand(0, held, 1);
            h.player(0).mode = mode;
            let before = h.drops().len();
            h.place(0, pos, Hotbar(0));
            h.pump(2);
            assert_ne!(h.cell(pos), old, "{held} on {old:?}");
            let spilled = h.spilled().split_off(before);
            let expected = item.filter(|_| mode == GameMode::Survival);
            assert_eq!(spilled.len(), usize::from(expected.is_some()));
            assert_eq!(spilled.first().map(|(code, _)| *code), expected);
            if let Some(drop) = h.drops().get(before) {
                // Only a blank leaves room in its own cell.
                let above = IVec3::Y * i32::from(held != "base:stone");
                assert_eq!(drop.pos.floor().as_ivec3(), pos.0 + above);
            }
        }
    }
}

/// A copy of the same block would pay out the old one, which stays where it is.
#[test]
fn a_block_cannot_replace_itself() {
    let (mut h, pos) = Harness::workplace(1);
    let shell = "base:seashell-conch";
    for old in [
        h.holding(shell, None),
        h.holding("base:water-salt", Some(shell)),
    ] {
        h.stamp(pos, old);
        h.in_hand(0, shell, 2);
        h.place(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!(h.cell(pos), old);
        assert_eq!(h.owned(0, shell), 2);
        assert!(h.drops().is_empty());
    }
}

/// The work is part of the chunk for later players, only for those who see it, and after a restart.
#[test]
fn progress_reaches_late_players_and_saves() {
    let (mut h, pos) = Harness::early_workplace();
    h.in_hand(0, "base:stone", 5);
    h.lay(0, pos);
    let pattern = h.pattern("base:stone-pickaxe-head");
    h.craft(0, pos, Choose(pattern.output));
    h.craft(0, pos, Shape(3, 3));
    h.pump(2);
    let work = h.work(pos).unwrap();
    assert_eq!(work.voxels.count(), 99);
    // The second player joins after these changes and gets them with the chunk only.
    h.join(1);
    assert_eq!(h.sent_work(1), (pos, work));
    assert_eq!(h.received::<BlankChanged>(0).len(), 2);
    assert_eq!(h.received::<BlankChanged>(1), []);
    let mut h = h.restart();
    assert_eq!(h.work(pos), Some(work));
    assert_eq!(h.sent_work(0), (pos, work));
    assert!(!h.layer(pos).dirty);
    h.in_hand(0, "base:stone", 1);
    h.craft(0, pos, Shape(4, 3));
    h.pump(2);
    assert_eq!(h.work(pos).unwrap().voxels.count(), 98);
    assert!(h.layer(pos).dirty);
}
