//! Check what a new game finds around the place where it begins.
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use glam::{IVec2, IVec3};
use voxelith_core::{BlockId, CHUNK_SIZE, WORLD_HEIGHT, WorldBorder};
use voxelith_worldgen::Generator;

use super::{Column, Terrain};

/// The finished blocks around one spawn, read without any help from the search.
struct Neighbourhood {
    columns: HashMap<IVec2, Column>,
    feet: IVec3,
}

impl Neighbourhood {
    const RADIUS: i32 = 50;

    /// Generate everything within reach of the feet.
    fn new(world: &Generator, feet: IVec3) -> Self {
        let size = IVec2::splat(CHUNK_SIZE);
        let center = IVec2::new(feet.x, feet.z);
        let reach = IVec2::splat(Self::RADIUS);
        let [min, max] = [center - reach, center + reach]
            .map(|corner| corner.div_euclid(size));
        let columns = (min.y..=max.y)
            .flat_map(|z| (min.x..=max.x).map(move |x| IVec2::new(x, z)))
            .map(|p| (p, Column(world.generate_column(p))))
            .collect();
        Self { columns, feet }
    }

    /// Read one block.
    fn at(&self, p: IVec3) -> BlockId {
        let size = IVec2::splat(CHUNK_SIZE);
        let line = IVec2::new(p.x, p.z);
        let [x, z] = line.rem_euclid(size).to_array();
        let column = self.columns.get(&line.div_euclid(size)).expect("near");
        column.at(x.cast_unsigned() as u8, p.y, z.cast_unsigned() as u8)
    }

    /// List the cells of the circle around the spawn.
    fn circle(&self) -> impl Iterator<Item = IVec3> {
        let feet = self.feet.with_y(0);
        let side = -Self::RADIUS..=Self::RADIUS;
        side.clone()
            .flat_map(move |z| side.clone().map(move |x| IVec3::new(x, 0, z)))
            .filter(|p| p.length_squared() <= Self::RADIUS * Self::RADIUS)
            .map(move |p| feet + p)
    }

    /// Count the places with each of these blocks.
    fn count(&self, blocks: [BlockId; 3]) -> [usize; 3] {
        let mut counts = [0; 3];
        for p in self.circle() {
            for y in 0..WORLD_HEIGHT {
                let block = self.at(p.with_y(y));
                for (count, wanted) in counts.iter_mut().zip(blocks) {
                    *count += usize::from(block == wanted);
                }
            }
        }
        counts
    }

    /// Walk over the ground, without the help of surface heights, until water is near.
    fn reaches(&self, water: BlockId, solid: &HashSet<BlockId>) -> bool {
        let is_solid = |p| solid.contains(&self.at(p));
        let is_open = |p| !is_solid(p) && self.at(p) != water;
        let mut open = vec![self.feet];
        let mut seen: HashSet<_> = open.iter().copied().collect();
        while let Some(feet) = open.pop() {
            for side in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
                for dy in -3..=1 {
                    let next = feet + side + IVec3::Y * dy;
                    let away = (next - self.feet).with_y(0);
                    if away.length_squared() > Self::RADIUS * Self::RADIUS {
                        continue;
                    }
                    let ground = next - IVec3::Y;
                    if !is_open(next) || !is_open(next + IVec3::Y) {
                        continue;
                    }
                    if self.at(ground) == water {
                        return true;
                    }
                    if is_solid(ground) && seen.insert(next) {
                        open.push(next);
                    }
                }
            }
        }
        false
    }
}

impl Terrain {
    /// Require everything for the first day around the spawns of these seeds.
    fn check_spawns(&self, seeds: impl Iterator<Item = i64>) {
        let id = |code: &str| self.registry.id(code).expect(code);
        let blocks = self.registry.iter();
        let solid = blocks
            .filter_map(|(id, def)| def.solid.then_some(id))
            .collect();
        let world = |seed| {
            let border = WorldBorder::DEFAULT_RADIUS;
            Generator::new(seed, border, self.config.clone())
        };
        let mut times = Vec::new();
        let mut failed = Vec::new();
        for seed in seeds {
            let first = world(seed);
            let start = Instant::now();
            let spawn = first.spawn_point();
            let time = start.elapsed();
            times.push(time);
            assert_eq!(spawn, world(seed).spawn_point(), "seed {seed}");
            let near = Neighbourhood::new(&first, spawn.floor().as_ivec3());
            let [stones, sticks, food] = near.count([
                id("base:loose-stones"),
                id("base:loose-sticks"),
                id("base:mushroom-bolete"),
            ]);
            let water = near.reaches(id("base:water-fresh"), &solid);
            eprintln!(
                "seed {seed}: {spawn} in {time:.0?}, {stones} stones, {sticks} sticks, {food} boletes, water {water}"
            );
            if stones < 4 || sticks < 4 || food < 1 || !water {
                failed.push(seed);
            }
        }
        let total: Duration = times.iter().sum();
        eprintln!(
            "average {:.0?}, longest {:.0?}",
            total / times.len() as u32,
            times.iter().max().expect("some seeds")
        );
        assert!(failed.is_empty(), "poor spawns: {failed:?}");
    }
}

/// A few worlds stand for the many below.
#[test]
fn spawns_provide_for_the_first_day() {
    Terrain::load().check_spawns([0, 5, 6, 19].into_iter());
}

/// Measure the search and its results over a hundred worlds.
#[test]
#[ignore = "takes a minute or two"]
fn a_hundred_spawns_provide_for_the_first_day() {
    Terrain::load().check_spawns(0..100);
}
