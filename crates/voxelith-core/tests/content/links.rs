//! What one file claims about the blocks and items of another one.
//!
//! The shipped pack has everything that takes part, so each test changes only the claim.
use serde_json::{Value, json};
use voxelith_core::{Content, Ingredient, ItemId, StoreKind};

use super::Fixtures;

impl Fixtures {
    /// Require that the changed pack fails in one place for this reason.
    #[track_caller]
    pub(super) fn refused(
        changes: &[(&str, &str, Value)],
        place: &str,
        reason: &str,
    ) {
        let error = Self::shipped_with(changes).expect_err(place).to_string();
        assert!(
            error.contains(&format!("{place}: ")) && error.contains(reason),
            "expected {place}: {reason}, got {error}"
        );
    }
}

/// A meal gets its value from its ingredients, which nothing but a pot can write down.
#[test]
fn only_a_pot_makes_a_meal() {
    let meal = || json!("meal-stew");
    let made = || json!({"item": "meal-stew", "count": 1});
    for (file, field, value, place) in [
        ("recipes/bow-drill", "output", made(), "output.item"),
        ("recipes/dough", "byproduct", made(), "byproduct.item"),
        (
            "processing/flour-corn",
            "outputs",
            json!([made()]),
            "outputs[0].item",
        ),
        // A rack, an oven, a boiling pot, a cup of milk and a rod.
        ("items/bolete", "cooks_into", meal(), "cooks_into"),
        ("items/dough", "bakes_into", meal(), "bakes_into"),
        ("items/beet", "boils_into", meal(), "boils_into"),
        ("items/milk-bowl", "food.leaves", meal(), "food.leaves"),
        (
            "items/fishing-rod",
            "angling.fish.large",
            meal(),
            "angling.fish",
        ),
        (
            "items/fishing-rod",
            "angling.junk.items",
            json!({"meal-stew": 1}),
            "angling.junk.items",
        ),
        ("animals/deer", "yields.0.item", meal(), "yields[0].item"),
        (
            "blocks/berry-bush-blueberry",
            "plant.berry.fruit",
            meal(),
            "plant.berry.fruit",
        ),
        (
            "blocks/chest",
            "drops",
            json!([{"item": "meal-stew", "count": [1, 1], "chance": 1}]),
            "drops[0].item",
        ),
    ] {
        Fixtures::refused(
            &[(file, field, value)],
            &format!("{file}.json at {place}"),
            "a meal only comes out of a pot",
        );
    }
}

/// What lives on in an output takes its wear and its contents along.
#[test]
fn a_carried_input_suits_the_output() {
    let reason = "expected an output that lasts as long, and takes a meal";
    let mend = "recipes/hide-coat-mending";
    let seal = "recipes/crock-sealed";
    for (file, output) in [
        // One lasts longer than the other, and the next one does not wear down at all.
        (mend, "flax-shirt"),
        (mend, "bone"),
        // Plain food would add its own value to that of the meal, and the bowl of a stew
        // is no crock.
        (seal, "bread"),
        (seal, "bone"),
        (seal, "meal-stew"),
    ] {
        Fixtures::refused(
            &[(file, "output.item", output.into())],
            &format!("{file}.json at carries"),
            reason,
        );
    }
}

/// A dead crop is no form of any living one, whichever file comes first.
#[test]
fn dead_crops_are_no_other_crop() {
    let reason = "stands for something else";
    let dead = |crop: &str, block: &str| {
        let file = format!("crops/{crop}");
        let refused = |changes: &[_]| {
            Fixtures::refused(changes, ".json at .", reason);
        };
        refused(&[(file.as_str(), "dead", block.into())]);
    };
    dead("carrot", "crop-beet-3");
    dead("beet", "crop-carrot-3");
    dead("carrot", "crop-carrot-3");
    dead("beet", "wild-carrot");
    // Most crops share one dead plant.
    Fixtures::shipped_with(&[]).unwrap();
}

/// Crops stand on farmland, so nothing with a use of its own can be any.
#[test]
fn only_solid_ground_is_farmland() {
    for block in ["chest", "water", "stone-blank", "flowerpot", "hay-bed"] {
        // The message names one variant of the water.
        Fixtures::refused(
            &[(&format!("blocks/{block}"), "craft.fertility", "high".into())],
            " at craft.fertility",
            "only solid ground can be farmland",
        );
    }
}

/// Animals and berries judge a place by the same kind of habitat.
#[test]
fn habitats_are_checked() {
    for (field, value) in [
        ("temperature", json!([24, -8])),
        ("min_rain", json!(1.1)),
        ("min_rain", json!(-0.1)),
    ] {
        for (file, habitat) in [
            ("animals/deer", "habitat"),
            ("blocks/berry-bush-blueberry", "plant.berry.habitat"),
        ] {
            Fixtures::refused(
                &[(file, &format!("{habitat}.{field}"), value.clone())],
                &format!("{file}.json at {habitat}"),
                "expected the lower temperature first and rain in 0..=1",
            );
        }
    }
}

/// A block tells which trap it belongs to, so no two can share one.
#[test]
fn traps_share_no_block() {
    let reason = "another trap has this block";
    for (field, block) in
        [("empty", "basket-trap"), ("shut", "basket-trap-baited")]
    {
        Fixtures::refused(
            &[("traps/cage", field, block.into())],
            &format!("traps/cage.json at {field}"),
            reason,
        );
    }
    let cover = json!({"cover": "cage-trap-shut"});
    Fixtures::refused(
        &[("traps/zz-cover", "", cover)],
        "traps/zz-cover.json at cover",
        reason,
    );
}

/// Some blocks turn into others by themselves. A plant does so by its own rules.
#[test]
fn timed_blocks_are_checked() {
    let content = Fixtures::bundled();
    let blocks = &content.blocks;
    for (block, into) in [
        ("base:compost-bin-full", "base:compost-bin-ready"),
        ("base:salt-pan-brine", "base:salt-pan-salt"),
    ] {
        let id = blocks.id(block).expect(block);
        let def = blocks.def(id).expect(block);
        assert_eq!(def.timed().map(|it| Some(it.into)), Some(blocks.id(into)));
        assert!(blocks.is_timed(id) && def.plant.is_none(), "{block}");
    }
    let file = "blocks/compost-bin-full";
    let becomes = || json!({"into": "chest", "days": [2, 3]});
    for (block, field, value, place, reason) in [
        (file, "becomes.days", json!([3, 2]), "becomes.days", "days"),
        (file, "becomes.into", json!("gone"), "becomes.into", "gone"),
        (
            file,
            "becomes.withers_into",
            json!("dead-bush"),
            "becomes.withers_into",
            "climate",
        ),
        (file, "plant", json!({}), "becomes", "regrows"),
        (
            "blocks/flower-daisy",
            "becomes",
            becomes(),
            "becomes",
            "regrows",
        ),
    ] {
        Fixtures::refused(
            &[(block, field, value)],
            &format!("{block}.json at {place}"),
            reason,
        );
    }
}

/// The value of raw food that nobody can bite into would be a number that nobody reads.
#[test]
fn food_for_cooking_feeds_nobody_raw() {
    let cook_only = [("items/grain", "food.satiety", json!(80))];
    Fixtures::refused(
        &cook_only,
        "items/grain.json at food.satiety",
        "or else food that is cook_only",
    );
    let nothing = [("items/carrot", "food.satiety", Value::Null)];
    Fixtures::refused(&nothing, "items/carrot.json at food.satiety", "a bite");
}

/// Every crop is either one that feeds bees or one that somebody has decided about here.
#[test]
fn bees_know_every_crop() {
    let content = Fixtures::bundled();
    let blocks = &content.blocks;
    let bees = content.bees.as_ref().expect("bees");
    let plain = [
        "beet", "carrot", "corn", "grain", "potato", "pumpkin", "soybean",
    ];
    for (id, def) in blocks.iter() {
        let Some(crop) = def.crop() else { continue };
        let name = crop.code.trim_start_matches("base:");
        let wild = crop.wild.map(|wild| wild.ripe);
        let ripe = crop.is_ripe(id) || wild == Some(id);
        let blooms = ripe && !plain.contains(&name);
        assert_eq!(bees.flowers.contains(&id), blooms, "{}", def.code);
    }
}

/// A broken trough gives back all that somebody filled into it, level by level.
#[test]
fn troughs_give_back_their_feed() {
    let content = Fixtures::bundled();
    for (holds, process) in [
        (StoreKind::Hay, "base:trough-hay-1"),
        (StoreKind::Mash, "base:trough-mash-1"),
        (StoreKind::Hay, "base:copper-trough-hay-1"),
        (StoreKind::Mash, "base:copper-trough-mash-1"),
    ] {
        let metal = process.starts_with("base:copper-");
        let first = content.blocks.id(process).expect(process);
        let mut fillings = content.processing.all().iter();
        let input = fillings
            .find(|it| it.becomes == Some(first))
            .and_then(|it| it.input)
            .expect(process);
        let Ingredient::Tag(feed) = input.item else {
            panic!("{input:?}");
        };
        let is_feed = |item: ItemId| {
            content.items.def(item).unwrap().tags.contains(&feed)
        };
        let mut levels = 0;
        for (_, def) in content.blocks.iter() {
            let id = content.blocks.id(&def.code).unwrap();
            let mut stores = content.stables.at(id);
            let Some((_, level)) = stores.find(|(kind, _)| *kind == holds)
            else {
                continue;
            };
            if def.code.starts_with("base:copper-") != metal {
                continue;
            }
            let level = u16::from(level);
            let back = def.mining.drops.iter().filter(|it| is_feed(it.item));
            // More than one stack falls out as two of them.
            let mut sum = 0;
            for entry in back {
                assert_eq!(entry.chance, 1., "{}", def.code);
                assert_eq!(entry.count.start(), entry.count.end());
                assert!(*entry.count.end() <= 64, "{}", def.code);
                sum += entry.count.end();
            }
            assert_eq!(sum, level * input.count, "{}", def.code);
            levels += 1;
        }
        assert_eq!(levels, 9);
    }
}

/// Whatever a server numbers differently still opens, empties and names itself as before.
#[test]
fn vessels_follow_negotiated_ids() {
    let content = Fixtures::bundled();
    let mut items = content.items.codes();
    // The items of blocks always come first.
    let loose = content.items.iter().filter(|(_, def)| def.block.is_none());
    let first = items.len() - loose.count();
    items[first..].reverse();
    let other = content.reordered(&content.blocks.codes(), &items).unwrap();
    let vessels = |content: &Content| {
        let items = &content.items;
        let code = |id: ItemId| items.def(id).unwrap().code.clone();
        let mut all: Vec<_> = items
            .iter()
            .filter_map(|(_, def)| {
                let food = def.food?;
                let next = match food.kind {
                    voxelith_core::FoodKind::Plain(plain) => plain.leaves,
                    voxelith_core::FoodKind::Meal { opens_into } => opens_into,
                };
                let next = next.map(code);
                Some((def.code.clone(), code(food.rots_into), next))
            })
            .collect();
        all.sort();
        all
    };
    let expected = vessels(&content);
    assert!(expected.iter().any(|(code, _, next)| {
        code == "base:crock-sealed"
            && next.as_deref() == Some("base:crock-meal")
    }));
    assert!(
        expected.iter().any(|(code, _, next)| {
            code == "base:milk-bowl" && next.is_some()
        })
    );
    assert_eq!(vessels(&other), expected);
}
