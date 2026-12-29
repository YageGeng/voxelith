//! Recipes by item, tag and tool, and the ones that contradict each other.
use voxelith_core::{
    ClickButton, ContainerMenu, Content, GameMode, Ingredient, Inventory,
    InventoryAction, ItemStack, RecipeShape, SlotRef, ToolKind,
};

use super::Fixtures;

impl Fixtures {
    /// Write a recipe for one stone from the fields that name its inputs.
    fn recipe(dir: &tempfile::TempDir, name: &str, inputs: &str) {
        let output = r#""output":{"item":"andesite","count":1}"#;
        let body = format!("{{{inputs},{output}}}");
        Self::write(dir, &format!("recipes/{name}"), body);
    }
}

/// Block items and standalone items share tags even when their runtime IDs change.
#[test]
fn tag_ingredient_matches_any_tagged_item() {
    let dir = Fixtures::crafting();
    for (file, body) in [
        (
            "blocks/rock",
            r#"{"code":"andesite","solid":true,"textures":{"all":"rock"},"tags":["stone","hard"]}"#,
        ),
        (
            "blocks/sand",
            r#"{"code":"sand","solid":true,"textures":{"all":"rock"},"tags":["loose"]}"#,
        ),
        (
            "items/pebble",
            r#"{"code":"pebble","texture":"rock","tags":["stone"]}"#,
        ),
        (
            "recipes/single",
            r#"{"ingredients":[{"tag":"stone"}],"output":{"item":"axe","count":1}}"#,
        ),
        (
            "recipes/loose",
            r#"{"ingredients":[{"tag":"loose"}],"output":{"item":"pebble","count":1}}"#,
        ),
        (
            "recipes/pair",
            r#"{"ingredients":[{"tag":"stone"},{"tag":"hard"}],"output":{"item":"andesite","count":1}}"#,
        ),
    ] {
        Fixtures::write(&dir, file, body);
    }
    let local = Content::load(dir.path()).unwrap();
    // Move both the shared block prefix and the standalone item suffix.
    let blocks = ["core:air", "test:sand", "test:andesite"].map(String::from);
    let items = ["test:sand", "test:andesite", "test:pebble", "test:axe"]
        .map(String::from);
    let remote = local.reordered(&blocks, &items).unwrap();
    let stone = local.items.tag("stone").expect("shared tag");
    for content in [&local, &remote] {
        assert_eq!(content.items.tag("stone"), Some(stone));
        assert_eq!(content.items.tag("missing"), None);
        let [rock, sand, pebble, axe] = ["andesite", "sand", "pebble", "axe"]
            .map(|code| {
                let item = content.items.id(&format!("test:{code}"));
                ItemStack::fresh(item.unwrap(), 1, content)
            });
        let mut inv = Inventory::default();
        for (input, expected) in
            [(rock, axe), (pebble, axe), (sand, pebble), (axe, None)]
        {
            inv.craft[0] = input;
            assert_eq!(inv.craft_output(content), expected);
        }
        // The first stack matches both tags. Only the pebble can be spared for "stone".
        inv.craft[0] = rock;
        inv.craft[8] = pebble;
        assert_eq!(inv.craft_output(content), rock);
        inv.craft[0] = pebble;
        assert_eq!(inv.craft_output(content), None);
    }
}

/// Preserve the first material slot when a second axe can pay the tool cost.
#[test]
fn shapeless_material_and_tool_costs_are_stable() {
    let dir = Fixtures::crafting();
    Fixtures::write(
        &dir,
        "items/axe",
        r#"{"code":"axe","texture":"rock","tags":["sharp"],
            "tool":{"kind":"axe","tier":2,"speed":3,"durability":5}}"#,
    );
    for inputs in [
        r#""ingredients":["axe",{"tool":"axe"}]"#,
        r#""ingredients":[{"tag":"sharp"},{"tool":"axe"}]"#,
        r#""ingredients":[{"tool":"axe"},{"tag":"sharp"}]"#,
    ] {
        Fixtures::recipe(&dir, "cut", inputs);
        let content = Content::load(dir.path()).unwrap();
        let axe = content.items.id("test:axe").unwrap();
        let mut inv = Inventory::default();
        inv.craft[0] = ItemStack::fresh(axe, 1, &content);
        inv.craft[8] = ItemStack::fresh(axe, 1, &content);
        // The crafting grid is available only on the player's own screen.
        ContainerMenu::builder()
            .inventory(&mut inv)
            .content(&content)
            .build()
            .apply(
                &InventoryAction::Click {
                    slot: SlotRef::CraftOutput,
                    button: ClickButton::Left,
                    shift: false,
                },
                GameMode::Survival,
            )
            .unwrap();
        assert_eq!(inv.craft[0], None, "{inputs}");
        assert_eq!(inv.craft[8].unwrap().durability, Some(4), "{inputs}");
    }
}

/// Pin the source and nested tag field for both recipe syntaxes.
#[test]
fn unknown_tag_rejected() {
    let dir = Fixtures::crafting();
    for (body, key) in [
        (
            r#""ingredients":["andesite",{"tag":"missing"}]"#,
            "ingredients[1].tag",
        ),
        (
            r#""shape":["P"],"keys":{"P":{"tag":"missing"}}"#,
            "keys.P.tag",
        ),
    ] {
        Fixtures::recipe(&dir, "bad", body);
        Fixtures::rejected(&dir, "recipes/bad", key, &["missing"]);
    }
}

/// Reject intersecting tag, item and tool inputs, including non-greedy pairings.
#[test]
fn overlapping_tag_recipes_rejected() {
    let dir = Fixtures::crafting();
    Fixtures::write(
        &dir,
        "items/axe",
        r#"{"code":"axe","texture":"rock","tags":["hard","sharp"],
            "tool":{"kind":"axe","tier":2,"speed":3,"durability":5}}"#,
    );
    Fixtures::write(
        &dir,
        "items/pebble",
        r#"{"code":"pebble","texture":"rock","tags":["hard","stone"]}"#,
    );
    for (first, second) in [
        (r#""axe""#, r#"{"tag":"sharp"}"#),
        (r#"{"tag":"sharp"}"#, r#"{"tool":"axe"}"#),
        (r#"{"tag":"hard"}"#, r#"{"tag":"stone"}"#),
        (r#""axe","pebble""#, r#"{"tag":"hard"},{"tag":"sharp"}"#),
    ] {
        for (name, inputs) in [("first", first), ("second", second)] {
            let inputs = format!(r#""ingredients":[{inputs}]"#);
            Fixtures::recipe(&dir, name, &inputs);
        }
        Fixtures::rejected(
            &dir,
            "recipes/second",
            "ingredients",
            &["first.json"],
        );
    }
}

/// Reject translated patterns, reordered multisets and overlapping tool predicates.
#[test]
fn ambiguous_recipes_rejected_at_load() {
    let dir = Fixtures::crafting();
    let loose = r#""ingredients":["andesite",{"tool":"axe"}]"#;
    let shaped = r#""shape":[" A "," R "],"keys":{"A":"axe","R":"andesite"}"#;
    for (first, second, field) in [
        (
            loose,
            r#""ingredients":[{"tool":"axe"},"andesite"]"#,
            "ingredients",
        ),
        (loose, shaped, "shape"),
        (
            shaped,
            r#""shape":["  ","T ","S "],"keys":{"T":{"tool":"axe"},"S":"andesite"}"#,
            "shape",
        ),
    ] {
        Fixtures::recipe(&dir, "first", first);
        Fixtures::recipe(&dir, "second", second);
        Fixtures::rejected(&dir, "recipes/second", field, &["first.json"]);
    }
    // A malformed recipe must identify its own key before overlap checking.
    for (bad, key) in [
        (r#""shape":["AAAA"],"keys":{"A":"axe"}"#, "shape[0]"),
        (r#""shape":["A"],"keys":{"A":"missing"}"#, "keys.A"),
        (r#""ingredients":["unknown"]"#, "ingredients[0]"),
        (
            r#""ingredients":[{"tool":"axe","typo":true}]"#,
            "ingredients[0].typo",
        ),
        (r#""ingredients":[{"tool":"spoon"}]"#, "ingredients[0].tool"),
        (
            r#""ingredients":[{"item":"axe","tier":2}]"#,
            "ingredients[0].tier",
        ),
        // Tag objects must be as strict as the original tool objects.
        (r#""ingredients":[{"tag":23}]"#, "ingredients[0].tag"),
        (
            r#""ingredients":[{"tool":"axe","tag":"stone"}]"#,
            "ingredients[0]",
        ),
        (r#""ingredients":[{"count":2}]"#, "ingredients[0]"),
        // A tool works once per batch, and a stack has to hold the whole amount.
        (
            r#""ingredients":[{"tool":"axe","count":2}]"#,
            "ingredients[0].count",
        ),
        (
            r#""ingredients":[{"item":"andesite","count":0}]"#,
            "ingredients[0].count",
        ),
        (
            r#""shape":["A"],"keys":{"A":{"item":"andesite","count":65}}"#,
            "keys.A.count",
        ),
        (
            r#""ingredients":[{"item":"andesite","count":-1}]"#,
            "ingredients[0].count",
        ),
    ] {
        Fixtures::recipe(&dir, "first", bad);
        Fixtures::rejected(&dir, "recipes/first", key, &[]);
    }
}

/// Check every shipped grid and output count. Heads of tools have their own test.
#[test]
fn base_recipes_load() {
    let content = Fixtures::bundled();
    let id = |name: &str| content.items.id(&format!("base:{name}")).unwrap();
    let recipes = content.recipes.all();
    // The same tag must be used in every cell that accepts mixed planks.
    let planks = content.items.tag("planks").expect("plank tag");
    for (output, count, rows) in [
        ("bow-drill", 1, "T  / T /  T"),
        ("fire-pit", 1, "STS/T T/STS"),
        ("stick", 4, "P/P"),
        ("chest", 1, "PPP/P P/PPP"),
        ("cobblestone", 1, "SS/SS"),
        ("slab-planks", 6, "PPP"),
        ("slab-cobblestone", 6, "CCC"),
    ] {
        let recipe = recipes
            .iter()
            .find(|r| {
                // The drill has a second way, with flax, which is there to stay.
                r.output == (id(output), count)
                    && (output != "bow-drill" || r.temporary)
            })
            .unwrap();
        let item = content.items.def(id(output)).unwrap();
        // The two temporary grids produce permanent fire content.
        assert_eq!(
            recipe.temporary,
            matches!(output, "bow-drill" | "fire-pit")
        );
        assert_eq!(item.tool.is_some(), output == "bow-drill");
        let cells = rows
            .chars()
            .filter(|c| *c != '/')
            .map(|c| match c {
                'S' => Some(Ingredient::Item(id("stone")).into()),
                'T' => Some(Ingredient::Item(id("stick")).into()),
                'C' => Some(Ingredient::Item(id("cobblestone")).into()),
                'P' => Some(Ingredient::Tag(planks).into()),
                _ => None,
            })
            .collect();
        assert_eq!(
            recipe.shape,
            RecipeShape::Shaped {
                width: rows.split('/').next().unwrap().len() as u8,
                height: rows.split('/').count() as u8,
                occupied_count: rows
                    .chars()
                    .filter(|c| c.is_ascii_uppercase())
                    .count(),
                cells
            }
        );
    }
}

/// Every log and an axe must yield four tagged planks of the same species.
#[test]
fn every_log_has_planks_recipe() {
    let content = Fixtures::bundled();
    let recipes = content.recipes.all();
    let planks = content.items.tag("planks").unwrap();
    // Discover every log in the pack, including species added after this test.
    for (log, item) in content.items.iter() {
        let Some(wood) = item.code.strip_prefix("base:log-") else {
            continue;
        };
        // Oak keeps its original output code for saved stacks.
        let code = if wood == "oak" {
            "base:planks".to_owned()
        } else {
            format!("base:planks-{wood}")
        };
        let output = content
            .items
            .id(&code)
            .unwrap_or_else(|| panic!("missing {code}"));
        assert!(
            content.items.def(output).unwrap().tags.contains(&planks),
            "{code}"
        );
        let shape = RecipeShape::Shapeless(vec![
            Ingredient::Item(log).into(),
            Ingredient::Tool(ToolKind::Axe, 0).into(),
        ]);
        assert!(
            recipes.iter().any(|r| r.output == (output, 4)
                && !r.temporary
                && r.shape == shape),
            "missing axe recipe for {wood}"
        );
    }
}

/// A cell can ask for several items. Whole batches take them and leave the rest.
#[test]
fn counted_cells_take_whole_batches() {
    let dir = Fixtures::crafting();
    Fixtures::write(
        &dir,
        "items/pebble",
        r#"{"code":"pebble","texture":"rock"}"#,
    );
    for inputs in [
        r#""shape":["PP"," R"],"keys":{"P":{"item":"pebble","count":2},"R":"andesite"}"#,
        r#""ingredients":["andesite",{"item":"pebble","count":2},{"count":2,"item":"pebble"}]"#,
    ] {
        Fixtures::recipe(&dir, "sorted", inputs);
        let content = Content::load(dir.path()).unwrap();
        let [pebble, rock] = ["pebble", "andesite"]
            .map(|code| content.items.id(&format!("test:{code}")).unwrap());
        let stack = |item, count| ItemStack::fresh(item, count, &content);
        let mut inv = Inventory::default();
        inv.craft[0] = stack(pebble, 1);
        inv.craft[1] = stack(pebble, 9);
        inv.craft[4] = stack(rock, 5);
        assert_eq!(inv.craft_output(&content), None, "{inputs}");
        inv.craft[0] = stack(pebble, 7);
        assert_eq!(inv.craft_output(&content), stack(rock, 1), "{inputs}");
        // The second click stops when the first cell runs short.
        for (shift, made, left) in [(false, 1, [5, 7, 4]), (true, 2, [1, 3, 2])]
        {
            ContainerMenu::builder()
                .inventory(&mut inv)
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
            let output = if shift { inv.hotbar[0] } else { inv.cursor };
            assert_eq!(output, stack(rock, made));
            let rest = [0, 1, 4].map(|i| inv.craft[i].unwrap().count);
            assert_eq!(rest, left, "{inputs}");
        }
    }
}

/// Different amounts of the same items would leave it open what a large stack makes.
#[test]
fn counts_do_not_tell_recipes_apart() {
    let dir = Fixtures::crafting();
    for (name, count) in [("first", 2), ("second", 3)] {
        let inputs =
            format!(r#""ingredients":[{{"item":"andesite","count":{count}}}]"#);
        Fixtures::recipe(&dir, name, &inputs);
    }
    Fixtures::rejected(&dir, "recipes/second", "ingredients", &["first.json"]);
}

/// The second batch can need the same inputs in the other order.
#[test]
fn batches_pair_loose_inputs_anew() {
    let dir = Fixtures::crafting();
    let inputs = r#""ingredients":[{"item":"andesite","count":2},"andesite"]"#;
    Fixtures::recipe(&dir, "pair", inputs);
    let content = Content::load(dir.path()).unwrap();
    let item = content.items.id("test:andesite").unwrap();
    let mut inventory = Inventory::default();
    inventory.craft[0] = ItemStack::fresh(item, 4, &content);
    inventory.craft[1] = ItemStack::fresh(item, 3, &content);
    let take = InventoryAction::Click {
        slot: SlotRef::CraftOutput,
        button: ClickButton::Left,
        shift: true,
    };
    ContainerMenu::builder()
        .inventory(&mut inventory)
        .content(&content)
        .build()
        .apply(&take, GameMode::Survival)
        .unwrap();
    assert_eq!(inventory.hotbar[0], ItemStack::fresh(item, 2, &content));
    let left = [0, 1].map(|i| inventory.craft[i].map(|stack| stack.count));
    assert_eq!(left, [Some(1), None]);
}

/// A copper tool is a head on a stick, a saw beats an axe, and a chisel takes metal apart
/// whether it has a handle or not. A stone hammer is too soft for all that takes a copper one.
#[test]
fn copper_goods_craft() {
    let content = Fixtures::bundled();
    let crafted = |cells: &[&str]| {
        let mut rows = [[""; 3]; 3];
        for (cell, code) in rows.iter_mut().flatten().zip(cells) {
            *cell = code;
        }
        Fixtures::crafted(&content, rows)
    };
    let made = |code: &str, count| Some((code.to_owned(), count));
    let heads = content.items.tag("copper-heads").unwrap();
    let mut tools = 0;
    for (_, def) in content.items.iter() {
        if !def.tags.contains(&heads) {
            continue;
        }
        let head = def.code.strip_prefix("base:").unwrap();
        let (tool, _) = head.rsplit_once('-').unwrap();
        // The stick stands right below the head.
        let rows = [[head, "", ""], ["stick", "", ""], [""; 3]];
        assert_eq!(Fixtures::crafted(&content, rows), made(tool, 1));
        let bits = crafted(&[head, "copper-chisel"]);
        assert_eq!(bits, made("copper-bits", 14), "{head}");
        let handle = crafted(&[tool, "copper-chisel"]);
        // Nothing tells the two chisels in the grid apart.
        let whole = made("copper-bits", 14).filter(|_| tool != "copper-chisel");
        assert_eq!(handle, whole, "{tool}");
        tools += 1;
    }
    assert_eq!(tools, 12);
    let [ingot, hammer] = ["copper-ingot", "copper-hammer"];
    let saw = "copper-saw";
    for (cells, code, count) in [
        (&["log-oak", saw][..], "planks", 6),
        (&["log-oak", "copper-axe"], "planks", 4),
        (&["log-willow", saw], "planks-willow", 6),
        (&["log-oak", "log-birch", saw], "firewood", 6),
        (&[ingot, "copper-chisel"], "copper-bits", 20),
        (&["copper-billet", "copper-chisel"], "copper-bits", 20),
        (&[ingot, hammer], "copper-fence", 4),
        (&[ingot, ingot, hammer], "copper-fence-gate", 1),
        (&[ingot, ingot, ingot, hammer], "copper-trough", 1),
        (&["copper-shears", "copper-chisel"], "copper-bits", 7),
        (&["copper-scale-armor", "copper-chisel"], "copper-bits", 56),
        (&["copper-anvil", "copper-chisel"], ingot, 7),
        (
            &["black-bronze-axe", "copper-chisel"],
            "black-bronze-bits",
            14,
        ),
        (
            &["tin-bronze-anvil", "copper-chisel"],
            "tin-bronze-ingot",
            7,
        ),
        (&["gold-ingot", "copper-chisel"], "gold-nugget", 20),
        (&["stone-axe", "copper-chisel"], "", 0),
        (&[ingot; 4], "", 0),
        (&["rope", "raw-hide", "raw-hide", ingot], "horse-tack", 1),
    ] {
        let expected = made(code, count).filter(|_| count > 0);
        assert_eq!(crafted(cells), expected, "{cells:?}");
        let soft: Vec<_> = cells
            .iter()
            .map(|it| if *it == hammer { "stone-hammer" } else { it })
            .collect();
        let expected = expected.filter(|_| !cells.contains(&hammer));
        assert_eq!(crafted(&soft), expected, "{soft:?}");
    }
    let c = "cobblestone";
    let rows = [[c, "", c], [c, "copper-bits", c], [""; 3]];
    let channels = Fixtures::crafted(&content, rows);
    assert_eq!(channels, made("water-channel", 4));
}
