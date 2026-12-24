//! Compare the plants of natural waters with the rules of the bundled pack.
use std::{cell::LazyCell, collections::HashMap, fs, path::Path};

use glam::IVec2;
use serde::Deserialize;
use voxelith_climate::ClimateClock;
use voxelith_core::{
    BlockId, BlockRegistry, CHUNK_SIZE, LocalIndex, SEA_LEVEL, WorldBorder,
};
use voxelith_worldgen::Generator;

use super::{Column, Terrain};

/// One entry of the pack, read without the loader of the generator.
#[derive(Deserialize)]
struct Rule {
    block: String,
    depth: (i32, i32),
    min_temp: f32,
    max_temp: f32,
    #[serde(default = "Rule::single")]
    stack: (i32, i32),
}

impl Rule {
    /// A plant without a stack is a single block.
    fn single() -> (i32, i32) {
        (1, 1)
    }
}

/// The only part of the file that waters need.
#[derive(Deserialize)]
struct Pack {
    aquatic: HashMap<String, Vec<Rule>>,
}

/// Generated terrain together with everything needed to judge its water.
struct Survey {
    registry: BlockRegistry,
    world: Generator,
    /// The plants of each fluid.
    rules: HashMap<BlockId, HashMap<BlockId, Rule>>,
}

impl Survey {
    /// Resolve the raw rules against the same IDs as the generated blocks.
    fn new() -> Self {
        let Terrain { registry, config } = Terrain::load();
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let file = fs::read(root.join("base/worldgen/vegetation.json"))
            .expect("bundled vegetation");
        let pack: Pack =
            serde_json::from_slice(&file).expect("vegetation rules");
        let id = |code: &str| registry.id(code).expect("bundled block");
        let rules = pack
            .aquatic
            .into_iter()
            .map(|(fluid, plants)| {
                let plants =
                    plants.into_iter().map(|rule| (id(&rule.block), rule));
                (id(&fluid), plants.collect())
            })
            .collect();
        Self {
            registry,
            world: Generator::new(0, WorldBorder::DEFAULT_RADIUS, config),
            rules,
        }
    }

    /// Check all water of one column and count every plant that belongs to it.
    fn check(&self, pos: IVec2, counts: &mut HashMap<BlockId, usize>) {
        let stones = self
            .registry
            .id("base:loose-stones")
            .expect("bundled block");
        let column = Column(self.world.generate_column(pos));
        let climate = self.world.column_climate(pos);
        for (i, &annual) in climate.temperature.iter().enumerate() {
            let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
            let p = pos * CHUNK_SIZE + IVec2::new(x.into(), z.into());
            let bed = self.world.surface_height(p.x, p.y);
            let at = |h: i32| column.cell(x, bed + h, z);
            let water = at(1).block;
            let Some(rules) = self.rules.get(&water) else {
                continue;
            };
            let depth = (1..).take_while(|&h| at(h).block == water).count();
            let depth = depth as i32;
            let mean = ClimateClock::mean_at(annual, bed);
            let above = at(depth + 1).block;
            // A plant of the other fluid counts too, and fails below.
            let floating =
                self.rules.values().any(|rules| rules.contains_key(&above));
            let first = at(1).inner.filter(|&id| id != stones);
            let height = (1..=depth)
                .take_while(|&h| first.is_some() && at(h).inner == first)
                .count() as i32;
            // Nothing hangs in the water without a connection to the bed.
            let rest = height.max(1) + 1..=depth;
            assert!(rest.into_iter().all(|h| at(h).inner.is_none()), "{p}");
            for id in first.into_iter().chain(floating.then_some(above)) {
                let def = self.registry.def(id).expect("generated block");
                let place = format!("{} at {p}, {depth} deep", def.code);
                let Some(rule) = rules.get(&id) else {
                    unreachable!("wrong water for {place}")
                };
                let (low, high) = rule.depth;
                assert!((low..=high).contains(&depth), "{place}");
                let warmth = rule.min_temp..=rule.max_temp;
                assert!(warmth.contains(&mean), "{place}: {mean}");
                if Some(id) == first {
                    let limit = rule.stack.1.min((depth - 1).max(1));
                    assert!(height <= limit, "{place}: {height} high");
                    let next = Some(at(2).block);
                    assert!(self.registry.is_attached(id, at(0), next));
                    assert!(def.upper.is_none_or(|id| next == Some(id)));
                }
                *counts.entry(id).or_default() += 1;
            }
        }
    }
}

/// Every plant occurs, and only where its own depth, climate and bed allow it.
#[test]
fn water_plants_follow_the_pack() {
    let survey = Survey::new();
    // Lakes from cool to hot, a willow marsh, and a cold, a mild and a hot sea.
    let corners = [
        (216, -16),
        (88, 168),
        (-104, 320),
        (64, 344),
        (545, 93),
        (-32, -224),
        (-128, 200),
        (208, 432),
    ];
    let counts = Terrain::survey(corners.len() as i32, |corner| {
        let (x, z) = corners[corner.cast_unsigned() as usize];
        let mut counts = HashMap::new();
        for i in 0..64 {
            let pos = IVec2::new(x + i % 8, z + i / 8);
            survey.check(pos, &mut counts);
        }
        counts
    });
    let mut total = HashMap::new();
    for (id, count) in counts.into_iter().flatten() {
        *total.entry(id).or_insert(0) += count;
    }
    for id in survey.rules.values().flat_map(HashMap::keys) {
        let code = &survey.registry.def(*id).unwrap().code;
        let count = total.get(id).copied().unwrap_or(0);
        eprintln!("{code}: {count}");
        assert!(count > 0, "no {code} in {} columns", corners.len() * 64);
    }
}

/// Meadows and forests fill a good part of the shelf and leave room between them.
#[test]
fn the_shelf_is_planted() {
    const SIDE: i32 = 40;
    let survey = Survey::new();
    let salt = survey.registry.id("base:water-salt").unwrap();
    let count = |pos: IVec2| {
        // Most columns hold no shelf, so generate their blocks only on demand.
        let column =
            LazyCell::new(|| Column(survey.world.generate_column(pos)));
        let climate = survey.world.column_climate(pos);
        let (mut beds, mut planted) = (0, 0);
        for (i, &annual) in climate.temperature.iter().enumerate() {
            let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
            let p = pos * CHUNK_SIZE + IVec2::new(x.into(), z.into());
            let bed = survey.world.surface_height(p.x, p.y);
            let depth = SEA_LEVEL - 1 - bed;
            if !(1..=15).contains(&depth) || annual < -10. {
                continue;
            }
            let above = column.cell(x, bed + 1, z);
            if above.block != salt {
                continue;
            }
            beds += 1;
            planted += usize::from(above.inner.is_some_and(|id| {
                survey.registry.def(id).unwrap().shape.is_plant()
            }));
        }
        (beds, planted)
    };
    let (beds, planted) = Terrain::survey(SIDE * SIDE, |i| {
        count((IVec2::new(i % SIDE, i / SIDE) - IVec2::splat(SIDE / 2)) * 41)
    })
    .into_iter()
    .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    let share = planted as f64 / beds as f64;
    eprintln!("{planted} of {beds} beds, {share:.3}");
    assert!(beds > 50_000);
    assert!((0.2..=0.35).contains(&share), "{share}");
}
