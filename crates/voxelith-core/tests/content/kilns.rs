//! The pit kiln: its file, its rules and what a save keeps of it.
use std::path::Path;

use glam::IVec3;
use serde_json::{Value, json};
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, BlockSupport, CellState, Chunk, Coals,
    Content, DropEntry, FireContent, FireState, Ingredient, ItemStack, Kiln,
    KilnAction, KilnStage, KilnStep, Lighter, LocalIndex, Translations,
};

use super::Fixtures;

impl Fixtures {
    /// Add a kiln with two stages and a fired pot to the pack of clay.
    fn kiln() -> tempfile::TempDir {
        let dir = Self::pottery();
        Self::change(&dir, "blocks/pot", "craft.fires_into", "fired");
        let rock = json!({"all": "rock"});
        let fired = json!({"solid": true, "textures": rock});
        Self::write_block(&dir, "fired", fired);
        for code in ["straw", "wood", "lit"] {
            let stage =
                json!({"solid": true, "no_item": true, "textures": rock});
            Self::write_block(&dir, code, stage);
        }
        for (code, max_stack) in [("oak", 64), ("pine", 16)] {
            let log = json!({"code": code, "texture": "rock",
                             "tags": ["logs"], "max_stack": max_stack});
            Self::write(&dir, &format!("items/{code}"), log);
        }
        Self::write(&dir, "kilns/pit", Self::pit());
        dir
    }

    /// The fields of a valid kiln.
    fn pit() -> Value {
        json!({
            "stages": [
                {"block": "straw", "item": "clay", "count": 2},
                {"block": "wood", "tag": "logs", "count": 3},
            ],
            "lit": "lit",
            "hours": 4,
        })
    }

    /// Take an unworn stack of one item.
    fn stack(content: &Content, code: &str, count: u16) -> ItemStack {
        let item = content.items.id(code).expect(code);
        ItemStack::fresh(item, count, content).expect("registered item")
    }
}

/// Each mistake in the file of the kiln names its field, and no pack needs one.
#[test]
fn kiln_files_are_checked() {
    let dir = Fixtures::kiln();
    // Replace some fields of one stage.
    let stage = |index: usize, change: Value| {
        let mut stages = Fixtures::pit()["stages"].take();
        for (key, value) in change.as_object().unwrap() {
            stages[index][key] = value.clone();
        }
        ("stages", stages)
    };
    let lit = |name: &str| ("lit", json!(name));
    let hours = |hours: Value| ("hours", hours);
    for ((field, value), expected) in [
        (("stages", json!([])), "stages"),
        (stage(0, json!({"item": null})), "stages[0]"),
        (stage(1, json!({"item": "clay"})), "stages[1]"),
        // Nothing would remember which log it was, once more comes on top.
        (stage(0, json!({"item": null, "tag": "logs"})), "stages[0]"),
        (stage(0, json!({"item": "nothing"})), "stages[0]"),
        (stage(1, json!({"tag": "nothing"})), "stages[1].tag"),
        (stage(0, json!({"count": 0})), "stages[0].count"),
        (stage(0, json!({"count": 65})), "stages[0].count"),
        // The pine comes in smaller stacks than the oak.
        (stage(1, json!({"count": 17})), "stages[1].count"),
        (stage(0, json!({"block": "nothing"})), "stages[0].block"),
        // Anybody could place a stage that has an item.
        (stage(0, json!({"block": "andesite"})), "stages[0].block"),
        (stage(1, json!({"block": "straw"})), "stages[1].block"),
        (stage(1, json!({"smoke": true})), "stages[1].smoke"),
        (lit("wood"), "lit"),
        (lit("fired"), "lit"),
        (lit("nothing"), "lit"),
        (hours(json!(0)), "hours"),
        (hours(json!(-1)), "hours"),
        (hours(json!(1e100)), "hours"),
        (("smoke", json!(true)), "smoke"),
    ] {
        Fixtures::write(&dir, "kilns/pit", Fixtures::pit());
        Fixtures::change(&dir, "kilns/pit", field, value);
        Fixtures::rejected(&dir, "kilns/pit", expected, &[]);
    }
    // A used tool or old food must not come back as a new one.
    let tool = json!({"kind": "knife", "tier": 1, "speed": 1, "durability": 9});
    let food = json!({"satiety": 1, "category": "fruit", "fresh_hours": 1,
                      "rot_hours": 1, "rots_into": "oak"});
    for (kind, value) in [("tool", tool), ("food", food)] {
        let dir = Fixtures::kiln();
        Fixtures::change(&dir, "items/clay", "max_stack", 1);
        Fixtures::change(&dir, "items/clay", kind, value);
        let clay = json!({"item": "clay", "tag": null, "count": 1});
        for (index, other) in [(0, 1), (1, 0)] {
            let mut stages = stage(index, clay.clone()).1;
            stages[other]["item"] = json!("pine");
            stages[other]["tag"] = Value::Null;
            Fixtures::change(&dir, "kilns/pit", "stages", stages);
            if index == 0 {
                let words = ["only the last stage"];
                Fixtures::rejected(&dir, "kilns/pit", "stages[0]", &words);
            } else {
                assert!(Content::load(dir.path()).unwrap().kiln.is_some());
            }
        }
    }
    // Any item could bring a stage into the world, not only one of its own.
    Fixtures::write(&dir, "kilns/pit", Fixtures::pit());
    Fixtures::change(&dir, "items/oak", "places", "straw");
    Fixtures::rejected(&dir, "kilns/pit", "stages[0].block", &["item"]);
    Fixtures::change(&dir, "items/oak", "places", Value::Null);
    // Soil would claim the place of the raw piece for a plant.
    for (block, field) in [
        ("blocks/straw", "stages[0].block"),
        ("blocks/wood", "stages[1].block"),
        ("blocks/lit", "lit"),
    ] {
        let dir = Fixtures::kiln();
        Fixtures::change(&dir, block, "craft.soil", 5);
        Fixtures::rejected(&dir, "kilns/pit", field, &["soil"]);
    }
    // The largest count that every log allows, and a time that is no whole number.
    let (field, value) = stage(1, json!({"count": 16}));
    Fixtures::write(&dir, "kilns/pit", Fixtures::pit());
    Fixtures::change(&dir, "kilns/pit", field, value);
    Fixtures::change(&dir, "kilns/pit", "hours", 0.5);
    let kiln = Content::load(dir.path()).unwrap().kiln.expect("one kiln");
    assert_eq!((kiln.stages[1].count, kiln.hours), (16, 0.5));
    Fixtures::write(&dir, "kilns/second", Fixtures::pit());
    Fixtures::rejected(&dir, "kilns/second", ".", &["only one"]);
    std::fs::remove_dir_all(dir.path().join("test/kilns")).unwrap();
    assert_eq!(Content::load(dir.path()).unwrap().kiln, None);
    Fixtures::change(&dir, "blocks/pot", "craft.fires_into", "nothing");
    Fixtures::rejected(&dir, "blocks/pot", "craft.fires_into", &["nothing"]);
}

/// The kiln follows the server's order and disappears together with any of its parts.
#[test]
fn kiln_follows_negotiated_ids() {
    let dir = Fixtures::kiln();
    let local = Content::load(dir.path()).unwrap();
    let [blocks, items] = Fixtures::turned(&local);
    let other = local.reordered(&blocks, &items).unwrap();
    assert_ne!(local.kiln, other.kiln);
    for content in [&local, &other] {
        let block = |code: &str| content.blocks.id(code).unwrap();
        let kiln = content.kiln.as_ref().expect("complete kiln");
        let [straw, wood] = kiln.stages[..] else {
            panic!("two stages");
        };
        let clay = content.items.id("test:clay").unwrap();
        let expected = KilnStage {
            block: block("test:straw"),
            item: Ingredient::Item(clay),
            count: 2,
        };
        assert_eq!(straw, expected);
        assert_eq!((wood.block, wood.count), (block("test:wood"), 3));
        assert_eq!((kiln.lit, kiln.hours), (block("test:lit"), 4.));
        let Ingredient::Tag(logs) = wood.item else {
            panic!("any log");
        };
        for (code, fits) in [
            ("test:oak", true),
            ("test:pine", true),
            ("test:clay", false),
        ] {
            let item = Fixtures::item(&content.items, code);
            assert_eq!(item.tags.contains(&logs), fits, "{code}");
        }
        let raw = Fixtures::block(&content.blocks, "test:pot");
        let raw = raw.craft.as_ref().unwrap();
        assert_eq!(raw.fires_into, Some(block("test:fired")));
    }
    let without = |missing: &str| {
        let [blocks, items] = [&blocks, &items].map(|codes| {
            let known = codes.iter().filter(|code| *code != missing);
            known.cloned().collect::<Vec<_>>()
        });
        local.reordered(&blocks, &items).unwrap()
    };
    for code in ["test:straw", "test:wood", "test:lit", "test:clay"] {
        assert_eq!(without(code).kiln, None, "{code}");
    }
    // Without the fired pot nothing can start, although the kiln itself is complete.
    let content = without("test:fired");
    let raw = Fixtures::block(&content.blocks, "test:pot");
    let raw = raw.craft.as_ref().unwrap();
    assert!(content.kiln.is_some() && raw.fires_into.is_none());
}

/// Only something that can be fired fits into a kiln, and only a kiln stands as a whole.
#[test]
fn kilns_hold_raw_pieces_only() {
    let content = Fixtures::bundled();
    let blocks = &content.blocks;
    let kilns = ["kiln-grass", "kiln-sticks", "kiln-logs", "kiln-lit"];
    for outer in kilns {
        for (inner, fits) in [
            ("storage-vessel-raw", true),
            ("flowerpot-raw", true),
            ("storage-vessel", false),
            // It takes more heat than a pit has.
            ("glass-batch", false),
            ("clay-lump", false),
            ("grass-short", false),
            ("kiln-grass", false),
            ("cobblestone", false),
        ] {
            let [outer, inner] =
                [outer, inner].map(|code| format!("base:{code}"));
            let cell = Fixtures::cell(&content, &outer, Some(&inner));
            assert_eq!(blocks.encloses(cell), fits, "{inner} in {outer}");
            assert_eq!(blocks.standing(cell), cell.block);
            assert_eq!(blocks.target(cell), cell.block);
        }
    }
    let raw = "base:flowerpot-raw";
    for outer in ["base:cobblestone", "base:snow", "base:snow-layer-4"] {
        let cell = Fixtures::cell(&content, outer, Some(raw));
        assert!(!blocks.encloses(cell));
    }
    // Everything else still hangs on the thing inside.
    let grass = Fixtures::cell(&content, "base:snow", Some("base:grass-short"));
    assert_eq!(Some(blocks.standing(grass)), grass.inner);
    let raw = blocks.id(raw).unwrap();
    assert_eq!(blocks.standing(raw.into()), raw);
}

/// The first cover needs a floor and four walls, and nobody looks at them again later.
#[test]
fn firing_starts_in_a_pit() {
    let content = Fixtures::bundled();
    let kiln = content.kiln.as_ref().unwrap();
    let id = |code: &str| content.blocks.id(&format!("base:{code}")).unwrap();
    let pos = BlockPos(IVec3::new(-33, 160, 31));
    // Put one cell into soil that is open to the top, with something else on one side.
    let step = |cell: CellState, side: IVec3, wall: Option<BlockId>| {
        kiln.step(pos, &content.blocks, |at| match at.0 - pos.0 {
            IVec3::ZERO => Some(cell),
            offset if offset == side => Some(wall?.into()),
            IVec3::Y => Some(BlockId::AIR.into()),
            offset if offset.length_squared() == 1 => {
                Some(id("soil-medium").into())
            },
            offset => panic!("looked at {offset}"),
        })
    };
    let [grass, sticks, logs] = kiln.stages[..] else {
        panic!("three stages");
    };
    let raw = CellState::from(id("storage-vessel-raw"));
    let sides = [IVec3::NEG_Y, IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];
    for side in sides {
        for wall in ["cobblestone", "sand", "log-oak", "glass-red"] {
            let step = step(raw, side, Some(id(wall)));
            assert_eq!(step, Some(KilnStep::Cover(grass)), "{wall} {side}");
        }
        for wall in [
            "slab-planks",
            "chest",
            "water-fresh",
            "grass-short",
            "storage-vessel-raw",
            "kiln-logs",
        ] {
            let step = step(raw, side, Some(id(wall)));
            assert_eq!(step, Some(KilnStep::Pit), "{wall} {side}");
        }
        // Neither air nor a chunk that is still missing holds the heat.
        for wall in [Some(BlockId::AIR), None] {
            assert_eq!(step(raw, side, wall), Some(KilnStep::Pit));
        }
        for (outer, next) in [
            ("kiln-grass", KilnStep::Cover(sticks)),
            ("kiln-sticks", KilnStep::Cover(logs)),
            ("kiln-logs", KilnStep::Fire),
            ("kiln-lit", KilnStep::Wait),
        ] {
            let cell = CellState {
                block: id(outer),
                inner: Some(raw.block),
            };
            assert_eq!(step(cell, side, None), Some(next), "{outer}");
        }
    }
    for code in ["storage-vessel", "clay-lump", "fire-pit", "cobblestone"] {
        assert_eq!(step(id(code).into(), IVec3::Y, None), None, "{code}");
    }
    assert_eq!(kiln.step(pos, &content.blocks, |_| None), None);
}

/// Every step takes its own material from one stack, and only the last one takes fire.
#[test]
fn the_held_stack_decides_the_click() {
    let content = Fixtures::bundled();
    let fires = FireContent::try_from(&content).unwrap();
    let kiln = content.kiln.as_ref().unwrap();
    let [grass, sticks, logs] =
        [0, 1, 2].map(|index| KilnStep::Cover(kiln.stages[index]));
    let stack = |code: &str, count| {
        Fixtures::stack(&content, &format!("base:{code}"), count)
    };
    let drill = stack("bow-drill", 1);
    let worn = ItemStack {
        durability: Some(0),
        ..drill
    };
    let covers = |index: usize| Some(KilnAction::Cover(kiln.stages[index]));
    let few = Some(KilnAction::TooFew);
    let lights = |lighter| Some(KilnAction::Light(lighter));
    for (step, held, expected) in [
        (grass, stack("dry-grass", 8), covers(0)),
        (grass, stack("dry-grass", 64), covers(0)),
        (grass, stack("dry-grass", 7), few),
        (grass, stack("stick", 8), None),
        (grass, stack("log-oak", 4), None),
        (grass, stack("torch", 1), None),
        (grass, drill, None),
        (sticks, stack("stick", 8), covers(1)),
        (sticks, stack("stick", 1), few),
        (sticks, stack("dry-grass", 8), None),
        (logs, stack("log-oak", 4), covers(2)),
        (logs, stack("log-mangrove", 4), covers(2)),
        (logs, stack("log-birch", 3), few),
        (logs, stack("planks", 4), None),
        (logs, stack("torch", 1), None),
        (KilnStep::Fire, stack("torch", 1), lights(Lighter::Torch)),
        (KilnStep::Fire, drill, lights(Lighter::Drill(drill))),
        (KilnStep::Fire, worn, None),
        (KilnStep::Fire, stack("stone-axe", 1), None),
        (KilnStep::Fire, stack("torch-out", 1), None),
        (KilnStep::Fire, stack("log-oak", 4), None),
        (KilnStep::Pit, stack("dry-grass", 8), None),
        (KilnStep::Pit, stack("torch", 1), None),
        (KilnStep::Wait, stack("torch", 1), None),
        (KilnStep::Wait, drill, None),
    ] {
        let action = step.choose(Some(&held), &fires, &content.items);
        assert_eq!(action, expected, "{held:?} for {step:?}");
    }
    let none = ItemStack {
        count: 0,
        ..stack("torch", 1)
    };
    for step in [grass, KilnStep::Fire] {
        for held in [None, Some(&none)] {
            assert_eq!(step.choose(held, &fires, &content.items), None);
        }
    }
}

/// A kiln gives its materials back until the first fire has taken them.
#[test]
fn kilns_return_what_has_not_burnt() {
    let content = Fixtures::bundled();
    let kiln = content.kiln.as_ref().unwrap();
    let stack = |code: &str, count| Fixtures::stack(&content, code, count);
    let grass = stack("base:dry-grass", 8);
    let sticks = stack("base:stick", 8);
    let birch = stack("base:log-birch", 4);
    let fire = |logs| {
        Some(FireState::Kiln {
            hours_left: 8.,
            logs,
        })
    };
    let raw = "base:storage-vessel-raw";
    for (outer, fire, expected) in [
        ("base:kiln-grass", None, vec![grass]),
        ("base:kiln-sticks", None, vec![grass, sticks]),
        (
            "base:kiln-logs",
            fire(Some(birch)),
            vec![grass, sticks, birch],
        ),
        // Rain has put this one out, so the materials are burnt all the same.
        ("base:kiln-logs", fire(None), vec![]),
        ("base:kiln-lit", fire(None), vec![]),
    ] {
        let cell = Fixtures::cell(&content, outer, Some(raw));
        let materials = kiln.materials(cell, fire.as_ref(), &content);
        assert_eq!(materials, expected, "{outer}");
    }
    let raw = content.blocks.id(raw).unwrap();
    assert_eq!(kiln.materials(raw.into(), None, &content), []);
}

/// Pin the shipped kiln: its materials, its time and what comes out of it.
#[test]
fn shipped_kiln_is_complete() {
    let content = Fixtures::bundled();
    let fires = FireContent::try_from(&content).unwrap();
    let Content { blocks, items, .. } = &content;
    let Kiln { stages, lit, hours } = content.kiln.as_ref().unwrap();
    assert_eq!((blocks.id("base:kiln-lit"), *hours), (Some(*lit), 8.));
    let found: Vec<_> = stages
        .iter()
        .map(|stage| {
            let block = blocks.def(stage.block).unwrap().code.as_str();
            // Name everything that the stage takes.
            let accepted = |code: &&str| {
                let held = Fixtures::stack(&content, code, stage.count);
                KilnStep::Cover(*stage).choose(Some(&held), &fires, items)
                    == Some(KilnAction::Cover(*stage))
            };
            let codes = items.iter().map(|(_, def)| def.code.as_str());
            (
                block,
                codes.filter(accepted).collect::<Vec<_>>(),
                stage.count,
            )
        })
        .collect();
    let woods = [
        "acacia", "birch", "jungle", "mangrove", "oak", "pine", "spruce",
        "willow",
    ]
    .map(|wood| format!("base:log-{wood}"));
    assert_eq!(
        found,
        [
            ("base:kiln-grass", vec!["base:dry-grass"], 8),
            ("base:kiln-sticks", vec!["base:stick"], 8),
            (
                "base:kiln-logs",
                woods.iter().map(String::as_str).collect(),
                4
            ),
        ]
    );
    let lang =
        Translations::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
    for block in stages.iter().map(|stage| stage.block).chain([*lit]) {
        let def = blocks.def(block).unwrap();
        let code = def.code.as_str();
        // It comes apart by hand, without any item of its own.
        assert!(
            def.is_kiln() && def.no_item && def.mining.drops.is_empty(),
            "{code}"
        );
        assert_eq!(
            (def.mining.hardness, def.mining.tool),
            (0.5, None),
            "{code}"
        );
        assert_eq!(def.support, Some(BlockSupport::Below), "{code}");
        // Players stand on it, but nothing else does, and light gets past it.
        assert!(def.solid && !def.shape.is_full(), "{code}");
        assert!(!def.supports() && def.light_opacity == 0, "{code}");
        let name = code.replacen(':', ".", 1);
        for (language, name_text, amount) in [
            ("zh_cn", "坑窑", "{count}"),
            ("en_us", "Pit Kiln", "{count}"),
        ] {
            let key = format!("block.{name}");
            assert_eq!(lang.get(language, &key), Some(name_text));
            // Only the stages ask for a material, the fire asks for time.
            let hint = lang.get(language, &format!("kiln.{name}"));
            let asks = hint.is_some_and(|text| text.contains(amount));
            assert_eq!(asks, block != *lit, "{language} {code}");
        }
    }
    let fired: Vec<_> = blocks
        .iter()
        .filter_map(|(_, raw)| {
            Some((raw, blocks.def(raw.craft.as_ref()?.fires_into?)?))
        })
        .collect();
    assert_eq!(fired.len(), 28);
    for (raw, fired) in fired {
        let made = [
            ("base:brick-stack", "bricks", 4),
            ("base:tile-stack", "terracotta", 4),
            ("base:quicklime-heap", "lime", 8),
            ("base:glass-cake", "glass", 4),
            ("base:clinker-heap", "clinker", 2),
        ];
        let made = made.iter().find(|it| it.0 == fired.code);
        if let Some(&(_, item, count)) = made {
            // Heaps settle in the heat, and all of these come apart into something else.
            let item = items.id(&format!("base:{item}")).unwrap();
            let drops = DropEntry {
                count: count..=count,
                ..DropEntry::one(item)
            };
            assert_eq!(fired.mining.drops, [drops], "{}", fired.code);
            assert_eq!(fired.support, raw.support);
            assert!(fired.solid && fired.fires().is_none());
            continue;
        }
        // Fire changes the material and leaves the shape alone.
        assert_eq!(raw.shape.faces(), fired.shape.faces());
        let drops = if fired.code == "base:bowls" {
            assert_eq!(raw.shape.boxes(), fired.shape.boxes());
            // Four bowls stand in each other, and only single ones are items.
            assert_eq!(items.id(&fired.code), None);
            DropEntry {
                count: 4..=4,
                ..DropEntry::one(items.id("base:bowl").unwrap())
            }
        } else if fired.code == "base:clay-pipes" {
            // The bundle comes apart into single pipes.
            DropEntry {
                count: 4..=4,
                ..DropEntry::one(items.id("base:clay-pipe").unwrap())
            }
        } else if let Some(grade) =
            fired.code.strip_prefix("base:refractory-stack-")
        {
            // The stack comes apart into blocks for a wall.
            let wall = format!("base:refractory-bricks-{grade}");
            DropEntry {
                count: 4..=4,
                ..DropEntry::one(items.id(&wall).unwrap())
            }
        } else {
            // Somebody carries a crock in the hand, so its item has a shape of its own.
            let code = fired.code.trim_end_matches("-fired");
            assert_eq!(raw.code, format!("{code}-raw"));
            let item = items.id(code);
            DropEntry::one(item.expect("fired pottery is an item"))
        };
        assert_eq!(fired.mining.drops, [drops], "{}", fired.code);
        assert_eq!(fired.support, raw.support);
        let stacks = fired.code.starts_with("base:refractory-stack-");
        assert_eq!(fired.stacks(), stacks, "{}", fired.code);
        assert!(
            fired.solid
                && !fired
                    .craft
                    .as_ref()
                    .is_some_and(|it| it.fires_into.is_some())
        );
    }
}

/// Every step keeps its raw piece, its time and its logs, under whatever IDs they get.
#[test]
fn kilns_round_trip() {
    let dir = Fixtures::kiln();
    let content = Content::load(dir.path()).unwrap();
    let [blocks, items] = Fixtures::turned(&content);
    let other = content.reordered(&blocks, &items).unwrap();
    let pine = |content: &Content| Fixtures::stack(content, "test:pine", 3);
    // Build the same chunk with the IDs of each registry.
    let build = |content: &Content| {
        let mut chunk = Chunk::uniform(BlockId::AIR);
        chunk.saved_time = 123.456;
        for (index, (outer, fire)) in (0..).map(LocalIndex).zip([
            ("test:straw", None),
            ("test:wood", Some((4., Some(pine(content))))),
            ("test:lit", Some((3.25, None))),
            // Rain left the rest of the time.
            ("test:wood", Some((0.125, None))),
        ]) {
            let cell = Fixtures::cell(content, outer, Some("test:pot"));
            chunk.set_edited(index, cell);
            if let Some((hours_left, logs)) = fire {
                chunk
                    .fires
                    .insert(index, FireState::Kiln { hours_left, logs });
            }
        }
        chunk
    };
    let bytes = build(&content).to_saved_bytes(&content);
    for content in [&content, &other] {
        let restored = Chunk::from_saved_bytes(&bytes, content).unwrap();
        let expected = build(content);
        assert_eq!(restored.cells, expected.cells);
        assert_eq!(restored.fires, expected.fires);
    }
    assert_ne!(pine(&content), pine(&other));
}

/// Time and logs that make no sense are damage, and saves count the kinds of fire.
#[test]
fn kiln_timers_are_checked() {
    let dir = Fixtures::kiln();
    let content = Content::load(dir.path()).unwrap();
    let index = LocalIndex(5);
    let load = |hours_left: f32, count: Option<u16>| {
        let mut chunk = Chunk::uniform(BlockId::AIR);
        let cell = Fixtures::cell(&content, "test:wood", Some("test:pot"));
        chunk.set_edited(index, cell);
        let logs =
            count.map(|count| Fixtures::stack(&content, "test:oak", count));
        chunk
            .fires
            .insert(index, FireState::Kiln { hours_left, logs });
        Chunk::from_saved_bytes(&chunk.to_saved_bytes(&content), &content)
    };
    for (hours_left, count) in [
        (0., None),
        (-1., None),
        (f32::NAN, None),
        (f32::INFINITY, None),
        (4., Some(0)),
    ] {
        let error = load(hours_left, count).unwrap_err().to_string();
        assert!(error.contains("invalid fire state"), "{error}");
    }
    // The time comes from the pack, so a later one may be shorter.
    load(4000., Some(3)).unwrap();
    // Saves of earlier versions know the first two kinds by these numbers.
    for (number, fire) in [
        FireState::<ItemStack>::Pit(Coals {
            ash: 0.,
            fuel_hours: 1.,
            top: None,
        }),
        FireState::Torch { hours_left: 1. },
        FireState::Kiln {
            hours_left: 1.,
            logs: None,
        },
    ]
    .iter()
    .enumerate()
    {
        let bytes = postcard::to_allocvec(fire).unwrap();
        assert_eq!(usize::from(bytes[0]), number);
    }
}

/// A raw piece stays in its pit when a later pack can no longer fire it there.
#[test]
fn raw_pieces_outlive_their_kiln() {
    let dir = Fixtures::kiln();
    let content = Content::load(dir.path()).unwrap();
    let rock = content.blocks.id("test:andesite").unwrap();
    let mut chunk = Chunk::uniform(rock);
    for (index, outer) in
        [(0, "test:straw"), (77, "test:wood"), (32767, "test:lit")]
    {
        let cell = Fixtures::cell(&content, outer, Some("test:pot"));
        chunk.set_edited(LocalIndex(index), cell);
    }
    let fire = FireState::Kiln {
        hours_left: 2.,
        logs: None,
    };
    chunk.fires.insert(LocalIndex(32767), fire);
    let bytes = chunk.to_saved_bytes(&content);
    let check = || {
        let changed = Content::load(dir.path()).unwrap();
        let pot = changed.blocks.id("test:pot").unwrap();
        let restored = Chunk::from_saved_bytes(&bytes, &changed).unwrap();
        let cells = restored.cells.storage.to_cells();
        for (index, block) in cells.iter().enumerate() {
            let piece = [0, 77, 32767].contains(&index);
            assert_eq!(*block, if piece { pot } else { rock });
        }
        assert!(restored.cells.inner.is_empty());
        assert!(restored.fires.is_empty() && !restored.dirty);
    };
    // Either this pot stays raw from now on, or the pack has no kiln at all.
    Fixtures::write_block(&dir, "pot", Fixtures::pot());
    check();
    Fixtures::change(&dir, "blocks/pot", "craft.fires_into", "fired");
    // Or it needs a hotter fire than that.
    Fixtures::change(&dir, "blocks/pot", "craft.fires_at", 1200);
    check();
    Fixtures::change(&dir, "blocks/pot", "craft.fires_at", 0);
    std::fs::remove_dir_all(dir.path().join("test/kilns")).unwrap();
    check();
}

/// The same bricks are as good in every furnace, and cracked ones never pass for whole ones.
#[test]
fn furnaces_agree_about_their_bricks() {
    for (field, value, place) in [
        ("dome.walls.1.breaks", json!(0.7), "dome.walls[1]"),
        (
            "dome.walls.1.cracked",
            json!("bricks-cracked"),
            "dome.walls[1]",
        ),
        (
            "dome.walls.0.cracked",
            json!("bricks"),
            "dome.walls[0].cracked",
        ),
        (
            "dome.walls.0.cracked",
            json!("refractory-bricks-3"),
            "dome.walls[0].cracked",
        ),
        (
            "dome.walls.0.block",
            json!("refractory-bricks-cracked"),
            "dome.walls[0].cracked",
        ),
    ] {
        let change = [("hearths/fire", field, value.clone())];
        let error = Fixtures::shipped_with(&change);
        let error = error.expect_err(&format!("{field} {value}"));
        let error = error.to_string();
        assert!(error.contains(&format!("fire.json at {place}")), "{error}");
    }
}
