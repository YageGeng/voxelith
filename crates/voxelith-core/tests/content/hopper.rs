//! Hoppers and chutes: their files, the ways through them, and what containers take from them.
use std::collections::HashMap;

use glam::IVec3;
use serde_json::json;
use voxelith_core::{
    BlockPos, BlockRole, ChestSlots, Content, Conveyor, ItemStack, Outlet,
    Stash,
};

use super::Fixtures;

/// Some blocks in empty air, by their cells.
struct Shed {
    content: &'static Content,
    cells: HashMap<IVec3, &'static str>,
}

impl Shed {
    /// Follow the way out of a hopper at this height. Below the ground nobody knows anything.
    fn outlet(&self, height: i32) -> Outlet {
        let blocks = &self.content.blocks;
        Conveyor::outlet(BlockPos(IVec3::Y * height), |pos| {
            let code = self.cells.get(&pos.0).copied().unwrap_or("air");
            let id = blocks.id(&format!("base:{code}"));
            let id = if code == "air" {
                Some(voxelith_core::BlockId::AIR)
            } else {
                id
            };
            blocks.def(id?).filter(|_| pos.0.y > 0)
        })
    }
}

/// A chute leads ahead before it falls open, sixteen of them are the most, and a circle or
/// unknown land leads nowhere.
#[test]
fn ways_lead_on() {
    let mut shed = Shed {
        content: Fixtures::shared(),
        cells: HashMap::new(),
    };
    assert_eq!(shed.outlet(9), Outlet::Nowhere);
    assert_eq!(shed.outlet(1), Outlet::Unknown);
    let at = IVec3::new;
    let into = |x, y, z| Outlet::Into(BlockPos(at(x, y, z)));
    shed.cells.insert(at(0, 8, 0), "granite");
    assert_eq!(shed.outlet(9), Outlet::Nowhere);
    shed.cells.insert(at(0, 8, 0), "millstone");
    assert_eq!(shed.outlet(9), into(0, 8, 0));
    // North is the way of the file itself.
    shed.cells.insert(at(0, 8, 0), "chute");
    assert_eq!(shed.outlet(9), Outlet::Nowhere);
    shed.cells.insert(at(0, 7, 0), "chest");
    assert_eq!(shed.outlet(9), into(0, 7, 0));
    shed.cells.insert(at(0, 8, -1), "hopper");
    assert_eq!(shed.outlet(9), into(0, 8, -1));
    shed.cells.insert(at(0, 8, -1), "chute-south");
    assert_eq!(shed.outlet(9), Outlet::Nowhere);
    shed.cells.insert(at(0, 8, -1), "barrel");
    assert_eq!(shed.outlet(9), into(0, 7, 0));
    // It never leads back up.
    shed.cells.insert(at(0, 7, 0), "chute");
    shed.cells.insert(at(0, 8, -1), "air");
    shed.cells.insert(at(0, 9, -1), "chest");
    assert_eq!(shed.outlet(9), Outlet::Nowhere);
    // Straight down through one chute after the other.
    for (length, goal) in [(16, into(0, 13, 0)), (17, Outlet::Nowhere)] {
        shed.cells.clear();
        for n in 0..length {
            shed.cells.insert(at(0, 29 - n, 0), "chute");
        }
        shed.cells.insert(at(0, 29 - length, 0), "chest");
        assert_eq!(shed.outlet(30), goal, "{length}");
    }
}

/// Everything that stores items by itself opens like a chest, so a hopper meets nothing with
/// rules of its own, neither a fire nor a station.
#[test]
fn every_container_is_a_plain_one() {
    let content = Fixtures::shared();
    let mut found = 0;
    for (id, def) in content.blocks.iter() {
        if def.container.is_some() {
            assert_eq!(content.role(id), BlockRole::Container, "{}", def.code);
            found += 1;
        }
    }
    assert!(found >= 12, "{found}");
}

/// A machine takes material and gives its products, and any other container does both with
/// everything but baskets.
#[test]
fn halves_keep_their_use() {
    let content = Fixtures::shared();
    let store = |code: &str| {
        let id = content.blocks.id(&format!("base:{code}")).expect(code);
        content.stash(id).expect(code)
    };
    let some = |code: &str, count| {
        let item = content.items.id(&format!("base:{code}")).expect(code);
        ItemStack::fresh(item, count, content).unwrap()
    };
    let feed = |into: Stash, slots: &mut ChestSlots, code, count| {
        let left = into.feed(slots, some(code, count), content);
        left.map_or(0, |it| it.count)
    };
    let [stone, chest] = ["millstone", "chest"].map(store);
    let mut slots = ChestSlots::default();
    assert_eq!(feed(stone, &mut slots, "flour", 3), 3);
    assert_eq!(feed(stone, &mut slots, "stone", 3), 3);
    assert_eq!(slots, ChestSlots::default());
    assert_eq!(feed(stone, &mut slots, "grain", 5 * 64), 64);
    assert!(slots.0[..4].iter().all(Option::is_some));
    assert!(slots.0[4..].iter().all(Option::is_none));
    // Only the products come out again.
    let mut below = ChestSlots::default();
    assert!(!stone.pass(&mut slots, (&chest, &mut below), content));
    slots.0[6] = Some(some("flour", 2));
    for left in [true, true, false] {
        let passed = stone.pass(&mut slots, (&chest, &mut below), content);
        assert_eq!(passed, left);
    }
    assert_eq!(below.0[0], Some(some("flour", 2)));
    assert_eq!(slots.0[6], None);
    // It goes onto its own kind before it takes another slot.
    let mut full = ChestSlots::default();
    full.0[5] = Some(some("stone", 63));
    assert_eq!(feed(chest, &mut full, "stone", 2), 0);
    assert_eq!(full.0[5], Some(some("stone", 64)));
    assert_eq!(full.0[0], Some(some("stone", 1)));
    assert_eq!(feed(chest, &mut full, "basket", 1), 1);
    // Two sections alone make no machine: a granary fills up to its last slot, and gives
    // everything away again.
    for (code, item) in [
        ("granary", "grain"),
        ("mineral-bin", "chunk-malachite-poor"),
    ] {
        let bin = store(code);
        assert!(!bin.works, "{code}");
        let mut slots = ChestSlots::default();
        let room = u16::from(bin.layout.slots) * 64;
        let left = feed(bin, &mut slots, item, 2000);
        assert!(left < 2000 && 2000 - left <= room, "{code} {left}");
        let (mut count, mut below) = (0, ChestSlots::default());
        while bin.pass(&mut slots, (&chest, &mut below), content) {
            count += 1;
        }
        assert_eq!(count, 2000 - left, "{code}");
        assert_eq!(slots, ChestSlots::default());
    }
}

/// A hopper needs plain slots and no direction, and a chute a direction and no slots. Neither
/// of them is anything else.
#[test]
fn conveyor_files_are_checked() {
    let slots = json!({"slots": 4});
    for (file, field, value) in [
        ("hopper", "container", json!(null)),
        ("hopper", "container.carried", json!(true)),
        (
            "hopper",
            "container.sections",
            json!(["millable", "milled"]),
        ),
        ("hopper", "state", json!({"facing": true})),
        ("hopper", "water", json!("holds")),
        ("hopper", "craft.duct", json!("gutter")),
        ("hopper", "craft.conveys", json!("chute")),
        ("chute", "container", slots),
        ("chute", "state", json!(null)),
        ("chute", "craft.conveys", json!("hopper")),
        ("chute", "craft.conveys", json!("belt")),
        // Hands already work at these for other reasons.
        ("chute", "craft.barrel", json!(9)),
        ("chute", "craft.anvil", json!(1)),
    ] {
        let path = format!("blocks/{file}");
        let error = Fixtures::shipped_with(&[(&path, field, value)]);
        let error = error.expect_err(field).to_string();
        let craft = error.contains("at craft.");
        assert!(error.contains(&path) && craft, "{field}: {error}");
    }
    let millstone = json!({"conveys": "hopper"});
    let change = [("blocks/crusher", "craft", millstone)];
    let error = Fixtures::shipped_with(&change).expect_err("a machine");
    assert!(error.to_string().contains("craft.conveys"), "{error}");
}

/// Every machine stands on the hopper that empties it, and nothing without a container does.
#[test]
fn hoppers_carry_what_they_empty() {
    let content = Fixtures::shared();
    let id = |code: &str| content.blocks.id(&format!("base:{code}")).unwrap();
    let hopper = id("hopper").into();
    let attachments = content.blocks.attachments();
    let mut machines = 0;
    for (block, def) in content.blocks.iter() {
        if content.stash(block).is_some_and(|it| it.works) {
            let stands = attachments.is_attached(block, hopper, None);
            assert!(stands, "{}", def.code);
            machines += 1;
        }
    }
    assert!(machines > 4, "{machines}");
    for code in ["torch", "crop-flax-2", "door-south", "chute-south"] {
        let def = content.blocks.def(id(code)).unwrap();
        let stands = attachments.is_attached(id(code), hopper, None);
        assert_eq!(stands, def.support.is_none(), "{code}");
    }
}
