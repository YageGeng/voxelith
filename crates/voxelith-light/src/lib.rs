//! Client-side sky and block light independent of the renderer and world generator.
mod chunk;
mod propagate;
mod world;

use foldhash::fast::FixedState;
use voxelith_core::{BlockRegistry, ChunkPos, ChunkStorage};

pub use chunk::ChunkLight;
pub use world::WorldLight;

// Use the same fast hash for coordinate lookups in snapshots and edit queues.
type HashMap<K, V> = std::collections::HashMap<K, V, FixedState>;
type HashSet<K> = std::collections::HashSet<K, FixedState>;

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

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{IVec2, IVec3};
    use std::path::Path;
    use voxelith_core::{BlockId, BlockPos, Content, Face, Facing, LocalIndex};

    impl BlockSource for HashMap<ChunkPos, ChunkStorage> {
        /// Let the propagation engine read a complete column of real pack IDs.
        fn chunk(&self, pos: ChunkPos) -> Option<&ChunkStorage> {
            self.get(&pos)
        }
    }

    /// A closed door keeps a dark room dark, and an open one lets the daylight in.
    #[test]
    fn only_open_doors_pass_light() {
        let registry = Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
            .unwrap()
            .blocks;
        let id = |code: &str| registry.id(&format!("base:{code}")).expect(code);
        for facing in Facing::ALL {
            for (lower, lit) in [("door", false), ("door-open", true)] {
                let lower = registry.faced(id(lower), facing).unwrap();
                let upper = registry.def(lower).unwrap().partner.unwrap().block;
                let pos = ChunkPos(IVec3::Y);
                let mut blocks: HashMap<_, _> =
                    ChunkPos::column_layers(IVec2::ZERO)
                        .map(|pos| (pos, ChunkStorage::Uniform(BlockId::AIR)))
                        .collect();
                let layer = blocks.get_mut(&pos).unwrap();
                // A hollow cube of stone around one cell, with the door in one wall.
                let room = IVec3::new(8, 8, 8);
                for cell in 0..5 * 4 * 5 {
                    let at = IVec3::new(cell % 5, cell / 25, cell / 5 % 5);
                    let at = at + room - IVec3::new(2, 1, 2);
                    layer.set(BlockPos(at).local(), id("granite"));
                }
                let normal = Face::from(facing).normal();
                // The way in passes the doorway in the inner layer of the wall.
                for (step, height, block) in [
                    (0, 0, BlockId::AIR),
                    (0, 1, BlockId::AIR),
                    (1, 0, lower),
                    (1, 1, upper),
                    (2, 0, BlockId::AIR),
                    (2, 1, BlockId::AIR),
                ] {
                    let at = room + normal * step + IVec3::Y * height;
                    layer.set(BlockPos(at).local(), block);
                }
                let mut light = WorldLight::new(LightTables::from(&registry));
                light.light_column(IVec2::ZERO, &blocks);
                let inside = LocalIndex::new(8, 8, 8);
                let sky = light.chunk(pos).unwrap().sky(inside);
                assert_eq!(sky > 0, lit, "{facing:?} lit={lit}: {sky}");
            }
        }
    }

    /// Clear and coloured glass transmit the same direct skylight as open air.
    #[test]
    fn glass_roof_transmits_full_skylight() {
        let registry = Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
            .unwrap()
            .blocks;
        let mut blocks: HashMap<_, _> = ChunkPos::column_layers(IVec2::ZERO)
            .map(|pos| (pos, ChunkStorage::Uniform(BlockId::AIR)))
            .collect();
        let pos = ChunkPos(IVec3::Y);
        let layer = blocks.get_mut(&pos).unwrap();
        for (x, code) in [
            (1, "base:glass"),
            (2, "base:glass-black"),
            (3, "base:granite"),
        ] {
            layer.set(LocalIndex::new(x, 8, 0), registry.id(code).expect(code));
        }
        let mut light = WorldLight::new(LightTables::from(&registry));
        light.light_column(IVec2::ZERO, &blocks);
        let sky = |x| light.chunk(pos).unwrap().sky(LocalIndex::new(x, 7, 0));
        assert_eq!(sky(0), ChunkLight::MAX);
        assert_eq!(sky(1), sky(0));
        assert_eq!(sky(2), sky(0));
        assert!(sky(3) < sky(0));
    }
}
