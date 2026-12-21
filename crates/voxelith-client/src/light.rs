use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use bevy::prelude::*;
use voxelith_core::{BlockId, BlockPos, ChunkPos, ChunkStorage};
use voxelith_light::{BlockSource, WorldLight};

use crate::{
    ClientContent,
    chunks::{ChunkChanges, ClientChunks},
};

impl BlockSource for ClientChunks {
    /// Borrow the live mirror without cloning worker snapshots.
    fn chunk(&self, pos: ChunkPos) -> Option<&ChunkStorage> {
        self.snapshot(pos).map(AsRef::as_ref)
    }
}

/// Keep incoming columns in stream order and batch edits across both message types.
#[derive(Resource)]
pub struct ClientLight {
    // One world tracks both sky and block levels for the pending column queue.
    pub(crate) levels: WorldLight,
    ready: VecDeque<IVec2>,
    edits: Vec<(BlockPos, BlockId)>,
}

impl ClientLight {
    const COLUMN_BUDGET: usize = 4;
    // A column takes 1-2 ms, so streaming usually lights one per frame.
    const TIME_BUDGET: Duration = Duration::from_millis(1);

    /// Cache both item light levels in one byte, with open sky for pending columns.
    pub(crate) fn sample(&self, cell: BlockPos) -> u8 {
        self.levels.chunk(cell.chunk()).map_or(15, |chunk| {
            let i = cell.local();
            chunk.sky(i) | (chunk.block(i) << 4)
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
        commands.insert_resource(Self {
            levels: WorldLight::new((&content.0.blocks).into()),
            ready: VecDeque::new(),
            edits: Vec::new(),
        });
    }

    /// Delay a lit column only while a complete neighbour awaits its first light.
    pub(crate) fn column_ready(
        &self,
        chunks: &ClientChunks,
        column: IVec2,
    ) -> bool {
        (-1..=1).all(|z| {
            (-1..=1).all(|x| {
                let neighbour = column + IVec2::new(x, z);
                self.levels().is_lit(neighbour) || !chunks.complete(neighbour)
            })
        })
    }

    /// Prioritize replacement snapshots so published terrain regains light promptly.
    pub(crate) fn queue_column(
        &mut self,
        column: IVec2,
        chunks: &ClientChunks,
        updates: &mut ChunkChanges,
    ) {
        // Withdrawal uses the old light boundary and reads only surviving
        // neighbours. The engine returns no changes for an unlit arrival.
        let changes = self.levels.unload_column(column, chunks);
        if changes.chunks.is_empty() {
            // Duplicate arrivals are cheap no-ops when light_column runs.
            self.ready.push_back(column);
        } else {
            updates.dirty.extend(changes.chunks);
            self.ready.push_front(column);
        }
    }

    /// Retain the pre-write ID so the engine can remove old light paths.
    pub(crate) fn record_edit(&mut self, pos: BlockPos, previous: BlockId) {
        self.edits.push((pos, previous));
    }

    /// Cancel queued arrivals and withdraw light when the first layer departs.
    pub(crate) fn unload_column(
        &mut self,
        column: IVec2,
        chunks: &ClientChunks,
    ) {
        self.ready.retain(|&queued| queued != column);
        // Neighbours keep their meshes, which still show the correct seam.
        // The column's next arrival invalidates all of them.
        self.levels.unload_column(column, chunks);
    }

    /// Repair existing columns first, then start new columns while both budgets allow.
    pub(crate) fn update(
        mut light: ResMut<'_, Self>,
        chunks: Res<'_, ClientChunks>,
        mut updates: ResMut<'_, ChunkChanges>,
    ) {
        let Self {
            levels,
            ready,
            edits,
        } = &mut *light;
        if !edits.is_empty() {
            let mut changes = levels.edit(edits, &*chunks);
            // AO and geometry can change even if the opacity and light stay identical.
            for (pos, _) in edits.drain(..) {
                changes.chunks.extend(chunks.remesh_targets(pos));
            }
            updates.dirty.extend(changes.chunks);
        }

        // Each column is atomic. Check elapsed time before starting the next one.
        let start = Instant::now();
        for _ in 0..Self::COLUMN_BUDGET {
            if start.elapsed() >= Self::TIME_BUDGET {
                break;
            }
            let Some(column) = ready.pop_front() else {
                break;
            };
            updates
                .dirty
                .extend(levels.light_column(column, &*chunks).chunks);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{render::MeshQueue, tests::Harness};
    use voxelith_core::{LocalIndex, RenderLayer};
    use voxelith_protocol::{BlockChanged, ChunkData, ChunkUnload};

    /// An incomplete column cannot start jobs even when a border edit requests one.
    #[test]
    fn column_meshed_only_after_lit() {
        let mut mirror = Harness::new();
        let missing = ChunkPos(IVec3::Y * 5);
        mirror.fill_air_except(missing);
        mirror.0.world_mut().write_message(BlockChanged {
            pos: ChunkPos(IVec3::ZERO).origin(),
            block: BlockId(1),
        });
        mirror.0.update();
        let world = mirror.0.world();
        assert_eq!(world.resource::<ClientChunks>().0.len(), 11);
        assert!(world.resource::<MeshQueue>().idle());
        assert!(!world.resource::<ClientLight>().levels.is_lit(IVec2::ZERO));
        mirror.0.world_mut().write_message(ChunkData {
            pos: missing,
            storage: ChunkStorage::Uniform(BlockId::AIR).into(),
        });
        mirror.0.update();
        let world = mirror.0.world();
        assert!(world.resource::<ClientLight>().levels.is_lit(IVec2::ZERO));
        let queue = world.resource::<MeshQueue>();
        for pos in ChunkPos::column_layers(IVec2::ZERO) {
            assert!(queue.job(pos).unwrap().1);
        }
    }

    /// A complete diagonal waits behind the frame budget, but a partial side cannot block.
    #[test]
    fn chunk_waits_for_complete_unlit_neighbour() {
        let mut mirror = Harness::new();
        let center = ChunkPos(IVec3::ZERO);
        let diagonal = ChunkPos(IVec3::new(1, 0, 1));
        mirror.block(center, BlockId(1));
        // Fill the rest of the four-column budget away from the center.
        for x in 4..7 {
            mirror.block(ChunkPos(IVec3::X * x), BlockId(1));
        }
        mirror.block(diagonal, BlockId(1));
        mirror.fill_air_except(ChunkPos(IVec3::NEG_X));
        mirror.0.update();
        let world = mirror.0.world();
        let levels = &world.resource::<ClientLight>().levels;
        assert!(levels.is_lit(IVec2::ZERO));
        assert!(!levels.is_lit(diagonal.0.xz()));
        assert!(world.resource::<MeshQueue>().job(center) == Some((1, false)));
        mirror.settle();
        let world = mirror.0.world();
        assert!(
            world
                .resource::<ClientLight>()
                .levels
                .is_lit(diagonal.0.xz())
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
        for x in 4..7 {
            mirror.block(ChunkPos(IVec3::X * x), BlockId(1));
        }
        mirror.block(east, BlockId(1));
        mirror.0.update();
        assert!(
            mirror.0.world().resource::<MeshQueue>().job(center)
                == Some((1, false))
        );
        mirror
            .0
            .world_mut()
            .write_message(ChunkUnload { pos: east });
        mirror.0.update();
        let world = mirror.0.world();
        assert!(!world.resource::<ClientLight>().levels.is_lit(IVec2::X));
        assert!(world.resource::<MeshQueue>().job(center).unwrap().1);
    }

    /// Cover a shaft two layers above the bottom mesh and inspect its published light.
    #[test]
    fn edit_remeshes_light_affected_chunks() {
        let mut mirror = Harness::new();
        let bottom = ChunkPos(IVec3::ZERO);
        mirror.block(bottom, BlockId(1));
        mirror.settle();
        let roof = ChunkPos(IVec3::Y * 2);
        mirror.0.world_mut().write_message(BlockChanged {
            pos: roof.block(LocalIndex::new(3, 4, 5)),
            block: BlockId(1),
        });
        mirror.0.update();
        let world = mirror.0.world();
        let levels = &world.resource::<ClientLight>().levels;
        for pos in [bottom, ChunkPos(IVec3::Y)] {
            assert_eq!(
                levels.chunk(pos).unwrap().sky(LocalIndex::new(3, 5, 5)),
                14
            );
            assert!(world.resource::<MeshQueue>().job(pos).unwrap().1);
        }
        mirror.settle();
        let world = mirror.0.world();
        let (_, handle) = world.resource::<MeshQueue>().layers(bottom)
            [RenderLayer::Opaque as usize]
            .as_ref()
            .unwrap();
        let mesh = world.resource::<Assets<Mesh>>().get(handle).unwrap();
        // Inspect sky independently of the new block, shade and frame components.
        let bevy::mesh::VertexAttributeValues::Uint8x4(uv) =
            mesh.attribute(crate::render::Terrain::LIGHT).unwrap()
        else {
            unreachable!()
        };
        assert!(uv.iter().any(|&[level, ..]| level < 4 * voxelith_light::ChunkLight::MAX));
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
        mirror
            .0
            .world_mut()
            .write_message(voxelith_protocol::BlockBatch {
                chunk: own,
                changes: vec![(LocalIndex::new(31, 5, 31), BlockId(2))],
            });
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
        mirror.0.world_mut().write_message(ChunkData {
            pos: center,
            storage: ChunkStorage::Uniform(BlockId(1)).into(),
        });
        mirror.settle();
        for _ in 0..2 {
            mirror.0.world_mut().write_message(ChunkData {
                pos: ChunkPos(IVec3::X),
                storage: ChunkStorage::Uniform(BlockId::AIR).into(),
            });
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
        mirror.0.world_mut().write_message(ChunkData {
            pos: center,
            storage: storage.into(),
        });
        mirror.settle();
        let east = ChunkPos(IVec3::X);
        mirror.fill_air_except(east);
        mirror.0.world_mut().write_message(ChunkData {
            pos: east,
            storage: ChunkStorage::Uniform(BlockId(3)).into(),
        });
        mirror.0.update();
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
            .write_message(ChunkUnload { pos: east });
        mirror.0.update();
        let queue = mirror.0.world().resource::<MeshQueue>();
        assert!(queue.job(center).is_none());
        assert!(queue.layers(center).iter().any(Option::is_some));
        assert_eq!(queue.published(), 1);
        mirror.settle();
    }
}
