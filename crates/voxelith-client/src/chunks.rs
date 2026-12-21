use std::sync::Arc;

use crate::session::SessionResources;
use bevy::{
    ecs::system::SystemParam,
    platform::collections::{HashMap, HashSet},
    prelude::*,
};
use bevy_replicon::prelude::ClientState as ConnectionState;
use voxelith_core::{
    Aabb, BlockId, BlockPos, ChunkPos, ChunkStorage, ShapeBox,
};
use voxelith_protocol::{
    BlockBatch, BlockChanged, ChunkData, TerrainEvent, ViewDistance,
    ViewDistanceConfirmed,
};

use crate::{
    ClientContent, ClientSet, ClientState, Settings, climate::ClientClimate,
    light::ClientLight, weather::RainHeightmap,
};

/// Own the simulation mirror independently of GPU assets and mesh scheduling.
pub(crate) struct ChunkPlugin;

impl Plugin for ChunkPlugin {
    /// Apply authoritative data before climate sampling and finish lighting before publication.
    fn build(&self, app: &mut App) {
        // Session entry owns the mirror, but lighting requires negotiated block IDs.
        // Negotiate view changes alongside incoming column updates.
        app.session_resource::<ClientChunks>()
            .session_resource::<ChunkChanges>()
            .session_resource::<RainHeightmap>()
            .session_resource::<RequestedView>()
            .session_cleanup::<ClientLight>()
            .session_cleanup::<WorldBounds>()
            .add_systems(
                Update,
                (RequestedView::send, WorldBounds::confirm)
                    .in_set(crate::ClientSet::Mirror)
                    .run_if(in_state(ClientState::Playing))
                    .run_if(in_state(ConnectionState::Connected)),
            )
            .add_systems(OnEnter(ClientState::Playing), ClientLight::install)
            .add_systems(
                Update,
                (
                    ChunkMessages::apply_messages.in_set(ClientSet::Mirror),
                    // The mirror can advance independently of a transport or menu.
                    ClientLight::update.in_set(ClientSet::Present),
                )
                    .run_if(in_state(ClientState::Playing)),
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
pub struct ClientChunks(pub(crate) HashMap<ChunkPos, Arc<ChunkStorage>>);

/// Bevy resource wrapping the server's continuous horizontal walls, independent of loaded terrain.
#[derive(Resource)]
pub struct WorldBounds {
    // Fog ends at the server-approved distance even when it capped the request.
    pub view_radius: u32,
    pub border: voxelith_core::WorldBorder,
}

impl WorldBounds {
    /// List the columns that the server streams around a center, as it clips them.
    pub(crate) fn columns(&self, center: IVec2) -> impl Iterator<Item = IVec2> {
        let extent = |axis| self.border.interest_extent(axis, self.view_radius);
        let rows = extent(center.y);
        extent(center.x)
            .flat_map(move |x| rows.clone().map(move |z| IVec2::new(x, z)))
    }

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
}

impl TerrainQuery<'_> {
    /// Resolve the negotiated ID once before querying fluid or collision data.
    // Mining must restart if a different block occupies the same cell.
    pub(crate) fn block(&self, pos: BlockPos) -> Option<BlockId> {
        let storage = self.chunks.snapshot(pos.chunk())?;
        Some(storage.get(pos.local()))
    }

    /// Replace snow or loose resources in the targeted cell.
    pub fn replaceable(&self, pos: BlockPos) -> bool {
        self.block(pos)
            .and_then(|id| self.content.0.blocks.def(id))
            .is_some_and(|def| def.replaceable)
    }

    /// Use the same fluid definition for swimming and the camera overlay.
    pub fn fluid(&self, pos: BlockPos) -> bool {
        self.block(pos)
            .and_then(|id| self.content.0.blocks.def(id))
            .is_some_and(|def| def.fluid)
    }

    /// Forage is neither solid nor replaceable, but its visible shape must receive clicks.
    pub(crate) fn selection_boxes(&self, pos: BlockPos, out: &mut Vec<Aabb>) {
        if !self.bounds.border.contains_block(pos) {
            out.push(ShapeBox::FULL.to_aabb(pos));
        } else if let Some(id) = self.block(pos)
            && id != BlockId::AIR
            && let Some(def) = self.content.0.blocks.def(id)
            && !def.fluid
        {
            // Ignore decorative panels for both the ray and its outline, even on non-solid blocks.
            out.extend(
                def.shape.collision_boxes().map(|part| part.to_aabb(pos)),
            );
        }
    }

    /// Movement still collides only with solids and the world border.
    pub fn collision_boxes(&self, pos: BlockPos, out: &mut Vec<Aabb>) {
        if !self.bounds.border.contains_block(pos) {
            out.push(ShapeBox::FULL.to_aabb(pos));
        } else if let Some(id) = self.block(pos) {
            self.content.0.blocks.collision_boxes(id, pos, out);
        }
    }
}

/// Bevy supplies the mirror and both column caches together for each message pass.
#[derive(SystemParam)]
struct ChunkMessages<'w, 's> {
    chunks: ResMut<'w, ClientChunks>,
    // Borrow the same negotiated registry used for item prediction.
    content: Res<'w, ClientContent>,
    heights: ResMut<'w, RainHeightmap>,
    light: ResMut<'w, ClientLight>,
    updates: ResMut<'w, ChunkChanges>,
    // Keep the set allocation across successive streaming frames.
    columns: Local<'s, HashSet<IVec2>>,
    // Track tint dependencies alongside the snapshots that establish them.
    climate: ResMut<'w, ClientClimate>,
    events: ResMut<'w, Messages<TerrainEvent>>,
}

impl ClientChunks {
    /// Borrow a shared snapshot without allowing callers to bypass mirror notifications.
    pub fn snapshot(&self, pos: ChunkPos) -> Option<&Arc<ChunkStorage>> {
        self.0.get(&pos)
    }

    /// Include diagonal meshes sampling the edited cell for ambient occlusion.
    pub(crate) fn remesh_targets(
        &self,
        pos: BlockPos,
    ) -> impl Iterator<Item = ChunkPos> {
        pos.chunk()
            .sampling(pos.local())
            .filter(|p| self.0.contains_key(p))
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
                TerrainEvent::Batch(batch) => messages.batch(&batch),
                TerrainEvent::Edit(change) => messages.edit(change),
                TerrainEvent::Unload(unload) => messages.unload(unload.pos),
            }
        }
        // Scan each streamed roof only once, whatever happened to it above.
        for column in messages.columns.drain() {
            messages.heights.refresh(
                column,
                &messages.chunks,
                &messages.content.0.blocks,
            );
        }
    }

    /// Install a complete layer after checking that it fits this session.
    fn snapshot(&mut self, data: ChunkData) {
        let pos = data.pos;
        if let Err(err) = data.storage.validate_ids(self.content.0.blocks.len())
        {
            tracing::error!("invalid chunk {pos:?}: {err}");
            return;
        }
        // The origin and every cell must fit in signed block coordinates.
        if !pos.in_world() || pos.checked_origin().is_none() {
            tracing::error!("invalid chunk position {pos:?}");
            return;
        }
        self.climate.track_layer(
            pos,
            Some(&data.storage),
            &self.content.0.blocks,
        );
        // Column lighting owns all 3x3 seam invalidations, including
        // replacement snapshots. Partial arrivals need no eager remesh.
        let column = pos.0.xz();
        self.chunks.0.insert(pos, data.storage);
        self.columns.insert(column);
        if self.chunks.complete(column) {
            self.light.queue_column(column);
        }
    }

    /// Apply one environmental update through the same path as player edits.
    fn batch(&mut self, batch: &BlockBatch) {
        // Validate the origin before translating any untrusted local indices.
        if !batch.chunk.in_world() || batch.chunk.checked_origin().is_none() {
            tracing::error!("invalid batch position {:?}", batch.chunk);
            return;
        }
        for &(index, block) in &batch.changes {
            if usize::from(index.0) < voxelith_core::CELL_COUNT {
                self.edit(BlockChanged {
                    pos: batch.chunk.block(index),
                    block,
                });
            }
        }
    }

    /// Change one cell and record everything derived from it.
    fn edit(&mut self, change: BlockChanged) {
        let pos = change.pos;
        let blocks = &self.content.0.blocks;
        if blocks.def(change.block).is_none() {
            tracing::debug!(
                "ignored unknown block {:?} at {pos:?}",
                change.block
            );
            return;
        }
        let Some(storage) = self.chunks.0.get_mut(&pos.chunk()) else {
            tracing::debug!("ignored edit at {pos:?} in unloaded chunk");
            return;
        };
        let map =
            |id| blocks.def(id).and_then(|def| def.tint).map(|t| t.colormap);
        let previous = storage.get(pos.local());
        // Preserve any version still being read by a worker.
        Arc::make_mut(storage).set(pos.local(), change.block);
        // Geometry and light invalidations are coalesced once per frame.
        self.light.record_edit(pos, previous);
        // Ordinary edits leave the set of required color grids unchanged.
        if map(previous) != map(change.block) {
            self.climate.track_layer(pos.chunk(), Some(storage), blocks);
        }
        // A border edit can affect adjacent meshes but only one rain cell.
        self.heights.edit(change, &self.chunks, blocks);
    }

    /// Withdraw light before removing the first layer from a complete column.
    fn unload(&mut self, pos: ChunkPos) {
        let column = pos.0.xz();
        // Only the first departing layer breaks a complete column.
        if self.chunks.0.contains_key(&pos) && self.chunks.complete(column) {
            self.light.unload_column(column);
        }
        self.chunks.0.remove(&pos);
        self.climate.track_layer(pos, None, &self.content.0.blocks);
        self.heights.unload(column);
        self.updates.retired.insert(pos);
        // A column that returns brings its own grid with the first layer.
        if !self.chunks.started(column) {
            self.climate.remove(column);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{render::MeshQueue, tests::Harness};
    use bevy::math::DVec3;
    use voxelith_core::LocalIndex;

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
        use voxelith_protocol::{ChunkUnload, ColumnClimate};
        let Harness(mut app, _peer) = Harness::new();
        app.update();
        let column = IVec2::new(1, 0);
        let cell = ChunkPos(IVec3::new(1, 0, 0)).origin();
        let grid = || {
            TerrainEvent::Climate(ColumnClimate {
                column,
                temperature: Box::new([0; voxelith_core::COLUMN_CELLS]),
                rainfall: Box::new([0; voxelith_core::COLUMN_CELLS]),
            })
        };
        let data = |block| {
            ChunkPos::column_layers(column).map(move |pos| {
                TerrainEvent::Data(ChunkData {
                    pos,
                    storage: ChunkStorage::Uniform(block).into(),
                })
            })
        };
        let unload = || {
            ChunkPos::column_layers(column)
                .map(|pos| TerrainEvent::Unload(ChunkUnload { pos }))
        };
        let edit = |block| {
            TerrainEvent::Edit(BlockChanged {
                pos: cell,
                block: BlockId(block),
            })
        };
        let batch = |block| {
            TerrainEvent::Batch(BlockBatch {
                chunk: cell.chunk(),
                changes: vec![(cell.local(), BlockId(block))],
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
        events.extend(unload());
        events.extend(resent());
        check(events, Some(0), Some(-1));
        // A chunk that left and returned must stay, with its later edits.
        let mut events: Vec<_> = unload().collect();
        events.push(grid());
        events.extend(data(BlockId(1)));
        events.push(edit(0));
        check(events, Some(0), Some(top));
        // Both kinds of edits follow their own order.
        check(vec![edit(1), batch(0)], Some(0), Some(top));
        check(vec![batch(0), edit(1)], Some(1), Some(top));
        let mut events = resent();
        events.extend(unload());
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
            .init_resource::<ClientChunks>()
            .init_resource::<ChunkChanges>()
            .init_resource::<RainHeightmap>()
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
            voxelith_protocol::ChunkUnload { pos },
        ));
        mirror.0.update();
        let world = mirror.0.world();
        assert!(!world.resource::<ClientChunks>().0.contains_key(&pos));
        let changes = world.resource::<ChunkChanges>();
        assert!(changes.retired.contains(&pos));
        assert!(changes.retint.is_empty());
    }

    /// Corner sampling includes a loaded diagonal even across a missing face.
    #[test]
    fn remesh_targets_for_border_edit() {
        let mut chunks = ClientChunks::default();
        let own = ChunkPos(IVec3::ZERO);
        let west = ChunkPos(IVec3::NEG_X);
        for pos in [own, west, ChunkPos(IVec3::new(-1, 0, 1))] {
            chunks
                .0
                .insert(pos, Arc::new(ChunkStorage::Uniform(BlockId::AIR)));
        }
        assert_eq!(
            chunks
                .remesh_targets(BlockPos(IVec3::new(0, 5, 31)))
                .collect::<Vec<_>>(),
            [west, own, ChunkPos(IVec3::new(-1, 0, 1))]
        );
        assert_eq!(
            chunks
                .remesh_targets(BlockPos(IVec3::new(1, 5, 1)))
                .collect::<Vec<_>>(),
            [own]
        );
    }

    /// Loose resources and forage must be selectable through air without blocking movement.
    #[test]
    fn loose_items_are_selectable_without_collision() {
        for (code, selectable) in [
            ("base:loose-stones", true),
            ("base:loose-sticks", true),
            ("base:berry-bush-blueberry-ripe", true),
            ("base:berry-bush-blueberry", true),
            ("base:mushroom-bolete", true),
            ("base:water-fresh", false),
        ] {
            let mut session =
                Harness::bundled(Some(vec!["core:air".into(), code.into()]));
            session.block(ChunkPos(IVec3::ZERO), BlockId(1));
            session.0.update();
            let world = session.0.world_mut();
            let mut state =
                bevy::ecs::system::SystemState::<TerrainQuery<'_>>::new(world);
            let terrain = state.get(world).unwrap();
            let pos = BlockPos(IVec3::new(3, 4, 5));
            let mut boxes = Vec::new();
            terrain.collision_boxes(pos, &mut boxes);
            assert!(boxes.is_empty(), "{code}");
            // Aim through the loose shapes and the narrow bolete stem.
            let hit = voxelith_core::Ray {
                origin: pos.0.as_dvec3() + DVec3::new(0.4, 2., 0.4),
                dir: DVec3::NEG_Y,
                max_dist: 3.,
            }
            .cast(|cell, out| terrain.selection_boxes(cell, out));
            assert_eq!(hit.map(|h| h.pos), selectable.then_some(pos), "{code}");
        }
    }

    /// Keep the outline on the four logs even when the flame panels are rendered.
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
            let mut state =
                bevy::ecs::system::SystemState::<TerrainQuery<'_>>::new(world);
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

    /// Shoot across a flame panel and then through the upper row of logs.
    #[test]
    fn ray_passes_through_flames_but_hits_logs() {
        let mut session = Harness::bundled(Some(vec![
            "core:air".into(),
            "base:fire-pit-lit".into(),
        ]));
        session.block(ChunkPos(IVec3::ZERO), BlockId(1));
        session.0.update();
        let world = session.0.world_mut();
        let mut state =
            bevy::ecs::system::SystemState::<TerrainQuery<'_>>::new(world);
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
        let mut state =
            bevy::ecs::system::SystemState::<TerrainQuery<'_>>::new(world);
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
                    (a, BlockId(1)),
                    (LocalIndex(u16::MAX), BlockId(1)),
                    (b, BlockId(3)),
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

    /// Bad snapshots and unknown edits must not reach the mesher or replace good data.
    #[test]
    fn invalid_messages_leave_the_mirror_intact() {
        let Harness(mut app, _peer) = Harness::new();
        let pos = ChunkPos(IVec3::ZERO);
        let world = app.world_mut();
        world
            .resource_mut::<ClientChunks>()
            .0
            .insert(pos, Arc::new(ChunkStorage::Uniform(BlockId::AIR)));
        world.write_message(TerrainEvent::Data(ChunkData {
            pos,
            // Structural corruption is rejected by serde before this system runs.
            storage: ChunkStorage::Uniform(BlockId(999)).into(),
        }));
        world.write_message(TerrainEvent::Edit(BlockChanged {
            pos: pos.origin(),
            block: BlockId(999),
        }));
        world.write_message(TerrainEvent::Edit(BlockChanged {
            pos: ChunkPos(IVec3::X).origin(),
            block: BlockId(1),
        }));
        app.update();
        let chunks = app.world().resource::<ClientChunks>();
        assert_eq!(chunks.0.len(), 1);
        assert_eq!(*chunks.0[&pos], ChunkStorage::Uniform(BlockId::AIR));
        assert!(app.world().resource::<MeshQueue>().idle());
    }
}
