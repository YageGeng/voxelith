//! The scaffold: what it is made of, what carries it, and where the next part goes.
use serde_json::json;
use voxelith_core::{BlockId, BlockPos, CellState, Face, GameMode};

use super::Fixtures;

/// Two columns of sticks make four parts that hide neither the light nor the rain.
#[test]
fn scaffolds_are_cheap_and_open() {
    let content = Fixtures::bundled();
    let (s, e) = ("stick", "");
    let four = Some(("scaffold".to_owned(), 4));
    assert_eq!(Fixtures::crafted(&content, [[s, e, s]; 3]), four);
    // The same six sticks in two rows still make a fence, and five of them nothing.
    let fence = Fixtures::crafted(&content, [[s, s, s], [s, s, s], [e, e, e]]);
    assert_eq!(fence, Some(("fence-sticks".to_owned(), 2)));
    let five = [[s, e, s], [s, e, s], [s, e, e]];
    assert_eq!(Fixtures::crafted(&content, five), None);

    let code = "base:scaffold";
    let def = Fixtures::block(&content.blocks, code);
    assert_eq!(def.mining_seconds(None, GameMode::Survival), Some(0.3));
    assert!(Face::ALL.iter().all(|&face| def.passes_light(face)));
    assert!(!Face::ALL.iter().any(|&face| def.seals(face)));
    let id = content.blocks.id(code).unwrap();
    assert!(!content.blocks.stops_rain(id));
    let [drop] = &def.mining.drops[..] else {
        panic!("one drop");
    };
    let stack = drop.roll(&mut fastrand::Rng::with_seed(1), &content);
    let stack = stack.map(|stack| (stack.item, stack.count));
    assert_eq!(stack, content.items.id(code).map(|item| (item, 1)));
}

/// A complete top face or another part carries a scaffold, which carries nothing else.
#[test]
fn scaffolds_stand_on_floors_and_on_each_other() {
    let local = Fixtures::bundled();
    let [blocks, items] = Fixtures::turned(&local);
    let turned = local.reordered(&blocks, &items).unwrap();
    for content in [&local, &turned] {
        let blocks = &content.blocks;
        let id = |code: &str| blocks.id(&format!("base:{code}")).expect(code);
        let on = |block: &str, below: &str| {
            blocks.is_attached(id(block), id(below).into(), None)
        };
        for (below, holds) in [
            ("granite", true),
            ("glass-red", true),
            ("scaffold", true),
            ("slab-planks", false),
            ("fence-sticks", false),
            ("torch", false),
            ("water-fresh", false),
        ] {
            assert_eq!(on("scaffold", below), holds, "{below}");
        }
        let air = BlockId::AIR.into();
        assert!(!blocks.is_attached(id("scaffold"), air, None));
        assert!(!on("torch", "scaffold"));
    }
}

/// The next part goes on top of a column with room above it, and into no other place.
#[test]
fn the_next_part_lands_on_top() {
    let blocks = Fixtures::bundled().blocks;
    let id = |code: &str| blocks.id(&format!("base:{code}")).expect(code);
    let at = |y| BlockPos(glam::IVec3::new(-3, y, 7));
    // Three parts stand on the ground, and something else may be right above them.
    let world = |above: Option<BlockId>| {
        move |pos: BlockPos| {
            let block = match pos.0.y {
                ..10 => id("granite"),
                10..=12 => id("scaffold"),
                13 => above?,
                _ => BlockId::AIR,
            };
            Some(CellState::from(block))
        }
    };
    let scaffold = id("scaffold");
    for (above, lands) in [
        (Some(BlockId::AIR), true),
        (Some(id("snow-layer-1")), true),
        (Some(id("granite")), false),
        (Some(id("torch")), false),
        // Neither the edge of the world nor a missing layer has any room.
        (None, false),
    ] {
        for y in 10..=12 {
            let landing = blocks.landing(scaffold, at(y), world(above));
            assert_eq!(landing, lands.then(|| at(13)), "{above:?} from {y}");
        }
    }
    let free = world(Some(BlockId::AIR));
    // Other cells and other blocks keep their place.
    assert_eq!(blocks.landing(scaffold, at(20), free), Some(at(20)));
    assert_eq!(blocks.landing(id("planks"), at(11), free), Some(at(11)));
}

/// Nobody can climb inside a block without any room.
#[test]
fn climbable_blocks_are_not_solid() {
    let dir = Fixtures::crafting();
    let block = json!({
        "solid": true, "climbable": true, "textures": {"all": "rock"}
    });
    Fixtures::write_block(&dir, "ladder", block);
    Fixtures::rejected(&dir, "blocks/ladder", "climbable", &["solid"]);
}
