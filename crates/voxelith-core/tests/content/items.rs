//! Tools, food and the models of items.
use serde_json::{Value, json};
use voxelith_core::{BlockId, Content, Face, ItemGrip, ToolKind};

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
    for (code, kind, speed, durability) in [
        ("base:stone-pickaxe", ToolKind::Pickaxe, 3., 100),
        ("base:stone-axe", ToolKind::Axe, 3., 80),
        ("base:stone-shovel", ToolKind::Shovel, 3., 80),
        ("base:stone-knife", ToolKind::Knife, 2., 50),
    ] {
        let item = Fixtures::item(&items, code);
        let tool = item.tool.unwrap();
        assert_eq!(item.max_stack, 1);
        assert_eq!(
            (tool.kind, tool.tier, tool.speed, tool.durability),
            (kind, 1, speed, durability)
        );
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
    let drop = &content.blocks.def(BlockId(1)).unwrap().drops[0];
    let mut rng = fastrand::Rng::with_seed(0);
    let stack = drop.roll(&mut rng, &content).unwrap();
    assert_eq!(stack.item, content.items.id("test:axe").unwrap());
    assert_eq!(stack.durability, Some(5));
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
    ] {
        let dir = Fixtures::crafting();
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
    assert_eq!(model.textures, block.textures);
    assert_eq!(model.part_textures, block.part_textures);
    assert_eq!(model.textures[Face::Up as usize].frames(), 2);
    assert_eq!(model.part_textures[1].as_ref().unwrap().frames(), 2);
    assert_eq!(axe.grip, ItemGrip::Handle);
    assert_eq!(block.grip, ItemGrip::Palm);
}

/// The shipped art covers every standalone item, including food and the bow drill.
#[test]
fn bundled_item_models_and_grips() {
    let content = Fixtures::bundled();
    for (_, item) in content.items.iter() {
        if item.block.is_none() {
            let model = item.model.as_ref().expect(&item.code);
            assert!(!model.shape.boxes().is_empty(), "{}", item.code);
            assert_eq!(model.shape.boxes().len(), model.part_textures.len());
        }
        let expected = match item.code.as_str() {
            "base:stone-axe" | "base:stone-knife" | "base:stone-shovel"
            | "base:stone-pickaxe" | "base:stick" | "base:torch"
            | "base:torch-out" => ItemGrip::Handle,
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
            boxes(json!(vec![[0, 0, 0, 1, 1, 1]; 9])),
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
