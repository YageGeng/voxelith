//! Ladders and ropes: what they are made of, what holds them, and where the next part goes.
use glam::IVec3;
use serde_json::json;
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, CellNote, CellState, Chunk, Climb,
    Facing, Ingredient, LocalIndex,
};

use super::Fixtures;

/// Four sticks and a rope make four ladders, and a rope still is what it was before.
#[test]
fn ladders_take_sticks_and_a_rope() {
    let content = Fixtures::bundled();
    let (s, r, e) = ("stick", "rope", "");
    let four = Some(("ladder".to_owned(), 4));
    let rows = [[s, e, s], [s, r, s], [e, e, e]];
    assert_eq!(Fixtures::crafted(&content, rows), four);
    let rope = Fixtures::item(&content.items, "base:rope");
    // It hangs as a block that nobody can hold, and lasts as long as before.
    assert_eq!(rope.placed(), content.blocks.id("base:rope-hanging"));
    assert_eq!((rope.block, rope.durability()), (None, Some(60)));
    assert_eq!(rope.max_stack, 16);
    let id = content.items.id("base:rope").unwrap();
    for code in ["base:rope-hanging", "base:rope-hanging-east"] {
        let drops = &Fixtures::block(&content.blocks, code).mining.drops;
        assert_eq!(drops.len(), 1, "{code}");
        assert_eq!((drops[0].item, drops[0].count.clone()), (id, 1..=1));
    }
    let made = content.recipes.all().iter();
    let made = made.filter(|it| it.output.0 == id).count();
    assert_eq!(made, 2);
    let rope = Ingredient::Item(id);
    let uses = content.recipes.all().iter();
    let uses = uses.filter(|it| it.shape.inputs().any(|it| it.item == rope));
    // The others are horse tack, bellows, the sails of a windmill, barrels and buckets.
    assert_eq!(uses.count(), 6);
}

/// A complete solid side holds a ladder, and only on the side that it faces. A rope needs
/// that or something above it.
#[test]
fn walls_and_ceilings_hold() {
    let local = Fixtures::bundled();
    let [blocks, items] = Fixtures::turned(&local);
    let turned = local.reordered(&blocks, &items).unwrap();
    for content in [&local, &turned] {
        let blocks = &content.blocks;
        let id = |code: &str| blocks.id(&format!("base:{code}")).expect(code);
        let look = |code, side| blocks.faced(id(code), side).unwrap();
        for (behind, holds) in [
            ("granite", [true; 4]),
            ("glass-red", [true; 4]),
            ("slab-planks", [false; 4]),
            ("fence-planks", [false; 4]),
            ("water-fresh", [false; 4]),
            ("ladder", [false; 4]),
            // Its panel fills the south of its cell, and that of the open one the west.
            ("door", [true, false, false, false]),
            ("door-open", [false, true, false, false]),
        ] {
            let found = Facing::ALL.map(|side| {
                let ladder = blocks.leans(look("ladder", side), id(behind));
                let rope = look("rope-hanging", side);
                assert_eq!(blocks.leans(rope, id(behind)), ladder);
                ladder
            });
            assert_eq!(found, holds, "{behind}");
            // Neither the ground nor a ceiling holds a ladder.
            let above = Some(id(behind));
            let below = id(behind).into();
            assert!(!blocks.is_attached(id("ladder"), below, above));
        }
        // Whatever does not lean on anything asks for no wall.
        assert!(!blocks.leans(id("torch"), id("granite")));
        assert!(!blocks.leans(id("ladder"), BlockId::AIR));
        let air = BlockId::AIR.into();
        for (above, holds) in [
            ("granite", true),
            // One rope that faces another way is as good as any.
            ("rope-hanging", true),
            ("rope-hanging-west", true),
            ("vine", false),
            ("ladder", false),
        ] {
            let rope = id("rope-hanging-east");
            let hangs = blocks.is_attached(rope, air, Some(id(above)));
            assert_eq!(hangs, holds, "{above}");
        }
        assert!(!blocks.is_attached(id("vine"), air, Some(id("ladder"))));
    }
}

/// Ladders and ropes carry who is right in front of them, in water too.
#[test]
fn ladders_and_ropes_can_be_climbed() {
    let blocks = Fixtures::bundled().blocks;
    let id = |code: &str| blocks.id(&format!("base:{code}")).expect(code);
    let climb = |code: &str| blocks.climb(id(code).into());
    assert_eq!(climb("scaffold"), Some(Climb::Frame));
    assert_eq!(climb("ladder-south"), Some(Climb::Line));
    assert_eq!(climb("rope-hanging"), Some(Climb::Line));
    assert_eq!(climb("vine"), None);
    let water = id("water-fresh");
    for code in ["ladder", "rope-hanging"] {
        let wet = blocks.placed(water.into(), id(code)).expect(code);
        assert_eq!((wet.block, wet.inner), (water, Some(id(code))));
        assert_eq!(blocks.climb(wet), Some(Climb::Line), "{code}");
    }
}

/// The next rope goes below the last one that hangs there, unless something is in the way or
/// the whole would get too long.
#[test]
fn the_next_rope_goes_to_the_end() {
    const TOP: i32 = 90;
    let blocks = Fixtures::bundled().blocks;
    let id = |code: &str| blocks.id(&format!("base:{code}")).expect(code);
    let at = |y| BlockPos(IVec3::new(-3, y, 7));
    let (rope, water) = (id("rope-hanging"), id("water-fresh"));
    let most = BlockRegistry::LONGEST_ROPE as i32;
    // So many parts hang from the ceiling, facing east, with something below them.
    let world = |parts: i32, below: Option<BlockId>| {
        move |pos: BlockPos| {
            let end = TOP - parts;
            Some(CellState::from(match pos.0.y {
                y if y > TOP => id("granite"),
                y if y > end => id("rope-hanging-east"),
                y if y == end => below?,
                _ => BlockId::AIR,
            }))
        }
    };
    for (parts, below, lands) in [
        (3, Some(BlockId::AIR), true),
        (3, Some(water), true),
        (3, Some(id("grass-short")), true),
        (3, Some(id("granite")), false),
        (3, Some(id("torch")), false),
        // Neither the edge of the world nor a missing layer has any room.
        (3, None, false),
        (most - 1, Some(BlockId::AIR), true),
        (most, Some(BlockId::AIR), false),
    ] {
        for y in [TOP, TOP - 1, TOP - parts + 1] {
            let landing = blocks.landing(rope, at(y), world(parts, below));
            let end = lands.then(|| at(TOP - parts));
            assert_eq!(landing, end, "{parts} and {below:?} from {y}");
        }
    }
    // A click on the wall below is no way around the limit, and neither is a rope that
    // joins two others.
    let free = |parts| world(parts, Some(BlockId::AIR));
    assert_eq!(blocks.landing(rope, at(TOP - most), free(most)), None);
    let joined = |pos: BlockPos| {
        let gap = pos.0.y == TOP - 20;
        let rope = (TOP - 40..=TOP).contains(&pos.0.y) && !gap;
        Some(CellState::from(if rope {
            id("rope-hanging")
        } else {
            BlockId::AIR
        }))
    };
    assert_eq!(blocks.landing(rope, at(TOP - 20), joined), None);
    // Other cells and other blocks keep their place.
    let away = at(TOP - 9);
    assert_eq!(blocks.landing(rope, away, free(3)), Some(away));
    assert_eq!(
        blocks.landing(id("ladder"), at(TOP), free(3)),
        Some(at(TOP))
    );
    // It goes on under water.
    let wet = |pos: BlockPos| {
        let rope = CellState {
            block: water,
            inner: Some(id("rope-hanging")),
        };
        Some(if pos.0.y > 80 { rope } else { water.into() })
    };
    let short = |pos: BlockPos| {
        if pos.0.y > 84 {
            Some(BlockId::AIR.into())
        } else {
            wet(pos)
        }
    };
    assert_eq!(blocks.landing(rope, at(84), short), Some(at(80)));
}

/// Only a block that turns has a wall behind it.
#[test]
fn a_wall_needs_a_facing() {
    for support in ["wall", "hang"] {
        let dir = Fixtures::crafting();
        let block = json!({
            "solid": false, "support": support, "textures": {"all": "rock"}
        });
        Fixtures::write_block(&dir, "ladder", block);
        Fixtures::rejected(&dir, "blocks/ladder", "support", &["facing"]);
    }
}

/// The disk keeps how worn a part of a rope is, for as long as one hangs there. No rope is
/// left without any use.
#[test]
fn worn_ropes_survive_the_disk() {
    let content = Fixtures::bundled();
    let rope = content.blocks.id("base:rope-hanging-east").unwrap();
    let water = content.blocks.id("base:water-fresh").unwrap();
    let wet = CellState {
        block: water,
        inner: Some(rope),
    };
    let [dry, sunk, gone] = [1, 2, 3].map(LocalIndex);
    let load = |ropes: &[(LocalIndex, u16)]| {
        let mut chunk = Chunk::uniform(BlockId::AIR);
        chunk.set_edited(dry, rope);
        chunk.set_edited(sunk, wet);
        let notes = ropes.iter().map(|&(at, left)| (at, CellNote::Rope(left)));
        chunk.notes.extend(notes);
        let bytes = chunk.to_saved_bytes(&content);
        Chunk::from_saved_bytes(&bytes, &content)
    };
    let worn = [(dry, 5), (sunk, 1)];
    let chunk = load(&[worn[0], worn[1], (gone, 9)]).unwrap();
    let notes = |worn: &[(LocalIndex, u16)]| {
        let notes = worn.iter().map(|&(at, left)| (at, CellNote::Rope(left)));
        notes.collect::<std::collections::BTreeMap<_, _>>()
    };
    assert_eq!(chunk.notes, notes(&worn));
    load(&[(dry, 0)]).unwrap_err();
    // Another block in its place forgets it, but frozen water does not.
    let mut chunk = chunk;
    let ice = content.blocks.id("base:lake-ice").unwrap();
    chunk.set_edited(sunk, CellState { block: ice, ..wet });
    chunk.set_edited(dry, BlockId::AIR);
    assert_eq!(chunk.notes, notes(&[worn[1]]));
}
