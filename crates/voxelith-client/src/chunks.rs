use std::sync::Arc;

use bevy::{
    ecs::system::SystemParam,
    platform::collections::{HashMap, HashSet},
    prelude::*,
};
use voxelith_core::{
    BlockDef, BlockId, BlockPos, CHUNK_SIZE, ChunkPos, ChunkStorage, Face,
};
use voxelith_protocol::{BlockChanged, ChunkData, ChunkUnload};

use crate::{
    boot::Registry, climate::ClientClimate, render::MeshQueue,
    weather::RainHeightmap,
};

/// Share immutable versions between the mirror and concurrent mesh jobs.
#[derive(Resource, Default)]
pub struct ClientChunks(pub HashMap<ChunkPos, Arc<ChunkStorage>>);

/// Bevy resource wrapping the server's continuous horizontal walls, independent of loaded terrain.
#[derive(Resource)]
pub struct WorldBounds {
    pub border: voxelith_core::WorldBorder,
}

/// Physics and targeting must agree on negotiated block solidity.
#[derive(SystemParam)]
pub struct TerrainQuery<'w> {
    pub chunks: Res<'w, ClientChunks>,
    pub bounds: Res<'w, WorldBounds>,
    registry: Res<'w, Registry>,
}

impl TerrainQuery<'_> {
    /// Share the negotiated definition lookup between swimming and collision.
    fn block(&self, pos: BlockPos) -> Option<&BlockDef> {
        let storage = self.chunks.0.get(&pos.chunk())?;
        self.registry.0.def(storage.get(pos.local()))
    }

    /// Use the same fluid definition for swimming and the camera overlay.
    pub fn fluid(&self, pos: BlockPos) -> bool {
        self.block(pos).is_some_and(|def| def.fluid)
    }

    /// Stop both movement and targeting at the first cell beyond either wall.
    pub fn solid(&self, pos: BlockPos) -> bool {
        !self.bounds.border.contains_block(pos)
            || self.block(pos).is_some_and(|def| def.solid)
    }
}

#[derive(SystemParam, typed_builder::TypedBuilder)]
pub struct ChunkMessages<'w, 's> {
    data: ResMut<'w, Messages<ChunkData>>,
    changes: MessageReader<'w, 's, BlockChanged>,
    // Track tint dependencies alongside the snapshots that establish them.
    climate: ResMut<'w, ClientClimate>,
    unloads: MessageReader<'w, 's, ChunkUnload>,
}

impl ClientChunks {
    /// Restrict border edits to face neighbors that have arrived.
    fn remesh_targets(&self, pos: BlockPos) -> Vec<ChunkPos> {
        pos.touching_chunks()
            .into_iter()
            .filter(|p| self.0.contains_key(p))
            .collect()
    }

    /// Validate snapshots and edits before making them visible to any worker.
    pub fn apply_messages(
        mut commands: Commands<'_, '_>,
        mut chunks: ResMut<'_, Self>,
        registry: Res<'_, Registry>,
        mut messages: ChunkMessages<'_, '_>,
        mut queue: ResMut<'_, MeshQueue>,
        mut heights: ResMut<'_, RainHeightmap>,
    ) {
        // Batch validated layers so a full subscription scans its roofs just once.
        let mut columns = HashSet::<IVec2>::default();
        // The mirror is the sole consumer, so move packed words directly into the snapshot.
        for data in messages.data.drain() {
            let pos = data.pos;
            if let Err(err) = data.storage.validate(registry.0.len()) {
                tracing::error!("invalid chunk {pos:?}: {err}");
                continue;
            }
            // The origin and every cell must fit in signed block coordinates.
            if !pos.in_world()
                || pos.0.checked_mul(IVec3::splat(CHUNK_SIZE)).is_none()
            {
                tracing::error!("invalid chunk position {pos:?}");
                continue;
            }
            let air =
                matches!(data.storage, ChunkStorage::Uniform(BlockId::AIR));
            messages
                .climate
                .track_layer(pos, Some(&data.storage), &registry.0);
            let previous = chunks.0.insert(pos, Arc::new(data.storage));
            columns.insert(pos.0.xz());
            queue.invalidate(pos);
            // Only fresh air is equivalent to a missing neighbor. Even
            // non-solid water can hide matching faces across the seam.
            if previous.is_some() || !air {
                chunks.invalidate_neighbors(pos, &mut queue);
            }
        }
        for column in columns {
            heights.refresh(column, &chunks, &registry.0);
        }
        for change in messages.changes.read() {
            let pos = change.pos;
            if registry.0.def(change.block).is_none() {
                tracing::debug!(
                    "ignored unknown block {:?} at {pos:?}",
                    change.block
                );
                continue;
            }
            let Some(storage) = chunks.0.get_mut(&pos.chunk()) else {
                tracing::debug!("ignored edit at {pos:?} in unloaded chunk");
                continue;
            };
            // Preserve any version still being read by a worker.
            let map = |id| {
                registry
                    .0
                    .def(id)
                    .and_then(|def| def.tint)
                    .map(|t| t.colormap)
            };
            let previous = map(storage.get(pos.local()));
            Arc::make_mut(storage).set(pos.local(), change.block);
            // Ordinary edits leave the set of required color grids unchanged.
            if previous != map(change.block) {
                messages.climate.track_layer(
                    pos.chunk(),
                    Some(storage),
                    &registry.0,
                );
            }
            // A border edit can affect adjacent meshes but only one rain cell.
            heights.edit(pos, &chunks, &registry.0);
            for target in chunks.remesh_targets(pos) {
                queue.invalidate(target);
            }
        }
        for unload in messages.unloads.read() {
            // Newly exposed border faces point away from the player at the view limit.
            // Even one missing layer could conceal a roof.
            chunks.0.remove(&unload.pos);
            messages.climate.track_layer(unload.pos, None, &registry.0);
            heights.unload(unload.pos.0.xz());
            queue.retire(unload.pos, &mut commands);
        }
    }

    /// Refresh loaded face neighbors when a chunk's border visibility changes.
    fn invalidate_neighbors(&self, pos: ChunkPos, queue: &mut MeshQueue) {
        for face in Face::ALL {
            let neighbor = ChunkPos(pos.0 + face.normal());
            if self.0.contains_key(&neighbor) {
                queue.invalidate(neighbor);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A corner touches an unloaded face, a loaded face and no diagonal.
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
            chunks.remesh_targets(BlockPos(IVec3::new(0, 5, 31))),
            [own, west]
        );
        assert_eq!(chunks.remesh_targets(BlockPos(IVec3::new(1, 5, 1))), [own]);
    }
}
