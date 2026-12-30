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
    Cave, Generator, RockStrata, Stratum, area::IRect, region::RegionMaps,
    trees::TreeRoot,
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
    /// A house stands here. The ground below its floor is still as high as before.
    #[builder(default)]
    pub(super) built: bool,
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

    /// Tell whether nothing can grow or lie here, whatever the climate allows.
    pub(super) fn is_barren(&self) -> bool {
        self.sunk > 0 || self.built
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

/// A small square of lines within one column.
///
/// Caves and lodes look at the bare land far away from the columns that are due. They only need
/// a few places there, and the land of a whole column would take many times longer.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Tile(pub(crate) IVec2);

impl Tile {
    /// The lines on each side, so that whole tiles fit into a column.
    pub(crate) const SIZE: i32 = 8;

    /// Find the tile of a line, and the number of the line in it.
    pub(crate) fn of(p: IVec2) -> (Self, usize) {
        let size = IVec2::splat(Self::SIZE);
        let local = p.rem_euclid(size);
        let index = local.y * Self::SIZE + local.x;
        let tile = Self(p.div_euclid(size));
        (tile, index.cast_unsigned() as usize)
    }

    /// Cover all lines, in the order of their numbers.
    pub(crate) fn area(self) -> IRect {
        let min = self.0 * Self::SIZE;
        IRect {
            min,
            max: min + Self::SIZE - 1,
        }
    }
}

impl Generator {
    /// Shape the bare land of one tile.
    pub(crate) fn tile(&self, tile: Tile) -> Arc<ColumnTerrain> {
        self.tiles.get_or_build(tile, || {
            let area = tile.area();
            let column = area.min.div_euclid(IVec2::splat(CHUNK_SIZE));
            ColumnPass::new(self, column).build_part(area)
        })
    }

    /// Read the terrain that lodes depend on around one line, along with the number of the line
    /// in it. Whatever depends on lodes must stay out of it.
    fn bare_terrain(&self, p: IVec2) -> (Arc<ColumnTerrain>, usize) {
        let pos = BlockPos(IVec3::new(p.x, 0, p.y));
        // Around the columns that are due, all of the land is there already.
        if let Some(relief) = self.reliefs.ready(pos.column()) {
            return (relief, pos.local().column());
        }
        let (tile, index) = Tile::of(p);
        (self.tile(tile), index)
    }

    /// Read the bare surface of one place, which must lie inside of the border.
    ///
    /// Lodes depend on this land, so whatever depends on lodes, such as a cave, must stay out
    /// of it.
    pub(crate) fn bare_surface(&self, p: IVec2) -> Surface {
        let (terrain, index) = self.bare_terrain(p);
        *terrain.surface(index)
    }

    /// Fill one vertical line of the world as [`Self::bare_surface`] knows it.
    pub(crate) fn bare_line(&self, p: IVec2) -> BareLine {
        let pos = BlockPos(IVec3::new(p.x, 0, p.y));
        let (terrain, index) = self.bare_terrain(p);
        let pass = ColumnPass::new(self, pos.column());
        let blocks = pass.line(&terrain, index, p);
        let surface = *terrain.surface(index);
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
    /// Find the hole in the ground to which a cell below the surface belongs, among all those of
    /// a column.
    pub(crate) fn find(gaps: &[Self], index: usize, y: i32) -> Option<&Self> {
        // Gaps are sorted, and only the last one that starts below can reach this cell.
        let next = gaps.partition_point(|gap| {
            (usize::from(gap.index), i32::from(gap.start)) <= (index, y)
        });
        let last = next.checked_sub(1).and_then(|at| gaps.get(at));
        last.filter(|gap| {
            usize::from(gap.index) == index && y < i32::from(gap.end)
        })
    }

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

    /// Share all holes, sorted by their lines.
    pub(crate) fn gaps(&self) -> Arc<[Gap]> {
        Arc::clone(&self.gaps)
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
    fn profiles(&self, part: IRect) -> Vec<Profile<'a>> {
        let rules = self.world.rules();
        part.cells()
            .map(|p| {
                let climate = self.region.climate(p.x, p.y);
                let form = self.region.landform(&rules.landforms, p);
                Profile::new(climate, form)
            })
            .collect()
    }

    /// Shape the bare land of the whole column.
    pub(super) fn build(&self) -> ColumnTerrain {
        self.build_part(self.area())
    }

    /// Shape the bare land of some lines of this column, which count from zero row by row. They
    /// are the same as in the whole column.
    ///
    /// Trim each vertical scan to its shifted density ceiling before encoding holes.
    pub(crate) fn build_part(&self, part: IRect) -> ColumnTerrain {
        let profiles = self.profiles(part);
        let lattice = self.lattice(part, &profiles);
        let mut surfaces = Vec::with_capacity(profiles.len());
        let mut gaps = Vec::new();
        for (p, profile) in part.cells().zip(profiles) {
            let [x, z] = (p - self.origin).as_usizevec2().to_array();
            let solid = lattice.solids(x, z, &profile);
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
            let seabed = &self.world.rules().seabed;
            let outcrop = seabed.outcrop(p, &profile.climate, y);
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
        (index, p): (usize, IVec2),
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

    /// Fill a single vertical line of this column on its own. The terrain may be only a part of
    /// the column, in which the line has another number.
    fn line(
        &self,
        terrain: &ColumnTerrain,
        index: usize,
        p: IVec2,
    ) -> [BlockId; ColumnTerrain::HEIGHT] {
        let strata = self.world.rules().strata.sample(self.origin);
        let mut line = [BlockId::AIR; ColumnTerrain::HEIGHT];
        self.fill_line(terrain, &strata, (index, p), &mut line);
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
        let line = self.line(&terrain, index, self.position(index));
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
                    let at = (start + x, p);
                    ends[x] = self.fill_line(terrain, &strata, at, line);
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
        // Later passes ask for the same buildings again, but only once per column.
        let area = IRect::column(column);
        let ruins: Vec<_> = self.world.ruins_near(area).collect();
        let colonies: Vec<_> = self.world.colonies_near(area).collect();
        // Walls keep clear of the trees, and nothing smaller gets into the walls.
        self.build_ruins(&ruins, &sites.surfaces, &mut cells);
        // Houses have floors of their own, so nothing grows on the ground below them.
        let surfaces =
            self.build_houses(&colonies, &sites.surfaces, &mut cells);
        // The first signs of ore keep their place before any other loose stones.
        let is_built = |p: IVec2| {
            colonies.iter().any(|it| it.claims(IRect::at(p)))
                || ruins.iter().any(|it| it.area.contains(p))
        };
        self.mark_lodes(&lodes, is_built, &surfaces, &mut cells);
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
    use glam::Vec3Swizzles;

    use super::*;
    use crate::tests::{Bundled, Grove};

    /// A pack may raise its rocks by up to 255 blocks, but the world ends above them.
    #[test]
    fn rocks_end_at_the_top_of_the_world() {
        let world = Grove::load().world(1);
        let pass = ColumnPass::new(&world, IVec2::ZERO);
        let profiles = pass.profiles(pass.area());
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

    /// Nothing grows below a house, but the ground there is still as high as before. The mouth
    /// of a cave is lower than the land that it cuts into.
    #[test]
    fn houses_leave_the_ground_as_it_is() {
        let ground = Grove::load().surface;
        let y = ground.y;
        let mut house = ground;
        house.built = true;
        let mut mouth = ground;
        (mouth.y, mouth.sunk) = (y - 3, 3);
        for (surface, barren) in [(ground, false), (house, true), (mouth, true)]
        {
            assert_eq!(surface.is_barren(), barren);
            assert_eq!(SurfaceSite::new(&surface, 0).is_none(), barren);
            assert_eq!(surface.natural().y, y);
        }
    }

    /// Caves and lodes only shape the places they look at, and those must be the same as in the
    /// whole column: every tile, its seams, single lines, holes and all.
    #[test]
    fn parts_match_the_whole_column() {
        let pack = Bundled::load();
        let world = pack.world(1);
        let mut holes = 0;
        for i in 0..400 {
            let column = IVec2::new(i * 37 % 211 - 105, i * 53 % 197 - 98);
            let pass = ColumnPass::new(&world, column);
            let whole = pass.build();
            // Few columns have any holes, and those are the best to look at.
            if whole.gaps.is_empty() && i % 16 > 0 {
                continue;
            }
            let same = |part: &ColumnTerrain, own: usize, p: IVec2| {
                let index = BlockPos(p.extend(0).xzy()).local().column();
                let [new, old] = [part.surface(own), whole.surface(index)];
                assert_eq!((new.y, new.landform), (old.y, old.landform), "{p}");
                assert_eq!(new.cover, old.cover, "{p}");
                assert_eq!(new.temperature, old.temperature, "{p}");
                let lines = [part.gaps_at(own), whole.gaps_at(index)];
                let [new, old] = lines.map(|gaps| {
                    let ends = gaps.iter().map(|gap| (gap.start, gap.end));
                    ends.collect::<Vec<_>>()
                });
                assert_eq!(new, old, "{p}");
                new.len()
            };
            for p in pass.area().cells() {
                let (tile, own) = Tile::of(p);
                holes += same(&world.tile(tile), own, p);
                if (p.x + p.y) % 11 == 0 {
                    let line = pass.build_part(IRect { min: p, max: p });
                    same(&line, 0, p);
                }
            }
            // Whatever asks for a single place gets the same answer with the whole column there.
            let p = pass.origin + 13;
            let before = world.bare_line(p);
            world.relief(column);
            let after = world.bare_line(p);
            assert_eq!(before.blocks, after.blocks);
            assert_eq!(before.rock, after.rock);
        }
        assert!(holes > 5, "{holes}");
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
