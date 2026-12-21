use std::{
    collections::{BTreeMap, HashMap},
    hint::black_box,
    path::Path,
};

use criterion::Criterion;
use glam::{IVec3, Vec3Swizzles};
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, ChunkPos, ChunkStorage, ColormapId,
    Content, LocalIndex, TintSample, WorldBorder,
};
use voxelith_light::{BlockSource, LightTables, WorldLight};
use voxelith_mesh::{
    ColumnTints, MeshBlock, MeshInput, MeshOverlay, PackedTint, UvRect,
};
use voxelith_worldgen::{Generator, WorldGenConfig};

#[derive(Default)]
struct Terrain(HashMap<ChunkPos, ChunkStorage>);

impl Terrain {
    /// Pack only the maps used by the original meadow, including future buried plants.
    fn tints(
        &self,
        center: ChunkPos,
        world: &Generator,
        registry: &BlockRegistry,
    ) -> ColumnTints {
        let climate = world.column_climate(center.0.xz());
        let palette = self.chunk(center).expect("center layer").palette();
        let mut tints = ColumnTints::default();
        for (i, map) in registry.colormaps().iter().enumerate() {
            let id = ColormapId(i as u16);
            if !palette.iter().any(|&block| {
                registry
                    .def(block)
                    .and_then(|def| def.tint)
                    .is_some_and(|tint| tint.colormap == id)
            }) {
                continue;
            }
            // Hold the season fixed so the same cells use the same colors in both runs.
            let season = map.season_at(0.25);
            let mut colors =
                Box::new([PackedTint::default(); voxelith_core::COLUMN_CELLS]);
            for ((color, &mean), &rain) in colors
                .iter_mut()
                .zip(climate.temperature.iter())
                .zip(climate.rainfall.iter())
            {
                *color = map
                    .sample_with(
                        TintSample::builder()
                            .mean_temperature(mean)
                            .rainfall(rain)
                            .season(season)
                            .seasonal_temperature(mean)
                            .build(),
                    )
                    .into();
            }
            tints.colors.push((id, colors));
        }
        tints
    }
}

impl BlockSource for Terrain {
    /// Let the sky engine sample the same generated neighbourhood as the mesher.
    fn chunk(&self, pos: ChunkPos) -> Option<&ChunkStorage> {
        self.0.get(&pos)
    }
}

/// Measure only meshing at spawn and on the same meadow before and after snow.
fn main() {
    let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
    // Keep full pack validation outside the timed loop.
    let registry = Content::load(root).expect("bundled blocks").blocks;
    let config =
        WorldGenConfig::load(root, &registry).expect("bundled terrain");
    let world = Generator::new(0, WorldBorder::DEFAULT_RADIUS, config);
    let spawn = BlockPos(world.spawn_point().floor().as_ivec3()).chunk();
    // Pin a seed-0 meadow with both halves of tall plants in the same layer.
    let grassland = ChunkPos(IVec3::new(68, 5, 4));
    let snow = registry.id("base:snow-layer-3").expect("thin snow");
    // Atlas placement is independent of the measured vertex work.
    let tile = UvRect {
        min: [0.; 2],
        max: [1.; 2],
    };
    let blocks: Vec<_> = registry
        .iter()
        .map(|(id, def)| {
            (id != BlockId::AIR).then(|| {
                let overlay = def.overlay.as_ref().map(|o| MeshOverlay {
                    faces: o.faces,
                    uv: tile,
                    tint: o.tint,
                });
                MeshBlock::new(def, overlay, |_| (tile, 0))
            })
        })
        .collect();
    let mut criterion = Criterion::default().configure_from_args();
    for (name, center, snowy) in [
        ("mesh_spawn", spawn, false),
        ("mesh_temperate_grassland", grassland, false),
        ("mesh_snowy_grassland", grassland, true),
    ] {
        // Prepare an independent, fully lit neighbourhood outside each timed loop.
        let mut terrain = Terrain::default();
        let mut sky = WorldLight::new(LightTables::from(&registry));
        for col in ChunkPos::column_neighborhood(center.0.xz()) {
            terrain.0.extend(
                ChunkPos::column_layers(col).zip(world.generate_column(col)),
            );
        }
        // Sample the real climate before burying plants and outside Criterion's timer.
        let tints = terrain.tints(center, &world, &registry);
        let mut buried = BTreeMap::new();
        if center == grassland {
            let layer = terrain.0.get_mut(&center).expect("generated meadow");
            let cells = layer.to_cells();
            // Seed 0 has 964 roots here. Require at least 800 of 1024 cells
            // to keep the meadow dense without pinning the exact generator output.
            let def = |id| registry.def(id).expect("generated block");
            let plants = cells.iter().filter(|&&id| def(id).buriable()).count();
            println!("{name}: {plants} plants");
            assert!(plants >= 800, "the fixed meadow has become sparse");
            // A missing grass grid silently benchmarks the white fallback.
            let grass = def(registry.id("base:grass-medium").expect("grass"))
                .tint
                .expect("tinted grass");
            assert_ne!(tints.sample(grass.colormap, 0), [1.; 3]);
            if snowy {
                // Cover supported plants before lighting, leaving upper halves exposed.
                for (i, &id) in cells.iter().enumerate() {
                    if def(id).buriable() {
                        let index = LocalIndex(i as u16);
                        buried.insert(index, id);
                        layer.set(index, snow);
                    }
                }
                assert_eq!(buried.len(), plants);
            }
        }
        for col in ChunkPos::column_neighborhood(center.0.xz()) {
            sky.light_column(col, &terrain);
        }
        let positions = MeshInput::neighborhood(center);
        let input = MeshInput::builder()
            .chunks(positions.map(|pos| terrain.chunk(pos)))
            .buried(snowy.then_some(&buried))
            .light(positions.map(|pos| sky.chunk(pos).map(AsRef::as_ref)))
            .blocks(&blocks)
            .tints(&tints)
            .build();
        criterion.bench_function(name, |b| {
            b.iter(|| black_box(&input).mesh_at(center))
        });
    }
    criterion.final_summary();
}
