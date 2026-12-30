//! Lit columns and the operations that keep them current.
use std::sync::Arc;

use glam::{IVec2, Vec3Swizzles, ivec3};
use voxelith_core::{BlockId, BlockPos, ChunkPos, ColumnPos};

use crate::chunk::Channel;
use crate::propagate::Update;
use crate::{
    BlockSource, ChunkLight, HashMap, HashSet, LightChanges, LightTables,
};

/// Only complete columns have entries. Layer zero doubles as the ready flag.
#[derive(Clone)]
pub struct WorldLight {
    pub(super) tables: Arc<LightTables>,
    pub(super) chunks: HashMap<ChunkPos, Arc<ChunkLight>>,
    // Sparse counts keep emitter-free worlds on the sky-only fast path.
    pub(super) emitters: HashMap<ChunkPos, usize>,
}

impl WorldLight {
    /// Start with no lit columns and registry-specific light properties.
    pub fn new(tables: LightTables) -> Self {
        Self {
            tables: Arc::new(tables),
            chunks: HashMap::default(),
            emitters: HashMap::default(),
        }
    }

    /// Borrow a copy-on-write snapshot for a mesh job.
    pub fn chunk(&self, pos: ChunkPos) -> Option<&Arc<ChunkLight>> {
        self.chunks.get(&pos)
    }

    /// Share the tables with a world that has no lit columns yet.
    fn empty(&self) -> Self {
        Self {
            tables: Arc::clone(&self.tables),
            chunks: HashMap::default(),
            emitters: HashMap::default(),
        }
    }

    /// Take a lit column out without relighting its neighbours.
    ///
    /// Merge it back and unload it to withdraw its light.
    pub fn detach(&mut self, column: ColumnPos) -> Option<Self> {
        if !self.is_lit(column) {
            return None;
        }
        let mut detached = self.empty();
        for pos in ChunkPos::column_layers(column) {
            detached.chunks.extend(self.chunks.remove_entry(&pos));
            detached.emitters.extend(self.emitters.remove_entry(&pos));
        }
        Some(detached)
    }

    /// Copy these columns, sharing their layers until either side writes them.
    ///
    /// Lighting or unloading a column needs its whole neighbourhood.
    pub fn region(&self, columns: impl IntoIterator<Item = ColumnPos>) -> Self {
        let mut region = self.empty();
        for pos in columns.into_iter().flat_map(ChunkPos::column_layers) {
            if let Some(light) = self.chunks.get(&pos) {
                region.chunks.insert(pos, Arc::clone(light));
            }
            if let Some(&count) = self.emitters.get(&pos) {
                region.emitters.insert(pos, count);
            }
        }
        region
    }

    /// Take over a detached column, or a region that did not change here since the copy.
    pub fn merge(&mut self, region: Self) {
        self.chunks.extend(region.chunks);
        self.emitters.extend(region.emitters);
    }

    /// Light travels fewer than 32 steps, so only the surrounding nine columns matter.
    fn nearby_emitters(&self, column: ColumnPos) -> bool {
        !self.emitters.is_empty()
            && column
                .neighborhood()
                .flat_map(ChunkPos::column_layers)
                .any(|pos| self.emitters.contains_key(&pos))
    }

    /// Check whether a column can be sampled by the mesher.
    pub fn is_lit(&self, column: ColumnPos) -> bool {
        self.chunks
            .contains_key(&ChunkPos(ivec3(column.x, 0, column.y)))
    }

    /// Seed a complete column, then exchange light with its lit neighbours.
    pub fn light_column(
        &mut self,
        column: ColumnPos,
        blocks: &impl BlockSource,
    ) -> LightChanges {
        if self.is_lit(column)
            || ChunkPos::column_layers(column)
                .any(|pos| blocks.chunk(pos).is_none())
        {
            return LightChanges::default();
        }
        let mut update = Update::builder().world(self).blocks(blocks).build();
        // Arrival already invalidates every possible recipient within 14 steps.
        update.writes.untracked = true;
        update.invalidate_column(column);
        update.seed(column);
        update.light_channel(column, Channel::Sky);
        // A palette can retain unused entries, so count actual sources before deciding.
        update.seed_emitters(column);
        if update.world.nearby_emitters(column) {
            update.light_channel(column, Channel::Block);
        }
        update.finish()
    }

    /// Relight changed shafts and sources using the final blocks and the first previous ID per cell.
    pub fn edit(
        &mut self,
        cells: &[(BlockPos, BlockId)],
        blocks: &impl BlockSource,
    ) -> LightChanges {
        let mut update = Update::builder().world(self).blocks(blocks).build();
        let had_emitters = !update.world.emitters.is_empty();
        let mut sources = Vec::new();
        let mut shafts = HashMap::<IVec2, i32>::default();
        let mut edited = HashSet::default();
        for &(pos, old) in cells {
            if !edited.insert(pos)
                || !update.world.chunks.contains_key(&pos.chunk())
            {
                continue;
            }
            let chunk = pos.chunk();
            let id = blocks.chunk(chunk).expect("lit layer").get(pos.local());
            let tables = &update.world.tables;
            let previous = tables.properties(old);
            let current = tables.properties(id);
            let before = tables.emission(old);
            let after = tables.emission(id);
            // Deduplication above pairs the first old ID with the final mirror state.
            if (before > 0) != (after > 0) {
                let counts = &mut update.world.emitters;
                if after > 0 {
                    *counts.entry(chunk).or_default() += 1;
                } else {
                    let count =
                        counts.get_mut(&chunk).expect("counted emitter");
                    *count -= 1;
                    if *count == 0 {
                        counts.remove(&chunk);
                    }
                }
            }
            // Keep removals even when this batch extinguishes the last source.
            // A detached source leaves light behind without being counted here.
            let lit = had_emitters || update.level(pos, Channel::Block) > 0;
            if before != after || (lit && previous != current) {
                sources.push((pos, previous.1, after));
            }
            if current == previous {
                continue;
            }
            shafts
                .entry(pos.0.xz())
                .and_modify(|top| *top = (*top).max(pos.0.y))
                .or_insert(pos.0.y);
            // Even a formerly dark cell may have gained a new incident edge.
            let level = update.level(pos, Channel::Sky);
            update.remove.push_back((pos, level, previous.1));
            update.write(pos, 0, Channel::Sky);
        }
        for (shaft, top) in shafts {
            update.repair(shaft, top, &edited);
        }
        update.settle(Channel::Sky);
        if !sources.is_empty() {
            for (pos, mask, emission) in sources {
                let old = update.level(pos, Channel::Block);
                update.remove.push_back((pos, old, mask));
                update.write(pos, emission, Channel::Block);
                if emission > 0 {
                    update.spread.push_back(pos);
                }
            }
            update.settle(Channel::Block);
        }
        update.finish()
    }

    /// Withdraw light at the old boundary without reading any unloaded blocks.
    ///
    /// Columns that left together must be passed together, because light may have
    /// crossed several of them. Meshes keep the seam they were built with, so no
    /// changes are reported.
    pub fn unload_columns(
        &mut self,
        columns: &[ColumnPos],
        blocks: &impl BlockSource,
    ) {
        let mut update = Update::builder().world(self).blocks(blocks).build();
        update.writes.untracked = true;
        // Collect every old frontier before dropping any departing snapshot.
        let mut removals = Channel::ALL.map(|channel| {
            for &column in columns {
                if update.world.is_lit(column)
                    && (channel == Channel::Sky
                        || update.world.nearby_emitters(column))
                {
                    update.borders(column, true, channel);
                }
            }
            (channel, std::mem::take(&mut update.remove))
        });
        for pos in columns.iter().copied().flat_map(ChunkPos::column_layers) {
            update.world.chunks.remove(&pos);
            update.world.emitters.remove(&pos);
        }
        for (channel, remove) in &mut removals {
            update.remove.append(remove);
            update.settle(*channel);
        }
        update.finish();
    }
}
