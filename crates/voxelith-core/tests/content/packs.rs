//! Files, codes and fields that make a pack, and the errors that name them.
use serde_json::json;
use voxelith_core::{
    BlockId, BlockShape, Content, ContentError, Face, ItemDef, ItemId,
    RenderLayer, ShapeBox,
};

use super::Fixtures;

/// A pack needs no blocks, but its metadata must stand beside some content.
#[test]
fn worldgen_only_pack_loads_but_metadata_alone_fails() {
    let dir = Fixtures::crafting();
    let pack = dir.path().join("terrain");
    std::fs::create_dir(&pack).unwrap();
    std::fs::write(pack.join("pack.json"), r#"{"id":"terrain"}"#).unwrap();
    let error = Content::load(dir.path()).unwrap_err().to_string();
    assert!(error.contains("terrain/pack.json"), "{error}");
    // Pictures alone are nothing to play with, and a misspelled directory would otherwise
    // go missing without a word.
    for (name, reason) in [
        ("textures", "no content"),
        ("block", "unknown directory block"),
    ] {
        std::fs::create_dir(pack.join(name)).unwrap();
        let error = Content::load(dir.path()).unwrap_err().to_string();
        assert!(
            error.contains("terrain/pack.json") && error.contains(reason),
            "{error}"
        );
    }
    std::fs::remove_dir(pack.join("block")).unwrap();
    std::fs::create_dir(pack.join("worldgen")).unwrap();
    let blocks = Fixtures::load(dir.path()).expect("worldgen-only pack");
    assert!(blocks.id("test:andesite").is_some());
}

/// A block that names only its texture is an ordinary solid cube of stone.
#[test]
fn omitted_fields_describe_a_plain_cube() {
    let reg = Fixtures::base();
    let bricks = Fixtures::block(&reg, "base:bricks");
    assert_eq!(bricks.art.render, RenderLayer::Opaque);
    assert!(!bricks.fluid && !bricks.replaceable);
    assert_eq!(bricks.shape, BlockShape::Cube);
    assert_eq!(bricks.shape.boxes(), [ShapeBox::FULL]);
    assert!(bricks.shape.is_full());
}

/// A non-solid fluid must retain its own render layer through pack resolution.
#[test]
fn explicit_layers_and_fluid_load() {
    // Share the layered pack with the face tint tests.
    let reg = Fixtures::load("layers").unwrap();
    let water = Fixtures::block(&reg, "test:water");
    // The fluid flag takes precedence over the legacy translucent hint.
    assert_eq!(water.art.render, RenderLayer::Fluid);
    assert!(water.fluid && !water.solid);
    let leaves = Fixtures::block(&reg, "test:leaves");
    assert_eq!(leaves.art.render, RenderLayer::Cutout);
    assert!(leaves.solid && !leaves.fluid);
}

/// Every mistake in a file must name that file, the field and the offending value.
#[test]
fn mistakes_name_their_field() {
    for (pack, field, word) in [
        ("unknown_render", "render", "glass"),
        ("missing_texture", "textures.all", "block/stone"),
        // No assignment covers the face, so there is no missing PNG to name.
        ("missing_face", "textures.down", "down"),
        ("unknown_field", "textures.nroth", "north"),
        ("invalid_opacity", "light_opacity", "0..=15"),
    ] {
        Fixtures::rejected(pack, "blocks/rock", field, &[word]);
    }
}

/// Reverse all assignable IDs while retaining the reserved air slot.
#[test]
fn reordered_follows_server() {
    let reg = Fixtures::base();
    let mut codes = reg.codes();
    codes[1..].reverse();
    let reordered = reg.reordered(&codes).unwrap();
    assert_eq!(reordered.codes(), codes);
    for (i, code) in codes.iter().enumerate() {
        let id = BlockId(i as u16);
        assert_eq!(reordered.id(code), Some(id));
        assert_eq!(reordered.def(id).unwrap().code, *code);
    }
    // Even a complete table is unusable if it moves air away from zero.
    codes.swap(0, 1);
    assert!(matches!(
        reg.reordered(&codes),
        Err(ContentError::InvalidRegistry(_))
    ));
    codes.swap(0, 1);
    codes.push("x:nope".into());
    assert!(matches!(reg.reordered(&codes),
        Err(ContentError::MissingBlocks(missing)) if missing == ["x:nope"]));
}

/// The items of blocks share the order and the codes of their blocks, and all others follow.
#[test]
fn item_and_block_codes_share_namespace() {
    let content = Fixtures::bundled();
    let items = &content.items;
    assert!(items.def(ItemId(0)).is_none());
    assert!(items.id("core:air").is_none());
    for (id, block) in content.blocks.iter().skip(1) {
        if block.no_item {
            assert!(items.id(&block.code).is_none());
            continue;
        }
        let item = Fixtures::item(items, &block.code);
        assert_eq!(item.block, Some(id));
        // Only explicit sprites may diverge from the north-face fallback.
        let north = || block.art.textures[Face::North as usize].path();
        let sprite = block.art.item_texture.as_deref().unwrap_or_else(north);
        assert_eq!(item.texture, sprite);
    }
    let is_block = |(_, item): (_, &ItemDef)| item.block.is_some();
    let blocks = items.iter().take_while(|&entry| is_block(entry)).count();
    assert!(!items.iter().skip(blocks).any(is_block));
    // Neither a second block nor an item can take a code twice.
    Fixtures::rejected(
        "duplicate_code",
        "blocks/second",
        "code",
        &["test:rock"],
    );
    let dir = Fixtures::crafting();
    let twin = r#"{"code":"andesite","texture":"rock"}"#;
    Fixtures::write(&dir, "items/duplicate", twin);
    let words = ["test:andesite"];
    Fixtures::rejected(&dir, "items/duplicate", "code", &words);
}

/// The fields of a group belong inside it. A file in the old flat form does not load.
#[test]
fn flat_group_fields_rejected() {
    for (field, value) in [
        ("cut_into", json!("andesite")),
        ("carried", json!(true)),
        ("facing", json!(true)),
        ("bed", json!(true)),
        ("work", json!("clay")),
        ("soil", json!(6)),
    ] {
        let dir = Fixtures::crafting();
        Fixtures::change(&dir, "blocks/rock", field, value);
        Fixtures::rejected(&dir, "blocks/rock", field, &["unknown field"]);
    }
}

impl Fixtures {
    /// Describe a definition with codes in place of all IDs.
    ///
    /// The debug output names every field, so that a new one cannot be forgotten here.
    fn spelled(content: &Content, id: BlockId) -> String {
        let def = content.blocks.def(id).expect("registered block");
        let mut text = format!("{def:?}");
        // Every ID prints as its type and a number, such as `BlockId(7)`.
        for kind in ["BlockId(", "ItemId("] {
            let mut parts = text.split(kind);
            let mut named = parts.next().unwrap_or_default().to_owned();
            for part in parts {
                let (number, rest) = part.split_once(')').expect("closed ID");
                let id = number.parse().expect("numeric ID");
                let code = match kind {
                    "BlockId(" => {
                        content.blocks.def(BlockId(id)).map(|def| &def.code)
                    },
                    _ => content.items.def(ItemId(id)).map(|def| &def.code),
                };
                named += code.expect("known ID");
                named += rest;
            }
            text = named;
        }
        text
    }
}

/// Every reference of every shipped block points at the same code under other IDs.
#[test]
fn definitions_survive_shuffled_ids() {
    let content = Fixtures::bundled();
    let mut rng = fastrand::Rng::with_seed(1);
    let mut blocks = content.blocks.codes();
    rng.shuffle(&mut blocks[1..]);
    // Block items come first, in the order of their blocks.
    let is_item = |code: &&String| content.items.id(code).is_some();
    let mut items: Vec<_> = blocks.iter().filter(is_item).cloned().collect();
    let mut rest = content.items.codes();
    rest.retain(|code| content.blocks.id(code).is_none());
    rng.shuffle(&mut rest);
    items.extend(rest);
    let other = content.reordered(&blocks, &items).expect("known codes");
    assert_ne!(other.blocks.codes(), content.blocks.codes());
    for (id, def) in content.blocks.iter() {
        let moved = other.blocks.id(&def.code).expect("the same blocks");
        assert_eq!(
            Fixtures::spelled(&other, moved),
            Fixtures::spelled(&content, id)
        );
    }
}
