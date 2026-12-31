use std::{
    collections::BTreeMap,
    sync::{Arc, Weak},
};

use bevy::{
    ecs::system::SystemParam,
    math::DVec3,
    platform::collections::{HashMap, HashSet},
    prelude::*,
};
use typed_builder::TypedBuilder;
use voxelith_climate::GameTime;
use voxelith_core::{
    Aabb, Blank, BlockDef, BlockId, BlockPos, BlockRegistry, CHUNK_LAYERS,
    CellState, ChestSlots, Chunk, ChunkPos, ChunkStorage, Climb, ColumnPos,
    Content, DomeDef, Face, FireContent, FireState, ItemStack, LocalIndex, Pot,
    Ray, ShapeBox, SignText, Span, WORLD_HEIGHT, WorldBorder,
};
use voxelith_protocol::PlayerPose;
use voxelith_worldgen::PastWeather;

use crate::{
    ColumnLoader, Interest, WorldClock, WorldRules,
    ducts::Ducts,
    environment::{Environment, Simulation},
    fire::Fires,
    hoppers::Hoppers,
    items::{ItemSnapshots, LiveItem},
    power::Machinery,
    rooms::ServerRooms,
    save::SaveQueue,
    spoilage::Spoilage,
    terrain::TerrainWriter,
    wildlife::HerdSnapshots,
};

/// Reuse one ID space across background readers and authoritative gameplay.
#[derive(Resource)]
pub(crate) struct Registry(pub Arc<Content>);

/// Only completed chunks are visible to simulation and subscribers.
///
/// Changing cells through the map skips fires, support, drops and clients.
/// Use [`ChunkMap::set_block`] for gameplay edits. The layers are only open to everybody
/// because the tests outside of this crate take some of them out of memory and put them back.
#[derive(Resource, Default)]
pub struct ChunkMap(pub HashMap<ChunkPos, Chunk>);

/// The blocks of one layer as somebody has seen them, or nothing if it was not in memory.
type Seen = (
    ChunkPos,
    Weak<ChunkStorage>,
    Weak<BTreeMap<LocalIndex, BlockId>>,
);

/// Some layers of the terrain at one moment, for whoever keeps what follows from them.
///
/// It is no longer current as soon as any cell in one of them is another one, or one of them
/// comes into memory or leaves it. A change always moves the cells to a new place, because
/// the stamp still points at the old one, which nothing else can take meanwhile.
pub(crate) struct Stamp(Box<[Seen]>);

impl Stamp {
    /// Tell whether all of the layers are still the same.
    pub(crate) fn is_current(&self, chunks: &ChunkMap) -> bool {
        self.0.iter().all(|(pos, storage, inner)| {
            let (_, now, inside) = chunks.seen(*pos);
            storage.ptr_eq(&now) && inner.ptr_eq(&inside)
        })
    }
}

/// What stands where the other half of a block belongs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Half {
    /// The chunk is not in memory. This block belongs there, and only a save knows more.
    Unloaded(BlockPos, BlockId),
    /// Something else is there, and this half is alone.
    Missing,
    Found(BlockPos, CellState),
}

/// Reconcile disk and pending snapshots against the same world rules.
///
/// The chunks of a column share one, so that they look at the weather of an hour once.
#[derive(TypedBuilder)]
pub(crate) struct ChunkCatchUp<'a> {
    content: &'a Content,
    blocks: FireContent,
    now: GameTime,
    weather: PastWeather<'a>,
}

impl<'a> ChunkCatchUp<'a> {
    /// Prepare to bring chunks up to this time.
    pub(crate) fn until(
        now: GameTime,
        simulation: &'a Simulation,
        blocks: FireContent,
    ) -> Self {
        Self::builder()
            .content(&simulation.content)
            .blocks(blocks)
            .now(now)
            .weather(simulation.model.past_weather())
            .build()
    }

    /// Put out every furnace whose chimney is none any more, because the pack has changed. Its
    /// fire must not go on for the time that nobody has seen.
    pub(crate) fn stifle<E>(
        &self,
        column: ColumnPos,
        layers: &mut [Result<Chunk, E>],
    ) {
        self.look_at_walls(column, layers);
        let Some(def) = self.blocks.bloomery else {
            return;
        };
        let mut open = Vec::new();
        for (i, pos) in ChunkPos::column_layers(column).enumerate() {
            let Some(Ok(chunk)) = layers.get(i) else {
                continue;
            };
            open.extend(chunk.fires.keys().filter_map(|&index| {
                let above = BlockPos(pos.block(index).0 + IVec3::Y);
                let next = i + usize::from(above.chunk() != pos);
                // Below a layer that nobody can read the furnace waits as well.
                let there = match layers.get(next) {
                    Some(Ok(layer)) => layer.get(above.local()),
                    _ => BlockId::AIR,
                };
                let burns = chunk.get(index) == def.lit;
                (burns && there != def.chimney).then_some((i, index))
            }));
        }
        for (i, index) in open {
            if let Some(Ok(chunk)) = layers.get_mut(i) {
                self.blocks.replace(chunk, index, def.cold);
                chunk.dirty = true;
            }
        }
    }

    /// Note which furnaces have a gap, and which kilns are empty, as far as this column tells.
    /// Theirs is no heat for the time that nobody has seen either.
    fn look_at_walls<E>(
        &self,
        column: ColumnPos,
        layers: &mut [Result<Chunk, E>],
    ) {
        let blocks = &self.content.blocks;
        let mut found = Vec::new();
        for (i, pos) in ChunkPos::column_layers(column).enumerate() {
            let Some(Ok(chunk)) = layers.get(i) else {
                continue;
            };
            let block = |at: BlockPos| {
                let layer = ChunkPos::column_layers(column)
                    .position(|it| it == at.chunk())?;
                Some(layers.get(layer)?.as_ref().ok()?.get(at.local()))
            };
            for (&index, fire) in &chunk.fires {
                let (at, own) = (pos.block(index), chunk.get(index));
                let mut fire = *fire;
                let news = match &mut fire {
                    FireState::Retort(inside) => {
                        let def = self.blocks.retort;
                        let def = def.filter(|def| def.lit == own);
                        let flaw =
                            def.and_then(|it| it.flaw(at, blocks, block));
                        let whole = flaw.map_or(inside.whole, |it| it.is_ok());
                        std::mem::replace(&mut inside.whole, whole) != whole
                    },
                    FireState::Dome(inside) => {
                        let def = self.blocks.dome;
                        def.filter(|def| def.lit == own).is_some_and(|def| {
                            let flaw = def.flaw(at, blocks, block);
                            let heat = inside.heat;
                            let load =
                                DomeDef::chamber(at, heat, blocks, block);
                            inside.look(flaw, load)
                        })
                    },
                    _ => false,
                };
                found.extend(news.then_some((i, index, fire)));
            }
        }
        for (i, index, fire) in found {
            if let Some(Ok(chunk)) = layers.get_mut(i) {
                chunk.fires.insert(index, fire);
                chunk.dirty = true;
            }
        }
    }

    /// Settle fires with the food over them, and then all the other food.
    pub(crate) fn apply(&self, pos: ChunkPos, chunk: &mut Chunk) {
        let now = self.now;
        let decay = |from: f64, to| {
            let from = from.floor() as i64;
            Spoilage::since(from, to, &self.weather, self.content)
        };
        let content = self.content;
        self.blocks.on_load(
            chunk,
            now.total_hours,
            content,
            |index, fire, span| {
                let to = GameTime {
                    total_hours: span.end,
                };
                let decay = decay(span.start, to);
                decay.is_some_and(|it| {
                    let aged = it.fire(pos.block(index), fire);
                    it.is_durable(pos, aged)
                })
            },
        );
        if let Some(decay) = decay(chunk.saved_time, now) {
            decay.chunk(pos, chunk);
        }
        // Advance only after both consumers have seen the original snapshot time.
        chunk.saved_time = now.total_hours;
    }
}

/// Capture departing entities and terrain in the same queued snapshot.
#[derive(SystemParam)]
pub(crate) struct Eviction<'w, 's> {
    commands: Commands<'w, 's>,
    items: Query<'w, 's, LiveItem<'static>>,
    chunks: ResMut<'w, ChunkMap>,
    registry: Res<'w, Registry>,
    rooms: ResMut<'w, ServerRooms>,
    // Fire entities leave with the same snapshot as ground items.
    fires: ResMut<'w, Fires>,
    // Shafts stand still as soon as a part of them is gone.
    machinery: ResMut<'w, Machinery>,
    ducts: ResMut<'w, Ducts>,
    hoppers: ResMut<'w, Hoppers>,
    herds: HerdSnapshots<'w, 's>,
}

impl ChunkMap {
    /// Remember one layer without a copy of its cells.
    fn seen(&self, pos: ChunkPos) -> Seen {
        let cells = self.0.get(&pos).map(|chunk| &chunk.cells);
        cells.map_or((pos, Weak::new(), Weak::new()), |cells| {
            let storage = Arc::downgrade(&cells.storage);
            (pos, storage, Arc::downgrade(&cells.inner))
        })
    }

    /// Remember some layers as they are now.
    pub(crate) fn stamp(
        &self,
        layers: impl Iterator<Item = ChunkPos>,
    ) -> Stamp {
        Stamp(layers.map(|pos| self.seen(pos)).collect())
    }

    /// Leave support unknown across missing layers, so only placement must wait.
    pub(crate) fn is_attached(
        &self,
        pos: BlockPos,
        block: BlockId,
        blocks: &BlockRegistry,
    ) -> Option<bool> {
        let def = blocks.def(block)?;
        // A paired upper half always depends on its lower half. Otherwise a
        // hanging block needs only its ceiling, even at the bottom of the world.
        let (below, above) = match def.support {
            None => return Some(true),
            Some(_) if def.hangs() => {
                (BlockId::AIR.into(), Some(self.overhead(pos)?.block))
            },
            Some(_) if let Some(side) = def.back() => {
                return self.is_mounted(pos, block, side, blocks);
            },
            Some(_) => (self.cell(BlockPos(pos.0 - IVec3::Y))?, None),
        };
        Some(blocks.is_attached(block, below, above))
    }

    /// Read the cell above another one. There is only air above the world.
    fn overhead(&self, pos: BlockPos) -> Option<CellState> {
        let above = BlockPos(pos.0 + IVec3::Y);
        if above.0.y < WORLD_HEIGHT {
            self.cell(above)
        } else {
            Some(BlockId::AIR.into())
        }
    }

    /// Tell whether a ladder or a rope has a hold at the wall on this side or above it.
    ///
    /// One hold that is there will do, whatever nobody knows about the other one.
    fn is_mounted(
        &self,
        pos: BlockPos,
        block: BlockId,
        side: Face,
        blocks: &BlockRegistry,
    ) -> Option<bool> {
        let behind = self.block(BlockPos(pos.0 + side.normal()));
        let leans = behind.map(|behind| blocks.leans(block, behind));
        if leans == Some(true)
            || !blocks.def(block).is_some_and(BlockDef::is_rope)
        {
            return leans;
        }
        // The rope above may hang in water.
        let above = self.overhead(pos)?;
        let hangs = above.blocks().any(|above| {
            blocks.is_attached(block, BlockId::AIR.into(), Some(above))
        });
        if hangs { Some(true) } else { leans }
    }

    /// Tell whether animals can leave their dung in this cell.
    pub(crate) fn can_soil(&self, at: BlockPos, content: &Content) -> bool {
        content.stables.dung().is_some_and(|dung| {
            self.cell(at) == Some(BlockId::AIR.into())
                && self.is_attached(at, dung, &content.blocks) == Some(true)
        })
    }

    /// Read a cell without assuming the requested layer has loaded.
    pub fn block(&self, pos: BlockPos) -> Option<BlockId> {
        Some(self.0.get(&pos.chunk())?.get(pos.local()))
    }

    /// Find all blocks of some kinds in a box around a cell.
    pub(crate) fn find(
        &self,
        center: BlockPos,
        reach: IVec3,
        wanted: impl Fn(BlockId) -> bool,
    ) -> Vec<(BlockPos, BlockId)> {
        let layer = |pos| Some(&self.0.get(&pos)?.cells);
        Span::around(center, reach).find(layer, wanted)
    }

    /// Read a block together with whatever stands inside its snow or water.
    pub fn cell(&self, pos: BlockPos) -> Option<CellState> {
        Some(self.0.get(&pos.chunk())?.cell(pos.local()))
    }

    /// Look for the other half of a block that is or was in this cell.
    ///
    /// Returns nothing for a block that has only one part.
    pub(crate) fn half(
        &self,
        pos: BlockPos,
        block: BlockId,
        blocks: &BlockRegistry,
    ) -> Option<Half> {
        let partner = blocks.def(block)?.partner()?;
        let other = BlockPos(pos.0 + partner.side.normal());
        Some(match self.cell(other) {
            // No half ever reaches out of the world.
            None if !other.in_world() => Half::Missing,
            None => Half::Unloaded(other, partner.block),
            Some(cell) if cell.occupant() == partner.block => {
                Half::Found(other, cell)
            },
            Some(_) => Half::Missing,
        })
    }

    /// Edit a resident cell with all of its consequences, like a player would.
    ///
    /// Returns false without any change if the chunk is not loaded.
    pub fn set_block(
        world: &mut World,
        pos: BlockPos,
        cell: impl Into<CellState>,
    ) -> bool {
        let loaded = world.resource::<Self>().block(pos).is_some();
        if loaded {
            world
                .run_system_cached_with(TerrainWriter::set, (pos, cell.into()))
                .expect("server terrain resources");
        } else {
            tracing::warn!("ignored edit at {pos:?} in an unloaded chunk");
        }
        loaded
    }

    /// Read a resident fire without assuming the requested layer has loaded.
    pub(crate) fn fire(&self, pos: BlockPos) -> Option<&FireState> {
        self.0.get(&pos.chunk())?.fires.get(&pos.local())
    }

    /// Borrow the dirty flag separately so failed transfers and passive burns stay clean.
    pub(crate) fn fire_mut(
        &mut self,
        pos: BlockPos,
    ) -> Option<(&mut FireState, &mut bool)> {
        let chunk = self.0.get_mut(&pos.chunk())?;
        Some((chunk.fires.get_mut(&pos.local())?, &mut chunk.dirty))
    }

    /// Find the pot over a resident fire pit.
    pub(crate) fn pot(&self, pos: BlockPos) -> Option<&Pot> {
        self.fire(pos)?.pot()
    }

    /// Read a chest, which has no entry while it is empty, or the ingredients in a pot.
    pub(crate) fn chest(&self, pos: BlockPos) -> ChestSlots {
        if let Some(Pot::Raw { slots, .. }) = self.pot(pos) {
            return (*slots).into();
        }
        self.0
            .get(&pos.chunk())
            .and_then(|chunk| chunk.chests.get(&pos.local()))
            .copied()
            .unwrap_or_default()
    }

    /// Store changed contents and queue the chunk for the next save. New ingredients
    /// start to cook from the beginning, if any meal comes of them.
    pub(crate) fn set_chest(
        &mut self,
        pos: BlockPos,
        slots: ChestSlots,
        content: &Content,
    ) {
        let Some(chunk) = self.0.get_mut(&pos.chunk()) else {
            return;
        };
        chunk.dirty = true;
        if let Some(fire) = chunk.fires.get_mut(&pos.local())
            && let Some(pot) = fire.pot_mut()
        {
            let [a, b, c, d, ..] = slots.0;
            *pot = Pot::Raw {
                slots: [a, b, c, d],
                cooked_hours: None,
            };
            fire.settle_pot(content);
            return;
        }
        if slots == ChestSlots::default() {
            chunk.chests.remove(&pos.local());
            chunk.cellars.remove(&pos.local());
        } else {
            chunk.chests.insert(pos.local(), slots);
        }
    }

    /// Forget the heat of whatever has gone cold in a chest. Tells whether there was any.
    pub(crate) fn cool_chest(&mut self, pos: BlockPos, hours: f64) -> bool {
        let chunk = self.0.get_mut(&pos.chunk());
        let chest = chunk.and_then(|it| it.chests.get_mut(&pos.local()));
        let mut cooled = false;
        for stack in chest.into_iter().flat_map(|it| it.0.iter_mut().flatten())
        {
            cooled |= stack.cool(hours);
        }
        cooled
    }

    /// Read the work on a blank. Without an entry nobody has chosen a shape yet.
    pub(crate) fn blank(&self, pos: BlockPos) -> Option<Blank> {
        self.0.get(&pos.chunk())?.blank(pos.local())
    }

    /// Look at the metal on an anvil, if there is any.
    pub(crate) fn anvil(&self, pos: BlockPos) -> Option<&ItemStack> {
        self.0.get(&pos.chunk())?.anvil(pos.local())
    }

    /// Read what a sign says. Without an entry it is empty.
    pub(crate) fn sign(&self, pos: BlockPos) -> Option<&SignText> {
        self.0.get(&pos.chunk())?.sign(pos.local())
    }

    /// Borrow a bottom-up snapshot only if every layer is resident.
    pub(crate) fn column(
        &self,
        column: ColumnPos,
    ) -> Option<[&Chunk; CHUNK_LAYERS as usize]> {
        let mut positions = ChunkPos::column_layers(column);
        let layers: [_; CHUNK_LAYERS as usize] = std::array::from_fn(|_| {
            self.0
                .get(&positions.next().expect("one position per layer"))
        });
        layers
            .iter()
            .all(Option::is_some)
            .then(|| layers.map(|layer| layer.expect("complete column")))
    }

    /// Evict columns and their jobs only after the last subscriber leaves.
    pub(crate) fn unload(
        In(resubscribed): In<bool>,
        eviction: Eviction<'_, '_>,
        // Retire loader and hourly work against the same resident set.
        (mut jobs, mut environment): (
            ResMut<'_, ColumnLoader>,
            ResMut<'_, Environment>,
        ),
        clients: Query<'_, '_, &Interest>,
        mut departed: RemovedComponents<'_, '_, Interest>,
        (mut queue, clock): (ResMut<'_, SaveQueue>, Res<'_, WorldClock>),
    ) {
        // Stable subscriptions cannot orphan chunks. Avoid scanning the entire
        // map on every tick while players stay within their current chunks.
        if departed.read().count() == 0 && !resubscribed {
            return;
        }
        // Snapshot and retire only the drops owned by each departing layer.
        let Eviction {
            mut commands,
            items,
            mut chunks,
            registry,
            mut rooms,
            mut fires,
            mut machinery,
            mut ducts,
            mut hoppers,
            mut herds,
        } = eviction;
        // All layers of a column have the same answer. Moving within the retention ring
        // often evicts nothing.
        let mut leaving: HashSet<_> =
            chunks.0.keys().map(|pos| pos.column()).collect();
        leaving.retain(|&at| !clients.iter().any(|it| it.covers(at)));
        // The food goes on aging, here or on the disk. Afterwards the walls may be gone, and
        // no answer about a cellar reaches farther. From one end of the longest one, the cell
        // behind a window at the other end lies in the column after the next.
        if !leaving.is_empty() {
            rooms.note_cellars(&mut chunks, &registry.0.blocks, |column| {
                (-2..=2)
                    .flat_map(|x| (-2..=2).map(move |z| IVec2::new(x, z)))
                    .any(|step| leaving.contains(&(column + step)))
            });
            // No greenhouse is longer than one column, and light falls straight down into it.
            rooms.note_glass(&mut chunks, &registry.0.blocks, |column| {
                column.neighborhood().any(|it| leaving.contains(&it))
            });
        }
        machinery.unload(&leaving);
        for &column in &leaving {
            rooms.unload(column);
            ducts.unload(column);
            hoppers.unload(column);
            if let Some(fauna) = herds.unload(column, &mut commands) {
                queue.enqueue_fauna(column, fauna);
            }
        }
        let mut snapshots = None;
        chunks.0.retain(|&pos, chunk| {
            if !leaving.contains(&pos.column()) {
                return true;
            }
            snapshots
                .get_or_insert_with(|| ItemSnapshots::from(&items).last_copy())
                .capture(pos, chunk, Some(&mut commands));
            // Stop live burning before this snapshot becomes a catch-up source.
            fires.unload(pos, chunk, &mut commands);
            queue.enqueue(pos, chunk, clock.time());
            false
        });
        jobs.retain(&clients);
        // Evicted snapshots cannot apply to a newly loaded column.
        environment.retain(|column| !leaving.contains(&column));
    }
}

impl ChunkMap {
    /// Find the first thing that a player aims at along a line, by the rule of the
    /// crosshair. Nobody can tell what is in terrain that is not there, so that stops every
    /// line, also at its very beginning.
    pub(crate) fn aim(
        &self,
        content: &Content,
        line: &Ray,
    ) -> Option<BlockPos> {
        self.first(line, |pos, out| self.outline(content, pos, out))
    }

    /// Find the first thing along a line that a player sees who looks for water.
    pub(crate) fn surface(
        &self,
        content: &Content,
        line: &Ray,
    ) -> Option<BlockPos> {
        self.first(line, |pos, out| {
            let block = self.block(pos);
            if block.is_some_and(|it| content.blocks.is_fluid(it)) {
                out.push(ShapeBox::FULL.to_aabb(pos));
                return pos;
            }
            self.outline(content, pos, out)
        })
    }

    /// List the boxes by which a player aims at a cell, with the metal on an anvil, and tell
    /// whose they are.
    fn outline(
        &self,
        content: &Content,
        pos: BlockPos,
        out: &mut Vec<Aabb>,
    ) -> BlockPos {
        let cell = |at| self.cell(at);
        content.metal_box(pos, self.anvil(pos), cell, out);
        content.selection_boxes(pos, self.blank(pos), cell, out)
    }

    /// Find the first thing along a line that stops a body, by the same rule.
    pub(crate) fn wall(
        &self,
        content: &Content,
        line: &Ray,
    ) -> Option<BlockPos> {
        self.first(line, |pos, out| {
            if let Some(cell) = self.cell(pos) {
                content.blocks.collision_boxes(cell, pos, out);
            }
            pos
        })
    }

    /// Follow a line through these boxes, up to the end of the known terrain.
    fn first(
        &self,
        line: &Ray,
        boxes: impl Fn(BlockPos, &mut Vec<Aabb>) -> BlockPos,
    ) -> Option<BlockPos> {
        // A line skips whatever is around its own beginning.
        let start = BlockPos::from(line.origin);
        if start.in_world() && self.cell(start).is_none() {
            return Some(start);
        }
        let hit = line.cast(|pos, out| {
            if self.cell(pos).is_some() {
                return boxes(pos, out);
            }
            out.push(ShapeBox::FULL.to_aabb(pos));
            pos
        });
        hit.map(|hit| hit.pos)
    }
}

/// The authoritative terrain with the definitions and rules that go with it, to look at.
///
/// Everything that moves, falls, aims or bites shares this one view.
#[derive(SystemParam)]
pub(crate) struct Terrain<'w> {
    rules: Res<'w, WorldRules>,
    chunks: Res<'w, ChunkMap>,
    registry: Res<'w, Registry>,
}

impl Terrain<'_> {
    /// Share immutable definitions without exposing the resource behind them.
    pub(crate) fn content(&self) -> &Content {
        &self.registry.0
    }

    /// Tell how fast the ground lets a player walk. On the edge of a road it depends on the last
    /// step whether the client counts it, so the better end of a move does.
    pub(crate) fn footing(&self, ends: [&PlayerPose; 2]) -> f64 {
        let blocks = &self.registry.0.blocks;
        let at = |pose: &PlayerPose| {
            blocks.footing(pose.position, |pos| self.chunks.block(pos))
        };
        let [from, to] = ends.map(at);
        from.max(to)
    }

    /// Tell how many times as much as usual a pan brings up in this world.
    pub(crate) fn riches(&self) -> f32 {
        self.rules.panning.factor()
    }

    /// Lend the same definitions to whoever changes something else at the same time.
    pub(crate) fn shared(&self) -> &Arc<Content> {
        &self.registry.0
    }

    /// Share the rules of the world with whatever moves in it.
    pub(crate) fn rules(&self) -> &WorldRules {
        &self.rules
    }

    /// Lend the terrain to whoever looks at many cells of it.
    pub(crate) fn chunks(&self) -> &ChunkMap {
        &self.chunks
    }

    /// Freeze drops over unknown terrain, including at vertical layer boundaries.
    pub(crate) fn resident(&self, pos: DVec3) -> bool {
        let cell = pos.floor().as_ivec3();
        let here = BlockPos(cell).chunk();
        let below = BlockPos(cell.saturating_sub(IVec3::Y)).chunk();
        self.chunks.0.contains_key(&here)
            && (here == below || self.chunks.0.contains_key(&below))
    }

    /// Resolve one live cell so sleeping drops can detect a removed support.
    pub(crate) fn cell(&self, pos: BlockPos) -> Option<CellState> {
        self.chunks.cell(pos)
    }

    /// Apply the fluid fall limit only inside known fluid cells.
    pub(crate) fn is_fluid(&self, pos: BlockPos) -> bool {
        self.chunks
            .block(pos)
            .is_some_and(|id| self.content().blocks.is_fluid(id))
    }

    /// Look for something to climb. Unknown terrain offers nothing.
    pub(crate) fn climb(&self, pos: BlockPos) -> Option<Climb> {
        self.content().blocks.climb(self.chunks.cell(pos)?)
    }

    /// Use only resident terrain because generation could undo a saved excavation.
    pub(crate) fn collision_boxes(&self, pos: BlockPos, out: &mut Vec<Aabb>) {
        if let Some(cell) = self.cell(pos) {
            self.content().blocks.collision_boxes(cell, pos, out);
        }
    }

    /// Find what a player aims at, see [`ChunkMap::aim`].
    pub(crate) fn aim(&self, line: &Ray) -> Option<BlockPos> {
        self.chunks.aim(self.content(), line)
    }

    /// Find what stops a hand or a look, see [`ChunkMap::wall`].
    pub(crate) fn wall(&self, line: &Ray) -> Option<BlockPos> {
        self.chunks.wall(self.content(), line)
    }

    /// Shorten the motion of a body that would leave the world.
    pub(crate) fn confine(&self, body: &Aabb, motion: DVec3) -> DVec3 {
        WorldBorder(self.rules.border).confine(body, motion)
    }

    /// Tell whether the terrain of a cell inside the world is not there yet.
    pub(crate) fn is_missing(&self, pos: BlockPos) -> bool {
        pos.in_world()
            && WorldBorder(self.rules.border).contains_block(pos)
            && self.cell(pos).is_none()
    }
}
