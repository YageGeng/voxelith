//! Deterministic terrain generation independent of the rendering engine.

// Waters take their plants before the land around them.
mod aquatic;
mod cache;
mod climate;
mod column;
mod config;
// Keep seasonal overlays separate from immutable terrain.
mod environment;
mod growth;
mod region;
// Loose items and forage keep priority over decorative ground cover.
mod scatter;
mod seed;
// Tree placement and spawn selection both read the cached terrain.
mod spawn;
mod trees;
mod vegetation;

use std::sync::{Arc, OnceLock};

use aquatic::AquaticPatch;
use cache::LruCache;
use column::{ColumnPass, ColumnSites, ColumnTerrain, PoolFields};
use config::{
    Bed, BlockLayers, GenDirection, Growth, Landform, LayerBlock, LayerGate,
    RockGroup, RockStrata, SeaBed, Stratum, TreeSpecies, Trees, Vegetation,
};
pub use config::{WorldGenConfig, WorldGenError};
// Both surface extraction and server edits use the negotiated environment IDs.
pub use environment::{
    ColumnEnvironment, ColumnSurface, EnvironmentBlocks, EnvironmentModel,
};
use glam::{DVec3, IVec2, IVec3};
use growth::Tree;
use region::{RegionFields, RegionMaps, RegionPos};
use seed::{Field2, Field3, NoisePatch, WorldSeed};
use trees::TreeRoot;
use typed_builder::TypedBuilder;
use vegetation::FlowerPatch;
// Shared climate types are exposed by their owning crate.
use voxelith_climate::ClimateGrid;
use voxelith_core::{
    BlockId, BlockPos, CHUNK_LAYERS, CHUNK_SIZE, COLUMN_CELLS, ChunkCells,
    ChunkStorage, LocalIndex, WorldBorder,
};

/// Own the seed-specific fields and share immutable maps across concurrent queries.
#[derive(TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub struct Generator {
    rules: ColumnRules,
    #[builder(default)]
    spawn: OnceLock<DVec3>,
    land_cover: f32,
    fields: RegionFields,
    regions: LruCache<RegionPos, RegionMaps>,
    columns: LruCache<IVec2, ColumnTerrain>,
    // A crown reaches several columns, which would each grow the tree again.
    trees: LruCache<IVec3, Tree>,
}

/// Immutable terrain inputs shared by sampling and decoration, separate from the caches.
#[derive(TypedBuilder)]
struct ColumnRules {
    border: WorldBorder,
    seed: WorldSeed,
    landforms: Vec<Landform>,
    // Custom packs without a wetland never need pool fields or calibration.
    #[builder(default)]
    pools: Option<PoolFields>,
    layers: BlockLayers,
    lakebed: Bed<NoisePatch>,
    seabed: SeaBed<NoisePatch>,
    trees: Trees,
    // Each plant retains its fields and calibrated thresholds for every column.
    vegetation: Vegetation<FlowerPatch, AquaticPatch>,
    density: [Field3; Landform::OCTAVES],
    strata: RockStrata<(Stratum, Field2)>,
}

impl Generator {
    const COLUMN_CAPACITY: usize = 2048;
    const REGION_CAPACITY: usize = 64;
    // The edge of a wide view crosses about two thousand trees.
    const TREE_CAPACITY: usize = 2048;

    /// Borrow the same seeded pack for all stages of a column pass.
    fn rules(&self) -> &ColumnRules {
        &self.rules
    }

    /// Construct all horizontal noise tables once, before the first cache miss.
    pub fn new(seed: i64, border: i32, config: WorldGenConfig) -> Self {
        let seed = WorldSeed(seed);
        let rules = ColumnRules::builder()
            .seed(seed)
            .density(std::array::from_fn(|i| {
                Field3::new(&seed, WorldSeed::DENSITY + i as u32)
            }))
            .strata(config.strata.seeded(seed))
            .border(WorldBorder(border))
            .pools(PoolFields::new(seed, &config.landforms))
            .landforms(config.landforms)
            .layers(config.layers)
            .lakebed(config.lakebed.seeded(seed, WorldSeed::BED_PATCH))
            .seabed(config.seabed.seeded(seed))
            .trees(config.trees)
            .vegetation(config.vegetation.seeded(seed))
            .build();
        Self::builder()
            .rules(rules)
            .land_cover(config.land_cover)
            .columns(LruCache::new(Self::COLUMN_CAPACITY))
            .fields(RegionFields::from(seed))
            .regions(LruCache::new(Self::REGION_CAPACITY))
            .trees(LruCache::new(Self::TREE_CAPACITY))
            .build()
    }

    /// Let a terrain pass keep its region without locking for each block.
    fn region(&self, pos: RegionPos) -> Arc<RegionMaps> {
        self.regions.get_or_build(pos, || {
            self.fields
                .maps(pos, self.land_cover, &self.rules.landforms)
        })
    }

    /// Derive a stable weather seed without sending the terrain seed to clients.
    pub fn climate_seed(&self) -> u64 {
        self.rules.seed.hash(0, 0, 0, WorldSeed::CLIMATE)
    }

    /// Sample all annual fields with a single region cache lookup per column.
    pub fn column_climate(&self, column: IVec2) -> ClimateGrid {
        // Aligned columns fit in one region, including at negative boundaries.
        let origin = column * CHUNK_SIZE;
        let region = self.region((origin.x, origin.y).into());
        let mut data = ClimateGrid {
            temperature: Box::new([0.; COLUMN_CELLS]),
            rainfall: Box::new([0.; COLUMN_CELLS]),
            sea: Box::new([0.; COLUMN_CELLS]),
        };
        for (i, ((temperature, rainfall), sea)) in data
            .temperature
            .iter_mut()
            .zip(data.rainfall.iter_mut())
            .zip(data.sea.iter_mut())
            .enumerate()
        {
            let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
            let cell = region
                .climate(origin.x + i32::from(x), origin.y + i32::from(z));
            *temperature = cell.temperature;
            *rainfall = cell.rainfall;
            *sea = cell.oceanicity();
        }
        data
    }

    /// Reuse a caller's pinned region when it already has a column pass.
    fn cached_column(
        &self,
        column: IVec2,
        build: impl FnOnce() -> ColumnTerrain,
    ) -> Arc<ColumnTerrain> {
        self.columns.get_or_build(column, build)
    }

    /// Query beds and roots without allocating a dense block column.
    fn terrain(&self, column: IVec2) -> Arc<ColumnSites> {
        let raw = self
            .cached_column(column, || ColumnPass::new(self, column).build());
        // Height and root queries never need a dense block buffer.
        Arc::clone(raw.sites(self, column))
    }

    /// Grow a tree for the first column that it reaches.
    fn tree(&self, root: &TreeRoot) -> Arc<Tree> {
        self.trees
            .get_or_build(root.pos, || Tree::new(self.species(root), root))
    }

    /// Return the species that was chosen for a root.
    fn species(&self, root: &TreeRoot) -> &TreeSpecies {
        let species = &self.rules.trees.species;
        species.get(root.species).expect("cached species")
    }

    /// Return chunks from bottom to top, clipping the horizontal walls per block.
    pub fn generate_column(
        &self,
        column: IVec2,
    ) -> [ChunkCells; CHUNK_LAYERS as usize] {
        // Reject remote requests before scaling possibly extreme chunk coordinates.
        let range = self.rules.border.chunk_range();
        if !range.contains(&column.x) || !range.contains(&column.y) {
            return std::array::from_fn(|_| {
                ChunkStorage::Uniform(BlockId::AIR).into()
            });
        }
        ColumnPass::new(self, column).chunks()
    }

    /// Yield one trunk origin and its log ID per tree rooted in this column.
    pub fn tree_roots(
        &self,
        column: IVec2,
    ) -> impl Iterator<Item = (BlockPos, BlockId)> + '_ {
        // Keep the cached sites alive for the iterator without exposing species or seeds.
        let range = self.rules.border.chunk_range();
        let sites = (range.contains(&column.x) && range.contains(&column.y))
            .then(|| self.terrain(column));
        let mut index = 0;
        std::iter::from_fn(move || {
            let root = sites.as_ref()?.roots.get(index)?;
            index += 1;
            Some((BlockPos(root.pos), self.species(root).log))
        })
    }

    /// Return the highest solid block, including frozen lakes, before vegetation.
    pub fn surface_height(&self, x: i32, z: i32) -> i32 {
        if !self
            .rules
            .border
            .contains_block(BlockPos(IVec3::new(x, 0, z)))
        {
            return 0;
        }
        let p = IVec2::new(x, z);
        let size = IVec2::splat(CHUNK_SIZE);
        self.terrain(p.div_euclid(size)).height(p.rem_euclid(size))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use voxelith_core::{BlockRegistry, Content, LocalIndex, WORLD_HEIGHT};

    // Only in-crate tests may mutate validated pack rules for synthetic terrain.
    struct Terrain(WorldGenConfig);

    impl Terrain {
        /// Resolve the bundled materials before isolating individual rules.
        fn load() -> Self {
            let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
            // Match the block IDs assigned by the game loader.
            let registry = Content::load(root).unwrap().blocks;
            Self(WorldGenConfig::load(root, &registry).unwrap())
        }

        /// Keep the lake profile fixed while independently varying the ocean mask.
        fn lake(&self, cover: f32) -> Generator {
            let mut config = self.0.clone();
            config.landforms.retain(|f| f.code == "lakeland");
            // Keep the lakebed below the ice regardless of the sampled noise channel.
            for lake in &mut config.landforms {
                lake.thresholds.fill(1.);
            }
            config.land_cover = cover;
            Generator::new(
                42,
                voxelith_core::WorldBorder::DEFAULT_RADIUS,
                config,
            )
        }
    }

    struct Column([ChunkCells; CHUNK_LAYERS as usize]);

    impl Column {
        /// Read by local horizontal coordinates and absolute elevation.
        fn at(&self, x: u8, y: i32, z: u8) -> BlockId {
            self.0
                .get((y / 32).cast_unsigned() as usize)
                .expect("valid layer")
                .get(LocalIndex::new(x, (y % 32).cast_unsigned() as u8, z))
        }
    }

    /// Force both extremes of the ocean map and check every submerged surface.
    #[test]
    fn salt_vs_fresh() {
        let terrain = Terrain::load();
        let layers = &terrain.0.layers;
        for (cover, water) in
            [(0.0, layers.salt_water), (1.0, layers.fresh_water)]
        {
            let world = terrain.lake(cover);
            let col = Column(world.generate_column(IVec2::ZERO));
            let mut count = 0;
            for x in 0..32 {
                for z in 0..32 {
                    let h = world.surface_height(x.into(), z.into());
                    for y in h + 1..voxelith_core::SEA_LEVEL {
                        assert_eq!(col.at(x, y, z), water);
                        count += 1;
                    }
                }
            }
            assert!(count > 0);
        }
    }

    /// Polar lakes freeze exactly one layer while neighbouring salt water stays liquid.
    #[test]
    fn cold_fresh_water_freezes() {
        let terrain = Terrain::load();
        let layers = &terrain.0.layers;
        let pole = IVec2::new(0, (-30_000_i32).div_euclid(32));
        for (cover, top, below) in [
            (1.0, layers.ice, layers.fresh_water),
            (0.0, layers.salt_water, layers.salt_water),
        ] {
            let world = terrain.lake(cover);
            let col = Column(world.generate_column(pole));
            let y = voxelith_core::SEA_LEVEL - 1;
            let mut checked = 0;
            for x in 0..32 {
                for z in 0..32 {
                    if col.at(x, y - 1, z) == below {
                        assert_eq!(col.at(x, y, z), top);
                        checked += 1;
                    }
                }
            }
            assert!(checked > 0);
        }
    }

    /// A sub-lattice overhang must survive height caching, even over a flooded gap.
    #[test]
    fn density_preserves_undercuts_and_ocean_shift() {
        let mut config = Terrain::load().0;
        // Isolate the density gap from trunks growing on the upper ledge.
        config.trees.species.clear();
        // The air above the ledge measures density before ground cover is added.
        config.vegetation.communities = Box::default();
        config.landforms.truncate(1);
        let form = &mut config.landforms[0];
        // With every dead zone at one, n is exactly 0.5. The narrow peak lies
        // entirely between two Y lattice samples, and equality must stay empty.
        form.thresholds = [1.0; Landform::OCTAVES];
        form.y_keys = [
            (0, 1.0),
            (100, 1.0),
            (101, 0.0),
            (160, 0.0),
            (161, 0.5),
            (162, 1.0),
            (163, 0.5),
            (164, 0.0),
            (384, 0.0),
        ]
        .map(|(y, k)| (y as f32 / WORLD_HEIGHT as f32, k))
        .to_vec();
        for (cover, shift, water) in [
            (1.0, 0, config.layers.fresh_water),
            (0.0, 62, config.layers.salt_water),
        ] {
            config.land_cover = cover;
            let world = Generator::new(
                42,
                voxelith_core::WorldBorder::DEFAULT_RADIUS,
                config.clone(),
            );
            let col = Column(world.generate_column(IVec2::ZERO));
            for x in 0..32 {
                let top = 162 - shift;
                assert_eq!(world.surface_height(x.into(), 0), top);
                assert_eq!(col.at(x, 101 - shift, 0), water);
                for y in [top - 1, top + 1] {
                    assert_eq!(
                        col.at(x, y, 0),
                        if y < voxelith_core::SEA_LEVEL {
                            water
                        } else {
                            BlockId::AIR
                        }
                    );
                }
            }
        }
    }

    /// Isolate the shipped plains curve from coastal sinking and neighbouring hills.
    #[test]
    fn inland_flatlands_stay_close_to_sea_level() {
        let mut config = Terrain::load().0;
        config.land_cover = 1.0;
        config.landforms.retain(|f| f.code == "flatlands");
        assert_eq!(config.landforms.len(), 1);
        for seed in 1..=4 {
            let world = Generator::new(
                seed,
                voxelith_core::WorldBorder::DEFAULT_RADIUS,
                config.clone(),
            );
            for i in 0..16 {
                let [x, z] = [0, 1].map(|axis| {
                    ((WorldSeed(seed).hash(i, 0, 0, axis) % 128) as i32 - 64)
                        * 32
                });
                for dz in 0..32 {
                    for dx in 0..32 {
                        let height = world.surface_height(x + dx, z + dz);
                        assert!(
                            (1..=12)
                                .contains(&(height - voxelith_core::SEA_LEVEL))
                        );
                    }
                }
            }
        }
    }
}
