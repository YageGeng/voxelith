use super::harness::Harness;
use bevy::prelude::*;
use std::sync::Arc;
use voxelith_client::ClientChunks;
use voxelith_core::{BlockId, ChunkPos, ChunkStorage, LocalIndex};
use voxelith_protocol::{BlockChanged, ChunkData, TerrainEvent};

/// Draining the only snapshot reader must transfer the packed allocation intact.
#[test]
fn chunk_data_moves_palette_words_into_mirror() {
    let Harness(mut app, _peer) = Harness::new();
    let pos = ChunkPos(IVec3::ZERO);
    let mut storage = ChunkStorage::Uniform(BlockId::AIR);
    storage.set(LocalIndex(1), BlockId(1));
    let storage = Arc::new(storage);
    app.world_mut().write_message(TerrainEvent::Data(ChunkData {
        pos,
        storage: Arc::clone(&storage),
    }));
    app.update();
    let chunks = app.world().resource::<ClientChunks>();
    assert!(Arc::ptr_eq(&storage, chunks.snapshot(pos).unwrap()));
    assert!(app.world().resource::<Messages<TerrainEvent>>().is_empty());
}

/// An edit must not mutate an earlier version still held by a mesh worker.
#[test]
fn edits_preserve_shared_snapshots() {
    let Harness(mut app, _peer) = Harness::new();
    let pos = ChunkPos(IVec3::ZERO);
    let old = Arc::new(ChunkStorage::Uniform(BlockId::AIR));
    // Keep the original handle while the mirror processes a real snapshot and edit.
    app.world_mut().write_message(TerrainEvent::Data(ChunkData {
        pos,
        storage: Arc::clone(&old),
    }));
    app.update();
    assert!(Arc::ptr_eq(
        &old,
        app.world()
            .resource::<ClientChunks>()
            .snapshot(pos)
            .unwrap()
    ));
    app.world_mut()
        .write_message(TerrainEvent::Edit(BlockChanged {
            pos: pos.origin(),
            block: BlockId(1),
        }));
    app.update();
    let cell = pos.origin().local();
    assert_eq!(old.get(cell), BlockId::AIR);
    assert_eq!(
        app.world()
            .resource::<ClientChunks>()
            .snapshot(pos)
            .unwrap()
            .get(cell),
        BlockId(1)
    );
}
