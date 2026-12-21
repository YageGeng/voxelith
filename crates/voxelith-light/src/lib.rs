//! Client-side sky and block light independent of the renderer and world generator.
mod chunk;
mod propagate;
mod world;

use std::collections::HashSet;

use voxelith_core::{BlockRegistry, ChunkPos, ChunkStorage};

pub use chunk::ChunkLight;
pub use world::WorldLight;

/// Registry-indexed attenuation, occlusion and emission, including a zero entry for air.
#[derive(Clone)]
pub struct LightTables {
    pub opacity: Box<[u8]>,
    /// Covered faces in Face::ALL order. Transmissive cubes use zero.
    pub faces: Box<[u8]>,
    /// Intrinsic block light before applying the opacity override.
    pub emission: Box<[u8]>,
}

impl From<&BlockRegistry> for LightTables {
    /// Use negotiated IDs for all three tables, including built-in air at index zero.
    fn from(registry: &BlockRegistry) -> Self {
        let (opacity, faces, emission): (Vec<_>, Vec<_>, Vec<_>) = registry
            .iter()
            .map(|(_, def)| {
                // Transmissive cubes (including air) attenuate without sealing faces.
                let mask = if def.shape.is_full()
                    && def.light_opacity < ChunkLight::MAX
                {
                    0
                } else {
                    def.shape.covered_faces()
                };
                (def.light_opacity, mask, def.light_emission)
            })
            .collect();
        Self {
            opacity: opacity.into(),
            faces: faces.into(),
            emission: emission.into(),
        }
    }
}

/// The client retains ownership of blocks even while lighting changes.
pub trait BlockSource {
    /// Borrow the current layer, if it is loaded.
    fn chunk(&self, pos: ChunkPos) -> Option<&ChunkStorage>;
}

/// Meshes sampling a changed light value or a newly available neighbour.
#[derive(Default)]
pub struct LightChanges {
    pub chunks: HashSet<ChunkPos>,
}
