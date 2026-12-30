//! What people make at a block, and what one batch at a hearth turns out.
use serde_json::{Value, json};
use voxelith_core::{
    ClickButton, ContainerMenu, Content, GameMode, HeldSlot, Inventory,
    InventoryAction, ItemStack, SlotRef,
};

use super::Fixtures;

impl Fixtures {
    /// A mill that turns two stones into an axe, and the same mill with something in it.
    fn mill() -> tempfile::TempDir {
        let dir = Self::crafting();
        for code in ["mill", "mill-full"] {
            let body = format!(
                r#"{{"code":"{code}","solid":true,"textures":{{"all":"rock"}}}}"#
            );
            Self::write(&dir, &format!("blocks/{code}"), body);
        }
        for (file, body) in [
            (
                "grind",
                r#"{"station":"mill","input":{"item":"andesite","count":2},"seconds":2,
                    "outputs":[{"item":"axe","count":1}],"becomes":"mill-full"}"#,
            ),
            (
                "empty",
                r#"{"station":"mill-full","outputs":[{"item":"andesite","count":1}],
                    "becomes":"mill"}"#,
            ),
        ] {
            Self::write(&dir, &format!("processing/{file}"), body);
        }
        dir
    }
}

/// Only the right hand at the right block finds something to do, with any set of IDs.
#[test]
fn a_station_knows_its_hands() {
    let dir = Fixtures::mill();
    let local = Content::load(dir.path()).unwrap();
    let blocks = ["core:air", "test:mill-full", "test:mill", "test:andesite"]
        .map(String::from);
    let items = ["test:mill-full", "test:mill", "test:andesite", "test:axe"]
        .map(String::from);
    let remote = local.reordered(&blocks, &items).unwrap();
    for content in [&local, &remote] {
        let block = |code: &str| content.blocks.id(&format!("test:{code}"));
        let stack = |code: &str, count| {
            let item = content.items.id(&format!("test:{code}")).unwrap();
            ItemStack::fresh(item, count, content).unwrap()
        };
        let [mill, full] = ["mill", "mill-full"].map(|it| block(it).unwrap());
        let find = |station, held: Option<&ItemStack>| {
            content.processing.find(station, held, &content.items)
        };
        let (axe, stone) = (stack("axe", 1), stack("andesite", 1));
        // Even one stone is right for the mill, although two make a batch.
        let grind = find(mill, Some(&stone)).expect("grinding");
        assert_eq!(grind.input.unwrap().count, 2);
        assert_eq!(grind.becomes, Some(full));
        assert_eq!(grind.duration.as_secs(), 2);
        assert_eq!(grind.products(Some(&stone), content), [axe]);
        assert!(find(mill, Some(&axe)).is_none());
        assert!(find(mill, None).is_none());
        assert!(find(full, Some(&stone)).is_none());
        let empty = find(full, None).expect("emptying");
        assert_eq!((empty.input, empty.becomes), (None, Some(mill)));
        assert_eq!(content.processing.at(mill).count(), 1);
    }
    // A server without the full mill leaves nobody with half a rule.
    let blocks = ["core:air", "test:mill", "test:andesite"].map(String::from);
    let items = ["test:mill", "test:andesite", "test:axe"].map(String::from);
    let remote = local.reordered(&blocks, &items).unwrap();
    assert!(remote.processing.all().is_empty());
}

/// Each contradiction in a file names its field.
#[test]
fn contradictory_processes_are_rejected() {
    let file = "processing/grind";
    for (field, value, place, words) in [
        ("seconds", serde_json::json!(0.05), "seconds", "0.1 to 60"),
        ("seconds", serde_json::json!(61), "seconds", "0.1 to 60"),
        ("seconds", serde_json::Value::Null, "seconds", "if and only"),
        ("station", "nothing".into(), "station", "nothing"),
        ("becomes", "nothing".into(), "becomes", "nothing"),
        (
            "outputs",
            serde_json::json!([{"item": "nothing", "count": 1}]),
            "outputs[0].item",
            "nothing",
        ),
    ] {
        let dir = Fixtures::mill();
        Fixtures::change(&dir, file, field, value);
        Fixtures::rejected(dir.path(), file, place, &[words]);
    }
    let dir = Fixtures::mill();
    // An empty hand cannot take something out of a block that stays as it is.
    Fixtures::write(
        &dir,
        "processing/empty",
        r#"{"station":"mill-full","outputs":[{"item":"axe","count":1}]}"#,
    );
    Fixtures::rejected(dir.path(), "processing/empty", "becomes", &["empty"]);
    // Nor out of one that is full again at once.
    let dir = Fixtures::mill();
    Fixtures::write(
        &dir,
        "processing/endless",
        r#"{"station":"andesite","outputs":[{"item":"axe","count":1}],
            "becomes":"andesite"}"#,
    );
    let words = &["never stop"];
    Fixtures::rejected(dir.path(), "processing/endless", "becomes", words);
    // Two blocks that turn into each other are no better.
    let dir = Fixtures::mill();
    Fixtures::write(
        &dir,
        "processing/refill",
        r#"{"station":"mill","outputs":[{"item":"axe","count":1}],
            "becomes":"mill-full"}"#,
    );
    Fixtures::rejected(dir.path(), "processing/refill", "becomes", words);
    let dir = Fixtures::mill();
    Fixtures::write(
        &dir,
        "processing/other",
        r#"{"station":"mill","input":{"item":"andesite","count":1},"seconds":1,
            "becomes":"mill-full"}"#,
    );
    Fixtures::rejected(dir.path(), "processing/other", "input", &["another"]);
}

/// A station with a facing is one station, however a file names it, and stays what it is. A
/// fence has many looks as well, but no facing.
#[test]
fn turned_stations_are_all_the_same() {
    let dir = Fixtures::mill();
    Fixtures::change(&dir, "blocks/mill", "state", json!({"facing": true}));
    let words = &["facing"];
    Fixtures::rejected(dir.path(), "processing/empty", "becomes", words);
    // Two blocks that both turn go on facing the same way.
    Fixtures::change(
        &dir,
        "blocks/mill-full",
        "state",
        json!({"facing": true}),
    );
    let content = Content::load(dir.path()).unwrap();
    let find = |code: &str| content.blocks.id(&format!("test:{code}"));
    for side in ["", "-east", "-south", "-west"] {
        let mill = find(&format!("mill{side}")).unwrap();
        let grind = content.processing.at(mill).find(|it| it.input.is_some());
        let next = grind.unwrap().next(mill, &content.blocks);
        assert_eq!(next, find(&format!("mill-full{side}")), "{side}");
    }
    Fixtures::change(&dir, "blocks/mill-full", "state", Value::Null);
    std::fs::remove_file(dir.path().join("test/processing/empty.json"))
        .unwrap();
    Fixtures::change(&dir, "processing/grind", "becomes", Value::Null);
    let content = Content::load(dir.path()).unwrap();
    for look in ["mill", "mill-east", "mill-south", "mill-west"] {
        let look = content.blocks.id(&format!("test:{look}")).expect(look);
        assert_eq!(content.processing.at(look).count(), 1);
    }
    let again = r#"{"station":"mill-east","outputs":[{"item":"axe","count":1}],
        "input":{"item":"andesite","count":1},"seconds":1}"#;
    Fixtures::write(&dir, "processing/other", again);
    Fixtures::rejected(dir.path(), "processing/other", "input", &["another"]);
    let dir = Fixtures::mill();
    let arms = json!({"boxes": [[7, 6, 0, 9, 9, 6]]});
    let fence = json!({"connects": "fence", "arms": arms});
    Fixtures::change(&dir, "blocks/mill", "state", fence);
    let post = json!({"boxes": [[6, 0, 6, 10, 16, 10]]});
    Fixtures::change(&dir, "blocks/mill", "shape", post);
    Content::load(dir.path()).unwrap();
    // An empty hand would never stop between two looks of the same fence either.
    let take = r#"{"station":"mill","outputs":[{"item":"axe","count":1}],
        "becomes":"mill-n"}"#;
    Fixtures::write(&dir, "processing/other", take);
    let words = &["never stop"];
    Fixtures::rejected(dir.path(), "processing/other", "becomes", words);
}

/// Nobody reaches through a wall into a trap, a hive, a nest or a trough. Querns and bins
/// are for everybody who sees them.
#[test]
fn animals_are_out_of_reach_behind_a_wall() {
    let content = Fixtures::bundled();
    let bees = content.bees.as_ref().expect("bees");
    let mut exposed = 0;
    for process in content.processing.all() {
        let station = process.station;
        let holds = content.traps.of(station).is_some()
            || bees.stage(station).is_some()
            || content.stables.at(station).next().is_some();
        assert_eq!(process.exposed, holds, "{process:?}");
        exposed += usize::from(holds);
    }
    assert!(exposed > 0);
}

/// What a batch leaves behind goes to the player with the product, and a product is never
/// fresher than what it is made of.
#[test]
fn crafting_gives_back_the_rest() {
    let content = Fixtures::bundled();
    let stack = |code: &str, count| {
        let item = content.items.id(&format!("base:{code}")).unwrap();
        ItemStack::fresh(item, count, &content).unwrap()
    };
    let craft = |inventory: &mut Inventory, shift| {
        ContainerMenu::builder()
            .inventory(inventory)
            .content(&content)
            .build()
            .apply(
                &InventoryAction::Click {
                    slot: SlotRef::CraftOutput,
                    button: ClickButton::Left,
                    shift,
                },
                GameMode::Survival,
            )
            .unwrap();
    };
    let count = |inventory: &Inventory, code: &str| -> u16 {
        let item = content.items.id(&format!("base:{code}")).unwrap();
        let bags = inventory.hotbar.iter().chain(&inventory.backpack);
        let stacks = bags.chain([&inventory.cursor]).flatten();
        stacks.filter(|it| it.item == item).map(|it| it.count).sum()
    };
    let ears = stack("grain-ears", 7);
    for (shift, batches) in [(false, 1), (true, 3)] {
        let mut inventory = Inventory::default();
        inventory.craft[0] = Some(ears);
        craft(&mut inventory, shift);
        assert_eq!(count(&inventory, "grain"), 2 * batches, "{shift}");
        assert_eq!(count(&inventory, "straw"), batches, "{shift}");
        assert_eq!(inventory.craft[0].unwrap().count, 7 - 2 * batches);
    }
    // Flour that has lost half of its freshness makes dough that has done so, too.
    let mut flour = stack("flour", 4);
    flour.spoil = Some(120 * 60);
    let mut inventory = Inventory::default();
    let water = stack("cooking-pot-water", 1);
    inventory.craft[..2].copy_from_slice(&[Some(flour), Some(water)]);
    craft(&mut inventory, false);
    let dough = inventory.cursor.unwrap();
    assert_eq!((dough.item, dough.count), (stack("dough", 1).item, 2));
    assert_eq!(dough.spoil, Some(12 * 60));
    assert_eq!(count(&inventory, "cooking-pot"), 1);
    // Pickling keeps the crock, and wears nothing else.
    let mut inventory = Inventory::default();
    inventory.craft[..3].copy_from_slice(&[
        Some(stack("raw-meat", 4)),
        Some(stack("salt", 2)),
        Some(stack("crock", 1)),
    ]);
    craft(&mut inventory, false);
    assert_eq!(inventory.cursor, Some(stack("salted-meat", 4)));
    assert_eq!(count(&inventory, "crock"), 1);
    assert_eq!(inventory.craft, Inventory::default().craft);
}

/// A number key takes the product into its slot and the rest into another one, or nothing.
#[test]
fn a_number_key_keeps_the_rest() {
    let content = Fixtures::bundled();
    let stack = |code: &str, count| {
        let item = content.items.id(&format!("base:{code}")).unwrap();
        ItemStack::fresh(item, count, &content).unwrap()
    };
    let swap = InventoryAction::Swap {
        slot: SlotRef::CraftOutput,
        with: HeldSlot::Hotbar(0),
    };
    let mut stone = stack("granite", 1);
    stone.count = content.items.def(stone.item).unwrap().max_stack;
    for (inputs, product, rest) in [
        (
            vec![("grain-ears", 2)],
            stack("grain", 2),
            stack("straw", 1),
        ),
        (
            vec![("flour", 4), ("cooking-pot-water", 1)],
            stack("dough", 2),
            stack("cooking-pot", 1),
        ),
        (
            vec![("raw-meat", 4), ("salt", 2), ("crock", 1)],
            stack("salted-meat", 4),
            stack("crock", 1),
        ),
    ] {
        // With two free slots both fit. The only free slot is not enough.
        for (room, crafts) in [(true, true), (false, false)] {
            let mut inventory = Inventory::default();
            inventory.hotbar[1..].fill(Some(stone));
            inventory.backpack.fill(Some(stone));
            if room {
                inventory.backpack[3] = None;
            }
            for (cell, &(code, count)) in
                inventory.craft.iter_mut().zip(&inputs)
            {
                *cell = Some(stack(code, count));
            }
            let before = inventory.clone();
            ContainerMenu::builder()
                .inventory(&mut inventory)
                .content(&content)
                .build()
                .apply(&swap, GameMode::Survival)
                .unwrap();
            if crafts {
                assert_eq!(inventory.hotbar[0], Some(product));
                assert_eq!(inventory.backpack[3], Some(rest));
                assert_eq!(inventory.craft, Inventory::default().craft);
            } else {
                assert_eq!(inventory, before);
            }
        }
    }
}

/// Threshing late does not make old grain fresh.
#[test]
fn ears_age_like_grain() {
    let content = Fixtures::bundled();
    let def = |code: &str| {
        let id = content.items.id(&format!("base:{code}")).unwrap();
        (id, content.items.def(id).unwrap().food.unwrap())
    };
    let ((ears, old), (grain, new)) = (def("grain-ears"), def("grain"));
    assert_eq!(
        (old.fresh_hours, old.rot_hours),
        (new.fresh_hours, new.rot_hours)
    );
    let raw = old.plain().unwrap();
    assert!(raw.satiety.is_none() && raw.stew.is_none());
    let mut inventory = Inventory::default();
    let mut stack = ItemStack::fresh(ears, 2, &content).unwrap();
    stack.spoil = Some(400 * 60);
    inventory.craft[0] = Some(stack);
    let made = inventory.craft_output(&content).unwrap();
    assert_eq!((made.item, made.spoil), (grain, Some(400 * 60)));
}

/// The books find all entries about a block and nothing else, also under other IDs.
#[test]
fn books_find_every_entry_of_a_block() {
    let local = Fixtures::bundled();
    let mut blocks = local.blocks.codes();
    blocks[1..].reverse();
    // The items of blocks follow the order of their blocks.
    let is_block = |code: &String| local.blocks.id(code).is_some();
    let items = local.items.codes().into_iter();
    let (mut items, loose): (Vec<_>, Vec<_>) = items.partition(is_block);
    items.reverse();
    items.extend(loose);
    let remote = local.reordered(&blocks, &items).unwrap();
    let mut found = [0; 2];
    for (id, def) in local.blocks.iter() {
        let other = remote.blocks.id(&def.code).unwrap();
        for (content, id) in [(&local, id), (&remote, other)] {
            let all = content.processing.all().iter();
            let all = all.filter(|it| it.is_at(id)).map(|it| it.id);
            let at = content.processing.at(id).map(|it| it.id);
            found[0] += all.clone().count();
            assert!(at.eq(all), "{}", def.code);
        }
        let stores: Vec<_> = local.stables.at(id).collect();
        assert!(remote.stables.at(other).eq(stores.iter().copied()));
        found[1] += stores.len();
    }
    assert!(found[0] > 60 && found[1] > 20, "{found:?}");
}
