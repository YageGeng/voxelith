//! Walk from the beach to the deep sea in the bundled world.
use std::cell::LazyCell;

use glam::IVec2;
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, CHUNK_SIZE, ColumnPos, LocalIndex, SEA_LEVEL, WorldBorder,
};
use voxelith_worldgen::Generator;

use super::{Column, Terrain};

/// A generated world with the blocks that a coast consists of.
#[derive(TypedBuilder)]
struct Coast {
    world: Generator,
    fresh: BlockId,
    salt: BlockId,
    sand: BlockId,
}

impl Coast {
    /// Resolve the blocks for the world of seed 0.
    fn new() -> Self {
        let Terrain { registry, config } = Terrain::load();
        let id = |code| registry.id(code).expect("bundled block");
        let world = Generator::new(0, WorldBorder::DEFAULT_RADIUS, config);
        Self::builder()
            .world(world)
            .fresh(id("base:water-fresh"))
            .salt(id("base:water-salt"))
            .sand(id("base:sand"))
            .build()
    }

    /// Count the water above the ground at one place of the world.
    fn depth(&self, x: i32, z: i32) -> i32 {
        SEA_LEVEL - 1 - self.world.surface_height(x, z)
    }

    /// Follow a line and measure each shelf: how far the water stays shallow after a
    /// coast, if it becomes deep before the next land.
    fn shelves(&self, line: i32) -> Vec<usize> {
        let (x, z) = ((line * 911) % 20_000 - 10_000, line * 163 - 26_000);
        let depths: Vec<_> = (0..1600).map(|i| self.depth(x + i, z)).collect();
        let coasts = depths.array_windows().enumerate();
        coasts
            .filter(|(_, [land, sea])| *land <= 0 && *sea > 0)
            .filter_map(|(start, _)| {
                let mut water = depths
                    .iter()
                    .skip(start + 1)
                    .take_while(|depth| **depth > 0);
                let shelf = water.position(|&depth| depth > 16)?;
                water.any(|&depth| depth > 30).then_some(shelf)
            })
            .collect()
    }

    /// Compare every cell of a column at the waterline with its eastern and southern
    /// neighbours. Count where salt water touches fresh water, dry ground and a beach.
    fn contacts(&self, pos: IVec2) -> [usize; 3] {
        let sea = self.world.column_climate(ColumnPos(pos)).sea;
        // Most columns hold no coast, so generate their blocks only on demand.
        let column = LazyCell::new(|| {
            Column(self.world.generate_column(ColumnPos(pos)))
        });
        let water = |(x, z)| column.at(x, SEA_LEVEL - 1, z);
        let ground = |(x, z): (u8, u8)| {
            let p = pos * CHUNK_SIZE + IVec2::new(x.into(), z.into());
            self.world.surface_height(p.x, p.y)
        };
        let [mut mixed, mut shore, mut beach] = [0; 3];
        let last = CHUNK_SIZE as u8 - 1;
        for (i, &sea) in sea.iter().enumerate() {
            // Inland there is no salt water.
            if sea <= 0. {
                continue;
            }
            let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
            let east = (x < last).then_some((x + 1, z));
            let south = (z < last).then_some((x, z + 1));
            for next in [east, south].into_iter().flatten() {
                // Far out only islands touch the water.
                let sunken = |&at: &_| ground(at) < SEA_LEVEL - 1;
                if sea >= 1. && [(x, z), next].iter().all(sunken) {
                    continue;
                }
                let other =
                    match [(x, z), next].map(|at| water(at) == self.salt) {
                        [true, false] => next,
                        [false, true] => (x, z),
                        _ => continue,
                    };
                let top = ground(other);
                if water(other) == self.fresh {
                    mixed += 1;
                } else if top >= SEA_LEVEL - 1 {
                    // The trunks of mangroves stand in the water and have no top there.
                    shore += 1;
                    let sand = column.at(other.0, top, other.1) == self.sand;
                    beach += usize::from(sand);
                }
            }
        }
        [mixed, shore, beach]
    }
}

/// The floor falls slowly for about a hundred blocks before it drops.
#[test]
fn shelves_are_wide() {
    let coast = Coast::new();
    let mut shelves = Terrain::survey(160, |line| coast.shelves(line)).concat();
    shelves.sort_unstable();
    let median = shelves.get(shelves.len() / 2).copied().unwrap_or(0);
    eprintln!("{} coasts, median {median}", shelves.len());
    assert!(shelves.len() >= 20, "{shelves:?}");
    assert!((90..=250).contains(&median), "{shelves:?}");
}

/// Fresh water meets the sea only where a lake opens to it, and most of the shore is sand.
#[test]
fn the_sea_is_salt_from_the_beach_on() {
    let coast = Coast::new();
    let columns = Terrain::survey_grid(48, |grid| {
        coast.contacts(grid * 37 + IVec2::new(7, 3))
    });
    let [mixed, shore, beach] = [0, 1, 2]
        .map(|i| columns.iter().map(|column| column[i]).sum::<usize>());
    eprintln!("{mixed} mixed, {shore} shore, {beach} beach");
    assert!(shore > 1000);
    assert!(20 * mixed < shore, "{mixed} of {shore}");
    assert!(100 * beach > 95 * shore, "{beach} of {shore}");
}
