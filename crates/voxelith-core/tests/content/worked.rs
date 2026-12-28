//! Blocks that a tool turns into others, and the weapon among the tools.
use std::time::Duration;

use glam::IVec3;
use serde_json::json;
use voxelith_core::{
    BlockId, BlockPos, CellState, Content, Gear, ItemStack, ToolKind,
    WORLD_HEIGHT, WaterUse,
};

use super::Fixtures;

impl Fixtures {
    /// Put a tool to work on a block of the base pack with something above it.
    fn work(
        content: &Content,
        block: &str,
        tool: ToolKind,
        above: impl Into<CellState>,
    ) -> Option<String> {
        let blocks = &content.blocks;
        let block = blocks.id(&format!("base:{block}")).expect(block);
        let into = blocks.worked(block, tool, above.into())?;
        blocks.def(into).map(|def| def.code.clone())
    }
}

/// Only the soils of the design can be tilled and rammed, in any order of the IDs.
#[test]
fn tools_change_the_soils_they_are_made_for() {
    let local = Fixtures::bundled();
    let [blocks, items] = Fixtures::turned(&local);
    let turned = local.reordered(&blocks, &items).unwrap();
    for content in [&local, &turned] {
        for (block, tilled, rammed) in [
            ("soil-poor", Some("poor"), true),
            ("soil-low", Some("low"), true),
            ("soil-medium", Some("medium"), true),
            ("soil-high", Some("high"), true),
            ("soil-poor-grass", Some("poor"), true),
            ("soil-low-grass", Some("low"), true),
            ("soil-medium-grass", Some("medium"), true),
            ("soil-high-grass", Some("high"), true),
            ("farmland-poor", None, true),
            ("farmland-low", None, true),
            ("farmland-medium", None, true),
            ("farmland-high", None, true),
            ("podzol", None, true),
            ("soil-tundra", None, true),
            ("clay-soil", None, false),
            ("clay-soil-grass", None, false),
            ("rammed-earth", None, false),
            ("granite", None, false),
        ] {
            let work =
                |tool| Fixtures::work(content, block, tool, BlockId::AIR);
            let tilled = tilled.map(|kind| format!("base:farmland-{kind}"));
            assert_eq!(work(ToolKind::Hoe), tilled, "{block}");
            let rammed = rammed.then(|| "base:rammed-earth".to_owned());
            assert_eq!(work(ToolKind::Hammer), rammed, "{block}");
            for other in [ToolKind::Shovel, ToolKind::Spear] {
                assert_eq!(work(other), None, "{block}");
            }
        }
    }
    // A server without the farmland still lets a hammer ram the soil.
    let kept = |code: &&String| !code.starts_with("base:farmland");
    let [blocks, items] = [blocks, items]
        .map(|codes| codes.iter().filter(kept).cloned().collect::<Vec<_>>());
    let content = local.reordered(&blocks, &items).unwrap();
    let work = |tool| Fixtures::work(&content, "soil-low", tool, BlockId::AIR);
    assert_eq!(work(ToolKind::Hoe), None);
    assert!(work(ToolKind::Hammer).is_some());
}

/// Whatever needs the old block stays safe, unless it only covers the ground.
#[test]
fn nothing_but_ground_cover_loses_its_soil() {
    let content = Fixtures::bundled();
    let id = |code: &str| content.blocks.id(&format!("base:{code}")).unwrap();
    let work = |tool, above: CellState| {
        Fixtures::work(&content, "soil-low-grass", tool, above).is_some()
    };
    // Both results are full blocks, so only a cutting misses its soil.
    let [cutting, grass, stones, torch] =
        ["strawberry-cutting", "grass-short", "loose-stones", "torch"].map(id);
    for (above, tilled, rammed) in [
        (cutting, true, false),
        (grass, true, true),
        (stones, true, true),
        (torch, true, true),
        (id("chest"), true, true),
    ] {
        assert_eq!(work(ToolKind::Hoe, above.into()), tilled, "{above:?}");
        assert_eq!(work(ToolKind::Hammer, above.into()), rammed, "{above:?}");
    }
    // Every bush, cutting and flower that lives on soil accepts the farmland as well.
    let farmland = id("farmland-high");
    let soil = id("soil-high");
    let dead = content.blocks.def(id("crop-dead")).unwrap();
    let crops = dead.support.clone();
    assert!(crops.is_some());
    for (plant, def) in content.blocks.iter() {
        // Crops are the only ones that insist on the hoe.
        if def.water == WaterUse::Displaces && def.support != crops {
            let on = |ground: BlockId| {
                content.blocks.is_attached(plant, ground.into(), None)
            };
            assert_eq!(on(farmland), on(soil), "{}", def.code);
        }
        if def.regrows().is_some_and(|growth| growth.is_cutting()) {
            assert!(!def.replaceable, "{}", def.code);
        }
    }
}

/// Ground cover that cannot stay falls off, while anything else in its place forbids it.
#[test]
fn ground_cover_may_lose_its_ground() {
    let dir = Fixtures::crafting();
    let plain = json!({"solid": true, "textures": {"all": "rock"}});
    Fixtures::write_block(&dir, "tilled", plain);
    Fixtures::change(
        &dir,
        "blocks/rock",
        "craft.worked",
        json!({"hoe": "tilled"}),
    );
    for replaceable in [true, false] {
        let moss = json!({
            "solid": false,
            "support": {"below": ["test:andesite"]},
            "replaceable": replaceable,
            "textures": {"all": "rock"}
        });
        Fixtures::write_block(&dir, "moss", moss);
        let blocks = Fixtures::load(dir.path()).expect("moss on rock");
        let [rock, moss, tilled] = ["andesite", "moss", "tilled"]
            .map(|code| blocks.id(&format!("test:{code}")).unwrap());
        let worked = blocks.worked(rock, ToolKind::Hoe, moss.into());
        assert_eq!(worked, replaceable.then_some(tilled));
    }
}

/// Mistakes in the file of a block that a tool changes name their field.
#[test]
fn worked_blocks_are_checked() {
    let dir = Fixtures::crafting();
    let plain = json!({"solid": true, "textures": {"all": "rock"}});
    Fixtures::write_block(&dir, "tilled", plain);
    Fixtures::change(
        &dir,
        "blocks/rock",
        "craft.worked",
        json!({"hoe": "tilled"}),
    );
    let blocks = Fixtures::load(dir.path()).expect("worked rock");
    let rock = Fixtures::block(&blocks, "test:andesite");
    assert_eq!(
        *rock.worked(),
        [(ToolKind::Hoe, blocks.id("test:tilled").unwrap())]
    );
    for into in ["missing", "andesite"] {
        Fixtures::change(
            &dir,
            "blocks/rock",
            "craft.worked",
            json!({"hoe": into}),
        );
        Fixtures::rejected(&dir, "blocks/rock", "craft.worked", &[into]);
    }
    Fixtures::change(
        &dir,
        "blocks/rock",
        "craft.worked",
        json!({"rake": "tilled"}),
    );
    Fixtures::rejected(&dir, "blocks/rock", "craft.worked.?", &["rake"]);
    // The contents of a chest and the other half of a door would be lost.
    Fixtures::change(
        &dir,
        "blocks/rock",
        "craft.worked",
        json!({"hoe": "tilled"}),
    );
    for (field, value) in [
        ("container", json!({"slots": 9})),
        ("solid", json!(false)),
        ("support", json!("below")),
        ("shape", json!({"boxes": [[0, 0, 0, 16, 8, 16]]})),
    ] {
        for file in ["rock", "tilled"] {
            let dir = Fixtures::crafting();
            let plain = json!({"solid": true, "textures": {"all": "rock"}});
            Fixtures::write_block(&dir, "tilled", plain);
            let work = json!({"hoe": "tilled"});
            Fixtures::change(&dir, "blocks/rock", "craft.worked", work);
            let file = format!("blocks/{file}");
            Fixtures::change(&dir, &file, field, value.clone());
            Fixtures::rejected(&dir, "blocks/rock", "craft.worked", &["full"]);
        }
    }
}

/// None of the new tools mines anything, and a weapon has to wear down and to hurt.
#[test]
fn weapons_are_tools_that_mine_nothing() {
    let content = Fixtures::bundled();
    let spear = Fixtures::item(&content.items, "base:stone-spear");
    let Some(Gear::Spear(weapon)) = spear.gear() else {
        panic!("no spear");
    };
    assert_eq!((weapon.stab, weapon.thrown), (3., 5.));
    for (_, def) in content.items.iter() {
        let spear = matches!(def.gear(), Some(Gear::Spear(_)));
        assert_eq!(spear, def.code == "base:stone-spear");
    }
    let dir = Fixtures::crafting();
    for tool in ["firestarter", "hoe", "hammer", "spear"] {
        Fixtures::change(&dir, "blocks/rock", "tool", tool);
        Fixtures::rejected(&dir, "blocks/rock", "tool", &["cannot mine"]);
    }
    let dir = Fixtures::crafting();
    let damage = |stab: f32, throw: f32| json!({"stab": stab, "throw": throw});
    let tool =
        |kind| json!({"kind": kind, "tier": 1, "speed": 1, "durability": 5});
    // No other tool could use the numbers, and a spear without them would hurt nobody.
    Fixtures::change(&dir, "items/axe", "weapon", damage(1., 1.));
    Fixtures::rejected(&dir, "items/axe", "weapon", &["a spear"]);
    Fixtures::change(&dir, "items/axe", "tool", tool("spear"));
    Fixtures::load(dir.path()).unwrap();
    for (kind, key) in [
        ("spear", "weapon"),
        ("bow", "bow"),
        ("shield", "shield"),
        ("rod", "angling"),
    ] {
        Fixtures::change(&dir, "items/axe", "weapon", json!(null));
        Fixtures::change(&dir, "items/axe", "tool", tool(kind));
        Fixtures::rejected(&dir, "items/axe", key, &[]);
    }
    Fixtures::change(&dir, "items/axe", "tool", tool("spear"));
    Fixtures::change(&dir, "items/axe", "weapon", damage(0., 1.));
    Fixtures::rejected(&dir, "items/axe", "weapon", &["positive"]);
    Fixtures::change(&dir, "items/axe", "weapon", damage(1., -1.));
    Fixtures::rejected(&dir, "items/axe", "weapon", &["positive"]);
    let stick =
        json!({"code": "axe", "texture": "rock", "weapon": damage(1., 1.)});
    Fixtures::write(&dir, "items/axe", stick);
    Fixtures::rejected(&dir, "items/axe", "weapon", &["a spear"]);
}

/// A longer draw shoots harder, faster and straighter, up to the end of the draw.
#[test]
fn bows_reward_patience() {
    let content = Fixtures::bundled();
    let def = Fixtures::item(&content.items, "base:simple-bow");
    let Some(Gear::Bow { bow, .. }) = def.gear() else {
        panic!("no bow");
    };
    assert!(bow.release(Duration::from_millis(299)).is_none());
    let held = [0.3, 0.8, 1.1].map(Duration::from_secs_f32);
    let shots = held.map(|it| bow.release(it).expect("shot"));
    for pair in shots.windows(2) {
        let [short, long] = pair else { unreachable!() };
        assert!(short.damage < long.damage && short.speed < long.speed);
        assert!(short.spread > long.spread);
    }
    let full = bow.release(bow.draw).expect("shot");
    let more = bow.release(bow.draw * 5).expect("shot");
    assert_eq!(full.damage, bow.damage[1]);
    assert_eq!((full.damage, full.speed), (more.damage, more.speed));
    let arrow = content.items.id("base:arrow").expect("arrow");
    let stick = content.items.id("base:stick").expect("stick");
    assert!(bow.fits(
        &ItemStack::fresh(arrow, 1, &content).unwrap(),
        &content.items
    ));
    assert!(!bow.fits(
        &ItemStack::fresh(stick, 1, &content).unwrap(),
        &content.items
    ));
}

/// The highest block of the world has air above it. Below that, only a loaded layer tells.
#[test]
fn air_lies_above_the_world() {
    let stone = CellState::from(BlockId(7));
    for (y, loaded, above) in [
        (WORLD_HEIGHT - 1, false, Some(BlockId::AIR.into())),
        (WORLD_HEIGHT - 2, true, Some(stone)),
        (WORLD_HEIGHT - 2, false, None),
        (0, false, None),
    ] {
        let pos = BlockPos(IVec3::new(3, y, -5));
        let cell = |at: BlockPos| {
            assert_eq!(at.0, pos.0 + IVec3::Y);
            loaded.then_some(stone)
        };
        assert_eq!(CellState::above(pos, cell), above, "{y} {loaded}");
    }
}
