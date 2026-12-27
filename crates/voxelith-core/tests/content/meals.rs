//! The files of meals and the fields of food that belong to them.
use serde_json::{Value, json};
use voxelith_core::{FoodCategory, ItemDef, ItemStack};

use super::Fixtures;

impl Fixtures {
    /// Add one ingredient, a bowl and a meal to the tiny pack.
    fn kitchen() -> tempfile::TempDir {
        let dir = Self::crafting();
        let item = |code: &str, food: Value| {
            let item = json!({"code": code, "texture": "rock", "food": food});
            Self::write(&dir, &format!("items/{code}"), item);
        };
        item(
            "bean",
            json!({"satiety": 10, "stew": 20, "cook_only": true, "category": "protein",
                   "fresh_hours": 1, "rot_hours": 1, "rots_into": "bowl"}),
        );
        item(
            "mash",
            json!({"satiety": 0, "fresh_hours": 1, "rot_hours": 1, "rots_into": "bowl"}),
        );
        Self::write(
            &dir,
            "items/bowl",
            json!({"code": "bowl", "texture": "rock"}),
        );
        Self::write(&dir, "meals/mash", Self::mash());
        dir
    }

    /// The fields of a valid meal.
    fn mash() -> Value {
        json!({"base": ["protein", "grain"], "extras": ["dairy"], "output": "mash"})
    }
}

/// Every mistake in the file of a meal names its field.
#[test]
fn meal_files_are_checked() {
    let dir = Fixtures::kitchen();
    let book = voxelith_core::Content::load(dir.path()).unwrap().meals;
    let [meal] = book.all() else {
        panic!("{book:?}")
    };
    assert_eq!(meal.base, [FoodCategory::Protein, FoodCategory::Grain]);
    assert_eq!(meal.extras, [FoodCategory::Dairy]);
    for (output, words) in [
        ("gone", "gone"),
        // Neither of these can remember its ingredients.
        ("bowl", "without a category"),
        ("bean", "without a category"),
    ] {
        Fixtures::change(&dir, "meals/mash", "output", output);
        Fixtures::rejected(&dir, "meals/mash", "output", &[words]);
    }
    for (field, value) in [
        ("base", json!(["protein"])),
        ("base", json!(["protein", "wood"])),
        ("extras", json!(["wood"])),
        ("hours", json!(1)),
    ] {
        Fixtures::write(&dir, "meals/mash", Fixtures::mash());
        Fixtures::change(&dir, "meals/mash", field, value);
        let error = Fixtures::load(dir.path()).unwrap_err().to_string();
        assert!(error.contains("meals/mash.json"), "{error}");
    }
    // The order of the base makes no other meal.
    Fixtures::write(&dir, "meals/mash", Fixtures::mash());
    Fixtures::write(&dir, "meals/other", Fixtures::mash());
    let turned = json!(["grain", "protein"]);
    Fixtures::change(&dir, "meals/other", "base", turned);
    Fixtures::rejected(&dir, "meals/other", "base", &["same base"]);
}

/// Only a meal may leave its value open, and only a pot helps with food for cooking.
#[test]
fn food_for_pots_is_checked() {
    let dir = Fixtures::kitchen();
    let change = |item: &str, field: &str, value: Value| {
        let path = dir.path().join(format!("test/items/{item}.json"));
        let mut body: Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let before = body.clone();
        body["food"][field] = value;
        Fixtures::write(&dir, &format!("items/{item}"), body);
        before
    };
    for (item, field, value, at) in [
        ("mash", "satiety", json!(5), "food.category"),
        ("mash", "stew", json!(5), "food.category"),
        ("bean", "stew", json!(null), "food.stew"),
        ("bean", "stew", json!(-1), "food.stew"),
        ("mash", "keeps", json!(0), "food.keeps"),
        // A seal has to break with the first bite.
        ("mash", "keeps", json!(0.1), "food.opens_into"),
        ("mash", "opens_into", json!("bowl"), "food.opens_into"),
    ] {
        let before = change(item, field, value);
        Fixtures::rejected(&dir, &format!("items/{item}"), at, &[]);
        Fixtures::write(&dir, &format!("items/{item}"), before);
    }
    // What opens has to be unsealed and to give the same vessel back.
    let pot = |code: &str, keeps: f32, open: Option<&str>, vessel: &str| {
        let food = json!({"satiety": 0, "fresh_hours": 1, "rot_hours": 1, "rots_into": vessel,
                          "keeps": keeps, "opens_into": open});
        let item = json!({"code": code, "texture": "rock", "food": food});
        Fixtures::write(&dir, &format!("items/{code}"), item);
    };
    Fixtures::write(
        &dir,
        "items/cup",
        json!({"code": "cup", "texture": "rock"}),
    );
    pot("tight", 0.1, Some("mash"), "bowl");
    pot("cupful", 1., None, "cup");
    for open in ["pot", "tight", "cupful"] {
        pot("pot", 0.1, Some(open), "bowl");
        Fixtures::rejected(&dir, "items/pot", "food.opens_into", &[]);
    }
    pot("pot", 0.1, Some("mash"), "bowl");
    let items = voxelith_core::Content::load(dir.path()).unwrap().items;
    let of = |code: &str| Fixtures::item(&items, &format!("test:{code}"));
    let edible = |def: &ItemDef| def.edible().is_some();
    assert_eq!(
        ["bean", "mash", "bowl"].map(|it| edible(of(it))),
        [false, true, false]
    );
}

/// Every food of the shipped pack belongs to the group that players expect.
#[test]
fn shipped_foods_have_their_groups() {
    use FoodCategory::{Dairy, Fruit, Grain, Protein, Vegetable};
    let content = Fixtures::bundled();
    let mut foods: Vec<_> = content
        .items
        .iter()
        .filter_map(|(_, def)| {
            let food = def.food?;
            let code = def.code.trim_start_matches("base:");
            Some((code, food.category, food.stew.is_some(), food.cook_only))
        })
        .collect();
    foods.sort_unstable_by_key(|food| food.0);
    assert_eq!(
        foods,
        [
            ("acerola", Some(Fruit), true, false),
            ("beet", Some(Vegetable), true, false),
            ("blueberry", Some(Fruit), true, false),
            ("bolete", Some(Vegetable), true, false),
            ("bread", Some(Grain), false, false),
            ("carrot", Some(Vegetable), true, false),
            ("cattail-root", Some(Vegetable), true, false),
            ("corn", Some(Grain), true, true),
            ("crock-jam", None, false, false),
            ("crock-meal", None, false, false),
            ("crock-sealed", None, false, false),
            ("dough", Some(Grain), false, true),
            ("egg", Some(Protein), true, false),
            ("flax-seeds", Some(Grain), true, true),
            ("flour", Some(Grain), true, true),
            ("grain", Some(Grain), true, true),
            ("grain-ears", Some(Grain), false, true),
            ("honeycomb", Some(Fruit), false, false),
            ("lingonberry", Some(Fruit), true, false),
            ("meal-compote", None, false, false),
            ("meal-jam", None, false, false),
            ("meal-porridge", None, false, false),
            ("meal-soup", None, false, false),
            ("meal-stew", None, false, false),
            ("milk-bowl", Some(Dairy), false, false),
            ("pickles", Some(Vegetable), true, false),
            ("potato", Some(Vegetable), true, true),
            ("pumpkin", Some(Vegetable), true, true),
            ("raw-fish", Some(Protein), true, false),
            ("raw-meat", Some(Protein), true, false),
            ("roasted-bolete", Some(Vegetable), false, false),
            ("roasted-cattail-root", Some(Vegetable), false, false),
            ("roasted-corn", Some(Grain), false, false),
            ("roasted-egg", Some(Protein), false, false),
            ("roasted-fish", Some(Protein), false, false),
            ("roasted-meat", Some(Protein), false, false),
            ("roasted-potato", Some(Vegetable), false, false),
            ("salted-fish", Some(Protein), true, false),
            ("salted-meat", Some(Protein), true, false),
            ("soybean", Some(Protein), true, true),
            ("strawberry", Some(Fruit), true, false),
        ]
    );
}

/// Of the meals with one base, the one that takes every seasoning is cooked, whichever
/// file comes first.
#[test]
fn the_order_of_files_picks_no_meal() {
    for [plain, rich] in [["a", "b"], ["b", "a"]] {
        let dir = Fixtures::kitchen();
        for code in ["salt", "oil"] {
            let item = json!({"code": code, "texture": "rock", "seasoning": 5});
            Fixtures::write(&dir, &format!("items/{code}"), item);
        }
        for (file, requires, seasonings, output) in [
            (plain, "salt", json!([]), "mash"),
            (rich, "oil", json!(["salt"]), "feast"),
        ] {
            let food = json!({"satiety": 0, "fresh_hours": 1, "rot_hours": 1,
                              "rots_into": "bowl"});
            let item = json!({"code": output, "texture": "rock", "food": food});
            Fixtures::write(&dir, &format!("items/{output}"), item);
            let meal = json!({"base": ["protein", "protein"], "extras": [], "output": output,
                              "requires": requires, "seasonings": seasonings});
            Fixtures::write(&dir, &format!("meals/{file}"), meal);
        }
        let content = voxelith_core::Content::load(dir.path()).unwrap();
        let slots = ["bean", "bean", "salt", "oil"].map(|code| {
            let id = content.items.id(&format!("test:{code}")).unwrap();
            Some(ItemStack::fresh(id, 1, &content).unwrap())
        });
        let cooked = content.meals.mix(&slots, &content).unwrap();
        let def = content.items.def(cooked.item).unwrap();
        assert_eq!(def.code, "test:feast");
        // The name of a cooked meal comes from the same recipe.
        let kind = content.meals.kind(&cooked.meal.unwrap(), &content.items);
        assert_eq!(kind.unwrap().output, cooked.item);
    }
}
