use std::collections::VecDeque;

use bevy::{
    platform::collections::HashSet,
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, ChunkPos, ChunkStorage, ColumnPos, LocalIndex,
};
use voxelith_light::{
    BlockSource, LightChanges, LightTables, PackedLight, WorldLight,
};

use crate::{
    ClientContent,
    chunks::{ChunkChanges, ClientChunks},
};

impl BlockSource for ClientChunks {
    /// Borrow the live mirror without cloning worker snapshots. Light passes a damaged
    /// layer like air.
    fn chunk(&self, pos: ChunkPos) -> Option<&ChunkStorage> {
        Some(&self.0.get(&pos)?.storage)
    }
}

/// Relight on a worker from immutable copies of the affected surroundings.
///
/// Public only because the derived builder of `ClientLight` names it.
pub struct LightJob {
    detached: Vec<(ColumnPos, WorldLight)>,
    columns: Vec<ColumnPos>,
    task: Task<(WorldLight, LightChanges)>,
}

impl LightJob {
    /// Batch columns so that throughput does not depend on the frame rate.
    const COLUMNS: usize = 8;

    /// Snapshot both inputs now, so later frames can keep changing the mirror.
    fn spawn(
        detached: Vec<(ColumnPos, WorldLight)>,
        columns: Vec<ColumnPos>,
        levels: &WorldLight,
        chunks: &ClientChunks,
    ) -> Self {
        // Streamed rows overlap heavily, so visit each surrounding column once.
        let surroundings: HashSet<_> = detached
            .iter()
            .map(|(column, _)| column)
            .chain(&columns)
            .flat_map(|&column| column.neighborhood())
            .collect();
        let mut region = levels.region(surroundings.iter().copied());
        let blocks = ClientChunks(
            surroundings
                .into_iter()
                .flat_map(ChunkPos::column_layers)
                .filter_map(|pos| Some((pos, chunks.0.get(&pos)?.clone())))
                .collect(),
            default(),
        );
        let (departed, arrived) = (detached.clone(), columns.clone());
        let task = AsyncComputeTaskPool::get().spawn(async move {
            let mut changes = LightChanges::default();
            let (departed, lights): (Vec<_>, Vec<_>) =
                departed.into_iter().unzip();
            for light in lights {
                region.merge(light);
            }
            region.unload_columns(&departed, &blocks);
            for column in arrived {
                changes
                    .chunks
                    .extend(region.light_column(column, &blocks).chunks);
            }
            (region, changes)
        });
        Self {
            detached,
            columns,
            task,
        }
    }
}

/// Keep incoming columns in stream order and batch the edits of one frame.
#[derive(Resource, TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub struct ClientLight {
    // One world tracks both sky and block levels for the pending column queue.
    pub(crate) levels: WorldLight,
    // Only these blocks can change without affecting neighbour geometry or light.
    local_masks: Box<[Option<u8>]>,
    #[builder(default)]
    ready: VecDeque<ColumnPos>,
    // Neighbours still hold light from these columns until a job withdraws it.
    #[builder(default)]
    detached: Vec<(ColumnPos, WorldLight)>,
    #[builder(default)]
    edits: Vec<(BlockPos, BlockId)>,
    // One job at a time, because neighbouring columns write to each other.
    #[builder(default)]
    job: Option<LightJob>,
}

impl ClientLight {
    /// Cache both item light levels in one byte, with open sky for pending columns.
    pub(crate) fn sample(&self, cell: BlockPos) -> PackedLight {
        let chunk = self.levels.chunk(cell.chunk());
        chunk.map_or(PackedLight::OPEN_SKY, |chunk| {
            let i = cell.local();
            PackedLight::new(chunk.sky(i), chunk.block(i))
        })
    }

    /// Read both packed channels without invalidating the mirror's lighting queue.
    pub fn levels(&self) -> &WorldLight {
        &self.levels
    }

    /// Build the tables only after the server has assigned block IDs.
    pub(crate) fn install(
        mut commands: Commands<'_, '_>,
        content: Res<'_, ClientContent>,
    ) {
        let tables = LightTables::from(&content.0.blocks);
        // Air has a default cube shape but no geometry. Even zero-opacity
        // slabs can seal a face, so retain the engine's actual light mask.
        let local_masks = content
            .0
            .blocks
            .iter()
            .zip(&tables.faces)
            .map(|((id, def), &mask)| {
                (id == BlockId::AIR
                    || (def.light_opacity == 0
                        && def.light_emission == 0
                        && !def.shape.is_full()
                        && !def.fluid))
                    .then_some(mask)
            })
            .collect();
        commands.insert_resource(
            Self::builder()
                .levels(WorldLight::new(tables))
                .local_masks(local_masks)
                .build(),
        );
    }

    /// Check that no column is waiting for or undergoing its first lighting.
    pub(crate) fn idle(&self) -> bool {
        self.ready.is_empty() && self.detached.is_empty() && self.job.is_none()
    }

    /// Delay a lit column only while a complete neighbour awaits its first light.
    pub(crate) fn column_ready(
        &self,
        chunks: &ClientChunks,
        column: ColumnPos,
    ) -> bool {
        column.neighborhood().all(|neighbour| {
            self.levels.is_lit(neighbour) || !chunks.complete(neighbour)
        })
    }

    /// Requeue the running job if a change to this column makes its copies stale.
    fn interrupt(&mut self, column: ColumnPos) {
        let lit = self.levels.is_lit(column);
        // A change to a lit column spreads one column out, and so does the job.
        if let Some(job) = self.job.take_if(|job| {
            let departed = job.detached.iter().map(|(column, _)| column);
            job.columns.iter().chain(departed).any(|&target| {
                target == column
                    || lit && target.chebyshev_distance(column) <= 2
            })
        }) {
            tracing::debug!(
                "relighting {} columns after a change at {column}",
                job.columns.len() + job.detached.len()
            );
            self.detached.splice(0..0, job.detached);
            for column in job.columns.into_iter().rev() {
                self.ready.push_front(column);
            }
        }
    }

    /// Prioritize replacement snapshots so published terrain regains light promptly.
    pub(crate) fn queue_column(&mut self, column: ColumnPos) {
        if self.detach(column) {
            self.ready.push_front(column);
        } else {
            // Duplicate arrivals are dropped when the next job starts.
            self.ready.push_back(column);
        }
    }

    /// Mark a column unlit now and leave its neighbours to the next job.
    fn detach(&mut self, column: ColumnPos) -> bool {
        self.interrupt(column);
        let Some(light) = self.levels.detach(column) else {
            return false;
        };
        self.detached.push((column, light));
        true
    }

    /// Record each changed light path, interrupting a nearby job at most once per batch.
    pub(crate) fn record_edits(
        &mut self,
        chunk: ChunkPos,
        changes: &[(LocalIndex, BlockId, BlockId)],
        chunks: &ClientChunks,
        dirty: &mut HashSet<ChunkPos>,
    ) {
        let mask = |id: BlockId| {
            self.local_masks.get(usize::from(id.0)).copied().flatten()
        };
        let before = self.edits.len();
        for &(index, previous, block) in changes {
            // The mirror already queued the owner's mesh, including plant edits.
            if let Some(old) = mask(previous)
                && mask(block) == Some(old)
            {
                continue;
            }
            // AO can change even if the lighting engine reports no level changes.
            dirty.extend(chunks.remesh_neighbours(chunk, index));
            self.edits.push((chunk.block(index), previous));
        }
        if self.edits.len() != before {
            self.interrupt(chunk.column());
        }
    }

    /// Cancel queued arrivals and withdraw the light of a column that leaves the mirror.
    pub(crate) fn unload_column(&mut self, column: ColumnPos) {
        self.detach(column);
        self.ready.retain(|&queued| queued != column);
    }

    /// Merge the finished job, repair edited columns, then start the next job.
    pub(crate) fn update(
        mut light: ResMut<'_, Self>,
        chunks: Res<'_, ClientChunks>,
        mut updates: ResMut<'_, ChunkChanges>,
    ) {
        let Self {
            levels,
            ready,
            detached,
            edits,
            job,
            ..
        } = &mut *light;
        // Conflicting changes have already withdrawn the job, so its region is current.
        if let Some((region, changes)) =
            job.as_mut().and_then(|job| check_ready(&mut job.task))
        {
            *job = None;
            levels.merge(region);
            updates.dirty.extend(changes.chunks);
        }
        if !edits.is_empty() {
            // Geometry was invalidated in local coordinates by the committing batch.
            let changes = levels.edit(edits, &*chunks);
            edits.clear();
            updates.dirty.extend(changes.chunks);
        }

        if job.is_none() {
            let mut columns = Vec::with_capacity(LightJob::COLUMNS);
            while columns.len() < LightJob::COLUMNS
                && let Some(column) = ready.pop_front()
            {
                if !levels.is_lit(column)
                    && !columns.contains(&column)
                    && chunks.complete(column)
                {
                    columns.push(column);
                }
            }
            if !columns.is_empty() || !detached.is_empty() {
                let detached = std::mem::take(detached);
                *job =
                    Some(LightJob::spawn(detached, columns, levels, &chunks));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{render::MeshQueue, tests::Harness};
    use voxelith_core::{LocalIndex, RenderLayer};
    use voxelith_protocol::{BlockChanged, ColumnUnload, TerrainEvent};

    impl ClientLight {
        /// Replace the running job with one that never finishes.
        fn stall(&mut self) {
            let job = self.job.as_mut().expect("running job");
            job.task =
                AsyncComputeTaskPool::get().spawn(std::future::pending());
        }
    }

    /// Transparent plants invalidate only their own mesh, even at a loaded seam.
    #[test]
    fn plant_edits_skip_border_lighting_but_stone_still_relights() {
        use crate::{ClientSet, weather::RainHeightmap};
        use voxelith_protocol::BlockBatch;

        let mut mirror = Harness::vegetation();
        let own = ChunkPos(IVec3::ZERO);
        let east = ChunkPos(IVec3::X);
        let index = LocalIndex::new(31, 5, 7);
        let pos = own.block(index);
        let (grass, stone) = (BlockId(2), BlockId(3));
        mirror.block(own, BlockId::AIR);
        mirror.block(east, stone);
        mirror.send_climate(own.column());
        mirror.settle();
        // Observe edits before the lighting system drains them in this frame.
        mirror.0.add_systems(
            Update,
            (move |light: Res<'_, ClientLight>,
                   chunks: Res<'_, ClientChunks>| {
                if chunks.0[&own].get(index) != stone {
                    assert!(light.edits.is_empty());
                }
            })
            .after(ClientSet::Mirror)
            .before(ClientSet::Present),
        );
        let planted = TerrainEvent::Batch(BlockBatch {
            chunk: own,
            changes: vec![(index, grass.into())],
        });
        for (event, block, height) in [
            // Rain falls through grass, so only the stone becomes a roof.
            (planted, grass, -1),
            (Harness::edit(pos, BlockId::AIR), BlockId::AIR, -1),
            (Harness::edit(pos, stone), stone, 5),
        ] {
            let neighbour = block == stone;
            mirror.0.world_mut().write_message(event);
            mirror.0.update();
            let world = mirror.0.world();
            let queue = world.resource::<MeshQueue>();
            assert_eq!(queue.job(own), Some((1, true)));
            assert_eq!(queue.job(east).is_some(), neighbour);
            assert_eq!(
                world.resource::<RainHeightmap>().height(31, 7),
                Some(height)
            );
            assert!(world.resource::<ClientLight>().idle());
            assert_eq!(
                world.resource::<ClientLight>().sample(pos).sky(),
                if neighbour { 0 } else { 15 }
            );
            mirror.settle();
            if block == grass {
                assert_ne!(mirror.leaf_color(own), [1.; 4]);
            }
        }
    }

    /// A partial, zero-opacity slab still blocks direct sky through its bottom.
    #[test]
    fn snow_bottom_seals_and_reopens_the_shaft_below() {
        let mut mirror = Harness::vegetation();
        let chunk = ChunkPos(IVec3::ZERO);
        let pos = chunk.block(LocalIndex::new(3, 4, 5));
        let below = BlockPos(pos.0 - IVec3::Y);
        mirror.block(chunk, BlockId::AIR);
        mirror.settle();
        for (block, expected) in [(BlockId(1), 14), (BlockId::AIR, 15)] {
            mirror.0.world_mut().write_message(TerrainEvent::Edit(
                BlockChanged {
                    pos,
                    cell: block.into(),
                },
            ));
            mirror.0.update();
            let light = mirror.0.world().resource::<ClientLight>();
            assert_eq!(light.sample(below).sky(), expected);
        }
    }

    /// An incomplete column cannot start jobs even when a border edit requests one.
    #[test]
    fn column_meshed_only_after_lit() {
        let mut mirror = Harness::new();
        let missing = ChunkPos(IVec3::Y * 5);
        mirror.fill_air_except(missing);
        mirror.0.world_mut().write_message(Harness::edit(
            ChunkPos(IVec3::ZERO).origin(),
            BlockId(1),
        ));
        mirror.0.update();
        let world = mirror.0.world();
        assert_eq!(world.resource::<ClientChunks>().0.len(), 11);
        assert!(world.resource::<MeshQueue>().idle());
        assert!(
            !world
                .resource::<ClientLight>()
                .levels
                .is_lit(ColumnPos::default())
        );
        mirror.send_layer(missing, ChunkStorage::Uniform(BlockId::AIR));
        mirror.light(ColumnPos::default());
        let world = mirror.0.world();
        let queue = world.resource::<MeshQueue>();
        // Only the edited layer has anything to mesh. Air needs no job at all.
        for pos in ChunkPos::column_layers(ColumnPos::default()) {
            assert_eq!(queue.job(pos).is_some_and(|job| job.1), pos.0.y == 0);
        }
    }

    /// A complete diagonal waits behind the first batch, but a partial side cannot block.
    #[test]
    fn chunk_waits_for_complete_unlit_neighbour() {
        let mut mirror = Harness::new();
        let center = ChunkPos(IVec3::ZERO);
        let diagonal = ChunkPos(IVec3::new(1, 0, 1));
        mirror.block(center, BlockId(1));
        // Fill the rest of the first batch away from the center.
        for x in 4..3 + LightJob::COLUMNS as i32 {
            mirror.block(ChunkPos(IVec3::X * x), BlockId(1));
        }
        mirror.block(diagonal, BlockId(1));
        mirror.fill_air_except(ChunkPos(IVec3::NEG_X));
        mirror.light(ColumnPos::default());
        let world = mirror.0.world();
        let levels = &world.resource::<ClientLight>().levels;
        assert!(!levels.is_lit(diagonal.column()));
        assert!(world.resource::<MeshQueue>().job(center) == Some((1, false)));
        mirror.settle();
        let world = mirror.0.world();
        assert!(
            world
                .resource::<ClientLight>()
                .levels
                .is_lit(diagonal.column())
        );
        assert!(
            world
                .resource::<MeshQueue>()
                .layers(center)
                .iter()
                .any(Option::is_some)
        );
    }

    /// A queued neighbour may become incomplete without ever emitting light changes.
    #[test]
    fn partial_neighbour_releases_waiting_mesh() {
        let mut mirror = Harness::new();
        let center = ChunkPos(IVec3::ZERO);
        let east = ChunkPos(IVec3::X);
        mirror.block(center, BlockId(1));
        for x in 4..3 + LightJob::COLUMNS as i32 {
            mirror.block(ChunkPos(IVec3::X * x), BlockId(1));
        }
        mirror.block(east, BlockId(1));
        mirror.light(ColumnPos::default());
        // The second batch holds the eastern column until the unload cancels it.
        mirror.0.world_mut().resource_mut::<ClientLight>().stall();
        assert!(
            mirror.0.world().resource::<MeshQueue>().job(center)
                == Some((1, false))
        );
        mirror
            .0
            .world_mut()
            .write_message(TerrainEvent::Unload(ColumnUnload(ColumnPos(
                IVec2::X,
            ))));
        mirror.0.update();
        let world = mirror.0.world();
        assert!(
            !world
                .resource::<ClientLight>()
                .levels
                .is_lit(ColumnPos(IVec2::X))
        );
        assert!(world.resource::<MeshQueue>().job(center).unwrap().1);
    }

    /// An edit beside a running job restarts it with the current blocks and light.
    #[test]
    fn edit_beside_running_job_relights_column() {
        let mut mirror = Harness::new();
        let center = ChunkPos(IVec3::ZERO);
        // Seal the center so that its only light crosses the eastern border.
        let roof = ChunkPos(IVec3::Y * 5);
        mirror.fill_air_except(roof);
        mirror.send_layer(roof, ChunkStorage::Uniform(BlockId(1)));
        mirror.settle();
        mirror.block(ChunkPos(IVec3::X), BlockId(1));
        mirror.0.update();
        mirror.0.world_mut().resource_mut::<ClientLight>().stall();
        // Stone on the border blocks part of the light the job would send back.
        for y in 4..9 {
            mirror.0.world_mut().write_message(TerrainEvent::Edit(
                BlockChanged {
                    pos: center.block(LocalIndex::new(31, y, 5)),
                    cell: BlockId(1).into(),
                },
            ));
        }
        mirror.light(ColumnPos(IVec2::X));
        let world = mirror.0.world();
        let chunks = world.resource::<ClientChunks>();
        let mut fresh = WorldLight::new((&Harness::layers()).into());
        fresh.light_column(ColumnPos::default(), chunks);
        fresh.light_column(ColumnPos(IVec2::X), chunks);
        let levels = &world.resource::<ClientLight>().levels;
        for pos in [ColumnPos::default(), ColumnPos(IVec2::X)]
            .into_iter()
            .flat_map(ChunkPos::column_layers)
        {
            assert_eq!(levels.chunk(pos), fresh.chunk(pos), "{pos:?}");
        }
    }

    /// Cover a shaft two layers above the bottom mesh and inspect its published light.
    #[test]
    fn edit_remeshes_light_affected_chunks() {
        let mut mirror = Harness::new();
        let bottom = ChunkPos(IVec3::ZERO);
        mirror.block(bottom, BlockId(1));
        mirror.settle();
        let roof = ChunkPos(IVec3::Y * 2);
        mirror.0.world_mut().write_message(Harness::edit(
            roof.block(LocalIndex::new(3, 4, 5)),
            BlockId(1),
        ));
        mirror.0.update();
        let world = mirror.0.world();
        let levels = &world.resource::<ClientLight>().levels;
        for pos in [bottom, ChunkPos(IVec3::Y)] {
            assert_eq!(
                levels.chunk(pos).unwrap().sky(LocalIndex::new(3, 5, 5)),
                14
            );
        }
        // The air between the two layers has nothing to mesh.
        let queue = world.resource::<MeshQueue>();
        assert!(queue.job(bottom).unwrap().1);
        assert!(queue.job(ChunkPos(IVec3::Y)).is_none());
        mirror.settle();
        let mesh = mirror.chunk_mesh(bottom, RenderLayer::Opaque);
        // Inspect sky independently of the new block, shade and frame components.
        let light = crate::render::Terrain::unpack(mesh).light;
        let open = 4 * voxelith_light::ChunkLight::MAX;
        assert!(light.iter().any(|&[level, ..]| level < open));
    }

    /// Fixture leaves change AO without changing opacity, so light alone cannot flag this corner.
    #[test]
    fn border_edit_remeshes_diagonal_neighbour() {
        let mut mirror = Harness::new();
        let own = ChunkPos(IVec3::ZERO);
        let diagonal = ChunkPos(IVec3::new(1, 0, 1));
        mirror.block(own, BlockId::AIR);
        mirror.block(diagonal, BlockId(1));
        mirror.settle();
        mirror.0.world_mut().write_message(TerrainEvent::Batch(
            voxelith_protocol::BlockBatch {
                chunk: own,
                changes: vec![(LocalIndex::new(31, 5, 31), BlockId(2).into())],
            },
        ));
        mirror.0.update();
        assert!(
            mirror
                .0
                .world()
                .resource::<MeshQueue>()
                .job(diagonal)
                .unwrap()
                .1
        );
    }

    /// Neither fresh nor resent air in an incomplete column changes the fallback.
    #[test]
    fn fresh_air_chunk_does_not_remesh_neighbors() {
        let mut mirror = Harness::new();
        let center = ChunkPos(IVec3::ZERO);
        mirror.fill_air_except(center);
        mirror.send_layer(center, ChunkStorage::Uniform(BlockId(1)));
        mirror.settle();
        for _ in 0..2 {
            mirror.send_layer(
                ChunkPos(IVec3::X),
                ChunkStorage::Uniform(BlockId::AIR),
            );
            mirror.0.update();
            let queue = mirror.0.world().resource::<MeshQueue>();
            assert!(queue.job(center).is_none());
            mirror.settle();
        }
    }

    /// A non-solid water neighbor hides a previously exposed boundary quad.
    #[test]
    fn uniform_water_remeshes_neighbors() {
        let mut mirror = Harness::new();
        let center = ChunkPos(IVec3::ZERO);
        mirror.fill_air_except(center);
        let mut storage = ChunkStorage::Uniform(BlockId::AIR);
        storage.set(LocalIndex::new(31, 7, 9), BlockId(3));
        mirror.send_layer(center, storage);
        mirror.settle();
        let east = ChunkPos(IVec3::X);
        mirror.fill_air_except(east);
        mirror.send_layer(east, ChunkStorage::Uniform(BlockId(3)));
        mirror.light(ColumnPos(IVec2::X));
        assert!(
            mirror
                .0
                .world()
                .resource::<MeshQueue>()
                .job(center)
                .is_some()
        );
        mirror.settle();
        // A departing neighbor leaves the published seam alone until it returns.
        mirror
            .0
            .world_mut()
            .write_message(TerrainEvent::Unload(ColumnUnload(ColumnPos(
                IVec2::X,
            ))));
        mirror.0.update();
        let queue = mirror.0.world().resource::<MeshQueue>();
        assert!(queue.job(center).is_none());
        assert!(queue.layers(center).iter().any(Option::is_some));
        assert_eq!(queue.published(), 1);
        mirror.settle();
    }
}
