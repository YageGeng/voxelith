//! Commit terrain edits and settle attachments across vertical layer seams.
use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{BlockDef, BlockId, BlockPos};
use voxelith_protocol::BlockChanged;

use crate::{ChunkMap, DropSpawn, Interest, fire::Fires, world::Registry};

/// Settle edits and checked environment writes against the same resident terrain.
#[derive(SystemParam)]
pub(crate) struct TerrainWriter<'w, 's> {
    pub(crate) chunks: ResMut<'w, ChunkMap>,
    pub(crate) registry: Res<'w, Registry>,
    pub(crate) fires: ResMut<'w, Fires>,
    pub(crate) commands: Commands<'w, 's>,
    pub(crate) clients: Query<'w, 's, (Entity, &'static Interest)>,
    changes: MessageWriter<'w, ToClients<BlockChanged>>,
    pub(crate) drops: BlockDrops<'w, 's>,
}

impl TerrainWriter<'_, '_> {
    /// Look up a neighbor without assuming that adjacent layers loaded successfully.
    pub(crate) fn block(&self, pos: BlockPos) -> Option<BlockId> {
        self.chunks
            .0
            .get(&pos.chunk())
            .map(|chunk| chunk.get(pos.local()))
    }

    /// Publish a durable edit, spilling a removed rack once before settling its neighbors.
    pub(crate) fn write(&mut self, pos: BlockPos, block: BlockId) {
        let chunk = self.chunks.0.get_mut(&pos.chunk()).expect("resident edit");
        let old = chunk.get(pos.local());
        if let Some(stack) =
            self.fires.blocks.replace(chunk, pos.local(), block)
        {
            self.drops.writer.write(DropSpawn::at_block(pos, stack));
        }
        Interest::broadcast(
            &self.clients,
            &mut self.changes,
            pos.chunk(),
            BlockChanged { pos, block },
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
        self.settle_above(pos, block);
    }

    /// Seasonal writes can remove support but never replace fire blocks directly.
    pub(crate) fn settle_above(&mut self, pos: BlockPos, block: BlockId) {
        let above = BlockPos(pos.0 + IVec3::Y);
        let Some(def) = self
            .block(above)
            .and_then(|id| self.registry.0.blocks.def(id))
        else {
            return;
        };
        if !def.needs_support
            || self
                .registry
                .0
                .blocks
                .def(block)
                .is_some_and(BlockDef::supports)
        {
            return;
        }
        // Passive removal pays the block's own table even if the miner is creative.
        self.drops.spill(above, def, false);
        if let Some(chunk) = self.chunks.0.get_mut(&above.chunk()) {
            chunk.harvested.remove(&above.local());
        }
        self.write(above, BlockId::AIR);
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
