//! Carve shallow fresh water into level wetland surfaces.

use std::{cell::OnceCell, sync::Arc};

use glam::IVec2;
use voxelith_core::{BlockPos, CHUNK_SIZE, ColumnPos, LocalIndex, SEA_LEVEL};

use super::{
    ColumnCells, ColumnPass, ColumnSites, ColumnTerrain, Surface, SurfaceSite,
};
use crate::{
    Field2, Generator, Landform, WorldSeed,
    seed::{NoisePatch, PatchSize},
};

/// Seed the two horizontal fields only once per wetland pack.
pub(crate) struct PoolFields {
    wetland: u8,
    patch: NoisePatch,
    depth: Field2,
}

impl PoolFields {
    const WAVELENGTH: f64 = 12.;
    /// No pool is carved deeper than this.
    const DEEPEST: i32 = 2;
    // Across seeds 1..=4, about 94% of the patch survives the height and
    // bank checks. Compensate to cover 35% of the whole exposed wetland.
    const PATCH_COVER: f64 = 0.35 / 0.94;

    /// Resolve the validated pack index and the two fields of this world.
    pub(crate) fn new(seed: WorldSeed, landforms: &[Landform]) -> Option<Self> {
        let index = landforms.iter().position(|form| form.code == "wetland")?;
        let size = PatchSize {
            wavelength: Self::WAVELENGTH,
            cover: Self::PATCH_COVER,
        };
        Some(Self {
            wetland: index as u8,
            patch: NoisePatch::new(seed, WorldSeed::POOL_PATCH, size),
            depth: Field2::new(&seed, WorldSeed::POOL_DEPTH),
        })
    }

    /// Reject the ocean floor and higher blended slopes before sampling any noise.
    fn eligible(&self, surface: &Surface) -> bool {
        surface.landform == self.wetland
            && surface.sunk == 0
            && (SEA_LEVEL..=SEA_LEVEL + 2).contains(&surface.y)
    }
}

impl ColumnTerrain {
    /// Require a solid bed or bank throughout the span, even below an overhang.
    fn solid_span(&self, index: usize, bottom: i32, top: i32) -> bool {
        if self.surfaces.get(index).expect("local rim").y < top {
            return false;
        }
        // Gaps are sorted by site and their ends are exclusive. Only the
        // first gap reaching above the bottom can intersect the water.
        let next = self.gaps.partition_point(|gap| {
            (usize::from(gap.index), i32::from(gap.end)) <= (index, bottom)
        });
        self.gaps.get(next).is_none_or(|gap| {
            usize::from(gap.index) != index || i32::from(gap.start) > top
        })
    }

    /// Find the lowest ground that holds or may hold water on a line of the bare land.
    pub(crate) fn wet_bed(
        &self,
        world: &Generator,
        index: usize,
    ) -> Option<i32> {
        let surface = self.surface(index);
        let undercut = self.gaps_at(index).first();
        let undercut = undercut.filter(|gap| i32::from(gap.start) < SEA_LEVEL);
        let pools = &world.rules().pools;
        if let Some(gap) = undercut {
            Some(i32::from(gap.start) - 1)
        } else if surface.water_depth() > 0 {
            Some(surface.y)
        } else if pools.as_ref().is_some_and(|it| it.eligible(surface)) {
            Some(surface.y - PoolFields::DEEPEST)
        } else {
            None
        }
    }

    /// Derive beds and roots once, without coupling cache initialization to block writes.
    pub(crate) fn sites(
        &self,
        world: &Generator,
        column: ColumnPos,
    ) -> &Arc<ColumnSites> {
        self.sites.get_or_init(|| {
            let pass = ColumnPass::new(world, column);
            let mut surfaces = Arc::clone(&self.surfaces);
            let mut pools = Vec::new();
            // Ordinary columns keep the same immutable surface allocation.
            if let Some(fields) = &world.rules().pools
                && surfaces.iter().any(|s| fields.eligible(s))
            {
                pools = pass.carve_pools(
                    self,
                    fields,
                    Arc::make_mut(&mut surfaces),
                );
            }
            Arc::new(ColumnSites {
                roots: pass.roots_in(&surfaces),
                surfaces,
                pools,
            })
        })
    }
}

impl ColumnPass<'_> {
    /// Compare each candidate against the original banks and record the changed sites.
    fn carve_pools(
        &self,
        raw: &ColumnTerrain,
        fields: &PoolFields,
        surfaces: &mut [Surface],
    ) -> Vec<u16> {
        let rules = self.world.rules();
        let mut pools = Vec::new();
        let border = rules.border.cells();
        let size = IVec2::splat(CHUNK_SIZE);
        let column = self.column();
        // Pin only raw cache entries. Resolving neighbouring roots here could
        // wait on this very pool, and reading carved beds would split patches.
        let neighbours = [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y]
            .map(|dir| (dir, OnceCell::new()));
        for (i, site) in surfaces.iter_mut().enumerate() {
            if !fields.eligible(site) {
                continue;
            }
            let p = self.position(i);
            if !fields.patch.covers(p) {
                continue;
            }
            let q = p.as_dvec2() / PoolFields::WAVELENGTH;
            let depth = 1 + u8::from(fields.depth.sample(q.x, q.y) > 0.);
            let bed = site.y - i32::from(depth);
            if !raw.solid_span(i, bed, site.y) {
                continue;
            }
            let retained = neighbours.iter().all(|(dir, neighbour)| {
                let near = p + *dir;
                // A clipped neighbour is air even if density predicts a high wall.
                if !border.contains(&near.x) || !border.contains(&near.y) {
                    return false;
                }
                let local = near.rem_euclid(size).as_u8vec2();
                let index = LocalIndex::column_index(local.x, local.y);
                let other = BlockPos::level(near).column();
                let rim: &ColumnTerrain = if other == column {
                    raw
                } else {
                    // No cave comes near a pool, so the bare land will do.
                    neighbour.get_or_init(|| self.world.relief(other))
                };
                rim.solid_span(index, bed + 1, site.y)
            });
            if retained {
                site.pool_depth = depth;
                site.y = bed;
                pools.push(i as u16);
            }
        }
        pools
    }

    /// Flood the carved cells and thaw a bed that a deep glacier still covers.
    pub(super) fn fill_pools(
        &self,
        sites: &ColumnSites,
        cells: &mut ColumnCells,
    ) {
        let rules = self.world.rules();
        for i in sites.pools.iter().map(|&index| usize::from(index)) {
            let surface = sites.surfaces.get(i).expect("carved site");
            let site = SurfaceSite::new(surface, i).expect("pool in the world");
            // Adjacent ice stays intact.
            if cells.at(site.ground) == rules.layers.ice {
                let ground = rules.ground(surface, self.position(i));
                cells.put(site.ground, ground);
            }
            for height in 1..=usize::from(surface.pool_depth) {
                cells.put(site.above(height), rules.layers.fresh_water);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::OnceLock;

    use voxelith_core::{BlockId, COLUMN_CELLS};

    use super::{super::Gap, *};
    use crate::tests::Bundled;

    impl NoisePatch {
        /// Force a patch to span an entire fixture, leaving only the other rules.
        fn everywhere() -> Self {
            let size = PatchSize::try_from((1., 1.)).unwrap();
            Self::new(WorldSeed(0), 0, size)
        }
    }

    #[derive(Default)]
    struct Survey {
        wetland: usize,
        flat: usize,
        pools: usize,
    }

    impl Survey {
        /// Keep landform blends intact while isolating them from the independent ocean shift.
        fn sample() -> &'static Self {
            static SAMPLE: OnceLock<Survey> = OnceLock::new();
            SAMPLE.get_or_init(|| {
                let mut pack = Bundled::load();
                pack.config.land_cover = 1.;
                let forms = &pack.config.landforms;
                let wetland = forms
                    .iter()
                    .position(|form| form.code == "wetland")
                    .expect("bundled wetland");
                // The landform picker applies rainfall at the climate cell centre.
                let gate = forms[wetland].climate;
                assert!(gate.contains(5., 0.55));
                assert!(!gate.contains(5., 0.55_f32.next_down()));
                let water = pack.id("water-fresh");
                let mut survey = Self::default();
                for seed in 1..=4 {
                    let world = pack.world(seed);
                    for z in (-64..64).step_by(4) {
                        for x in (-64..64).step_by(4) {
                            let pass =
                                ColumnPass::new(&world, ColumnPos::new(x, z));
                            survey.measure(&pass, wetland, water);
                        }
                    }
                }
                survey
            })
        }

        /// Count the original surface and actual water, including all blended slopes.
        fn measure(
            &mut self,
            pass: &ColumnPass<'_>,
            wetland: usize,
            water: BlockId,
        ) {
            let world = pass.world;
            let centre = pass.origin + IVec2::splat(CHUNK_SIZE / 2);
            let form = pass.region.landform(&world.rules().landforms, centre);
            if usize::from(form.dominant) != wetland {
                return;
            }
            let pos = pass.column();
            let raw = world.reliefs.get_or_build(pos, || pass.build());
            let chunks = world.generate_column(pos);
            for (i, site) in raw.surfaces.iter().enumerate() {
                if usize::from(site.landform) != wetland {
                    continue;
                }
                self.wetland += 1;
                let flat = (SEA_LEVEL..=SEA_LEVEL + 2).contains(&site.y);
                self.flat += usize::from(flat);
                let index = LocalIndex::from_column(
                    i,
                    site.y.rem_euclid(CHUNK_SIZE) as u8,
                );
                let layer = (site.y / CHUNK_SIZE).cast_unsigned() as usize;
                if chunks[layer].get(index) == water {
                    assert!(flat, "pool outside the elevation band");
                    self.pools += 1;
                }
            }
        }
    }

    /// A pinned wetland must use its own banks even after eviction from the cache.
    #[test]
    fn pinned_pool_banks_survive_eviction() {
        let mut config = Bundled::load().config;
        config.trees.species.clear();
        let mut world = Generator::new(7, 64, config);
        let fields = world.rules.pools.as_mut().unwrap();
        fields.patch = NoisePatch::everywhere();
        let wet = Surface::builder()
            .y(SEA_LEVEL + 1)
            .landform(fields.wetland)
            .temperature(8.)
            .rainfall(0.7)
            .forest(0.)
            .build();
        // The replacement cache entry has a different height to expose a second fetch.
        let pinned = ColumnTerrain::new(vec![wet; COLUMN_CELLS], Vec::new());
        let mut low = wet;
        low.y -= 10;
        world.reliefs.get_or_build(ColumnPos::default(), || {
            ColumnTerrain::new(vec![low; COLUMN_CELLS], Vec::new())
        });
        let sites = pinned.sites(&world, ColumnPos::default());
        assert!(sites.height(IVec2::splat(16)) < wet.y);
    }

    /// A high ledge with air underneath cannot retain a pool across the -1/0 seam.
    #[test]
    fn pools_stop_at_undercuts_and_clipped_walls() {
        let mut pack = Bundled::load();
        let [water, mud] = ["water-fresh", "mud"].map(|name| pack.id(name));
        pack.config.trees.species.clear();
        let mut world = Generator::new(7, 12, pack.config);
        let fields = world.rules.pools.as_mut().unwrap();
        fields.patch = NoisePatch::everywhere();
        let wet = Surface::builder()
            .y(SEA_LEVEL + 1)
            .landform(fields.wetland)
            .temperature(8.)
            .rainfall(0.7)
            .forest(0.)
            .build();
        for column in [ColumnPos(IVec2::NEG_X), ColumnPos(IVec2::ZERO)] {
            world.reliefs.get_or_build(column, || {
                let mut surfaces = vec![wet; COLUMN_CELLS];
                let mut gaps = Vec::new();
                if column == ColumnPos::default() {
                    let i = LocalIndex::column_index(0, 4);
                    surfaces[i].y += 1;
                    let gap = Gap::builder()
                        .index(i as u16)
                        .start(wet.y.cast_unsigned() as u16)
                        .end((wet.y + 1).cast_unsigned() as u16);
                    gaps.push(gap.build());
                }
                ColumnTerrain::new(surfaces, gaps)
            });
        }
        // Both sides can discover the seam concurrently. Replaying the
        // finished cache in reverse order must leave every block identical.
        let (left, right) = std::thread::scope(|scope| {
            let left =
                scope.spawn(|| world.generate_column(ColumnPos(IVec2::NEG_X)));
            let right = world.generate_column(ColumnPos::default());
            (left.join().unwrap(), right)
        });
        assert!(right == world.generate_column(ColumnPos::default()));
        assert!(left == world.generate_column(ColumnPos(IVec2::NEG_X)));
        let at = |x: u8, z: u8| left[5].get(LocalIndex::new(x, 1, z));
        assert_eq!(right[5].get(LocalIndex::new(0, 1, 4)), BlockId::AIR);
        assert_eq!(at(31, 4), mud, "the ledge has an open side");
        assert_eq!(at(31, 5), water, "an intact seam must not block water");
        assert_eq!(at(20, 5), mud, "the world wall is an open side");
        assert_eq!(at(19, 5), BlockId::AIR, "outside the border");
    }

    /// Keep even blended wetland terrain close to the water table before carving.
    #[test]
    fn wetland_surface_is_flat() {
        let sample = Survey::sample();
        assert!(
            sample.wetland >= 2000,
            "only {} wetland cells",
            sample.wetland
        );
        let ratio = sample.flat as f64 / sample.wetland as f64;
        eprintln!(
            "Flat wetland: {}/{} = {ratio:.6}",
            sample.flat, sample.wetland
        );
        assert!(ratio >= 0.90, "{ratio:.6}");
    }

    /// Count actual water against the entire wetland, including rejected slopes.
    #[test]
    fn pools_cover_about_a_third() {
        let sample = Survey::sample();
        let ratio = sample.pools as f64 / sample.wetland as f64;
        eprintln!(
            "Wetland pools: {}/{} = {ratio:.6}",
            sample.pools, sample.wetland
        );
        assert!((0.30..=0.40).contains(&ratio), "{ratio:.6}");
    }
}
