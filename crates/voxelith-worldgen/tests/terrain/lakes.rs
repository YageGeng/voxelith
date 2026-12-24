//! Compare the plants of natural lakes with the rules of the bundled pack.
use std::{collections::HashMap, fs, path::Path, thread};

use glam::IVec2;
use serde::Deserialize;
use voxelith_climate::ClimateClock;
use voxelith_core::{
    BlockId, BlockRegistry, CHUNK_SIZE, LocalIndex, WorldBorder,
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

/// The only part of the file that lakes need.
#[derive(Deserialize)]
struct Pack {
    aquatic: HashMap<String, Vec<Rule>>,
}

/// Generated terrain together with everything needed to judge its water.
struct Survey {
    registry: BlockRegistry,
    world: Generator,
    rules: HashMap<BlockId, Rule>,
}

impl Survey {
    /// Resolve the raw rules against the same IDs as the generated blocks.
    fn new() -> Self {
        let Terrain { registry, config } = Terrain::load();
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let file = fs::read(root.join("base/worldgen/vegetation.json"))
            .expect("bundled vegetation");
        let mut pack: Pack =
            serde_json::from_slice(&file).expect("vegetation rules");
        let rules = pack
            .aquatic
            .remove("base:water-fresh")
            .expect("plants of fresh water")
            .into_iter()
            .map(|rule| {
                (registry.id(&rule.block).expect("bundled plant"), rule)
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
        let [fresh, salt, stones] =
            ["base:water-fresh", "base:water-salt", "base:loose-stones"]
                .map(|code| self.registry.id(code).expect("bundled block"));
        let column = Column(self.world.generate_column(pos));
        let climate = self.world.column_climate(pos);
        for (i, &annual) in climate.temperature.iter().enumerate() {
            let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
            let p = pos * CHUNK_SIZE + IVec2::new(x.into(), z.into());
            let bed = self.world.surface_height(p.x, p.y);
            let at = |h: i32| column.cell(x, bed + h, z);
            let water = at(1).block;
            if water != fresh && water != salt {
                continue;
            }
            let depth = (1..).take_while(|&h| at(h).block == water).count();
            let depth = depth as i32;
            let mean = ClimateClock::mean_at(annual, bed);
            let above = at(depth + 1).block;
            let floating = self.rules.contains_key(&above);
            if water == salt {
                assert!((1..=depth).all(|h| at(h).inner.is_none()), "{p}");
                assert!(!floating, "{p}");
                continue;
            }
            let first = at(1).inner.filter(|&id| id != stones);
            let height = (1..=depth)
                .take_while(|&h| first.is_some() && at(h).inner == first)
                .count() as i32;
            // Nothing hangs in the water without a connection to the bed.
            let rest = height.max(1) + 1..=depth;
            assert!(rest.into_iter().all(|h| at(h).inner.is_none()), "{p}");
            for id in first.into_iter().chain(floating.then_some(above)) {
                let rule = self.rules.get(&id).expect("listed plant");
                let def = self.registry.def(id).expect("generated block");
                let place = format!("{} at {p}, {depth} deep", def.code);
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
    // Lakes from cool to hot, a willow marsh and a shore of the sea.
    let corners = [(-6, 152), (337, -26), (-112, 345), (545, 93), (-284, 0)];
    let mut total = HashMap::new();
    thread::scope(|scope| {
        let runs = corners.map(|(x, z)| {
            let survey = &survey;
            scope.spawn(move || {
                let mut counts = HashMap::new();
                for i in 0..64 {
                    let pos = IVec2::new(x + i % 8, z + i / 8);
                    survey.check(pos, &mut counts);
                }
                counts
            })
        });
        for run in runs {
            for (id, count) in run.join().unwrap() {
                *total.entry(id).or_insert(0) += count;
            }
        }
    });
    for id in survey.rules.keys() {
        let code = &survey.registry.def(*id).unwrap().code;
        let count = total.get(id).copied().unwrap_or(0);
        eprintln!("{code}: {count}");
        assert!(count > 0, "no {code} in {} columns", corners.len() * 64);
    }
}
