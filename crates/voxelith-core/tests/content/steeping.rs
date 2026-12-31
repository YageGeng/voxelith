//! Liquids, what carries them, and the files about what soaks in them.
use serde_json::{Value, json};
use voxelith_core::{
    ContainerMenu, GameMode, Ingredient, Inventory, InventoryAction,
};

use crate::Fixtures;

/// Every liquid of the pack fits into a bucket, stays out of the bags, and leads somewhere.
#[test]
fn shipped_liquids_are_carried() {
    let content = Fixtures::bundled();
    let items = &content.items;
    let bucket = items.id("base:bucket").unwrap();
    let liquids = items.iter().filter(|it| items.is_liquid(it.0));
    let liquids: Vec<_> = liquids.collect();
    assert_eq!(liquids.len(), 12);
    for (id, def) in liquids {
        let full = content.liquids.vessel(bucket, id).expect(&def.code);
        assert_eq!((full.liters, full.empty), (10, bucket));
        assert_eq!(content.liquids.full(full.full), Some(full));
        assert!(items.catalog().all(|it| it != id), "{}", def.code);
        let mut bags = Inventory::default();
        let picked = ContainerMenu::builder()
            .inventory(&mut bags)
            .content(&content)
            .build()
            .apply(&InventoryAction::CreativePick(id), GameMode::Creative);
        assert!(picked.is_err() && bags.cursor.is_none(), "{}", def.code);
    }
    let fresh = content.blocks.id("base:water-fresh").unwrap();
    let water = content.liquids.of_source(fresh);
    assert_eq!(water, items.id("base:liquid-water"));
    // Oak and acacia are not the only way: borax alone turns hides into leather.
    let made = |code: &str| {
        let made = items.id(&format!("base:{code}")).unwrap();
        let all = content.steeping.all().iter();
        let all = all.filter(move |it| it.output.0 == made);
        let liquid = |id| items.def(id).unwrap().code.as_str();
        all.map(|it| (liquid(it.liquid.0), it.goods.unwrap().item))
            .collect::<Vec<_>>()
    };
    let item = |code: &str| {
        Ingredient::Item(items.id(&format!("base:{code}")).unwrap())
    };
    let borax = "base:liquid-borax-solution";
    assert!(made("soaked-hide").contains(&(borax, item("raw-hide"))));
    assert!(made("leather").contains(&(borax, item("scraped-hide"))));
}

/// Files that contradict themselves or each other name the field that is wrong.
#[test]
fn impossible_barrels_are_refused() {
    let bad: [(&str, &str, Value, &str); 20] = [
        ("steeping/leather", "liquid.item", json!("lime"), "liquid"),
        // Milk that has gone off is still in the barrel.
        ("items/liquid-milk", "food.rots_into", json!("rot"), "food"),
        (
            "liquids/milk",
            "vessels.0.full",
            json!("liquid-water"),
            "vessels",
        ),
        // Only one liquid comes out of a lake.
        (
            "liquids/weak-tannin",
            "source",
            json!("water-fresh"),
            "source",
        ),
        (
            "steeping/leather",
            "liquid.count",
            json!(51),
            "liquid.count",
        ),
        ("steeping/leather", "liquid.count", json!(0), "liquid.count"),
        ("steeping/leather", "goods", json!("iron-pickaxe"), "goods"),
        ("steeping/leather", "goods", json!("liquid-milk"), "goods"),
        ("steeping/leather", "goods", json!("nothing"), "goods"),
        ("steeping/leather", "hours", json!(0), "hours"),
        (
            "steeping/leather",
            "output.item",
            json!("crock-meal"),
            "output",
        ),
        // Carrots already become pickles in the same liquid.
        ("steeping/salted-meat", "goods", json!("carrot"), "goods"),
        // A liquid neither grows nor shrinks, and never stays what it is.
        ("steeping/brine", "output.count", json!(4), "output.count"),
        (
            "steeping/brine",
            "output.item",
            json!("liquid-water"),
            "output",
        ),
        ("steeping/butter", "hours", Value::Null, "hours"),
        ("liquids/milk", "liquid", json!("milk-bowl"), "liquid"),
        ("liquids/milk", "vessels", json!([]), "vessels"),
        ("liquids/milk", "source", json!("stone-blank"), "source"),
        (
            "liquids/milk",
            "vessels.0.liters",
            json!(9),
            "vessels.liters",
        ),
        (
            "liquids/milk",
            "vessels.0.full",
            json!("bucket-mead"),
            "vessels.full",
        ),
    ];
    for (file, field, value, place) in bad {
        let change = [(file, field, value.clone())];
        let error = Fixtures::shipped_with(&change);
        let error = error.expect_err(&format!("{file} {field} {value}"));
        let error = error.to_string();
        assert!(
            error.contains(&format!("{file}.json at {place}")),
            "{field}: {error}"
        );
    }
    let pot = json!({"empty": "cooking-pot", "full": "clay", "liters": 6});
    for (file, field, value, place) in [
        ("liquids/water", "vessels.1", pot, "liquids at vessels"),
        (
            "hearths/fire",
            "pot.brine.pot",
            json!("bucket"),
            "liquids at vessels",
        ),
        (
            "hearths/fire",
            "pot.brine.pot",
            json!("liquid-water"),
            "fire.json at pot.brine.pot",
        ),
        // Nobody can hold a liquid without a vessel.
        (
            "recipes/leather-belt",
            "output.item",
            json!("liquid-water"),
            "leather-belt.json at output.item",
        ),
        (
            "steeping/lime-water",
            "goods",
            json!("cooking-pot-brine"),
            "steeping at goods",
        ),
        // A click would empty the bucket instead.
        (
            "steeping/lime-water",
            "goods",
            json!("bucket-water"),
            "steeping at goods",
        ),
    ] {
        let error = Fixtures::shipped_with(&[(file, field, value)]);
        let error = error.expect_err(file).to_string();
        assert!(error.contains(place), "{error}");
    }
    // Ten batches in a barrel would need more than a stack can ever count.
    for (item, part) in [("lime", "goods"), ("leather", "output")] {
        let file = if part == "goods" {
            "lime-water"
        } else {
            "leather"
        };
        let (stack, file) =
            (format!("items/{item}"), format!("steeping/{file}"));
        let count = format!("{part}.count");
        let change = [
            (&*stack, "max_stack", json!(60000)),
            (&*file, &*count, json!(60000)),
        ];
        let error = Fixtures::shipped_with(&change).expect_err(item);
        assert!(error.to_string().contains(&count), "{error}");
    }
    // Not even as something that goes on under another name.
    for (file, field, value, place) in [
        ("metals/tin", "bits", json!("liquid-water"), "bits"),
        ("blocks/planks", "tags", json!(["liquid"]), "tags"),
        ("items/wooden-pan-sand", "tags", json!(["liquid"]), "tags"),
        // Only dry land has barrels, and nothing runs through one.
        ("blocks/barrel", "water", json!("holds"), "craft.barrel"),
        (
            "blocks/barrel",
            "craft.duct",
            json!("gutter"),
            "craft.barrel",
        ),
        ("blocks/clay-pipe", "water", json!("holds"), "craft.duct"),
        ("blocks/barrel", "fluid", json!(true), "craft.barrel"),
        ("blocks/gutter", "fluid", json!(true), "craft.duct"),
        ("blocks/clay-pipe", "fluid", json!(true), "craft.duct"),
    ] {
        let error = Fixtures::shipped_with(&[(file, field, value)]);
        let error = error.expect_err(file).to_string();
        assert!(
            error.contains(&format!("{file}.json at {place}")),
            "{error}"
        );
    }
    let carried = [
        ("recipes/leather-belt", "carries", json!("leather")),
        ("recipes/leather-belt", "output.item", json!("liquid-water")),
        ("recipes/leather-belt", "output.count", json!(1)),
    ];
    let error = Fixtures::shipped_with(&carried).expect_err("a liquid");
    assert!(error.to_string().contains("at carries"), "{error}");
    // It is one batch only if a second one does not get enough.
    let big = [
        ("items/leather", "max_stack", json!(40000)),
        ("steeping/leather", "output.count", json!(40000)),
        ("steeping/leather", "liquid.count", json!(30)),
    ];
    Fixtures::shipped_with(&big).expect("a single batch");
    for (file, value, place) in [
        ("blocks/barrel", json!({"barrel": 51}), "craft.barrel"),
        ("blocks/barrel", json!({"barrel": 0}), "craft.barrel"),
        // Hands already work at these for other reasons.
        ("blocks/quern", json!({"barrel": 9}), "craft.barrel"),
        // A fence looks different with every neighbour.
        ("blocks/fence-sticks", json!({"barrel": 9}), "craft.barrel"),
        (
            "blocks/helve-hammer",
            json!({"bellows": {"puff": 1, "lungs": 2}}),
            "craft.bellows",
        ),
        ("blocks/gutter", json!({"duct": "tap"}), "craft.duct"),
        ("blocks/barrel-tap", json!({"duct": "pipe"}), "craft.duct"),
        (
            "blocks/planks",
            json!({"bellows": {"puff": 1, "lungs": 2}}),
            "craft.bellows",
        ),
        (
            "blocks/small-bellows",
            json!({"bellows": {"puff": 3, "lungs": 2}}),
            "craft.bellows",
        ),
        (
            "blocks/small-bellows",
            json!({"bellows": {"puff": 0, "lungs": 2}}),
            "craft.bellows",
        ),
    ] {
        let error = Fixtures::shipped_with(&[(file, "craft", value)]);
        let error = error.expect_err(file).to_string();
        assert!(
            error.contains(&format!("{file}.json at {place}")),
            "{error}"
        );
    }
}
