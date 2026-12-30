//! Judge the reefs and the shells of natural tropical seas.
use std::collections::HashMap;

use glam::IVec2;
use voxelith_core::{
    BlockId, CHUNK_SIZE, ColumnPos, LocalIndex, SEA_LEVEL, WorldBorder,
};
use voxelith_worldgen::Generator;

use super::{Column, Terrain};

/// The world of seed 0 with the names of its blocks.
struct Tropics {
    terrain: Terrain,
    world: Generator,
}

/// How often something occurs in the surveyed columns.
type Counts = HashMap<&'static str, usize>;

impl Tropics {
    /// The first reefs grow at this annual mean.
    const WARM: f32 = 22.;
    /// This share of the way to the open sea is still land.
    const COAST: f32 = 0.1;
    /// The spec leaves the water near the beach to sand and sea grass. This share of
    /// the way to the open sea is the distance of 0.42 from the coast.
    const LAGOON: f32 = 0.38;

    /// Prepare the world.
    fn new() -> Self {
        let terrain = Terrain::load();
        let world = Generator::new(
            0,
            WorldBorder::DEFAULT_RADIUS,
            terrain.config.clone(),
        );
        Self { terrain, world }
    }

    /// Read the code of a block without the name of its pack.
    fn code(&self, id: BlockId) -> &str {
        let def = self.terrain.registry.def(id).expect("generated block");
        def.code.trim_start_matches("base:")
    }

    /// Count what lies on the floor of the warm sea and on its beaches.
    fn count(&self, pos: IVec2) -> Counts {
        let mut counts = Counts::new();
        let climate = self.world.column_climate(ColumnPos(pos));
        // Reefs need a warm sea, and nearly half of the warm columns are land.
        let warm = climate.temperature.iter().any(|&t| t >= Self::WARM);
        if !warm || climate.sea.iter().all(|&sea| sea <= Self::COAST) {
            return counts;
        }
        let column = Column(self.world.generate_column(ColumnPos(pos)));
        let places = climate.temperature.iter().zip(&climate.sea[..]);
        for (i, (&annual, &sea)) in places.enumerate() {
            let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
            let p = pos * CHUNK_SIZE + IVec2::new(x.into(), z.into());
            let bed = self.world.surface_height(p.x, p.y);
            let depth = SEA_LEVEL - 1 - bed;
            let ground = self.code(column.at(x, bed, z));
            let above = column.cell(x, bed + 1, z);
            let wet = self.code(above.block) == "water-salt";
            let mut add = |key| *counts.entry(key).or_default() += 1;
            if self.code(above.occupant()).starts_with("seashell-") {
                assert!(ground.starts_with("sand"), "{ground} at {p}");
                assert!((-2..=16).contains(&depth) && sea > Self::COAST, "{p}");
                add(if wet { "wet shell" } else { "dry shell" });
            }
            let rock = ground.starts_with("reef-rock");
            if rock {
                let place = format!("a reef {depth} deep at {p}, {annual} °C");
                assert!((2..=16).contains(&depth), "{place}");
                assert!(annual >= Self::WARM, "{place}");
            }
            // The stilts of mangroves stand in the water and leave no floor to judge.
            if !wet || annual < Self::WARM {
                continue;
            }
            assert!(!["andesite", "gravel"].contains(&ground), "{p}");
            if depth <= 16 {
                add("shelf");
                add(if sea < Self::LAGOON { "lagoon" } else { "open" });
            }
            if ground == "sand-coral" {
                add("coral sand");
            }
            if !rock {
                continue;
            }
            add("rock");
            if sea < Self::LAGOON {
                add("rock in the lagoon");
            }
            let mut growth = above.inner;
            if growth.is_some_and(|id| self.code(id) == "reef-pedestal") {
                add("pedestal");
                growth = column.cell(x, bed + 2, z).inner;
            }
            if growth.is_some() {
                add("coral");
            }
        }
        counts
    }
}

/// Reefs take their part of the shelf, leave the lagoon free, and are overgrown.
#[test]
fn reefs_fill_their_part_of_the_warm_shelf() {
    let tropics = Tropics::new();
    let counts = Terrain::survey_grid(34, |grid| {
        tropics.count(grid * IVec2::new(37, 9) + IVec2::new(3, 480))
    });
    let mut total = Counts::new();
    for (key, count) in counts.into_iter().flatten() {
        *total.entry(key).or_default() += count;
    }
    eprintln!("{total:?}");
    let share = |part: &str, whole: &str| {
        let [part, whole] = [part, whole]
            .map(|key| total.get(key).copied().unwrap_or(0) as f64);
        part / whole
    };
    for (part, whole, range) in [
        ("rock", "shelf", 0.15..0.45),
        ("coral sand", "shelf", 0.04..0.20),
        ("rock in the lagoon", "lagoon", 0.0..0.03),
        ("pedestal", "rock", 0.15..0.25),
        ("coral", "rock", 0.50..0.65),
        // About one shell in 360 cells of the washed sand.
        ("wet shell", "shelf", 0.0005..0.003),
    ] {
        let share = share(part, whole);
        assert!(range.contains(&share), "{part} on {whole}: {share}");
    }
    assert!(total.get("dry shell").is_some_and(|&count| count > 5));
}
