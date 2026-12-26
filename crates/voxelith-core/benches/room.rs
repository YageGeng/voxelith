use std::{collections::HashMap, hint::black_box, path::Path, time::Duration};

use criterion::Criterion;
use glam::{IVec2, IVec3, ivec3};
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, CHUNK_SIZE, ChunkCells, ChunkPos,
    ChunkStorage, Content, LocalIndex, Room, Rooms, Space, Survey,
};

/// Buildings of shipped blocks on flat ground, across the seams of the columns.
struct Site<'a> {
    blocks: &'a BlockRegistry,
    layers: HashMap<ChunkPos, ChunkCells>,
}

impl<'a> Site<'a> {
    /// The ground fills everything below this height.
    const GROUND: i32 = 160;
    /// The lowest corner of the air in every building.
    const AT: IVec3 = ivec3(-6, Self::GROUND, -6);
    /// The lowest corner of the largest cellar, whose walls also stay in these columns.
    const DEEP: IVec3 = ivec3(-8, Self::GROUND - 40, -8);

    /// Load a flat landscape of nine columns.
    fn new(blocks: &'a BlockRegistry) -> Self {
        let granite = blocks.id("base:granite").expect("granite");
        let layers = ChunkPos::column_neighborhood(IVec2::ZERO)
            .flat_map(ChunkPos::column_layers)
            .map(|pos| {
                let below = pos.origin().0.y < Self::GROUND;
                let block = if below { granite } else { BlockId::AIR };
                (pos, ChunkStorage::Uniform(block).into())
            })
            .collect();
        Self { blocks, layers }
    }

    /// Fill a box with one block.
    fn fill(&mut self, at: IVec3, size: IVec3, block: BlockId) {
        for y in 0..size.y {
            for z in 0..size.z {
                for x in 0..size.x {
                    self.put(at + ivec3(x, y, z), block);
                }
            }
        }
    }

    /// Put a block into one cell.
    fn put(&mut self, at: IVec3, block: BlockId) {
        let pos = BlockPos(at);
        let layer = self.layers.get_mut(&pos.chunk()).expect("loaded layer");
        layer.set(pos.local(), block.into());
    }

    /// Build a house with a cube of air and the given roof.
    fn house(blocks: &'a BlockRegistry, size: i32, roof: &str) -> Self {
        let id = |code: &str| blocks.id(&format!("base:{code}")).expect(code);
        let mut site = Self::new(blocks);
        let size = IVec3::splat(size);
        site.fill(Self::AT - 1, size + 2, id("rammed-earth"));
        site.fill(Self::AT, size, BlockId::AIR);
        let roof = id(roof);
        site.fill(Self::AT.with_y(Self::GROUND + size.y), size.with_y(1), roof);
        site
    }

    /// Search from scratch.
    fn survey(&self, at: IVec3) -> Survey {
        let layer = |pos: ChunkPos| self.layers.get(&pos);
        Survey::new(BlockPos(at), self.blocks, layer)
    }
}

/// Measure searches of typical spaces and the upkeep of their cached answers.
fn main() {
    let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
    // Keep full pack validation outside the timed loop.
    let blocks = Content::load(root).expect("bundled blocks").blocks;
    let mut criterion = Criterion::default()
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(3))
        .configure_from_args();
    let hall = Site::house(&blocks, 14, "rammed-earth");
    let mut vault = Site::new(&blocks);
    vault.fill(Site::DEEP, IVec3::splat(Room::CELLAR), BlockId::AIR);
    let vault = vault;
    let glasshouse = Site::house(&blocks, 14, "glass");
    let field = Site::new(&blocks);
    for (name, site, at, windows) in [
        ("room_14", &hall, Site::AT, Some(0)),
        ("cellar_32", &vault, Site::DEEP, Some(0)),
        ("glass_roof_14", &glasshouse, Site::AT, Some(14 * 14)),
        ("open_field", &field, Site::AT, None),
    ] {
        let found = match site.survey(at).space {
            Space::Closed(room) => Some(room.sunlit.len()),
            _ => None,
        };
        assert_eq!(found, windows, "{name}");
        criterion
            .bench_function(name, |b| b.iter(|| site.survey(black_box(at))));
    }

    let layer = |pos: ChunkPos| hall.layers.get(&pos);
    let mut rooms = Rooms::default();
    rooms.survey(BlockPos(Site::AT), &blocks, layer);
    criterion.bench_function("cached_question", |b| {
        b.iter(|| {
            rooms.survey(black_box(BlockPos(Site::AT + 13)), &blocks, layer)
        })
    });
    // The answer drops at once and comes back with the next question.
    for (name, site, inside) in [
        ("edit_and_ask_again_14", &hall, Site::AT + 5),
        ("edit_and_ask_again_32", &vault, Site::DEEP + 5),
    ] {
        let inside = BlockPos(inside);
        let layer = |pos: ChunkPos| site.layers.get(&pos);
        let mut rooms = Rooms::default();
        criterion.bench_function(name, |b| {
            b.iter(|| {
                rooms.edit(black_box(inside).chunk(), [inside.local()]);
                rooms.survey(inside, &blocks, layer)
            })
        });
    }
    // Edits far away from the largest cellar must not cost it a new search.
    let deep = |pos: ChunkPos| vault.layers.get(&pos);
    let mut rooms = Rooms::default();
    rooms.survey(BlockPos(Site::DEEP), &blocks, deep);
    let meadow = BlockPos(Site::DEEP.with_y(Site::GROUND));
    criterion.bench_function("edit_above_and_ask_again_32", |b| {
        b.iter(|| {
            rooms.edit(black_box(meadow).chunk(), [meadow.local()]);
            rooms.survey(BlockPos(Site::DEEP + 31), &blocks, deep)
        })
    });

    // Two walks past eighty cells each: over the field, and in rounds along the walls of
    // a drafty hall. They ask for the way out at every step, as the debug lines do.
    let mut drafty = Site::house(&blocks, 14, "rammed-earth");
    drafty.put(Site::AT + ivec3(7, 1, -1), BlockId::AIR);
    let straight = (-24..56).map(|x| Site::AT.with_x(x)).collect();
    let round = (0..80).map(|step| {
        let [side, along] = [step / 13 % 4, step % 13];
        let [x, z] = match side {
            0 => [along, 0],
            1 => [13, along],
            2 => [13 - along, 13],
            _ => [0, 13 - along],
        };
        Site::AT + ivec3(x, 0, z)
    });
    let walks: [(&str, &Site<'_>, Vec<IVec3>); 2] = [
        ("walk_80_field", &field, straight),
        ("walk_80_drafty_14", &drafty, round.collect()),
    ];
    for (name, site, cells) in walks {
        let layer = |pos: ChunkPos| site.layers.get(&pos);
        let drafty = |&cell: &IVec3| site.survey(cell).space == Space::Drafty;
        assert!(cells.iter().all(drafty), "{name}");
        criterion.bench_function(name, |b| {
            b.iter(|| {
                let mut rooms = Rooms::default();
                for &cell in &cells {
                    let pos = black_box(BlockPos(cell));
                    black_box(rooms.survey(pos, &blocks, layer));
                    black_box(rooms.leak(pos, &blocks, layer));
                }
            })
        });
    }

    // Fill one column with as many caves as it remembers, below a snowfall.
    let mut caves = Site::new(&blocks);
    let holes: Vec<_> = (0..32)
        .map(|i| ivec3(i % 6 * 5 + 2, 100, i / 6 * 5 + 2))
        .collect();
    for &hole in &holes {
        caves.fill(hole, IVec3::splat(3), BlockId::AIR);
    }
    let layer = |pos: ChunkPos| caves.layers.get(&pos);
    let mut rooms = Rooms::default();
    let answers: Vec<_> = holes
        .iter()
        .map(|&hole| rooms.survey(BlockPos(hole), &blocks, layer))
        .collect();
    let ground = BlockPos(ivec3(0, Site::GROUND, 0)).chunk();
    let snow: Vec<_> = (0..(CHUNK_SIZE * CHUNK_SIZE) as u16)
        .map(LocalIndex)
        .collect();
    criterion.bench_function("unrelated_edit", |b| {
        b.iter(|| rooms.edit(black_box(ground), [LocalIndex(0)]))
    });
    criterion.bench_function("unrelated_batch_1024", |b| {
        b.iter(|| rooms.edit(black_box(ground), snow.iter().copied()))
    });
    // The edits must have been unrelated indeed.
    for (hole, answer) in holes.iter().zip(&answers) {
        let again = rooms.survey(BlockPos(*hole), &blocks, layer);
        assert!(std::sync::Arc::ptr_eq(answer, &again));
    }
    criterion.final_summary();
}
