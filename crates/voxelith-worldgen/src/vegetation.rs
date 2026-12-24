//! Seed flower patches once, then decorate vacant surfaces in world space.
use glam::IVec2;
use voxelith_core::{BlockAttachments, BlockId};

use crate::{
    Vegetation, WorldSeed,
    aquatic::AquaticPatch,
    climate::CellClimate,
    column::{ColumnPass, Surface, SurfaceSite},
    config::{Community, Flower, Plant, Weight},
    seed::{NoisePatch, PositionSeed},
};

/// A flower with the noise that places its patches in the world.
pub(super) struct FlowerPatch {
    flower: Flower,
    noise: NoisePatch,
    // Keep density independent across communities as well as across species.
    channel: u32,
}

impl FlowerPatch {
    /// Give each entry a stable noise channel in the pack's priority order.
    fn new(flower: Flower, seed: WorldSeed, index: u32) -> Self {
        let field = WorldSeed::FLOWER_PATCH + index;
        Self {
            noise: NoisePatch::new(seed, field, flower.patch),
            flower,
            channel: WorldSeed::FLOWER_DRAW + index,
        }
    }
}

impl Vegetation {
    /// Give every plant of the pack its own noise fields in this world.
    pub(crate) fn seeded(
        self,
        seed: WorldSeed,
    ) -> Vegetation<FlowerPatch, AquaticPatch> {
        // Allocate channels from the last (fallback) community first. Inserting
        // specialized communities before grassland must not move its six fields.
        let mut end: usize =
            self.communities.iter().map(|c| c.flowers.len()).sum();
        let communities = self
            .communities
            .into_iter()
            .map(|community| {
                end -= community.flowers.len();
                let flowers = community
                    .flowers
                    .into_iter()
                    .enumerate()
                    .map(|(i, flower)| {
                        FlowerPatch::new(flower, seed, (end + i) as u32)
                    })
                    .collect();
                Community::builder()
                    .name(community.name)
                    .ground(community.ground)
                    .climate(community.climate)
                    .cover(community.cover)
                    .plants(community.plants)
                    .understory(community.understory)
                    .flowers(flowers)
                    .build()
            })
            .collect();
        // Count across all fluids, so that no two plants share a noise field.
        let mut index = 0..;
        let aquatic = self
            .aquatic
            .into_iter()
            .map(|(fluid, plants)| {
                let plants = plants
                    .into_iter()
                    .zip(index.by_ref())
                    .map(|(rule, i)| AquaticPatch::new(rule, seed, i))
                    .collect();
                (fluid, plants)
            })
            .collect();
        Vegetation {
            communities,
            aquatic,
            attachments: self.attachments,
        }
    }
}

impl Weight {
    /// Interpolate only the weights that vary with site fertility.
    fn at(&self, fertility: f32) -> f32 {
        match self {
            Self::Constant(value) => *value,
            Self::Fertility(curve) => curve.at(fertility),
        }
    }
}

impl Community<FlowerPatch> {
    /// Try patches, cover and understory only within the first matching community.
    fn choose_plant<'a>(
        &'a self,
        p: IVec2,
        surface: &Surface,
        draw: &PositionSeed,
        weights: &mut Vec<(&'a Plant, f32)>,
    ) -> Option<&'a Plant> {
        for patch in &self.flowers {
            let flower = &patch.flower;
            // A failed density draw can skip noise without advancing any other draw.
            if flower
                .climate
                .contains(surface.temperature, surface.rainfall)
                && draw.unit(patch.channel) < flower.density
                && patch.noise.covers(p)
            {
                return Some(&flower.plant);
            }
        }
        let cover = self.cover.rain.at(surface.rainfall)
            * (1. - self.cover.forest_penalty * surface.forest);
        if draw.unit(WorldSeed::VEGETATION_COVER) >= f64::from(cover) {
            return None;
        }
        let unit = draw.unit(WorldSeed::VEGETATION_PICK);
        if let Some(ferns) = &self.understory
            && surface.forest >= ferns.min_forest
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
                .map(|(plant, _)| plant);
        }
        let fertility = CellClimate::fertility(
            surface.temperature,
            surface.rainfall,
            surface.y,
        );
        // Preserve the grassland sum and subtraction order, even for zero weights.
        weights.clear();
        weights.extend(self.plants.iter().filter_map(|plant| {
            let weight = plant.weight.at(fertility);
            (weight > 0.).then_some((plant, weight))
        }));
        WorldSeed::weighted_pick(unit, weights.iter().copied())
    }
}

impl Plant {
    /// Draw how many blocks of a stem stand on top of each other.
    pub(super) fn height(&self, draw: &PositionSeed) -> u8 {
        let (min, max) = self.stack;
        if min == max {
            return min;
        }
        let span = u64::from(max - min + 1);
        min + (draw.hash(WorldSeed::VEGETATION_STACK) % span) as u8
    }

    /// Check each placement on a vacant site against the rule for that exact block ID.
    fn place(
        &self,
        attachments: &BlockAttachments,
        site: &SurfaceSite<'_>,
        cells: &mut Vec<BlockId>,
        draw: &PositionSeed,
    ) {
        let ground = *cells.get(site.ground).expect("in-world terrain");
        if let Some(top) = self.upper {
            // Validate both halves before reserving the top so an unsupported
            // root cannot leave an orphan above the original surface.
            if !attachments.is_attached(self.block, ground.into(), Some(top))
                || !attachments.is_attached(top, self.block.into(), None)
            {
                return;
            }
            if site.place_above(cells, 2, top) {
                site.place_above(cells, 1, self.block);
            } else if let Some(short) = self.fallback
                && attachments.is_attached(
                    short,
                    ground.into(),
                    cells.get(site.above(2)).copied(),
                )
            {
                site.place_above(cells, 1, short);
            }
            return;
        }
        let mut below = ground;
        for h in 1..=usize::from(self.height(draw)) {
            let above = cells.get(site.above(h + 1)).copied();
            // Stop at the first blocked or unsupported level, even below the minimum.
            if !attachments.is_attached(self.block, below.into(), above)
                || !site.place_above(cells, h, self.block)
            {
                break;
            }
            below = self.block;
        }
    }
}

impl ColumnPass<'_> {
    /// Match the first eligible community on all ground that is still open.
    pub(crate) fn vegetate(
        &self,
        surfaces: &[Surface],
        cells: &mut Vec<BlockId>,
    ) {
        let rules = self.world.rules();
        let plants = &rules.vegetation;
        if plants.communities.is_empty() {
            return;
        }
        // Borrow plant rules in one reusable buffer instead of copying weight tables.
        let mut weights = Vec::new();
        for (i, surface) in surfaces.iter().enumerate() {
            // Water, trunks and earlier plants need no draws of their own.
            let site = SurfaceSite::new(surface, i);
            let Some(site) = site.filter(|site| site.vacant(cells)) else {
                continue;
            };
            // Ground beyond the world's wall can lie above the whole buffer.
            let Some(ground) = cells.get(site.ground) else {
                continue;
            };
            let p = self.position(i);
            let draw = rules.seed.at(p.x.into(), surface.y.into(), p.y.into());
            // Rejected gates reuse this draw. A missed cover roll leaves bare
            // ground rather than retrying a broader community.
            let gate = draw.unit(WorldSeed::COMMUNITY_DRAW);
            if let Some(community) = plants.communities.iter().find(|c| {
                c.ground.contains(ground)
                    && c.climate.contains_faded(surface, gate)
            }) && let Some(plant) =
                community.choose_plant(p, surface, &draw, &mut weights)
            {
                plant.place(&plants.attachments, &site, cells, &draw);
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
        BlockRegistry, CHUNK_SIZE, COLUMN_CELLS, Content, LocalIndex,
        WORLD_HEIGHT, WorldBorder,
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

        /// Keep the original calibration and palette tests on the last, general rule.
        fn grassland(&mut self) -> &mut Community {
            let fallback =
                self.config.vegetation.communities.last_mut().unwrap();
            assert_eq!(fallback.name, "grassland");
            fallback
        }

        /// Isolate the fern and grass draws from flowers and bare-ground rolls.
        fn continuous_cover() -> Self {
            let mut bundled = Self::load();
            let plants = bundled.grassland();
            plants.flowers = Box::default();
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

    /// Run the real final pass against controlled climate, substrate and headroom.
    struct Plot {
        registry: BlockRegistry,
        world: Generator,
        surface: Surface,
    }

    impl Plot {
        /// Resolve a small pack through the public loader while retaining real attachment rules.
        fn new(name: &str, communities: serde_json::Value) -> Self {
            use std::fs;
            let base = Path::new(BlockRegistry::BUNDLED_CONTENT);
            let registry = Content::load(base).unwrap().blocks;
            let root = std::env::temp_dir()
                .join(format!("voxelith-{name}-{}", std::process::id()));
            fs::create_dir(&root).unwrap();
            let dir = root.join("base/worldgen");
            fs::create_dir_all(&dir).unwrap();
            for file in [
                "landforms.json",
                "blocklayers.json",
                "trees.json",
                "rockstrata.json",
            ] {
                fs::copy(base.join("base/worldgen").join(file), dir.join(file))
                    .unwrap();
            }
            let rules = serde_json::json!({"communities": communities});
            fs::write(dir.join("vegetation.json"), rules.to_string()).unwrap();
            let config = WorldGenConfig::load(&root, &registry);
            fs::remove_dir_all(root).unwrap();
            Self {
                registry,
                world: Generator::new(
                    7,
                    WorldBorder::DEFAULT_RADIUS,
                    config.unwrap(),
                ),
                surface: Surface::builder()
                    .y(0)
                    .temperature(15.)
                    .rainfall(0.5)
                    .forest(0.5)
                    .oceanicity(0.)
                    .build(),
            }
        }

        /// Use identical climate values at every site so only world-space draws vary.
        fn decorate(&self, cells: &mut Vec<BlockId>) {
            ColumnPass::new(&self.world, IVec2::new(-3, 1))
                .vegetate(&[self.surface; COLUMN_CELLS], cells);
        }
    }

    /// A matching dry patch wins even when its cover roll leaves bare ground.
    #[test]
    fn first_matching_community_wins() {
        let plot = Plot::new(
            "priority",
            serde_json::json!([
                {"name":"bare", "ground":["base:mud"], "cover":{"rain":[[0,0]]},
                 "plants":[{"block":"base:reed-lower","weight":1}]},
                {"name":"first", "ground":["base:peat"], "cover":{"rain":[[0,1]]},
                 "plants":[{"block":"base:shrub-dwarf","weight":1}]},
                {"name":"last", "ground":["base:peat","base:mud","base:podzol"], "cover":{"rain":[[0,1]]},
                 "plants":[{"block":"base:fern","weight":1}]}
            ]),
        );
        let [peat, mud, podzol, shrub, fern] = [
            "base:peat",
            "base:mud",
            "base:podzol",
            "base:shrub-dwarf",
            "base:fern",
        ]
        .map(|s| plot.registry.id(s).unwrap());
        let mut cells = vec![BlockId::AIR; 2 * COLUMN_CELLS];
        cells[..3].copy_from_slice(&[peat, mud, podzol]);
        plot.decorate(&mut cells);
        assert_eq!(
            &cells[COLUMN_CELLS..COLUMN_CELLS + 3],
            &[shrub, BlockId::AIR, fern]
        );
    }

    /// Probe both sides and the midpoint of every ramp with fixed climate and full cover.
    #[test]
    fn faded_edges_interleave() {
        let mut plot = Plot::new(
            "edges",
            serde_json::json!([
                {"name":"inside", "ground":["base:soil-medium-grass"], "cover":{"rain":[[0,1]]},
                 "climate":{"min_temp":10,"max_temp":20,"min_rain":0.25,"max_rain":0.75,"min_forest":0.25,"max_forest":0.75},
                 "plants":[{"block":"base:fern","weight":1}]},
                {"name":"same-gate", "ground":["base:soil-medium-grass"], "cover":{"rain":[[0,1]]},
                 "climate":{"min_temp":10,"max_temp":20,"min_rain":0.25,"max_rain":0.75,"min_forest":0.25,"max_forest":0.75},
                 "plants":[{"block":"base:lichen","weight":1}]},
                {"name":"outside", "ground":["base:soil-medium-grass"], "cover":{"rain":[[0,1]]},
                 "plants":[{"block":"base:grass-short","weight":1}]}
            ]),
        );
        let [ground, inside, outside] =
            ["base:soil-medium-grass", "base:fern", "base:grass-short"]
                .map(|s| plot.registry.id(s).unwrap());
        for axis in 0..3 {
            for side in [-1., 1.] {
                for fraction in [0., 0.25, 0.5, 0.75, 1.] {
                    let mut values = [15., 0.5, 0.5];
                    let (radius, width) =
                        if axis == 0 { (5., 2.) } else { (0.25, 0.05) };
                    values[axis] += side * (radius + width * (0.5 - fraction));
                    [
                        plot.surface.temperature,
                        plot.surface.rainfall,
                        plot.surface.forest,
                    ] = values;
                    let mut cells = vec![ground; COLUMN_CELLS];
                    cells.resize(2 * COLUMN_CELLS, BlockId::AIR);
                    plot.decorate(&mut cells);
                    // Re-rolling the same gate would leak lichen into the transition.
                    let row = &cells[COLUMN_CELLS..];
                    assert!(
                        row.iter().all(|&id| id == inside || id == outside)
                    );
                    let count = row.iter().filter(|&&id| id == inside).count();
                    let tolerance = if (0.01..0.99).contains(&fraction) {
                        0.05
                    } else {
                        0.
                    };
                    assert!(
                        (count as f32 / COLUMN_CELLS as f32 - fraction).abs()
                            <= tolerance,
                        "{values:?}: {count} vs {fraction}"
                    );
                }
            }
        }
    }

    /// Opposite sides of a shared limit must tile the band without a bare strip.
    #[test]
    fn complementary_edges_share_one_draw() {
        let mut plot = Plot::new(
            "transition",
            serde_json::json!([
                {"name":"hot", "ground":["base:soil-medium-grass"], "cover":{"rain":[[0,1]]},
                 "climate":{"min_temp":20}, "plants":[{"block":"base:fern","weight":1}]},
                {"name":"cool", "ground":["base:soil-medium-grass"], "cover":{"rain":[[0,1]]},
                 "climate":{"max_temp":20}, "plants":[{"block":"base:grass-short","weight":1}]}
            ]),
        );
        let [ground, hot, cool] =
            ["base:soil-medium-grass", "base:fern", "base:grass-short"]
                .map(|s| plot.registry.id(s).unwrap());
        for temperature in [19.5, 20., 20.5] {
            plot.surface.temperature = temperature;
            let mut cells = vec![ground; COLUMN_CELLS];
            cells.resize(2 * COLUMN_CELLS, BlockId::AIR);
            plot.decorate(&mut cells);
            let row = &cells[COLUMN_CELLS..];
            assert!(row.contains(&hot) && row.contains(&cool), "{temperature}");
            assert!(row.iter().all(|&id| id == hot || id == cool));
        }
    }

    /// The same height draw must stop at an obstruction and never start on unsupported soil.
    #[test]
    fn stack_places_within_free_height() {
        let plot = Plot::new(
            "stacks",
            serde_json::json!([
                {"name":"desert","ground":["base:sand","base:sand-red","base:peat"],
                 "cover":{"rain":[[0,1]]},"plants":[{"block":"base:cactus","weight":1,"stack":[1,3]}]}
            ]),
        );
        let [sand, red, peat, cactus, rock] = [
            "base:sand",
            "base:sand-red",
            "base:peat",
            "base:cactus",
            "base:granite",
        ]
        .map(|s| plot.registry.id(s).unwrap());
        let mut cells = vec![BlockId::AIR; 5 * COLUMN_CELLS];
        for (i, bed) in cells[..COLUMN_CELLS].iter_mut().enumerate() {
            *bed = [sand, red, peat][i % 3];
        }
        let mut capped = cells.clone();
        capped[3 * COLUMN_CELLS..4 * COLUMN_CELLS].fill(rock);
        plot.decorate(&mut cells);
        plot.decorate(&mut capped);
        let mut heights = [0; 4];
        for i in 0..COLUMN_CELLS {
            let height = (1..=4)
                .take_while(|h| cells[h * COLUMN_CELLS + i] == cactus)
                .count();
            if cells[i] == peat {
                assert_eq!(height, 0);
            } else {
                assert!((1..=3).contains(&height));
                heights[height] += 1;
            }
            for h in 1..=4 {
                let expected = if h == 3 {
                    rock
                } else if h <= height.min(2) {
                    cactus
                } else {
                    BlockId::AIR
                };
                assert_eq!(capped[h * COLUMN_CELLS + i], expected);
            }
        }
        assert!(heights[1..].iter().all(|&n| n > 0), "{heights:?}");
    }

    /// Never create a floating pair, fallback, hanging plant or unsupported second block.
    #[test]
    fn unsupported_plants_are_skipped() {
        let plot = Plot::new(
            "attachments",
            serde_json::json!([
                {"name":"hanging","ground":["base:peat"],"cover":{"rain":[[0,1]]},
                 "plants":[{"block":"base:vine","weight":1}]},
                {"name":"fallback","ground":["base:podzol"],"cover":{"rain":[[0,1]]},
                 "plants":[{"block":"base:reed-lower","fallback":"base:vine","weight":1}]},
                {"name":"stack","ground":["base:mud"],"cover":{"rain":[[0,1]]},
                 "plants":[{"block":"base:grass-short","weight":1,"stack":[2,2]}]}
            ]),
        );
        let [peat, mud, rock, grass, vine, podzol] = [
            "base:peat",
            "base:mud",
            "base:granite",
            "base:grass-short",
            "base:vine",
            "base:podzol",
        ]
        .map(|s| plot.registry.id(s).unwrap());
        let mut cells = vec![BlockId::AIR; 4 * COLUMN_CELLS];
        cells[..4].copy_from_slice(&[peat, peat, mud, podzol]);
        cells[2 * COLUMN_CELLS + 1] = rock;
        // This obstruction blocks the reed and cannot anchor its fallback vine.
        cells[2 * COLUMN_CELLS + 3] = grass;
        let mut expected = cells.clone();
        expected[COLUMN_CELLS + 1] = vine;
        expected[COLUMN_CELLS + 2] = grass;
        plot.decorate(&mut cells);
        assert!(
            cells == expected,
            "only a suspended vine and the supported first grass should grow"
        );
    }

    /// Hold fertility fixed and vary only the forest gate and interpolated share.
    #[test]
    fn fern_selection_obeys_forest_and_share() {
        let mut bundled = Bundled::continuous_cover();
        let [short, fern, large] =
            ["base:grass-short", "base:fern", "base:fern-large-lower"]
                .map(|code| bundled.registry.id(code).unwrap());
        let meadow = bundled.grassland();
        meadow.plants = meadow
            .plants
            .iter()
            .filter(|plant| plant.block == short)
            .cloned()
            .collect();
        let ferns = meadow.understory.as_mut().unwrap();
        ferns.min_forest = 0.5;
        ferns.share = vec![(0.5, 0.25), (1., 1.)].try_into().unwrap();
        let world = bundled.world(7);
        let rules = world.rules();
        let meadow = rules.vegetation.communities.last().unwrap();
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
                let chosen =
                    meadow.choose_plant(p, &surface, &draw, &mut grass);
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
        for plant in &mut bundled.grassland().plants {
            let points = if plant.block == short {
                vec![(0., 4.), (1., 0.)]
            } else if plant.block == tall {
                vec![(0., 0.), (1., 4.)]
            } else {
                vec![(0., 0.)]
            };
            plant.weight = Weight::Fertility(points.try_into().unwrap());
        }
        let world = bundled.world(7);
        let rules = world.rules();
        let meadow = rules.vegetation.communities.last().unwrap();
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
                let draw = rules.seed.at(x.into(), surface.y.into(), 0);
                let expected =
                    if draw.unit(WorldSeed::VEGETATION_PICK) < 1. - fertility {
                        short
                    } else {
                        tall
                    };
                let chosen =
                    meadow.choose_plant(p, &surface, &draw, &mut grass);
                assert_eq!(
                    chosen.map(|plant| plant.block),
                    Some(expected),
                    "{fertility} at {p}"
                );
            }
        }
        // Reusing a populated scratch buffer must not resurrect an old choice.
        for plant in &mut bundled.grassland().plants {
            plant.weight = Weight::Constant(0.);
        }
        let empty = bundled.world(7);
        let surface = Surface::builder()
            .y(voxelith_core::SEA_LEVEL)
            .temperature(15.)
            .rainfall(1.)
            .forest(0.)
            .oceanicity(0.)
            .build();
        let meadow = empty.rules().vegetation.communities.last().unwrap();
        let draw = empty.rules().seed.at(0, surface.y.into(), 0);
        assert!(
            meadow
                .choose_plant(IVec2::ZERO, &surface, &draw, &mut grass)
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
                        if def.shape.is_plant() {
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
            let groups = &world.rules().vegetation.communities;
            assert_eq!(
                groups.len(),
                bundled.config.vegetation.communities.len()
            );
            for (actual, expected) in
                groups.iter().zip(&bundled.config.vegetation.communities)
            {
                assert_eq!(actual.flowers.len(), expected.flowers.len());
            }
            for patch in groups.iter().flat_map(|group| &group.flowers) {
                let mut covered = 0;
                // Sample one point per chunk in the opposite quadrant.
                for z in -SIDE..0 {
                    for x in -SIDE..0 {
                        let p = IVec2::new(x, z) * CHUNK_SIZE;
                        covered += i32::from(patch.noise.covers(p));
                    }
                }
                let ratio = f64::from(covered) / f64::from(SIDE.pow(2));
                let cover = patch.flower.patch.cover;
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
        bundled.config.vegetation.communities = Box::default();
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
                    assert_eq!(old.inner, new.inner, "changed water in {p}");
                    if old.storage == new.storage {
                        continue;
                    }
                    let [old, new] = [old, new].map(|c| c.storage.to_cells());
                    for (&a, &b) in old.iter().zip(new.iter()) {
                        if earlier.contains(&a) {
                            scatter += 1;
                        }
                        if a != b {
                            assert_eq!(
                                a,
                                BlockId::AIR,
                                "overwrote {a:?} in {p}"
                            );
                            // Only the cactus is a solid box.
                            let def = registry.def(b).unwrap();
                            assert!(
                                def.shape.is_plant()
                                    || def.code == "base:cactus",
                                "unexpected placement {} in {p}",
                                def.code
                            );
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

    /// A disabled flower keeps its place, so that later ones keep their channels.
    #[test]
    fn inactive_flowers_keep_later_channels() {
        let mut bundled = Bundled::load();
        let flowers = &mut bundled.grassland().flowers;
        flowers[0].density = 0.;
        let second = FlowerPatch::new(flowers[1].clone(), WorldSeed(7), 1);
        let world = bundled.world(7);
        let seeded = world.rules().vegetation.communities.last().unwrap();
        for x in -512..512 {
            let p = IVec2::new(x, 3 * x);
            assert_eq!(
                seeded.flowers[1].noise.covers(p),
                second.noise.covers(p),
                "{p}"
            );
        }
    }

    /// The final two cells can hold a pair, while one free cell only permits a fallback.
    #[test]
    fn paired_plants_respect_the_world_ceiling() {
        let bundled = Bundled::load();
        let blocks = &bundled.config.vegetation.attachments;
        let rules = bundled.config.vegetation.communities.last().unwrap();
        let draw = WorldSeed(7).at(0, 0, 0);
        let grass = rules
            .plants
            .iter()
            .find(|plant| plant.upper.is_some())
            .unwrap();
        let flower = &rules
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
        grass.place(blocks, &site, &mut cells, &draw);
        assert_eq!(cells[site.ground + COLUMN_CELLS], grass.block);
        assert_eq!(cells.last().copied(), grass.upper);

        // Move the support up once. An impossible top must never grow a sky chunk.
        surface.y += 1;
        let site = SurfaceSite::new(&surface, COLUMN_CELLS - 1).unwrap();
        cells[site.ground] = rules.ground[0];
        *cells.last_mut().unwrap() = BlockId::AIR;
        flower.place(blocks, &site, &mut cells, &draw);
        assert_eq!(cells.last(), Some(&BlockId::AIR));
        grass.place(blocks, &site, &mut cells, &draw);
        assert_eq!(cells.last().copied(), grass.fallback);
        assert_eq!(cells.len(), WORLD_HEIGHT as usize * COLUMN_CELLS);
    }

    /// Place pairs across a layer seam and preserve both earlier decorations and overhangs.
    #[test]
    fn blocked_pairs_use_their_own_fallback() {
        let bundled = Bundled::load();
        let blocks = &bundled.config.vegetation.attachments;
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
        let draw = WorldSeed(7).at(0, y.into(), 0);
        // Exercise pairs from every community, including the new wetland species.
        let plants = bundled
            .config
            .vegetation
            .communities
            .iter()
            .flat_map(Community::entries);
        let (mut replaced, mut skipped) = (false, false);
        for plant in plants {
            let Some(upper) = registry.def(plant.block).unwrap().upper else {
                continue;
            };
            let mut cells = vec![BlockId::AIR; voxelith_core::CELL_COUNT];
            cells[start] = ground;
            plant.place(blocks, &site, &mut cells, &draw);
            assert_eq!(cells[start + COLUMN_CELLS], plant.block);
            assert_eq!(cells[start + 2 * COLUMN_CELLS], upper);
            cells[start + COLUMN_CELLS] = BlockId::AIR;
            cells[start + 2 * COLUMN_CELLS] = obstacle;
            plant.place(blocks, &site, &mut cells, &draw);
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
