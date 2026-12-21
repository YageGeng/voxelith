use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
};

use glam::{IVec2, IVec3, Vec3Swizzles, ivec3};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, COLUMN_CELLS, ChunkPos, ChunkStorage, Face,
    LocalIndex, WORLD_HEIGHT,
};

use crate::chunk::Channel;
use crate::{BlockSource, ChunkLight, LightChanges, LightTables};

/// Only complete columns have entries. Layer zero doubles as the ready flag.
#[derive(Clone)]
pub struct WorldLight {
    tables: Arc<LightTables>,
    chunks: HashMap<ChunkPos, Arc<ChunkLight>>,
    // Sparse counts keep emitter-free worlds on the sky-only fast path.
    emitters: HashMap<ChunkPos, usize>,
}

impl WorldLight {
    /// Start with no lit columns and registry-specific light properties.
    pub fn new(tables: LightTables) -> Self {
        Self {
            tables: Arc::new(tables),
            chunks: HashMap::new(),
            emitters: HashMap::new(),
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
            chunks: HashMap::new(),
            emitters: HashMap::new(),
        }
    }

    /// Take a lit column out without relighting its neighbours.
    ///
    /// Merge it back, one column at a time, and unload it to withdraw its light.
    pub fn detach(&mut self, column: IVec2) -> Option<Self> {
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
    pub fn region(&self, columns: impl IntoIterator<Item = IVec2>) -> Self {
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
    fn nearby_emitters(&self, column: IVec2) -> bool {
        !self.emitters.is_empty()
            && ChunkPos::column_neighborhood(column)
                .flat_map(ChunkPos::column_layers)
                .any(|pos| self.emitters.contains_key(&pos))
    }

    /// Check whether a column can be sampled by the mesher.
    pub fn is_lit(&self, column: IVec2) -> bool {
        self.chunks
            .contains_key(&ChunkPos(ivec3(column.x, 0, column.y)))
    }

    /// Seed a complete column, then exchange light with its lit neighbours.
    pub fn light_column(
        &mut self,
        column: IVec2,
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
        let mut shafts = HashMap::<IVec2, i32>::new();
        let mut edited = HashSet::new();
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
            if before != after || (had_emitters && previous != current) {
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
    /// Meshes keep the seam they were built with, so no changes are reported.
    pub fn unload_column(&mut self, column: IVec2, blocks: &impl BlockSource) {
        if !self.is_lit(column) {
            return;
        }
        let mut update = Update::builder().world(self).blocks(blocks).build();
        update.writes.untracked = true;
        // Collect both old frontiers before dropping the departing snapshots.
        let block = update.world.nearby_emitters(column);
        let block_removals = if block {
            update.borders(column, true, Channel::Block);
            std::mem::take(&mut update.remove)
        } else {
            VecDeque::new()
        };
        update.borders(column, true, Channel::Sky);
        for pos in ChunkPos::column_layers(column) {
            update.world.chunks.remove(&pos);
            update.world.emitters.remove(&pos);
        }
        update.settle(Channel::Sky);
        if block {
            update.remove = block_removals;
            update.settle(Channel::Block);
        }
        update.finish();
    }
}

impl LightTables {
    /// Fully opaque cells cannot contribute even their own emission.
    fn emission(&self, id: BlockId) -> u8 {
        let i = usize::from(id.0);
        if self.opacity.get(i) == Some(&ChunkLight::MAX) {
            0
        } else {
            *self.emission.get(i).expect("registered emission")
        }
    }

    /// Read attenuation and coverage together for a negotiated block ID.
    fn properties(&self, id: BlockId) -> (u8, u8) {
        let i = usize::from(id.0);
        (
            *self.opacity.get(i).expect("registered opacity"),
            *self.faces.get(i).expect("registered faces"),
        )
    }
}

/// Track compaction separately from the meshes that need new samples.
#[derive(Default)]
struct Writes {
    changes: LightChanges,
    dirty: HashSet<ChunkPos>,
    untracked: bool,
}

impl Writes {
    /// Register a writable layer once per cache residency, before changing its cells.
    fn touch(&mut self, own: ChunkPos) {
        if self.dirty.insert(own) && !self.untracked {
            self.changes.chunks.insert(own);
        }
    }

    /// Only a border write can affect another chunk's one-cell padding.
    fn record(&mut self, own: ChunkPos, local: LocalIndex) {
        if self.untracked {
            return;
        }
        let (x, y, z) = local.xyz();
        let last = (CHUNK_SIZE - 1) as u8;
        if [x, y, z].into_iter().all(|v| v > 0 && v < last) {
            return;
        }
        // Offsets avoid overflow at the signed world coordinate limits.
        let range = |v| -i32::from(v == 0)..=i32::from(v == last);
        for dy in range(y) {
            for dz in range(z) {
                for dx in range(x) {
                    let p = ChunkPos(own.0 + ivec3(dx, dy, dz));
                    if p != own && p.in_world() {
                        self.changes.chunks.insert(p);
                    }
                }
            }
        }
    }
}

/// Cache both channels across queue steps without copying read-only snapshots.
struct Layer<'a> {
    pos: ChunkPos,
    storage: &'a ChunkStorage,
    light: LayerLight<'a>,
}

enum LayerLight<'a> {
    Shared(&'a mut Arc<ChunkLight>),
    Writable(&'a mut ChunkLight),
}

impl<'a> Layer<'a> {
    /// Look up both maps together only when the wave crosses a layer boundary.
    fn load(
        pos: ChunkPos,
        chunks: &'a mut HashMap<ChunkPos, Arc<ChunkLight>>,
        blocks: &'a impl BlockSource,
    ) -> Option<Self> {
        let light = LayerLight::Shared(chunks.get_mut(&pos)?);
        Some(Self {
            pos,
            storage: blocks.chunk(pos).expect("lit layer"),
            light,
        })
    }

    /// Read without forcing a private copy of a shared chunk.
    fn level(&self, local: LocalIndex, channel: Channel) -> u8 {
        match &self.light {
            LayerLight::Shared(light) => light.level(local, channel),
            LayerLight::Writable(light) => light.level(local, channel),
        }
    }

    /// Upgrade once per run of writes and keep the exclusive view for subsequent cells.
    fn write(
        mut self,
        local: LocalIndex,
        level: u8,
        channel: Channel,
        writes: &mut Writes,
    ) -> Self {
        let light = match self.light {
            LayerLight::Shared(shared) => {
                writes.touch(self.pos);
                Arc::make_mut(shared)
            },
            LayerLight::Writable(light) => light,
        };
        light.set_deferred(local, level, channel);
        writes.record(self.pos, local);
        self.light = LayerLight::Writable(light);
        self
    }
}

/// Keep both queues local to one update so no partial state reaches a mesh job.
#[derive(TypedBuilder)]
struct Update<'a, B> {
    world: &'a mut WorldLight,
    blocks: &'a B,
    // Pass the channel with each operation so seeding cannot switch later waves.
    #[builder(default)]
    writes: Writes,
    #[builder(default)]
    // Preserve old face masks because the block source already contains edits.
    remove: VecDeque<(BlockPos, u8, u8)>,
    #[builder(default)]
    spread: VecDeque<BlockPos>,
}

impl<B: BlockSource> Update<'_, B> {
    const UP: u8 = 1 << Face::Up as u8;
    const DOWN: u8 = 1 << Face::Down as u8;

    /// Refresh all meshes switching between a real column and fallback samples.
    fn invalidate_column(&mut self, column: IVec2) {
        self.writes.changes.chunks.extend(
            ChunkPos::column_neighborhood(column)
                .flat_map(ChunkPos::column_layers)
                .filter(|&pos| self.blocks.chunk(pos).is_some()),
        );
    }

    /// Read block data only after establishing membership in a lit column.
    fn properties(&self, pos: BlockPos) -> (u8, u8) {
        let storage = self.blocks.chunk(pos.chunk()).expect("lit layer");
        self.world.tables.properties(storage.get(pos.local()))
    }

    /// Treat missing chunks as black during transport, unlike mesh sampling.
    fn level(&self, pos: BlockPos, channel: Channel) -> u8 {
        self.world
            .chunk(pos.chunk())
            .map_or(0, |c| c.level(pos.local(), channel))
    }

    /// Mark the full padded sampling neighbourhood, including edges and corners.
    fn write(&mut self, pos: BlockPos, value: u8, channel: Channel) {
        let own = pos.chunk();
        let chunk = self.world.chunks.get_mut(&own).expect("lit layer");
        let local = pos.local();
        if chunk.level(local, channel) == value {
            return;
        }
        // Direct seed repairs do not pass through the BFS layer cache.
        self.writes.touch(own);
        Arc::make_mut(chunk).set_deferred(local, value, channel);
        self.writes.record(own, local);
    }

    /// Scan a single shaft until sky is blocked or the next layer is reached.
    fn scan_shaft(
        &mut self,
        pos: ChunkPos,
        storage: &ChunkStorage,
        light: &mut ChunkLight,
        cell: usize,
        bottom: &mut i32,
    ) -> bool {
        for y in (0..CHUNK_SIZE).rev() {
            let local = LocalIndex::from_column(cell, y.cast_unsigned() as u8);
            let (cost, mask) = self.world.tables.properties(storage.get(local));
            let height = pos.origin().0.y + y;
            if mask & Self::UP != 0 || cost == ChunkLight::MAX {
                return false;
            }
            if cost > 0 {
                // The ceiling has a virtual sky source instead of a real neighbour.
                let p = pos.block(local);
                if height == WORLD_HEIGHT - 1 {
                    light.set_deferred(
                        local,
                        ChunkLight::MAX - cost,
                        Channel::Sky,
                    );
                    self.spread.push_back(p);
                } else {
                    self.spread.push_back(BlockPos(p.0 + IVec3::Y));
                }
                return false;
            }
            *bottom = height;
            light.set_deferred(local, ChunkLight::MAX, Channel::Sky);
            // A bottom slab receives direct sky but seals the cell below it.
            if mask & Self::DOWN != 0 {
                return false;
            }
        }
        true
    }

    /// Find the lowest direct-sky cell in each shaft without allocating a layer list.
    fn seed(&mut self, column: IVec2) {
        let mut heights = [WORLD_HEIGHT; COLUMN_CELLS];
        let mut open = [true; COLUMN_CELLS];
        let mut remaining = COLUMN_CELLS;
        for pos in ChunkPos::column_layers(column).rev() {
            let storage = self.blocks.chunk(pos).expect("complete column");
            let mut light = ChunkLight::Uniform(0);
            if remaining == COLUMN_CELLS
                && matches!(storage, ChunkStorage::Uniform(BlockId::AIR))
            {
                light = ChunkLight::Uniform(ChunkLight::MAX);
                heights.fill(pos.origin().0.y);
            } else if remaining > 0 {
                for (cell, (active, bottom)) in
                    open.iter_mut().zip(&mut heights).enumerate()
                {
                    if *active
                        && !self
                            .scan_shaft(pos, storage, &mut light, cell, bottom)
                    {
                        *active = false;
                        remaining -= 1;
                    }
                }
                light.compact();
            }
            self.world.chunks.insert(pos, Arc::new(light));
        }
        self.exposed_sides(column, &heights);
    }

    /// Decode only candidate palettes and seed sources below roofs as well as in air.
    fn seed_emitters(&mut self, column: IVec2) {
        for pos in ChunkPos::column_layers(column) {
            let storage = self.blocks.chunk(pos).expect("complete column");
            let tables = &self.world.tables;
            if !storage.palette().iter().any(|&id| tables.emission(id) > 0) {
                continue;
            }
            let mut count = 0;
            let light = self.world.chunks.get_mut(&pos).expect("new layer");
            let light = Arc::make_mut(light);
            for (i, &id) in storage.to_cells().iter().enumerate() {
                let level = tables.emission(id);
                if level > 0 {
                    let local = LocalIndex(i as u16);
                    light.set_deferred(local, level, Channel::Block);
                    self.spread.push_back(pos.block(local));
                    count += 1;
                }
            }
            if count > 0 {
                self.writes.touch(pos);
                self.world.emitters.insert(pos, count);
            }
        }
    }

    /// Settle local seeds before exchanging this channel with lit neighbours.
    fn light_channel(&mut self, column: IVec2, channel: Channel) {
        self.propagate(Some(column), channel);
        self.borders(column, false, channel);
        self.settle(channel);
    }

    /// Queue exposed sides of shafts, skipping equal-height stretches entirely.
    #[expect(
        clippy::indexing_slicing,
        reason = "each offset is guarded by the corresponding x or z bound"
    )]
    fn exposed_sides(&mut self, column: IVec2, heights: &[i32; COLUMN_CELLS]) {
        let origin = column * CHUNK_SIZE;
        for (i, &height) in heights.iter().enumerate() {
            let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
            let mut end = height;
            if x > 0 {
                end = end.max(heights[i - 1]);
            }
            if x + 1 < CHUNK_SIZE as u8 {
                end = end.max(heights[i + 1]);
            }
            if z > 0 {
                end = end.max(heights[i - CHUNK_SIZE as usize]);
            }
            if z + 1 < CHUNK_SIZE as u8 {
                end = end.max(heights[i + CHUNK_SIZE as usize]);
            }
            for y in height..end {
                self.spread.push_back(BlockPos(ivec3(
                    origin.x + i32::from(x),
                    y,
                    origin.y + i32::from(z),
                )));
            }
        }
    }

    /// Compare opposite boundary strips before arrival propagation or withdrawal.
    fn borders(&mut self, column: IVec2, unloading: bool, channel: Channel) {
        for pos in ChunkPos::column_layers(column) {
            let own = self.world.chunk(pos).expect("lit column");
            for step in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
                let Some(other) = self.world.chunk(ChunkPos(pos.0 + step))
                else {
                    continue;
                };
                if let (ChunkLight::Uniform(a), ChunkLight::Uniform(b)) =
                    (own.as_ref(), other.as_ref())
                    && a == b
                {
                    continue;
                }
                let edge = step.max(IVec3::ZERO) * (CHUNK_SIZE - 1);
                let along = ivec3(step.z.abs(), 0, step.x.abs());
                for y in 0..CHUNK_SIZE {
                    for t in 0..CHUNK_SIZE {
                        let p = BlockPos(
                            pos.origin().0 + edge + along * t + IVec3::Y * y,
                        );
                        let q = BlockPos(p.0 + step);
                        let a = own.level(p.local(), channel);
                        let b = other.level(q.local(), channel);
                        if unloading {
                            if b > 0 && b < a {
                                // The departing blocks can already be gone.
                                // Assume an open exit and check the receiving face.
                                self.remove.push_back((p, a, 0));
                            }
                        } else if a > b + 1 {
                            self.spread.push_back(p);
                        } else if b > a + 1 {
                            self.spread.push_back(q);
                        }
                    }
                }
            }
        }
    }

    /// Re-evaluate direct sky once per edited x/z, including multiple roof
    /// changes in the same batch. Only seeds can have level 15.
    fn repair(&mut self, shaft: IVec2, top: i32, edited: &HashSet<BlockPos>) {
        // Above the highest edit, the old direct-sky status is still valid.
        let above = BlockPos(ivec3(shaft.x, top + 1, shaft.y));
        let mut open = !above.in_world()
            || (self.level(above, Channel::Sky) == ChunkLight::MAX
                && self.properties(above).1 & Self::DOWN == 0);
        for y in (0..=top).rev() {
            let p = BlockPos(ivec3(shaft.x, y, shaft.y));
            let old = self.level(p, Channel::Sky);
            // Only direct sky can reach 15. Edited cells were cleared before
            // repair, so only an untouched non-seed proves the old shaft ended.
            if !open && old != ChunkLight::MAX && !edited.contains(&p) {
                break;
            }
            let (cost, mask) = self.properties(p);
            open &= cost == 0 && mask & Self::UP == 0;
            if open && old != ChunkLight::MAX {
                self.write(p, ChunkLight::MAX, Channel::Sky);
                self.spread.push_back(p);
            } else if !open && old == ChunkLight::MAX {
                self.write(p, 0, Channel::Sky);
                self.remove.push_back((p, old, mask));
            }
            open &= mask & Self::DOWN == 0;
        }
    }

    /// Delay seam crossings so the remaining faces reuse the current layer.
    #[inline]
    fn faces(local: LocalIndex) -> [Face; 6] {
        let (x, y, z) = local.xyz();
        let last = (CHUNK_SIZE - 1) as u8;
        let mut faces = Face::ALL;
        // Move outward faces to the tail in reverse axis order. Each swap
        // leaves the indices of the next unprocessed pair unchanged.
        let mut end = faces.len();
        for (v, lo, hi) in [
            (x, Face::West, Face::East),
            (z, Face::North, Face::South),
            (y, Face::Down, Face::Up),
        ] {
            if v == 0 || v == last {
                end -= 1;
                faces.swap(if v == 0 { lo } else { hi } as usize, end);
            }
        }
        faces
    }

    /// Withdraw only levels explainable by a previously connected source.
    /// Surviving neighbours may also feed newly opened faces after a batch.
    fn withdraw(&mut self, channel: Channel) {
        let mut ceiling = Vec::new();
        let mut cached: Option<Layer<'_>> = None;
        while let Some((p, old, exits)) = self.remove.pop_front() {
            if channel == Channel::Sky && p.0.y == WORLD_HEIGHT - 1 {
                ceiling.push(p);
            }
            for face in Self::faces(p.local()) {
                let d = face as usize;
                let q = BlockPos(p.0 + face.normal());
                let pos = q.chunk();
                if cached.as_ref().is_none_or(|layer| layer.pos != pos) {
                    cached =
                        Layer::load(pos, &mut self.world.chunks, self.blocks);
                }
                let Some(layer) = &cached else { continue };
                let local = q.local();
                let level = layer.level(local, channel);
                if level == 0 {
                    continue;
                }
                if level < old && exits & (1 << d) == 0 {
                    let id = layer.storage.get(local);
                    let (cost, faces) = self.world.tables.properties(id);
                    if faces & (1 << (d ^ 1)) == 0
                        && level == old.saturating_sub(cost.max(1))
                    {
                        // A weaker source can be lit by a stronger one. Withdraw
                        // only the borrowed light and keep its own seed alive.
                        let seed = if channel == Channel::Block {
                            self.world.tables.emission(id)
                        } else {
                            0
                        };
                        if seed > 0 {
                            self.spread.push_back(q);
                            if seed == level {
                                continue;
                            }
                        }
                        cached = cached.map(|layer| {
                            layer.write(local, seed, channel, &mut self.writes)
                        });
                        self.remove.push_back((q, level, faces));
                        continue;
                    }
                }
                self.spread.push_back(q);
            }
        }
        // The virtual sky above the ceiling cannot enter the ordinary queue.
        for p in ceiling {
            // Withdrawals during unload can originate in a removed column.
            if !self.world.chunks.contains_key(&p.chunk()) {
                continue;
            }
            let (cost, mask) = self.properties(p);
            if mask & Self::UP == 0 && cost < ChunkLight::MAX {
                self.write(p, ChunkLight::MAX - cost, channel);
                self.spread.push_back(p);
            }
        }
    }

    /// Monotone BFS across open faces, initially confined to a newly loaded column.
    fn propagate(&mut self, limit: Option<IVec2>, channel: Channel) {
        let mut cached: Option<Layer<'_>> = None;
        while let Some(p) = self.spread.pop_front() {
            let pos = p.chunk();
            if cached.as_ref().is_none_or(|layer| layer.pos != pos) {
                cached = Layer::load(pos, &mut self.world.chunks, self.blocks);
            }
            let Some(layer) = &cached else { continue };
            let level = layer.level(p.local(), channel);
            if level <= 1 {
                continue;
            }
            let (_, mask) =
                self.world.tables.properties(layer.storage.get(p.local()));
            for face in Self::faces(p.local()) {
                let d = face as usize;
                if mask & (1 << d) != 0 {
                    continue;
                }
                let q = BlockPos(p.0 + face.normal());
                let pos = q.chunk();
                if limit.is_some_and(|column| pos.0.xz() != column) {
                    continue;
                }
                if cached.as_ref().is_none_or(|layer| layer.pos != pos) {
                    cached =
                        Layer::load(pos, &mut self.world.chunks, self.blocks);
                }
                let Some(layer) = &cached else { continue };
                let local = q.local();
                let current = layer.level(local, channel);
                if current >= level - 1 {
                    continue;
                }
                let (cost, faces) =
                    self.world.tables.properties(layer.storage.get(local));
                let next = level.saturating_sub(cost.max(1));
                // Face::ALL places each pair of opposite normals consecutively.
                if next > current && faces & (1 << (d ^ 1)) == 0 {
                    cached = cached.map(|layer| {
                        layer.write(local, next, channel, &mut self.writes)
                    });
                    self.spread.push_back(q);
                }
            }
        }
    }

    /// Drain both phases before reusing the queues for the next channel.
    fn settle(&mut self, channel: Channel) {
        self.withdraw(channel);
        self.propagate(None, channel);
    }

    /// Compact packed snapshots only once, after both channels have settled.
    fn finish(self) -> LightChanges {
        for pos in self.writes.dirty {
            let chunk =
                self.world.chunks.get_mut(&pos).expect("modified layer");
            Arc::make_mut(chunk).compact();
        }
        self.writes.changes
    }
}
