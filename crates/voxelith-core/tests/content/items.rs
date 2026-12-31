//! Tools, food and the models of items.
use std::collections::BTreeMap;

use serde_json::{Value, json};
use voxelith_core::{
    BlockId, Content, DisplayScale, Face, FoodCategory, GameMode, ItemGrip,
    ToolKind,
};

use super::Fixtures;

/// An explicit stack limit cannot turn a tool into a stackable item.
#[test]
fn tool_items_require_stack_one() {
    let dir = Fixtures::crafting();
    let items = Content::load(dir.path()).unwrap().items;
    assert_eq!(Fixtures::item(&items, "test:axe").max_stack, 1);
    assert_eq!(Fixtures::item(&items, "test:andesite").max_stack, 64);
    // Reject explicit limits instead of silently rewriting the source data.
    for limit in [0, 23] {
        Fixtures::change(&dir, "items/axe", "max_stack", limit);
        Fixtures::rejected(&dir, "items/axe", "max_stack", &[]);
    }
    let items = Fixtures::bundled().items;
    for (code, kind, tier, speed, durability) in [
        ("base:stone-pickaxe", ToolKind::Pickaxe, 1, 3., 100),
        ("base:stone-axe", ToolKind::Axe, 1, 3., 100),
        ("base:stone-shovel", ToolKind::Shovel, 1, 3., 80),
        ("base:stone-knife", ToolKind::Knife, 1, 2., 80),
        ("base:stone-hoe", ToolKind::Hoe, 1, 1., 80),
        ("base:stone-hammer", ToolKind::Hammer, 1, 1., 100),
        ("base:stone-spear", ToolKind::Spear, 1, 1., 80),
        ("base:copper-pickaxe", ToolKind::Pickaxe, 2, 5., 400),
        ("base:copper-axe", ToolKind::Axe, 2, 5., 400),
        ("base:copper-shovel", ToolKind::Shovel, 2, 5., 400),
        ("base:copper-knife", ToolKind::Knife, 2, 5., 400),
        ("base:copper-hoe", ToolKind::Hoe, 2, 1., 400),
        ("base:copper-hammer", ToolKind::Hammer, 2, 1., 400),
        ("base:copper-sickle", ToolKind::Sickle, 2, 1., 400),
        ("base:copper-spear", ToolKind::Spear, 2, 1., 350),
        ("base:copper-sword", ToolKind::Sword, 2, 1., 350),
        ("base:copper-saw", ToolKind::Saw, 2, 1., 300),
        ("base:copper-chisel", ToolKind::Chisel, 2, 1., 300),
        ("base:copper-shears", ToolKind::Shears, 2, 1., 200),
        (
            "base:copper-prospecting-pick",
            ToolKind::Prospector,
            2,
            3.,
            300,
        ),
        ("base:tin-bronze-pickaxe", ToolKind::Pickaxe, 3, 6.8, 800),
        (
            "base:bismuth-bronze-pickaxe",
            ToolKind::Pickaxe,
            3,
            6.5,
            880,
        ),
        ("base:black-bronze-axe", ToolKind::Axe, 3, 7.1, 880),
        ("base:poor-bronze-shovel", ToolKind::Shovel, 2, 4.5, 560),
        ("base:black-bronze-sword", ToolKind::Sword, 3, 1., 770),
        ("base:tin-bronze-shears", ToolKind::Shears, 3, 1., 400),
    ] {
        let item = Fixtures::item(&items, code);
        let tool = item.tool.as_ref().unwrap();
        assert_eq!(item.max_stack, 1);
        assert_eq!(
            (tool.kind(), tool.tier, tool.speed, tool.durability),
            (kind, tier, speed, durability)
        );
        // Only these two work on more than one cell at once.
        let wide = ["base:copper-hoe", "base:copper-sickle"].contains(&code);
        assert_eq!(tool.sweep, if wide { 3 } else { 1 }, "{code}");
    }
    let dir = Fixtures::crafting();
    for (kind, sweep, valid) in [
        ("hoe", 5, true),
        ("sickle", 1, true),
        ("hoe", 2, false),
        ("hoe", 7, false),
        ("axe", 3, false),
    ] {
        let tool = json!({
            "kind": kind, "tier": 1, "speed": 1, "durability": 5, "sweep": sweep,
        });
        Fixtures::change(&dir, "items/axe", "tool", tool);
        if valid {
            Content::load(dir.path()).unwrap();
        } else {
            Fixtures::rejected(&dir, "items/axe", "tool.sweep", &["odd"]);
        }
    }
}

/// A tool is usable immediately when rolled, before any inventory handles it.
#[test]
fn tool_drops_roll_with_full_durability() {
    let dir = Fixtures::crafting();
    Fixtures::write(
        &dir,
        "blocks/rock",
        r#"{"code":"rock","solid":true,"textures":{"all":"rock"},
            "drops":[{"item":"axe","count":[1,1],"chance":1}]}"#,
    );
    let content = Content::load(dir.path()).unwrap();
    let drop = &content.blocks.def(BlockId(1)).unwrap().mining.drops[0];
    let mut rng = fastrand::Rng::with_seed(0);
    let stack = drop.roll(&mut rng, &content).unwrap();
    assert_eq!(stack.item, content.items.id("test:axe").unwrap());
    assert_eq!(stack.durability, Some(5));
}

/// A copper pickaxe breaks the ore of every metal but iron, and no coal. Stone breaks none of
/// them.
#[test]
fn copper_breaks_all_ores_but_those_of_iron() {
    let Content { items, blocks, .. } = Fixtures::bundled();
    let held = |code| Some(Fixtures::item(&items, code));
    let [stone, copper] =
        ["base:stone-pickaxe", "base:copper-pickaxe"].map(held);
    let mut broken = BTreeMap::new();
    for (_, block) in blocks.iter() {
        let Some(ore) = block.code.strip_prefix("base:ore-") else {
            continue;
        };
        let soft = ore.starts_with("stones");
        if soft {
            continue;
        }
        let breaks = |tool| {
            block
                .mining_seconds(tool, GameMode::Survival)
                .map(|seconds| seconds <= block.mining.hardness / 5.)
        };
        assert_eq!(breaks(stone), None, "{}", block.code);
        assert_eq!(breaks(None), None, "{}", block.code);
        // The grade and the rock behind the name make no difference.
        let mineral = ore
            .split("-poor")
            .flat_map(|it| it.split("-medium"))
            .flat_map(|it| it.split("-rich"))
            .flat_map(|it| it.split("-bountiful"))
            .next()
            .unwrap()
            .to_owned();
        let same = broken.insert(mineral, breaks(copper));
        assert!(same.is_none_or(|it| it == breaks(copper)), "{ore}");
    }
    let expected = [
        ("anthracite", None),
        ("bauxite", Some(true)),
        ("bismuthinite", Some(true)),
        ("cassiterite", Some(true)),
        ("coal", None),
        ("gold", Some(true)),
        ("hematite", None),
        ("ilmenite", None),
        ("lignite", None),
        ("magnetite", None),
        ("malachite", Some(true)),
        ("native-copper", Some(true)),
        ("olivine", None),
        ("silver", Some(true)),
        ("sphalerite", Some(true)),
    ];
    assert_eq!(
        broken,
        expected.map(|(name, it)| (name.to_owned(), it)).into()
    );
}

/// Everything falls out for any tool, except for the grass and reeds that take a knife.
#[test]
fn only_a_knife_cuts_grass_and_reeds() {
    let content = Fixtures::bundled();
    let [dry, reed] = ["base:dry-grass", "base:reed"]
        .map(|code| content.items.id(code).unwrap());
    let mut cut = BTreeMap::new();
    for (_, block) in content.blocks.iter() {
        for drop in &block.mining.drops {
            if [dry, reed].contains(&drop.item) {
                assert_eq!(drop.chance, 1.);
                // A dead crop is dry already, and so is the hay in a trough.
                if ["base:crop-dead", "base:trough-hay-", "base:copper-trough"]
                    .iter()
                    .any(|dry| block.code.starts_with(dry))
                {
                    assert_eq!(drop.tool, None);
                    continue;
                }
                assert_eq!(drop.tool, Some(ToolKind::Knife));
                let earlier =
                    cut.insert(block.code.as_str(), (drop.item, &drop.count));
                assert!(earlier.is_none(), "{}", block.code);
            } else if block.berry().is_none() {
                // Berry bushes have a test for their own drops.
                assert_eq!(drop.tool, None, "{}", block.code);
            }
        }
    }
    let (single, double, some) =
        ((dry, &(1..=1)), (dry, &(2..=2)), (reed, &(1..=2)));
    assert_eq!(
        cut,
        BTreeMap::from([
            ("base:bunchgrass", single),
            ("base:cattail-lower", some),
            ("base:grass-double-lower", double),
            ("base:grass-double-upper", double),
            ("base:grass-medium", single),
            ("base:grass-savanna-lower", double),
            ("base:grass-savanna-upper", double),
            ("base:grass-tall", single),
            ("base:reed-lower", some),
        ])
    );
}

/// A drop names one of the known kinds of tools, or none at all.
#[test]
fn drops_take_known_tools_only() {
    let dir = Fixtures::crafting();
    let drops = |tool: Value| json!([{"item": "axe", "count": [1, 1], "chance": 1, "tool": tool}]);
    for (tool, kind) in [
        (json!("knife"), Some(ToolKind::Knife)),
        (json!("firestarter"), Some(ToolKind::Firestarter)),
        (Value::Null, None),
    ] {
        Fixtures::change(&dir, "blocks/rock", "drops", drops(tool));
        let blocks = Fixtures::load(dir.path()).expect("known tool");
        let rock = Fixtures::block(&blocks, "test:andesite");
        assert_eq!(rock.mining.drops[0].tool, kind);
    }
    Fixtures::change(&dir, "blocks/rock", "drops", drops("scythe".into()));
    Fixtures::rejected(&dir, "blocks/rock", "drops[0].tool", &["scythe"]);
}

/// An omitted product in a standalone pack must resolve outside its namespace.
#[test]
fn food_defaults_to_base_rot() {
    let dir = Fixtures::crafting();
    let base = dir.path().join("base");
    std::fs::create_dir_all(base.join("items")).unwrap();
    std::fs::create_dir(base.join("textures")).unwrap();
    std::fs::write(base.join("pack.json"), r#"{"id":"base"}"#).unwrap();
    std::fs::write(base.join("textures/rot.png"), []).unwrap();
    std::fs::write(
        base.join("items/rot.json"),
        r#"{"code":"rot","texture":"rot"}"#,
    )
    .unwrap();
    Fixtures::write(
        &dir,
        "items/apple",
        r#"{"code":"apple","texture":"rock","food":{
            "satiety":1,"category":"fruit","fresh_hours":1,"rot_hours":1
        }}"#,
    );
    let items = Content::load(dir.path()).unwrap().items;
    let food = Fixtures::item(&items, "test:apple").food.unwrap();
    assert_eq!(food.rots_into, items.id("base:rot").unwrap());
}

/// Reject products that cannot represent a complete, nonperishable stack without wear.
#[test]
fn rejects_invalid_rot_products() {
    for (product, limit, reason) in [
        ("axe", 1, "tool"),
        ("pear", 64, "food"),
        ("compost", 64, "full stack"),
        ("pannier", 1, "on the back"),
    ] {
        let dir = Fixtures::crafting();
        let pannier = json!({"solid": true, "textures": {"all": "rock"},
                             "container": {"slots": 12, "carried": true}});
        Fixtures::write_block(&dir, "pannier", pannier);
        // Pear follows apple in registry order and itself has a valid product.
        Fixtures::write(
            &dir,
            "items/pear",
            r#"{"code":"pear","texture":"rock","food":{
                "satiety":1,"category":"fruit","fresh_hours":1,"rot_hours":1,
                "rots_into":"andesite"
            }}"#,
        );
        Fixtures::write(
            &dir,
            "items/compost",
            r#"{"code":"compost","texture":"rock","max_stack":63}"#,
        );
        let apple = json!({
            "code": "apple", "texture": "rock", "max_stack": limit,
            "food": {
                "satiety": 1, "category": "fruit", "fresh_hours": 1,
                "rot_hours": 1, "rots_into": product
            }
        });
        Fixtures::write(&dir, "items/apple", &apple);
        Fixtures::rejected(&dir, "items/apple", "food.rots_into", &[reason]);
    }
}

/// Accept the same box, per-part strip and face syntax in both kinds of file.
#[test]
fn item_model_uses_block_shape_and_texture_rules() {
    let dir = Fixtures::crafting();
    let pack = dir.path().join("test");
    image::RgbaImage::new(16, 32)
        .save(pack.join("textures/strip.png"))
        .unwrap();
    Fixtures::write(
        &dir,
        "items/axe",
        r#"{"code":"axe","texture":"rock","grip":"handle",
            "model":{"boxes":[[7,0,7,8,9,9],
                {"box":[6,9,7,9,12,9],"texture":{"strip":"strip"}}]},
            "textures":{"all":"rock","up":{"strip":"strip"}}}"#,
    );
    Fixtures::write(
        &dir,
        "blocks/rock",
        r#"{"code":"rock","solid":true,"grip":"palm",
            "shape":{"boxes":[[7,0,7,8,9,9],
                {"box":[6,9,7,9,12,9],"texture":{"strip":"strip"}}]},
            "textures":{"all":"rock","up":{"strip":"strip"}}}"#,
    );
    let content = Content::load(dir.path()).expect("shared model schema");
    let block = Fixtures::block(&content.blocks, "test:rock");
    let axe = Fixtures::item(&content.items, "test:axe");
    let model = axe.model.as_ref().unwrap();
    assert_eq!(model.shape, block.shape);
    assert_eq!(model.textures, block.art.textures);
    assert_eq!(model.part_textures, block.art.part_textures);
    assert_eq!(model.textures[Face::Up as usize].frames(), 2);
    assert_eq!(model.part_textures[1].as_ref().unwrap().frames(), 2);
    assert_eq!(axe.grip, ItemGrip::Handle);
    assert_eq!(block.grip, ItemGrip::Palm);
}

/// Turned cards join the boxes of a model, in the format that plants use.
#[test]
fn item_models_take_cards() {
    let dir = Fixtures::crafting();
    // Cards measure their pictures, so the empty file is not enough.
    image::RgbaImage::new(16, 16)
        .save(dir.path().join("test/textures/rock.png"))
        .unwrap();
    for (key, value) in [
        ("model", json!({"boxes": [[4, 0, 7, 12, 2, 9]]})),
        ("textures", json!({"all": "rock"})),
    ] {
        Fixtures::change(&dir, "items/axe", key, value);
    }
    let cards = |dir: &tempfile::TempDir| {
        let items = Content::load(dir.path()).unwrap().items;
        let axe = Fixtures::item(&items, "test:axe").model.as_ref();
        axe.expect("model").cards.clone()
    };
    assert!(cards(&dir).is_none());

    Fixtures::change(&dir, "items/axe", "cards", "stalk");
    Fixtures::rejected(&dir, "items/axe", "cards", &["missing", "stalk"]);
    let mut stalk = Fixtures::card();
    stalk["textures"]["green"] = "rock".into();
    Fixtures::write(&dir, "models/stalk", &stalk);
    let model = cards(&dir).expect("cards");
    assert_eq!(model.0.len(), 1);
    assert!(model.0[0].texture.ends_with("textures/rock.png"));

    // Errors in the cards name their own file.
    stalk["cards"][0]["texture"] = "red".into();
    Fixtures::write(&dir, "models/stalk", &stalk);
    Fixtures::rejected(&dir, "models/stalk", "cards[0].texture", &["red"]);
    // Cards alone would leave the item without a body.
    Fixtures::change(&dir, "items/axe", "model", Value::Null);
    Fixtures::change(&dir, "items/axe", "textures", Value::Null);
    Fixtures::rejected(&dir, "items/axe", "cards", &["model"]);
    // The same goes for every stage of a draw.
    Fixtures::change(&dir, "items/axe", "cards", Value::Null);
    let stage =
        json!({"model": null, "cards": "stalk", "textures": {"all": "rock"}});
    let tool = json!({"kind": "bow", "tier": 1, "speed": 1, "durability": 5});
    Fixtures::change(&dir, "items/axe", "tool", tool);
    let bow = json!({
        "arrows": "arrow", "damage": [1, 2], "level": 1, "speed": [1, 2], "spread": [2, 1],
        "seconds": 1.2, "drawn": [stage],
    });
    Fixtures::change(&dir, "items/axe", "bow", bow);
    Fixtures::rejected(&dir, "items/axe", "bow.drawn[0].model", &["model"]);
    // The drawing hand would miss the string of a smaller bow.
    for (key, value) in [
        ("display_size", json!(0.5)),
        ("display_scale", json!({"held": 0.5})),
    ] {
        Fixtures::change(&dir, "items/axe", key, value);
        Fixtures::rejected(&dir, "items/axe", key, &["bow"]);
        Fixtures::change(&dir, "items/axe", key, Value::Null);
        Fixtures::change(&dir, "items/axe", "display_scale", json!({}));
    }
}

/// The shipped art covers every standalone item, including food and the bow drill. Loose
/// seeds, powders, fibers and garments are pictures with a thickness instead of a body.
#[test]
fn bundled_item_models_and_grips() {
    let content = Fixtures::bundled();
    for (_, item) in content.items.iter() {
        let loose = [
            "seeds", "grain", "straw", "fiber", "-ears", "soybean", "flour",
            "ash", ":compost", ":oil", ":pickles",
        ]
        .iter()
        .any(|end| item.code.ends_with(end));
        // Nobody ever holds a liquid in the hand.
        let liquid = item.code.starts_with("base:liquid-");
        if loose || liquid || item.garment.is_some() {
            assert!(item.model.is_none(), "{}", item.code);
        } else if item.block.is_none() {
            let model = item.model.as_ref().expect(&item.code);
            assert!(!model.shape.boxes().is_empty(), "{}", item.code);
            assert_eq!(model.shape.boxes().len(), model.part_textures.len());
        }
        let expected = match item.code.as_str() {
            "base:stone-axe" | "base:stone-knife" | "base:stone-shovel"
            | "base:stone-pickaxe" | "base:stone-hoe" | "base:stone-hammer"
            | "base:stone-spear" | "base:stick" | "base:torch"
            | "base:torch-out" | "base:simple-bow" | "base:arrow"
            | "base:bone" | "base:antler" | "base:fishing-rod"
            | "base:wooden-tongs" => ItemGrip::Handle,
            code if (code.starts_with("base:copper-")
                || code.starts_with("base:iron-")
                || code.starts_with("base:steel-")
                || code.contains("-bronze-"))
                && item.tool.is_some() =>
            {
                ItemGrip::Handle
            },
            _ => ItemGrip::Palm,
        };
        assert_eq!(item.grip, expected, "{}", item.code);
    }
}

/// Empty shapes remain valid for blocks but cannot hide a declared item model.
#[test]
fn empty_boxes_are_only_valid_for_block_shapes() {
    let dir = Fixtures::crafting();
    Fixtures::write(
        &dir,
        "blocks/rock",
        r#"{"code":"rock","solid":false,"shape":{"boxes":[]},"textures":{"all":"rock"}}"#,
    );
    let blocks = Fixtures::load(dir.path()).expect("empty block shape");
    let rock = Fixtures::block(&blocks, "test:rock");
    assert!(rock.shape.boxes().is_empty());
    Fixtures::write(
        &dir,
        "items/axe",
        r#"{"code":"axe","texture":"rock","model":{"boxes":[]},"textures":{"all":"rock"}}"#,
    );
    Fixtures::rejected(&dir, "items/axe", "model.boxes", &[]);
}

/// Report the definition and actual field for malformed geometry, artwork and grips.
#[test]
fn item_model_errors_name_the_file_and_field() {
    let rock = json!({"all": "rock"});
    let boxes =
        |parts: Value| json!({"model": {"boxes": parts}, "textures": rock});
    let bad = json!([{"box": [7, 0, 7, 8, 9, 9], "texture": "bad"}]);
    for (fields, field, word) in [
        (json!({"model": "cube"}), "textures", "model"),
        (json!({"textures": rock}), "model", "textures"),
        (
            boxes(json!([[7, 0, 7, 8, 17, 9]])),
            "model",
            "model.boxes[0]",
        ),
        (
            boxes(json!(vec![[0, 0, 0, 1, 1, 1]; 17])),
            "model",
            "model.boxes",
        ),
        (boxes(bad), "model.boxes[0].texture", "bad"),
        (
            json!({"model": {"plant": [0, 0, 0, 1, 8, 1]}, "textures": rock}),
            "model",
            "model.plant",
        ),
        (
            json!({"model": "cube", "textures": {"all": "missing"}}),
            "textures.all",
            "missing",
        ),
        (
            json!({"model": "cube", "textures": {"up": "rock"}}),
            "textures.down",
            "missing",
        ),
        (json!({"grip": "sideways"}), "grip", "sideways"),
    ] {
        let dir = Fixtures::crafting();
        for (key, value) in fields.as_object().unwrap() {
            Fixtures::change(&dir, "items/axe", key, value.clone());
        }
        Fixtures::rejected(&dir, "items/axe", field, &[word]);
    }
    let dir = Fixtures::crafting();
    Fixtures::change(&dir, "blocks/rock", "grip", "tool");
    Fixtures::rejected(&dir, "blocks/rock", "grip", &["tool"]);
}

/// The metal fills a room in the model of its crucible.
#[test]
fn metal_needs_a_crucible_around_it() {
    let content = Fixtures::bundled();
    let crucible = Fixtures::item(&content.items, "base:crucible");
    let room = crucible.crucible.unwrap().metal.unwrap();
    assert_eq!((room.min, room.max), ([5, 1, 5], [11, 5, 11]));
    let model = json!({"boxes": [[4, 0, 4, 12, 6, 12]]});
    for (units, room, model, word) in [
        (
            json!(200),
            json!([5, 1, 5, 11, 5, 11]),
            Value::Null,
            "model",
        ),
        (
            Value::Null,
            json!([5, 1, 5, 11, 5, 11]),
            model.clone(),
            "crucible",
        ),
        (
            json!(200),
            json!([5, 1, 5, 11, 1, 11]),
            model.clone(),
            "box",
        ),
        (
            json!(200),
            json!([5, 1, 5, 17, 5, 11]),
            model.clone(),
            "box",
        ),
    ] {
        let dir = Fixtures::crafting();
        if !model.is_null() {
            let rock = json!({"all": "rock"});
            Fixtures::change(&dir, "items/axe", "textures", rock);
            Fixtures::change(&dir, "items/axe", "model", model);
        }
        Fixtures::change(&dir, "items/axe", "crucible", units);
        Fixtures::change(&dir, "items/axe", "metal", room);
        Fixtures::rejected(&dir, "items/axe", "metal", &[word]);
    }
}

/// The root of a cattail feeds somebody raw, and nearly twice as much from the fire.
#[test]
fn cattail_roots_are_better_roasted() {
    let items = Fixtures::bundled().items;
    let raw = Fixtures::item(&items, "base:cattail-root");
    let roasted = Fixtures::item(&items, "base:roasted-cattail-root");
    assert_eq!(raw.heat.cooks_into, items.id("base:roasted-cattail-root"));
    assert_eq!(roasted.heat.cooks_into, None);
    for (item, satiety) in [(raw, 80.), (roasted, 140.)] {
        let food = item.food.unwrap();
        let plain = food.plain().unwrap();
        assert_eq!(plain.category, FoodCategory::Vegetable);
        assert_eq!(
            (plain.satiety, food.fresh_hours, food.rot_hours),
            (Some(satiety), 48., 24.)
        );
    }
}

/// Tools follow their model, blocks are equally long, and a file can ask for more.
#[test]
fn items_have_a_display_size() {
    use glam::Vec3;
    let dir = Fixtures::crafting();
    Fixtures::change(&dir, "items/axe", "display_size", Value::Null);
    Fixtures::change(&dir, "items/axe", "grip", "handle");
    // The edges in blocks of a model that measures one block by a half by a quarter.
    let native = Vec3::new(0.5, 1., 0.25);
    let shown = |code: &str| {
        let items = Content::load(dir.path()).unwrap().items;
        let def = Fixtures::item(&items, code);
        (def.display_factors(native) * native, def.display.scale)
    };
    let even = DisplayScale::default();
    assert_eq!([even.held, even.dropped, even.resting], [1.; 3]);
    assert_eq!(shown("test:axe"), (native * 0.9, even));
    assert_eq!(shown("test:andesite"), (native * 0.3, even));

    // A block passes its own wishes on to its item.
    for (path, code) in
        [("items/axe", "test:axe"), ("blocks/rock", "test:andesite")]
    {
        // Explicit sizes are blocks, for tools as well.
        for size in [0.05, 0.6, 2.] {
            Fixtures::change(&dir, path, "display_size", size);
            assert_eq!(shown(code).0, native * size, "{code}");
        }
        let edges = [0.2, 0.3, 0.4];
        Fixtures::change(&dir, path, "display_size", json!(edges));
        let (size, _) = shown(code);
        assert!(size.abs_diff_eq(edges.into(), 1e-6), "{code}: {size}");
        Fixtures::change(&dir, path, "display_scale", json!({"held": 0.5}));
        assert_eq!(shown(code).1, DisplayScale { held: 0.5, ..even });

        for (key, value) in [
            ("display_size", json!(0.04)),
            ("display_size", json!(2.01)),
            ("display_size", json!(-1)),
            ("display_size", json!([0.2, 0.3, 0.04])),
            ("display_scale", json!({"dropped": 0})),
            ("display_scale", json!({"resting": 4.5})),
        ] {
            let broken = Fixtures::crafting();
            Fixtures::change(&broken, path, key, value);
            Fixtures::rejected(&broken, path, key, &["expected"]);
        }
    }
}
