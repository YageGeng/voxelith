//! Survey the rock salt that the bundled pack lets out of dry ground.
use std::collections::HashSet;

use glam::{IVec2, IVec3};
use voxelith_climate::ClimateClock;
use voxelith_core::{
    BlockId, CHUNK_SIZE, ColumnPos, LocalIndex, SEA_LEVEL, WORLD_HEIGHT,
    WorldBorder,
};
use voxelith_worldgen::Generator;

use super::{Column, Terrain};

/// Rock salt sticks out of dry ground only, in few places and with few blocks.
#[test]
fn rock_salt_is_rare_and_dry() {
    // Columns along the dry belt of the map, whole neighbourhoods apart from each other.
    const SIDE: i32 = 64;
    const STRIDE: i32 = 3;
    let Terrain { registry, config } = Terrain::load();
    let salt = registry.id("base:rock-salt").expect("rock salt");
    let water =
        ["base:water-fresh", "base:water-salt"].map(|it| registry.id(it));
    let world = Generator::new(2, WorldBorder::DEFAULT_RADIUS, config);
    let counts = Terrain::survey_grid(SIDE, |grid| {
        let pos = grid * STRIDE + IVec2::new(-212, 547);
        let climate = world.column_climate(ColumnPos(pos));
        let line = |i: usize| {
            let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
            pos * CHUNK_SIZE + IVec2::new(x.into(), z.into())
        };
        let height = |i: usize| {
            let p = line(i);
            world.surface_height(p.x, p.y)
        };
        let rain = climate.rainfall.iter().enumerate();
        let dry = rain
            .filter(|&(i, &rain)| rain <= 0.25 && height(i) >= SEA_LEVEL)
            .count();
        let column = Column(world.generate_column(ColumnPos(pos)));
        let mut cells = HashSet::new();
        for y in 0..WORLD_HEIGHT {
            for i in 0..(CHUNK_SIZE * CHUNK_SIZE) as usize {
                let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
                if column.at(x, y, z) != salt {
                    continue;
                }
                let ground = height(i);
                let mean =
                    ClimateClock::mean_at(climate.temperature[i], ground);
                let place = format!("{pos} at {x} {y} {z}");
                assert!(climate.rainfall[i] <= 0.25 && mean >= -10., "{place}");
                assert!((ground..=ground + 2).contains(&y), "{place}");
                assert!(ground >= SEA_LEVEL, "{place}");
                let above = column.cell(x, y + 1, z).block;
                assert!(above == salt || above == BlockId::AIR, "{place}");
                assert!(!water.contains(&Some(above)), "{place}");
                cells.insert(IVec3::new(x.into(), y, z.into()));
            }
        }
        // Everything hangs together, so one column holds one or two whole outcrops.
        let mut sizes = Vec::new();
        while let Some(&start) = cells.iter().next() {
            let mut open = vec![start];
            let mut size = 0;
            while let Some(cell) = open.pop() {
                if !cells.remove(&cell) {
                    continue;
                }
                size += 1;
                // Neighbouring lines may differ by one block in height.
                let around = (-1..=1).flat_map(|x| {
                    (-1..=1).flat_map(move |y| {
                        (-1..=1).map(move |z| IVec3::new(x, y, z))
                    })
                });
                open.extend(around.map(|way| cell + way));
            }
            sizes.push(size);
        }
        (dry, sizes)
    });
    let dry: usize = counts.iter().map(|(dry, _)| dry).sum();
    let sizes: Vec<_> = counts.into_iter().flat_map(|(_, it)| it).collect();
    let area = dry / sizes.len().max(1);
    eprintln!("{} outcrops, one for {area} dry blocks", sizes.len());
    assert!(sizes.iter().all(|size| (4..=8).contains(size)), "{sizes:?}");
    // Somebody who sees thirty blocks to each side meets one every two or three hundred.
    assert!((9_000..=18_000).contains(&area), "{area}");
}
