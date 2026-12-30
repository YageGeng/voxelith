//! Deterministic terrain generation independent of the rendering engine.

// Waters take their plants before the land around them.
mod aquatic;
// Everything that covers several columns is a rectangle of the land.
mod area;
mod cache;
// Caves cut through the bare land before anything grows on it.
mod caves;
mod climate;
mod column;
mod config;
// Keep seasonal overlays separate from immutable terrain.
mod environment;
// Old and new buildings look for their land in the same way.
mod footing;
// Whoever fells a tree has to know which cells are its own.
mod grown;
mod growth;
// Ore lies in the rock before anything grows or stands on the ground.
mod lodes;
// Whoever keeps a column in use keeps this as well, and never has to generate it again.
mod native;
mod outcrop;
mod region;
// Old buildings stand between the trees, and everything smaller grows around them.
mod ruins;
// Loose items and forage keep priority over decorative ground cover.
mod scatter;
mod seed;
// People still live in these, and keep the land around them for themselves.
mod settlements;
// Tree placement and spawn selection both read the cached terrain.
mod spawn;
mod trees;
mod vegetation;
// Herds follow the finished terrain and never change it.
mod wildlife;

use std::sync::{Arc, OnceLock};

use aquatic::AquaticPatch;
use cache::LruCache;
pub use caves::Cave;
use column::{ColumnPass, ColumnSites, ColumnTerrain, PoolFields, Tile};
use config::{
    Bed, BlockLayers, Caves, Deposit, GenDirection, Growth, Landform,
    LayerBlock, LayerGate, Ores, RockGroup, RockStrata, Ruins, SeaBed,
    Settlements, SpawnRules, Stratum, TreeSpecies, Trees, Vegetation,
};
pub use config::{OreId, WorldGenConfig, WorldGenError};
// Both surface extraction and server edits use the negotiated environment IDs.
pub use environment::{
    ColumnEnvironment, ColumnSurface, EnvironmentBlocks, EnvironmentModel,
    PastWeather, SnowHistory, SnowSpot,
};
use glam::{DVec3, IVec2, IVec3};
pub use grown::GrownTree;
use growth::Tree;
use lodes::{Lode, LodeSite, OreBlocks, OreField};
pub use native::Native;
use region::{RegionFields, RegionMaps, RegionPos};
use ruins::Ruin;
use seed::{Field2, Field3, NoisePatch, WorldSeed};
pub use settlements::Estate;
use settlements::{Plot, PlotKey};
use trees::TreeRoot;
use typed_builder::TypedBuilder;
use vegetation::FlowerPatch;
// Shared climate types are exposed by their owning crate.
use voxelith_climate::{ClimateGrid, StartSeason};
use voxelith_core::{
    Abundance, BlockId, BlockPos, CHUNK_LAYERS, CHUNK_SIZE, COLUMN_CELLS,
    ChunkCells, ChunkStorage, ColumnPos, LocalIndex, WorldBorder,
};
pub use wildlife::Den;

/// Own the seed-specific fields and share immutable maps across concurrent queries.
#[derive(TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub struct Generator {
    rules: ColumnRules,
    #[builder(default)]
    spawn: OnceLock<DVec3>,
    land_cover: f32,
    fields: RegionFields,
    regions: LruCache<RegionPos, Arc<RegionMaps>>,
    // The land without any caves, which decides where they run.
    reliefs: LruCache<ColumnPos, Arc<ColumnTerrain>>,
    // The same for places around which nobody needs whole columns.
    tiles: LruCache<Tile, Arc<ColumnTerrain>>,
    // One system or none for each square of the grid.
    caves: LruCache<IVec2, Option<Arc<Cave>>>,
    columns: LruCache<ColumnPos, Arc<ColumnTerrain>>,
    // A crown reaches several columns, which would each grow the tree again.
    trees: LruCache<IVec3, Arc<Tree>>,
    // A lode often lies in several columns as well. Most sites turn out to have none.
    lodes: LruCache<LodeSite, Option<Arc<Lode>>>,
    // One ruin or none for each square, if its plan ever gets near anybody.
    ruins: LruCache<IVec2, Option<Arc<Ruin>>>,
    // The places of one square for a kind of settlement, with whoever lives there.
    plots: LruCache<PlotKey, Arc<Plot>>,
}

/// Immutable terrain inputs shared by sampling and decoration, separate from the caches.
#[derive(TypedBuilder)]
struct ColumnRules {
    border: WorldBorder,
    seed: WorldSeed,
    /// Decides what is ripe around the spawn, but never changes the terrain.
    #[builder(default)]
    start: StartSeason,
    landforms: Vec<Landform>,
    // Custom packs without a wetland never need pool fields or calibration.
    #[builder(default)]
    pools: Option<PoolFields>,
    layers: BlockLayers,
    spawn: SpawnRules,
    deposits: Box<[(Deposit, NoisePatch)]>,
    lakebed: Bed<NoisePatch>,
    seabed: SeaBed<NoisePatch>,
    trees: Trees,
    #[builder(default)]
    ores: Option<Ores<OreField>>,
    #[builder(default)]
    ore_blocks: OreBlocks,
    /// How many lodes there are. No reading of the ore density tells about it.
    #[builder(default)]
    abundance: Abundance,
    #[builder(default)]
    ruins: Option<Ruins>,
    #[builder(default)]
    settlements: Option<Settlements>,
    #[builder(default)]
    caves: Option<(Caves, Field3)>,
    // Each plant retains its fields and calibrated thresholds for every column.
    vegetation: Vegetation<FlowerPatch, AquaticPatch>,
    density: [Field3; Landform::OCTAVES],
    strata: RockStrata<(Stratum, Field2)>,
}

impl Generator {
    const COLUMN_CAPACITY: usize = 2048;
    // A cave comes near about a hundred of them, and its lodes a few more.
    const TILE_CAPACITY: usize = 2048;
    const REGION_CAPACITY: usize = 64;
    // A wide view comes near up to 25 squares, and there can be several of them.
    const CAVE_CAPACITY: usize = 256;
    // The edge of a wide view crosses about two thousand trees.
    const TREE_CAPACITY: usize = 2048;
    // About as many sites pass their draw in the same area.
    const LODE_CAPACITY: usize = 2048;
    // The edge of a wide view crosses about a hundred squares.
    const RUIN_CAPACITY: usize = 512;
    // A wide view crosses a few squares of each kind, and the way to the nearest village can
    // take 25 more.
    const PLOT_CAPACITY: usize = 256;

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
            .spawn(config.spawn)
            .deposits(
                (WorldSeed::DEPOSIT_PATCH..)
                    .zip(config.deposits)
                    .map(|(channel, deposit)| {
                        let size = deposit.patch;
                        (deposit, NoisePatch::new(seed, channel, size))
                    })
                    .collect(),
            )
            .lakebed(config.lakebed.seeded(seed, WorldSeed::BED_PATCH))
            .seabed(config.seabed.seeded(seed))
            .trees(config.trees)
            .ore_blocks(config.ores.as_ref().into_iter().collect())
            .ores(config.ores.map(|ores| ores.seeded(seed)))
            .ruins(config.ruins)
            .settlements(config.settlements)
            .caves(
                config
                    .caves
                    .map(|it| (it, Field3::new(&seed, WorldSeed::CAVE_WAVE))),
            )
            .vegetation(config.vegetation.seeded(seed))
            .build();
        Self::builder()
            .rules(rules)
            .land_cover(config.land_cover)
            .reliefs(LruCache::new(Self::COLUMN_CAPACITY))
            .tiles(LruCache::new(Self::TILE_CAPACITY))
            .caves(LruCache::new(Self::CAVE_CAPACITY))
            .columns(LruCache::new(Self::COLUMN_CAPACITY))
            .fields(RegionFields::from(seed))
            .regions(LruCache::new(Self::REGION_CAPACITY))
            .trees(LruCache::new(Self::TREE_CAPACITY))
            .lodes(LruCache::new(Self::LODE_CAPACITY))
            .ruins(LruCache::new(Self::RUIN_CAPACITY))
            .plots(LruCache::new(Self::PLOT_CAPACITY))
            .build()
    }

    /// Look for a spawn with enough to eat in the season in which this world begins.
    pub fn starting_in(mut self, start: StartSeason) -> Self {
        self.rules.start = start;
        self.spawn = OnceLock::new();
        self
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
        self.rules.seed.at(IVec2::ZERO, 0).hash(WorldSeed::CLIMATE)
    }

    /// Sample all annual fields with a single region cache lookup per column.
    pub fn column_climate(&self, column: ColumnPos) -> ClimateGrid {
        // Aligned columns fit in one region, including at negative boundaries.
        let origin = column.origin();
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

    /// Shape the land of a column as it is without any caves.
    ///
    /// Caves run where this land and the lodes in it allow, so neither of them may ask for
    /// [`column`](Self::column), which would wait for the very same cave.
    fn relief(&self, column: ColumnPos) -> Arc<ColumnTerrain> {
        self.reliefs
            .get_or_build(column, || ColumnPass::new(self, column).build())
    }

    /// Shape the bare terrain of a column for the first of all passes that ask for it.
    fn column(&self, column: ColumnPos) -> Arc<ColumnTerrain> {
        self.columns.get_or_build(column, || {
            let relief = self.relief(column);
            match self.cave(column) {
                Some(cave) => relief.hollowed(&cave, column),
                None => relief.solid(),
            }
        })
    }

    /// Query beds and roots without allocating a dense block column.
    fn terrain(&self, column: ColumnPos) -> Arc<ColumnSites> {
        // Only an opening changes the ground, so most queries never wait for a cave.
        let terrain = match self.opening(column) {
            Some(_) => self.column(column),
            None => self.relief(column),
        };
        Arc::clone(terrain.sites(self, column))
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
        column: ColumnPos,
    ) -> [ChunkCells; CHUNK_LAYERS as usize] {
        // Reject remote requests before scaling possibly extreme chunk coordinates.
        if !self.rules.border.contains_column(column) {
            return std::array::from_fn(|_| {
                ChunkStorage::Uniform(BlockId::AIR).into()
            });
        }
        ColumnPass::new(self, column).chunks()
    }

    /// Yield one trunk origin and its log ID per tree rooted in this column.
    pub fn tree_roots(
        &self,
        column: ColumnPos,
    ) -> impl Iterator<Item = (BlockPos, BlockId)> + '_ {
        // Keep the cached sites alive for the iterator without exposing species or seeds.
        let border = self.rules.border;
        let sites =
            border.contains_column(column).then(|| self.terrain(column));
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
        let column = BlockPos::level(p).column();
        self.terrain(column).height(p.rem_euclid(size))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{area::IRect, column::Surface, trees::TreeRoot};
    use std::{path::Path, sync::LazyLock};
    use voxelith_core::{
        BlockRegistry, Content, LocalIndex, WORLD_HEIGHT, WorldBorder,
    };

    /// The bundled blocks beside the terrain rules that refer to them.
    pub(crate) struct Bundled {
        pub registry: BlockRegistry,
        pub config: WorldGenConfig,
    }

    impl Bundled {
        /// Resolve the pack as the server does. Only tests may change its validated rules.
        pub(crate) fn load() -> Self {
            static CONFIG: LazyLock<WorldGenConfig> = LazyLock::new(|| {
                let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
                WorldGenConfig::load(root, &Bundled::pack().blocks).unwrap()
            });
            Self {
                registry: Self::pack().blocks.clone(),
                config: CONFIG.clone(),
            }
        }

        /// Load the bundled pack once for all tests.
        pub(crate) fn pack() -> &'static Content {
            static PACK: LazyLock<Content> = LazyLock::new(|| {
                Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
                    .unwrap()
            });
            &PACK
        }

        /// Look up a block of the base pack by its short name.
        pub(crate) fn id(&self, name: &str) -> BlockId {
            self.registry.id(&format!("base:{name}")).expect(name)
        }

        /// Seed a world without walls in reach, with its own caches.
        pub(crate) fn world(&self, seed: i64) -> Generator {
            Generator::new(
                seed,
                WorldBorder::DEFAULT_RADIUS,
                self.config.clone(),
            )
        }
    }

    /// Flat ground of one climate around the origin, instead of a landscape.
    pub(crate) struct Grove {
        pub pack: Bundled,
        pub surface: Surface,
        /// The only place with a forest, if the rest has none.
        pub lone_root: Option<IVec2>,
    }

    impl Grove {
        const BORDER: i32 = CHUNK_SIZE - 1;

        /// Control surface climate independently of the world seed and the ocean mask.
        pub(crate) fn load() -> Self {
            let mut pack = Bundled::load();
            // Those would run through the land that the seed has here, not through this one.
            pack.config.caves = None;
            Self {
                pack,
                lone_root: None,
                surface: Surface::builder()
                    .y(voxelith_core::SEA_LEVEL + 6)
                    .temperature(6.0)
                    .rainfall(0.8)
                    .forest(1.0)
                    .build(),
            }
        }

        /// Leave only a trunk of three logs, for tests that add their own leaves.
        pub(crate) fn shrink(tree: &mut TreeSpecies) {
            let growth = &mut tree.growth;
            growth.height = (3, 3);
            growth.lean = 0.;
            growth.flare = 0;
            growth.tip = 0.;
            growth.spire = 0;
            growth.stilts = None;
            growth.limbs.from = 1.;
            growth.limbs.length = [0.; 3];
            growth.pads.radius = (0.5, 0.5);
        }

        /// Preload four flat columns sharing the origin, with a clipped outer rim.
        pub(crate) fn world(&self, seed: i64) -> Generator {
            let world =
                Generator::new(seed, Self::BORDER, self.pack.config.clone());
            for z in -1..=0 {
                for x in -1..=0 {
                    let column = ColumnPos::new(x, z);
                    world.reliefs.get_or_build(column, || {
                        let mut surfaces = vec![self.surface; COLUMN_CELLS];
                        if let Some(root) = self.lone_root {
                            let local = root - column.origin();
                            if local.min_element() >= 0
                                && local.max_element() < CHUNK_SIZE
                            {
                                surfaces[LocalIndex::column_index(
                                    local.x.cast_unsigned() as u8,
                                    local.y.cast_unsigned() as u8,
                                )]
                                .forest = 1.0;
                            }
                        }
                        ColumnTerrain::new(surfaces, Vec::new())
                    });
                }
            }
            world
        }

        /// Request one joint reference area spanning both sides of each seam.
        pub(crate) fn roots(&self, world: &Generator) -> Vec<TreeRoot> {
            world.roots_near(IRect {
                min: IVec2::splat(-Self::BORDER),
                max: IVec2::splat(Self::BORDER - 1),
            })
        }
    }

    impl Bundled {
        /// Keep the lake profile fixed while independently varying the ocean mask.
        fn lake(&mut self, cover: f32) -> Generator {
            self.config.landforms.retain(|f| f.code == "lakeland");
            // Keep the lakebed below the ice regardless of the sampled noise channel.
            for lake in &mut self.config.landforms {
                lake.thresholds.fill(1.);
            }
            self.config.land_cover = cover;
            self.world(42)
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
        let mut pack = Bundled::load();
        let BlockLayers {
            salt_water,
            fresh_water,
            ..
        } = pack.config.layers;
        for (cover, water) in [(0.0, salt_water), (1.0, fresh_water)] {
            let world = pack.lake(cover);
            let col = Column(world.generate_column(ColumnPos::default()));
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
        let mut pack = Bundled::load();
        let BlockLayers {
            salt_water,
            fresh_water,
            ice,
            ..
        } = pack.config.layers;
        let pole = ColumnPos::new(0, (-30_000_i32).div_euclid(32));
        for (cover, top, below) in
            [(1.0, ice, fresh_water), (0.0, salt_water, salt_water)]
        {
            let world = pack.lake(cover);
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
        let mut pack = Bundled::load();
        let config = &mut pack.config;
        // Isolate the density gap from trunks growing on the upper ledge.
        config.trees.species.clear();
        // The air above the ledge measures density before ground cover is added.
        config.vegetation.communities = Box::default();
        config.layers.forage = None;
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
            pack.config.land_cover = cover;
            let world = pack.world(42);
            let col = Column(world.generate_column(ColumnPos::default()));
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
        let mut pack = Bundled::load();
        pack.config.land_cover = 1.0;
        pack.config.landforms.retain(|f| f.code == "flatlands");
        // The mouth of a cave says nothing about the curve.
        pack.config.caves = None;
        assert_eq!(pack.config.landforms.len(), 1);
        for seed in 1..=4 {
            let world = pack.world(seed);
            for i in 0..16 {
                let draw = WorldSeed(seed).at(IVec2::X * i, 0);
                let [x, z] = [0, 1]
                    .map(|axis| ((draw.hash(axis) % 128) as i32 - 64) * 32);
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
