//! What forging adds to a tool, from its head to its last use.
use voxelith_core::{
    ClickButton,
    GameMode::{Creative, Survival},
    Inventory, InventoryAction, ItemStack, Load, Quality, SavedStack,
    SlotRef::CraftOutput,
    Wear,
};

use super::{InventoryExt, Pack};

impl Pack {
    /// Make one thing of what lies in the grid.
    fn made(&self, grid: &[(usize, ItemStack)]) -> ItemStack {
        let mut inventory = Inventory::default();
        for &(slot, stack) in grid {
            *inventory.craft.get_mut(slot).expect("a cell") = Some(stack);
        }
        inventory.craft_output(&self.0).expect("a recipe")
    }

    /// Make a stack of the better quality.
    fn forged(&self, code: &str) -> ItemStack {
        self.stack(code, 1).of_quality(Quality::Forged, &self.0)
    }
}

/// A tool is as good as its head, and lasts accordingly. Everything else stays plain.
#[test]
fn tools_are_as_good_as_their_heads() {
    let pack = Pack::load();
    let stick = pack.stack("stick", 1);
    for (head, quality, uses) in [
        (pack.stack("stone-pickaxe-head", 1), Quality::Plain, 100),
        (pack.forged("stone-pickaxe-head"), Quality::Forged, 150),
    ] {
        // The head itself has no life of its own.
        assert_eq!(head.durability, None);
        let tool = pack.made(&[(0, head), (3, stick)]);
        assert_eq!((tool.quality, tool.durability), (quality, Some(uses)));
    }
    let stone =
        pack.made(&[(0, pack.stack("stone-pickaxe-head", 1)), (3, stick)]);
    assert_eq!(stone, pack.stack("stone-pickaxe", 1));
    // A better stick makes no better tool out of something plain, but the best part counts.
    let mixed = pack.made(&[
        (0, pack.stack("stone-pickaxe-head", 1)),
        (3, pack.forged("stick")),
    ]);
    assert_eq!(mixed.quality, Quality::Forged);
}

/// The warning, the last use and the limit of a saved tool all follow the longer life.
#[test]
fn the_longer_life_counts_everywhere() {
    let pack = Pack::load();
    let items = &pack.0.items;
    let worn = |stack: ItemStack, left| ItemStack {
        durability: Some(left),
        ..stack
    };
    let [plain, forged] =
        [pack.stack("stone-pickaxe", 1), pack.forged("stone-pickaxe")];
    // Fifteen percent are left at 15 of 100 uses, and before 23 of 150.
    for (tool, limit) in [(plain, 15), (forged, 22)] {
        let news = |before, after| {
            let [before, after] = [before, after].map(|left| worn(tool, left));
            Wear::between(Some(before), Some(after), items)
        };
        assert_eq!(news(limit + 1, limit), Some(Wear::Low(tool.item)));
        assert_eq!(news(limit + 2, limit + 1), None);
        assert_eq!(news(limit, limit - 1), None);
    }
    for (tool, saved, kept) in [
        (plain, 100, 100),
        (plain, 150, 100),
        (forged, 150, 150),
        (forged, 149, 149),
        (forged, 9000, 150),
    ] {
        let saved = SavedStack::from((worn(tool, saved), &pack.0));
        let loaded = saved.resolve(&pack.0).unwrap();
        assert_eq!(loaded, worn(tool, kept));
    }
}

/// Better tools dig faster, but only where they are the right ones.
#[test]
fn forged_tools_dig_faster() {
    let pack = Pack::load();
    let seconds = |tool: Option<ItemStack>, block: &str, mode| {
        let mut inventory = Inventory::default();
        inventory.hotbar[0] = tool;
        let held = inventory.mining_tool();
        held.seconds(pack.block(block), mode, &pack.0.items)
    };
    let [plain, forged] =
        [pack.stack("stone-pickaxe", 1), pack.forged("stone-pickaxe")];
    let slow = seconds(Some(plain), "granite", Survival).unwrap();
    let fast = seconds(Some(forged), "granite", Survival).unwrap();
    assert!((slow / fast - 1.1).abs() < 1e-4, "{slow} {fast}");
    // A plain tool takes exactly as long as before.
    let held = pack.held("stone-pickaxe");
    let granite = pack.block("granite");
    assert_eq!(Some(slow), granite.mining_seconds(held, Survival));
    // Nothing helps a pickaxe with soil, and creative players need no time.
    for tool in [None, Some(plain), Some(forged)] {
        let soil = seconds(tool, "soil-low", Survival);
        assert_eq!(soil, seconds(None, "soil-low", Survival));
        assert_eq!(seconds(tool, "granite", Creative), Some(0.));
    }
    let mut inventory = Inventory::default();
    inventory.hotbar[0] = Some(plain);
    let before = inventory.mining_tool();
    // An exchange for a better tool with the same wear is still another tool.
    inventory.hotbar[0] = Some(ItemStack {
        durability: plain.durability,
        ..forged
    });
    assert_ne!(inventory.mining_tool(), before);
}

/// Pieces of different quality, heat or shape never become one stack.
#[test]
fn unlike_metal_stays_apart() {
    let pack = Pack::load();
    let shoes = pack.stack("copper-horseshoe", 4);
    let forged = shoes.of_quality(Quality::Forged, &pack.0);
    assert!(!shoes.compatible(&forged) && forged.compatible(&forged));
    let shape = &pack.0.smithing.all()[0];
    let billet = pack.stack("copper-billet", 1);
    let begun = ItemStack {
        load: Some(Load::Billet(shape.start())),
        ..billet
    };
    assert!(!billet.compatible(&begun));
    let mut inventory = Inventory::default();
    inventory.craft[0] = Some(pack.forged("stone-pickaxe-head"));
    inventory.craft[3] = Some(pack.stack("stick", 1));
    let take = InventoryAction::Click {
        slot: CraftOutput,
        button: ClickButton::Left,
        shift: true,
    };
    inventory.apply(&take, &pack.0).unwrap();
    let tool = inventory.stacks().next().copied();
    assert_eq!(tool, Some(pack.forged("stone-pickaxe")));
    assert_eq!(inventory.craft, [None; 9]);
}
