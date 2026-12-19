use std::path::Path;

use voxelith_core::{
    BlockDef, BlockRegistry,
    ClickButton::{self, Left, Right},
    Content,
    GameMode::{Creative, Survival},
    Inventory,
    InventoryAction::{self, *},
    ItemContext, ItemDef, ItemId, ItemStack, Outcome,
    SlotRef::{self, *},
};

/// Resolve all fixtures from the same definitions used by gameplay.
struct Pack(Content);

impl Pack {
    /// Load the shipped recipes and block tables.
    fn load() -> Self {
        Self(
            Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
                .expect("base content"),
        )
    }

    /// Use survival unless a test explicitly switches modes.
    fn context(&self) -> ItemContext<'_> {
        ItemContext {
            content: &self.0,
            mode: Survival,
        }
    }

    /// Build a stack with the pack's initial durability.
    fn stack(&self, code: &str, count: u16) -> ItemStack {
        let item = self
            .0
            .items
            .id(&format!("base:{code}"))
            .expect("fixture item");
        ItemStack {
            item,
            count,
            durability: self
                .0
                .items
                .def(item)
                .expect("item")
                .tool
                .map(|tool| tool.durability),
        }
    }

    /// Look up the held item for a mining query.
    fn held(&self, code: &str) -> Option<&ItemDef> {
        self.0.items.def(self.stack(code, 1).item)
    }

    /// Resolve a block by its stable pack name.
    fn block(&self, code: &str) -> &BlockDef {
        let blocks = &self.0.blocks;
        blocks
            .def(blocks.id(&format!("base:{code}")).expect("fixture block"))
            .expect("block")
    }

    /// Send a click through the same serialized action used for prediction.
    fn click(
        &self,
        inv: &mut Inventory,
        slot: SlotRef,
        button: ClickButton,
        shift: bool,
    ) -> Outcome {
        let action = Click {
            slot,
            button,
            shift,
        };
        let bytes = postcard::to_stdvec(&action).expect("encode click");
        let decoded: InventoryAction =
            postcard::from_bytes(&bytes).expect("decode click");
        assert_eq!(action, decoded);
        inv.apply(&decoded, &self.context()).expect("valid click")
    }
}

/// Preserve total count across a capped merge and a rounded split.
#[test]
fn stack_merge_and_split() {
    let pack = Pack::load();
    let stone = |count| Some(pack.stack("stone", count));
    let mut inv = Inventory::builder().cursor(stone(30)).build();
    inv.hotbar[0] = stone(40);
    pack.click(&mut inv, Hotbar(0), Left, false);
    assert_eq!((inv.hotbar[0], inv.cursor), (stone(64), stone(6)));
    pack.click(&mut inv, Backpack(0), Left, false);
    inv.hotbar[1] = stone(7);
    pack.click(&mut inv, Hotbar(1), Right, false);
    assert_eq!((inv.hotbar[1], inv.cursor), (stone(3), stone(4)));

    // Pickup must spread large drops across slots without losing the tail.
    inv.hotbar.fill(stone(64));
    inv.backpack.fill(stone(64));
    inv.backpack[1] = stone(62);
    inv.hotbar[0] = None;
    assert_eq!(
        inv.insert(pack.stack("stone", 70), &pack.context()),
        stone(4)
    );
    assert_eq!((inv.backpack[1], inv.hotbar[0]), (stone(64), stone(64)));
}

/// Cover ordinary clicks, output restrictions, selection, throwing and invalid requests.
#[test]
fn click_semantics_match_spec() {
    let pack = Pack::load();
    let ctx = pack.context();
    let stone = |count| Some(pack.stack("stone", count));
    let stick = Some(pack.stack("stick", 1));
    let mut inv = Inventory::default();
    inv.hotbar[9] = stone(7);
    inv.backpack[0] = stick;
    pack.click(&mut inv, Hotbar(9), Left, false);
    assert_eq!((inv.cursor, inv.hotbar[9]), (stone(7), None));
    pack.click(&mut inv, Craft(0), Left, false);
    assert_eq!((inv.cursor, inv.craft[0]), (None, stone(7)));
    pack.click(&mut inv, Craft(0), Right, false);
    assert_eq!((inv.cursor, inv.craft[0]), (stone(4), stone(3)));
    pack.click(&mut inv, Hotbar(9), Right, false);
    pack.click(&mut inv, Hotbar(9), Right, false);
    assert_eq!((inv.cursor, inv.hotbar[9]), (stone(2), stone(2)));
    assert_eq!(
        pack.click(&mut inv, Backpack(0), Right, false),
        Outcome::Unchanged
    );
    pack.click(&mut inv, Craft(0), Left, false);
    assert_eq!((inv.cursor, inv.craft[0]), (None, stone(5)));
    pack.click(&mut inv, Craft(0), Left, false);
    pack.click(&mut inv, Backpack(0), Left, false);
    assert_eq!((inv.cursor, inv.backpack[0]), (stick, stone(5)));
    assert_eq!(
        pack.click(&mut inv, CraftOutput, Left, false),
        Outcome::Unchanged
    );
    assert_eq!(inv.cursor, stick);

    assert_eq!(inv.apply(&Select(9), &ctx), Ok(Outcome::Changed));
    assert_eq!(inv.selected_stack(), stone(2).as_ref());
    let one = Drop { all: false };
    let all = Drop { all: true };
    assert_eq!(
        inv.apply(&one, &ctx),
        Ok(Outcome::Thrown(vec![pack.stack("stone", 1)]))
    );
    // Q ignores a dragged stack; an empty cursor must never fall back to the hotbar.
    assert_eq!(inv.cursor, stick);
    assert_eq!(
        inv.apply(&DropCursor, &ctx),
        Ok(Outcome::Thrown(vec![pack.stack("stick", 1)]))
    );
    assert_eq!(inv.apply(&DropCursor, &ctx), Ok(Outcome::Unchanged));
    assert_eq!(inv.selected_stack(), stone(1).as_ref());
    pack.click(&mut inv, Backpack(0), Left, true);
    assert_eq!(
        inv.apply(&all, &ctx),
        Ok(Outcome::Thrown(vec![pack.stack("stone", 6)]))
    );
    assert_eq!(inv.apply(&one, &ctx), Ok(Outcome::Unchanged));
    for slot in [Hotbar(10), Backpack(30), Craft(9)] {
        inv.apply(
            &Click {
                slot,
                button: Left,
                shift: true,
            },
            &ctx,
        )
        .expect_err("invalid slot");
    }
    inv.apply(&Select(10), &ctx).expect_err("invalid selection");
    assert_eq!(inv.selected, 9);
}

/// Fill partial stacks before empty slots and retain any blocked remainder.
#[test]
fn shift_click_quick_move() {
    let pack = Pack::load();
    let stone = |count| Some(pack.stack("stone", count));
    let mut inv = Inventory::default();
    inv.hotbar[0] = stone(12);
    inv.backpack[29] = stone(60);
    pack.click(&mut inv, Hotbar(0), Left, true);
    assert_eq!(
        (inv.hotbar[0], inv.backpack[29], inv.backpack[0]),
        (None, stone(64), stone(8))
    );
    inv.hotbar[9] = stone(63);
    pack.click(&mut inv, Backpack(0), Left, true);
    assert_eq!(
        (inv.backpack[0], inv.hotbar[9], inv.hotbar[0]),
        (None, stone(64), stone(7))
    );
    inv.backpack.fill(stone(64));
    inv.backpack[4] = stone(61);
    inv.craft[8] = stone(4);
    pack.click(&mut inv, Craft(8), Left, true);
    assert_eq!((inv.backpack[4], inv.craft[8]), (stone(64), stone(1)));
}

/// Take whole batches only and charge the matching wildcard tool once per batch.
#[test]
fn craft_output_consumes_ingredients_and_tool_durability() {
    let pack = Pack::load();
    let mut inv = Inventory::default();
    let mut axe = pack.stack("stone-axe", 1);
    inv.craft[0] = Some(axe);
    inv.craft[8] = Some(pack.stack("log-oak", 2));
    let planks = |count| Some(pack.stack("planks", count));
    assert_eq!(inv.craft_output(&pack.context()), planks(4));
    for cursor in [Some(pack.stack("stick", 1)), planks(61)] {
        inv.cursor = cursor;
        let before = inv.clone();
        assert_eq!(
            pack.click(&mut inv, CraftOutput, Left, false),
            Outcome::Unchanged
        );
        assert_eq!(inv, before);
    }
    inv.cursor = None;
    pack.click(&mut inv, CraftOutput, Left, false);
    axe.durability = Some(79);
    assert_eq!(
        (inv.cursor, inv.craft[0], inv.craft[8]),
        (planks(4), Some(axe), Some(pack.stack("log-oak", 1)))
    );
    pack.click(&mut inv, CraftOutput, Left, false);
    assert_eq!((inv.cursor, inv.craft[8]), (planks(8), None));
    assert_eq!(inv.craft_output(&pack.context()), None);
}

/// Slide the knife into each valid origin and check the axe's handedness.
#[test]
fn shaped_recipe_translates_but_does_not_mirror() {
    let pack = Pack::load();
    let mut inv = Inventory::default();
    let s = Some(pack.stack("stone", 1));
    let t = Some(pack.stack("stick", 1));
    for origin in 0..6 {
        inv.craft.fill(None);
        inv.craft[origin] = s;
        inv.craft[origin + 3] = t;
        assert_eq!(
            inv.craft_output(&pack.context()),
            Some(pack.stack("stone-knife", 1))
        );
    }
    inv.craft = [s, s, None, t, s, None, t, None, None];
    assert_eq!(inv.craft_output(&pack.context()), None);
    inv.craft = [s, s, None, s, t, None, None, t, None];
    assert_eq!(
        inv.craft_output(&pack.context()),
        Some(pack.stack("stone-axe", 1))
    );
}

/// Reject stray cells in both a shaped and an unordered recipe.
#[test]
fn recipe_rejects_extra_items() {
    let pack = Pack::load();
    let mut inv = Inventory::default();
    let s = Some(pack.stack("stone", 1));
    let t = Some(pack.stack("stick", 1));
    inv.craft = [s, s, s, None, t, None, None, t, None];
    assert_eq!(
        inv.craft_output(&pack.context()),
        Some(pack.stack("stone-pickaxe", 1))
    );
    inv.craft[8] = t;
    assert_eq!(inv.craft_output(&pack.context()), None);
    inv.craft = [
        Some(pack.stack("log-pine", 1)),
        Some(pack.stack("stone-axe", 1)),
        t,
        None,
        None,
        None,
        None,
        None,
        None,
    ];
    assert_eq!(inv.craft_output(&pack.context()), None);
}

/// Stop on the final tool use and never insert part of a batch.
#[test]
fn shift_craft_stops_when_tool_breaks() {
    let pack = Pack::load();
    let mut inv = Inventory::default();
    let mut axe = pack.stack("stone-axe", 1);
    axe.durability = Some(2);
    inv.craft[1] = Some(axe);
    inv.craft[6] = Some(pack.stack("log-birch", 5));
    let planks = |count| Some(pack.stack("planks", count));
    inv.backpack.fill(planks(64));
    inv.hotbar.fill(planks(64));
    inv.backpack[0] = planks(61);
    let before = inv.clone();
    assert_eq!(
        pack.click(&mut inv, CraftOutput, Left, true),
        Outcome::Unchanged
    );
    assert_eq!(inv, before);
    inv.hotbar[0] = None;
    pack.click(&mut inv, CraftOutput, Left, true);
    assert_eq!((inv.backpack[0], inv.hotbar[0]), (planks(64), planks(5)));
    assert_eq!(
        (inv.craft[1], inv.craft[6], inv.cursor),
        (None, Some(pack.stack("log-birch", 3)), None)
    );
}

/// Apply the speed bonus only for the requested tool kind.
#[test]
fn mining_time_formula() {
    let pack = Pack::load();
    let pick = pack.held("stone-pickaxe");
    let axe = pack.held("stone-axe");
    let granite = pack.block("granite");
    let log = pack.block("log-oak");
    assert!(granite.wears(pick));
    assert!(!granite.wears(axe));
    assert!(!granite.wears(None));
    assert_eq!(granite.mining_seconds(pick, Survival), Some(2.));
    assert_eq!(granite.mining_seconds(None, Survival), None);
    assert_eq!(granite.mining_seconds(axe, Survival), None);
    assert_eq!(log.mining_seconds(None, Survival), Some(3.));
    assert_eq!(log.mining_seconds(axe, Survival), Some(1.));
    assert_eq!(
        pack.block("soil-medium").mining_seconds(pick, Survival),
        Some(1.)
    );
    assert_eq!(granite.mining_seconds(None, Creative), Some(0.));
}

/// Even a matching kind must satisfy the required tier.
#[test]
fn tier_too_low_cannot_mine() {
    let pack = Pack::load();
    let mut block = pack.block("granite").clone();
    block.tier = 2;
    assert_eq!(
        block.mining_seconds(pack.held("stone-pickaxe"), Survival),
        None
    );
}

/// Preserve unbreakable fluids even when creative mining skips the timer.
#[test]
fn hardness_zero_is_instant_negative_is_unbreakable() {
    let pack = Pack::load();
    for mode in [Survival, Creative] {
        assert_eq!(
            pack.block("loose-stones").mining_seconds(None, mode),
            Some(0.)
        );
        assert_eq!(pack.block("water-fresh").mining_seconds(None, mode), None);
    }
}

/// Check probabilities and both inclusive endpoints with a reproducible sequence.
#[test]
fn drops_table_counts_and_chance() {
    let pack = Pack::load();
    let mut rng = fastrand::Rng::with_seed(42);
    let leaf = &pack.block("leaves-oak").drops[0];
    let granite = &pack.block("granite").drops[0];
    let mut sticks = 0;
    let mut counts = std::collections::BTreeSet::new();
    for _ in 0..1000 {
        if let Some(stack) = leaf.roll(&mut rng) {
            assert_eq!(stack, pack.stack("stick", 1));
            sticks += stack.count;
        }
        let stack = granite.roll(&mut rng).expect("guaranteed stone");
        assert_eq!(stack, pack.stack("stone", stack.count));
        counts.insert(stack.count);
    }
    assert!((70..=130).contains(&sticks), "{sticks} sticks");
    assert_eq!(counts, [2, 3, 4].into_iter().collect());
}

/// Restrict creative picks, round-trip a snapshot and compare placement costs.
#[test]
fn creative_mode_places_without_consuming() {
    let pack = Pack::load();
    let ctx = pack.context();
    let creative = ItemContext {
        mode: Creative,
        ..ctx
    };
    let mut inv = Inventory::default();
    let blocks = pack.stack("planks", 64);
    let pick = CreativePick(blocks.item);
    inv.apply(&pick, &ctx).expect_err("survival pick");
    inv.apply(&CreativePick(ItemId(0)), &creative)
        .expect_err("air");
    inv.apply(&pick, &creative).expect("creative pick");
    assert_eq!(inv.cursor, Some(blocks));
    pack.click(&mut inv, Hotbar(0), Left, false);
    assert!(inv.consume_selected(&creative));
    assert_eq!(inv.selected_stack(), Some(&blocks));
    assert!(inv.consume_selected(&ctx));
    assert_eq!(inv.hotbar[0], Some(pack.stack("planks", 63)));
    let mut axe = pack.stack("stone-axe", 1);
    inv.apply(&CreativePick(axe.item), &creative).expect("tool");
    assert_eq!(inv.cursor, Some(axe));
    let bytes = postcard::to_stdvec(&inv).expect("encode inventory");
    assert_eq!(
        postcard::from_bytes::<Inventory>(&bytes).expect("decode inventory"),
        inv
    );
    assert_eq!(
        serde_json::to_string(&Survival).expect("mode"),
        r#""survival""#
    );
    axe.durability = Some(1);
    inv.hotbar[0] = Some(axe);
    inv.damage_selected();
    assert_eq!(inv.selected_stack(), None);
}

/// Return cursor and grid overflow exactly once, including partial merges.
#[test]
fn close_overflow_returns_leftover() {
    let pack = Pack::load();
    let ctx = pack.context();
    let stone = |count| Some(pack.stack("stone", count));
    let stick = pack.stack("stick", 5);
    let mut inv = Inventory::builder()
        .backpack([stone(64); 30])
        .cursor(stone(7))
        .build();
    inv.craft[8] = Some(stick);
    assert_eq!(
        inv.apply(&Close, &ctx),
        Ok(Outcome::Thrown(vec![pack.stack("stone", 7), stick]))
    );
    assert_eq!((inv.cursor, inv.craft), (None, [None; 9]));
    assert_eq!(inv.apply(&Close, &ctx), Ok(Outcome::Unchanged));
    inv.backpack[0] = stone(61);
    inv.cursor = stone(5);
    assert_eq!(
        inv.apply(&Close, &ctx),
        Ok(Outcome::Thrown(vec![pack.stack("stone", 2)]))
    );
    assert_eq!(inv.backpack[0], stone(64));
}
