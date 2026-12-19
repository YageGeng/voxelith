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
// Expose tint sampling and render metadata to both the mesher and the client.
pub use content::{
    BlockDef, BlockRegistry, BlockTint, Colormap, ColormapId, ContentError,
    RenderLayer, SeasonTint, TintSample,
};
pub use coords::{
    BlockPos, CELL_COUNT, CHUNK_LAYERS, CHUNK_SIZE, COLUMN_CELLS, ChunkPos,
    LocalIndex, WORLD_HEIGHT, WorldBorder,
};
// Export the bounded ray alongside its hit so callers can reuse a query.
pub use raycast::{Ray, RayHit};

/// Clamp and ease a unit fraction. This owner-less cubic is pure math shared
/// by terrain and tinting (f32) and the clock and sun (f64).
pub fn smoothstep<T: num_traits::Float>(x: T) -> T {
    let t = x.clamp(T::zero(), T::one());
    let two = T::one() + T::one();
    t * t * (two + T::one() - two * t)
}
