//! Count the wild crops around the places where a game begins.
use glam::IVec2;
use voxelith_core::{
    BlockId, BlockRegistry, CHUNK_SIZE, COLUMN_CELLS, CellState, ColumnPos,
    LocalIndex, WorldBorder,
};
use voxelith_worldgen::Generator;

use super::{Column, Terrain};

/// The wild crops within a walk from the first spawn of one world.
struct Forage {
    seed: i64,
    /// Plants in the order of [`Self::CROPS`].
    plants: [usize; 9],
}

impl Forage {
    const WALK: i32 = 200;
    const CROPS: [&str; 9] = [
        "base:wild-carrot",
        "base:wild-grain",
        "base:wild-flax",
        "base:wild-soybean",
        "base:wild-potato",
        "base:wild-beet",
        "base:wild-sunflower",
        "base:wild-corn",
        "base:wild-pumpkin",
    ];
    /// This many plants of one kind give enough seeds for a field.
    const FIELD: usize = 10;

    /// Generate a world around its spawn and count what grows there.
    fn survey(seed: i64) -> Self {
        let Terrain { registry, config } = Terrain::load();
        let wild = Self::CROPS.map(|code| registry.id(code).expect(code));
        let world = Generator::new(seed, WorldBorder::DEFAULT_RADIUS, config);
        let spawn = world.spawn_point().floor().as_ivec3();
        let spawn = IVec2::new(spawn.x, spawn.z);
        let reach = Self::WALK / CHUNK_SIZE + 1;
        let center = spawn.div_euclid(IVec2::splat(CHUNK_SIZE));
        let mut plants = [0; 9];
        for z in -reach..=reach {
            for x in -reach..=reach {
                let pos = center + IVec2::new(x, z);
                Self::count(&world, &registry, spawn, pos, |block| {
                    for (count, kind) in plants.iter_mut().zip(wild) {
                        *count += usize::from(kind == block);
                    }
                });
            }
        }
        Self { seed, plants }
    }

    /// Hand over every plant of a column that is within the walk.
    fn count(
        world: &Generator,
        registry: &BlockRegistry,
        spawn: IVec2,
        pos: IVec2,
        mut found: impl FnMut(BlockId),
    ) {
        let near = pos * CHUNK_SIZE;
        let nearest = spawn.clamp(near, near + CHUNK_SIZE - 1);
        if nearest.distance_squared(spawn) > Self::WALK * Self::WALK {
            return;
        }
        let column = Column(world.generate_column(ColumnPos(pos)));
        for i in 0..COLUMN_CELLS {
            let (x, _, z) = LocalIndex::from_column(i, 0).xyz();
            let p = near + IVec2::new(x.into(), z.into());
            if p.distance_squared(spawn) > Self::WALK * Self::WALK {
                continue;
            }
            // The plant stands right above the ground.
            let y = world.surface_height(p.x, p.y);
            let CellState { block, .. } = column.cell(x, y + 1, z);
            if registry.def(block).is_some_and(|def| def.crop().is_some()) {
                found(block);
            }
        }
    }

    /// Tell how many kinds are worth a field of their own.
    fn kinds(&self) -> usize {
        let enough = |count: &&usize| **count >= Self::FIELD;
        self.plants.iter().filter(enough).count()
    }
}

/// Nearly every world offers the seeds of four crops within a walk of its spawn.
#[test]
#[ignore = "takes a minute or two"]
fn wild_crops_grow_near_most_spawns() {
    let worlds = Terrain::survey(100, |seed| Forage::survey(seed.into()));
    for poor in worlds.iter().filter(|world| world.kinds() < 4) {
        eprintln!("seed {}: {:?}", poor.seed, poor.plants);
    }
    for (i, code) in Forage::CROPS.iter().enumerate() {
        let mut counts: Vec<_> = worlds.iter().map(|it| it.plants[i]).collect();
        counts.sort_unstable();
        let missing = counts.iter().filter(|&&count| count == 0).count();
        eprintln!(
            "{code}: tenth {}, median {}, ninetieth {}, missing in {missing}",
            counts[10], counts[50], counts[90]
        );
    }
    let mut kinds: Vec<_> = worlds.iter().map(Forage::kinds).collect();
    kinds.sort_unstable();
    eprintln!("kinds: {kinds:?}");
    let good = worlds.iter().filter(|world| world.kinds() >= 4).count();
    eprintln!("{good} of {} worlds have four kinds", worlds.len());
    assert!(good >= 95, "{good} worlds");
}
