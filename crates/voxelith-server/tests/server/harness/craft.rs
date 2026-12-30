//! Blanks, and the work on them.
use bevy::prelude::*;
use voxelith_core::{
    Blank, BlockId, BlockPos, CellNote, HeldSlot::Hotbar, Pattern,
};
use voxelith_protocol::{ChunkData, Craft, CraftAction, PROTOCOL_VERSION};

use super::Harness;

impl Harness {
    /// Clear a cell above planks within reach and give everybody five stones.
    pub fn workplace(players: usize) -> (Self, BlockPos) {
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
    pub fn early_workplace() -> (Self, BlockPos) {
        let mut h = Self::connected(2);
        h.join(0);
        let pos = Self::target(h.spawn);
        // Use real edits, because only these reach the save.
        h.set(BlockPos(pos.0 - IVec3::Y), h.id("base:planks").into());
        h.set(pos, BlockId::AIR.into());
        (h, pos)
    }

    /// Let one player in and wait until the whole view has arrived.
    pub fn join(&mut self, client: usize) {
        self.hello(client, PROTOCOL_VERSION);
        let chunks = Self::chunks_for(self.save.0.view_radius);
        self.pump_until(
            |h| h.received::<ChunkData>(client).len() == chunks,
            200,
        );
    }

    /// Find the only work on a blank in all the chunks that a client has got.
    pub fn sent_work(&self, client: usize) -> (BlockPos, Blank) {
        let chunks = self.received::<ChunkData>(client).iter();
        let mut blanks = chunks.flat_map(|data| {
            let blanks =
                data.notes.iter().filter_map(|(&index, note)| match note {
                    CellNote::Blank(work) => Some((index, *work)),
                    _ => None,
                });
            blanks.map(|(index, work)| (data.pos.block(index), work))
        });
        let sent = blanks.next().expect("work in a chunk");
        assert!(blanks.next().is_none(), "a second blank");
        sent
    }

    /// Lay a stone or clay down through the ordinary placement of blocks.
    pub fn lay(&mut self, player: usize, pos: BlockPos) {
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
    pub fn craft(&mut self, player: usize, pos: BlockPos, action: CraftAction) {
        self.send(player, Craft { pos, action });
    }

    /// Name the only shipped blank of stone.
    pub fn blank(&self) -> BlockId {
        self.id("base:stone-blank")
    }

    /// Find a shipped pattern by its finished piece.
    pub fn pattern(&self, piece: &str) -> Pattern {
        let output = self.item(piece);
        let blanks = [self.blank(), self.id("base:clay-lump")];
        let mut patterns = blanks.into_iter().filter_map(|blank| {
            self.content.patterns.get(blank, output).cloned()
        });
        patterns.next().expect("shape of a blank")
    }

    /// List the fewest strikes for a pattern: everything that touches the shape.
    pub fn rim(pattern: &Pattern) -> Vec<(u8, u8)> {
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
    pub fn work(&self, pos: BlockPos) -> Option<Blank> {
        self.layer(pos).blank(pos.local())
    }

    /// Count the items of one kind over the whole inventory of a player.
    pub fn owned(&mut self, player: usize, code: &str) -> u16 {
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
