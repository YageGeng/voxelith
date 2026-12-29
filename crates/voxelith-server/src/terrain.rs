//! Commit terrain edits and settle attachments across vertical layer seams.
use std::sync::Arc;

use bevy::{
    ecs::system::SystemParam, platform::collections::HashMap, prelude::*,
};
use bevy_replicon::prelude::*;
use voxelith_core::{
    Blank, BlockDef, BlockId, BlockPos, CellState, ChunkPos, Content, Face,
    Facing, Farm, ItemStack, LocalIndex, SignText, ToolKind,
};
use voxelith_protocol::{
    AnvilChanged, BlankChanged, BlockBatch, BlockChanged, PlantTended,
    SignChanged, TerrainEvent,
};

use crate::{
    ChunkMap, DropSpawn, Interest, WorldClock,
    channels::Channels,
    environment::Environment,
    fire::Fires,
    luck::Luck,
    rooms::ServerRooms,
    save::SaveQueue,
    wildlife::HiveChanged,
    world::{Half, Registry},
};

/// Settle edits and checked environment writes against the same resident terrain.
#[derive(SystemParam)]
pub(crate) struct TerrainWriter<'w, 's> {
    pub(crate) chunks: ResMut<'w, ChunkMap>,
    pub(crate) rooms: ResMut<'w, ServerRooms>,
    pub(crate) registry: Res<'w, Registry>,
    pub(crate) fires: ResMut<'w, Fires>,
    pub(crate) commands: Commands<'w, 's>,
    pub(crate) clients: Query<'w, 's, (Entity, &'static Interest)>,
    pub(crate) events: MessageWriter<'w, ToClients<TerrainEvent>>,
    pub(crate) drops: BlockDrops<'w, 's>,
    pub(crate) lost: ResMut<'w, LostContainers>,
    pub(crate) filled: MessageWriter<'w, CellFilled>,
    pub(crate) opened: ResMut<'w, OpenedTraps>,
    /// Channels fill or run dry at the end of the tick.
    pub(crate) channels: ResMut<'w, Channels>,
    hives: MessageWriter<'w, HiveChanged>,
    // Metal in a mould is hard only after a while.
    clock: Res<'w, WorldClock>,
    // Half a door can fall while only the saves know about the other half.
    queue: ResMut<'w, SaveQueue>,
}

/// This cell got a solid form that it did not have before, which can enclose dropped items.
#[derive(Message, Clone, Copy)]
pub(crate) struct CellFilled(pub(crate) BlockPos);

/// Traps that are open or gone, so that whoever was in there is free.
///
/// They wait here until somebody has freed the animals, also through a pause.
#[derive(Resource, Default)]
pub(crate) struct OpenedTraps(pub(crate) Vec<BlockPos>);

/// Where a container left its cell since the last check for open screens.
///
/// Another one can take its place in the same tick, which a look at the cell cannot tell.
#[derive(Resource, Default)]
pub(crate) struct LostContainers(pub Vec<BlockPos>);

impl TerrainWriter<'_, '_> {
    /// Look up a neighbor without assuming that adjacent layers loaded successfully.
    pub(crate) fn block(&self, pos: BlockPos) -> Option<BlockId> {
        self.chunks.block(pos)
    }

    /// Read a block and whatever it surrounds from the layer that owns this cell.
    pub(crate) fn cell(&self, pos: BlockPos) -> Option<CellState> {
        self.chunks.cell(pos)
    }

    /// Tell whether a block could stay here, or nothing if nobody can know.
    pub(crate) fn is_attached(
        &self,
        pos: BlockPos,
        block: BlockId,
    ) -> Option<bool> {
        self.chunks.is_attached(pos, block, &self.registry.0.blocks)
    }

    /// Serve callers outside the schedule through the same path as player edits.
    pub(crate) fn set(
        In((pos, cell)): In<(BlockPos, CellState)>,
        mut terrain: TerrainWriter<'_, '_>,
        mut environment: ResMut<'_, Environment>,
    ) {
        // Like the contents of a chest, the plant in a pot outlives a replacement.
        let blocks = &terrain.registry.0.blocks;
        if let Some(old) = terrain.cell(pos)
            && blocks
                .def(old.block)
                .is_some_and(|def| def.soil().is_some())
        {
            let left = CellState {
                block: old.block,
                inner: cell.inner,
            };
            terrain.displace(pos, cell, left, false);
        }
        terrain.commit(&mut environment, &[(pos, cell)]);
    }

    /// Replace cells with all consequences for harvests, neighbors and overlays.
    ///
    /// Both halves of a block belong into the same call, or the first one would take the
    /// other one along.
    pub(crate) fn commit(
        &mut self,
        environment: &mut Environment,
        cells: &[(BlockPos, CellState)],
    ) {
        let simulation = Arc::clone(&environment.simulation);
        // Water also reaches the fields of other columns.
        let mut banks: Vec<_> = cells
            .iter()
            .filter(|(pos, cell)| {
                let old = self.block(*pos).map(|id| simulation.water(id));
                old != Some(simulation.water(cell.block))
            })
            .flat_map(|&(pos, _)| {
                ChunkMap::columns_around(pos, Farm::WATER_REACH)
            })
            .collect();
        banks.sort_unstable_by_key(|it: &IVec2| it.to_array());
        banks.dedup();
        // The hours so far belong to the fields as they were.
        for &column in &banks {
            environment.catch_up(column, self);
        }
        let mut columns: Vec<_> =
            cells.iter().map(|(pos, _)| pos.column()).collect();
        columns.sort_unstable_by_key(|it: &IVec2| it.to_array());
        columns.dedup();
        for column in columns {
            environment.catch_up(column, self);
        }
        let mut replaced = Vec::with_capacity(cells.len());
        for &(pos, cell) in cells {
            // A later plant here must not inherit the hour of the removed one. A picked
            // bush only changes its form.
            let new = cell.occupant();
            let blocks = &self.registry.0.blocks;
            // Both forms of a bush share one berry, and those of a wild plant one crop.
            let bush = |id| {
                let berry = blocks.berry(id).map(|berry| berry.green);
                let wild = || Some(blocks.crop(id)?.wild?.ripe);
                berry.or_else(wild)
            };
            if let Some(chunk) = self.chunks.0.get_mut(&pos.chunk())
                && let old = chunk.cell(pos.local()).occupant()
                && old != new
                && (bush(old).is_none() || bush(old) != bush(new))
            {
                chunk.tended.remove(&pos.local());
            }
            replaced.push(self.put(pos, cell));
        }
        self.publish(cells);
        for (&(pos, cell), old) in cells.iter().zip(replaced) {
            // Clients forget the state of a field with its old block, so the new one follows.
            if old.occupant() != cell.occupant() {
                self.till(environment, pos);
            }
            self.after_write(pos, old, cell);
            self.keep_floor(environment, pos, cell);
            // An edit can affect another cell by sheltering a surface or a lake.
            environment.edited(pos.column());
        }
        // The next hours can pass on the disk, where nobody looks for water.
        for column in banks {
            self.chunks.irrigate(column, &simulation);
            environment.edited(column);
        }
    }

    /// Save the seasonal floor of an edit together with it, if another layer holds that.
    ///
    /// The season alone never marks its layer. After a reload there would be water below
    /// the edit, which no longer freezes under a roof.
    fn keep_floor(
        &mut self,
        environment: &Environment,
        pos: BlockPos,
        cell: CellState,
    ) {
        let blocks = &self.registry.0.blocks;
        let stands = blocks
            .def(blocks.standing(cell))
            .is_some_and(BlockDef::stands);
        let below = BlockPos(pos.0 - IVec3::Y);
        let seasons = &environment.simulation.model.blocks;
        if stands
            && below.chunk() != pos.chunk()
            && let Some(chunk) = self.chunks.0.get_mut(&below.chunk())
            && let floor = chunk.get(below.local())
            && (floor == seasons.ice || seasons.is_snow_layer(floor))
        {
            tracing::debug!(
                "kept the seasonal floor at {below:?} for {cell:?}"
            );
            chunk.dirty = true;
        }
    }

    /// Publish a durable edit and settle its neighbors.
    pub(crate) fn write(&mut self, pos: BlockPos, cell: impl Into<CellState>) {
        let cell = cell.into();
        let old = self.put(pos, cell);
        self.publish(&[(pos, cell)]);
        self.after_write(pos, old, cell);
    }

    /// Tell clients what cells hold now. A large edit, such as a whole tree, travels as one
    /// message for each layer.
    fn publish(&mut self, cells: &[(BlockPos, CellState)]) {
        const FEW: usize = 8;
        if cells.len() <= FEW {
            for &(pos, cell) in cells {
                Interest::broadcast(
                    &self.clients,
                    &mut self.events,
                    pos.chunk(),
                    TerrainEvent::Edit(BlockChanged { pos, cell }),
                );
            }
            return;
        }
        let mut layers: HashMap<_, Vec<_>> = HashMap::new();
        for &(pos, cell) in cells {
            let changes = layers.entry(pos.chunk()).or_default();
            changes.push((pos.local(), cell));
        }
        for (chunk, changes) in layers {
            Interest::broadcast(
                &self.clients,
                &mut self.events,
                chunk,
                TerrainEvent::Batch(BlockBatch { chunk, changes }),
            );
        }
    }

    /// Exchange one cell and return the old one, spilling everything stored in it once. The
    /// caller publishes it.
    fn put(&mut self, pos: BlockPos, cell: CellState) -> CellState {
        // The harvest of a crop depends on its soil, so the crop has to fall first.
        let blocks = &self.registry.0.blocks;
        let fertile = |cell: CellState| {
            let def = blocks.def(cell.occupant());
            def.is_some_and(|def| def.fertility().is_some())
        };
        let above = BlockPos(pos.0 + IVec3::Y);
        if self.cell(pos).is_some_and(fertile)
            && !fertile(cell)
            && let Some(crop) = self.cell(above)
            && blocks.crop(crop.occupant()).is_some()
        {
            self.detach(above, crop);
        }
        let chunk = self.chunks.0.get_mut(&pos.chunk()).expect("resident edit");
        let old = chunk.cell(pos.local());
        // Any replacement releases the contents, including creative breaking.
        if old.occupant() != cell.occupant() {
            if let Some(def) = self.registry.0.blocks.def(old.occupant())
                && def.container.is_some()
            {
                tracing::debug!(
                    "{} left {pos:?} with its contents: replaced by {cell:?}",
                    def.code
                );
                self.lost.0.push(pos);
            }
            if let Some(metal) = chunk.anvils.remove(&pos.local()) {
                self.drops.writer.write(DropSpawn::at_block(pos, metal));
            }
            // A changed pack can also leave contents in what is no container any more.
            if let Some(slots) = chunk.chests.remove(&pos.local()) {
                for stack in slots.0.into_iter().flatten() {
                    self.drops.writer.write(DropSpawn::at_block(pos, stack));
                }
            }
        }
        let left = self.fires.blocks.replace(chunk, pos.local(), cell);
        let trap = self.registry.0.traps.of(old.block);
        if old.block != cell.block
            && trap.is_some_and(|trap| trap.shut == old.block)
        {
            self.opened.0.push(pos);
        }
        if old != cell {
            self.rooms.edit(pos.chunk(), [pos.local()]);
        }
        // Thousands of channels can fill at once above as many fields and kilns, which do not
        // notice. Whoever gets other water is marked by that.
        let blocks = &self.registry.0.blocks;
        let looks = [old, cell].map(|it| it.block);
        let flows = looks
            .iter()
            .all(|&it| blocks.def(it).is_some_and(|def| def.flow().is_some()));
        if !flows || !blocks.shelters_alike(old.block, cell.block) {
            self.chunks.keep_fields(pos);
            if old != cell {
                self.fires.disturb(pos);
            }
        }
        if !left.is_empty() {
            tracing::debug!("the fire pit at {pos:?} left {left:?} behind");
            // Somebody may have looked into the pot.
            self.lost.0.push(pos);
        }
        for stack in left {
            self.drops.writer.write(DropSpawn::at_block(pos, stack));
        }
        old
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

    /// Publish what lies on an anvil, whose block stays the same.
    pub(crate) fn set_anvil(
        &mut self,
        pos: BlockPos,
        stack: Option<ItemStack>,
    ) {
        let chunk =
            self.chunks.0.get_mut(&pos.chunk()).expect("resident anvil");
        match stack {
            Some(stack) => chunk.anvils.insert(pos.local(), stack),
            None => chunk.anvils.remove(&pos.local()),
        };
        chunk.dirty = true;
        Interest::broadcast(
            &self.clients,
            &mut self.events,
            pos.chunk(),
            TerrainEvent::Anvil(AnvilChanged { pos, stack }),
        );
    }

    /// Publish what a sign says, whose block stays the same.
    pub(crate) fn set_sign(&mut self, pos: BlockPos, text: SignText) {
        let chunk = self.chunks.0.get_mut(&pos.chunk()).expect("resident sign");
        if text == SignText::default() {
            chunk.signs.remove(&pos.local());
        } else {
            chunk.signs.insert(pos.local(), text.clone());
        }
        chunk.dirty = true;
        Interest::broadcast(
            &self.clients,
            &mut self.events,
            pos.chunk(),
            TerrainEvent::Sign(SignChanged { pos, text }),
        );
    }

    /// Keep the hour of a harvest or a planting. Clients hear of it only for what
    /// shows its time left.
    pub(crate) fn tend(&mut self, pos: BlockPos, hour: u32) {
        let chunk =
            self.chunks.0.get_mut(&pos.chunk()).expect("resident plant");
        chunk.tended.insert(pos.local(), hour);
        chunk.dirty = true;
        let block = chunk.cell(pos.local()).occupant();
        if !self.registry.0.blocks.is_timed(block) {
            return;
        }
        Interest::broadcast(
            &self.clients,
            &mut self.events,
            pos.chunk(),
            TerrainEvent::Tended(PlantTended { pos, hour }),
        );
    }

    /// Reconcile an edit or a newly resident cell before checking the next layer.
    pub(crate) fn after_write(
        &mut self,
        pos: BlockPos,
        old: CellState,
        cell: CellState,
    ) {
        self.fires
            .index(pos, old.block, cell.block, &mut self.commands);
        self.channels.note(pos, old.block, cell.block);
        if let Some(bees) = &self.registry.0.bees
            && [old.block, cell.block]
                .iter()
                .any(|&it| bees.stage(it).is_some())
        {
            self.hives.write(HiveChanged(pos));
        }
        if old.occupant() != cell.occupant()
            && let Some(Half::Found(other, half)) =
                self.half(pos, old.occupant())
        {
            // No half can stay alone, just like a block without support.
            self.detach(other, half);
        }
        // Nothing of a rope stays below a cut, not even in front of a wall.
        let rope = |cell: CellState| {
            let blocks = &self.registry.0.blocks;
            let rope = cell.occupant();
            let hangs = blocks.def(rope).is_some_and(BlockDef::is_rope);
            hangs.then(|| blocks.kind(rope))
        };
        let below = BlockPos(pos.0 - IVec3::Y);
        if let Some(cut) = rope(old)
            && rope(cell) != Some(cut)
            && let Some(rest) = self.cell(below)
            && rope(rest) == Some(cut)
        {
            self.detach(below, rest);
        }
        // Player edits and seasonal batches must visit the same neighbors.
        self.settle_neighbors(pos);
    }

    /// Look for the other half of a block that is or was in this cell.
    pub(crate) fn half(&self, pos: BlockPos, block: BlockId) -> Option<Half> {
        self.chunks.half(pos, block, &self.registry.0.blocks)
    }

    /// Clear every half on the rim of a new layer whose other half did not come along, and
    /// let those pairs fall that had to wait for each other. Ladders and ropes fall as well
    /// that have lost their hold meanwhile.
    ///
    /// A neighbor may have been out of sight, or on a damaged disk, when one of them fell.
    /// Nothing drops for a lone half, because the one that fell first has paid for both. See
    /// [`Self::detach`].
    pub(crate) fn clear_lone_halves(&mut self, pos: ChunkPos) {
        let mut fallen = Vec::new();
        for side in Face::ALL {
            let next = ChunkPos(pos.0 + side.normal());
            let sides = [(pos, side), (next, side.opposite())];
            for (layer, side) in sides {
                let Some(chunk) = self.chunks.0.get(&layer) else {
                    continue;
                };
                // Few layers have any pair, ladder or rope that reaches in this direction.
                let blocks = &self.registry.0.blocks;
                let reaches = |id: &BlockId| {
                    blocks.def(*id).is_some_and(|def| {
                        def.half(side).is_some()
                            || def.back() == Some(side)
                            || side == Face::Up && def.is_rope()
                    })
                };
                if !chunk.cells.storage.palette().iter().any(reaches)
                    && !chunk.cells.inner.values().any(reaches)
                {
                    continue;
                }
                fallen.extend(LocalIndex::rim(side).filter_map(|index| {
                    let at = layer.block(index);
                    let cell = chunk.cell(index);
                    let block = cell.occupant();
                    if !reaches(&block) {
                        return None;
                    }
                    let lone = self.half(at, block) == Some(Half::Missing);
                    (lone || self.is_attached(at, block) == Some(false))
                        .then_some((at, cell, lone))
                }));
            }
        }
        for (at, cell, lone) in fallen {
            // One half has taken the other one along.
            if self.cell(at) != Some(cell) {
                continue;
            }
            if lone {
                tracing::warn!(
                    "removed {cell:?} at {at:?} without its other half"
                );
                self.write(at, cell.vacated());
            } else {
                tracing::debug!("{cell:?} at {at:?} lost its support unseen");
                self.detach(at, cell);
            }
        }
    }

    /// Recheck all sides after publication, including recursive detachment writes.
    pub(crate) fn settle_neighbors(&mut self, pos: BlockPos) {
        self.settle_above(pos);
        self.settle_below(pos);
        self.settle_beside(pos);
    }

    /// Release what leans on a changed cell, and let the fences in and beside it reach out to
    /// their new neighbours.
    fn settle_beside(&mut self, pos: BlockPos) {
        let sides = Facing::ALL.map(|side| Face::from(side).normal());
        for offset in std::iter::once(IVec3::ZERO).chain(sides) {
            let at = BlockPos(pos.0 + offset);
            let Some(cell) = self.cell(at) else { continue };
            let fence = cell.occupant();
            let back =
                self.registry.0.blocks.def(fence).and_then(BlockDef::back);
            if back.is_some_and(|back| back.normal() == -offset)
                && self.is_attached(at, fence) == Some(false)
            {
                self.detach(at, cell);
                continue;
            }
            self.rejoin(at, cell);
        }
    }

    /// Let a fence or a channel reach out to the neighbours that it has now.
    fn rejoin(&mut self, at: BlockPos, cell: CellState) {
        let fence = cell.occupant();
        let joined =
            self.registry.0.blocks.joined(fence, |side| {
                self.block(BlockPos(at.0 + side.normal()))
            });
        if joined != fence {
            // Every form holds the same blocks, so nothing else has to settle.
            let joined = cell.with_occupant(joined);
            self.put(at, joined);
            self.publish(&[(at, joined)]);
            self.filled.write(CellFilled(at));
        }
    }

    /// Let the fences and channels on both sides of the rim of a new layer look at each other
    /// again. Either of them can have changed while the other one was out of memory.
    pub(crate) fn rejoin_rim(&mut self, pos: ChunkPos) {
        let mut found = Vec::new();
        for side in Facing::ALL.map(Face::from) {
            let next = ChunkPos(pos.0 + side.normal());
            for (layer, side) in [(pos, side), (next, side.opposite())] {
                let Some(chunk) = self.chunks.0.get(&layer) else {
                    continue;
                };
                let blocks = &self.registry.0.blocks;
                let joins = |id: &BlockId| {
                    let def = blocks.def(*id);
                    def.is_some_and(|it| it.is_fence() || it.flow().is_some())
                };
                // Hardly any layer has one, and the palette tells.
                if chunk.cells.storage.palette().iter().any(joins) {
                    let rim = LocalIndex::rim(side);
                    let rim = rim.map(|it| (layer.block(it), chunk.cell(it)));
                    found.extend(rim.filter(|(_, it)| joins(&it.occupant())));
                }
            }
        }
        for (at, cell) in found {
            // A corner belongs to two sides, and the first of them has settled it.
            if self.cell(at) == Some(cell) {
                self.rejoin(at, cell);
            }
        }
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
            && def.stands()
            && self.is_attached(above, standing) == Some(false)
        {
            self.detach(above, cell);
        }
    }

    /// Release a hanging neighbor and let its removal settle the rest of the chain.
    fn settle_below(&mut self, pos: BlockPos) {
        let below = BlockPos(pos.0 - IVec3::Y);
        if let Some(cell) = self.cell(below)
            && let hanging = cell.occupant()
            && let Some(def) = self.registry.0.blocks.def(hanging)
            && (def.hangs() || def.is_rope())
            && self.is_attached(below, hanging) == Some(false)
        {
            self.detach(below, cell);
        }
    }

    /// Drop what the new cell replaces, except for the part that is left.
    ///
    /// A solid block leaves the drops no room, so they appear on top of it.
    pub(crate) fn displace(
        &mut self,
        pos: BlockPos,
        cell: CellState,
        left: CellState,
        scatter: bool,
    ) {
        let blocks = &self.registry.0.blocks;
        let solid = cell
            .blocks()
            .any(|block| blocks.def(block).is_some_and(|def| def.solid));
        let at = BlockPos(pos.0 + IVec3::Y * i32::from(solid));
        self.spill(pos, left, at, None, scatter);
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
        let Some(cell) = self.chunks.cell(pos) else {
            return;
        };
        let content = &self.registry.0;
        let blank = self.chunks.blank(pos);
        for block in cell.blocks() {
            if left.blocks().any(|kept| kept == block) {
                continue;
            }
            if let Some(casting) = content.castings.get(block) {
                // It takes its metal along, and knows how often it was used.
                let cast = self.chunks.cast(pos, casting);
                let hours = self.clock.time().total_hours;
                for stack in casting.remains(&cast, hours, content) {
                    self.drops.toss(at, stack, scatter);
                }
                continue;
            }
            // A blank returns all the material that went into it.
            let rolls = blank.map_or(1, |blank| {
                let pattern = content.patterns.get(block, blank.output);
                pattern.map_or(1, |pattern| pattern.material(&blank))
            });
            let terms = LootTerms {
                tool,
                share: self.chunks.yields(pos, block, &content.blocks),
                scatter,
            };
            for _ in 0..rolls {
                self.drops.roll(at, block, content, terms);
            }
        }
        // A kiln has no drops of its own, only the materials that it is made of.
        if cell.block != left.block
            && let Some(kiln) = &content.kiln
        {
            let fire = self.chunks.fire(pos);
            for stack in kiln.materials(cell, fire, content) {
                self.drops.toss(at, stack, scatter);
            }
        }
    }

    /// Roll the tables of many blocks that somebody mines at once, and add up each kind.
    pub(crate) fn reap(
        &mut self,
        blocks: impl IntoIterator<Item = BlockId>,
        tool: Option<ToolKind>,
    ) -> Vec<(ItemStack, u32)> {
        let content = &self.registry.0;
        let mut heap: Vec<(ItemStack, u32)> = Vec::new();
        for block in blocks {
            let def = content.blocks.def(block);
            for entry in def.into_iter().flat_map(|def| &def.mining.drops) {
                if !entry.applies(tool) {
                    continue;
                }
                let Some(stack) = entry.roll(&mut self.drops.rng, content)
                else {
                    continue;
                };
                // All of them are equally fresh, so they differ only in their count.
                let known = heap.iter_mut().find(|it| it.0.item == stack.item);
                match known {
                    Some((_, count)) => *count += u32::from(stack.count),
                    None => heap.push((stack, stack.count.into())),
                }
            }
        }
        heap
    }

    /// Release what has lost its support: a whole cell, or only the inner block of snow
    /// and water.
    ///
    /// While the other half of a pair is out of memory, the first half to fall pays for
    /// both. The second one goes without a drop, by [`Self::clear_lone_halves`] or here.
    /// If nobody can tell which one this is, it stays until a later change asks again.
    fn detach(&mut self, pos: BlockPos, cell: CellState) {
        let standing = self.registry.0.blocks.standing(cell);
        let left = if standing == cell.block {
            BlockId::AIR
        } else {
            cell.block
        };
        let unseen = match self.half(pos, standing) {
            Some(Half::Unloaded(at, half)) => {
                let Some(found) = self.queue.glimpse(at) else {
                    tracing::error!(
                        "left half a block without support at {pos:?}: nobody can read whether the other half has paid"
                    );
                    return;
                };
                Some((half, found.occupant() == half))
            },
            _ => None,
        };
        // Passive removal pays the block's own table even if the miner is creative.
        if unseen.is_none_or(|(_, stands)| stands) {
            self.spill(pos, left.into(), pos, None, false);
        }
        if let Some((half, stands)) = unseen {
            tracing::debug!(
                "half a block fell at {pos:?} and pays for both: {stands}"
            );
            if stands {
                let terms = LootTerms::default();
                self.drops.roll(pos, half, &self.registry.0, terms);
            }
        }
        if let Some(chunk) = self.chunks.0.get_mut(&pos.chunk()) {
            chunk.tended.remove(&pos.local());
        }
        self.write(pos, left);
    }
}

/// Share the drop stream and independent table rolls for every terrain change.
#[derive(SystemParam)]
pub(crate) struct BlockDrops<'w, 's> {
    pub(crate) writer: MessageWriter<'w, DropSpawn>,
    rng: Local<'s, Luck>,
}

/// Everything besides its table that decides what a block leaves behind.
#[derive(Clone, Copy, Default)]
struct LootTerms {
    tool: Option<ToolKind>,
    /// The share of its harvest that a crop gives on its soil, besides the seed.
    share: Option<f32>,
    /// Somebody mined the block, so the rewards jump out of it.
    scatter: bool,
}

impl BlockDrops<'_, '_> {
    const HALF_SPREAD: f32 = 0.5;

    /// Roll the table of one block, and empty it if it holds any loot.
    #[expect(clippy::cast_sign_loss, reason = "a share is never negative")]
    fn roll(
        &mut self,
        pos: BlockPos,
        block: BlockId,
        content: &Content,
        terms: LootTerms,
    ) {
        let def = content.blocks.def(block);
        for entry in def.into_iter().flat_map(|def| &def.mining.drops) {
            if !entry.applies(terms.tool) {
                continue;
            }
            let Some(mut stack) = entry.roll(&mut self.rng, content) else {
                continue;
            };
            if let Some(share) = terms.share.filter(|_| !entry.seed) {
                // Round by chance, so small harvests are fair on the average.
                let amount = f32::from(stack.count) * share;
                stack.count = (amount + self.rng.f32()).floor() as u16;
            }
            if stack.count > 0 {
                self.toss(pos, stack, terms.scatter);
            }
        }
        let loot = def.and_then(|def| def.mining.loot.as_ref());
        let found = loot.map(|loot| loot.draw(&mut self.rng, content));
        for stack in found.into_iter().flatten() {
            self.toss(pos, stack, terms.scatter);
        }
    }

    /// Let one stack jump out of a mined cell, or fall straight down.
    pub(crate) fn toss(
        &mut self,
        pos: BlockPos,
        stack: ItemStack,
        scatter: bool,
    ) {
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
