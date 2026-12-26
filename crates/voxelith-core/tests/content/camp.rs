//! The shipped blocks of a lasting camp: doors, fences, building materials and the bed.
use voxelith_core::{
    BlockId, Content, Face, Facing, Furniture, GameMode, Inventory, ItemStack,
};

use super::Fixtures;

impl Fixtures {
    /// Lay the named items out in the crafting grid and read what they make.
    pub(super) fn crafted(
        content: &Content,
        rows: [[&str; 3]; 3],
    ) -> Option<(String, u16)> {
        let mut inventory = Inventory::default();
        for (cell, code) in
            inventory.craft.iter_mut().zip(rows.into_iter().flatten())
        {
            if !code.is_empty() {
                let item = content.items.id(&format!("base:{code}"));
                *cell = ItemStack::fresh(item.expect(code), 1, content);
            }
        }
        let stack = inventory.craft_output(content)?;
        let code = &content.items.def(stack.item)?.code;
        Some((code.replace("base:", ""), stack.count))
    }
}

/// Every recipe of the camp works with mixed woods, soils and clays.
#[test]
fn camp_recipes_craft() {
    let content = Fixtures::bundled();
    let [p, q, s, g, e] = ["planks", "planks-birch", "stick", "dry-grass", ""];
    let [soil, tundra, turf] = ["soil-low", "soil-tundra", "soil-high-grass"];
    let shovel = "stone-shovel";
    for (rows, output) in [
        ([[p, q, e], [q, q, e], [p, p, e]], Some(("door", 1))),
        ([[s, s, s], [s, s, s], [e, e, e]], Some(("fence-sticks", 2))),
        ([[e, e, e], [p, s, q], [q, s, p]], Some(("fence-planks", 3))),
        ([[s, p, s], [s, q, s], [e, e, e]], Some(("fence-gate", 1))),
        ([[g, g, e], [g, g, e], [e, e, e]], Some(("thatch", 2))),
        ([[g, g, g]; 3], Some(("straw-bale", 1))),
        (
            [[e, e, e], [e, "straw-bale", e], [e, e, e]],
            Some(("dry-grass", 9)),
        ),
        (
            [[soil, tundra, e], [turf, "podzol", e], [e, e, shovel]],
            Some(("rammed-earth", 2)),
        ),
        // Mud is no soil, and the earth needs its shovel.
        ([[soil, "mud", e], [soil, soil, e], [e, e, shovel]], None),
        ([[soil, soil, e], [soil, soil, e], [e, e, e]], None),
        (
            [[soil, g, e], [g, turf, e], [e, e, e]],
            Some(("mud-bricks", 2)),
        ),
        (
            [[s, s, e], [s, s, e], ["clay", "mud", e]],
            Some(("wattle-and-daub", 4)),
        ),
        ([[g, g, g], [p, q, p], [e, e, e]], Some(("hay-bed", 1))),
        ([[e, p, e], [e, q, e], [e, s, e]], Some(("sign", 2))),
        ([[e, s, e], [e, p, e], [e, q, e]], None),
    ] {
        let made = Fixtures::crafted(&content, rows);
        let output = output.map(|(code, count)| (code.to_owned(), count));
        assert_eq!(made, output, "{rows:?}");
    }
}

/// Walls come down by hand in the given time and leave themselves behind.
#[test]
fn building_materials_are_cheap_cubes() {
    let content = Fixtures::bundled();
    for (code, seconds, fuel, insulation) in [
        ("thatch", 0.5, Some(0.25), 0.7),
        ("straw-bale", 0.6, Some(0.75), 0.9),
        ("rammed-earth", 1.5, None, 0.4),
        ("mud-bricks", 2., None, 0.5),
        ("wattle-and-daub", 1.2, None, 0.4),
    ] {
        let code = format!("base:{code}");
        let def = Fixtures::block(&content.blocks, &code);
        assert!(def.solid && def.shape.is_full(), "{code}");
        assert_eq!(def.support, None, "{code}");
        assert_eq!(def.insulation, insulation, "{code}");
        let time = def.mining_seconds(None, GameMode::Survival);
        assert_eq!(time, Some(seconds), "{code}");
        let item = content.items.id(&code).unwrap();
        assert_eq!(content.items.def(item).unwrap().fuel_hours, fuel, "{code}");
        let [drop] = &def.mining.drops[..] else {
            panic!("{code} drops one thing");
        };
        let stack = drop.roll(&mut fastrand::Rng::with_seed(1), &content);
        assert_eq!(stack.map(|s| (s.item, s.count)), Some((item, 1)), "{code}");
    }
}

/// Doors, gates and beds have the shapes that the art was drawn for, and one item each.
#[test]
fn camp_blocks_open_and_pair_up() {
    let content = Fixtures::bundled();
    let blocks = &content.blocks;
    let id = |code: &str| blocks.id(&format!("base:{code}")).expect(code);
    let def = |id: BlockId| blocks.def(id).unwrap();
    let door = def(id("door"));
    assert_eq!(door.shape.boxes()[0].min, [0, 0, 13]);
    assert_eq!(door.shape.covered_faces(), 1 << Face::South as u8);
    let open = def(id("door-open"));
    assert_eq!(open.shape.boxes()[0].max, [3, 16, 16]);
    assert_eq!(open.shape.covered_faces(), 1 << Face::West as u8);
    for (closed, opened, stops_rain) in [
        ("door", "door-open", true),
        ("door-upper", "door-open-upper", true),
        ("fence-gate", "fence-gate-open", false),
    ] {
        let [closed, opened] = [closed, opened].map(id);
        for facing in Facing::ALL {
            let [closed, opened] = [closed, opened]
                .map(|block| blocks.faced(block, facing).unwrap());
            assert_eq!(def(closed).toggles(), Some(opened));
            assert_eq!(def(opened).toggles(), Some(closed));
            assert_eq!(blocks.stops_rain(closed), stops_rain);
            assert!(!blocks.stops_rain(opened));
        }
    }
    let [foot, head] = ["hay-bed", "hay-bed-head"].map(id);
    for facing in Facing::ALL {
        let foot = blocks.faced(foot, facing).unwrap();
        let head = blocks.faced(head, facing).unwrap();
        assert_eq!(def(foot).half(facing.into()), Some(head));
        for half in [foot, head] {
            assert_eq!(def(half).furniture(), Some(Furniture::Bed));
        }
    }
    let camp = ["door", "fence", "hay-bed"];
    let shown: Vec<_> = content
        .items
        .iter()
        .filter_map(|(_, item)| item.code.strip_prefix("base:"))
        .filter(|code| camp.iter().any(|name| code.starts_with(name)))
        .collect();
    assert_eq!(
        shown,
        [
            "door",
            "fence-gate",
            "fence-planks",
            "fence-sticks",
            "hay-bed"
        ]
    );
    // The playlog notes the day of the first door.
    let item = content.items.id("base:door").unwrap();
    let milestone = content.items.tag("milestone").unwrap();
    assert!(content.items.def(item).unwrap().tags.contains(&milestone));
}
