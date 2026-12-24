//! Cache the terrain surface and only those holes that a heightmap loses.
mod beds;
mod density;
mod layers;
// Wetlands need the original density heights on both sides of each seam.
mod pools;
mod strata;

use glam::{IVec2, IVec3};
use std::{
    collections::BTreeMap,
    sync::{Arc, OnceLock},
};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, CELL_COUNT, CHUNK_LAYERS, CHUNK_SIZE, COLUMN_CELLS,
    ChunkCells, ChunkStorage, LocalIndex, WORLD_HEIGHT,
};

use crate::{Generator, region::RegionMaps, trees::TreeRoot};
use beds::Outcrop;
use density::Profile;
pub(super) use pools::PoolFields;

/// Cache the dominant landform alongside the climate at the rock surface.
#[derive(Clone, Copy, TypedBuilder)]
pub(super) struct Surface {
    // Cache exact conditions for both root selection and surface cover.
    pub(super) y: i32,
    pub(super) temperature: f32,
    pub(super) rainfall: f32,
    pub(super) forest: f32,
    // Index zero is the map's fallback when no landform qualifies.
    #[builder(default)]
    pub(super) landform: u8,
    // Raised pools have their own waterline, independent of sea-level flooding.
    #[builder(default)]
    pub(super) pool_depth: u8,
    // What rocks or a reef put in place of the common floor of the sea.
    #[builder(default)]
    cover: Option<(BlockId, u8)>,
    // By the sea water is salt and the shore a beach.
    #[builder(default)]
    seaside: bool,
}

impl Surface {
    /// Reuse the density profile so surface rules need no second map lookup.
    ///
    /// Rocks stand on the finished floor, but never higher than the world.
    fn at(profile: &Profile<'_>, floor: i32, outcrop: Outcrop) -> Self {
        let climate = &profile.climate;
        let y = (floor + i32::from(outcrop.rise)).min(WORLD_HEIGHT - 1);
        Self::builder()
            .y(y)
            .landform(profile.form.dominant)
            .temperature(climate.temperature_at(y))
            .rainfall(climate.rainfall)
            .forest(climate.forest_at(y))
            .cover(outcrop.cover)
            .seaside(climate.is_seaside())
            .build()
    }

    /// Describe the top of blocks that stand in the water on this surface.
    pub(super) fn raised(mut self, height: u8) -> Self {
        self.y += i32::from(height);
        // The waterline of a raised pool stays where it is.
        self.pool_depth = self.pool_depth.saturating_sub(height);
        self
    }
}

/// The dense cells of a column while it is decorated, numbered like those of its chunks.
pub(crate) struct ColumnCells {
    /// The sky stays unallocated until something reaches it.
    pub(crate) blocks: Vec<BlockId>,
    /// Water keeps its cell, so whatever stands in it is recorded beside the blocks.
    pub(crate) inner: BTreeMap<usize, BlockId>,
}

impl From<Vec<BlockId>> for ColumnCells {
    /// Start with nothing in the water.
    fn from(blocks: Vec<BlockId>) -> Self {
        Self {
            blocks,
            inner: BTreeMap::new(),
        }
    }
}

impl From<ColumnCells> for [ChunkCells; CHUNK_LAYERS as usize] {
    /// Pack the layers in storage order and hand each its share of the inner blocks.
    fn from(cells: ColumnCells) -> Self {
        let (layers, _) = cells.blocks.as_chunks::<CELL_COUNT>();
        let mut inner = cells.inner.into_iter().peekable();
        std::array::from_fn(|layer| {
            let storage = layers.get(layer).map_or(
                ChunkStorage::Uniform(BlockId::AIR),
                ChunkStorage::from_cells,
            );
            let within = |cell: &(usize, _)| cell.0 / CELL_COUNT == layer;
            let table = std::iter::from_fn(|| inner.next_if(within))
                .map(|(i, id)| (LocalIndex((i % CELL_COUNT) as u16), id));
            ChunkCells {
                storage: storage.into(),
                inner: Arc::new(table.collect()),
            }
        })
    }
}

/// Scatter and vegetation share the same vertical addressing and lazy sky allocation.
pub(super) struct SurfaceSite<'a> {
    pub(super) surface: &'a Surface,
    pub(super) ground: usize,
}

impl<'a> SurfaceSite<'a> {
    /// Exclude missing surfaces and the ceiling before computing a dense index.
    pub(super) fn new(surface: &'a Surface, index: usize) -> Option<Self> {
        (0..WORLD_HEIGHT - 1).contains(&surface.y).then(|| Self {
            surface,
            ground: surface.y.cast_unsigned() as usize * COLUMN_CELLS + index,
        })
    }

    /// Address the cell at a height above this surface, where one touches the ground.
    pub(super) fn above(&self, height: usize) -> usize {
        self.ground + height * COLUMN_CELLS
    }

    /// Reject water, trees and earlier placements before scanning soil or canopy.
    pub(super) fn vacant(&self, cells: &[BlockId]) -> bool {
        // Unallocated sky is air until a successful placement extends the column.
        cells
            .get(self.above(1))
            .is_none_or(|id| *id == BlockId::AIR)
    }

    /// Place into a free cell above this surface without moving the ground index.
    pub(super) fn place_above(
        &self,
        cells: &mut Vec<BlockId>,
        height: usize,
        block: BlockId,
    ) -> bool {
        // Check the real height before extending the column across a chunk seam.
        let remaining =
            (WORLD_HEIGHT - self.surface.y).cast_unsigned() as usize;
        if !(1..remaining).contains(&height) {
            return false;
        }
        let target = self.above(height);
        if target >= cells.len() {
            cells.resize((target / CELL_COUNT + 1) * CELL_COUNT, BlockId::AIR);
        }
        let cell = cells.get_mut(target).expect("in-world surface site");
        if *cell != BlockId::AIR {
            return false;
        }
        *cell = block;
        true
    }
}

/// Borrow generator inputs and pin the padded maps throughout one column operation.
pub(crate) struct ColumnPass<'a> {
    pub(crate) world: &'a Generator,
    region: Arc<RegionMaps>,
    pub(crate) origin: IVec2,
}

/// Air runs below the highest solid cell, sorted by horizontal index then Y.
struct Gap {
    index: u16,
    start: u16,
    end: u16,
}

pub(crate) struct ColumnTerrain {
    // Publish the uncarved terrain before a pool can ask for a neighbouring rim.
    surfaces: Arc<[Surface]>,
    gaps: Vec<Gap>,
    sites: OnceLock<Arc<ColumnSites>>,
}

/// Both height queries and neighbouring tree passes use the same finished beds.
pub(crate) struct ColumnSites {
    surfaces: Arc<[Surface]>,
    // Replay only the carved sites when materializing a dense block column.
    pools: Vec<u16>,
    pub(super) roots: Vec<TreeRoot>,
}

impl ColumnTerrain {
    const HEIGHT: usize = WORLD_HEIGHT as usize;
}

impl ColumnSites {
    /// Include frozen lake ice in height queries while preserving the lakebed.
    pub(super) fn height(&self, local: IVec2) -> i32 {
        let index = LocalIndex::column_index(
            local.x.cast_unsigned() as u8,
            local.y.cast_unsigned() as u8,
        );
        let surface = self.surfaces.get(index).expect("local horizontal index");
        if surface.frozen() {
            voxelith_core::SEA_LEVEL - 1
        } else {
            surface.y.max(0)
        }
    }
}

impl<'a> ColumnPass<'a> {
    /// Pin one region even when the column touches its positive edge.
    pub(crate) fn new(world: &'a Generator, column: IVec2) -> Self {
        let origin = column * CHUNK_SIZE;
        let region = world.region((origin.x, origin.y).into());
        Self {
            world,
            region,
            origin,
        }
    }

    /// Locate one of the vertical lines of this column in the world.
    pub(crate) fn position(&self, index: usize) -> IVec2 {
        let (x, _, z) = LocalIndex::from_column(index, 0).xyz();
        self.origin + IVec2::new(x.into(), z.into())
    }

    /// Share grid ownership and border clipping across trees, loose items and forage.
    pub(crate) fn jittered_sites(
        &self,
        spacing: i32,
        channels: [u32; 2],
    ) -> impl Iterator<Item = (IVec2, usize)> {
        let rules = self.world.rules();
        let min = self.origin;
        let max = min + IVec2::splat(CHUNK_SIZE - 1);
        let start = min.div_euclid(IVec2::splat(spacing));
        let end = max.div_euclid(IVec2::splat(spacing));
        (start.y..=end.y).flat_map(move |z| {
            (start.x..=end.x).filter_map(move |x| {
                // Wide intermediates keep even very large pack spacings in range.
                let jitter = channels.map(|channel| {
                    (rules.seed.hash(x.into(), 0, z.into(), channel)
                        % u64::from(spacing.cast_unsigned()))
                        as i64
                });
                let p = IVec2::new(x, z).as_i64vec2() * i64::from(spacing)
                    + glam::I64Vec2::from_array(jitter);
                if p.cmplt(min.as_i64vec2()).any()
                    || p.cmpgt(max.as_i64vec2()).any()
                {
                    return None;
                }
                let p = p.as_ivec2();
                let pos = BlockPos(IVec3::new(p.x, 0, p.y));
                rules
                    .border
                    .contains_block(pos)
                    .then(|| (p, pos.local().column()))
            })
        })
    }

    /// Prepare each profile once so the lattice and local tests share blends.
    fn profiles(&self) -> Vec<Profile<'a>> {
        let rules = self.world.rules();
        (0..COLUMN_CELLS)
            .map(|i| {
                let p = self.position(i);
                let climate = self.region.climate(p.x, p.y);
                let form = self.region.landform(&rules.landforms, p);
                Profile::new(climate, form)
            })
            .collect()
    }

    /// Trim each vertical scan to its shifted density ceiling before encoding holes.
    pub(super) fn build(&self) -> ColumnTerrain {
        let profiles = self.profiles();
        let lattice = self.lattice(&profiles);
        let mut surfaces = Vec::with_capacity(COLUMN_CELLS);
        let mut gaps = Vec::new();
        for (index, profile) in profiles.into_iter().enumerate() {
            let (x, _, z) = LocalIndex::from_column(index, 0).xyz();
            let solid = lattice.solids(x.into(), z.into(), &profile);
            let y = solid
                .iter()
                .take(profile.limit)
                .rposition(|&s| s)
                .map_or(-1, |i| i as i32);
            // Encode holes, not a second dense copy of each solid column.
            // No holes are possible below the guaranteed solid floor.
            let mut start = profile.floor;
            for (i, &filled) in solid
                .iter()
                .take((y + 1).cast_unsigned() as usize)
                .enumerate()
                .skip(profile.floor)
            {
                if filled {
                    if start < i {
                        gaps.push(Gap {
                            index: surfaces.len() as u16,
                            start: start as u16,
                            end: i as u16,
                        });
                    }
                    start = i + 1;
                }
            }
            let outcrop = self.world.rules().seabed.outcrop(
                self.position(index),
                &profile.climate,
                y,
            );
            surfaces.push(Surface::at(&profile, y, outcrop));
        }
        self.terrain_from(surfaces, gaps)
    }

    /// Defer roots until pool rims can safely read neighbouring cached terrain.
    fn terrain_from(
        &self,
        surfaces: Vec<Surface>,
        gaps: Vec<Gap>,
    ) -> ColumnTerrain {
        ColumnTerrain {
            surfaces: surfaces.into(),
            gaps,
            sites: OnceLock::new(),
        }
    }

    /// Stage one Z row of vertical profiles so each layer receives contiguous writes.
    #[expect(
        clippy::indexing_slicing,
        reason = "each row spans one chunk width and heights come from the fixed density array"
    )]
    fn terrain_cells(&self, terrain: &ColumnTerrain) -> Vec<BlockId> {
        const WIDTH: usize = CHUNK_SIZE as usize;
        let rules = self.world.rules();
        let strata = rules.strata.sample(self.origin);
        // Reserve the column once but initialize only chunks reached by terrain.
        let mut cells =
            Vec::with_capacity(COLUMN_CELLS * ColumnTerrain::HEIGHT);
        let mut lines = [[BlockId::AIR; ColumnTerrain::HEIGHT]; WIDTH];
        let mut gaps = terrain.gaps.iter().peekable();
        let (rows, _) = terrain.surfaces.as_chunks::<WIDTH>();
        for (z, row) in rows.iter().enumerate() {
            let start = z * WIDTH;
            let mut ends = [0; WIDTH];
            for (x, surface) in row.iter().enumerate() {
                let index = start + x;
                let top = (surface.y + 1).cast_unsigned() as usize;
                let end = top.max(voxelith_core::SEA_LEVEL as usize);
                let line = &mut lines[x][..end];
                line[..top].fill(rules.strata.base_rock);
                line[top..].fill(BlockId::AIR);
                // Consume gaps in index order even for clipped lines.
                while let Some(gap) =
                    gaps.next_if(|g| usize::from(g.index) == index)
                {
                    line[usize::from(gap.start)..usize::from(gap.end)]
                        .fill(BlockId::AIR);
                }
                let local = IVec2::new(x as i32, z as i32);
                let p = self.origin + local;
                if !rules
                    .border
                    .contains_block(BlockPos(IVec3::new(p.x, 0, p.y)))
                {
                    continue;
                }
                strata.apply(local, surface.y, line);
                rules.cover(surface, p, line);
                rules.layers.flood(surface, line);
                ends[x] = end;
            }
            // Pad short and clipped lines only to the tallest in-bounds write.
            let height = ends.iter().copied().max().unwrap_or(0);
            for (line, end) in lines.iter_mut().zip(ends) {
                line[end..height].fill(BlockId::AIR);
            }
            if height * COLUMN_CELLS > cells.len() {
                cells.resize(height.div_ceil(WIDTH) * CELL_COUNT, BlockId::AIR);
            }
            let (layers, _) = cells.as_chunks_mut::<COLUMN_CELLS>();
            for (y, layer) in layers.iter_mut().take(height).enumerate() {
                let row = &mut layer[start..start + WIDTH];
                for (cell, line) in row.iter_mut().zip(&lines) {
                    *cell = line[y];
                }
            }
        }
        cells
    }

    /// Decorate the dense terrain before packing it into chunks.
    pub(super) fn chunks(&self) -> [ChunkCells; CHUNK_LAYERS as usize] {
        let rules = self.world.rules();
        let terrain = self
            .world
            .cached_column(self.origin / CHUNK_SIZE, || self.build());
        let mut cells = ColumnCells::from(self.terrain_cells(&terrain));
        // A cache hit and a fresh height query both write the same pool beds.
        let sites = terrain.sites(self.world, self.origin / CHUNK_SIZE);
        rules.layers.fill_pools(sites, &mut cells.blocks);
        // Resolve tree overlaps before packing, while all layers are directly writable.
        self.plant(&mut cells.blocks);
        // Recheck real air after flooding and tree overhangs have been resolved.
        self.scatter(&sites.surfaces, &mut cells);
        self.plant_water(&sites.surfaces, &mut cells);
        // Fill only the gaps left by trees, loose items, bushes and water plants.
        self.vegetate(&sites.surfaces, &mut cells.blocks);
        cells.into()
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, path::Path};

    use glam::{DVec3, IVec3, Vec3Swizzles};
    use voxelith_core::{Aabb, BlockPos, BlockRegistry, Content};

    use super::*;
    use crate::{
        TreeSpecies, WorldGenConfig,
        growth::Tree,
        trees::{IRect, TreeRoot},
    };

    struct Grove {
        config: WorldGenConfig,
        surface: Surface,
        lone_root: Option<IVec2>,
    }

    impl Grove {
        const BORDER: i32 = CHUNK_SIZE - 1;

        /// Control surface climate independently of the world seed and the ocean mask.
        fn load() -> Self {
            let path = Path::new(BlockRegistry::BUNDLED_CONTENT);
            // Resolve tree IDs through the full content loader.
            let registry = Content::load(path).unwrap().blocks;
            Self {
                config: WorldGenConfig::load(path, &registry).unwrap(),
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
        fn shrink(tree: &mut TreeSpecies) {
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

        /// Paint trees of the only species in root order, without column borders.
        fn painting(&self, roots: &[TreeRoot]) -> HashMap<IVec3, BlockId> {
            let mut cells = HashMap::new();
            let species = &self.config.trees.species[0];
            let mut strands = Vec::new();
            for root in roots {
                let tree = Tree::new(species, root);
                for (p, id) in tree.blocks {
                    // Wood replaces leaves, otherwise the first tree owns the cell.
                    let cell = cells.entry(p).or_insert(id);
                    if *cell == species.leaves {
                        *cell = id;
                    }
                }
                strands.extend(tree.strands);
            }
            for strand in strands {
                if cells.get(&(strand.top + IVec3::Y)) != Some(&species.leaves)
                {
                    continue;
                }
                for i in 0..strand.length as i32 {
                    let p = strand.top - IVec3::Y * i;
                    if cells.contains_key(&p) {
                        break;
                    }
                    cells.insert(p, species.strands.as_ref().unwrap().block);
                }
            }
            cells
        }

        /// Preload four flat columns sharing the origin, with a clipped outer rim.
        fn world(&self, seed: i64) -> Generator {
            let world = Generator::new(seed, Self::BORDER, self.config.clone());
            for z in -1..=0 {
                for x in -1..=0 {
                    let column = IVec2::new(x, z);
                    world.cached_column(column, || {
                        let mut surfaces = vec![self.surface; COLUMN_CELLS];
                        if let Some(root) = self.lone_root {
                            let local = root - column * CHUNK_SIZE;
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
                        ColumnPass::new(&world, column)
                            .terrain_from(surfaces, Vec::new())
                    });
                }
            }
            world
        }

        /// Request one joint reference area spanning both sides of each seam.
        fn roots(&self, world: &Generator) -> Vec<TreeRoot> {
            ColumnPass::new(world, IVec2::ZERO).roots_near(IRect {
                min: IVec2::splat(-Self::BORDER),
                max: IVec2::splat(Self::BORDER - 1),
            })
        }
    }

    /// A pack may raise its rocks by up to 255 blocks, but the world ends above them.
    #[test]
    fn rocks_end_at_the_top_of_the_world() {
        let world = Grove::load().world(1);
        let profiles = ColumnPass::new(&world, IVec2::ZERO).profiles();
        for (floor, top) in [(100, 355), (150, WORLD_HEIGHT - 1)] {
            let rocks = Outcrop {
                cover: None,
                rise: u8::MAX,
            };
            assert_eq!(Surface::at(&profiles[0], floor, rocks).y, top);
        }
    }

    /// Whatever stands in the water leaves less of it above its top, in the sea as well
    /// as in a raised pool.
    #[test]
    fn raised_ground_keeps_its_waterline() {
        let sea = voxelith_core::SEA_LEVEL;
        for (y, pool) in [(sea - 5, 0), (sea + 20, 4)] {
            let mut ground = Grove::load().surface;
            (ground.y, ground.pool_depth) = (y, pool);
            for (height, depth) in [(0, 4), (1, 3), (3, 1), (4, 0), (9, 0)] {
                let top = ground.raised(height);
                assert_eq!(top.y, y + i32::from(height));
                assert_eq!(top.water_depth(), depth, "{y}, {height}");
            }
        }
    }

    /// A clipped peak cannot extend storage or hide a gap in the next row.
    #[test]
    fn terrain_rows_clip_peaks_and_preserve_gaps() {
        let grove = Grove::load();
        let world = grove.world(1);
        let pass = ColumnPass::new(&world, IVec2::ZERO);
        let width = CHUNK_SIZE as usize;
        let sea = voxelith_core::SEA_LEVEL as usize;
        let mut surfaces = vec![grove.surface; COLUMN_CELLS];
        // The first row ends outside the border. The next starts below a
        // solid cell in the scratch buffer and has a hole in its second line.
        surfaces[width - 1].y = WORLD_HEIGHT - 1;
        surfaces[width].y = voxelith_core::SEA_LEVEL - 1;
        let gaps = [width - 1, width + 1].map(|index| Gap {
            index: index as u16,
            start: sea as u16,
            end: sea as u16 + 1,
        });
        let terrain = pass.terrain_from(surfaces, gaps.into());
        let cells = pass.terrain_cells(&terrain);
        let end = (grove.surface.y + 1).cast_unsigned() as usize;
        assert_eq!(cells.len(), end.div_ceil(width) * CELL_COUNT);
        assert_eq!(cells[width - 1], BlockId::AIR);
        let layer = &cells[sea * COLUMN_CELLS..];
        assert_ne!(layer[0], BlockId::AIR);
        assert_eq!(layer[width - 1..=width + 1], [BlockId::AIR; 3]);
        assert_ne!(layer[width + 2], BlockId::AIR);
    }

    /// A distant giant in the palette must not widen the search for tiny crowns.
    #[test]
    fn candidate_roots_use_their_own_reach() {
        let mut grove = Grove::load();
        grove.config.trees.spacing = 1;
        // Only small trees can grow here, but the giant still affects discovery.
        for tree in &mut grove.config.trees.species {
            if !tree.growth.thick {
                Grove::shrink(tree);
                assert_eq!(tree.growth.reach(), 3);
            }
        }
        let world = grove.world(7);
        let roots = ColumnPass::new(&world, IVec2::ZERO).roots_near(IRect {
            min: IVec2::ZERO,
            max: IVec2::ZERO,
        });
        assert_eq!(roots.len(), 7 * 7);
        assert!(roots.iter().all(|r| r.pos.xz().abs().max_element() <= 3));
    }

    /// Compare each placement with the same terrain and trees before scattering.
    #[test]
    fn loose_items_deterministic_and_on_surface() {
        let mut grove = Grove::load();
        // Isolate loose items so plants cannot change the reference diff.
        grove.config.layers.forage = None;
        // Otherwise a removed stone can expose one or two plant cells in the reference.
        grove.config.vegetation.communities = Box::default();
        grove.config.vegetation.aquatic = Box::default();
        grove.config.layers.scatter.as_mut().unwrap().shells = None;
        let registry = Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
            .unwrap()
            .blocks;
        let [stones, sticks, fresh, salt] = [
            "base:loose-stones",
            "base:loose-sticks",
            "base:water-fresh",
            "base:water-salt",
        ]
        .map(|code| registry.id(code).unwrap());
        let ground = [
            "soil-low",
            "soil-medium",
            "soil-high",
            "soil-low-grass",
            "soil-medium-grass",
            "soil-high-grass",
            "sand",
            "gravel",
        ]
        .map(|name| registry.id(&format!("base:{name}")).unwrap());
        // Cross a vertical chunk seam, then repeat on snow, in a lake and in the sea.
        let sea = voxelith_core::SEA_LEVEL;
        for (forest, temperature, y, water, expected) in [
            (1., 6., sea + CHUNK_SIZE - 1, None, [true, true]),
            (0., 6., sea + CHUNK_SIZE - 1, None, [true, false]),
            (1., -12., sea - 1, None, [false, false]),
            (1., 6., sea - 2, Some(fresh), [true, false]),
            (1., 6., sea - 2, Some(salt), [true, false]),
        ] {
            grove.surface.forest = forest;
            grove.surface.temperature = temperature;
            grove.surface.y = y;
            grove.surface.seaside = water == Some(salt);
            let column = IVec2::NEG_ONE;
            let generated = grove.world(3).generate_column(column);
            assert!(generated == grove.world(3).generate_column(column));
            let scatter = grove.config.layers.scatter.take();
            let bare = grove.world(3).generate_column(column);
            grove.config.layers.scatter = scatter;
            let support = &bare[(y / CHUNK_SIZE).cast_unsigned() as usize];
            let mut sites = std::collections::HashSet::new();
            let mut found = [false; 2];
            for (layer, (after, before)) in
                generated.iter().zip(&bare).enumerate()
            {
                if after == before {
                    continue;
                }
                for index in 0..CELL_COUNT {
                    let [new, old] = [after, before]
                        .map(|chunk| chunk.cell(LocalIndex(index as u16)));
                    if new == old {
                        continue;
                    }
                    // Dry items fill the air and stones on a bed keep their water.
                    let id = new.occupant();
                    if new.inner.is_some() {
                        assert_eq!(
                            [new.block, old.block].map(Some),
                            [water; 2]
                        );
                    } else {
                        assert_eq!(old, BlockId::AIR.into());
                    }
                    assert!(id == stones || id == sticks);
                    found[usize::from(id == sticks)] = true;
                    let height = layer as i32 * CHUNK_SIZE
                        + (index / COLUMN_CELLS) as i32;
                    assert_eq!(height, y + 1);
                    let local = LocalIndex::from_column(
                        index % COLUMN_CELLS,
                        y.rem_euclid(CHUNK_SIZE) as u8,
                    );
                    assert!(ground.contains(&support.get(local)));
                    let (x, _, z) = local.xyz();
                    let p =
                        column * CHUNK_SIZE + IVec2::new(x.into(), z.into());
                    assert!(sites.insert(p.div_euclid(IVec2::splat(6))));
                }
            }
            assert_eq!(found, expected);
        }
    }

    /// Shells lie on the sand on both sides of the waterline, beside the other items.
    #[test]
    fn shells_lie_on_washed_sand() {
        let mut grove = Grove::load();
        grove.config.layers.forage = None;
        grove.config.vegetation.communities = Box::default();
        grove.config.vegetation.aquatic = Box::default();
        grove.surface.forest = 0.;
        let sea = voxelith_core::SEA_LEVEL;
        let mut kinds = std::collections::HashSet::new();
        for (y, seaside, expected) in [
            (sea + 2, true, false),
            (sea + 1, true, true),
            (sea - 1, true, true),
            (sea - 2, true, true),
            (sea - 17, true, true),
            (sea - 18, true, false),
            // Neither a meadow at the same height nor the bed of a lake.
            (sea, false, false),
            (sea - 4, false, false),
        ] {
            (grove.surface.y, grove.surface.seaside) = (y, seaside);
            let world = grove.world(5);
            let scatter = grove.config.layers.scatter.as_mut().unwrap();
            let shells = scatter.shells.take().unwrap();
            let bare = grove.world(5);
            let mut count = 0;
            for column in
                [IVec2::NEG_ONE, IVec2::NEG_X, IVec2::NEG_Y, IVec2::ZERO]
            {
                let layer = ((y + 1) / CHUNK_SIZE).cast_unsigned() as usize;
                let [after, before] = [&world, &bare]
                    .map(|world| world.generate_column(column)[layer].clone());
                for i in (0..CELL_COUNT as u16).map(LocalIndex) {
                    let [new, old] = [&after, &before].map(|c| c.cell(i));
                    if new == old {
                        continue;
                    }
                    // Stones and the water keep their cells.
                    assert_eq!(old.inner, None, "{y}");
                    let height = i32::from(i.xyz().1);
                    assert_eq!(height, (y + 1).rem_euclid(CHUNK_SIZE));
                    if new.inner.is_some() {
                        assert_eq!(new.block, old.block, "{y}");
                    } else {
                        assert_eq!(old, BlockId::AIR.into(), "{y}");
                    }
                    assert!(shells.blocks.contains(&new.occupant()), "{y}");
                    kinds.insert(new.occupant());
                    count += 1;
                }
            }
            assert_eq!(count > 0, expected, "{y}, {seaside}");
            // One square of 36 cells in ten.
            assert!(count < 25, "{count} at {y}");
            grove.config.layers.scatter.as_mut().unwrap().shells = Some(shells);
        }
        assert_eq!(kinds.len(), 3);
    }

    /// Compare complete columns with a loose-items-only reference at the same seed.
    #[test]
    fn bushes_and_mushrooms_deterministic_and_placed() {
        let mut grove = Grove::load();
        // Keep the reference air above grass soil when forage is switched off.
        grove.config.vegetation.communities = Box::default();
        // Keep only IDs across the temporary removal of the configured ground list.
        let forage = grove.config.layers.forage.as_ref().unwrap();
        let (blueberry, bolete) = (forage.blueberry, forage.bolete);
        // The ground is the last row of a chunk. Both plants and the entire
        // canopy check belong to the next chunk, even if it began as sky.
        let y = voxelith_core::SEA_LEVEL + CHUNK_SIZE - 1;
        grove.surface.y = y;
        let layer = ((y + 1) / CHUNK_SIZE).cast_unsigned() as usize;
        let leaves = grove
            .config
            .trees
            .species
            .iter()
            .map(|tree| tree.leaves)
            .collect::<Vec<_>>();
        let podzol = Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
            .unwrap()
            .blocks
            .id("base:podzol")
            .unwrap();
        // Include the cold forest edge where both grids can land on podzol.
        for (temperature, forest) in [
            (5., 0.2),
            (20., 0.6),
            (4., 0.4),
            (4., 0.5),
            (21., 0.4),
            (10., 0.19),
            (10., 0.61),
            (10., 1.),
            (-12., 1.),
        ] {
            grove.surface.temperature = temperature;
            grove.surface.forest = forest;
            let world = grove.world(1);
            let repeat = grove.world(1);
            let forage = grove.config.layers.forage.take().unwrap();
            let reference = grove.world(1);
            grove.config.layers.forage = Some(forage);

            let grass = &grove.config.layers.grass;
            let mut bushes = false;
            let mut boletes = false;
            for column in
                [IVec2::NEG_ONE, IVec2::NEG_X, IVec2::NEG_Y, IVec2::ZERO]
            {
                let generated = world.generate_column(column);
                assert!(generated == repeat.generate_column(column));
                let before = reference.generate_column(column);
                for i in 0..COLUMN_CELLS {
                    let at = |dy| {
                        generated[layer].get(LocalIndex::from_column(i, dy))
                    };
                    let id = at(0);
                    let old = before[layer].get(LocalIndex::from_column(i, 0));
                    if id == old {
                        continue;
                    }
                    // A changed cell must have been empty even after loose items were placed.
                    assert_eq!(old, BlockId::AIR);
                    let ground = generated[layer - 1].get(
                        LocalIndex::from_column(i, (CHUNK_SIZE - 1) as u8),
                    );
                    let forage_ground = grass.values().any(|&g| g == ground)
                        || ground == podzol;
                    if id == blueberry {
                        assert!(
                            forage_ground
                                && (-12.0..=20.0).contains(&temperature)
                        );
                        assert!((0.2..=0.6).contains(&forest));
                        bushes = true;
                    } else {
                        assert_eq!(id, bolete);
                        assert!(
                            forest >= 0.5
                                && (forage_ground
                                    || grass.contains_key(&ground))
                        );
                        assert!((1..=12).any(|dy| leaves.contains(&at(dy))));
                        boletes = true;
                    }
                }
            }
            assert_eq!(
                bushes,
                (-12.0..=20.0).contains(&temperature)
                    && (0.2..=0.6).contains(&forest)
            );
            if forest >= 1. && temperature > 0. {
                assert!(boletes);
            }
        }
    }

    /// Hold candidate draws fixed while moving the canopy and blocking every target.
    #[test]
    fn forage_respects_canopy_limit_and_occupied_cells() {
        let mut grove = Grove::load();
        let loose = grove.config.layers.scatter.take().unwrap();
        let layers = &grove.config.layers;
        let forage = layers.forage.as_ref().unwrap();
        let (&soil, &grass) = layers.grass.iter().next().unwrap();
        let leaf = grove.config.trees.species[0].leaves;
        let world = grove.world(1);
        let pass = ColumnPass::new(&world, IVec2::ZERO);
        grove.surface.y = 0;
        grove.surface.forest = 0.5;
        let podzol = Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
            .unwrap()
            .blocks
            .id("base:podzol")
            .unwrap();
        // Use bare soil to isolate mushrooms and grass to exercise both grids.
        for (ground, distance, occupied, bush, mushroom) in [
            (soil, 12, BlockId::AIR, false, true),
            (soil, 13, BlockId::AIR, false, false),
            (grass, 12, BlockId::AIR, true, true),
            (podzol, 12, BlockId::AIR, true, true),
            (grass, 12, loose.stones, false, false),
            (grass, 12, loose.sticks, false, false),
            (grass, 12, layers.fresh_water, false, false),
            (layers.snow_layers[0], 12, BlockId::AIR, false, false),
        ] {
            let mut cells = vec![BlockId::AIR; CELL_COUNT];
            let rows = cells.as_chunks_mut::<COLUMN_CELLS>().0;
            rows[0].fill(ground);
            rows[1].fill(occupied);
            rows[1 + distance].fill(leaf);
            // Test the cold threshold independently of the topsoil selector.
            grove.surface.temperature =
                if ground == podzol { -12. } else { 6. };
            let mut cells = ColumnCells::from(cells);
            pass.scatter(&[grove.surface; COLUMN_CELLS], &mut cells);
            let targets = &cells.blocks[COLUMN_CELLS..2 * COLUMN_CELLS];
            assert_eq!(targets.contains(&forage.blueberry), bush);
            assert_eq!(targets.contains(&forage.bolete), mushroom);
            if occupied != BlockId::AIR {
                assert!(targets.iter().all(|&id| id == occupied));
            }
        }
    }

    /// Compare each half against a single world-space rendering, including negative coordinates.
    #[test]
    fn tree_parts_match_across_column_border() {
        let mut grove = Grove::load();
        // Isolate the tree rasterizer so the reference can still check every air cell.
        grove.config.layers.scatter = None;
        grove.config.layers.forage = None;
        // The tree-only reference has no ground cover beneath the crowns.
        grove.config.vegetation.communities = Box::default();
        // Let every species grow on this dry ground, one at a time.
        let species = std::mem::take(&mut grove.config.trees.species);
        for (kind, mut tree) in species.into_iter().enumerate() {
            tree.climate.min_temp = f32::NEG_INFINITY;
            tree.climate.max_temp = f32::INFINITY;
            tree.climate.min_rain = 0.;
            tree.climate.max_rain = 1.;
            tree.min_forest = 0.;
            tree.ground = Box::default();
            // Trees on stilts never grow on dry ground.
            tree.growth.stilts = None;
            grove.config.trees.species = vec![tree];
            for seed in 0..4 {
                let world = grove.world(seed);
                let mut roots = grove.roots(&world);
                assert!(!roots.is_empty());
                roots.sort_by_key(|root| root.pos.to_array());
                let mut expected = grove.painting(&roots);
                expected.retain(|&p, _| {
                    world.rules().border.contains_block(BlockPos(p))
                });
                let crossed = roots.iter().any(|root| {
                    let tree = Tree::new(&grove.config.trees.species[0], root);
                    tree.blocks.iter().any(|&(p, _)| {
                        BlockPos(p).chunk().0.xz()
                            != BlockPos(root.pos).chunk().0.xz()
                    })
                });
                assert!(crossed, "no crossing for {kind}, seed {seed}");
                // Compare air too, including the clipped rim, to catch extra or wrapped branches.
                let top = expected.keys().map(|p| p.y).max().unwrap();
                for column in
                    [IVec2::ZERO, IVec2::NEG_X, IVec2::NEG_Y, IVec2::NEG_ONE]
                {
                    let chunks = world.generate_column(column);
                    let origin = column * CHUNK_SIZE;
                    for y in grove.surface.y + 1..=top {
                        let layer =
                            &chunks[(y / CHUNK_SIZE).cast_unsigned() as usize];
                        for i in 0..CHUNK_SIZE.pow(2) {
                            let p = IVec3::new(
                                origin.x + i % CHUNK_SIZE,
                                y,
                                origin.y + i / CHUNK_SIZE,
                            );
                            let id = expected
                                .get(&p)
                                .copied()
                                .unwrap_or(BlockId::AIR);
                            assert_eq!(
                                layer.get(BlockPos(p).local()),
                                id,
                                "species {kind}, seed {seed}: {p}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// Force different species to compete for the same leaves on both sides of X=0.
    #[test]
    fn overlapping_trees_resolve_deterministically() {
        let mut grove = Grove::load();
        grove.config.trees.spacing = 3;
        let a = grove.world(1);
        let b = grove.world(1);
        let roots = grove.roots(&a);
        assert!(roots.is_sorted_by_key(|r| r.pos.to_array()));
        // A leaf of the first tree must win against a later one of another kind.
        let mut owners = HashMap::new();
        let mut wood = std::collections::HashSet::new();
        let mut overlaps = Vec::new();
        for root in &roots {
            let kind = &grove.config.trees.species[root.species];
            for (p, id) in Tree::new(kind, root).blocks {
                // The outermost positive cell is beyond the test world's wall.
                if p.z < 0 || !a.rules().border.contains_block(BlockPos(p)) {
                    continue;
                }
                if id != kind.leaves {
                    wood.insert(p);
                    continue;
                }
                let (first, leaf) =
                    *owners.entry(p).or_insert((root.pos.x, id));
                if first < 0 && root.pos.x >= 0 && leaf != id {
                    overlaps.push((p, leaf));
                }
            }
        }
        overlaps.retain(|(p, _)| !wood.contains(p));
        let left = IVec2::NEG_X;
        let right = IVec2::ZERO;
        let forward = [a.generate_column(left), a.generate_column(right)];
        let reverse = [b.generate_column(right), b.generate_column(left)];
        for side in [0, 1] {
            assert!(forward[side] == reverse[1 - side]);
            assert!(
                overlaps.iter().any(|(p, _)| usize::from(p.x >= 0) == side)
            );
        }
        for (p, leaf) in overlaps {
            let chunk = &forward[usize::from(p.x >= 0)]
                [(p.y / CHUNK_SIZE).cast_unsigned() as usize];
            assert_eq!(chunk.get(BlockPos(p).local()), leaf);
        }
    }

    /// Separate climate rejection from beach, grass and sea-level checks.
    #[test]
    fn trees_respect_climate() {
        let mut grove = Grove::load();
        // Keep snow and tundra from changing the substrate in the pine-only band.
        grove.config.layers.layers.retain(|layer| {
            matches!(layer.block, crate::LayerBlock::ByFertility(_))
        });
        // Identify the bundled pine by its resolved log, without retaining pack names.
        let pine = Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
            .unwrap()
            .blocks
            .id("base:log-pine")
            .unwrap();
        grove.surface.temperature = 9.0;
        let roots = grove.roots(&grove.world(0));
        assert!(!roots.is_empty());
        assert!(
            roots
                .iter()
                .all(|r| grove.config.trees.species[r.species].log != pine)
        );
        // Spruce also grows at -6 C. Exercise pine below the spruce minimum.
        grove.surface.temperature = -15.0;
        let roots = grove.roots(&grove.world(0));
        assert!(!roots.is_empty());
        assert!(
            roots
                .iter()
                .all(|r| grove.config.trees.species[r.species].log == pine)
        );
        grove.surface.rainfall = 0.1;
        assert!(grove.roots(&grove.world(0)).is_empty());
        grove.surface.rainfall = 0.8;
        grove.surface.y = voxelith_core::SEA_LEVEL + 1;
        grove.surface.seaside = true;
        assert!(grove.roots(&grove.world(0)).is_empty());
        grove.surface.seaside = false;
        for y in [voxelith_core::SEA_LEVEL, voxelith_core::SEA_LEVEL - 1] {
            grove.surface.y = y;
            assert!(grove.roots(&grove.world(0)).is_empty());
        }
    }

    /// An ineligible species must contribute no weight to the remaining draw.
    #[test]
    fn tree_weights_exclude_ineligible_species() {
        let mut grove = Grove::load();
        let species = &mut grove.config.trees.species;
        species[0].weight = 1.0;
        species[1].weight = 3.0;
        species[2].weight = 100.0;
        species[2].min_forest = 0.9;
        grove.surface.forest = 0.8;
        let mut counts = [0; 3];
        for seed in 0..32 {
            for root in grove.roots(&grove.world(seed)) {
                counts[root.species] += 1;
            }
        }
        let [light, heavy, excluded] = counts;
        assert_eq!(excluded, 0);
        assert!((2.5..3.5).contains(&(f64::from(heavy) / f64::from(light))));
    }

    /// Keep candidates fixed while checking both ends of the quadratic probability curve.
    #[test]
    fn forest_density_shapes_count() {
        let mut grove = Grove::load();
        let [sparse, dense, full] = [0.2, 0.9, 1.0].map(|forest| {
            grove.surface.forest = forest;
            (0..32)
                .map(|seed| grove.roots(&grove.world(seed)).len())
                .sum::<usize>()
        });
        assert!(sparse < dense);
        assert!((0.02..0.07).contains(&(sparse as f64 / full as f64)));
        assert!((0.77..0.85).contains(&(dense as f64 / full as f64)));
    }

    /// A trunk or a leaf touching only the head must disqualify the origin.
    #[test]
    fn spawn_body_is_clear() {
        let mut grove = Grove::load();
        // Keep the foot cell empty so the leaf alone must reject the head-only case.
        grove.config.vegetation.communities = Box::default();
        grove.config.trees.spacing = 1;
        grove.surface.forest = 0.0;
        let trees = &mut grove.config.trees.species;
        trees.truncate(1);
        // The leaves around the tip start one block above the ground.
        Grove::shrink(&mut trees[0]);
        trees[0].growth.tip = 2.7;
        trees[0].growth.pads.flat = 1.;
        let (log, leaf) = (trees[0].log, trees[0].leaves);
        for (root, expected) in
            [(IVec2::ZERO, [log, log]), (IVec2::X, [BlockId::AIR, leaf])]
        {
            grove.lone_root = Some(root);
            let world = grove.world(1);
            let origin = world.generate_column(IVec2::ZERO);
            let occupied = [1, 2].map(|dy| {
                let p = BlockPos(IVec3::Y * (grove.surface.y + dy));
                origin[p.chunk().0.y.cast_unsigned() as usize].get(p.local())
            });
            assert_eq!(occupied, expected);
            let feet = world.spawn_point();
            let pos = feet.floor().as_ivec3();
            assert_ne!(pos.xz(), IVec2::ZERO);
            let chunks = world.generate_column(BlockPos(pos).chunk().0.xz());
            let body = Aabb {
                min: feet - DVec3::new(0.3, 0.0, 0.3),
                max: feet + DVec3::new(0.3, 1.8, 0.3),
            };
            // Preserve the fixture's full-cell occupancy check with the box API.
            assert!(!body.intersects(|p, boxes| {
                let id = chunks[p.chunk().0.y.cast_unsigned() as usize]
                    .get(p.local());
                if id != BlockId::AIR {
                    boxes.push(voxelith_core::ShapeBox::FULL.to_aabb(p));
                }
            }));
        }
    }

    /// A world without land starts at the origin, on the water instead of below it.
    #[test]
    fn spawn_falls_back_to_origin() {
        let mut grove = Grove::load();
        grove.surface.y = voxelith_core::SEA_LEVEL - 5;
        let world = grove.world(1);
        let water = f64::from(voxelith_core::SEA_LEVEL);
        assert_eq!(world.spawn_point(), DVec3::new(0.5, water, 0.5));
    }
}
