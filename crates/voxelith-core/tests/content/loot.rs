//! What lies in the vessels that somebody has left behind.
use std::collections::{HashMap, HashSet};

use fastrand::Rng;
use serde_json::{Value, json};
use voxelith_core::{BlockDef, Content};

use super::Fixtures;

impl Fixtures {
    /// Lend the shipped vessels.
    fn vessels(content: &Content) -> impl Iterator<Item = &BlockDef> {
        let blocks = content.blocks.iter().map(|(_, def)| def);
        blocks.filter(|def| def.code.starts_with("base:cracked-vessel-"))
    }
}

/// Every draw takes another thing out, as often as the handbook says.
#[test]
fn vessels_hold_what_their_chances_promise() {
    const ROUNDS: u32 = 20_000;
    let content = Fixtures::bundled();
    let mut rng = Rng::with_seed(4);
    let mut kinds = 0;
    for def in Fixtures::vessels(&content) {
        kinds += 1;
        // Nobody can take a vessel along, whole or in pieces.
        assert!(def.no_item && def.mining.drops.is_empty());
        let loot = def.mining.loot.as_ref().unwrap();
        let mut found: HashMap<_, u32> = HashMap::new();
        for _ in 0..ROUNDS {
            let stacks = loot.draw(&mut rng, &content);
            let draws = usize::from(*loot.draws.start())
                ..=usize::from(*loot.draws.end());
            assert!(draws.contains(&stacks.len()));
            let items: HashSet<_> = stacks.iter().map(|it| it.item).collect();
            assert_eq!(items.len(), stacks.len());
            for stack in stacks {
                let mut entries = loot.entries.iter();
                let entry = entries.find(|it| it.item == stack.item).unwrap();
                assert!(entry.count.contains(&stack.count));
                let item = content.items.def(stack.item).unwrap();
                assert_eq!(stack.spoil, item.food.map(|_| 0));
                assert_eq!(
                    stack.durability.is_some(),
                    item.durability().is_some()
                );
                if let (Some(left), Some(new)) =
                    (stack.durability, item.durability())
                {
                    let share = f32::from(left) / f32::from(new);
                    // One use more or less after rounding.
                    let slack = 1. / f32::from(new);
                    assert!((0.3 - slack..=0.8 + slack).contains(&share));
                }
                *found.entry(stack.item).or_default() += 1;
            }
        }
        for (entry, chance) in loot.entries.iter().zip(loot.chances()) {
            let count = found.get(&entry.item).copied().unwrap_or_default();
            let share = count as f32 / ROUNDS as f32;
            assert!((share - chance).abs() < 0.015, "{share} {chance}");
        }
    }
    assert_eq!(kinds, 7);
}

/// No vessel has enough for a whole set of tools, or for a tool of copper. One of bronze is a
/// rare stroke of luck.
#[test]
fn vessels_are_no_shortcut() {
    let content = Fixtures::bundled();
    let copper = content.items.id("base:copper-nugget").unwrap();
    for def in Fixtures::vessels(&content) {
        let loot = def.mining.loot.as_ref().unwrap();
        let tools = loot
            .entries
            .iter()
            .filter(|it| content.items.def(it.item).unwrap().tool.is_some());
        assert!(*loot.draws.end() <= 2 || tools.count() <= 1, "{}", def.code);
        let mut nuggets = loot.entries.iter().filter(|it| it.item == copper);
        assert!(nuggets.all(|it| *it.count.end() <= 5));
        for (entry, chance) in loot.entries.iter().zip(loot.chances()) {
            let code = &content.items.def(entry.item).unwrap().code;
            let bronze = code.contains("bronze");
            assert!(!bronze || chance < 0.01, "{code}: {chance}");
            assert!(!bronze || code.starts_with("base:tin-"), "{code}");
        }
    }
}

/// The error names the field that no draw could work with.
#[test]
fn impossible_loot_is_rejected() {
    let entry = |item: &str, count: [u16; 2], weight: u16| json!({"item": item, "count": count, "weight": weight});
    let good = || entry("stone", [1, 2], 3);
    let loot = |draws: [u8; 2], entries: Vec<Value>| json!({"draws": draws, "entries": entries});
    for (loot, place) in [
        (loot([1, 1], vec![]), "loot.entries"),
        (loot([1, 1], vec![good(); 17]), "loot.entries"),
        (loot([0, 1], vec![good()]), "loot.draws"),
        (loot([2, 1], vec![good(); 2]), "loot.draws"),
        (loot([1, 2], vec![good()]), "loot.draws"),
        (loot([1, 5], vec![good(); 6]), "loot.draws"),
        (
            loot([1, 1], vec![entry("stone", [0, 1], 1)]),
            "loot.entries[0].count",
        ),
        (
            loot([1, 1], vec![entry("stone", [2, 1], 1)]),
            "loot.entries[0].count",
        ),
        (
            loot([1, 1], vec![entry("stone", [1, 1], 0)]),
            "loot.entries[0].weight",
        ),
        (
            loot([1, 1], vec![good(), entry("nothing", [1, 1], 1)]),
            "loot.entries[1].item",
        ),
        (
            loot([1, 1], vec![good(), entry("base:stone", [1, 1], 1)]),
            "loot.entries",
        ),
        (
            loot([1, 1], vec![entry("meal-stew", [1, 1], 1)]),
            "loot.entries[0].item",
        ),
    ] {
        let changes = [("blocks/skeleton", "loot", loot)];
        Fixtures::refused(
            &changes,
            &format!("blocks/skeleton.json at {place}"),
            "",
        );
    }
}
