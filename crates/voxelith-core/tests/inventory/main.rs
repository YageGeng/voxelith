mod basket;
mod dyeing;
mod keeping;
mod layers;
mod mending;
mod menu;
mod quality;

use std::{path::Path, sync::LazyLock};

use voxelith_core::{
    BlockDef, BlockRegistry,
    ClickButton::{self, Left, Right},
    ContainerMenu, Content, FoodCategory, FoodDef,
    GameMode::{Creative, Survival},
    HeldSlot, Inventory,
    InventoryAction::{self, *},
    ItemDef, ItemId, ItemStack, RenderLayer, SavedStack,
    SlotRef::{self, *},
    ToolKind, Wear,
};

/// Keep plain inventory fixtures independent of chest setup.
trait InventoryExt {
    /// Apply a survival action and return what leaves the inventory.
    fn apply(
        &mut self,
        action: &InventoryAction,
        content: &Content,
    ) -> Result<Vec<ItemStack>, &'static str>;

    /// Apply a legal action that has nothing to do.
    fn idle(&mut self, action: &InventoryAction, content: &Content);

    /// Pick an item in creative mode.
    fn pick(
        &mut self,
        item: ItemId,
        content: &Content,
    ) -> Result<Vec<ItemStack>, &'static str>;
}

impl InventoryExt for Inventory {
    /// Exercise the same menu transitions as prediction and server validation.
    fn apply(
        &mut self,
        action: &InventoryAction,
        content: &Content,
    ) -> Result<Vec<ItemStack>, &'static str> {
        ContainerMenu::builder()
            .inventory(self)
            .content(content)
            .build()
            .apply(action, Survival)
    }

    /// Neither the inventory nor the world may notice the action.
    #[track_caller]
    fn idle(&mut self, action: &InventoryAction, content: &Content) {
        let before = self.clone();
        assert_eq!(self.apply(action, content), Ok(vec![]), "{action:?}");
        assert_eq!(*self, before, "{action:?}");
    }

    /// Only this action depends on the mode.
    fn pick(
        &mut self,
        item: ItemId,
        content: &Content,
    ) -> Result<Vec<ItemStack>, &'static str> {
        ContainerMenu::builder()
            .inventory(self)
            .content(content)
            .build()
            .apply(&CreativePick(item), Creative)
    }
}

/// Resolve all fixtures from the same definitions used by gameplay.
struct Pack(Content);

impl Pack {
    /// Load the shipped recipes and block tables.
    fn load() -> Self {
        static PACK: LazyLock<Content> = LazyLock::new(|| {
            Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
                .expect("base pack")
        });
        Self(PACK.clone())
    }

    /// Use gameplay initialization so fixtures also carry fresh food ages.
    fn stack(&self, code: &str, count: u16) -> ItemStack {
        let item = self
            .0
            .items
            .id(&format!("base:{code}"))
            .expect("fixture item");
        ItemStack::fresh(item, count, &self.0).expect("item")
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
    ) {
        let action = Click {
            slot,
            button,
            shift,
        };
        let bytes = postcard::to_stdvec(&action).expect("encode click");
        let decoded: InventoryAction =
            postcard::from_bytes(&bytes).expect("decode click");
        assert_eq!(action, decoded);
        assert_eq!(inv.apply(&decoded, &self.0), Ok(vec![]));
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
    assert_eq!(inv.insert(pack.stack("stone", 70), &pack.0), stone(4));
    assert_eq!((inv.backpack[1], inv.hotbar[0]), (stone(64), stone(64)));
}

/// Cover ordinary clicks, output restrictions, selection, throwing and invalid requests.
#[test]
fn click_semantics_match_spec() {
    let pack = Pack::load();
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
    // Either button exchanges stacks of different kinds.
    pack.click(&mut inv, Backpack(0), Right, false);
    assert_eq!((inv.cursor, inv.backpack[0]), (stick, stone(2)));
    pack.click(&mut inv, Backpack(0), Right, false);
    assert_eq!((inv.cursor, inv.backpack[0]), (stone(2), stick));
    pack.click(&mut inv, Craft(0), Left, false);
    assert_eq!((inv.cursor, inv.craft[0]), (None, stone(5)));
    pack.click(&mut inv, Craft(0), Left, false);
    pack.click(&mut inv, Backpack(0), Left, false);
    assert_eq!((inv.cursor, inv.backpack[0]), (stick, stone(5)));
    pack.click(&mut inv, CraftOutput, Left, false);
    assert_eq!(inv.cursor, stick);

    assert_eq!(inv.apply(&Select(9), &pack.0), Ok(vec![]));
    // Resolve the hand captured by the selection before and after Q.
    let hand = HeldSlot::Hotbar(inv.selected);
    assert_eq!(inv.held(hand), stone(2).as_ref());
    let one = Drop { all: false };
    let all = Drop { all: true };
    assert_eq!(inv.apply(&one, &pack.0), Ok(vec![pack.stack("stone", 1)]));
    // Q ignores a dragged stack; an empty cursor must never fall back to the hotbar.
    assert_eq!(inv.cursor, stick);
    assert_eq!(
        inv.apply(&DropCursor { all: true }, &pack.0),
        Ok(vec![pack.stack("stick", 1)])
    );
    inv.idle(&DropCursor { all: true }, &pack.0);
    assert_eq!(inv.held(hand), stone(1).as_ref());
    pack.click(&mut inv, Backpack(0), Left, true);
    assert_eq!(inv.apply(&all, &pack.0), Ok(vec![pack.stack("stone", 6)]));
    inv.idle(&one, &pack.0);
    for slot in [Hotbar(10), Backpack(30), Craft(9)] {
        inv.apply(
            &Click {
                slot,
                button: Left,
                shift: true,
            },
            &pack.0,
        )
        .expect_err("invalid slot");
    }
    inv.apply(&Select(10), &pack.0)
        .expect_err("invalid selection");
    assert_eq!(inv.selected, 9);
}

/// Fill partial stacks before empty slots, and send ingredients on to the hotbar.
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
    assert_eq!(
        (inv.backpack[4], inv.hotbar[0], inv.craft[8]),
        (stone(64), stone(8), None)
    );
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
    assert_eq!(inv.craft_output(&pack.0), planks(4));
    for cursor in [Some(pack.stack("stick", 1)), planks(61)] {
        inv.cursor = cursor;
        let before = inv.clone();
        pack.click(&mut inv, CraftOutput, Left, false);
        assert_eq!(inv, before);
    }
    inv.cursor = None;
    pack.click(&mut inv, CraftOutput, Left, false);
    axe.durability = Some(99);
    assert_eq!(
        (inv.cursor, inv.craft[0], inv.craft[8]),
        (planks(4), Some(axe), Some(pack.stack("log-oak", 1)))
    );
    pack.click(&mut inv, CraftOutput, Left, false);
    assert_eq!((inv.cursor, inv.craft[8]), (planks(8), None));
    assert_eq!(inv.craft_output(&pack.0), None);
}

/// Each kind of log yields four matching planks while oak keeps its saved code.
#[test]
fn each_log_crafts_its_own_planks() {
    let pack = Pack::load();
    let mut inv = Inventory::default();
    inv.craft[8] = Some(pack.stack("stone-axe", 1));
    for (log, planks) in [
        ("log-oak", "base:planks"),
        ("log-birch", "base:planks-birch"),
        ("log-pine", "base:planks-pine"),
        // Verify the new recipes through the inventory matcher as well as the loader.
        ("log-spruce", "base:planks-spruce"),
        ("log-acacia", "base:planks-acacia"),
        ("log-jungle", "base:planks-jungle"),
        ("log-willow", "base:planks-willow"),
        ("log-mangrove", "base:planks-mangrove"),
    ] {
        inv.craft[1] = Some(pack.stack(log, 1));
        let output = inv.craft_output(&pack.0).expect("sawn planks");
        let def = pack.0.items.def(output.item).expect("plank item");
        assert_eq!((def.code.as_str(), output.count), (planks, 4), "{log}");
    }
}

/// Shift-crafting a mixed ring must charge every cell until the smallest stack runs out.
#[test]
fn chest_accepts_mixed_planks() {
    let pack = Pack::load();
    let oak = Some(pack.stack("planks", 5));
    let birch = Some(pack.stack("planks-birch", 4));
    let pine = Some(pack.stack("planks-pine", 3));
    let mut inv = Inventory::builder()
        .craft([oak, birch, oak, birch, None, pine, oak, birch, oak])
        .build();
    assert_eq!(inv.craft_output(&pack.0), Some(pack.stack("chest", 1)));
    pack.click(&mut inv, CraftOutput, Left, true);
    assert_eq!(inv.hotbar[0], Some(pack.stack("chest", 3)));
    assert_eq!(inv.cursor, None);
    let oak = Some(pack.stack("planks", 2));
    let birch = Some(pack.stack("planks-birch", 1));
    assert_eq!(
        inv.craft,
        [oak, birch, oak, birch, None, None, oak, birch, oak]
    );
    assert_eq!(inv.craft_output(&pack.0), None);

    // A ring made entirely of new plank species uses the same chest recipe.
    let s = Some(pack.stack("planks-spruce", 1));
    let j = Some(pack.stack("planks-jungle", 1));
    inv.craft = [s, j, s, j, None, j, s, j, s];
    pack.click(&mut inv, CraftOutput, Left, false);
    assert_eq!(inv.cursor, Some(pack.stack("chest", 1)));
    assert_eq!(inv.craft, [None; 9]);
}

/// All species can share the same stick and slab patterns, but logs cannot substitute.
#[test]
fn stick_and_slab_accept_any_planks() {
    let pack = Pack::load();
    let mut inv = Inventory::default();
    let mut planks = ["planks", "planks-birch", "planks-pine"]
        .map(|code| Some(pack.stack(code, 1)));
    for _ in 0..3 {
        let [a, b, c] = planks;
        inv.craft = [None, None, None, None, a, None, None, b, None];
        assert_eq!(inv.craft_output(&pack.0), Some(pack.stack("stick", 4)));
        inv.craft = [None, None, None, None, None, None, a, b, c];
        assert_eq!(
            inv.craft_output(&pack.0),
            Some(pack.stack("slab-planks", 6))
        );
        inv.craft[7] = Some(pack.stack("log-oak", 1));
        assert_eq!(inv.craft_output(&pack.0), None);
        planks.rotate_left(1);
    }
}

/// Slide the knife into each valid origin, and turn neither it nor the bow drill around.
#[test]
fn shaped_recipe_translates_but_does_not_mirror() {
    let pack = Pack::load();
    let mut inv = Inventory::default();
    let blade = Some(pack.stack("stone-knife-blade", 1));
    let t = Some(pack.stack("stick", 1));
    for origin in 0..6 {
        inv.craft.fill(None);
        inv.craft[origin] = blade;
        inv.craft[origin + 3] = t;
        assert_eq!(
            inv.craft_output(&pack.0),
            Some(pack.stack("stone-knife", 1))
        );
        inv.craft.swap(origin, origin + 3);
        assert_eq!(inv.craft_output(&pack.0), None);
    }
    inv.craft = [None, None, t, None, t, None, t, None, None];
    assert_eq!(inv.craft_output(&pack.0), None);
    inv.craft = [t, None, None, None, t, None, None, None, t];
    assert_eq!(inv.craft_output(&pack.0), Some(pack.stack("bow-drill", 1)));
}

/// Reject stray cells in both a shaped and an unordered recipe.
#[test]
fn recipe_rejects_extra_items() {
    let pack = Pack::load();
    let mut inv = Inventory::default();
    let head = Some(pack.stack("stone-pickaxe-head", 1));
    let t = Some(pack.stack("stick", 1));
    inv.craft = [None, head, None, None, t, None, None, None, None];
    assert_eq!(
        inv.craft_output(&pack.0),
        Some(pack.stack("stone-pickaxe", 1))
    );
    inv.craft[8] = t;
    assert_eq!(inv.craft_output(&pack.0), None);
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
    assert_eq!(inv.craft_output(&pack.0), None);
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
    // Only birch planks can merge with the output of these logs.
    let planks = |count| Some(pack.stack("planks-birch", count));
    inv.backpack.fill(planks(64));
    inv.hotbar.fill(planks(64));
    inv.backpack[0] = planks(61);
    let before = inv.clone();
    pack.click(&mut inv, CraftOutput, Left, true);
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
    // The loader prevents blocks from requesting ignition tools.
    let drill = pack.held("bow-drill");
    assert!(!log.wears(drill));
    assert_eq!(log.mining_seconds(drill, Survival), Some(3.));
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
    block.mining.tier = 2;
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
    let leaf = &pack.block("leaves-oak").mining.drops[0];
    let granite = &pack.block("granite").mining.drops[0];
    let mut sticks = 0;
    let mut counts = std::collections::BTreeSet::new();
    for _ in 0..1000 {
        if let Some(stack) = leaf.roll(&mut rng, &pack.0) {
            assert_eq!(stack, pack.stack("stick", 1));
            sticks += stack.count;
        }
        let stack = granite.roll(&mut rng, &pack.0).expect("guaranteed stone");
        assert_eq!(stack, pack.stack("stone", stack.count));
        counts.insert(stack.count);
    }
    assert!((70..=130).contains(&sticks), "{sticks} sticks");
    assert_eq!(counts, [2, 3, 4].into_iter().collect());
}

/// Restrict creative picks, round-trip a snapshot and spend a named hand's items.
#[test]
fn creative_pick_and_held_stack_costs() {
    let pack = Pack::load();
    let mut inv = Inventory::default();
    let blocks = pack.stack("planks", 64);
    inv.apply(&CreativePick(blocks.item), &pack.0)
        .expect_err("survival pick");
    inv.pick(ItemId(0), &pack.0).expect_err("air");
    let stew = pack.0.items.id("base:meal-stew").expect("a meal");
    inv.pick(stew, &pack.0).expect_err("a meal of nothing");
    inv.pick(blocks.item, &pack.0).expect("creative pick");
    assert_eq!(inv.cursor, Some(blocks));
    pack.click(&mut inv, Hotbar(0), Left, false);
    // Placement decides whether to charge in the client and server. A hand
    // withdrawal itself always costs one, including for creative food use.
    let hand = HeldSlot::Hotbar(inv.selected);
    assert_eq!(inv.held(hand), Some(&blocks));
    assert_eq!(inv.take_held(hand), Some(pack.stack("planks", 1)));
    assert_eq!(inv.hotbar[0], Some(pack.stack("planks", 63)));
    let mut axe = pack.stack("stone-axe", 1);
    inv.pick(axe.item, &pack.0).expect("tool");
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
    inv.damage_held(hand);
    assert_eq!(inv.held(hand), None);
}

/// A tool is low from its last 15 percent on, and only the use that gets there says so.
#[test]
fn tools_tell_when_they_wear_out() {
    let pack = Pack::load();
    let items = &pack.0.items;
    for (code, uses, last_good) in [
        ("stone-knife", 80, 13),
        ("stone-shovel", 80, 13),
        ("stone-axe", 100, 16),
        ("stone-pickaxe", 100, 16),
        ("bow-drill", 10, 2),
    ] {
        let new = pack.stack(code, 1);
        assert_eq!(new.durability, Some(uses), "{code}");
        let mut inv = Inventory::default();
        let hand = HeldSlot::Hotbar(0);
        inv.hotbar[0] = Some(new);
        for left in (0..uses).rev() {
            let before = inv.held(hand).copied();
            inv.damage_held(hand);
            let after = inv.held(hand).copied();
            let expected = match left {
                0 => Some(Wear::Broken(new.item)),
                left if left == last_good - 1 => Some(Wear::Low(new.item)),
                _ => None,
            };
            assert_eq!(Wear::between(before, after, items), expected, "{left}");
        }
    }
    let stone = Some(pack.stack("stone", 1));
    assert_eq!(Wear::between(stone, None, items), None);
    assert_eq!(Wear::between(None, None, items), None);
}

/// Return cursor and grid overflow exactly once, including partial merges.
#[test]
fn close_overflow_returns_leftover() {
    let pack = Pack::load();
    let stone = |count| Some(pack.stack("stone", count));
    let stick = pack.stack("stick", 5);
    let mut inv = Inventory::builder()
        .hotbar([stone(64); 10])
        .backpack([stone(64); 30])
        .cursor(stone(7))
        .build();
    inv.craft[8] = Some(stick);
    assert_eq!(
        inv.apply(&Close, &pack.0),
        Ok(vec![pack.stack("stone", 7), stick])
    );
    assert_eq!((inv.cursor, inv.craft), (None, [None; 9]));
    inv.idle(&Close, &pack.0);
    inv.backpack[0] = stone(61);
    inv.cursor = stone(5);
    assert_eq!(inv.apply(&Close, &pack.0), Ok(vec![pack.stack("stone", 2)]));
    assert_eq!(inv.backpack[0], stone(64));
    // The hotbar takes what the backpack cannot.
    inv.hotbar[3] = None;
    inv.cursor = stone(5);
    assert_eq!(inv.apply(&Close, &pack.0), Ok(vec![]));
    assert_eq!(inv.hotbar[3], stone(5));
}

/// Pin both slopes and the constant tails of the temperature curve.
#[test]
fn spoil_rate_piecewise() {
    for (temp, rate) in
        [(-5., 0.1), (10., 0.55), (20., 1.), (30., 1.75), (50., 2.5)]
    {
        assert!((FoodDef::rate(temp) - rate).abs() < f32::EPSILON);
    }
}

/// Hours settled one by one, in uneven parts or at once age food by the same minutes.
#[test]
fn split_hours_add_up_to_the_whole() {
    let hours = 870..1370;
    for temperature in [-5., 7.3, 12., 31.1] {
        for factor in [1., 0.5, 0.01] {
            let rate = FoodDef::decay(temperature, None, factor);
            let minutes = |hours| FoodDef::minutes(hours, rate);
            let whole = minutes(hours.clone());
            let single: u32 = hours.clone().map(|h| minutes(h..h + 1)).sum();
            let uneven = minutes(870..877) + minutes(877..1370);
            let case = format!("{temperature} {factor}");
            assert_eq!([single, uneven], [whole; 2], "{case}");
            let exact = 500. * 60. * rate;
            assert!((whole as f32 - exact).abs() <= 1., "{case}: {whole}");
        }
    }
    // Neither a long pause nor a clock that was set back wraps around.
    assert_eq!(
        FoodDef::minutes(0..i64::MAX, FoodDef::decay(50., None, f32::MAX)),
        u32::MAX
    );
    let back = std::ops::Range { start: 9, end: 2 };
    assert_eq!(FoodDef::minutes(back, 2.5), 0);
}

/// Weight only the transferred berries and preserve the age of the remainder.
#[test]
fn spoil_merge_weighted_average() {
    let pack = Pack::load();
    let mut inv = Inventory::default();
    let mut berries = pack.stack("blueberry", 3);
    berries.age(600, &pack.0);
    inv.hotbar[0] = Some(berries);
    let fresh = pack.stack("blueberry", 1);
    assert_eq!(fresh.spoil, Some(0));
    assert_eq!(inv.insert(fresh, &pack.0), None);
    let merged = inv.hotbar[0].expect("merged berries");
    assert_eq!((merged.count, merged.spoil), (4, Some(450)));
    assert_eq!(
        SavedStack::from((merged, &pack.0)).resolve(&pack.0),
        Some(merged)
    );

    // A nearly full stack accepts just one berry, rounding 600/64 down.
    inv.hotbar[0] = Some(pack.stack("blueberry", 63));
    inv.cursor = Some(berries);
    pack.click(&mut inv, Hotbar(0), Left, false);
    assert_eq!(inv.hotbar[0].expect("full").spoil, Some(9));
    let remainder = inv.cursor.expect("leftover berries");
    assert_eq!((remainder.count, remainder.spoil), (2, Some(600)));
}

/// Keep full nutrition before decay and halve it midway through decay.
#[test]
fn food_value_scales_with_freshness() {
    let pack = Pack::load();
    let food = pack.held("blueberry").expect("item").food.expect("food");
    for (hour, factor) in [(71, 1.), (72, 1.), (96, 0.5), (120, 0.)] {
        assert!((food.freshness(hour * 60) - factor).abs() < f32::EPSILON);
        // The tooltip counts down to the same minute as stack conversion.
        let remaining = food.remaining_hours(hour * 60);
        assert!((remaining - (120 - hour) as f32).abs() < f32::EPSILON);
    }
    assert!(food.remaining_hours(7201).abs() < f32::EPSILON);
}

/// Expire the entire stack at the exact boundary, even on a long catch-up.
#[test]
fn rots_into_after_total_hours() {
    let pack = Pack::load();
    let mut berries = pack.stack("blueberry", 5);
    berries.age(7199, &pack.0);
    assert_eq!(berries.spoil, Some(7199));
    for delta in [1, u32::MAX] {
        let mut aged = berries;
        aged.age(delta, &pack.0);
        assert_eq!(aged, pack.stack("rot", 5));
        assert_eq!(aged.spoil, None);
    }
}

/// Check nutrition, plant geometry, and the complete stacks produced by drops and picks.
#[test]
fn food_items_and_bush_blocks_load() {
    let pack = Pack::load();
    let rot = pack.held("rot").expect("rot");
    assert!(rot.food.is_none());
    assert_eq!(rot.max_stack, 64);
    for (name, satiety, category, hours) in [
        ("blueberry", 100., FoodCategory::Fruit, 72.),
        ("bolete", 120., FoodCategory::Vegetable, 48.),
    ] {
        let food = pack.held(name).expect("item").food.expect("food");
        let plain = food.plain().expect("no meal");
        assert_eq!(plain.category, category);
        assert_eq!(food.rots_into, pack.stack("rot", 1).item);
        assert_eq!(
            (plain.satiety, food.fresh_hours, food.rot_hours),
            (Some(satiety), hours, 48.)
        );
    }
    for code in ["berry-bush-blueberry", "berry-bush-blueberry-ripe"] {
        let bush = pack.block(code);
        assert!(!bush.solid && !bush.replaceable);
        assert_eq!(bush.art.render, RenderLayer::Foliage);
        assert_eq!(bush.mining.tool, Some(ToolKind::Knife));
        // A knife takes cuttings instead.
        let mut drops =
            bush.mining.drops.iter().filter(|drop| drop.applies(None));
        let (Some(drop), None) = (drops.next(), drops.next()) else {
            unreachable!()
        };
        assert_eq!([bush.mining.hardness, drop.chance], [0.5, 0.5]);
        assert_eq!(
            (drop.item, drop.count.clone()),
            (pack.stack("stick", 1).item, 1..=1)
        );
    }
    let mushroom = pack.block("mushroom-bolete");
    assert!(!mushroom.solid && !mushroom.shape.is_full());
    assert!(mushroom.mining.hardness.abs() < f32::EPSILON);
    let [drop] = mushroom.mining.drops.as_slice() else {
        unreachable!()
    };
    let stack = drop
        .roll(&mut fastrand::Rng::with_seed(0), &pack.0)
        .expect("guaranteed bolete");
    assert_eq!(stack, pack.stack("bolete", 1));
    assert_eq!(stack.spoil, Some(0));
    // A pack can turn a saved non-food into food. Resolve age before pickup.
    let mut inv = Inventory::default();
    let mut saved = SavedStack::from((stack, &pack.0));
    saved.spoil = None;
    let pickup = saved.resolve(&pack.0).expect("registered food");
    assert_eq!(pickup, stack);
    assert_eq!(inv.insert(pickup, &pack.0), None);
    assert_eq!(inv.hotbar[0], Some(stack));
    inv.pick(stack.item, &pack.0).expect("creative pick");
    assert_eq!(inv.cursor.expect("picked food").spoil, Some(0));
}

/// Pack edits can add or remove tool status or reduce a tool's maximum uses.
#[test]
fn saved_durability_follows_the_current_tool_definition() {
    let pack = Pack::load();
    for (code, durability, expected) in [
        ("stone-axe", None, Some(100)),
        ("stone", Some(17), None),
        ("stone-axe", Some(120), Some(100)),
        ("stone-axe", Some(17), Some(17)),
    ] {
        let mut saved = SavedStack::from((pack.stack(code, 1), &pack.0));
        saved.durability = durability;
        let stack = saved.resolve(&pack.0).expect("registered item");
        assert_eq!(stack.durability, expected, "{code} with {durability:?}");
    }
}

/// A batch that finds no room leaves every cell as it was, however much of it went in before.
#[test]
fn batches_without_room_change_nothing() {
    let pack = Pack::load();
    let grain = ["grain-ears", "grain", "straw"];
    let [ears, grain, straw] = grain.map(|code| pack.stack(code, 1).item);
    let recipes = pack.0.recipes.all().iter();
    let mut recipes = recipes.filter(|it| it.output.0 == grain);
    let threshing = recipes.find(|it| it.byproduct.is_some()).unwrap();
    let (extra, amount) = threshing.byproduct.unwrap();
    assert_eq!(extra, straw);
    let made = threshing.output.1;
    let inputs: Vec<_> = threshing.shape.inputs().collect();
    let mut inv = Inventory::default();
    for (cell, input) in inv.craft.iter_mut().zip(&inputs) {
        *cell = ItemStack::fresh(ears, input.count * 2, &pack.0);
    }
    let full = |item| {
        let most = pack.0.items.def(item).unwrap().max_stack;
        ItemStack::fresh(item, most, &pack.0).unwrap()
    };
    let short = |item, room| {
        let full = full(item);
        let count = full.count - room;
        Some(ItemStack { count, ..full })
    };
    inv.hotbar.fill(Some(pack.stack("stone", 64)));
    inv.backpack.fill(Some(pack.stack("stone", 64)));
    // The grain fits into two cells, but the straw lacks room for one piece.
    inv.hotbar[3] = short(grain, 1);
    inv.backpack[5] = short(grain, made - 1);
    inv.backpack[9] = short(straw, amount - 1);
    let take = |shift| Click {
        slot: CraftOutput,
        button: Left,
        shift,
    };
    inv.idle(&take(true), &pack.0);
    // A click puts the grain onto the cursor instead, and the straw still finds no room.
    inv.idle(&take(false), &pack.0);
    inv.cursor = short(grain, made);
    inv.idle(&take(false), &pack.0);
    inv.cursor = None;
    // With room for all of it, exactly one of the two batches goes in.
    inv.backpack[9] = short(straw, amount);
    inv.apply(&take(true), &pack.0).unwrap();
    assert_eq!(inv.hotbar[3], Some(full(grain)));
    assert_eq!(inv.backpack[5], Some(full(grain)));
    assert_eq!(inv.backpack[9], Some(full(straw)));
    let left = inv.craft.iter().flatten().map(|it| it.count);
    let used = inputs.iter().map(|it| it.count);
    assert_eq!(left.sum::<u16>(), used.sum::<u16>());
}
