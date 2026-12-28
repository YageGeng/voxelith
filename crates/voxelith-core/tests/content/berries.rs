//! Berry bushes: both forms name each other, and cuttings judge the climate by them.
use serde_json::{Value, json};
use voxelith_core::{
    BlockDef, BlockSupport, Climate, Content, Regrowth, ToolKind,
};

use super::Fixtures;

impl Fixtures {
    /// Give the test pack two kinds of berries, and a cutting of the first one.
    fn orchard() -> tempfile::TempDir {
        let dir = Self::plants();
        std::fs::write(dir.path().join("test/textures/fruit.png"), [])
            .expect("write texture");
        for kind in ["red", "blue"] {
            let fruit = json!({"code": kind, "texture": "fruit"});
            Self::write(&dir, &format!("items/{kind}"), fruit);
            let green = json!({
                "ripe": format!("{kind}-ripe"), "fruit": kind,
                "count": [2, 4], "months": [5, 6],
                "habitat": {"temperature": [4, 18], "min_rain": 0.35}
            });
            let bush = format!("{kind}-bush");
            let ripe = format!("{kind}-ripe");
            for (code, plant) in [
                (&bush, json!({"berry": green})),
                (&ripe, json!({"picked_into": bush})),
            ] {
                let bush = json!({
                    "shape": {"plant": [1, 0, 1, 15, 14, 15]},
                    "solid": false, "support": "below", "models": ["leaf"],
                    "plant": plant
                });
                Self::write_block(&dir, code, bush);
            }
        }
        let cutting = json!({
            "shape": {"plant": [3, 0, 3, 13, 7, 13]}, "solid": false,
            "support": {"below_tag": "soil"}, "models": ["leaf"],
            "plant": {"regrows": {
                "into": "red-bush", "days": [10, 14], "withers_into": "plant"
            }}
        });
        Self::write_block(&dir, "red-cutting", cutting);
        Self::change(&dir, "blocks/rock", "tags", json!(["soil"]));
        dir
    }

    /// Set one entry of the berry of the red bush.
    fn change_berry(dir: &tempfile::TempDir, field: &str, value: Value) {
        let mut berry = json!({
            "ripe": "red-ripe", "fruit": "red", "count": [2, 4],
            "months": [5, 6],
            "habitat": {"temperature": [4, 18], "min_rain": 0.35}
        });
        let entries = berry.as_object_mut().expect("an object");
        entries.insert(field.into(), value);
        Self::change(dir, "blocks/red-bush", "plant.berry", berry);
    }
}

/// Both forms share one berry, and a cutting stands on everything with the tag.
#[test]
fn bushes_name_each_other() {
    let dir = Fixtures::orchard();
    let blocks = Fixtures::load(dir.path()).expect("orchard");
    let id = |code: &str| blocks.id(code).expect(code);
    for kind in ["red", "blue"] {
        let [green, ripe] =
            ["bush", "ripe"].map(|form| id(&format!("test:{kind}-{form}")));
        let berry = blocks.berry(green).expect("green bush");
        assert_eq!((berry.green, berry.ripe), (green, ripe));
        assert_eq!(Some(berry), blocks.berry(ripe));
    }
    let cutting = Fixtures::block(&blocks, "test:red-cutting");
    let soil = BlockSupport::BelowAny(Box::new([id("test:andesite")]));
    assert_eq!(cutting.support, Some(soil));
}

/// Bushes of two berries that point at each other are reported, whichever is wrong.
#[test]
fn crossed_bushes_rejected() {
    // Both green bushes claim the same ripe one. The blue one comes first.
    let dir = Fixtures::orchard();
    Fixtures::change_berry(&dir, "ripe", json!("blue-ripe"));
    Fixtures::rejected(
        &dir,
        "blocks/red-bush",
        "plant.berry.ripe",
        &["another berry"],
    );
    // Both ripe bushes return to the other green one.
    let dir = Fixtures::orchard();
    Fixtures::change(&dir, "blocks/red-ripe", "plant.picked_into", "blue-bush");
    Fixtures::change(&dir, "blocks/blue-ripe", "plant.picked_into", "red-bush");
    let words = ["test:blue-bush"];
    Fixtures::rejected(&dir, "blocks/blue-ripe", "plant.picked_into", &words);
    // A ripe bush without a way back, and one that nothing ripens into.
    let dir = Fixtures::orchard();
    Fixtures::change(&dir, "blocks/red-ripe", "plant.picked_into", Value::Null);
    let words = ["test:red-bush"];
    Fixtures::rejected(&dir, "blocks/red-ripe", "plant.picked_into", &words);
    let dir = Fixtures::orchard();
    Fixtures::change(&dir, "blocks/plant", "plant.picked_into", "red-bush");
    let words = ["does not ripen"];
    Fixtures::rejected(&dir, "blocks/plant", "plant.picked_into", &words);
}

/// Every field of a berry is checked, and so is the target of a cutting.
#[test]
fn malformed_berries_rejected() {
    let habitat = |temperature: [f32; 2], rain: f32| json!({"temperature": temperature, "min_rain": rain});
    for (field, value, key) in [
        ("months", json!([6, 5]), "plant.berry.months"),
        ("months", json!([0, 5]), "plant.berry.months"),
        ("months", json!([5, 13]), "plant.berry.months"),
        ("count", json!([0, 2]), "plant.berry.count"),
        ("count", json!([4, 2]), "plant.berry.count"),
        ("fruit", json!("missing"), "plant.berry.fruit"),
        ("ripe", json!("missing"), "plant.berry.ripe"),
        ("habitat", habitat([18., 4.], 0.3), "plant.berry.habitat"),
        ("habitat", habitat([4., 18.], 1.5), "plant.berry.habitat"),
    ] {
        let dir = Fixtures::orchard();
        Fixtures::change_berry(&dir, field, value);
        Fixtures::rejected(&dir, "blocks/red-bush", key, &[]);
    }
    for (into, dead, key) in [
        ("red-ripe", "plant", "plant.regrows.into"),
        ("plant", "plant", "plant.regrows.into"),
        ("red-bush", "missing", "plant.regrows.withers_into"),
    ] {
        let dir = Fixtures::orchard();
        let growth =
            json!({"into": into, "days": [10, 14], "withers_into": dead});
        Fixtures::change(&dir, "blocks/red-cutting", "plant.regrows", growth);
        Fixtures::rejected(&dir, "blocks/red-cutting", key, &[]);
    }
    let dir = Fixtures::orchard();
    let nothing = json!({"below_tag": "nothing"});
    Fixtures::change(&dir, "blocks/red-cutting", "support", nothing);
    let key = "support.below_tag";
    Fixtures::rejected(&dir, "blocks/red-cutting", key, &[]);
}

/// World generation reads how much every wild plant feeds, straight from the items.
#[test]
fn wild_plants_know_how_much_they_feed() {
    let content = Fixtures::bundled();
    for (name, food) in [
        // Three berries on average, whatever the form of the bush.
        ("berry-bush-blueberry", 300.),
        ("berry-bush-blueberry-ripe", 300.),
        ("berry-bush-strawberry", 240.),
        ("mushroom-bolete", 120.),
        // The root comes out with the stub.
        ("cattail-lower", 80.),
        ("cattail-cut", 80.),
        ("reed-lower", 0.),
        ("granite", 0.),
    ] {
        let block = Fixtures::block(&content.blocks, &format!("base:{name}"));
        assert_eq!(
            block.plant.as_ref().map_or(0., |it| it.food),
            food,
            "{name}"
        );
    }
}

/// The shipped berries have the numbers of the design.
#[test]
fn shipped_berries_follow_the_table() {
    let content = Fixtures::bundled();
    let blocks = &content.blocks;
    for (name, satiety, months, temperature, rain) in [
        ("strawberry", 80., 5..=6, [4., 18.], 0.35),
        ("blueberry", 100., 7..=8, [-12., 20.], 0.3),
        ("lingonberry", 90., 8..=10, [-8., 5.], 0.3),
        ("acerola", 110., 4..=10, [17., 40.], 0.3),
    ] {
        let id = blocks.id(&format!("base:berry-bush-{name}")).expect(name);
        let berry = blocks.berry(id).expect(name);
        assert_eq!(berry.months, months, "{name}");
        assert_eq!(berry.count, 2..=4, "{name}");
        assert_eq!(berry.habitat.temperature, temperature, "{name}");
        assert_eq!(berry.habitat.min_rain, rain, "{name}");
        let fruit = content.items.def(berry.fruit).expect(name);
        assert_eq!(fruit.code, format!("base:{name}"));
        let food = fruit.food.expect("edible");
        let bite = food.plain().and_then(|food| food.satiety);
        assert_eq!((bite, food.fresh_hours), (Some(satiety), 72.), "{name}");

        // Either form gives two cuttings to a knife, and otherwise at most a stick.
        let cutting = format!("base:{name}-cutting");
        for bush in [berry.green, berry.ripe] {
            let drops = &blocks.def(bush).expect(name).mining.drops;
            for tool in [None, Some(ToolKind::Axe), Some(ToolKind::Knife)] {
                let paid: Vec<_> = drops
                    .iter()
                    .filter(|entry| entry.applies(tool))
                    .map(|entry| {
                        let item = content.items.def(entry.item).unwrap();
                        (item.code.as_str(), entry.count.clone(), entry.chance)
                    })
                    .collect();
                let expected = if tool == Some(ToolKind::Knife) {
                    (cutting.as_str(), 2..=2, 1.)
                } else {
                    ("base:stick", 1..=1, 0.5)
                };
                assert_eq!(paid, [expected], "{name} {tool:?}");
            }
        }
        let def = Fixtures::block(blocks, &cutting);
        let growth = def.regrows().expect("cutting");
        assert_eq!((growth.into, growth.days), (berry.green, [10., 14.]));
        // Snow covers what a player can simply build over, which a cutting is not.
        assert!(!def.buriable());
    }
}

/// The climate alone decides about a cutting, including the bounds of the range.
#[test]
fn cuttings_judge_the_climate() {
    let content = Fixtures::bundled();
    let blocks = &content.blocks;
    let growth = |code| Fixtures::block(blocks, code).regrows().expect(code);
    let cutting = growth("base:strawberry-cutting");
    let dead = blocks.id("base:dead-bush");
    for (temperature, rain, climate) in [
        (4., 0.35, Climate::Suitable),
        (18., 1., Climate::Suitable),
        (3.5, 1., Climate::TooCold),
        (18.5, 0., Climate::TooHot),
        (10., 0.34, Climate::TooDry),
    ] {
        assert_eq!(cutting.climate(blocks, temperature, rain), climate);
        let outcome = cutting.outcome(climate);
        let grows = climate == Climate::Suitable;
        let expected = if grows { Some(cutting.into) } else { dead };
        assert_eq!(Some(outcome), expected, "{climate:?}");
    }
    // A stub comes back wherever the plant stood before.
    let stub = growth("base:reed-cut");
    assert_eq!(stub.climate(blocks, -40., 0.), Climate::Suitable);
    let Regrowth { into, .. } = stub;
    assert_eq!(stub.outcome(Climate::TooDry), into);
}

/// A client renumbers the berries, and drops one that its server lacks a part of.
#[test]
fn berries_survive_negotiation() {
    let content = Fixtures::bundled();
    // The items of blocks come first, in the order of the blocks.
    let mut item_codes = content.items.codes();
    let prefix = content
        .items
        .iter()
        .take_while(|(_, def)| def.block.is_some())
        .count();
    item_codes[..prefix].reverse();
    let mut codes = content.blocks.codes();
    codes[1..].reverse();
    let negotiated = |blocks: &[String], items: &[String]| -> Content {
        content.reordered(blocks, items).expect("known codes")
    };
    let green = "base:berry-bush-acerola";
    let berry = |content: &Content| {
        Fixtures::block(&content.blocks, green).berry().cloned()
    };
    let full = negotiated(&codes, &item_codes);
    let found = berry(&full).expect("acerola");
    assert_eq!(full.blocks.id(green), Some(found.green));
    let ripe = full.blocks.id("base:berry-bush-acerola-ripe");
    assert_eq!(ripe, Some(found.ripe));
    assert_eq!(full.items.id("base:acerola"), Some(found.fruit));
    let cutting = Fixtures::block(&full.blocks, "base:acerola-cutting");
    let growth = cutting.regrows().expect("cutting");
    assert_eq!(growth.into, found.green);
    assert_eq!(growth.withers_into, full.blocks.id("base:dead-bush"));

    let ripe = "base:berry-bush-acerola-ripe";
    codes.retain(|code| code != ripe);
    item_codes.retain(|code| code != ripe);
    assert_eq!(berry(&negotiated(&codes, &item_codes)), None);
}

/// Any count that a pack may write feeds as much as its mean.
#[test]
fn large_counts_keep_their_mean() {
    let dir = Fixtures::orchard();
    let food = json!({
        "category": "fruit", "satiety": 2, "fresh_hours": 1, "rot_hours": 1,
        "rots_into": "blue"
    });
    Fixtures::change(&dir, "items/red", "food", food);
    let max = u16::MAX;
    Fixtures::change_berry(&dir, "count", json!([max - 1, max]));
    let blocks = Fixtures::load(dir.path()).expect("legal counts");
    let bush = Fixtures::block(&blocks, "test:red-bush");
    let feeds = bush.plant.as_ref().unwrap().food;
    assert!((feeds - (2. * f32::from(max) - 1.)).abs() < 1.);
}

/// A server without a fruit or a root leaves less to eat, and its plants know it.
#[test]
fn food_follows_the_items_of_a_server() {
    let content = Fixtures::bundled();
    let food = |content: &Content, code: &str| {
        let plant = Fixtures::block(&content.blocks, code).plant.as_ref();
        plant.expect(code).food
    };
    for (item, plants) in [
        (
            "base:strawberry",
            [
                "base:berry-bush-strawberry",
                "base:berry-bush-strawberry-ripe",
            ],
        ),
        (
            "base:cattail-root",
            ["base:cattail-lower", "base:cattail-cut"],
        ),
    ] {
        let mut items = content.items.codes();
        items.retain(|code| code != item);
        let other = content
            .reordered(&content.blocks.codes(), &items)
            .expect("known codes");
        for code in plants {
            assert!(food(&content, code) > 0., "{code}");
            assert_eq!(food(&other, code), 0., "{code} without {item}");
        }
        // Everything else feeds as before.
        for (id, def) in other.blocks.iter() {
            if !plants.contains(&def.code.as_str()) {
                let old = content.blocks.def(id).expect("the same blocks");
                let feeds =
                    |def: &BlockDef| def.plant.as_ref().map(|it| it.food);
                assert_eq!(feeds(def), feeds(old), "{}", def.code);
            }
        }
    }
}

/// A plant also feeds nobody any more once the block of its stub or its ripe form is gone,
/// whether the blocks are reordered alone or along with the items.
#[test]
fn food_needs_the_other_blocks() {
    let content = Fixtures::bundled();
    for (gone, plant) in [
        ("base:cattail-cut", "base:cattail-lower"),
        (
            "base:berry-bush-blueberry-ripe",
            "base:berry-bush-blueberry",
        ),
    ] {
        let mut codes = content.blocks.codes();
        codes.retain(|code| code != gone);
        let alone = content.blocks.reordered(&codes).expect("known codes");
        // Some of these blocks are items as well.
        let mut items = content.items.codes();
        items.retain(|code| code != gone);
        let both = content.reordered(&codes, &items);
        for blocks in [&alone, &both.expect("known codes").blocks] {
            let food =
                |def: &BlockDef| def.plant.as_ref().map_or(0., |it| it.food);
            assert!(food(Fixtures::block(&content.blocks, plant)) > 0.);
            assert_eq!(food(Fixtures::block(blocks, plant)), 0., "{plant}");
            // The other plants keep what they had.
            let other = "base:berry-bush-acerola";
            assert_eq!(
                food(Fixtures::block(blocks, other)),
                food(Fixtures::block(&content.blocks, other))
            );
        }
    }
}
