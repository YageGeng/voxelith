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

/// Two peers agree wherever their packs lie, and whatever only one of them reads. Any rule
/// that differs shows, even though all codes are the same.
#[test]
fn fingerprints_tell_rules_apart() {
    use std::fs;
    let make = |directory: &str, block: &str| {
        let dir = tempfile::tempdir().unwrap();
        let pack = dir.path().join(directory);
        for name in ["blocks", "lang", "textures"] {
            fs::create_dir_all(pack.join(name)).unwrap();
        }
        fs::write(pack.join("pack.json"), r#"{"id":"test"}"#).unwrap();
        fs::write(pack.join("blocks/rock.json"), block).unwrap();
        fs::write(pack.join("textures/rock.png"), directory).unwrap();
        let text = format!(r#"{{"block.test.rock":"{directory}"}}"#);
        fs::write(pack.join("lang/en_us.json"), text).unwrap();
        let content = Content::load(dir.path()).unwrap();
        assert_eq!(content.blocks.codes(), ["core:air", "test:rock"]);
        content
    };
    let rock = |hardness| {
        format!(
            "{{\"code\":\"rock\",\"solid\":true,\n\
             \"hardness\":{hardness},\"textures\":{{\"all\":\"rock\"}}}}\n"
        )
    };
    let own = make("one", &rock(1.5));
    // The directory, the pictures, the texts and the ends of the lines do not matter.
    let other = make("two", &rock(1.5).replace('\n', "\r\n"));
    assert_eq!(own.fingerprint, other.fingerprint);
    assert_ne!(own.fingerprint, make("one", &rock(2.5)).fingerprint);
    // Neither does a whole pack of texts, which has no rules at all.
    let texts = |directory: &str| {
        let dir = tempfile::tempdir().unwrap();
        for id in ["base", directory] {
            let pack = dir.path().join(id);
            let kind = if id == "base" { "blocks" } else { "lang" };
            fs::create_dir_all(pack.join(kind)).unwrap();
            fs::create_dir_all(pack.join("textures")).unwrap();
            let info = format!(r#"{{"id":"{id}"}}"#);
            fs::write(pack.join("pack.json"), info).unwrap();
            fs::write(pack.join("textures/rock.png"), "").unwrap();
        }
        fs::write(dir.path().join("base/blocks/rock.json"), rock(1.5)).unwrap();
        let lang = dir.path().join(directory).join("lang/xx.json");
        if lang.parent().unwrap().is_dir() {
            fs::write(lang, "{}").unwrap();
        }
        Content::load(dir.path()).unwrap().fingerprint
    };
    assert_eq!(texts("base"), texts("zlang"));
    // The order counts, since the first of two meals that fit is the one that comes out.
    let ordered = |ids: [&str; 2]| {
        let dir = tempfile::tempdir().unwrap();
        for (place, id) in ["first", "second"].into_iter().zip(ids) {
            let pack = dir.path().join(place);
            for name in ["blocks", "textures"] {
                fs::create_dir_all(pack.join(name)).unwrap();
            }
            let info = format!(r#"{{"id":"{id}"}}"#);
            fs::write(pack.join("pack.json"), info).unwrap();
            fs::write(pack.join("textures/rock.png"), "").unwrap();
            fs::write(pack.join("blocks/rock.json"), rock(1.5)).unwrap();
        }
        Content::load(dir.path()).unwrap().fingerprint
    };
    assert_ne!(ordered(["one", "two"]), ordered(["two", "one"]));
    // Nobody may change how it is computed without a new version of the protocol.
    assert_eq!(own.fingerprint, 1_361_728_276_018_638_287);
    let codes =
        |content: &Content| (content.blocks.codes(), content.items.codes());
    let (blocks, items) = codes(&own);
    let negotiated = own.reordered(&blocks, &items).unwrap();
    assert_eq!(negotiated.fingerprint, own.fingerprint);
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
    let content = Fixtures::bundled();
    let mut codes = content.blocks.codes();
    codes[1..].reverse();
    let reordered = Fixtures::negotiated(&content, &codes).unwrap();
    assert_eq!(reordered.codes(), codes);
    for (i, code) in codes.iter().enumerate() {
        let id = BlockId(i as u16);
        assert_eq!(reordered.id(code), Some(id));
        assert_eq!(reordered.def(id).unwrap().code, *code);
    }
    // Even a complete table is unusable if it moves air away from zero.
    codes.swap(0, 1);
    assert!(matches!(
        Fixtures::negotiated(&content, &codes),
        Err(ContentError::InvalidRegistry(_))
    ));
    codes.swap(0, 1);
    codes.push("x:nope".into());
    assert!(matches!(Fixtures::negotiated(&content, &codes),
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

/// Whatever nobody would ever read has the wrong name or lies in the wrong place, so it must
/// not vanish without a word.
#[test]
fn misplaced_files_are_named() {
    for file in [
        "blocks/stone/marble.json",
        "blocks/marble.jsn",
        "items/pick.JSON",
        "items/pick",
        "lang/en_us.txt",
        "lang/en-US.json",
        "block.json",
    ] {
        let dir = Fixtures::crafting();
        let path = dir.path().join("test").join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{}").unwrap();
        let error = Content::load(dir.path()).unwrap_err();
        let ContentError::Invalid { file: blamed, .. } = &error else {
            panic!("{file}: {error}");
        };
        // A directory is wrong as a whole.
        let blamed = std::fs::canonicalize(blamed).unwrap();
        let path = std::fs::canonicalize(path).unwrap();
        assert!(path.starts_with(&blamed), "{file}: {error}");
        assert!(!blamed.ends_with("test"), "{file}: {error}");
    }
    // Editors and version control keep their own files there, and so do authors.
    let dir = Fixtures::crafting();
    for file in ["blocks/.rock.json", ".gitignore", "README.md"] {
        std::fs::write(dir.path().join("test").join(file), "").unwrap();
    }
    Fixtures::load(dir.path()).unwrap();
}

/// Codes become keys, file names and parts of other codes, so they share a small alphabet.
/// The colon only separates them from the ID of their pack.
#[test]
fn codes_share_a_small_alphabet() {
    for name in ["", "Rock", "a:b", "a b", "a.b", "röck", "a/b"] {
        let dir = Fixtures::crafting();
        for (file, field) in [("pack", "id"), ("blocks/rock", "code")] {
            let dir = Fixtures::crafting();
            Fixtures::change(&dir, file, field, name);
            Fixtures::rejected(&dir, file, field, &["a-z"]);
        }
        Fixtures::change(&dir, "items/axe", "code", name);
        Fixtures::rejected(&dir, "items/axe", "code", &["a-z"]);
    }
    let dir = Fixtures::crafting();
    Fixtures::change(&dir, "pack", "id", "my_pack-2");
    Fixtures::change(&dir, "blocks/rock", "code", "rock_1-a");
    let blocks = Fixtures::load(dir.path()).unwrap();
    assert!(blocks.id("my_pack-2:rock_1-a").is_some());
}
