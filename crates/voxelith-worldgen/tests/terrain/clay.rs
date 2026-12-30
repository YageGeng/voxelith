//! Survey the clay that the bundled pack scatters over low land and shallow lakes.
use std::{collections::HashSet, iter::Sum};

use glam::{IVec2, Vec3Swizzles};
use typed_builder::TypedBuilder;
use voxelith_climate::ClimateClock;
use voxelith_core::{
    BlockId, BlockRegistry, BlockSupport, CHUNK_SIZE, ColumnPos, LocalIndex,
    SEA_LEVEL, WaterUse, WorldBorder,
};
use voxelith_worldgen::Generator;

use super::{Column, Terrain};

/// Generated terrain together with the blocks that tell clay from its surroundings.
#[derive(TypedBuilder)]
struct Survey {
    registry: BlockRegistry,
    world: Generator,
    turf: BlockId,
    clay: BlockId,
    fresh: BlockId,
    /// Neighbouring trees may reach over any ground.
    trees: HashSet<BlockId>,
}

/// The places of a column that clay could cover, and those that it does.
#[derive(Debug, Default, TypedBuilder)]
struct Counts {
    land: usize,
    clay: usize,
    beds: usize,
    clay_beds: usize,
    planted: usize,
}

impl Sum for Counts {
    /// Add up the columns of one world.
    fn sum<I: Iterator<Item = Self>>(columns: I) -> Self {
        columns.fold(Self::default(), |a, b| {
            Self::builder()
                .land(a.land + b.land)
                .clay(a.clay + b.clay)
                .beds(a.beds + b.beds)
                .clay_beds(a.clay_beds + b.clay_beds)
                .planted(a.planted + b.planted)
                .build()
        })
    }
}

impl Survey {
    /// Generate one world with the bundled pack.
    fn new(seed: i64) -> Self {
        let Terrain { registry, config } = Terrain::load();
        let id = |code: &str| registry.id(code).expect("bundled block");
        let [turf, clay, fresh] =
            ["base:clay-soil-grass", "base:clay-soil", "base:water-fresh"]
                .map(id);
        Self::builder()
            .turf(turf)
            .clay(clay)
            .fresh(fresh)
            .trees(config.tree_blocks().flatten().collect())
            .world(Generator::new(seed, WorldBorder::DEFAULT_RADIUS, config))
            .registry(registry)
            .build()
    }

    /// Tell whether some cave opens at this place, or runs right below it.
    fn is_mouth(&self, p: IVec2) -> bool {
        // No cave is wider than this.
        let mut caves = self.world.caves_in(p - 400, p + 400);
        caves.any(|cave| cave.cells().any(|it| it.0.xz() == p))
    }

    /// Check all clay of one column and everything around it.
    fn check(&self, pos: IVec2) -> Counts {
        let column = Column(self.world.generate_column(ColumnPos(pos)));
        let climate = self.world.column_climate(ColumnPos(pos));
        for (root, _) in self.world.tree_roots(ColumnPos(pos)) {
            let (x, _, z) = root.local().xyz();
            let ground = column.at(x, root.0.y - 1, z);
            assert!(![self.turf, self.clay].contains(&ground), "{root:?}");
        }
        let mut counts = Counts::default();
        let annual = climate.temperature.iter().zip(climate.rainfall.iter());
        for (i, (&annual, &rain)) in annual.enumerate() {
            let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
            let p = pos * CHUNK_SIZE + IVec2::new(x.into(), z.into());
            if self.world.is_built(p) {
                continue;
            }
            let y = self.world.surface_height(p.x, p.y);
            let at = |h: i32| column.cell(x, y + h, z);
            let ground = at(0).block;
            let above = at(1).occupant();
            let def = self.registry.def(above).expect("generated block");
            let rise = y - (SEA_LEVEL - 1);
            let place = format!("{p}, {rise} high, {} above", def.code);
            // Reeds take any firm ground at a shore and in the shallowest water.
            let reeds =
                def.water == WaterUse::Holds && (-1..=0).contains(&rise);
            if rise >= 0 {
                counts.land += 1;
                // Only the mouths of caves cut into the layers below the turf.
                let bare = ground == self.clay;
                assert!(!bare || self.is_mouth(p), "bare clay at {place}");
                if ground != self.turf {
                    continue;
                }
                counts.clay += 1;
                let mean = ClimateClock::mean_at(annual, y);
                assert!(rise <= 8 && mean >= -3. && rain >= 0.3, "{place}");
                // Crowns and their strands reach over from the trees next to it.
                let crown = self.trees.contains(&above)
                    || def.support == Some(BlockSupport::Above);
                assert!(above == BlockId::AIR || reeds || crown, "{place}");
                let below = [at(-1), at(-2), at(-3)].map(|cell| cell.block);
                let [.., deep] = below;
                // Two layers follow the turf, unless a cave lies right below.
                let clay = below.iter().take_while(|&&id| id == self.clay);
                let gap = below.contains(&BlockId::AIR);
                assert!(clay.count() == 2 || gap, "{place}: {below:?}");
                assert_ne!(deep, self.clay, "{place}");
            } else if at(1).block == self.fresh && rise >= -15 {
                counts.beds += 1;
                let plant = def.shape.is_plant();
                counts.planted += usize::from(plant);
                assert_ne!(ground, self.turf, "drowned turf at {place}");
                if ground == self.clay {
                    counts.clay_beds += 1;
                    assert!(rise >= -4, "{place}");
                    assert!(!plant || reeds, "{place}");
                }
            }
        }
        counts
    }
}

/// Clay lies in its share of the land and of the shallow lakes, and nothing but reeds
/// stands on it.
#[test]
fn clay_follows_its_rules() {
    // Within four kilometres of the origin, where games begin. Deserts and the poles
    // have none, so the whole world has a third less.
    const SIDE: i32 = 16;
    const STRIDE: i32 = 16;
    for seed in 0..3 {
        let survey = Survey::new(seed);
        // Neighbours share the search for trees that reach into them.
        let square = |grid: IVec2| {
            (0..4)
                .map(|i| grid * STRIDE + IVec2::new(i % 2, i / 2))
                .map(|pos| survey.check(pos))
                .sum()
        };
        let counts: Counts =
            Terrain::survey_grid(SIDE, square).into_iter().sum();
        let share = counts.clay as f64 / counts.land as f64;
        let planted = counts.planted as f64 / counts.beds as f64;
        eprintln!("seed {seed}: {counts:?}, {share:.4}, {planted:.3}");
        assert!((0.004..=0.009).contains(&share), "{seed}: {share}");
        assert!(counts.clay_beds > 0, "{seed}: {counts:?}");
        assert!((0.15..=0.3).contains(&planted), "{seed}: {planted}");
    }
}
