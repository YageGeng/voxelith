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

use crate::{BlockSource, ChunkLight, LightChanges, LightTables};

/// Only complete columns have entries. Layer zero doubles as the ready flag.
#[derive(Clone)]
pub struct SkyLight {
    tables: LightTables,
    chunks: HashMap<ChunkPos, Arc<ChunkLight>>,
}

impl SkyLight {
    /// Start with no lit columns and registry-specific light properties.
    pub fn new(tables: LightTables) -> Self {
        Self {
            tables,
            chunks: HashMap::new(),
        }
    }

    /// Borrow a copy-on-write snapshot for a mesh job.
    pub fn chunk(&self, pos: ChunkPos) -> Option<&Arc<ChunkLight>> {
        self.chunks.get(&pos)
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
        let mut update = Update::builder().sky(self).blocks(blocks).build();
        // Arrival already invalidates every possible recipient within 14 steps.
        update.writes.arrival = true;
        update.invalidate_column(column);
        update.seed(column);
        update.propagate(Some(column));
        update.borders(column, false);
        update.finish()
    }

    /// Relight changed shafts using the final blocks and the first previous ID per cell.
    pub fn edit(
        &mut self,
        cells: &[(BlockPos, BlockId)],
        blocks: &impl BlockSource,
    ) -> LightChanges {
        let mut update = Update::builder().sky(self).blocks(blocks).build();
        let mut shafts = HashMap::<IVec2, i32>::new();
        let mut edited = HashSet::new();
        for &(pos, old) in cells {
            if !edited.insert(pos)
                || !update.sky.chunks.contains_key(&pos.chunk())
            {
                continue;
            }
            let previous = update.sky.tables.properties(old);
            if update.properties(pos) == previous {
                continue;
            }
            shafts
                .entry(pos.0.xz())
                .and_modify(|top| *top = (*top).max(pos.0.y))
                .or_insert(pos.0.y);
            // Even a formerly dark cell may have gained a new incident edge.
            let level = update.level(pos);
            update.remove.push_back((pos, level, previous.1));
            update.write(pos, 0);
        }
        for (shaft, top) in shafts {
            update.repair(shaft, top, &edited);
        }
        update.finish()
    }

    /// Withdraw light at the old boundary without reading any unloaded blocks.
    pub fn unload_column(
        &mut self,
        column: IVec2,
        blocks: &impl BlockSource,
    ) -> LightChanges {
        if !self.is_lit(column) {
            return LightChanges::default();
        }
        let mut update = Update::builder().sky(self).blocks(blocks).build();
        update.invalidate_column(column);
        update.borders(column, true);
        for pos in ChunkPos::column_layers(column) {
            update.sky.chunks.remove(&pos);
        }
        update.finish()
    }
}

impl LightTables {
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
    arrival: bool,
}

impl Writes {
    /// Register a writable layer once per cache residency, before changing its cells.
    fn touch(&mut self, own: ChunkPos) {
        if self.dirty.insert(own) && !self.arrival {
            self.changes.chunks.insert(own);
        }
    }

    /// Only a border write can affect another chunk's one-cell padding.
    fn record(&mut self, own: ChunkPos, local: LocalIndex) {
        if self.arrival {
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
    fn level(&self, local: LocalIndex) -> u8 {
        match &self.light {
            LayerLight::Shared(light) => light.get(local),
            LayerLight::Writable(light) => light.get(local),
        }
    }

    /// Upgrade once per run of writes and keep the exclusive view for subsequent cells.
    fn write(
        mut self,
        local: LocalIndex,
        level: u8,
        writes: &mut Writes,
    ) -> Self {
        let light = match self.light {
            LayerLight::Shared(shared) => {
                writes.touch(self.pos);
                Arc::make_mut(shared)
            },
            LayerLight::Writable(light) => light,
        };
        light.set_deferred(local, level);
        writes.record(self.pos, local);
        self.light = LayerLight::Writable(light);
        self
    }
}

/// Keep both queues local to one update so no partial state reaches a mesh job.
#[derive(TypedBuilder)]
struct Update<'a, B> {
    sky: &'a mut SkyLight,
    blocks: &'a B,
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
        for z in -1..=1 {
            for x in -1..=1 {
                let layers = ChunkPos::column_layers(column + IVec2::new(x, z));
                self.writes.changes.chunks.extend(
                    layers.filter(|&pos| self.blocks.chunk(pos).is_some()),
                );
            }
        }
    }

    /// Read block data only after establishing membership in a lit column.
    fn properties(&self, pos: BlockPos) -> (u8, u8) {
        let storage = self.blocks.chunk(pos.chunk()).expect("lit layer");
        self.sky.tables.properties(storage.get(pos.local()))
    }

    /// Treat missing chunks as black during transport, unlike mesh sampling.
    fn level(&self, pos: BlockPos) -> u8 {
        self.sky
            .chunk(pos.chunk())
            .map_or(0, |c| c.get(pos.local()))
    }

    /// Mark the full padded sampling neighbourhood, including edges and corners.
    fn write(&mut self, pos: BlockPos, value: u8) {
        let own = pos.chunk();
        let chunk = self.sky.chunks.get_mut(&own).expect("lit layer");
        let local = pos.local();
        if chunk.get(local) == value {
            return;
        }
        // Direct shaft repairs do not pass through the BFS layer cache.
        self.writes.touch(own);
        Arc::make_mut(chunk).set_deferred(local, value);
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
            let (cost, mask) = self.sky.tables.properties(storage.get(local));
            let height = pos.origin().0.y + y;
            if mask & Self::UP != 0 || cost == ChunkLight::MAX {
                return false;
            }
            if cost > 0 {
                // The ceiling has a virtual sky source instead of a real neighbour.
                let p = pos.block(local);
                if height == WORLD_HEIGHT - 1 {
                    light.set_deferred(local, ChunkLight::MAX - cost);
                    self.spread.push_back(p);
                } else {
                    self.spread.push_back(BlockPos(p.0 + IVec3::Y));
                }
                return false;
            }
            *bottom = height;
            light.set_deferred(local, ChunkLight::MAX);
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
            self.sky.chunks.insert(pos, Arc::new(light));
        }
        self.exposed_sides(column, &heights);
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
    fn borders(&mut self, column: IVec2, unloading: bool) {
        for pos in ChunkPos::column_layers(column) {
            let own = self.sky.chunk(pos).expect("lit column");
            for step in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
                let Some(other) = self.sky.chunk(ChunkPos(pos.0 + step)) else {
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
                        let a = own.get(p.local());
                        let b = other.get(q.local());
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
            || (self.level(above) == ChunkLight::MAX
                && self.properties(above).1 & Self::DOWN == 0);
        for y in (0..=top).rev() {
            let p = BlockPos(ivec3(shaft.x, y, shaft.y));
            let old = self.level(p);
            // Only direct sky can reach 15. Edited cells were cleared before
            // repair, so only an untouched non-seed proves the old shaft ended.
            if !open && old != ChunkLight::MAX && !edited.contains(&p) {
                break;
            }
            let (cost, mask) = self.properties(p);
            open &= cost == 0 && mask & Self::UP == 0;
            if open && old != ChunkLight::MAX {
                self.write(p, ChunkLight::MAX);
                self.spread.push_back(p);
            } else if !open && old == ChunkLight::MAX {
                self.write(p, 0);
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
    fn withdraw(&mut self) {
        let mut ceiling = Vec::new();
        let mut cached: Option<Layer<'_>> = None;
        while let Some((p, old, exits)) = self.remove.pop_front() {
            if p.0.y == WORLD_HEIGHT - 1 {
                ceiling.push(p);
            }
            for face in Self::faces(p.local()) {
                let d = face as usize;
                let q = BlockPos(p.0 + face.normal());
                let pos = q.chunk();
                if cached.as_ref().is_none_or(|layer| layer.pos != pos) {
                    cached =
                        Layer::load(pos, &mut self.sky.chunks, self.blocks);
                }
                let Some(layer) = &cached else { continue };
                let local = q.local();
                let level = layer.level(local);
                if level == 0 {
                    continue;
                }
                if level < old && exits & (1 << d) == 0 {
                    let (cost, faces) =
                        self.sky.tables.properties(layer.storage.get(local));
                    if faces & (1 << (d ^ 1)) == 0
                        && level == old.saturating_sub(cost.max(1))
                    {
                        cached = cached.map(|layer| {
                            layer.write(local, 0, &mut self.writes)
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
            if !self.sky.chunks.contains_key(&p.chunk()) {
                continue;
            }
            let (cost, mask) = self.properties(p);
            if mask & Self::UP == 0 && cost < ChunkLight::MAX {
                self.write(p, ChunkLight::MAX - cost);
                self.spread.push_back(p);
            }
        }
    }

    /// Monotone BFS across open faces, initially confined to a newly loaded column.
    fn propagate(&mut self, limit: Option<IVec2>) {
        let mut cached: Option<Layer<'_>> = None;
        while let Some(p) = self.spread.pop_front() {
            let pos = p.chunk();
            if cached.as_ref().is_none_or(|layer| layer.pos != pos) {
                cached = Layer::load(pos, &mut self.sky.chunks, self.blocks);
            }
            let Some(layer) = &cached else { continue };
            let level = layer.level(p.local());
            if level <= 1 {
                continue;
            }
            let (_, mask) =
                self.sky.tables.properties(layer.storage.get(p.local()));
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
                        Layer::load(pos, &mut self.sky.chunks, self.blocks);
                }
                let Some(layer) = &cached else { continue };
                let local = q.local();
                let current = layer.level(local);
                if current >= level - 1 {
                    continue;
                }
                let (cost, faces) =
                    self.sky.tables.properties(layer.storage.get(local));
                let next = level.saturating_sub(cost.max(1));
                // Face::ALL places each pair of opposite normals consecutively.
                if next > current && faces & (1 << (d ^ 1)) == 0 {
                    cached = cached.map(|layer| {
                        layer.write(local, next, &mut self.writes)
                    });
                    self.spread.push_back(q);
                }
            }
        }
    }

    /// Publish only settled chunks, restoring uniform storage after edits.
    fn finish(mut self) -> LightChanges {
        self.withdraw();
        self.propagate(None);
        for pos in self.writes.dirty {
            let chunk = self.sky.chunks.get_mut(&pos).expect("modified layer");
            Arc::make_mut(chunk).compact();
        }
        self.writes.changes
    }
}
