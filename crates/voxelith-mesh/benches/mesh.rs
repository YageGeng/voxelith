use std::{collections::HashMap, hint::black_box, path::Path};

use criterion::Criterion;
use glam::{IVec2, Vec3Swizzles};
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, ChunkPos, ChunkStorage, Content,
    WorldBorder,
};
use voxelith_light::{BlockSource, LightTables, WorldLight};
use voxelith_mesh::{ColumnTints, MeshBlock, MeshInput, MeshOverlay, UvRect};
use voxelith_worldgen::{Generator, WorldGenConfig};

#[derive(Default)]
struct Terrain(HashMap<ChunkPos, ChunkStorage>);

impl BlockSource for Terrain {
    /// Let the sky engine sample the same generated neighbourhood as the mesher.
    fn chunk(&self, pos: ChunkPos) -> Option<&ChunkStorage> {
        self.0.get(&pos)
    }
}

/// Measure only meshing at spawn, with the surrounding terrain generated once.
fn main() {
    let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
    // Keep full pack validation outside the timed loop.
    let registry = Content::load(root).expect("bundled blocks").blocks;
    let config =
        WorldGenConfig::load(root, &registry).expect("bundled terrain");
    let world = Generator::new(0, WorldBorder::DEFAULT_RADIUS, config);
    let center = BlockPos(world.spawn_point().floor().as_ivec3()).chunk();
    let mut terrain = Terrain::default();
    // Match production attenuation and covered-face rules for every block.
    let mut sky = WorldLight::new(LightTables::from(&registry));
    for z in -1..=1 {
        for x in -1..=1 {
            let col = center.0.xz() + IVec2::new(x, z);
            terrain.0.extend(
                ChunkPos::column_layers(col).zip(world.generate_column(col)),
            );
            sky.light_column(col, &terrain);
        }
    }
    // Atlas placement is independent of the measured vertex work.
    let tile = UvRect {
        min: [0.; 2],
        max: [1.; 2],
    };
    let blocks: Vec<_> = registry
        .iter()
        .map(|(id, def)| {
            (id != BlockId::AIR).then(|| {
                MeshBlock::builder()
                    .layer(def.render)
                    .shape(def.shape.clone())
                    // Only solid full cubes contribute ambient occlusion.
                    .occluder(def.solid && def.shape.is_full())
                    .light_opacity(def.light_opacity)
                    .random_rotation(def.random_rotation)
                    .overlay(def.overlay.as_ref().map(|o| MeshOverlay {
                        faces: o.faces,
                        uv: tile,
                        tint: o.tint,
                    }))
                    .tint(def.tint)
                    .uvs([tile; 6])
                    // Generated terrain has no per-box overrides.
                    .frames([0; 6]).parts(vec![None; def.shape.boxes().len()].into())
                    .build()
            })
        })
        .collect();
    let tints = ColumnTints::default();
    let positions = MeshInput::neighborhood(center);
    let input = MeshInput::builder()
        .chunks(positions.map(|pos| terrain.chunk(pos)))
        .light(positions.map(|pos| sky.chunk(pos).map(AsRef::as_ref)))
        .blocks(&blocks)
        .tints(&tints)
        .build();
    let mut criterion = Criterion::default().configure_from_args();
    criterion.bench_function("mesh_spawn", |b| {
        b.iter(|| black_box(&input).mesh_at(center))
    });
    criterion.final_summary();
}
