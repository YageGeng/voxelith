//! Seed flower patches once, then decorate vacant surfaces in world space.
use glam::IVec2;
use voxelith_core::{BlockId, LocalIndex};

use crate::{
    ColumnRules, Field2, Vegetation, WorldSeed,
    climate::CellClimate,
    column::{ColumnPass, Surface, SurfaceSite},
    config::{Flower, Plant},
};

/// Keep the calibrated threshold with the exact field used to sample this species.
pub(super) struct FlowerPatch {
    flower: Flower,
    field: Field2,
    threshold: f64,
}

impl FlowerPatch {
    const SAMPLE_SIDE: u32 = 256;
    // A non-integral stride covers 360 wavelengths without locking samples
    // to the same fractional location in every cell of the noise lattice.
    const SAMPLE_STRIDE: f64 = std::f64::consts::SQRT_2;

    /// Give each entry a stable noise channel in the pack's priority order.
    fn new(
        flower: Flower,
        seed: WorldSeed,
        index: usize,
        samples: &mut Vec<f64>,
    ) -> Self {
        let field = Field2::new(&seed, WorldSeed::FLOWER_PATCH + index as u32);
        // Keep disabled entries in place so later density channels do not shift.
        let threshold = if flower.density <= 0. || flower.cover <= 0. {
            f64::INFINITY
        } else if flower.cover >= 1. {
            f64::NEG_INFINITY
        } else {
            Self::calibrate(&field, flower.cover, samples)
        };
        Self {
            flower,
            field,
            threshold,
        }
    }

    /// Refill the shared quantile buffer only for nonconstant, active fields.
    fn calibrate(field: &Field2, cover: f64, samples: &mut Vec<f64>) -> f64 {
        // Allocate lazily on the first real patch, then reuse the same storage.
        samples.clear();
        samples.reserve_exact(Self::SAMPLE_SIDE.pow(2) as usize);
        for z in 0..Self::SAMPLE_SIDE {
            for x in 0..Self::SAMPLE_SIDE {
                samples.push(field.sample(
                    f64::from(x) * Self::SAMPLE_STRIDE,
                    f64::from(z) * Self::SAMPLE_STRIDE,
                ));
            }
        }
        // Partition only at the requested quantile rather than sorting the full grid.
        #[expect(
            clippy::cast_sign_loss,
            reason = "cover is validated in 0..=1"
        )]
        let rank = ((1. - cover) * (samples.len() - 1) as f64) as usize;
        *samples.select_nth_unstable_by(rank, f64::total_cmp).1
    }

    /// Sample the patch at the configured wavelength in world blocks.
    fn covers(&self, p: IVec2) -> bool {
        // Constant coverage never needs coordinate division or a noise lookup.
        if self.threshold.is_infinite() {
            return self.threshold.is_sign_negative();
        }
        let q = p.as_dvec2() / self.flower.patch;
        self.field.sample(q.x, q.y) > self.threshold
    }
}

impl Vegetation {
    /// Bind each flower to a seed-specific field and threshold in priority order.
    pub(crate) fn seeded(self, seed: WorldSeed) -> Vegetation<FlowerPatch> {
        // An empty ground list disables the whole pass, including its noise fields.
        let flowers = if self.ground.is_empty() {
            Vec::new()
        } else {
            let mut samples = Vec::new();
            self.flowers
                .into_iter()
                .enumerate()
                .map(|(i, flower)| {
                    FlowerPatch::new(flower, seed, i, &mut samples)
                })
                .collect()
        };
        Vegetation::builder()
            .ground(self.ground)
            .cover(self.cover)
            .grass(self.grass)
            .ferns(self.ferns)
            .flowers(flowers)
            .build()
    }
}

impl ColumnRules {
    /// Give suitable flower patches first refusal, then draw forest or grass cover.
    fn choose_plant(
        &self,
        p: IVec2,
        surface: &Surface,
        grass: &mut Vec<(Plant, f32)>,
    ) -> Option<Plant> {
        // Every decision here shares a position but keeps its own channel.
        let plants = &self.vegetation;
        let draw = self.seed.at(p.x.into(), surface.y.into(), p.y.into());
        for (i, patch) in plants.flowers.iter().enumerate() {
            let flower = &patch.flower;
            // A failed density draw can skip noise without advancing any other draw.
            if flower
                .climate
                .contains(surface.temperature, surface.rainfall)
                && draw.unit(WorldSeed::FLOWER_DRAW + i as u32) < flower.density
                && patch.covers(p)
            {
                return Some(flower.plant);
            }
        }
        let cover = plants.cover.rain.at(surface.rainfall)
            * (1. - plants.cover.forest_penalty * surface.forest);
        if draw.unit(WorldSeed::VEGETATION_COVER) >= f64::from(cover) {
            return None;
        }
        let unit = draw.unit(WorldSeed::VEGETATION_PICK);
        let ferns = &plants.ferns;
        if surface.forest >= ferns.min_forest
            && draw.unit(WorldSeed::FERN_DRAW)
                < f64::from(ferns.share.at(surface.forest))
        {
            // A strict upper bound skips zero-width intervals, including an
            // entirely weightless palette, without resumming the fern table.
            let target = unit * ferns.blocks.last()?.1;
            return ferns
                .blocks
                .iter()
                .find(|(_, end)| target < *end)
                .map(|(plant, _)| *plant);
        }
        let fertility = CellClimate::fertility(
            surface.temperature,
            surface.rainfall,
            surface.y,
        );
        // Evaluate each curve once. Retain the original sum and subtraction
        // order and exclude zero weights from the last-entry rounding fallback.
        grass.clear();
        grass.extend(plants.grass.iter().filter_map(|(plant, curve)| {
            let weight = curve.at(fertility);
            (weight > 0.).then_some((*plant, weight))
        }));
        WorldSeed::weighted_pick(unit, grass.iter().copied())
    }
}

impl Plant {
    /// Check headroom before writing either half, including at the world ceiling.
    fn place(self, site: &SurfaceSite<'_>, cells: &mut Vec<BlockId>) {
        // The root is already vacant. Test and write the upper cell relative
        // to the same ground so the ceiling and occupancy checks agree.
        let root = match self.upper {
            Some(top) if !site.place_above(cells, 2, top) => self.fallback,
            _ => Some(self.block),
        };
        if let Some(block) = root {
            site.place_above(cells, 1, block);
        }
    }
}

impl ColumnPass<'_> {
    /// Visit the cached surfaces once, skipping clipped terrain and occupied cells.
    pub(crate) fn vegetate(
        &self,
        surfaces: &[Surface],
        cells: &mut Vec<BlockId>,
    ) {
        let rules = self.world.rules();
        let plants = &rules.vegetation;
        // Avoid walking every surface when this pack has no eligible substrate.
        if plants.ground.is_empty() {
            return;
        }
        // Share scratch space across this column without limiting pack size.
        let mut grass = Vec::with_capacity(plants.grass.len());
        for (i, surface) in surfaces.iter().enumerate() {
            let Some(site) = SurfaceSite::new(surface, i) else {
                continue;
            };
            // Clipped columns contain air or unallocated sky, neither a valid support.
            if !cells
                .get(site.ground)
                .is_some_and(|id| plants.ground.contains(id))
                || !site.vacant(cells)
            {
                continue;
            }
            let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
            let p = self.origin + IVec2::new(x.into(), z.into());
            if let Some(plant) = rules.choose_plant(p, surface, &mut grass) {
                plant.place(&site, cells);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::OnceCell, path::Path};

    use super::*;
    use crate::{Generator, WorldGenConfig};
    use voxelith_core::{
        BlockRegistry, CHUNK_SIZE, COLUMN_CELLS, Content, WORLD_HEIGHT,
        WorldBorder,
    };

    /// Resolve the configuration against the same IDs used to inspect generated cells.
    struct Bundled {
        registry: BlockRegistry,
        config: WorldGenConfig,
    }

    impl Bundled {
        /// Load the bundled pack and its validated vegetation rules together.
        fn load() -> Self {
            let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
            let registry = Content::load(root).unwrap().blocks;
            let config = WorldGenConfig::load(root, &registry).unwrap();
            Self { registry, config }
        }

        /// Isolate the fern and grass draws from flowers and bare-ground rolls.
        fn continuous_cover() -> Self {
            let mut bundled = Self::load();
            let plants = &mut bundled.config.vegetation;
            plants.flowers.clear();
            plants.cover.rain = vec![(0., 1.)].try_into().unwrap();
            plants.cover.forest_penalty = 0.;
            bundled
        }

        /// Isolate each world's seeded fields while retaining the pack for assertions.
        fn world(&self, seed: i64) -> Generator {
            Generator::new(
                seed,
                WorldBorder::DEFAULT_RADIUS,
                self.config.clone(),
            )
        }
    }

    /// Hold fertility fixed and vary only the forest gate and interpolated share.
    #[test]
    fn fern_selection_obeys_forest_and_share() {
        let mut bundled = Bundled::continuous_cover();
        let [short, fern, large] =
            ["base:grass-short", "base:fern", "base:fern-large-lower"]
                .map(|code| bundled.registry.id(code).unwrap());
        let plants = &mut bundled.config.vegetation;
        plants.grass.retain(|(plant, _)| plant.block == short);
        plants.ferns.min_forest = 0.5;
        plants.ferns.share = vec![(0.5, 0.25), (1., 1.)].try_into().unwrap();
        let world = bundled.world(7);
        let rules = world.rules();
        let mut grass = Vec::new();
        // Below the gate even the nonzero left endpoint must never select a fern.
        for (forest, share) in
            [(0.25, 0.), (0.5, 0.25), (0.75, 0.625), (1., 1.)]
        {
            let surface = Surface::builder()
                .y(voxelith_core::SEA_LEVEL)
                .temperature(15.)
                .rainfall(1.)
                .forest(forest)
                .oceanicity(0.)
                .build();
            for x in -256..256 {
                let p = IVec2::new(x, -x);
                let draw =
                    rules.seed.at(x.into(), surface.y.into(), (-x).into());
                // The bundled fern weights are 3:1, independent of forest density.
                let expected = if draw.unit(WorldSeed::FERN_DRAW) >= share {
                    short
                } else if draw.unit(WorldSeed::VEGETATION_PICK) < 0.75 {
                    fern
                } else {
                    large
                };
                let chosen = rules.choose_plant(p, &surface, &mut grass);
                assert_eq!(
                    chosen.map(|plant| plant.block),
                    Some(expected),
                    "{forest} at {p}"
                );
            }
        }
    }

    /// Complementary weights let each draw identify a specific grass at known fertility.
    #[test]
    fn grass_selection_tracks_fertility_and_skips_zero_weights() {
        let mut bundled = Bundled::continuous_cover();
        let [short, tall] = ["base:grass-short", "base:grass-tall"]
            .map(|code| bundled.registry.id(code).unwrap());
        // Leave zero weights between and after the two active entries.
        for (plant, curve) in &mut bundled.config.vegetation.grass {
            *curve = if plant.block == short {
                vec![(0., 4.), (1., 0.)]
            } else if plant.block == tall {
                vec![(0., 0.), (1., 4.)]
            } else {
                vec![(0., 0.)]
            }
            .try_into()
            .unwrap();
        }
        let world = bundled.world(7);
        let rules = world.rules();
        let mut grass = Vec::new();
        // At sea level, warmth is 0, 1/2 or 1 at these three temperatures.
        for (temperature, rainfall, fertility) in [
            (-5., 1., 0.),
            (5., 1., 0.5),
            (15., 0.25, 0.25),
            (15., 1., 1.),
        ] {
            let surface = Surface::builder()
                .y(voxelith_core::SEA_LEVEL)
                .temperature(temperature)
                .rainfall(rainfall)
                .forest(0.)
                .oceanicity(0.)
                .build();
            for x in -256..256 {
                let p = IVec2::new(x, 0);
                let draw = rules.seed.unit(
                    x.into(),
                    surface.y.into(),
                    0,
                    WorldSeed::VEGETATION_PICK,
                );
                let expected = if draw < 1. - fertility { short } else { tall };
                let chosen = rules.choose_plant(p, &surface, &mut grass);
                assert_eq!(
                    chosen.map(|plant| plant.block),
                    Some(expected),
                    "{fertility} at {p}"
                );
            }
        }
        // Reusing a populated scratch buffer must not resurrect an old choice.
        for (_, curve) in &mut bundled.config.vegetation.grass {
            *curve = vec![(0., 0.)].try_into().unwrap();
        }
        let empty = bundled.world(7);
        let surface = Surface::builder()
            .y(voxelith_core::SEA_LEVEL)
            .temperature(15.)
            .rainfall(1.)
            .forest(0.)
            .oceanicity(0.)
            .build();
        assert!(
            empty
                .rules()
                .choose_plant(IVec2::ZERO, &surface, &mut grass)
                .is_none()
        );
    }

    /// Count all wet, open grass-soil surfaces, including those occupied by earlier passes.
    #[test]
    fn temperate_grassland_is_mostly_covered() {
        let bundled = Bundled::load();
        let registry = &bundled.registry;
        let world = bundled.world(1);
        let soils = [
            "base:soil-low-grass",
            "base:soil-medium-grass",
            "base:soil-high-grass",
        ]
        .map(|code| registry.id(code).unwrap());
        let (mut covered, mut total) = (0, 0);
        // Sample the same complete grid at one forest wavelength per step.
        for cz in (-64..=64).step_by(8) {
            for cx in (-64..=64).step_by(8) {
                let pos = IVec2::new(cx, cz);
                let origin = pos * CHUNK_SIZE;
                let region = world.region((origin.x, origin.y).into());
                let column = OnceCell::new();
                for i in 0..COLUMN_CELLS {
                    let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
                    let p = origin + IVec2::new(x.into(), z.into());
                    // Use the generator's climate lattice at the actual surface height.
                    let climate = region.climate(p.x, p.y);
                    if climate.rainfall < 0.6 {
                        continue;
                    }
                    let y = world.surface_height(p.x, p.y);
                    if climate.forest_at(y) >= 0.2 {
                        continue;
                    }
                    let chunks =
                        column.get_or_init(|| world.generate_column(pos));
                    let at = |h: i32| {
                        chunks[(h / CHUNK_SIZE).cast_unsigned() as usize].get(
                            LocalIndex::from_column(
                                i,
                                h.rem_euclid(CHUNK_SIZE) as u8,
                            ),
                        )
                    };
                    if soils.contains(&at(y)) {
                        total += 1;
                        let def = registry.def(at(y + 1)).unwrap();
                        if def.shape.is_cross() {
                            covered += 1;
                        }
                    }
                }
            }
        }
        assert!(total >= 2000, "only {total} qualifying surfaces");
        let ratio = f64::from(covered) / f64::from(total);
        eprintln!("Grassland vegetation: {covered}/{total} = {ratio:.6}");
        assert!(ratio >= 0.80, "{covered}/{total} = {ratio:.6}");
    }

    /// Check the patch area of every species independently across world seeds.
    #[test]
    fn flower_patches_match_configured_cover_in_world_space() {
        // Keep the world-space survey independent of the calibration grid.
        const TOLERANCE: f64 = 0.015;
        const SIDE: i32 = 256;
        let bundled = Bundled::load();
        for seed in 0..24 {
            let world = bundled.world(seed);
            // A missing field must fail the regression even if the others match.
            let patches = &world.rules().vegetation.flowers;
            assert_eq!(patches.len(), bundled.config.vegetation.flowers.len());
            for patch in patches {
                let mut covered = 0;
                // Sample one point per chunk in the opposite quadrant.
                for z in -SIDE..0 {
                    for x in -SIDE..0 {
                        let p = IVec2::new(x, z) * CHUNK_SIZE;
                        covered += i32::from(patch.covers(p));
                    }
                }
                let ratio = f64::from(covered) / f64::from(SIDE.pow(2));
                let cover = patch.flower.cover;
                let code = &bundled
                    .registry
                    .def(patch.flower.plant.block)
                    .unwrap()
                    .code;
                assert!(
                    (ratio - cover).abs() <= TOLERANCE,
                    "seed {seed} {code}: {covered}/{} = {ratio} vs. {cover}",
                    SIDE.pow(2)
                );
            }
        }
    }

    /// Compare complete generated columns before and after the last pass.
    #[test]
    fn vegetation_preserves_prior_placements() {
        let mut bundled = Bundled::load();
        let decorated = bundled.world(1);
        // Disable only this final pass for the reference world.
        bundled.config.vegetation.ground.clear();
        let reference = bundled.world(1);
        let registry = &bundled.registry;
        let earlier = [
            "base:loose-stones",
            "base:loose-sticks",
            "base:berry-bush-blueberry",
            "base:mushroom-bolete",
        ]
        .map(|code| registry.id(code).unwrap());
        let (mut plants, mut scatter) = (0, 0);
        for z in -2..=2 {
            for x in -2..=2 {
                let p = IVec2::new(x, z);
                let before = reference.generate_column(p);
                let after = decorated.generate_column(p);
                for (old, new) in before.iter().zip(&after) {
                    if old == new {
                        continue;
                    }
                    for (&a, &b) in
                        old.to_cells().iter().zip(new.to_cells().iter())
                    {
                        if earlier.contains(&a) {
                            scatter += 1;
                        }
                        if a != b {
                            assert_eq!(
                                a,
                                BlockId::AIR,
                                "overwrote {a:?} in {p}"
                            );
                            assert!(registry.def(b).unwrap().shape.is_cross());
                            plants += 1;
                        }
                    }
                }
            }
        }
        assert!(
            plants > 0 && scatter > 0,
            "{plants} plants, {scatter} earlier placements"
        );
    }

    /// A disabled pass and constant gates need no calibration buffer or noise lookup.
    #[test]
    fn inactive_and_constant_patches_skip_sampling() {
        let mut bundled = Bundled::load();
        bundled.config.vegetation.ground.clear();
        assert!(bundled.world(7).rules().vegetation.flowers.is_empty());
        let mut samples = Vec::new();
        for (density, cover, expected) in
            [(0., 0.5, false), (1., 0., false), (1., 1., true)]
        {
            let mut flower = bundled.config.vegetation.flowers[0].clone();
            flower.density = density;
            flower.cover = cover;
            let mut patch =
                FlowerPatch::new(flower, WorldSeed(7), 0, &mut samples);
            assert_eq!(samples.capacity(), 0);
            assert!(patch.threshold.is_infinite());
            // Poison the divisor after validation to catch accidental noise calls.
            patch.flower.patch = f64::NAN;
            assert_eq!(patch.covers(IVec2::ONE), expected);
        }
    }

    /// Reuse the sample allocation and keep later fields stable across inactive entries.
    #[test]
    fn flower_calibration_reuses_one_buffer_in_pack_order() {
        let mut bundled = Bundled::load();
        let flowers = &mut bundled.config.vegetation.flowers;
        let mut samples = Vec::new();
        let seed = WorldSeed(7);
        let first = FlowerPatch::new(flowers[0].clone(), seed, 0, &mut samples);
        assert!(first.threshold.is_finite());
        assert_eq!(samples.len(), 65_536);
        let allocation = samples.as_ptr();
        let second =
            FlowerPatch::new(flowers[1].clone(), seed, 1, &mut samples);
        assert_eq!(samples.as_ptr(), allocation);
        assert_eq!(samples.len(), 65_536);
        flowers[0].density = 0.;
        let world = bundled.world(7);
        let seeded = &world.rules().vegetation.flowers;
        assert_eq!(seeded[1].threshold.to_bits(), second.threshold.to_bits());
    }

    /// The final two cells can hold a pair, while one free cell only permits a fallback.
    #[test]
    fn paired_plants_respect_the_world_ceiling() {
        let bundled = Bundled::load();
        let rules = &bundled.config.vegetation;
        let grass = rules
            .grass
            .iter()
            .find(|(plant, _)| plant.upper.is_some())
            .unwrap()
            .0;
        let flower = rules
            .flowers
            .iter()
            .find(|flower| flower.plant.upper.is_some())
            .unwrap()
            .plant;
        let mut surface = Surface::builder()
            .y(WORLD_HEIGHT - 3)
            .temperature(10.)
            .rainfall(0.8)
            .forest(0.)
            .oceanicity(0.)
            .build();
        let site = SurfaceSite::new(&surface, COLUMN_CELLS - 1).unwrap();
        let mut cells =
            vec![BlockId::AIR; WORLD_HEIGHT as usize * COLUMN_CELLS];
        cells[site.ground] = rules.ground[0];
        grass.place(&site, &mut cells);
        assert_eq!(cells[site.ground + COLUMN_CELLS], grass.block);
        assert_eq!(cells.last().copied(), grass.upper);

        // Move the support up once. An impossible top must never grow a sky chunk.
        surface.y += 1;
        let site = SurfaceSite::new(&surface, COLUMN_CELLS - 1).unwrap();
        cells[site.ground] = rules.ground[0];
        *cells.last_mut().unwrap() = BlockId::AIR;
        flower.place(&site, &mut cells);
        assert_eq!(cells.last(), Some(&BlockId::AIR));
        grass.place(&site, &mut cells);
        assert_eq!(cells.last().copied(), grass.fallback);
        assert_eq!(cells.len(), WORLD_HEIGHT as usize * COLUMN_CELLS);
    }

    /// Place pairs across a layer seam and preserve both earlier decorations and overhangs.
    #[test]
    fn blocked_pairs_use_their_own_fallback() {
        let bundled = Bundled::load();
        let registry = &bundled.registry;
        let world = bundled.world(1);
        let pass = ColumnPass::new(&world, IVec2::ZERO);
        let ground = registry.id("base:soil-high-grass").unwrap();
        let obstacle = registry.id("base:leaves-oak").unwrap();
        let y = CHUNK_SIZE - 2;
        let surface = Surface::builder()
            .y(y)
            .temperature(10.)
            .rainfall(0.8)
            .forest(0.5)
            .oceanicity(0.)
            .build();
        let site = SurfaceSite::new(&surface, 0).unwrap();
        let start = site.ground;
        let rules = &bundled.config.vegetation;
        // Exercise the pack's actual alternatives without duplicating its species table.
        let plants = rules
            .grass
            .iter()
            .map(|(plant, _)| *plant)
            .chain(rules.ferns.blocks.iter().map(|(plant, _)| *plant))
            .chain(rules.flowers.iter().map(|flower| flower.plant));
        let (mut replaced, mut skipped) = (false, false);
        for plant in plants {
            let Some(upper) = registry.def(plant.block).unwrap().upper else {
                continue;
            };
            let mut cells = vec![BlockId::AIR; voxelith_core::CELL_COUNT];
            cells[start] = ground;
            plant.place(&site, &mut cells);
            assert_eq!(cells[start + COLUMN_CELLS], plant.block);
            assert_eq!(cells[start + 2 * COLUMN_CELLS], upper);
            cells[start + COLUMN_CELLS] = BlockId::AIR;
            cells[start + 2 * COLUMN_CELLS] = obstacle;
            plant.place(&site, &mut cells);
            assert_eq!(
                cells[start + COLUMN_CELLS],
                plant.fallback.unwrap_or(BlockId::AIR)
            );
            assert_eq!(cells[start + 2 * COLUMN_CELLS], obstacle);
            replaced |= plant.fallback.is_some();
            skipped |= plant.fallback.is_none();
            cells[start + COLUMN_CELLS] = obstacle;
            pass.vegetate(&[surface], &mut cells);
            assert_eq!(cells[start + COLUMN_CELLS], obstacle);
        }
        assert!(
            replaced && skipped,
            "expected pairs both with and without fallback"
        );
    }
}
