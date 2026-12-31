//! Give clothes another color in the crafting grid.
use std::path::Path;

use voxelith_core::{
    BlockRegistry, ClickButton::Left, Dye, Inventory, ItemStack, Quality,
    SavedStack, SlotRef::CraftOutput,
};

use super::Pack;

impl Pack {
    /// Everything that takes a color, in the order of the items.
    const COLORFUL: [&str; 6] = [
        "flax-shirt",
        "flax-trousers",
        "gambeson",
        "leather-armor",
        "wool-coat",
        "wool-trousers",
    ];
}

/// One portion colors one garment, which stays as worn as it is, and any other color covers
/// the first one.
#[test]
fn dyes_only_change_the_color() {
    let pack = Pack::load();
    for code in Pack::COLORFUL {
        let mut worn = pack.stack(code, 1);
        worn.durability = Some(17);
        for (dye, color) in [
            ("dye-red", Dye::Red),
            ("dye-sky", Dye::Sky),
            ("dye-white", Dye::White),
        ] {
            let dye = pack.stack(dye, 3);
            let mut own = Inventory::default();
            own.craft[4] = Some(dye);
            own.craft[8] = Some(worn);
            let expected = ItemStack {
                tint: Some(color),
                ..worn
            };
            assert_eq!(own.craft_output(&pack.0), Some(expected), "{code}");
            pack.click(&mut own, CraftOutput, Left, false);
            assert_eq!(own.cursor, Some(expected), "{code}");
            let left = ItemStack { count: 2, ..dye };
            assert_eq!((own.craft[4], own.craft[8]), (Some(left), None));
            // The same color again would only waste the dye.
            own.craft[8] = own.cursor.take();
            assert_eq!(own.craft_output(&pack.0), None, "{code}");
            worn = expected;
        }
    }
}

/// Hides, reeds, metal and wood keep their own look, and one portion is not enough for two.
#[test]
fn not_everything_takes_a_color() {
    let pack = Pack::load();
    let dye = pack.stack("dye-red", 1);
    let colorful: Vec<_> = pack
        .0
        .items
        .iter()
        .filter(|(id, _)| {
            let stack = ItemStack::fresh(*id, 1, &pack.0).unwrap();
            let made = pack.craft(&[stack, dye]);
            made.is_some_and(|it| it.tint.is_some())
        })
        .map(|(_, def)| def.code.trim_start_matches("base:"))
        .collect();
    assert_eq!(colorful, Pack::COLORFUL);
    let shirt = pack.stack("flax-shirt", 1);
    assert_eq!(pack.craft(&[shirt, shirt, dye]), None);
    assert_eq!(pack.craft(&[shirt, dye, dye]), None);
}

/// A patch does not wash the color out.
#[test]
fn patches_keep_the_color() {
    let pack = Pack::load();
    for (code, patch) in Pack::COLORFUL.into_iter().zip([
        "linen-cloth",
        "linen-cloth",
        "linen-cloth",
        "leather",
        "wool-cloth",
        "wool-cloth",
    ]) {
        for tint in [None, Some(Dye::Black)] {
            let mut worn = pack.stack(code, 1);
            worn.durability = Some(5);
            worn.tint = tint;
            let made = pack.craft(&[worn, pack.stack(patch, 1)]);
            let made = made.expect(code);
            assert!(made.durability > worn.durability, "{code}");
            assert_eq!(made.tint, tint, "{code}");
        }
    }
}

/// Two garments of different colors never share a stack, and a save keeps the color of whatever
/// takes one.
#[test]
fn colors_stay_apart() {
    let pack = Pack::load();
    let plain = pack.stack("wool-coat", 1);
    let [red, blue] = [Dye::Red, Dye::Blue].map(|dye| ItemStack {
        tint: Some(dye),
        ..plain
    });
    assert!(red.compatible(&red));
    assert!(!red.compatible(&blue) && !red.compatible(&plain));
    let mut pile = red;
    assert_eq!(pile.merge_from(blue, 64), 0);
    for stack in [plain, red, blue] {
        let bytes = postcard::to_stdvec(&stack).unwrap();
        assert_eq!(postcard::from_bytes::<ItemStack>(&bytes), Ok(stack));
        let saved = SavedStack::from((stack, &pack.0));
        assert_eq!(saved.resolve(&pack.0), Some(stack));
    }
    // A changed pack can take the color away again.
    let mut hide = pack.stack("hide-coat", 1);
    hide.tint = Some(Dye::Red);
    let read = SavedStack::from((hide, &pack.0)).resolve(&pack.0).unwrap();
    assert_eq!((read.tint, read.quality), (None, Quality::Plain));
}

/// The colors are those of the blocks, by the same names in the same order.
#[test]
fn dyes_are_the_colors_of_the_blocks() {
    let pack = Pack::load();
    let file = Path::new(BlockRegistry::BUNDLED_CONTENT)
        .join("base/blocks/cloth-colors.json");
    let file = std::fs::read(file).unwrap();
    let file: serde_json::Value = serde_json::from_slice(&file).unwrap();
    let names = file["variants"].as_array().unwrap();
    assert_eq!(names.len(), 16);
    for (index, name) in names.iter().enumerate() {
        let dye: Dye = serde_json::from_value(name.clone()).unwrap();
        assert_eq!(dye as usize, index, "{name}");
        let name = name.as_str().unwrap();
        assert_eq!(dye.key(), format!("dye.{name}"));
        let item = pack.held(&format!("dye-{name}")).unwrap();
        assert_eq!(item.dye, Some(dye));
    }
}
