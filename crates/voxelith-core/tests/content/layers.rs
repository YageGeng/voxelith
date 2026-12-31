//! What a file can say about armor in layers and about clothes that take a color.
use serde_json::json;
use voxelith_core::{Dye, GarmentSlot, Inventory, ItemStack};

use super::Fixtures;

/// Nothing goes beneath the innermost layer, and no more than what fits beneath the others.
#[test]
fn armor_needs_only_what_fits_beneath_it() {
    for (item, field, value) in [
        ("leather-armor", "needs", json!(1)),
        ("copper-scale-armor", "needs", json!(2)),
        ("iron-plate-armor", "needs", json!(3)),
        ("iron-plate-armor", "sways", json!(-1)),
        ("iron-plate-armor", "sways", json!(46)),
    ] {
        let (file, field) =
            (format!("items/{item}"), format!("garment.armor.{field}"));
        let changes = [(&*file, &*field, value)];
        let error = Fixtures::shipped_with(&changes).expect_err(item);
        let place = format!("{item}.json at garment: ");
        assert!(error.to_string().contains(&place), "{error}");
    }
    let changes = [("items/wooden-armor", "garment.slot", json!("armor"))];
    let error = Fixtures::shipped_with(&changes).expect_err("an old slot");
    assert!(error.to_string().contains("garment.slot"), "{error}");
}

/// Among equals the outermost layer counts, and nobody is ever crushed by the weight.
#[test]
fn heavy_layers_stop_at_a_limit() {
    let heavy = json!({
        "flat": 1, "share": 0.1, "level": 5, "slows": 0.5, "hunger": 0.7,
        "sways": 3
    });
    let content = Fixtures::shipped_with(&[
        ("items/leather-armor", "garment.armor", heavy.clone()),
        ("items/copper-scale-armor", "garment.armor", heavy),
    ])
    .unwrap();
    let mut own = Inventory::default();
    for (part, code) in GarmentSlot::ARMOR.into_iter().zip([
        "leather-armor",
        "copper-scale-armor",
        "iron-plate-armor",
    ]) {
        let item = content.items.id(&format!("base:{code}")).unwrap();
        own.garments[part.index()] = ItemStack::fresh(item, 1, &content);
    }
    let suit = own.armor(&content).unwrap();
    assert_eq!((suit.flat, suit.share, suit.level), (2., 0.45, 5));
    assert_eq!((suit.slows, suit.hunger, suit.sways), (0.9, 0.9, 8.));
    assert!((own.pace(&content) - 0.1).abs() < 1e-6);
}

/// Only clothes take a color, only dyes give one, and the recipe asks for nothing else.
#[test]
fn dyes_say_what_they_color() {
    let dyes = "recipes/dyeing";
    for (file, field, value, expected) in [
        (
            "items/stick",
            "dyeable",
            json!(true),
            "only clothes and armor",
        ),
        (
            "items/flax-shirt",
            "dye",
            json!("blue"),
            "nothing gives a color and takes one",
        ),
        (
            "items/dyes",
            "dye",
            json!("plaid"),
            "unknown variant `plaid`",
        ),
        (dyes, "ingredients.0", json!("lime"), "nothing but one dye"),
        (
            dyes,
            "ingredients",
            json!([{"tag": "dyes"}, "lime"]),
            "nothing but one dye",
        ),
        (dyes, "coats", json!(true), "nothing but one dye"),
    ] {
        let changes = [(file, field, value)];
        let error = Fixtures::shipped_with(&changes).expect_err(expected);
        assert!(error.to_string().contains(expected), "{error}");
    }
    let content = Fixtures::bundled();
    let dyes = content.items.iter().filter(|(_, def)| def.dye.is_some());
    assert_eq!(dyes.count(), 16);
    let red = Fixtures::item(&content.items, "base:dye-red");
    assert_eq!((red.dye, red.dyeable), (Some(Dye::Red), false));
    // One recipe for each garment that takes a color, also with the IDs of a server.
    let [blocks, items] = Fixtures::turned(&content);
    let remote = content.reordered(&blocks, &items).unwrap();
    for content in [&content, &remote] {
        let all = content.recipes.all().iter().filter(|it| it.dyes);
        let mut codes: Vec<_> = all
            .map(|it| &*content.items.def(it.output.0).unwrap().code)
            .collect();
        codes.sort_unstable();
        assert_eq!(
            codes,
            [
                "base:flax-shirt",
                "base:flax-trousers",
                "base:gambeson",
                "base:leather-armor",
                "base:wool-coat",
                "base:wool-trousers",
            ]
        );
    }
}
