//! Commit terrain edits and settle attachments across vertical layer seams.
use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{BlockDef, BlockId, BlockPos, CellState};
use voxelith_protocol::{BlockChanged, TerrainEvent};

use crate::{ChunkMap, DropSpawn, Interest, fire::Fires, world::Registry};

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

    /// Read visible and buried support from the layer that owns this cell.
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
        In((pos, block)): In<(BlockPos, BlockId)>,
        mut terrain: TerrainWriter<'_, '_>,
        mut environment: ResMut<'_, crate::environment::Environment>,
    ) {
        // A later bush here must not inherit the removed plant's harvest.
        if !environment.simulation.bush.contains(block)
            && let Some(chunk) = terrain.chunks.0.get_mut(&pos.chunk())
        {
            chunk.harvested.remove(&pos.local());
        }
        terrain.write(pos, block);
        environment.edited(pos.chunk().0.xz());
    }

    /// Publish a durable edit, spilling a removed rack once before settling its neighbors.
    pub(crate) fn write(&mut self, pos: BlockPos, block: BlockId) {
        let chunk = self.chunks.0.get_mut(&pos.chunk()).expect("resident edit");
        let old = chunk.get(pos.local());
        // Any replacement releases the contents, including creative breaking.
        if old != block
            && let Some(chest) = chunk.chests.remove(&pos.local())
        {
            tracing::debug!(
                "spilled the chest at {pos:?}: replaced by block {block:?}"
            );
            for stack in chest.0.into_iter().flatten() {
                self.drops.writer.write(DropSpawn::at_block(pos, stack));
            }
        }
        if let Some(stack) =
            self.fires.blocks.replace(chunk, pos.local(), block)
        {
            self.drops.writer.write(DropSpawn::at_block(pos, stack));
        }
        Interest::broadcast(
            &self.clients,
            &mut self.events,
            pos.chunk(),
            TerrainEvent::Edit(BlockChanged { pos, block }),
        );
        self.after_write(pos, old, block);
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
        // Keep definitions borrowed from the world across recursive terrain writes.
        let registry = Res::clone(&self.registry);
        let blocks = &registry.0.blocks;
        if old != block
            && let Some(lower) = blocks.def(old).and_then(|def| def.lower)
            && let Some(cell) = self.cell(below)
        {
            if cell.block == lower {
                // A paired lower half detaches just like an unsupported upper half.
                self.detach(
                    below,
                    blocks.def(lower).expect("paired lower half"),
                );
            } else if cell.buried == Some(lower) {
                // An ordinary same-block edit clears the plant but keeps the snow.
                self.write(below, cell.block);
            }
        }
        // Player edits and seasonal batches must visit the same neighbors.
        self.settle_neighbors(pos);
    }

    /// Recheck both sides after publication, including recursive detachment writes.
    pub(crate) fn settle_neighbors(&mut self, pos: BlockPos) {
        self.settle_above(pos);
        self.settle_below(pos);
    }

    /// Check the visible and buried attachments above a changed cell.
    fn settle_above(&mut self, pos: BlockPos) {
        let above = BlockPos(pos.0 + IVec3::Y);
        let Some(cell) = self.cell(above) else {
            return;
        };
        // Most seasonal changes have empty sky above. Avoid another chunk
        // and buried-table lookup unless there could be an attachment.
        if cell.block == BlockId::AIR && cell.buried.is_none() {
            return;
        }
        // Snow itself needs no attachment. Rewriting it drops only the hidden
        // plant and continues settlement through any exposed upper half.
        if let Some(plant) = cell.buried
            && self.is_attached(above, plant) == Some(false)
        {
            self.write(above, cell.block);
            return;
        }
        // Cutting a vine below this cell must not sever its link to the canopy.
        let registry = Res::clone(&self.registry);
        if let Some(def) = registry.0.blocks.def(cell.block)
            && def.support.is_some()
            && !def.hangs()
            && self.is_attached(above, cell.block) == Some(false)
        {
            self.detach(above, def);
        }
    }

    /// Release a hanging neighbor and let its removal settle the rest of the chain.
    fn settle_below(&mut self, pos: BlockPos) {
        let below = BlockPos(pos.0 - IVec3::Y);
        let registry = Res::clone(&self.registry);
        if let Some(block) = self.block(below)
            && let Some(def) = registry.0.blocks.def(block)
            && def.hangs()
            && self.is_attached(below, block) == Some(false)
        {
            self.detach(below, def);
        }
    }

    /// Spill a detached block's rewards and clear its harvest history before removal.
    fn detach(&mut self, pos: BlockPos, def: &BlockDef) {
        // Passive removal pays the block's own table even if the miner is creative.
        self.drops.spill(pos, def, false);
        if let Some(chunk) = self.chunks.0.get_mut(&pos.chunk()) {
            chunk.harvested.remove(&pos.local());
        }
        self.write(pos, BlockId::AIR);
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
        def: &BlockDef,
        scatter: bool,
    ) {
        for entry in &def.drops {
            if let Some(stack) = entry.roll(&mut self.rng) {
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
    }
}
