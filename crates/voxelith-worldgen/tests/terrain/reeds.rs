//! Count the reeds around the lakes near which a game begins.
use std::collections::HashSet;

use glam::IVec2;
use voxelith_core::{
    BlockId, BlockRegistry, CHUNK_SIZE, COLUMN_CELLS, ColumnPos, LocalIndex,
    SEA_LEVEL, WorldBorder,
};
use voxelith_worldgen::Generator;

use super::{Column, Terrain};

/// Everything at the level of the lakes in a square around the first spawn.
struct Shores {
    /// Surface cells of fresh water.
    water: HashSet<IVec2>,
    /// Lower halves that leave a stub, in the water and beside it.
    plants: HashSet<IVec2>,
}

impl Shores {
    const SIDE: i32 = 16;

    /// Generate one world around its spawn.
    fn survey(seed: i64) -> Self {
        let Terrain { registry, config } = Terrain::load();
        let fresh = registry.id("base:water-fresh").expect("fresh water");
        let world = Generator::new(seed, WorldBorder::DEFAULT_RADIUS, config);
        let spawn = world.spawn_point().floor().as_ivec3();
        let center = IVec2::new(spawn.x, spawn.z) / CHUNK_SIZE;
        let columns = Terrain::survey_grid(Self::SIDE, |offset| {
            Self::column(&world, &registry, fresh, center + offset)
        });
        let (water, plants): (Vec<_>, Vec<_>) = columns.into_iter().unzip();
        Self {
            water: water.into_iter().flatten().collect(),
            plants: plants.into_iter().flatten().collect(),
        }
    }

    /// List the water and the plants of one column.
    fn column(
        world: &Generator,
        registry: &BlockRegistry,
        fresh: BlockId,
        pos: IVec2,
    ) -> (Vec<IVec2>, Vec<IVec2>) {
        let column = Column(world.generate_column(ColumnPos(pos)));
        let (mut water, mut plants) = (Vec::new(), Vec::new());
        for i in 0..COLUMN_CELLS {
            let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
            let p = pos * CHUNK_SIZE + IVec2::new(x.into(), z.into());
            let surface = column.cell(x, SEA_LEVEL - 1, z);
            water.extend((surface.block == fresh).then_some(p));
            let cuttable = [surface, column.cell(x, SEA_LEVEL, z)]
                .iter()
                .filter_map(|cell| registry.def(cell.occupant()))
                .any(|def| {
                    def.plant.as_ref().is_some_and(|it| it.cut_into.is_some())
                });
            plants.extend(cuttable.then_some(p));
        }
        (water, plants)
    }

    /// Take the size of the next lake and the plants on its shore.
    ///
    /// A lake that reaches over the edge of the survey only shows a part of them.
    fn next_lake(&mut self) -> Option<(usize, usize)> {
        let start = *self.water.iter().next()?;
        self.water.remove(&start);
        let mut open = vec![start];
        let mut size = 0;
        let mut plants: HashSet<IVec2> = HashSet::new();
        while let Some(p) = open.pop() {
            size += 1;
            for near in (0..9).map(|i| p + IVec2::new(i % 3 - 1, i / 3 - 1)) {
                open.extend(self.water.take(&near));
                plants.extend(self.plants.get(&near));
            }
        }
        Some((size, plants.len()))
    }
}

/// One round along the shore of a lake pays for a basket of ten reeds.
///
/// Reeds and cattails each leave out whole areas, so a few lakes have neither of them.
#[test]
fn lakeshores_pay_for_a_basket() {
    let (mut lakes, mut enough) = (0, 0);
    for seed in 0..16 {
        let mut shores = Shores::survey(seed);
        while let Some((size, plants)) = shores.next_lake() {
            // Ponds have hardly any shore.
            if size < 1000 {
                continue;
            }
            eprintln!("seed {seed}: {plants} plants around {size} cells");
            lakes += 1;
            // Every plant is worth one reed at the least.
            enough += u32::from(plants > 10);
        }
    }
    assert!(lakes >= 10, "{lakes} lakes");
    assert!(enough * 10 >= lakes * 9, "{enough} of {lakes} lakes");
}

/// Tell how many lakes near a spawn have neither reeds nor cattails on their shores.
#[test]
#[ignore = "takes a minute"]
fn count_the_lakes_without_reeds() {
    let lakes: Vec<_> = Terrain::survey(100, |seed| {
        let mut shores = Shores::survey(seed.into());
        std::iter::from_fn(|| shores.next_lake())
            .filter(|&(size, _)| size >= 1000)
            .collect::<Vec<_>>()
    })
    .into_iter()
    .flatten()
    .collect();
    let count = |most| lakes.iter().filter(|&&(_, it)| it <= most).count();
    eprintln!(
        "{} of {} lakes have no plants to cut, {} have ten at the most",
        count(0),
        lakes.len(),
        count(10)
    );
}
