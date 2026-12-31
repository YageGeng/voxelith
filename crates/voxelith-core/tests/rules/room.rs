//! Judge rooms made of the shipped blocks, from scratch and through the cache.
use std::{collections::HashMap, sync::Arc};

use glam::{IVec3, ivec3};
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, CellarFlaw, ChunkCells, ChunkPos,
    ChunkStorage, ColumnPos, Draft, Face, Leak, Room, Rooms, Space, Survey,
};

use super::Shipped;

/// An empty world of real blocks.
struct Site {
    blocks: BlockRegistry,
    layers: HashMap<ChunkPos, ChunkCells>,
}

impl Site {
    /// Far from the borders of its chunk, so only some tests cross a seam.
    const AT: IVec3 = ivec3(8, 168, 8);

    /// Load the columns around the origin with nothing but air.
    fn new() -> Self {
        let blocks = Shipped::content().blocks;
        let layers = ColumnPos::default()
            .neighborhood()
            .flat_map(ChunkPos::column_layers)
            .map(|pos| (pos, ChunkStorage::Uniform(BlockId::AIR).into()))
            .collect();
        Self { blocks, layers }
    }

    /// Wall in some air of this size with rammed earth.
    fn house(at: IVec3, size: IVec3) -> Self {
        let mut site = Self::new();
        site.fill(at - 1, size + 2, "rammed-earth");
        site.fill(at, size, "air");
        site
    }

    /// Resolve a shipped block.
    fn id(&self, code: &str) -> BlockId {
        if code == "air" {
            return BlockId::AIR;
        }
        self.blocks.id(&format!("base:{code}")).expect(code)
    }

    /// Put a block into one cell.
    fn put(&mut self, at: IVec3, code: &str) {
        self.set(at, self.id(code));
    }

    /// Put a resolved block into one cell.
    fn set(&mut self, at: IVec3, id: BlockId) {
        let pos = BlockPos(at);
        let layer = self.layers.get_mut(&pos.chunk()).expect("loaded layer");
        layer.set(pos.local(), id.into());
    }

    /// Fill a box with one block.
    fn fill(&mut self, at: IVec3, size: IVec3, code: &str) {
        let id = self.id(code);
        for cell in Self::cells(size) {
            self.set(at + cell, id);
        }
    }

    /// List the cells of a box at the origin.
    fn cells(size: IVec3) -> impl Iterator<Item = IVec3> {
        (0..size.element_product()).map(move |i| {
            ivec3(i % size.x, i / size.x % size.y, i / size.x / size.y)
        })
    }

    /// Judge the space around a cell from scratch.
    fn space(&self, at: IVec3) -> Space {
        Survey::new(BlockPos(at), &self.blocks, |pos| self.layers.get(&pos))
            .space
    }

    /// Expect a closed space.
    fn room(&self, at: IVec3) -> Room {
        let space = self.space(at);
        let message = format!("{space:?} at {at}");
        let room = match space {
            Space::Closed(room) => Some(room),
            _ => None,
        };
        room.expect(&message)
    }

    /// Expect a draft and return the gap behind its side.
    fn leak(&self, at: IVec3) -> (IVec3, Face) {
        let message = format!("{:?} at {at}", self.space(at));
        let draft = self.draft(at).expect(&message);
        let (cell, face) = draft.leak.side();
        (cell.0 + face.normal(), face)
    }

    /// Search for the way out from scratch.
    fn draft(&self, at: IVec3) -> Option<Draft> {
        Draft::new(BlockPos(at), &self.blocks, |pos| self.layers.get(&pos))
    }

    /// Require that the cache agrees with a new search in every detail.
    #[track_caller]
    fn check(&self, rooms: &mut Rooms, at: IVec3) -> Space {
        let space = self.space(at);
        assert_eq!(self.cached(rooms, at).space, space, "{at}");
        let layer = |pos: ChunkPos| self.layers.get(&pos);
        let (_, leak) = rooms.inspect(BlockPos(at), &self.blocks, layer);
        assert_eq!(leak.is_some(), space == Space::Drafty, "{at}");
        assert_eq!(leak, self.draft(at).map(|draft| draft.leak), "{at}");
        space
    }

    /// Ask the cache.
    fn cached(&self, rooms: &mut Rooms, at: IVec3) -> Arc<Survey> {
        rooms.survey(BlockPos(at), &self.blocks, |pos| self.layers.get(&pos))
    }
}

/// Plain walls make a cellar with the insulation of their material.
#[test]
fn closed_walls_make_a_room() {
    let site = Site::house(Site::AT, ivec3(5, 3, 4));
    let room = site.room(Site::AT);
    assert_eq!(room.span.min, Site::AT);
    assert_eq!(room.span.size(), ivec3(5, 3, 4));
    assert_eq!(room.cells, 60);
    assert!(room.sunlit.is_empty() && room.is_warm());
    assert!((room.insulation - 0.4).abs() < 1e-6);
    assert_eq!((room.cellar(), room.doors), (Some(0.25), 0));
}

/// Up to fourteen cells make a warm room, up to thirty-two a cellar, along every axis.
#[test]
fn limits_hold_along_every_axis() {
    let at = IVec3::new(-16, 140, -16);
    for axis in [IVec3::X, IVec3::Y, IVec3::Z] {
        for (length, warm) in [(14, true), (15, false), (32, false)] {
            let size = IVec3::splat(2) + axis * (length - 2);
            let site = Site::house(at, size);
            for end in [at, at + size - 1] {
                let room = site.room(end);
                assert_eq!(room.is_warm(), warm, "{size}");
                assert_eq!(room.cellar(), Some(0.25), "{size}");
                assert!(site.draft(end).is_none(), "{size}");
            }
        }
        let size = IVec3::splat(2) + axis * 31;
        let site = Site::house(at, size);
        for end in [at, at + size - 1] {
            assert_eq!(site.space(end), Space::Drafty, "{size}");
        }
    }
    let largest = Site::house(at, IVec3::splat(32));
    assert_eq!(largest.room(at + 20).cells, 32 * 32 * 32);
    assert_eq!(largest.room(at), largest.room(at + 31));
}

/// Every side needs earth, pottery or stone, and the first other one gets the blame.
#[test]
fn cellars_need_the_right_walls() {
    let at = Site::AT;
    let size = ivec3(20, 4, 5);
    let mut site = Site::house(at, size);
    let ends = [at, at + size - 1];
    for code in [
        "granite",
        "cobblestone",
        "bricks",
        "terracotta-red",
        "mud-bricks",
        "soil-low",
        "farmland-low",
        "sand",
        "gravel",
        "peat",
    ] {
        site.put(at + ivec3(3, 1, -1), code);
        assert_eq!(site.room(at).flaw(), None, "{code}");
    }
    for code in [
        "planks",
        "log-oak",
        "thatch",
        "straw-bale",
        "wattle-and-daub",
        "glass",
        "ice",
        "water-fresh",
        "leaves-oak",
    ] {
        site.put(at + ivec3(3, 1, -1), code);
        // Leaves do not even hold the air.
        for end in ends {
            if code == "leaves-oak" && site.space(end) == Space::Drafty {
                continue;
            }
            let side = (BlockPos(at + ivec3(3, 1, 0)), Face::North);
            let room = site.room(end);
            assert_eq!(room.cellar(), None, "{code}");
            assert!(room.unfit == Some(side), "{code}: {:?}", room.unfit);
        }
    }
    // Two bad walls name the same one from everywhere. Sunlight comes before both.
    site.put(at + ivec3(3, 1, -1), "planks");
    site.put(at + ivec3(1, 4, 1), "planks");
    let first = (BlockPos(at + ivec3(1, 3, 1)), Face::Up);
    for end in ends {
        assert_eq!(site.room(end).flaw(), Some(CellarFlaw::Wall(first)));
    }
    site.put(at + ivec3(9, 4, 1), "glass");
    let window = (BlockPos(at + ivec3(9, 3, 1)), Face::Up);
    for end in ends {
        assert_eq!(site.room(end).flaw(), Some(CellarFlaw::Sunlight(window)));
    }
}

/// The first door is free. Every other one lets some warmth in, whatever its halves do.
#[test]
fn doors_weaken_a_cellar() {
    let at = Site::AT;
    let mut site = Site::house(at, ivec3(16, 3, 5));
    for (count, rate) in [
        (1, 0.25),
        (2, 0.3),
        (3, 0.35),
        (4, 0.4),
        (5, 0.45),
        (6, 0.5),
        (7, 0.5),
    ] {
        let foot = at + ivec3(count * 2, 0, -1);
        let door = site.id("door");
        let door = site
            .blocks
            .faced(door, voxelith_core::Facing::North)
            .unwrap();
        let upper = site.blocks.def(door).unwrap().partner().unwrap().block;
        site.set(foot, door);
        site.set(foot + IVec3::Y, upper);
        for cell in [at, at + ivec3(15, 2, 4)] {
            let room = site.room(cell);
            assert_eq!(room.doors, usize::try_from(count).unwrap());
            assert!((room.cellar().unwrap() - rate).abs() < 1e-6, "{count}");
        }
    }
}

/// A hole far from the place that asks is still the leak, in a cellar of any length.
#[test]
fn long_cellars_name_their_hole() {
    let at = Site::AT;
    let mut site = Site::house(at, ivec3(22, 3, 5));
    let hole = at + ivec3(20, 1, 5);
    site.put(hole, "air");
    assert_eq!(site.leak(at), (hole, Face::South));
}

/// An open door is as good as a closed one in every detail, whichever way it turns and
/// wherever the question comes from. Half a door still leaves a hole.
#[test]
fn doors_count_open_or_closed() {
    use voxelith_core::Facing;
    for facing in Facing::ALL {
        let out = Face::from(facing).normal();
        let mut site = Site::house(Site::AT, ivec3(5, 3, 5));
        let doorway = Site::AT + ivec3(2, 0, 2) + out * 3;
        let sides = [Site::AT, doorway, doorway + IVec3::Y, doorway + out];
        let answers = ["door", "door-open"].map(|code| {
            let door = site.blocks.faced(site.id(code), facing).unwrap();
            let upper = site.blocks.def(door).unwrap().partner().unwrap();
            let upper = upper.block;
            site.set(doorway, door);
            site.set(doorway + IVec3::Y, upper);
            sides.map(|at| (site.space(at), site.draft(at).map(|it| it.leak)))
        });
        assert_eq!(answers[0], answers[1], "{facing:?}");
        let room = site.room(Site::AT);
        assert_eq!((room.cellar(), room.doors), (Some(0.25), 1));
        assert!(room.sunlit.is_empty() && room.is_warm(), "{facing:?}");
        assert_eq!(site.space(doorway + out), Space::Drafty);
        site.put(doorway + IVec3::Y, "air");
        assert_eq!(site.leak(Site::AT), (doorway + IVec3::Y, facing.into()));
    }
}

/// A missing block anywhere in the walls lets the wind in, and so does a fence.
#[test]
fn gaps_and_fences_leak() {
    let at = Site::AT;
    for (hole, side) in [
        (ivec3(2, 1, -1), Face::North),
        (ivec3(5, 0, 3), Face::East),
        (ivec3(1, 3, 2), Face::Up),
    ] {
        for gap in ["air", "fence-planks", "fence-gate", "fence-gate-open"] {
            let mut site = Site::house(at, ivec3(5, 3, 5));
            let gap = if gap == "fence-planks" {
                // A fence without neighbours is a mere post.
                let post = site.id(gap);
                site.blocks.joined(post, |_| Some(post))
            } else {
                site.id(gap)
            };
            site.set(at + hole, gap);
            for start in [at, at + ivec3(4, 2, 4)] {
                assert_eq!(site.leak(start), (at + hole, side));
            }
            // From within the gap the way out leads on to the other side.
            let outside = at + hole + side.normal();
            assert_eq!(site.leak(at + hole), (outside, side));
        }
    }
    // Without any roof it leaves right above the cell that was asked for.
    let mut site = Site::house(at, ivec3(5, 3, 5));
    site.fill(at.with_y(at.y + 3), ivec3(5, 1, 5), "air");
    assert_eq!(site.leak(at), (at + IVec3::Y, Face::Up));
}

/// Windows in a roof and in a wall follow one rule: open sky above the cell behind them.
#[test]
fn windows_leak_sunlight_below_the_sky() {
    let at = Site::AT;
    for (window, face) in [
        (ivec3(2, 3, 2), Face::Up),
        (ivec3(-1, 1, 2), Face::West),
        (ivec3(2, 1, 5), Face::South),
    ] {
        let outside = at + window + face.normal();
        let mut site = Site::house(at, ivec3(5, 3, 5));
        site.put(at + window, "glass");
        let lit = [(BlockPos(at + window - face.normal()), face)];
        assert_eq!(*site.room(at).sunlit, lit);
        assert_eq!(site.room(at).cellar(), None);
        for (cover, code, blocks) in [
            // Another pane or a fence lets the light through.
            (outside, "glass", false),
            (outside, "fence-planks", false),
            (outside, "rammed-earth", true),
            (outside.with_y(300), "rammed-earth", true),
            (outside.with_y(300), "slab-planks", true),
            (outside.with_y(300), "glass", false),
            // Snow comes and goes, but ice stays where somebody has put it.
            (outside, "snow-layer-3", false),
            (outside, "ice", true),
            (outside, "lake-ice", true),
            // Leaves give shade, if only a little.
            (outside.with_y(300), "leaves-oak", true),
        ] {
            site.put(cover, code);
            let lit = site.room(at).sunlit.len();
            assert_eq!(lit == 0, blocks, "{code} at {cover}");
            site.put(cover, "air");
        }
    }
    // A pane within the room shows whatever is right behind it.
    let mut site = Site::house(at, ivec3(5, 3, 5));
    let pane = at + ivec3(2, 1, 4);
    let panes = ["", "-east", "-south", "-west"];
    let panes = panes.map(|side| format!("glass-pane{side}"));
    let code = panes.iter().find(|code| {
        let def = site.blocks.def(site.id(code));
        def.unwrap().seals(Face::South)
    });
    let code = code.expect("a pane on the south side");
    site.put(pane, code);
    assert!(site.room(at).sunlit.is_empty());
    for y in 0..=2 {
        site.put(pane + ivec3(0, y, 1), "air");
    }
    site.put(pane + ivec3(0, 1, 0), code);
    assert_eq!(site.room(at).sunlit.len(), 2);
    // A slab closes its lower side. On a skylight that is the side of the window.
    let mut site = Site::house(at, ivec3(5, 3, 5));
    site.put(at + ivec3(2, 3, 2), "glass");
    site.put(at + ivec3(2, 4, 2), "slab-planks");
    assert!(site.room(at).sunlit.is_empty());
}

/// Slabs close the roof from below, and the air fills the rest of a cell with a slab.
#[test]
fn slabs_hold_on_their_lower_side() {
    let at = Site::AT;
    let mut site = Site::house(at, ivec3(5, 3, 5));
    site.fill(at + ivec3(0, 3, 0), ivec3(5, 1, 5), "slab-planks");
    assert_eq!(site.room(at).cells, 75);
    // In a floor they belong to the room above.
    site.fill(at + ivec3(0, -1, 0), ivec3(5, 1, 5), "slab-planks");
    assert_eq!(site.room(at).cells, 100);
    // In a wall the air passes above them.
    site.put(at + ivec3(-1, 1, 2), "slab-planks");
    assert_eq!(site.leak(at), (at + ivec3(-1, 1, 2), Face::West));
}

/// Water and ice close a room without being a part of it, and hold no air themselves.
#[test]
fn liquids_and_solids_hold_no_air() {
    let at = Site::AT;
    let mut site = Site::house(at, ivec3(5, 3, 5));
    for (i, code) in ["water-fresh", "lake-ice", "ice", "rammed-earth"]
        .into_iter()
        .enumerate()
    {
        let cell = at + ivec3(i as i32, 0, 0);
        site.put(cell, code);
        assert_eq!(site.space(cell), Space::Filled, "{code}");
    }
    assert_eq!(site.room(at + IVec3::Y).cells, 71);
    // A pond as the only floor still holds the air.
    site.fill(at - IVec3::Y, ivec3(5, 1, 5), "water-salt");
    assert_eq!(site.room(at + IVec3::Y).cells, 71);
}

/// A cave in solid rock needs no walls, and one shared wall is enough for two rooms.
#[test]
fn rooms_below_ground_share_walls() {
    let at = ivec3(4, 100, 4);
    let mut site = Site::new();
    site.fill(at - 3, ivec3(16, 9, 10), "granite");
    site.fill(at, IVec3::splat(3), "air");
    site.fill(at + ivec3(4, 0, 0), ivec3(5, 3, 3), "air");
    assert_eq!(site.room(at).cells, 27);
    assert_eq!(site.room(at + ivec3(4, 0, 0)).cells, 45);
    assert!(site.room(at).insulation.abs() < 1e-6);
    // Without a part of the wall they are one room.
    site.put(at + ivec3(3, 1, 1), "air");
    assert_eq!(site.room(at).cells, 73);
    assert_eq!(site.room(at), site.room(at + ivec3(8, 2, 2)));
}

/// Chunk seams change nothing, but what lies in missing terrain stays unknown.
#[test]
fn missing_terrain_is_never_guessed() {
    // The house spans eight chunks.
    let at = ivec3(-3, 157, -2);
    let mut site = Site::house(at, IVec3::splat(6));
    assert_eq!(site.room(at).cells, 216);
    assert_eq!(site.room(at), site.room(at + 5));
    let mut rooms = Rooms::default();
    let whole = site.cached(&mut rooms, at);
    // Without one corner both sides of the seam say so.
    let missing = BlockPos(at + 5).chunk();
    let layer = site.layers.remove(&missing).unwrap();
    rooms.load(missing);
    assert_eq!(site.cached(&mut rooms, at).space, Space::Unknown);
    assert_eq!(site.space(at + ivec3(5, 0, 0)), Space::Unknown);
    assert_eq!(site.space(at + 5), Space::Unknown);
    // A hole on the loaded side is a certain draft, wherever the search begins.
    site.put(at + ivec3(-1, 2, 0), "air");
    rooms.edit(ChunkPos(ivec3(-1, 4, -1)), [BlockPos(at).local()]);
    for start in [at, at + ivec3(2, 2, 0)] {
        assert_eq!(site.leak(start), (at + ivec3(-1, 2, 0), Face::West));
    }
    site.put(at + ivec3(-1, 2, 0), "rammed-earth");
    site.layers.insert(missing, layer);
    rooms.load(missing);
    let again = site.cached(&mut rooms, at);
    assert_eq!(again.space, whole.space);
    assert!(!Arc::ptr_eq(&again, &whole));
}

/// All cells of a room share an answer, which only changes in its reach can replace.
#[test]
fn answers_last_until_something_near_changes() {
    let at = Site::AT;
    let mut site = Site::house(at, ivec3(5, 3, 5));
    let mut rooms = Rooms::default();
    let first = site.cached(&mut rooms, at);
    for cell in Site::cells(ivec3(5, 3, 5)) {
        assert!(first.contains(BlockPos(at + cell)));
        let again = site.cached(&mut rooms, at + cell);
        assert!(Arc::ptr_eq(&first, &again));
    }
    assert!(!first.contains(BlockPos(at - IVec3::X)));
    // Changes behind the walls do not matter, not even many at once.
    let far = BlockPos(at + ivec3(0, 10, 0));
    rooms.edit(far.chunk(), [far.local()]);
    let ground = BlockPos(at.with_y(150));
    let row = (0..32).map(|x| BlockPos(ground.0.with_x(x)).local());
    rooms.edit(ground.chunk(), row);
    rooms.edit(BlockPos(at).chunk(), []);
    rooms.unload(ColumnPos::new(1, 0));
    assert!(Arc::ptr_eq(&first, &site.cached(&mut rooms, at)));
    // A window depends on the sky above, however high the change is.
    let window = at + ivec3(-1, 1, 2);
    site.put(window, "glass");
    rooms.edit(BlockPos(window).chunk(), [BlockPos(window).local()]);
    let sunny = site.cached(&mut rooms, at);
    assert!(!Arc::ptr_eq(&first, &sunny));
    let shade = BlockPos((window - IVec3::X).with_y(380));
    site.put(shade.0, "granite");
    rooms.edit(shade.chunk(), [shade.local()]);
    let shaded = site.cached(&mut rooms, at);
    assert_eq!(shaded.space, Space::Closed(site.room(at)));
    assert_ne!(shaded.space, sunny.space);
    // Unloading any column in reach drops it as well.
    rooms.unload(ColumnPos::default());
    assert!(!Arc::ptr_eq(&shaded, &site.cached(&mut rooms, at)));
}

/// Thousands of random edits never leave a stale answer behind.
#[test]
fn cache_matches_a_fresh_search_after_every_edit() {
    let mut rng = fastrand::Rng::with_seed(41);
    // Two rooms with a common wall, across a corner of four columns and two layers.
    let at = ivec3(-4, 158, -2);
    let size = ivec3(9, 4, 5);
    let mut site = Site::house(at, size);
    site.fill(at + ivec3(4, 0, 0), ivec3(1, 4, 5), "rammed-earth");
    let codes = [
        "glass",
        "slab-planks",
        "door",
        "door-open",
        "fence-planks",
        "water-fresh",
        "thatch",
        "leaves-oak",
    ];
    let probes = [ivec3(1, 1, 1), ivec3(7, 2, 3), ivec3(1, 4, 1)];
    let mut probes = probes.map(|cell| at + cell);
    let mut rooms = Rooms::default();
    let mut seen = [0; 4];
    // What is broken is mostly mended soon, or everything would stay a ruin.
    let mut broken: Vec<(IVec3, BlockId)> = Vec::new();
    for step in 0..6000 {
        let (cell, id) = if broken.len() > 3 || rng.u8(..3) == 0 {
            if broken.is_empty() {
                continue;
            }
            broken.swap_remove(rng.usize(..broken.len()))
        } else {
            let offset = IVec3::from_array(
                size.to_array().map(|length| rng.i32(-1..=length)),
            );
            let mut cell = at + offset;
            if rng.u8(..8) == 0 {
                // Now and then something floats high above.
                cell.y = rng.i32(170..384);
            }
            let pos = BlockPos(cell);
            let old = site.layers[&pos.chunk()].get(pos.local());
            broken.push((cell, old));
            let new = if rng.bool() {
                BlockId::AIR
            } else {
                site.id(rng.choice(codes).unwrap())
            };
            (cell, new)
        };
        site.set(cell, id);
        let pos = BlockPos(cell);
        rooms.edit(pos.chunk(), [pos.local()]);
        if step % 97 == 0 {
            // A whole layer goes missing for one look, then comes back.
            let gone = BlockPos(rng.choice(probes).unwrap()).chunk();
            let layer = site.layers.remove(&gone).unwrap();
            rooms.load(gone);
            for probe in probes {
                site.check(&mut rooms, probe);
            }
            site.layers.insert(gone, layer);
            rooms.load(gone);
        }
        // Whoever asks first must not decide what the others hear.
        rng.shuffle(&mut probes);
        for probe in probes {
            let kind = match site.check(&mut rooms, probe) {
                Space::Filled => 0,
                Space::Unknown => panic!("everything is loaded"),
                Space::Drafty => 1,
                Space::Closed(room) => 2 + usize::from(room.cellar().is_none()),
            };
            seen[kind] += 1;
        }
    }
    assert!(seen.iter().all(|&count| count > 100), "{seen:?}");
}

/// Rooms stay known however many share a column. Only places in the open push each other out.
#[test]
fn crowded_columns_forget_the_open_places() {
    let mut site = Site::new();
    site.fill(ivec3(0, 160, 0), ivec3(17, 32, 17), "granite");
    let pits: Vec<_> = (0..64)
        .map(|i| ivec3(i % 8 * 2 + 1, 164, i / 8 * 2 + 1))
        .collect();
    for &pit in &pits {
        site.fill(pit, ivec3(1, 28, 1), "air");
        site.put(pit - IVec3::Y * 2, "air");
    }
    let mut rooms = Rooms::default();
    let mut ask = |depth: i32, space: fn(&Space) -> bool| {
        let answers: Vec<_> = pits
            .iter()
            .map(|&pit| site.cached(&mut rooms, pit - IVec3::Y * depth))
            .collect();
        for answer in &answers {
            assert!(space(&answer.space), "{:?}", answer.space);
        }
        answers
    };
    let closed: fn(&Space) -> bool = |space| matches!(space, Space::Closed(_));
    let known = ask(2, closed);
    let open = ask(0, |space| *space == Space::Drafty);
    let kept = open.iter().filter(|it| Arc::strong_count(it) > 1);
    assert_eq!(kept.count(), 32);
    let again = ask(2, closed);
    let mut pairs = known.iter().zip(&again);
    assert!(pairs.all(|(one, other)| Arc::ptr_eq(one, other)));
}

/// Nothing inside a pillar matters to the room around it, but everything at its face does.
#[test]
fn edits_out_of_the_air_change_nothing() {
    let at = Site::AT;
    let mut site = Site::house(at, IVec3::splat(14));
    let pillar = at + ivec3(4, 0, 4);
    site.fill(pillar, IVec3::splat(5), "granite");
    let mut rooms = Rooms::default();
    let first = site.cached(&mut rooms, at);
    let mut edit = |site: &mut Site, cell: IVec3, code: &str| {
        site.put(cell, code);
        let pos = BlockPos(cell);
        rooms.edit(pos.chunk(), [pos.local()]);
        site.cached(&mut rooms, at)
    };
    let core = edit(&mut site, pillar + 2, "planks");
    assert!(Arc::ptr_eq(&first, &core));
    assert_eq!(core.space, site.space(at));
    let face = edit(&mut site, pillar + ivec3(0, 2, 2), "planks");
    assert!(!Arc::ptr_eq(&first, &face));
    assert_eq!(face.space, site.space(at));
    assert!(face.space.cellar().is_none());
    // The way out of a drafty room does not run through the pillar either.
    site.put(at + IVec3::NEG_X, "air");
    let reads = std::cell::Cell::new(0);
    let layer = |site: &Site, rooms: &mut Rooms| {
        let layer = |pos| {
            reads.set(reads.get() + 1);
            site.layers.get(&pos)
        };
        rooms.inspect(BlockPos(at), &site.blocks, layer).1
    };
    let mut rooms = Rooms::default();
    let leak = layer(&site, &mut rooms);
    assert!(leak.is_some() && reads.take() > 0);
    let core = BlockPos(pillar + 2);
    site.put(core.0, "granite");
    rooms.edit(core.chunk(), [core.local()]);
    assert_eq!(layer(&site, &mut rooms), leak);
    assert_eq!(reads.take(), 0);
}

/// A crop that grows and a door that swings are nothing new to the air of a room.
#[test]
fn some_changes_mean_nothing_to_a_room() {
    let site = Site::new();
    for (one, other, alike) in [
        ("crop-flax-2", "crop-flax-3", true),
        ("crop-flax-2", "air", true),
        ("door-south", "door-open-south", true),
        ("door-south", "door-upper-south", false),
        ("glass", "granite", false),
        ("glass", "ice", false),
        ("snow-layer-3", "air", false),
        ("granite", "planks", false),
    ] {
        let [one, other] = [one, other].map(|it| site.id(it));
        assert_eq!(site.blocks.airs_alike(one, other), alike, "{one:?}");
        assert_eq!(site.blocks.airs_alike(other, one), alike, "{one:?}");
    }
}

/// Water comes in below a wall without letting the warmth out, dry or wet, and a cellar may have
/// a channel as well. A gutter is too thin to fill a hole.
#[test]
fn channels_let_no_air_out() {
    for (code, closed) in [
        ("water-channel", true),
        ("water-channel-wet", true),
        ("sluice-gate-open", true),
        ("gutter", false),
    ] {
        let mut site = Site::house(Site::AT, IVec3::splat(3));
        // From below the open sky through the floor of the room.
        for x in -3..=1 {
            site.put(Site::AT + ivec3(x, -1, 0), code);
            if x < -1 {
                site.put(Site::AT + ivec3(x, 0, 0), "air");
            }
        }
        match site.space(Site::AT) {
            Space::Closed(room) => {
                assert!(closed, "{code}");
                assert_eq!((room.unfit, room.doors), (None, 0), "{code}");
            },
            other => assert!(!closed, "{code}: {other:?}"),
        }
    }
}

/// People hear of a hole only where there is one. A closed hall is just too large.
#[test]
fn halls_are_too_large_and_not_drafty() {
    let at = IVec3::new(-16, 140, -16);
    for size in [ivec3(33, 3, 3), ivec3(33, 1, 1), ivec3(3, 3, 40)] {
        let mut site = Site::house(at, size);
        let leak = |site: &Site| site.draft(at).unwrap().leak;
        assert!(matches!(leak(&site), Leak::Limit(_)), "{size}");
        // A hole on the way out is news again.
        let hole = at + IVec3::Y * size.y;
        site.put(hole, "air");
        let below = BlockPos(hole - IVec3::Y);
        assert_eq!(leak(&site), Leak::Gap((below, Face::Up)));
    }
    // A passage between two parts of a closed hall leads nowhere else.
    let mut site = Site::house(at, ivec3(33, 3, 3));
    site.fill(at + ivec3(11, 0, 0), ivec3(1, 3, 3), "granite");
    site.fill(at + ivec3(11, 0, 1), ivec3(1, 2, 1), "air");
    assert!(matches!(site.draft(at).unwrap().leak, Leak::Limit(_)));
    // A glass roof lets in light, but no air.
    let mut site = Site::house(at, ivec3(33, 3, 3));
    site.put(at + IVec3::Y * 3, "glass");
    assert!(matches!(site.draft(at).unwrap().leak, Leak::Limit(_)));
    // Neither is a shaft that is open at its top.
    let mut site = Site::house(at, ivec3(3, 3, 3));
    site.fill(at + IVec3::Y * 3, ivec3(1, 20, 1), "air");
    for y in 3..23 {
        for side in [IVec3::X, IVec3::Z, -IVec3::X, -IVec3::Z] {
            site.put(at + side + IVec3::Y * y, "granite");
        }
    }
    assert!(matches!(site.draft(at).unwrap().leak, Leak::Gap(_)));
    // The hole in the last wall of the longest cellar is no part of a tunnel.
    let mut site = Site::house(at, ivec3(32, 3, 3));
    let hole = at + ivec3(32, 1, 1);
    site.put(hole, "air");
    assert_eq!(site.leak(at), (hole, Face::East));
    // Nobody is squeezed in a wide doorway, but it leads outside all the same.
    let mut wide = Site::house(at, ivec3(32, 3, 4));
    wide.fill(at + ivec3(32, 0, 1), ivec3(1, 2, 2), "air");
    assert!(matches!(wide.draft(at).unwrap().leak, Leak::Sky(_)));
    assert_eq!(wide.leak(at).0.x, at.x + 32);
    // Eaves over the hole do not close it.
    for eaves in [ivec3(1, 1, 0), ivec3(1, -1, 0)] {
        site.put(hole + eaves, "granite");
        assert!(matches!(site.draft(at).unwrap().leak, Leak::Gap(_)));
    }
}

/// A skylight depends on the shaft above it only, not on all the air over the roof.
#[test]
fn edits_beside_a_sky_shaft_change_nothing() {
    let at = Site::AT;
    let mut site = Site::house(at, IVec3::splat(14));
    site.put(at + ivec3(0, 14, 0), "glass");
    let mut rooms = Rooms::default();
    let first = site.cached(&mut rooms, at);
    let beside = BlockPos(at + ivec3(13, 100, 13));
    rooms.edit(beside.chunk(), [beside.local()]);
    // One batch on all sides of the shaft, and one on all sides of the house.
    for (low, high) in [(260, 280), (161, 190)] {
        let corners = [ivec3(2, low, 2), ivec3(30, high, 30)].map(BlockPos);
        rooms.edit(corners[0].chunk(), corners.map(BlockPos::local));
    }
    assert!(Arc::ptr_eq(&first, &site.cached(&mut rooms, at)));
    let shade = BlockPos(at.with_y(270));
    site.put(shade.0, "granite");
    rooms.edit(shade.chunk(), [beside.local(), shade.local()]);
    let shaded = site.cached(&mut rooms, at);
    assert_eq!(shaded.space, Space::Closed(site.room(at)));
    assert_ne!(shaded.space, first.space);
}

/// Waiting above the world or in front of missing terrain does not search again.
#[test]
fn answers_without_a_layer_last_as_well() {
    let mut site = Site::new();
    let mut rooms = Rooms::default();
    let above = Site::AT.with_y(voxelith_core::WORLD_HEIGHT + 2);
    let missing = BlockPos(Site::AT).chunk();
    let layer = site.layers.remove(&missing).unwrap();
    for start in [above, Site::AT] {
        let first = site.cached(&mut rooms, start);
        assert_eq!(first.space, site.space(start));
        assert!(Arc::ptr_eq(&first, &site.cached(&mut rooms, start)));
    }
    assert_eq!(site.cached(&mut rooms, Site::AT).space, Space::Unknown);
    site.layers.insert(missing, layer);
    rooms.load(missing);
    assert_eq!(
        site.cached(&mut rooms, Site::AT).space,
        site.space(Site::AT)
    );
    // A platform just below the top of the world counts for the air above it.
    let first = site.cached(&mut rooms, above);
    let deck = BlockPos(above - IVec3::Y * 3);
    site.put(deck.0, "granite");
    rooms.edit(deck.chunk(), [deck.local()]);
    assert!(!Arc::ptr_eq(&first, &site.cached(&mut rooms, above)));
}

/// Everybody in a draft learns the way out from their own place, whoever asked before.
#[test]
fn leaks_belong_to_the_cell_that_asks() {
    let at = Site::AT;
    let mut site = Site::house(at, ivec3(5, 3, 5));
    let gap = at + ivec3(2, 1, -1);
    site.put(gap, "air");
    let [outside, inside] = [gap - IVec3::Z * 2, gap + IVec3::Z];
    let mut rooms = Rooms::default();
    let first = site.cached(&mut rooms, outside);
    // The space is the same on both sides, but only one of them has a gap ahead.
    assert!(Arc::ptr_eq(&first, &site.cached(&mut rooms, inside)));
    for start in [outside, inside, gap, outside] {
        site.check(&mut rooms, start);
    }
    assert_eq!(site.leak(outside), (outside + IVec3::Y, Face::Up));
    assert_eq!(site.leak(inside), (gap, Face::North));
}

/// A walk in the open shares the searches, and each cell only looks straight up itself.
#[test]
fn walks_in_the_open_stay_cheap() {
    let site = Site::new();
    let mut rooms = Rooms::default();
    let reads = std::cell::Cell::new(0);
    let layer = |pos: ChunkPos| {
        reads.set(reads.get() + 1);
        site.layers.get(&pos)
    };
    let mut answers: Vec<Arc<Survey>> = Vec::new();
    for x in -24..56 {
        let at = BlockPos(Site::AT.with_x(x));
        let answer = rooms.survey(at, &site.blocks, layer);
        if answers
            .last()
            .is_none_or(|last| !Arc::ptr_eq(last, &answer))
        {
            answers.push(answer);
        }
        reads.set(0);
        let (_, leak) = rooms.inspect(at, &site.blocks, layer);
        assert_eq!(leak, Some(Leak::Sky((at, Face::Up))));
        // A flood would go back and forth between the layers hundreds of times.
        assert!(reads.replace(0) < 100);
        // Standing still costs nothing at all.
        rooms.inspect(at, &site.blocks, layer);
        assert_eq!(reads.get(), 0);
    }
    assert!(answers.len() <= 12, "{} searches", answers.len());
}
