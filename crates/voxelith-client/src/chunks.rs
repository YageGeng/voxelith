use std::collections::BTreeMap;

use crate::session::SessionResources;
use bevy::{
    ecs::system::SystemParam,
    platform::collections::{HashMap, HashSet, hash_map::Entry},
    prelude::*,
};
use bevy_replicon::prelude::ClientState as ConnectionState;
use voxelith_core::{
    Aabb, BlockId, BlockPos, CELL_COUNT, CellState, ChunkCells, ChunkPos,
    ChunkStorage, Colormap, LocalIndex, ShapeBox, VoxelFace,
};
use voxelith_protocol::{
    ChunkData, FarmView, PlantTended, SignChanged, TerrainEvent, ViewDistance,
    ViewDistanceConfirmed,
};

use crate::{
    ClientContent, ClientSet, ClientState, Settings, blanks::Blanks,
    climate::ClientClimate, light::ClientLight, rooms::ClientRooms,
    signs::Signs, weather::RainHeightmap,
};

/// Own the simulation mirror independently of GPU assets and mesh scheduling.
pub(crate) struct ChunkPlugin;

impl Plugin for ChunkPlugin {
    /// Apply authoritative data before climate sampling and finish lighting before publication.
    fn build(&self, app: &mut App) {
        // Session entry owns the mirror, but lighting requires negotiated block IDs.
        // Negotiate view changes alongside incoming column updates.
        app.session_resource::<ClientChunks>()
            .session_resource::<Blanks>()
            .session_resource::<Signs>()
            .session_resource::<Tended>()
            .session_resource::<Farms>()
            .session_resource::<ChunkChanges>()
            .session_resource::<RainHeightmap>()
            .session_resource::<ClientRooms>()
            .session_resource::<RequestedView>()
            .session_cleanup::<ClientLight>()
            .session_cleanup::<WorldBounds>()
            .add_systems(
                Update,
                (RequestedView::send, WorldBounds::confirm)
                    .in_set(ClientSet::Mirror)
                    .run_if(in_state(ConnectionState::Connected)),
            )
            .add_systems(OnEnter(ClientState::Playing), ClientLight::install)
            .add_systems(
                Update,
                (
                    ChunkMessages::apply_messages.in_set(ClientSet::Mirror),
                    // The mirror can advance independently of a transport or menu.
                    ClientLight::update.in_set(ClientSet::Present),
                ),
            );
    }
}

/// Remember the preference at connection time independently of the effective view.
#[derive(Resource)]
struct RequestedView(u32);

impl FromWorld for RequestedView {
    /// The greeting already covers the initial radius, including any CLI override.
    fn from_world(world: &mut World) -> Self {
        Self(world.resource::<Settings>().view_distance)
    }
}

impl RequestedView {
    /// Send only committed view changes while the server has an admitted player.
    fn send(
        mut previous: ResMut<'_, Self>,
        settings: Res<'_, Settings>,
        mut requests: MessageWriter<'_, ViewDistance>,
    ) {
        if settings.is_changed() && settings.view_distance != previous.0 {
            previous.0 = settings.view_distance;
            requests.write(ViewDistance(previous.0));
        }
    }
}

/// Coalesce all producers' notifications until presentation drains the frame.
#[derive(Resource, Default)]
pub(crate) struct ChunkChanges {
    pub dirty: HashSet<ChunkPos>,
    pub retired: HashSet<ChunkPos>,
    pub retint: HashSet<IVec2>,
}

/// Share immutable versions between the mirror and concurrent mesh jobs.
#[derive(Resource, Default)]
pub struct ClientChunks(pub(crate) HashMap<ChunkPos, ChunkCells>);

/// What the server tells about single cells of the loaded world beyond their blocks.
///
/// A layer without any has no entry.
#[derive(Resource)]
pub(crate) struct Notes<T: Send + Sync + 'static>(
    pub(crate) HashMap<ChunkPos, BTreeMap<LocalIndex, T>>,
);

/// The hours in which players planted the cuttings.
pub(crate) type Tended = Notes<u32>;

/// How the farmland looks.
pub(crate) type Farms = Notes<FarmView>;

impl<T: Send + Sync + 'static> Default for Notes<T> {
    /// Nothing is known before the first layer arrives.
    fn default() -> Self {
        Self(default())
    }
}

impl<T: Copy + Send + Sync + 'static> Notes<T> {
    /// Read what is known about one cell.
    pub(crate) fn at(&self, pos: BlockPos) -> Option<T> {
        self.0.get(&pos.chunk())?.get(&pos.local()).copied()
    }

    /// Take over what came with a complete layer.
    fn load(&mut self, chunk: ChunkPos, notes: BTreeMap<LocalIndex, T>) {
        if notes.is_empty() {
            self.0.remove(&chunk);
        } else {
            self.0.insert(chunk, notes);
        }
    }

    /// Forget everything about a block that has left this cell.
    fn forget(&mut self, chunk: ChunkPos, index: LocalIndex) {
        if let Entry::Occupied(mut notes) = self.0.entry(chunk) {
            notes.get_mut().remove(&index);
            if notes.get().is_empty() {
                notes.remove();
            }
        }
    }
}

/// Bevy resource wrapping the server's continuous horizontal walls, independent of loaded terrain.
#[derive(Resource)]
pub struct WorldBounds {
    // Fog ends at the server-approved distance even when it capped the request.
    pub view_radius: u32,
    pub border: voxelith_core::WorldBorder,
}

impl WorldBounds {
    /// Apply only the latest ordered confirmation before fog and mesh presentation.
    fn confirm(
        mut bounds: ResMut<'_, Self>,
        mut confirmations: MessageReader<'_, '_, ViewDistanceConfirmed>,
    ) {
        if let Some(confirmed) = confirmations.read().last() {
            bounds.view_radius = confirmed.0;
        }
    }
}

/// Physics and targeting share the negotiated shapes but differ for loose resources.
#[derive(SystemParam)]
pub struct TerrainQuery<'w> {
    pub chunks: Res<'w, ClientChunks>,
    pub bounds: Res<'w, WorldBounds>,
    // Borrow the same negotiated registry used for item prediction.
    content: Res<'w, ClientContent>,
    blanks: Res<'w, Blanks>,
}

impl TerrainQuery<'_> {
    /// Find the colors of the haze inside a fluid. Air and blocks have none.
    pub(crate) fn fog(&self, pos: BlockPos) -> Option<&Colormap> {
        let blocks = &self.content.0.blocks;
        let id = blocks.def(self.cell(pos)?.block)?.art.fog?;
        blocks.colormaps().get(usize::from(id.0))
    }

    /// Borrow a whole layer, for whoever looks for something in it.
    pub(crate) fn layer(&self, pos: ChunkPos) -> Option<&ChunkCells> {
        self.chunks.snapshot(pos)
    }

    /// Read a block together with whatever stands inside it.
    pub(crate) fn cell(&self, pos: BlockPos) -> Option<CellState> {
        Some(self.chunks.snapshot(pos.chunk())?.cell(pos.local()))
    }

    /// Name the block that a player aims at, which may stand in water.
    // Mining must restart if a different block occupies the same cell.
    pub(crate) fn target(&self, pos: BlockPos) -> Option<BlockId> {
        Some(self.content.0.blocks.target(self.cell(pos)?))
    }

    /// Replace snow, plants or loose resources in the targeted cell.
    pub fn replaceable(&self, pos: BlockPos) -> bool {
        self.target(pos)
            .and_then(|id| self.content.0.blocks.def(id))
            .is_some_and(|def| def.replaceable)
    }

    /// Use the same fluid definition for swimming and the camera overlay.
    pub fn fluid(&self, pos: BlockPos) -> bool {
        self.chunks.snapshot(pos.chunk()).is_some_and(|cells| {
            self.content.0.blocks.is_fluid(cells.get(pos.local()))
        })
    }

    /// Tell whether a body can climb in this cell.
    pub(crate) fn climbable(&self, pos: BlockPos) -> bool {
        self.chunks.snapshot(pos.chunk()).is_some_and(|cells| {
            self.content.0.blocks.is_climbable(cells.get(pos.local()))
        })
    }

    /// Return the owner of the visible selection boxes in the visited cell.
    pub(crate) fn selection_boxes(
        &self,
        pos: BlockPos,
        out: &mut Vec<Aabb>,
    ) -> BlockPos {
        if !self.bounds.border.contains_block(pos) {
            out.push(ShapeBox::FULL.to_aabb(pos));
            return pos;
        }
        let blank = self.blanks.get(pos).and_then(|live| live.progress);
        let content = &self.content.0;
        content.selection_boxes(pos, blank, |at| self.cell(at), out)
    }

    /// List the sides of a target that leaves a part of its bounds empty.
    ///
    /// Whatever consists of one box has none, because it fills its bounds.
    pub(crate) fn sides(&self, pos: BlockPos) -> Vec<VoxelFace> {
        let content = &self.content.0;
        if let Some(live) = self.blanks.get(pos)
            && live.progress.is_some()
        {
            return live.sides(content);
        }
        let def = self.target(pos).and_then(|id| content.blocks.def(id));
        let Some(shape) = def.map(|def| &def.shape) else {
            return Vec::new();
        };
        if !shape.faces().is_empty() {
            return shape.faces().to_vec();
        }
        let boxes: Vec<_> = shape.collision_boxes().collect();
        if boxes.len() == 1 {
            return Vec::new();
        }
        boxes.into_iter().flat_map(ShapeBox::faces).collect()
    }

    /// Movement still collides only with solids and the world border.
    pub fn collision_boxes(&self, pos: BlockPos, out: &mut Vec<Aabb>) {
        if !self.bounds.border.contains_block(pos) {
            out.push(ShapeBox::FULL.to_aabb(pos));
        } else if let Some(cell) = self.cell(pos) {
            self.content.0.blocks.collision_boxes(cell, pos, out);
        }
    }
}

/// Bevy supplies the mirror and both column caches together for each message pass.
#[derive(SystemParam)]
struct ChunkMessages<'w, 's> {
    chunks: ResMut<'w, ClientChunks>,
    blanks: ResMut<'w, Blanks>,
    signs: ResMut<'w, Signs>,
    tended: ResMut<'w, Tended>,
    farms: ResMut<'w, Farms>,
    // Borrow the same negotiated registry used for item prediction.
    content: Res<'w, ClientContent>,
    heights: ResMut<'w, RainHeightmap>,
    rooms: ResMut<'w, ClientRooms>,
    light: ResMut<'w, ClientLight>,
    updates: ResMut<'w, ChunkChanges>,
    // Keep the set allocation across successive streaming frames.
    columns: Local<'s, HashSet<IVec2>>,
    // One snow batch can change hundreds of plants in the same layer.
    tint_layers: Local<'s, HashSet<ChunkPos>>,
    // Release the layer borrow before lighting and roof removals read the mirror.
    visible_edits: Local<'s, Vec<(LocalIndex, BlockId, BlockId)>>,
    climate: ResMut<'w, ClientClimate>,
    events: ResMut<'w, Messages<TerrainEvent>>,
}

impl ClientChunks {
    /// Borrow a shared snapshot without allowing callers to bypass mirror notifications.
    pub fn snapshot(&self, pos: ChunkPos) -> Option<&ChunkCells> {
        self.0.get(&pos)
    }

    /// Recognize a loaded layer of nothing but air.
    pub(crate) fn is_air(&self, pos: ChunkPos) -> bool {
        self.snapshot(pos).is_some_and(|cells| {
            matches!(*cells.storage, ChunkStorage::Uniform(BlockId::AIR))
        })
    }

    /// Include loaded diagonal neighbours without requeuing the owner per cell.
    pub(crate) fn remesh_neighbours(
        &self,
        chunk: ChunkPos,
        index: LocalIndex,
    ) -> impl Iterator<Item = ChunkPos> {
        chunk
            .sampling(index)
            .filter(move |&pos| pos != chunk && self.0.contains_key(&pos))
    }

    /// The server skips damaged layers, so one arrival shows that it sent a column.
    pub(crate) fn started(&self, column: IVec2) -> bool {
        ChunkPos::column_layers(column).any(|pos| self.0.contains_key(&pos))
    }

    /// A missing layer anywhere in the column may conceal a roof.
    pub(crate) fn complete(&self, column: IVec2) -> bool {
        ChunkPos::column_layers(column).all(|pos| self.0.contains_key(&pos))
    }
}

impl ChunkMessages<'_, '_> {
    /// Replay the server's changes in their order, even without a renderer.
    fn apply_messages(mut messages: ChunkMessages<'_, '_>) {
        // Bound retained notifications when there is no presentation consumer.
        messages.updates.dirty.clear();
        messages.updates.retired.clear();
        messages.updates.retint.clear();
        let events: Vec<_> = messages.events.drain().collect();
        for event in events {
            match event {
                TerrainEvent::Climate(grid) => {
                    // Notify presentation without requiring a mesh queue.
                    messages.updates.retint.insert(grid.column);
                    messages.climate.insert(grid);
                },
                TerrainEvent::Data(data) => messages.snapshot(data),
                TerrainEvent::Batch(batch) => {
                    messages.edit_layer(batch.chunk, &batch.changes)
                },
                TerrainEvent::Edit(change) => messages.edit_layer(
                    change.pos.chunk(),
                    &[(change.pos.local(), change.cell)],
                ),
                TerrainEvent::Blank(change) => {
                    messages.blanks.update(change, &messages.content.0);
                },
                TerrainEvent::Sign(SignChanged { pos, text }) => {
                    let blocks = &messages.content.0.blocks;
                    let layer = messages.chunks.snapshot(pos.chunk());
                    let cell = layer.map(|cells| cells.cell(pos.local()));
                    Signs::write(&mut messages.signs, pos, text, cell, blocks);
                },
                TerrainEvent::Tended(PlantTended { pos, hour }) => {
                    // A late notice cannot bring an unloaded layer back.
                    if messages.chunks.0.contains_key(&pos.chunk()) {
                        let layer = messages.tended.0.entry(pos.chunk());
                        layer.or_default().insert(pos.local(), hour);
                    }
                },
                TerrainEvent::Farms(batch) => {
                    if messages.chunks.0.contains_key(&batch.chunk) {
                        let layer = messages.farms.0.entry(batch.chunk);
                        layer.or_default().extend(batch.farms);
                    }
                },
                TerrainEvent::Unload(unload) => messages.unload(unload.0),
                // The edits that clear its cells follow, and `Flakes` shows the rest.
                TerrainEvent::Felled(_) => {},
            }
        }
        messages.refresh_tint_layers();
        // Scan each streamed roof only once, whatever happened to it above.
        for column in messages.columns.drain() {
            let blocks = &messages.content.0.blocks;
            messages.heights.refresh(column, &messages.chunks, blocks);
        }
    }

    /// Scan each changed layer once after all of its edits have settled.
    fn refresh_tint_layers(&mut self) {
        for pos in self.tint_layers.drain() {
            // An inner plant can require a map absent from the visible palette.
            let ids = self.chunks.snapshot(pos).into_iter().flat_map(|cells| {
                cells.storage.palette().iter().chain(cells.inner.values())
            });
            self.climate.track_layer(pos, ids, &self.content.0.blocks);
        }
    }

    /// Install a complete layer after checking that it fits this session.
    fn snapshot(&mut self, data: ChunkData) {
        let ChunkData {
            pos,
            cells,
            blanks,
            signs,
            tended,
            farms,
        } = data;
        let blocks = &self.content.0.blocks;
        if let Err(err) = cells.storage.validate_ids(blocks.len()) {
            tracing::error!("invalid chunk {pos:?}: {err}");
            return;
        }
        // Reject the entire snapshot if a cell cannot hold what it claims to.
        if let Some((index, id)) = cells.inner.iter().find(|&(&index, &id)| {
            usize::from(index.0) >= CELL_COUNT
                || !blocks.encloses(CellState {
                    block: cells.get(index),
                    inner: Some(id),
                })
        }) {
            tracing::error!(
                "invalid chunk {pos:?}: invalid inner block {id:?} at {index:?}"
            );
            return;
        }
        // The origin and every cell must fit in signed block coordinates.
        if !pos.in_world() || pos.checked_origin().is_none() {
            tracing::error!("invalid chunk position {pos:?}");
            return;
        }
        // Column lighting owns all 3x3 seam invalidations, including
        // replacement snapshots. Partial arrivals need no eager remesh.
        let column = pos.0.xz();
        self.blanks.load(pos, &cells, &blanks, &self.content.0);
        Signs::load(&mut self.signs, pos, &cells, signs, blocks);
        self.tended.load(pos, tended);
        self.farms.load(pos, farms);
        self.chunks.0.insert(pos, cells);
        self.rooms.0.load(pos);
        self.tint_layers.insert(pos);
        self.columns.insert(column);
        if self.chunks.complete(column) {
            self.light.queue_column(column);
        }
    }

    /// Apply a layer's ordered cells through its copy-on-write snapshot.
    fn edit_layer(
        &mut self,
        chunk: ChunkPos,
        changes: &[(LocalIndex, CellState)],
    ) {
        // Validate the origin before translating any untrusted local indices.
        if !chunk.in_world() || chunk.checked_origin().is_none() {
            tracing::error!("invalid edit position {chunk:?}");
            return;
        }
        // A late edit cannot create a layer after an unload.
        let Some(cells) = self.chunks.0.get_mut(&chunk) else {
            tracing::debug!("ignored edits in unloaded chunk {chunk:?}");
            return;
        };
        let blocks = &self.content.0.blocks;
        let (mut remesh, mut retint) = (false, false);
        for &(index, cell) in changes {
            if usize::from(index.0) >= CELL_COUNT {
                continue;
            }
            // Invalid entries leave both halves intact without losing other cells.
            let Some(new) = blocks.def(cell.block) else {
                tracing::debug!(
                    "ignored unknown block {:?} in {chunk:?} at {index:?}",
                    cell.block
                );
                continue;
            };
            if !blocks.encloses(cell) {
                tracing::debug!(
                    "ignored invalid cell {cell:?} in {chunk:?} at {index:?}"
                );
                continue;
            }
            let old = cells.set(index, cell);
            remesh |= old != cell;
            if old.occupant() != cell.occupant() {
                self.tended.forget(chunk, index);
                self.farms.forget(chunk, index);
                Signs::forget(&mut self.signs, chunk.block(index));
            }
            retint |= old.inner != cell.inner;
            if old.block != cell.block {
                let was = blocks.def(old.block).expect("validated block");
                retint |= was.art.tint.map(|t| t.colormap)
                    != new.art.tint.map(|t| t.colormap);
                self.visible_edits.push((index, old.block, cell.block));
                self.blanks.edit(chunk.block(index), cell.block, new);
            }
        }
        // Both kinds of edit share a single notification for this layer.
        if remesh {
            self.updates.dirty.insert(chunk);
        }
        if retint {
            self.tint_layers.insert(chunk);
        }
        if self.visible_edits.is_empty() {
            return;
        }
        self.light.record_edits(
            chunk,
            &self.visible_edits,
            &self.chunks,
            &mut self.updates.dirty,
        );
        let edited = self.visible_edits.iter().map(|&(index, ..)| index);
        self.rooms.0.edit(chunk, edited);
        // Keep each changed roof in wire order, including repeated indices.
        self.heights.edit_layer(
            chunk,
            self.visible_edits
                .drain(..)
                .map(|(index, _, block)| (index, block)),
            &self.chunks,
            blocks,
        );
    }

    /// Forget a column with everything derived from it.
    fn unload(&mut self, column: IVec2) {
        if self.chunks.complete(column) {
            self.light.unload_column(column);
        }
        for pos in ChunkPos::column_layers(column) {
            self.chunks.0.remove(&pos);
            self.blanks.unload(pos);
            Signs::unload(&mut self.signs, pos);
            self.tended.0.remove(&pos);
            self.farms.0.remove(&pos);
            self.tint_layers.insert(pos);
            self.updates.retired.insert(pos);
        }
        self.heights.unload(column);
        self.rooms.0.unload(column);
        // A column that returns brings its own grid.
        self.climate.remove(column);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{render::MeshQueue, tests::Harness};
    use bevy::{ecs::system::SystemState, math::DVec3};
    use std::{collections::BTreeMap, sync::Arc};
    use voxelith_core::{ChunkStorage, RenderLayer};
    use voxelith_protocol::{BlockBatch, ColumnUnload};

    impl Harness {
        /// Include an upper half without its partner to exercise partial registries.
        pub(crate) fn vegetation() -> Self {
            Self::bundled(Some(vec![
                "core:air".into(),
                "base:snow-layer-1".into(),
                "base:grass-medium".into(),
                "base:cobblestone".into(),
                "base:grass-double-upper".into(),
            ]))
        }
    }

    /// Late plant edits must never create a layer without a snapshot.
    #[test]
    fn buried_edits_require_a_snapshot() {
        // Exercise the actual event path before any layer has arrived.
        let Harness(mut app, _peer) = Harness::vegetation();
        let chunk = ChunkPos(IVec3::NEG_X);
        app.world_mut()
            .write_message(TerrainEvent::Batch(BlockBatch {
                chunk,
                changes: vec![(
                    LocalIndex(0),
                    CellState {
                        block: BlockId(1),
                        inner: Some(BlockId(2)),
                    },
                )],
            }));
        app.update();
        let chunks = app.world().resource::<ClientChunks>();
        assert!(chunks.snapshot(chunk).is_none());
    }

    /// Adding or removing only a plant must update its layer without changing light.
    #[test]
    fn batch_updates_client_buried() {
        let mut mirror = Harness::vegetation();
        let chunk = ChunkPos(IVec3::NEG_X);
        let index = LocalIndex::new(3, 4, 5);
        let (snow, grass) = (BlockId(1), BlockId(2));
        mirror.block(chunk, snow);
        mirror.send_climate(chunk.0.xz());
        mirror.settle();
        let world = mirror.0.world();
        let before = world.resource::<ClientChunks>().0[&chunk].clone();
        let light = Arc::clone(
            world.resource::<ClientLight>().levels.chunk(chunk).unwrap(),
        );
        for inner in [Some(grass), None] {
            let cell = CellState { block: snow, inner };
            mirror.0.world_mut().write_message(TerrainEvent::Batch(
                BlockBatch {
                    chunk,
                    changes: vec![(index, cell)],
                },
            ));
            mirror.0.update();
            assert_eq!(
                mirror.0.world().resource::<MeshQueue>().job(chunk),
                Some((1, true))
            );
            mirror.settle();
            let world = mirror.0.world();
            let cells = &world.resource::<ClientChunks>().0[&chunk];
            assert_eq!(cells.cell(index), cell);
            assert!(Arc::ptr_eq(&before.storage, &cells.storage));
            let layers = world.resource::<MeshQueue>().layers(chunk);
            assert_eq!(
                layers[RenderLayer::Foliage as usize].is_some(),
                inner.is_some()
            );
            assert!(layers[RenderLayer::Opaque as usize].is_some());
            if inner.is_some() {
                // The column's only grass lives outside the visible palette.
                assert_ne!(mirror.leaf_color(chunk), [1.; 4]);
            }
            assert!(Arc::ptr_eq(
                &light,
                world.resource::<ClientLight>().levels.chunk(chunk).unwrap()
            ));
        }
    }

    /// Even rewriting the same snow must remove the buried plant from the next mesh.
    #[test]
    fn edit_clears_client_buried() {
        let mut mirror = Harness::vegetation();
        let pos = BlockPos(IVec3::new(3, 4, 5));
        let chunk = pos.chunk();
        let (snow, grass) = (BlockId(1), BlockId(2));
        // Compare two real lighting jobs that differ only in their buried plant table.
        mirror.block(chunk, snow);
        mirror.send_climate(chunk.0.xz());
        mirror.settle();
        let world = mirror.0.world();
        let bare = Arc::clone(
            world.resource::<ClientLight>().levels.chunk(chunk).unwrap(),
        );
        let mut cells = world.resource::<ClientChunks>().0[&chunk].clone();
        cells.inner = BTreeMap::from([(pos.local(), grass)]).into();
        mirror
            .0
            .world_mut()
            .write_message(Harness::layer(chunk, cells.clone()));
        mirror.settle();
        assert_ne!(mirror.leaf_color(chunk), [1.; 4]);
        let world = mirror.0.world_mut();
        assert_eq!(
            world.resource::<ClientLight>().levels.chunk(chunk),
            Some(&bare)
        );
        assert!(Arc::ptr_eq(
            &cells.inner,
            &world.resource::<ClientChunks>().0[&chunk].inner
        ));
        // The visible tips do not add another target above the thin snow layer.
        let mut state = SystemState::<TerrainQuery<'_>>::new(world);
        let terrain = state.get(world).unwrap();
        let mut boxes = Vec::new();
        terrain.selection_boxes(pos, &mut boxes);
        assert_eq!(
            boxes,
            [ShapeBox {
                min: [0; 3],
                max: [16, 2, 16]
            }
            .to_aabb(pos)]
        );

        world.write_message(Harness::edit(pos, snow));
        mirror.0.update();
        assert_eq!(
            mirror.0.world().resource::<MeshQueue>().job(chunk),
            Some((1, true))
        );
        mirror.settle();
        let world = mirror.0.world();
        let edited = &world.resource::<ClientChunks>().0[&chunk];
        assert_eq!(edited.cell(pos.local()), snow.into());
        assert!(
            world.resource::<MeshQueue>().layers(chunk)
                [RenderLayer::Foliage as usize]
                .is_none()
        );
        assert_eq!(cells.inner.get(&pos.local()), Some(&grass));
    }

    /// Placement clears one buried plant. Unloading drops the rest.
    #[test]
    fn placement_and_unload_retire_client_buried() {
        let Harness(mut app, _peer) = Harness::vegetation();
        let chunk = ChunkPos(IVec3::ZERO);
        let (first, other) = (LocalIndex(1), LocalIndex(2));
        let (snow, grass) = (BlockId(1), BlockId(2));
        let buried = CellState {
            block: snow,
            inner: Some(grass),
        };
        let bury = || {
            TerrainEvent::Batch(BlockBatch {
                chunk,
                changes: vec![(first, buried), (other, buried)],
            })
        };
        let world = app.world_mut();
        world
            .write_message(Harness::layer(chunk, ChunkStorage::Uniform(grass)));
        // One batch changes both visible blocks, then placement clears the first plant.
        world.write_message(bury());
        world.write_message(Harness::edit(chunk.block(first), BlockId(3)));
        app.update();
        let cells = &app.world().resource::<ClientChunks>().0[&chunk];
        assert_eq!(
            [cells.cell(first), cells.cell(other)],
            [BlockId(3).into(), buried]
        );

        app.world_mut()
            .write_message(TerrainEvent::Unload(ColumnUnload(IVec2::ZERO)));
        // A late write cannot recreate a layer that has already left the mirror.
        app.world_mut().write_message(bury());
        app.update();
        let chunks = app.world().resource::<ClientChunks>();
        assert!(chunks.snapshot(chunk).is_none());
    }

    /// Unknown IDs, solid blocks and unpaired uppers cannot be hidden under snow.
    #[test]
    fn invalid_buried_id_preserves_visible_block() {
        let mut mirror = Harness::vegetation();
        let chunk = ChunkPos(IVec3::ZERO);
        let index = LocalIndex::new(3, 4, 5);
        let (snow, stone, upper) = (BlockId(1), BlockId(3), BlockId(4));
        mirror.block(chunk, stone);
        mirror.settle();
        for id in [BlockId(u16::MAX), stone, upper] {
            let invalid = CellState {
                block: snow,
                inner: Some(id),
            };
            let mut cells =
                ChunkCells::from(ChunkStorage::Uniform(BlockId::AIR));
            cells.set(index, invalid);
            for event in [
                Harness::layer(chunk, cells),
                TerrainEvent::Batch(BlockBatch {
                    chunk,
                    changes: vec![(index, invalid)],
                }),
            ] {
                mirror.0.world_mut().write_message(event);
                mirror.0.update();
                let world = mirror.0.world();
                assert_eq!(
                    world.resource::<ClientChunks>().0[&chunk].cell(index),
                    stone.into()
                );
                assert!(world.resource::<MeshQueue>().idle());
            }
        }
    }

    /// Freezing below a pad must update its real mesh, outline and target across a seam.
    #[test]
    fn floating_pad_tracks_freeze_and_thaw_across_layers() {
        use voxelith_core::{Face, Ray, RayHit};
        let mut mirror = Harness::bundled(Some(vec![
            "core:air".into(),
            "base:water-fresh".into(),
            "base:lake-ice".into(),
            "base:lily-pad".into(),
        ]));
        let pad = BlockPos(IVec3::new(3, 32, 5));
        let lake = BlockPos(pad.0 - IVec3::Y);
        mirror.block(pad.chunk(), BlockId::AIR);
        mirror
            .0
            .world_mut()
            .write_message(Harness::edit(pad, BlockId(3)));
        for (support, bottom) in [(1, -0.125), (2, 0.), (1, -0.125)] {
            // Only the water layer changes after the first frame.
            mirror.0.world_mut().write_message(TerrainEvent::Batch(
                BlockBatch {
                    chunk: lake.chunk(),
                    changes: vec![(lake.local(), BlockId(support).into())],
                },
            ));
            mirror.settle();
            let mesh = mirror.chunk_mesh(pad.chunk(), RenderLayer::Foliage);
            // The pad lies closely above its support, inside its outline.
            let vertices = crate::render::Terrain::unpack(mesh).positions;
            let lowest = vertices.iter().map(|v| f64::from(v[1]));
            let lowest = lowest.reduce(f64::min).unwrap();
            assert!((bottom..bottom + 1. / 16.).contains(&lowest), "{lowest}");

            let world = mirror.0.world_mut();
            let mut state = SystemState::<TerrainQuery<'_>>::new(world);
            let terrain = state.get(world).unwrap();
            let mut boxes = Vec::new();
            terrain.selection_boxes(pad, &mut boxes);
            // The outline follows the shifted pad inside its own column.
            let base = pad.0.as_dvec3() + DVec3::Y * bottom;
            let shape =
                &terrain.content.0.blocks.def(BlockId(3)).unwrap().shape;
            let outline = shape
                .selection_aabbs(pad)
                .map(|bounds| bounds.translated(DVec3::Y * bottom));
            assert!(outline.eq(boxes.iter().copied()));
            assert_eq!(boxes[0].max.y, base.y + 1. / 16.);
            // A grazing ray visits the water cell without crossing the pad's storage cell.
            for (offset, dir, face) in [
                (DVec3::new(-0.5, 1. / 32., 0.5), DVec3::X, Face::West),
                (DVec3::new(0.5, 0.5, 0.5), DVec3::NEG_Y, Face::Up),
                (DVec3::new(0.5, -0.5, 0.5), DVec3::Y, Face::Down),
            ] {
                let hit = Ray {
                    origin: base + offset,
                    dir,
                    max_dist: 0.75,
                }
                .cast(|pos, out| terrain.selection_boxes(pos, out));
                assert_eq!(hit, Some(RayHit { pos: pad, face }));
            }
        }
    }

    /// Pick the shifted grass and see the solid block through both gaps around it.
    #[test]
    fn selection_box_follows_plant_offset() {
        let mut mirror = Harness::vegetation();
        // At this negative world column the grass moves right, exposing x = 0.2.
        let pos = BlockPos(IVec3::new(-29, 4, 5));
        let behind = BlockPos(pos.0 + IVec3::Z);
        let grass = BlockId(2);
        mirror.block(pos.chunk(), grass);
        mirror
            .0
            .world_mut()
            .write_message(Harness::edit(behind, BlockId(3)));
        mirror.0.update();
        let world = mirror.0.world_mut();
        let mut state = SystemState::<TerrainQuery<'_>>::new(world);
        let terrain = state.get(world).unwrap();
        // The unclipped selection box reaches x = 1.025 and z = 1.125.
        // Starting inside that overhang must still hit the owner on entry.
        let origin = pos.0.as_dvec3();
        let from_overhang = voxelith_core::Ray {
            origin: origin + DVec3::new(1.01, 0.5, 0.5),
            dir: DVec3::NEG_X,
            max_dist: 1.,
        };
        let pick = |cell, out: &mut Vec<_>| terrain.selection_boxes(cell, out);
        assert_eq!(
            from_overhang.cast(pick),
            Some(voxelith_core::RayHit {
                pos,
                face: voxelith_core::Face::East
            })
        );
        // A ray staying in the neighbouring cell does not intersect the outline.
        assert!(
            voxelith_core::Ray {
                origin: origin + DVec3::new(1.01, 1., 0.5),
                dir: DVec3::NEG_Y,
                max_dist: 1.,
            }
            .cast(pick)
            .is_none()
        );
        let mut boxes = Vec::new();
        terrain.selection_boxes(pos, &mut boxes);
        assert_eq!(
            boxes,
            [Aabb {
                min: origin + DVec3::new(0.275, 0., 0.375),
                max: origin + DVec3::new(1., 0.8125, 1.),
            }]
        );
        for (x, y, expected) in
            [(0.5, 0.9, behind), (0.2, 0.5, behind), (0.5, 0.5, pos)]
        {
            let hit = voxelith_core::Ray {
                origin: pos.0.as_dvec3() + DVec3::new(x, y, -1.),
                dir: DVec3::Z,
                max_dist: 3.,
            }
            .cast(|cell, out| terrain.selection_boxes(cell, out));
            assert_eq!(hit.map(|h| h.pos), Some(expected));
        }
    }

    /// Wait for the server cap and never echo it or unrelated preference changes.
    #[test]
    fn view_distance_change_sends_and_confirmation_updates_bounds() {
        use crate::Settings;
        use voxelith_protocol::ViewDistance;
        let Harness(mut app, _peer) = Harness::new();
        app.update();
        assert!(app.world().resource::<Messages<ViewDistance>>().is_empty());
        app.world_mut().resource_mut::<Settings>().view_distance = 14;
        app.update();
        let world = app.world_mut();
        assert_eq!(
            world
                .resource_mut::<Messages<ViewDistance>>()
                .drain()
                .collect::<Vec<_>>(),
            [ViewDistance(14)]
        );
        assert_eq!(world.resource::<WorldBounds>().view_radius, 1);
        world.write_message(ViewDistanceConfirmed(7));
        world.write_message(ViewDistanceConfirmed(10));
        world.resource_mut::<Settings>().fullscreen = true;
        app.update();
        assert_eq!(app.world().resource::<WorldBounds>().view_radius, 10);
        assert_eq!(app.world().resource::<Settings>().view_distance, 14);
        assert!(app.world().resource::<Messages<ViewDistance>>().is_empty());
    }

    /// A client that is several server ticks behind must still end in the same state.
    #[test]
    fn late_events_apply_in_server_order() {
        let Harness(mut app, _peer) = Harness::new();
        app.update();
        let column = IVec2::new(1, 0);
        let cell = ChunkPos(IVec3::new(1, 0, 0)).origin();
        let grid =
            || TerrainEvent::Climate(Harness::climate_of(column, 0, 0, 0));
        let data = |block| {
            ChunkPos::column_layers(column).map(move |pos| {
                Harness::layer(pos, ChunkStorage::Uniform(block))
            })
        };
        let unload = || TerrainEvent::Unload(ColumnUnload(column));
        let edit = |block| Harness::edit(cell, BlockId(block));
        let batch = |block| {
            TerrainEvent::Batch(BlockBatch {
                chunk: cell.chunk(),
                changes: vec![(cell.local(), BlockId(block).into())],
            })
        };
        // Compare the outcome with the block and rain height a slow client must see.
        let mut check = |events: Vec<TerrainEvent>, expected, height| {
            app.world_mut().write_message_batch(events);
            app.update();
            let world = app.world();
            let chunks = world.resource::<ClientChunks>();
            let found = chunks.0.get(&cell.chunk());
            assert_eq!(found.map(|c| c.get(cell.local()).0), expected);
            assert_eq!(chunks.complete(column), expected.is_some());
            assert_eq!(
                world.resource::<RainHeightmap>().height(cell.0.x, cell.0.z),
                height
            );
            assert_eq!(
                world
                    .resource::<ClientClimate>()
                    .annual_rainfall(cell.0.xz())
                    .is_some(),
                expected.is_some()
            );
        };
        let resent = || {
            std::iter::once(grid())
                .chain(data(BlockId::AIR))
                .collect::<Vec<_>>()
        };
        let top = voxelith_core::WORLD_HEIGHT - 1;
        // An old edit must not survive in a newer snapshot.
        let mut events = resent();
        events.push(edit(1));
        events.push(unload());
        events.extend(resent());
        check(events, Some(0), Some(-1));
        // A chunk that left and returned must stay, with its later edits.
        let mut events = vec![unload(), grid()];
        events.extend(data(BlockId(1)));
        events.push(edit(0));
        check(events, Some(0), Some(top));
        // Both kinds of edits follow their own order.
        check(vec![edit(1), batch(0)], Some(0), Some(top));
        check(vec![batch(0), edit(1)], Some(1), Some(top));
        let mut events = resent();
        events.push(unload());
        check(events, None, None);
    }

    /// Exercise the real message, climate and light schedule without any render resources.
    #[test]
    fn mirror_tracks_changes_without_rendering() {
        // Deliberately omit the handshake and all presentation resources.
        let registry = Harness::layers();
        let welcome = Harness::welcome(&registry);
        // Mirror-only sessions also read the negotiated block table from ClientContent.
        let content = Harness::layer_content()
            .reordered(&welcome.block_codes, &welcome.item_codes)
            .unwrap();
        let mut mirror = Harness::base();
        mirror
            .0
            // The isolated mirror bypasses normal session resource initialization.
            .init_resource::<ClientChunks>()
            .init_resource::<Blanks>()
            .init_resource::<Signs>()
            .init_resource::<Tended>()
            .init_resource::<Farms>()
            .init_resource::<ChunkChanges>()
            .init_resource::<RainHeightmap>()
            .init_resource::<ClientRooms>()
            .init_resource::<crate::LocalWeather>()
            .insert_state(ClientState::Playing)
            .insert_resource(crate::climate::ClientClock::from(&welcome))
            .insert_resource(ClientClimate::from(&welcome))
            .insert_resource(crate::player::Motion::from(welcome.pose))
            .insert_resource(ClientContent(content))
            .add_message::<voxelith_protocol::TimeSync>()
            .add_message::<TerrainEvent>()
            .add_plugins((ChunkPlugin, crate::climate::ClimatePlugin));
        let pos = ChunkPos(IVec3::ZERO);
        mirror.block(pos, BlockId(1));
        mirror.send_climate(IVec2::ZERO);
        mirror.0.update();
        let world = mirror.0.world();
        assert!(!world.contains_resource::<MeshQueue>());
        let changes = world.resource::<ChunkChanges>();
        assert!(changes.retint.contains(&IVec2::ZERO));
        mirror.light(IVec2::ZERO);
        let changes = mirror.0.world().resource::<ChunkChanges>();
        assert!(changes.dirty.contains(&pos));

        mirror.0.world_mut().write_message(TerrainEvent::Unload(
            voxelith_protocol::ColumnUnload(IVec2::ZERO),
        ));
        mirror.0.update();
        let world = mirror.0.world();
        assert!(!world.resource::<ClientChunks>().0.contains_key(&pos));
        let changes = world.resource::<ChunkChanges>();
        assert!(changes.retired.contains(&pos));
        assert!(changes.retint.is_empty());
    }

    /// A batch queues its own mesh once and adds only sampled neighbours here.
    #[test]
    fn remesh_targets_for_border_edit() {
        let mut chunks = ClientChunks::default();
        let own = ChunkPos(IVec3::ZERO);
        let west = ChunkPos(IVec3::NEG_X);
        for pos in [own, west, ChunkPos(IVec3::new(-1, 0, 1))] {
            chunks
                .0
                .insert(pos, ChunkStorage::Uniform(BlockId::AIR).into());
        }
        assert_eq!(
            chunks
                .remesh_neighbours(own, LocalIndex::new(0, 5, 31))
                .collect::<Vec<_>>(),
            [west, ChunkPos(IVec3::new(-1, 0, 1))]
        );
        assert!(
            chunks
                .remesh_neighbours(own, LocalIndex::new(1, 5, 1))
                .next()
                .is_none()
        );
    }

    /// Loose resources and forage must be selectable through air without blocking movement.
    #[test]
    fn loose_items_are_selectable_without_collision() {
        // Sample the gaps between stones and twigs and the cap's cut-away corner.
        for (code, parts, replaceable, gap) in [
            ("base:loose-stones", 8, true, Some([6.5, 6.5])),
            ("base:loose-sticks", 7, true, Some([6.5, 6.5])),
            ("base:berry-bush-blueberry-ripe", 1, false, None),
            ("base:berry-bush-blueberry", 1, false, None),
            ("base:mushroom-bolete", 8, false, Some([3.5, 3.5])),
            ("base:water-fresh", 0, false, None),
        ] {
            let mut session =
                Harness::bundled(Some(vec!["core:air".into(), code.into()]));
            session.block(ChunkPos(IVec3::ZERO), BlockId(1));
            session.0.update();
            let world = session.0.world_mut();
            let mut state = SystemState::<TerrainQuery<'_>>::new(world);
            let terrain = state.get(world).unwrap();
            let pos = BlockPos(IVec3::new(3, 4, 5));
            let mut boxes = Vec::new();
            terrain.collision_boxes(pos, &mut boxes);
            assert!(boxes.is_empty(), "{code}");
            // Only the loose resources permit placement directly in the hit cell.
            assert_eq!(terrain.replaceable(pos), replaceable, "{code}");
            terrain.selection_boxes(pos, &mut boxes);
            assert_eq!(boxes.len(), parts, "{code}");
            let pick = |x, z| {
                voxelith_core::Ray {
                    origin: pos.0.as_dvec3() + DVec3::new(x / 16., 2., z / 16.),
                    dir: DVec3::NEG_Y,
                    max_dist: 3.,
                }
                .cast(|cell, out| terrain.selection_boxes(cell, out))
                .map(|hit| hit.pos)
            };
            // This ray crosses a twig, a stone and the stepped cap in their own cells.
            assert_eq!(pick(4.5, 10.5), (parts > 0).then_some(pos), "{code}");
            if let Some([x, z]) = gap {
                assert_eq!(pick(x, z), None, "{code}");
            }
        }
    }

    /// Aiming and walking see what stands in water, while swimming sees the water.
    #[test]
    fn queries_look_into_water() {
        use bevy::{ecs::system::SystemState, time::TimeUpdateStrategy};
        let mut session = Harness::bundled(None);
        let content = &session.0.world().resource::<ClientContent>().0;
        let id = |code: &str| content.blocks.id(code).unwrap();
        let water = id("base:water-fresh");
        let [slab, reed] = ["base:slab-planks", "base:reed-lower"].map(id);
        let chunk = ChunkPos(IVec3::ZERO);
        session.block(chunk, water);
        let pos = BlockPos(IVec3::new(16, 10, 16));
        let around = |inner| CellState {
            block: water,
            inner,
        };
        // The last pair is impossible, so it must leave the reed alone.
        for (sent, inner, replaceable, solids) in [
            (None, None, false, 0),
            (Some(slab), Some(slab), false, 1),
            (Some(reed), Some(reed), true, 0),
            (Some(water), Some(reed), true, 0),
        ] {
            let world = session.0.world_mut();
            world.write_message(Harness::edit(pos, around(sent)));
            session.0.update();
            let world = session.0.world_mut();
            let mut state = SystemState::<TerrainQuery<'_>>::new(world);
            let terrain = state.get(world).unwrap();
            assert_eq!(terrain.cell(pos), Some(around(inner)));
            assert_eq!(terrain.target(pos), inner.or(Some(water)));
            assert_eq!(terrain.replaceable(pos), replaceable);
            assert!(terrain.fluid(pos), "the cell stays wet");
            let mut boxes = Vec::new();
            terrain.collision_boxes(pos, &mut boxes);
            assert_eq!(boxes.len(), solids);
            // The ray starts in the water and passes everything but the inner block.
            let hit = voxelith_core::Ray {
                origin: pos.0.as_dvec3() + DVec3::new(0.5, 4., 0.5),
                dir: DVec3::NEG_Y,
                max_dist: 6.,
            }
            .cast(|cell, out| terrain.selection_boxes(cell, out));
            assert_eq!(hit.map(|hit| hit.pos), inner.map(|_| pos));
        }
        let world = session.0.world_mut();
        world.write_message(TerrainEvent::Batch(BlockBatch {
            chunk,
            changes: vec![(pos.local(), around(Some(slab)))],
        }));
        let mut motion = world.resource_mut::<crate::Motion>();
        motion.pose.position = pos.0.as_dvec3() + DVec3::new(0.5, 1.2, 0.5);
        session
            .0
            .insert_resource(TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(50),
            ));
        for _ in 0..40 {
            session.0.update();
        }
        // The feet sink through the water onto the slab at half the height of its cell.
        let feet = session.0.world().resource::<crate::Motion>().pose.position;
        assert!((feet.y - 10.5).abs() < 1e-6, "{feet}");
    }

    /// Keep the outline on the four logs, whether or not flames rise from them.
    #[test]
    fn pit_selection_ignores_flames() {
        let mut session = Harness::bundled(Some(vec![
            "core:air".into(),
            "base:fire-pit".into(),
            "base:fire-pit-lit".into(),
        ]));
        let pos = BlockPos(IVec3::new(3, 4, 5));
        let [unlit, lit] = [BlockId(1), BlockId(2)].map(|id| {
            session.block(ChunkPos(IVec3::ZERO), id);
            session.0.update();
            let world = session.0.world_mut();
            let mut state = SystemState::<TerrainQuery<'_>>::new(world);
            let terrain = state.get(world).unwrap();
            let mut boxes = Vec::new();
            terrain.selection_boxes(pos, &mut boxes);
            boxes
        });
        assert_eq!(lit, unlit);
        assert_eq!(lit.len(), 4);
        let top = lit.iter().map(|b| b.max.y).fold(0., f64::max);
        assert_eq!(top, f64::from(pos.0.y) + 7. / 16.);
    }

    /// Shoot through the flames above the logs and then at the upper row of logs.
    #[test]
    fn ray_passes_through_flames_but_hits_logs() {
        let mut session = Harness::bundled(Some(vec![
            "core:air".into(),
            "base:fire-pit-lit".into(),
        ]));
        session.block(ChunkPos(IVec3::ZERO), BlockId(1));
        session.0.update();
        let world = session.0.world_mut();
        let mut state = SystemState::<TerrainQuery<'_>>::new(world);
        let terrain = state.get(world).unwrap();
        let pos = BlockPos(IVec3::new(3, 4, 5));
        for (height, expected) in [(0.75, None), (0.375, Some(pos))] {
            let hit = voxelith_core::Ray {
                origin: pos.0.as_dvec3() + DVec3::new(0.5, height, -1.),
                dir: DVec3::Z,
                max_dist: 3.,
            }
            .cast(|cell, out| terrain.selection_boxes(cell, out));
            assert_eq!(hit.map(|h| h.pos), expected);
        }
    }

    /// Ray queries must still supply full wall boxes beyond unloaded cells.
    #[test]
    fn ray_stops_outside_border() {
        let Harness(mut app, _peer) = Harness::new();
        app.insert_resource(WorldBounds {
            view_radius: 1,
            border: voxelith_core::WorldBorder(10),
        });
        let world = app.world_mut();
        let mut state = SystemState::<TerrainQuery<'_>>::new(world);
        let terrain = state.get(world).unwrap();
        for (dir, cell) in [(DVec3::X, 10), (DVec3::NEG_Z, 11)] {
            let ray = voxelith_core::Ray {
                origin: DVec3::splat(0.5) + dir * 8.,
                dir,
                max_dist: 4.,
            };
            let hit = ray
                .cast(|pos, out| terrain.selection_boxes(pos, out))
                .unwrap();
            assert_eq!(hit.pos.0, dir.as_ivec3() * cell);
        }
    }

    /// A single batch updates both cells but advances geometry only once.
    #[test]
    fn block_batch_applies_and_remeshes_once() {
        // Only a previously lit column can submit an edit revision.
        let mut mirror = Harness::new();
        let chunk = ChunkPos(IVec3::NEG_X);
        mirror.block(chunk, BlockId::AIR);
        mirror.settle();
        let Harness(mut app, _peer) = mirror;
        let a = LocalIndex::new(1, 2, 3);
        let b = LocalIndex::new(2, 2, 3);
        let world = app.world_mut();
        world.write_message(TerrainEvent::Batch(
            voxelith_protocol::BlockBatch {
                chunk,
                // An out-of-range local index must not spill into the next layer.
                changes: vec![
                    (a, BlockId(1).into()),
                    (LocalIndex(u16::MAX), BlockId(1).into()),
                    (b, BlockId(3).into()),
                ],
            },
        ));
        app.update();
        let storage = &app.world().resource::<ClientChunks>().0[&chunk];
        assert_eq!((storage.get(a), storage.get(b)), (BlockId(1), BlockId(3)));
        assert_eq!(
            app.world().resource::<MeshQueue>().job(chunk).unwrap().0,
            1
        );
    }

    /// Mixed batches must preserve valid writes, repeated indices and both roofs.
    #[test]
    fn mixed_batch_keeps_cell_order_and_ignores_only_invalid_entries() {
        let mut mirror = Harness::vegetation();
        let chunk = ChunkPos(IVec3::NEG_X);
        let (snow, grass, stone) = (BlockId(1), BlockId(2), BlockId(3));
        let low = LocalIndex::new(3, 4, 5);
        let high = LocalIndex::new(3, 8, 5);
        let next = LocalIndex::new(4, 9, 5);
        mirror.block(chunk, stone);
        mirror.send_climate(chunk.0.xz());
        mirror.settle();
        let world = mirror.0.world();
        let before = world.resource::<ClientChunks>().0[&chunk].clone();
        let buried = CellState {
            block: snow,
            inner: Some(grass),
        };
        mirror
            .0
            .world_mut()
            .write_message(TerrainEvent::Batch(BlockBatch {
                chunk,
                changes: vec![
                    (high, grass.into()),
                    (next, buried),
                    (
                        low,
                        CellState {
                            block: snow,
                            inner: Some(stone),
                        },
                    ),
                    (high, BlockId::AIR.into()),
                    (next, BlockId(u16::MAX).into()),
                ],
            }));
        mirror.0.update();
        let world = mirror.0.world();
        let updated = world.resource::<ClientChunks>().snapshot(chunk).unwrap();
        assert_eq!(
            [low, high, next].map(|index| updated.cell(index)),
            [stone.into(), BlockId::AIR.into(), buried]
        );
        assert_eq!(before.get(next), BlockId::AIR);
        let heights = world.resource::<RainHeightmap>();
        assert_eq!(
            [heights.height(-29, 5), heights.height(-28, 5)],
            [Some(4), Some(9)]
        );
        assert_eq!(world.resource::<MeshQueue>().job(chunk), Some((1, true)));
        mirror.settle();
        assert_ne!(mirror.leaf_color(chunk), [1.; 4]);
    }

    /// Bad snapshots and unknown edits must not reach the mesher or replace good data.
    #[test]
    fn invalid_messages_leave_the_mirror_intact() {
        let Harness(mut app, _peer) = Harness::new();
        let pos = ChunkPos(IVec3::ZERO);
        let world = app.world_mut();
        world
            .resource_mut::<ClientChunks>()
            .0
            .insert(pos, ChunkStorage::Uniform(BlockId::AIR).into());
        // Structural corruption is rejected by serde before this system runs.
        world.write_message(Harness::layer(
            pos,
            ChunkStorage::Uniform(BlockId(999)),
        ));
        world.write_message(Harness::edit(pos.origin(), BlockId(999)));
        world.write_message(Harness::edit(
            ChunkPos(IVec3::X).origin(),
            BlockId(1),
        ));
        app.update();
        let chunks = app.world().resource::<ClientChunks>();
        assert_eq!(chunks.0.len(), 1);
        assert_eq!(chunks.0[&pos], ChunkStorage::Uniform(BlockId::AIR).into());
        assert!(app.world().resource::<MeshQueue>().idle());
    }

    /// Reports about farmland follow its layer, and end with the soil.
    #[test]
    fn farm_reports_follow_the_soil() {
        use voxelith_core::FarmStall;
        use voxelith_protocol::FarmBatch;
        let mut mirror = Harness::bundled(None);
        let pos = BlockPos(IVec3::new(3, 4, 5));
        let (chunk, index) = (pos.chunk(), pos.local());
        let send = |mirror: &mut Harness, event| {
            mirror.0.world_mut().write_message(event);
            mirror.0.update();
            let farms = mirror.0.world().resource::<Farms>();
            (farms.at(pos), farms.0.len())
        };
        let view = |moisture| {
            FarmView::builder()
                .moisture(moisture)
                .stall(Some(FarmStall::Dry))
                .nutrients([50; 3])
                .build()
        };
        let report = |moisture| {
            TerrainEvent::Farms(FarmBatch {
                chunk,
                farms: vec![(index, view(moisture))],
            })
        };
        // A late report cannot bring an unloaded layer back.
        assert_eq!(send(&mut mirror, report(5)), (None, 0));
        mirror.block(chunk, BlockId::AIR);
        assert_eq!(send(&mut mirror, report(5)), (Some(view(5)), 1));
        assert_eq!(send(&mut mirror, report(4)), (Some(view(4)), 1));
        let edit = Harness::edit(pos, BlockId(1));
        assert_eq!(send(&mut mirror, edit), (None, 0));
        send(&mut mirror, report(3));
        let unload = TerrainEvent::Unload(ColumnUnload(chunk.0.xz()));
        assert_eq!(send(&mut mirror, unload), (None, 0));
    }
}
