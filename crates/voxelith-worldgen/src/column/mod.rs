//! Cache the terrain surface and only those holes that a heightmap loses.
mod beds;
// Every pass reads and writes the same dense cells.
mod cells;
mod density;
mod layers;
// Wetlands need the original density heights on both sides of each seam.
mod pools;
mod strata;

use glam::{IVec2, IVec3};
use std::{
    ops::Range,
    sync::{Arc, OnceLock},
};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, CELL_COUNT, CHUNK_LAYERS, CHUNK_SIZE, COLUMN_CELLS,
    ChunkCells, LocalIndex, WORLD_HEIGHT,
};

use crate::{
    Cave, Generator, RockStrata, Stratum, region::RegionMaps, trees::TreeRoot,
};
use beds::SeaRock;
pub(crate) use cells::{ColumnCells, SurfaceSite};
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
    pub(super) seaside: bool,
    /// How many blocks of the natural ground the mouth of a cave has taken away here. What is
    /// left is bare, and no part of the land around it.
    #[builder(default)]
    pub(super) sunk: u16,
}

impl Surface {
    /// Reuse the density profile so surface rules need no second map lookup.
    ///
    /// Rocks stand on the finished floor, but never higher than the world.
    fn at(profile: &Profile<'_>, floor: i32, outcrop: SeaRock) -> Self {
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

    /// Describe the ground as it was before a cave opened in it.
    pub(super) fn natural(mut self) -> Self {
        self.y += i32::from(std::mem::take(&mut self.sunk));
        self
    }

    /// Describe the top of blocks that stand in the water on this surface.
    pub(super) fn raised(mut self, height: u8) -> Self {
        self.y += i32::from(height);
        // The waterline of a raised pool stays where it is.
        self.pool_depth = self.pool_depth.saturating_sub(height);
        self
    }
}

/// Borrow generator inputs and pin the padded maps throughout one column operation.
pub(crate) struct ColumnPass<'a> {
    pub(crate) world: &'a Generator,
    region: Arc<RegionMaps>,
    pub(crate) origin: IVec2,
}

/// The ground at one place, with everything that nature has put there before any pool or ore.
pub(crate) struct BareLine {
    pub(crate) surface: Surface,
    /// The height of the topmost rock.
    pub(crate) rock: Option<i32>,
    blocks: [BlockId; ColumnTerrain::HEIGHT],
}

impl BareLine {
    /// Read one height. There is nothing beyond the ends of the world.
    pub(crate) fn at(&self, y: i32) -> BlockId {
        let index = usize::try_from(y).ok();
        let block = index.and_then(|y| self.blocks.get(y));
        block.copied().unwrap_or(BlockId::AIR)
    }
}

impl Generator {
    /// Read the terrain that lodes depend on. Whatever depends on lodes must stay out of it.
    fn bare_terrain(&self, column: IVec2) -> Arc<ColumnTerrain> {
        self.relief(column)
    }

    /// Read the bare surface of one place, which must lie inside of the border.
    pub(crate) fn bare_surface(&self, p: IVec2) -> Surface {
        let pos = BlockPos(IVec3::new(p.x, 0, p.y));
        let terrain = self.bare_terrain(pos.column());
        let surface = terrain.surfaces.get(pos.local().column());
        *surface.expect("horizontal cell")
    }

    /// Fill one vertical line of the world as [`Self::bare_surface`] knows it.
    pub(crate) fn bare_line(&self, p: IVec2) -> BareLine {
        let pos = BlockPos(IVec3::new(p.x, 0, p.y));
        let terrain = self.bare_terrain(pos.column());
        let index = pos.local().column();
        let pass = ColumnPass::new(self, pos.column());
        let blocks = pass.line(&terrain, index);
        let surface = *terrain.surfaces.get(index).expect("horizontal cell");
        let strata = &self.rules().strata;
        let mut down = (0..=surface.y).rev().zip(
            blocks
                .iter()
                .take((surface.y + 1).cast_unsigned() as usize)
                .rev(),
        );
        let rock = down.find(|(_, block)| strata.has(**block));
        BareLine {
            surface,
            rock: rock.map(|(y, _)| y),
            blocks,
        }
    }
}

/// Runs without rock below the natural ground, sorted by horizontal index then Y. They lie below
/// the highest solid cell, except for ground water at the bottom of an open shaft.
#[derive(Clone, Copy, TypedBuilder)]
pub(crate) struct Gap {
    index: u16,
    start: u16,
    end: u16,
    /// Fresh water fills a cave up to this height. Everything else lies open to the water
    /// around it, up to the sea level.
    #[builder(default)]
    cave: Option<u16>,
}

impl Gap {
    /// Tell whether water stands in a cell of this gap.
    pub(crate) fn is_flooded(&self, y: i32) -> bool {
        self.cave.map_or(voxelith_core::SEA_LEVEL, i32::from) > y
    }
}

pub(crate) struct ColumnTerrain {
    // Publish the uncarved terrain before a pool can ask for a neighbouring rim.
    surfaces: Arc<[Surface]>,
    gaps: Arc<[Gap]>,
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

    /// Defer roots until pool rims can safely read neighbouring cached terrain.
    pub(super) fn new(surfaces: Vec<Surface>, gaps: Vec<Gap>) -> Self {
        Self {
            surfaces: surfaces.into(),
            gaps: gaps.into(),
            sites: OnceLock::new(),
        }
    }

    /// Share the land of a column without a cave.
    pub(super) fn solid(&self) -> Self {
        Self {
            surfaces: Arc::clone(&self.surfaces),
            gaps: Arc::clone(&self.gaps),
            sites: OnceLock::new(),
        }
    }

    /// Cut the share of a cave out of the land of a column.
    pub(super) fn hollowed(&self, cave: &Cave, column: IVec2) -> Self {
        let hollows = cave.hollows(column);
        if hollows.is_empty() {
            return self.solid();
        }
        // Most columns have no opening and keep the ground of the bare land.
        let mut surfaces = Arc::clone(&self.surfaces);
        let mut gaps = self.gaps.to_vec();
        let height = |y: i32| y.cast_unsigned() as u16;
        let water = cave.water.unwrap_or(0);
        for (index, hollow) in hollows {
            let mut end = hollow.end;
            if hollow.open {
                // Nothing is left to dig above the ground water.
                end = water;
                let surfaces = Arc::make_mut(&mut surfaces);
                let surface = surfaces.get_mut(usize::from(*index));
                let surface = surface.expect("horizontal cell");
                surface.sunk = height(surface.y + 1 - hollow.start);
                surface.y = hollow.start - 1;
            }
            if hollow.start < end {
                let gap = Gap::builder()
                    .index(*index)
                    .start(height(hollow.start))
                    .end(height(end))
                    .cave(Some(height(water)));
                gaps.push(gap.build());
            }
        }
        gaps.sort_unstable_by_key(|gap| (gap.index, gap.start));
        Self {
            surfaces,
            gaps: gaps.into(),
            sites: OnceLock::new(),
        }
    }

    /// Read the surface of one vertical line, before anybody carves a pool.
    pub(crate) fn surface(&self, index: usize) -> &Surface {
        self.surfaces.get(index).expect("horizontal cell")
    }

    /// Tell whether one of the holes in a line reaches into this range.
    pub(crate) fn has_gap(&self, index: usize, range: Range<i32>) -> bool {
        self.gaps_at(index).iter().any(|gap| {
            i32::from(gap.start) < range.end && range.start < i32::from(gap.end)
        })
    }

    /// List the holes of one vertical line, from the lowest upwards.
    fn gaps_at(&self, index: usize) -> &[Gap] {
        let from = |index| {
            self.gaps
                .partition_point(|gap| usize::from(gap.index) < index)
        };
        self.gaps
            .get(from(index)..from(index + 1))
            .unwrap_or_default()
    }

    /// Find the hole in the ground to which a cell below the surface belongs.
    pub(crate) fn gap(&self, index: usize, y: i32) -> Option<&Gap> {
        // Gaps are sorted, and only the last one that starts below can reach this cell.
        let next = self.gaps.partition_point(|gap| {
            (usize::from(gap.index), i32::from(gap.start)) <= (index, y)
        });
        let last = next.checked_sub(1).and_then(|at| self.gaps.get(at));
        last.filter(|gap| {
            usize::from(gap.index) == index && y < i32::from(gap.end)
        })
    }
}

impl ColumnSites {
    /// List the finished surface of every vertical line, below any water.
    pub(super) fn surfaces(&self) -> &[Surface] {
        &self.surfaces
    }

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
                    (rules.seed.at(IVec2::new(x, z), 0).hash(channel)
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
                        let gap = Gap::builder()
                            .index(surfaces.len() as u16)
                            .start(start as u16)
                            .end(i as u16);
                        gaps.push(gap.build());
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
        ColumnTerrain::new(surfaces, gaps)
    }

    /// Fill one vertical line with rock, soil and water, before anybody carves a pool. The
    /// cells above the returned height keep what they had.
    #[expect(
        clippy::indexing_slicing,
        reason = "heights come from the fixed density array"
    )]
    fn fill_line(
        &self,
        terrain: &ColumnTerrain,
        strata: &RockStrata<(&Stratum, [f32; 4])>,
        index: usize,
        line: &mut [BlockId; ColumnTerrain::HEIGHT],
    ) -> usize {
        let rules = self.world.rules();
        // A cave is cut out of the finished ground. Its rock lies in the same layers as the
        // rock around it, and it stays dry below the sea level.
        let bottom = terrain.surface(index);
        let surface = &bottom.natural();
        let top = (surface.y + 1).cast_unsigned() as usize;
        let end = top.max(voxelith_core::SEA_LEVEL as usize);
        let line = &mut line[..end];
        line[..top].fill(rules.strata.base_rock);
        line[top..].fill(BlockId::AIR);
        let gaps = terrain.gaps_at(index);
        for gap in gaps.iter().filter(|it| it.cave.is_none()) {
            line[usize::from(gap.start)..usize::from(gap.end)]
                .fill(BlockId::AIR);
        }
        let p = self.position(index);
        strata.apply(p - self.origin, surface.y, line);
        rules.cover(surface, p, line);
        rules.layers.flood(surface, line);
        // Ground water also rises into whatever is open to the sky.
        line[top - usize::from(bottom.sunk)..top].fill(BlockId::AIR);
        for gap in gaps.iter().filter(|it| it.cave.is_some()) {
            for y in gap.start..gap.end {
                line[usize::from(y)] = if gap.is_flooded(y.into()) {
                    rules.layers.fresh_water
                } else {
                    BlockId::AIR
                };
            }
        }
        end
    }

    /// Fill a single vertical line of this column on its own.
    fn line(
        &self,
        terrain: &ColumnTerrain,
        index: usize,
    ) -> [BlockId; ColumnTerrain::HEIGHT] {
        let strata = self.world.rules().strata.sample(self.origin);
        let mut line = [BlockId::AIR; ColumnTerrain::HEIGHT];
        self.fill_line(terrain, &strata, index, &mut line);
        line
    }

    /// Find the first block of a kind from this height down, below the carved pools.
    pub(crate) fn dig(
        &self,
        index: usize,
        from: i32,
        wanted: impl Fn(&BlockId) -> bool,
    ) -> Option<BlockId> {
        let terrain = self.world.column(self.origin / CHUNK_SIZE);
        let line = self.line(&terrain, index);
        let below = line.into_iter().take((from + 1).cast_unsigned() as usize);
        below.rev().find(wanted)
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
        for start in (0..COLUMN_CELLS).step_by(WIDTH) {
            let mut ends = [0; WIDTH];
            for (x, line) in lines.iter_mut().enumerate() {
                let p = self.position(start + x);
                let pos = BlockPos(IVec3::new(p.x, 0, p.y));
                if rules.border.contains_block(pos) {
                    ends[x] = self.fill_line(terrain, &strata, start + x, line);
                }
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
        let column = self.origin / CHUNK_SIZE;
        let terrain = self.world.column(column);
        let mut cells = ColumnCells::from(self.terrain_cells(&terrain));
        // A cache hit and a fresh height query both write the same pool beds.
        let sites = self.world.terrain(column);
        self.fill_pools(&sites, &mut cells);
        // Ore only ever takes the place of rock, so everything above follows the same ground.
        let lodes = self.lodes();
        self.place_lodes(&lodes, &mut cells);
        // Dripstone keeps off the ore, which is in the walls by now.
        self.dress_cave(&mut cells);
        // Resolve tree overlaps before packing, while all layers are directly writable.
        self.plant(&mut cells);
        // Walls keep clear of the trees, and nothing smaller gets into the walls.
        self.build_ruins(&sites.surfaces, &mut cells);
        // Houses have floors of their own, so nothing grows on the ground below them.
        let surfaces = self.build_villages(&sites.surfaces, &mut cells);
        // The first signs of ore keep their place before any other loose stones.
        self.mark_lodes(&lodes, &surfaces, &mut cells);
        // Recheck real air after flooding and tree overhangs have been resolved.
        self.scatter(&surfaces, &mut cells);
        self.plant_water(&surfaces, &mut cells);
        // Outcrops yield to everything so far, and no ground cover grows below them.
        self.crop_out(&surfaces, &mut cells);
        // Fill only the gaps left by trees, loose items, bushes and water plants.
        self.vegetate(&surfaces, &mut cells);
        // Nothing grows up into a nest any more.
        self.settle_bees(&sites, &mut cells);
        cells.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Grove;

    /// A pack may raise its rocks by up to 255 blocks, but the world ends above them.
    #[test]
    fn rocks_end_at_the_top_of_the_world() {
        let world = Grove::load().world(1);
        let profiles = ColumnPass::new(&world, IVec2::ZERO).profiles();
        for (floor, top) in [(100, 355), (150, WORLD_HEIGHT - 1)] {
            let rocks = SeaRock {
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
        let gaps = [width - 1, width + 1].map(|index| {
            Gap::builder()
                .index(index as u16)
                .start(sea as u16)
                .end(sea as u16 + 1)
                .build()
        });
        let terrain = ColumnTerrain::new(surfaces, gaps.into());
        let cells = pass.terrain_cells(&terrain);
        let end = (grove.surface.y + 1).cast_unsigned() as usize;
        assert_eq!(cells.len(), end.div_ceil(width) * CELL_COUNT);
        assert_eq!(cells[width - 1], BlockId::AIR);
        let layer = &cells[sea * COLUMN_CELLS..];
        assert_ne!(layer[0], BlockId::AIR);
        assert_eq!(layer[width - 1..=width + 1], [BlockId::AIR; 3]);
        assert_ne!(layer[width + 2], BlockId::AIR);
    }
}
