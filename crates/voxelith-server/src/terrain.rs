//! Commit terrain edits and settle attachments across vertical layer seams.
use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{
    Blank, BlockId, BlockPos, CellState, Content, ItemStack, ToolKind,
};
use voxelith_protocol::{BlankChanged, BlockChanged, TerrainEvent};

use crate::{
    ChunkMap, DropSpawn, Interest, environment::Environment, fire::Fires,
    world::Registry,
};

/// Settle edits and checked environment writes against the same resident terrain.
#[derive(SystemParam)]
pub(crate) struct TerrainWriter<'w, 's> {
    pub(crate) chunks: ResMut<'w, ChunkMap>,
    pub(crate) registry: Res<'w, Registry>,
    pub(crate) fires: ResMut<'w, Fires>,
    pub(crate) commands: Commands<'w, 's>,
    pub(crate) clients: Query<'w, 's, (Entity, &'static Interest)>,
    pub(crate) events: MessageWriter<'w, ToClients<TerrainEvent>>,
    pub(crate) drops: BlockDrops<'w, 's>,
}

impl TerrainWriter<'_, '_> {
    /// Look up a neighbor without assuming that adjacent layers loaded successfully.
    pub(crate) fn block(&self, pos: BlockPos) -> Option<BlockId> {
        self.chunks.block(pos)
    }

    /// Read a block and whatever it surrounds from the layer that owns this cell.
    pub(crate) fn cell(&self, pos: BlockPos) -> Option<CellState> {
        self.chunks.cell(pos)
    }

    /// Leave support unknown across missing layers, so only placement must wait.
    pub(crate) fn is_attached(
        &self,
        pos: BlockPos,
        block: BlockId,
    ) -> Option<bool> {
        let blocks = &self.registry.0.blocks;
        let def = blocks.def(block)?;
        // A paired upper half always depends on its lower half. Otherwise a
        // hanging block needs only its ceiling, even at the bottom of the world.
        let (below, above) = match def.support {
            None => return Some(true),
            Some(_) if def.hangs() => (
                BlockId::AIR.into(),
                Some(self.block(BlockPos(pos.0 + IVec3::Y))?),
            ),
            Some(_) => (self.cell(BlockPos(pos.0 - IVec3::Y))?, None),
        };
        Some(blocks.is_attached(block, below, above))
    }

    /// Serve callers outside the schedule through the same path as player edits.
    pub(crate) fn set(
        In((pos, cell)): In<(BlockPos, CellState)>,
        mut terrain: TerrainWriter<'_, '_>,
        mut environment: ResMut<'_, Environment>,
    ) {
        terrain.commit(&mut environment, pos, cell);
    }

    /// Replace a cell with all consequences for harvests, neighbors and overlays.
    pub(crate) fn commit(
        &mut self,
        environment: &mut Environment,
        pos: BlockPos,
        cell: CellState,
    ) {
        // A later bush here must not inherit the removed plant's harvest.
        if !environment.simulation.bush.contains(cell.block)
            && let Some(chunk) = self.chunks.0.get_mut(&pos.chunk())
        {
            chunk.harvested.remove(&pos.local());
        }
        self.write(pos, cell);
        // An edit can affect another cell by sheltering a surface or a lake.
        environment.edited(pos.chunk().0.xz());
    }

    /// Publish a durable edit, spilling a removed rack once before settling its neighbors.
    pub(crate) fn write(&mut self, pos: BlockPos, cell: impl Into<CellState>) {
        let cell = cell.into();
        let chunk = self.chunks.0.get_mut(&pos.chunk()).expect("resident edit");
        let old = chunk.cell(pos.local());
        // Any replacement releases the contents, including creative breaking.
        if old.occupant() != cell.occupant()
            && let Some(chest) = chunk.chests.remove(&pos.local())
        {
            tracing::debug!(
                "spilled the chest at {pos:?}: replaced by {cell:?}"
            );
            for stack in chest.0.into_iter().flatten() {
                self.drops.writer.write(DropSpawn::at_block(pos, stack));
            }
        }
        if let Some(stack) = self.fires.blocks.replace(chunk, pos.local(), cell)
        {
            self.drops.writer.write(DropSpawn::at_block(pos, stack));
        }
        Interest::broadcast(
            &self.clients,
            &mut self.events,
            pos.chunk(),
            TerrainEvent::Edit(BlockChanged { pos, cell }),
        );
        self.after_write(pos, old.block, cell.block);
    }

    /// Publish the progress on a blank, whose block stays the same.
    pub(crate) fn set_blank(&mut self, pos: BlockPos, blank: Blank) {
        let chunk =
            self.chunks.0.get_mut(&pos.chunk()).expect("resident blank");
        chunk.blanks.insert(pos.local(), blank);
        chunk.dirty = true;
        Interest::broadcast(
            &self.clients,
            &mut self.events,
            pos.chunk(),
            TerrainEvent::Blank(BlankChanged { pos, blank }),
        );
    }

    /// Reconcile an edit or a newly resident cell before checking the next layer.
    pub(crate) fn after_write(
        &mut self,
        pos: BlockPos,
        old: BlockId,
        block: BlockId,
    ) {
        self.fires.index(pos, old, block, &mut self.commands);
        // Only a replaced upper half can remove its matching partner below.
        let below = BlockPos(pos.0 - IVec3::Y);
        let blocks = &self.registry.0.blocks;
        if old != block
            && let Some(lower) = blocks.def(old).and_then(|def| def.lower)
            && let Some(cell) = self.cell(below)
            && cell.occupant() == lower
        {
            // A paired lower half detaches just like an unsupported upper half.
            self.detach(below, cell);
        }
        // Player edits and seasonal batches must visit the same neighbors.
        self.settle_neighbors(pos);
    }

    /// Recheck both sides after publication, including recursive detachment writes.
    pub(crate) fn settle_neighbors(&mut self, pos: BlockPos) {
        self.settle_above(pos);
        self.settle_below(pos);
    }

    /// Check the attachment of the block or of the inner block above a changed cell.
    fn settle_above(&mut self, pos: BlockPos) {
        let above = BlockPos(pos.0 + IVec3::Y);
        let blocks = &self.registry.0.blocks;
        // Snow and water need no support themselves, only what stands in them.
        // Cutting a vine below this cell must not sever its link to the canopy.
        if let Some(cell) = self.cell(above)
            && let standing = blocks.standing(cell)
            && let Some(def) = blocks.def(standing)
            && def.support.is_some()
            && !def.hangs()
            && self.is_attached(above, standing) == Some(false)
        {
            self.detach(above, cell);
        }
    }

    /// Release a hanging neighbor and let its removal settle the rest of the chain.
    fn settle_below(&mut self, pos: BlockPos) {
        let below = BlockPos(pos.0 - IVec3::Y);
        if let Some(block) = self.block(below)
            && let Some(def) = self.registry.0.blocks.def(block)
            && def.hangs()
            && self.is_attached(below, block) == Some(false)
        {
            self.detach(below, block.into());
        }
    }

    /// Pay out what a write is about to take from a cell. Whatever is in `left` stays.
    ///
    /// This has to happen before the write, which also forgets the work on a blank. The
    /// drops appear in the cell `at`, where they have room. Only mining names a tool.
    pub(crate) fn spill(
        &mut self,
        pos: BlockPos,
        left: CellState,
        at: BlockPos,
        tool: Option<ToolKind>,
        scatter: bool,
    ) {
        let content = &self.registry.0;
        let blank = self.chunks.blank(pos);
        let cell = self.chunks.cell(pos);
        for block in cell.into_iter().flat_map(CellState::blocks) {
            if left.blocks().any(|kept| kept == block) {
                continue;
            }
            // A blank returns all the material that went into it.
            let rolls = blank.map_or(1, |blank| {
                let pattern = content.patterns.get(block, blank.output);
                pattern.map_or(1, |pattern| pattern.material(&blank))
            });
            for _ in 0..rolls {
                self.drops.spill(at, block, content, tool, scatter);
            }
        }
        // A kiln has no drops of its own, only the materials that it is made of.
        if let Some(cell) = cell
            && cell.block != left.block
            && let Some(kiln) = &content.kiln
        {
            let fire = self.chunks.fire(pos);
            for stack in kiln.materials(cell, fire, content) {
                self.drops.toss(at, stack, scatter);
            }
        }
    }

    /// Release what has lost its support: a whole cell, or only the inner block of snow
    /// and water.
    fn detach(&mut self, pos: BlockPos, cell: CellState) {
        let left = if self.registry.0.blocks.standing(cell) == cell.block {
            BlockId::AIR
        } else {
            cell.block
        };
        // Passive removal pays the block's own table even if the miner is creative.
        self.spill(pos, left.into(), pos, None, false);
        if let Some(chunk) = self.chunks.0.get_mut(&pos.chunk()) {
            chunk.harvested.remove(&pos.local());
        }
        self.write(pos, left);
    }
}

/// Share the drop stream and independent table rolls for every terrain change.
#[derive(SystemParam)]
pub(crate) struct BlockDrops<'w, 's> {
    pub(crate) writer: MessageWriter<'w, DropSpawn>,
    rng: Local<'s, fastrand::Rng>,
}

impl BlockDrops<'_, '_> {
    const HALF_SPREAD: f32 = 0.5;

    /// Scatter mined rewards while leaving detached blocks directly above their cell.
    pub(crate) fn spill(
        &mut self,
        pos: BlockPos,
        block: BlockId,
        content: &Content,
        tool: Option<ToolKind>,
        scatter: bool,
    ) {
        let def = content.blocks.def(block);
        for entry in def.into_iter().flat_map(|def| &def.drops) {
            if entry.tool.is_some() && entry.tool != tool {
                continue;
            }
            if let Some(stack) = entry.roll(&mut self.rng, content) {
                self.toss(pos, stack, scatter);
            }
        }
    }

    /// Let one stack jump out of a mined cell, or fall straight down.
    fn toss(&mut self, pos: BlockPos, stack: ItemStack, scatter: bool) {
        let mut drop = DropSpawn::at_block(pos, stack);
        if scatter {
            drop.velocity = Vec3::new(
                self.rng.f32() - Self::HALF_SPREAD,
                1. + self.rng.f32(),
                self.rng.f32() - Self::HALF_SPREAD,
            );
        }
        self.writer.write(drop);
    }
}
