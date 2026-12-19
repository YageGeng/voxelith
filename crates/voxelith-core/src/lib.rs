pub mod aabb;
pub mod block;
pub mod chunk;
// Expose pack loading to both ends of a session.
pub mod content;
pub mod coords;
pub mod raycast;

pub use aabb::Aabb;
pub use block::{BlockId, Face};
pub use chunk::{Chunk, ChunkStorage, CodecError};
pub use content::{BlockDef, BlockRegistry, ContentError};
pub use coords::{
    BlockPos, CHUNK_LAYERS, CHUNK_SIZE, ChunkPos, LocalIndex, WORLD_HEIGHT,
};
// Export the bounded ray alongside its hit so callers can reuse a query.
pub use raycast::{Ray, RayHit};
