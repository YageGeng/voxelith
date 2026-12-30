//! Templates that describe a whole series of blocks.
use serde_json::json;
use voxelith_core::{Content, ItemStack};

use super::Fixtures;

/// Expand nested strings before resolving block items, tags and explicit drops.
#[test]
fn variants_expand_every_string() {
    let dir = Fixtures::pack();
    let textures = dir.path().join("test/textures");
    std::fs::create_dir(&textures).unwrap();
    for name in ["wool_red.png", "wool_sky.png"] {
        std::fs::write(textures.join(name), []).unwrap();
    }
    // Two drops distinguish the explicit table from the default self drop.
    Fixtures::write(
        &dir,
        "blocks/wool",
        r#"{"variants":["red","sky"],"code":"wool-{variant}","solid":true,
            "textures":{"all":"wool_{variant}"},"tags":["{variant}-{variant}"],
            "drops":[{"item":"wool-{variant}","count":[2,2],"chance":1}]}"#,
    );

    let content = Content::load(dir.path()).unwrap();
    assert_eq!(
        content.blocks.codes(),
        ["core:air", "test:wool-red", "test:wool-sky"]
    );
    assert_eq!(content.items.codes(), ["test:wool-red", "test:wool-sky"]);
    for (code, texture, tag) in [
        ("test:wool-red", "wool_red.png", "red-red"),
        ("test:wool-sky", "wool_sky.png", "sky-sky"),
    ] {
        let id = content.blocks.id(code).unwrap();
        let block = content.blocks.def(id).unwrap();
        let item = content.items.id(code).unwrap();
        let def = content.items.def(item).unwrap();
        assert_eq!(def.block, Some(id));
        assert_eq!(&*def.tags, &[content.items.tag(tag).unwrap()]);
        assert_eq!(block.mining.drops.len(), 1);
        assert_eq!(block.mining.drops[0].item, item);
        assert_eq!(block.mining.drops[0].count, 2..=2);
        assert!(
            block
                .art
                .textures
                .iter()
                .all(|face| face.path().ends_with(texture))
        );
    }
}

/// A variant can change any value of the template, and add one after the last of a list.
#[test]
fn variants_change_single_values() {
    let dir = Fixtures::crafting();
    let shelf = json!({
        "code": "shelf-{variant}", "solid": true, "textures": {"all": "rock"},
        "variants": {
            "bare": {},
            "full": {
                "hardness": 2, "tags": ["{variant}"],
                "drops[0].count": [4, 4],
                "drops[1]": {"item": "axe", "count": [1, 1], "chance": 1}
            }
        },
        "drops": [{"item": "andesite", "count": [2, 2], "chance": 1}]
    });
    Fixtures::write(&dir, "blocks/shelf", &shelf);
    let content = Content::load(dir.path()).unwrap();
    for (code, hardness, counts) in
        [("bare", 1., &[2][..]), ("full", 2., &[4, 1])]
    {
        let def =
            Fixtures::block(&content.blocks, &format!("test:shelf-{code}"));
        assert_eq!(def.mining.hardness, hardness);
        let drops = def.mining.drops.iter().map(|it| *it.count.start());
        assert_eq!(drops.collect::<Vec<_>>(), counts);
    }
    assert!(content.items.tag("full").is_some());

    // Wherever the template has nothing to change, the key is a mistake.
    for (key, value, place, word) in [
        (
            "shape.boxes[7]",
            json!([0, 0, 0, 1, 1, 1]),
            "variants.full",
            "no place",
        ),
        ("drops[2]", json!({}), "variants.full", "no place drops[2]"),
        ("solid", json!("yes"), "solid", "boolean"),
        ("sold", json!(true), "sold", "unknown field"),
    ] {
        let mut shelf = shelf.clone();
        shelf["variants"]["full"] = json!({key: value});
        Fixtures::write(&dir, "blocks/shelf", &shelf);
        let error = Content::load(dir.path()).unwrap_err().to_string();
        assert!(
            error.contains(&format!("blocks/shelf.json#full at {place}: "))
                && error.contains(word),
            "{error}"
        );
    }
}

/// Reject invalid templates at the original file and the exact offending field.
#[test]
fn variant_errors_name_their_field() {
    let dir = Fixtures::crafting();
    let template = "wool-{variant}";
    // Wrong types are rejected by Serde, names and placeholders by the loader.
    for (variants, code, expected) in [
        (json!([]), template, "variants"),
        (json!(null), template, "variants"),
        (json!(["red", "red"]), template, "variants[1]"),
        (json!(["Red"]), template, "variants[0]"),
        (json!([""]), template, "variants[0]"),
        (json!(["red", 1]), template, "variants[1]"),
        (json!(["red"]), "wool", "code"),
    ] {
        let block = json!({
            "variants": variants, "code": code, "solid": true,
            "textures": {"all": "rock"}
        });
        Fixtures::write(&dir, "blocks/wool", &block);
        Fixtures::rejected(&dir, "blocks/wool", expected, &[]);
    }
}

/// Never register a literal placeholder as an ordinary block ID.
#[test]
fn variant_placeholder_requires_names() {
    let dir = Fixtures::crafting();
    Fixtures::write(
        &dir,
        "blocks/wool",
        r#"{"code":"wool-{variant}","solid":true,"textures":{"all":"rock"}}"#,
    );
    Fixtures::rejected(&dir, "blocks/wool", "code", &[]);
}

/// Duplicate keys must fail before a map can silently discard the first value.
#[test]
fn variant_templates_reject_duplicate_fields() {
    let dir = Fixtures::crafting();
    for (key, fields) in [
        ("solid", r#""solid":false,"textures":{"all":"rock"}"#),
        (
            "variants",
            r#""variants":["blue"],"textures":{"all":"rock"}"#,
        ),
        ("all", r#""textures":{"all":"missing","all":"rock"}"#),
    ] {
        // Raw text keeps duplicate keys intact until the public loader reads them.
        let block = format!(
            r#"{{"variants":["red"],"code":"wool-{{variant}}","solid":true,
            {fields}}}"#
        );
        Fixtures::write(&dir, "blocks/wool", block);
        let error = Content::load(dir.path()).unwrap_err().to_string();
        let reason = format!("duplicate field `{key}` at line 2");
        assert!(
            error.contains("blocks/wool.json") && error.contains(&reason),
            "{error}"
        );
    }
}

/// A broken template must point to the malformed value or trailing input.
#[test]
fn variant_json_errors_keep_source_positions() {
    let dir = Fixtures::crafting();
    for (tail, expected) in [
        (r#""textures":{"all":"rock"}} !"#, "."),
        (r#""textures":{"all":}}"#, "textures.all"),
    ] {
        let block = format!(
            r#"{{"variants":["red"],"code":"wool-{{variant}}","solid":true,
{tail}"#
        );
        Fixtures::write(&dir, "blocks/wool", block);
        Fixtures::rejected(
            &dir,
            "blocks/wool",
            expected,
            &["at line 2 column"],
        );
    }
}

/// Identify the second expansion when only its texture is missing.
#[test]
fn variant_error_names_the_variant() {
    let dir = Fixtures::crafting();
    let red = dir.path().join("test/textures/wool_red.png");
    std::fs::write(red, []).unwrap();
    Fixtures::write(
        &dir,
        "blocks/wool",
        r#"{"variants":["red","sky"],"code":"wool-{variant}","solid":true,
            "textures":{"all":"wool_{variant}"}}"#,
    );
    let error = Content::load(dir.path()).unwrap_err().to_string();
    let place = "blocks/wool.json#sky at textures.all: ";
    assert!(error.contains(place), "{error}");
}

/// Let the shared item registry reject a collision with a plain block.
#[test]
fn variant_code_collision_is_rejected() {
    let dir = Fixtures::crafting();
    Fixtures::write(
        &dir,
        "blocks/plain",
        r#"{"code":"wool-red","solid":true,"textures":{"all":"rock"}}"#,
    );
    Fixtures::write(
        &dir,
        "blocks/wool",
        r#"{"variants":["red"],"code":"wool-{variant}","solid":true,
            "textures":{"all":"rock"}}"#,
    );
    let error = Content::load(dir.path()).unwrap_err().to_string();
    let words = ["blocks/wool.json#red at code: ", "test:wool-red"];
    assert!(words.iter().all(|word| error.contains(word)), "{error}");
}

/// Every variant occurs in every rock, and each of them can still change single values.
#[test]
fn variants_occur_in_every_rock() {
    let dir = Fixtures::crafting();
    let mut ore = json!({
        "variants": {"poor": {}, "rich": {"drops[0].count": [6, 6]}},
        "rocks": ["rock", "slate"], "code": "ore-{variant}-{rock}",
        "solid": true, "no_item": true, "textures": {"all": "rock"},
        "drops": [{"item": "andesite", "count": [3, 3], "chance": 1}]
    });
    Fixtures::write(&dir, "blocks/ore", &ore);
    let content = Content::load(dir.path()).unwrap();
    for (code, count) in [
        ("poor-rock", 3),
        ("rich-rock", 6),
        ("poor-slate", 3),
        ("rich-slate", 6),
    ] {
        let def = Fixtures::block(&content.blocks, &format!("test:ore-{code}"));
        assert_eq!(def.mining.drops[0].count, count..=count, "{code}");
    }
    // Rocks do not need any variants.
    let wall = json!({"rocks": ["rock"], "code": "wall-{rock}", "solid": true,
        "textures": {"all": "{rock}"}});
    Fixtures::write(&dir, "blocks/wall", &wall);
    let content = Content::load(dir.path()).unwrap();
    assert!(content.blocks.id("test:wall-rock").is_some());

    for (key, value, place) in [
        ("rocks", json!([]), "rocks"),
        ("rocks", json!(["rock", "rock"]), "rocks[1]"),
        ("rocks", json!(["Rock"]), "rocks[0]"),
        ("rocks", json!(null), "rocks"),
        ("code", json!("ore-{variant}"), "code"),
    ] {
        let old = ore[key].take();
        ore[key] = value;
        Fixtures::write(&dir, "blocks/ore", &ore);
        Fixtures::rejected(&dir, "blocks/ore", place, &[]);
        ore[key] = old;
    }
    ore.as_object_mut().unwrap().remove("rocks");
    Fixtures::write(&dir, "blocks/ore", &ore);
    let error = Content::load(dir.path()).unwrap_err().to_string();
    assert!(error.contains("{rock}"), "{error}");
}

/// One file can describe a whole series of items as well, each with values of its own.
#[test]
fn items_have_variants() {
    let dir = Fixtures::crafting();
    let ore = json!({
        "code": "ore-{variant}", "texture": "rock", "tags": ["ores"],
        "crushes": {"item": "dust", "count": 1},
        "variants": {"poor": {}, "rich": {"crushes.count": 3}}
    });
    Fixtures::write(&dir, "items/ore", &ore);
    let dust = json!({"code": "dust", "texture": "rock"});
    Fixtures::write(&dir, "items/dust", dust);
    let content = Content::load(dir.path()).unwrap();
    let items = &content.items;
    let dust = items.id("test:dust").unwrap();
    for (code, count) in [("test:ore-poor", 1), ("test:ore-rich", 3)] {
        assert_eq!(Fixtures::item(items, code).crushes, Some((dust, count)));
    }
    for (field, value, place, words) in [
        ("variants", json!([]), "variants", "at least one name"),
        ("code", json!("ore"), "code", "{variant}"),
        (
            "crushes",
            json!({"item": "dust", "count": 65}),
            "crushes.count",
            "one nonempty stack",
        ),
        (
            "crushes",
            json!({"item": "ore-rich", "count": 1}),
            "crushes.item",
            "leaves alone",
        ),
    ] {
        Fixtures::change(&dir, "items/ore", field, value);
        let file = match place {
            "crushes.count" | "crushes.item" => "items/ore.json#poor",
            _ => "items/ore",
        };
        let error = Content::load(dir.path()).unwrap_err().to_string();
        assert!(error.contains(file) && error.contains(words), "{error}");
        assert!(error.contains(&format!("at {place}")), "{error}");
        Fixtures::write(&dir, "items/ore", &ore);
    }
}

/// One recipe and one station crush every piece of a group, each into what it holds. Neither
/// leaves out a piece that no hammer can crush.
#[test]
fn one_file_crushes_a_whole_group() {
    let dir = Fixtures::crafting();
    let ore = json!({
        "code": "ore-{variant}", "texture": "rock", "tags": ["ores"],
        "crushes": {"item": "dust", "count": 1},
        "variants": {"poor": {}, "rich": {"crushes.count": 3}}
    });
    Fixtures::write(&dir, "items/ore", ore);
    let dust = json!({"code": "dust", "texture": "rock"});
    Fixtures::write(&dir, "items/dust", dust);
    let recipe = json!({
        "ingredients": [{"tag": "ores"}, {"tool": "axe", "tier": 2}],
        "crushes": true
    });
    Fixtures::write(&dir, "recipes/crush", &recipe);
    let station = json!({
        "station": "andesite", "input": {"tag": "ores", "count": 1},
        "tool": {"tool": "axe"}, "crushes": true, "seconds": 1
    });
    Fixtures::write(&dir, "processing/crush", &station);
    let content = Content::load(dir.path()).unwrap();
    let item = |code: &str| content.items.id(&format!("test:{code}")).unwrap();
    let made: Vec<_> =
        content.recipes.all().iter().map(|it| it.output).collect();
    assert_eq!(made, [(item("dust"), 1), (item("dust"), 3)]);
    let [process] = content.processing.all() else {
        panic!("one process for all");
    };
    let stack = |code| ItemStack::fresh(item(code), 1, &content).unwrap();
    let rich = stack("ore-rich");
    let products = process.products(Some(&rich), &content);
    assert_eq!((products[0].item, products[0].count), (item("dust"), 3));
    assert!(process.is_wielded(Some(&stack("axe")), &content.items));
    for other in [None, Some(&rich)] {
        assert!(!process.is_wielded(other, &content.items));
    }
    // Half a rule is no rule.
    for (file, body, field, value, place) in [
        (
            "recipes/crush",
            &recipe,
            "output",
            json!({"item": "dust", "count": 1}),
            "crushes",
        ),
        (
            "recipes/crush",
            &recipe,
            "ingredients",
            json!(["dust"]),
            "ingredients",
        ),
        // Only one of two pieces would give anything.
        (
            "recipes/crush",
            &recipe,
            "ingredients",
            json!(["ore-poor", {"item": "ore-rich", "count": 2}]),
            "ingredients",
        ),
        ("processing/crush", &station, "tool", json!("dust"), "tool"),
        (
            "processing/crush",
            &station,
            "outputs",
            json!([{"item": "dust", "count": 1}]),
            "outputs",
        ),
        (
            "processing/crush",
            &station,
            "input",
            json!({"tag": "ores", "count": 2}),
            "crushes",
        ),
    ] {
        Fixtures::change(&dir, file, field, value);
        Fixtures::rejected(dir.path(), file, place, &["expected"]);
        Fixtures::write(&dir, file, body);
    }
    // Two paths that are the same leave no doubt about who wins.
    let old = std::fs::read_to_string(dir.path().join("test/items/ore.json"));
    for (one, other) in [
        ("crushes.count", "crushes.count"),
        ("crushes.count", "crushes[count]"),
        ("tags[0]", "tags[00]"),
    ] {
        let twice = r#"{"code":"ore-{variant}","texture":"rock",
            "tags":["ores"],"crushes":{"item":"dust","count":1},
            "variants":{"poor":{"ONE":4,"OTHER":7}}}"#;
        let twice = twice.replace("ONE", one).replace("OTHER", other);
        Fixtures::write(&dir, "items/ore", twice);
        let error = Content::load(dir.path()).unwrap_err().to_string();
        let words = format!("duplicate path {other}");
        assert!(error.contains(&words), "{error}");
    }
    for path in ["tags/00", "tags[{variant}]"] {
        let ore = r#"{"code":"ore-{variant}","texture":"rock",
            "tags":["ores"],"crushes":{"item":"dust","count":1},
            "variants":{"0":{"tags[0]":"one","OTHER":"two"}}}"#;
        Fixtures::write(&dir, "items/ore", ore.replace("OTHER", path));
        let error = Content::load(dir.path()).unwrap_err().to_string();
        assert!(error.contains("neither a slash"), "{error}");
    }
    Fixtures::write(&dir, "items/ore", old.unwrap());
    let two = json!({"tool": "axe", "count": 2});
    Fixtures::change(&dir, "processing/crush", "tool", two);
    let words = &["one"];
    let error = Content::load(dir.path()).unwrap_err().to_string();
    assert!(error.contains("processing/crush.json at tool"), "{error}");
    assert!(words.iter().all(|word| error.contains(word)), "{error}");
    Fixtures::write(&dir, "processing/crush", &station);
    let odd = json!({"code": "pebble", "texture": "rock", "tags": ["ores"]});
    Fixtures::write(&dir, "items/pebble", odd);
    let words = &["no hammer", "pebble"];
    Fixtures::rejected(dir.path(), "recipes/crush", "crushes", words);
}

/// A recipe has no code of its own, so the error names the output, which has to differ.
#[test]
fn recipes_differ_in_their_output() {
    let dir = Fixtures::crafting();
    let recipe = json!({
        "variants": ["one", "two"], "ingredients": ["axe"],
        "output": {"item": "andesite", "count": 1}
    });
    Fixtures::write(&dir, "recipes/twins", recipe);
    let words = &["{variant}"];
    Fixtures::rejected(&dir, "recipes/twins", "output.item", words);
}
