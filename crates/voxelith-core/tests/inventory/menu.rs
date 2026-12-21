//! Drags, wheel steps, hover keys and the chest behind the container screens.
use super::*;
use voxelith_core::{
    BlockId, ChestSlots, Chunk, ContainerMenu, LocalIndex, Reject, SplitMix64,
};

impl Pack {
    /// Apply one action with a chest open, as the server and the prediction do.
    fn act(
        &self,
        inventory: &mut Inventory,
        chest: &mut ChestSlots,
        action: InventoryAction,
    ) -> Result<Outcome, Reject> {
        ContainerMenu {
            inventory,
            chest: Some(chest),
            ctx: &self.context(),
        }
        .apply(&action)
    }
}

/// A split rounds down, caps full cells and ignores cells that cannot take the item.
#[test]
fn spread_divides_evenly() {
    let pack = Pack::load();
    let ctx = pack.context();
    let stone = |count| Some(pack.stack("stone", count));
    let mut inv = Inventory::builder().cursor(stone(20)).build();
    inv.hotbar[1] = stone(62);
    inv.hotbar[2] = Some(pack.stack("stick", 1));
    let cells = vec![Hotbar(0), Hotbar(1), Hotbar(2), Hotbar(0), Backpack(29)];
    assert_eq!(inv.apply(&Spread(cells), &ctx), Ok(Outcome::Changed));
    // Three cells share six each. The nearly full one returns four of them.
    assert_eq!(
        (inv.hotbar[0], inv.hotbar[1], inv.backpack[29], inv.cursor),
        (stone(6), stone(64), stone(6), stone(6))
    );
    let before = inv.clone();
    let many = (0..30).map(Backpack).collect();
    assert_eq!(inv.apply(&Spread(many), &ctx), Ok(Outcome::Unchanged));
    for invalid in [
        vec![CraftOutput],
        vec![Hotbar(10)],
        vec![Chest(0)],
        vec![Hotbar(0); 10 + 30 + 9 + 1],
    ] {
        inv.apply(&Spread(invalid), &ctx)
            .expect_err("invalid spread");
    }
    assert_eq!(inv, before);
}

/// Both buttons exchange different stacks and craft from the output.
#[test]
fn right_click_swaps_and_crafts() {
    let pack = Pack::load();
    let mut inv = Inventory::builder()
        .cursor(Some(pack.stack("stone", 5)))
        .build();
    inv.hotbar[0] = Some(pack.stack("stick", 3));
    pack.click(&mut inv, Hotbar(0), Right, false);
    assert_eq!(inv.hotbar[0], Some(pack.stack("stone", 5)));
    assert_eq!(inv.cursor.take(), Some(pack.stack("stick", 3)));
    for (i, cell) in inv.craft.iter_mut().enumerate() {
        *cell = (i != 4).then(|| pack.stack("planks", 1));
    }
    pack.click(&mut inv, CraftOutput, Right, false);
    assert_eq!(inv.cursor, Some(pack.stack("chest", 1)));
    assert_eq!(inv.craft, [None; 9]);
}

/// Partial stacks fill the cursor before any full stack is broken.
#[test]
fn collect_prefers_partial_stacks() {
    let pack = Pack::load();
    let stone = |count| Some(pack.stack("stone", count));
    let mut inv = Inventory::builder().cursor(stone(10)).build();
    let mut chest = ChestSlots::default();
    chest.0[0] = stone(64);
    chest.0[26] = stone(20);
    inv.hotbar[3] = stone(4);
    inv.backpack[0] = Some(pack.stack("stick", 9));
    pack.act(&mut inv, &mut chest, Collect).expect("collect");
    assert_eq!(inv.cursor, stone(64));
    assert_eq!((chest.0[26], inv.hotbar[3]), (None, None));
    assert_eq!(chest.0[0], stone(34));
    assert_eq!(inv.backpack[0], Some(pack.stack("stick", 9)));
}

/// Quick moves cross between the player and an open chest in both directions.
#[test]
fn quick_move_routes_through_chest() {
    let pack = Pack::load();
    let stone = |count| Some(pack.stack("stone", count));
    let mut inv = Inventory::default();
    let mut chest = ChestSlots::default();
    inv.backpack[4] = stone(30);
    inv.backpack[7] = stone(50);
    inv.hotbar[0] = stone(3);
    let item = pack.stack("stone", 1).item;
    let all = |slot| QuickMoveAll { slot, item };
    pack.act(&mut inv, &mut chest, all(Backpack(0))).unwrap();
    // Only the backpack empties. The hotbar is a different area.
    assert_eq!((chest.0[0], chest.0[1]), (stone(64), stone(16)));
    assert_eq!((inv.backpack, inv.hotbar[0]), ([None; 30], stone(3)));
    let back = Click {
        slot: Chest(0),
        button: Left,
        shift: true,
    };
    pack.act(&mut inv, &mut chest, back.clone()).unwrap();
    assert_eq!((inv.hotbar[0], inv.hotbar[1]), (stone(64), stone(3)));
    assert_eq!(chest.0[0], None);
    // Without a chest the same cells do not exist.
    inv.apply(&back, &pack.context())
        .expect_err("no chest open");
}

/// Wheel steps move exact counts and search backwards when they return items.
#[test]
fn scroll_moves_single_items() {
    let pack = Pack::load();
    let ctx = pack.context();
    let stone = |count| Some(pack.stack("stone", count));
    let mut inv = Inventory::default();
    inv.hotbar[2] = stone(5);
    let scroll = |slot, steps| Scroll { slot, steps };
    inv.apply(&scroll(Hotbar(2), 2), &ctx).unwrap();
    assert_eq!((inv.hotbar[2], inv.backpack[0]), (stone(3), stone(2)));
    inv.backpack[29] = stone(1);
    inv.apply(&scroll(Hotbar(2), -2), &ctx).unwrap();
    assert_eq!(
        (inv.hotbar[2], inv.backpack[0], inv.backpack[29]),
        (stone(5), stone(1), None)
    );
    // The last items leave without an empty stack behind, and more steps do nothing.
    inv.apply(&scroll(Hotbar(2), i8::MAX), &ctx).unwrap();
    assert_eq!((inv.hotbar[2], inv.backpack[0]), (None, stone(6)));
    assert_eq!(
        inv.apply(&scroll(Hotbar(2), i8::MIN), &ctx),
        Ok(Outcome::Unchanged)
    );
    inv.backpack.fill(stone(64));
    inv.hotbar[2] = stone(5);
    assert_eq!(
        inv.apply(&scroll(Hotbar(2), 1), &ctx),
        Ok(Outcome::Unchanged)
    );
    assert_eq!(inv.hotbar[2], stone(5));
}

/// Hover keys work on every cell, and gathering takes only what fits whole.
#[test]
fn hover_keys_and_gather() {
    let pack = Pack::load();
    let ctx = pack.context();
    let stone = |count| Some(pack.stack("stone", count));
    let stick = Some(pack.stack("stick", 2));
    let mut inv = Inventory::default();
    inv.backpack[5] = stone(9);
    inv.hotbar[9] = stick;
    let swap = |slot, hotbar| Swap { slot, hotbar };
    inv.apply(&swap(Backpack(5), 9), &ctx).unwrap();
    assert_eq!((inv.backpack[5], inv.hotbar[9]), (stick, stone(9)));
    assert_eq!(inv.apply(&swap(Hotbar(9), 9), &ctx), Ok(Outcome::Unchanged));
    inv.apply(&swap(Hotbar(9), 10), &ctx).expect_err("no slot");
    let throw = |slot, all| Throw { slot, all };
    assert_eq!(
        inv.apply(&throw(Hotbar(9), false), &ctx),
        Ok(Outcome::Thrown(vec![pack.stack("stone", 1)]))
    );
    assert_eq!(
        inv.apply(&throw(Hotbar(9), true), &ctx),
        Ok(Outcome::Thrown(vec![pack.stack("stone", 8)]))
    );
    // A crafted batch leaves the carried stack alone and needs an empty hotbar slot.
    inv.cursor = stone(60);
    inv.craft[0] = Some(pack.stack("log-oak", 1));
    inv.craft[1] = Some(pack.stack("stone-axe", 1));
    inv.hotbar[0] = stick;
    assert_eq!(
        inv.apply(&swap(CraftOutput, 0), &ctx),
        Ok(Outcome::Unchanged)
    );
    inv.apply(&swap(CraftOutput, 1), &ctx).unwrap();
    assert_eq!(inv.hotbar[1], Some(pack.stack("planks", 4)));
    assert_eq!(inv.cursor, stone(60));
    inv.hotbar[2] = stone(5);
    inv.hotbar[3] = stone(4);
    for (slot, outcome) in [
        (Hotbar(2), Outcome::Unchanged),
        (Hotbar(0), Outcome::Unchanged),
        (Hotbar(3), Outcome::Changed),
    ] {
        assert_eq!(inv.apply(&Gather(slot), &ctx), Ok(outcome));
    }
    assert_eq!((inv.cursor, inv.hotbar[3]), (stone(64), None));
}

/// Requests cannot reach past the cells of the open screen.
#[test]
fn chest_screen_bounds_every_request() {
    let pack = Pack::load();
    let stone = |count| Some(pack.stack("stone", count));
    let mut inv = Inventory::builder().cursor(stone(1)).build();
    inv.craft[0] = stone(7);
    let mut chest = ChestSlots::default();
    chest.0[0] = stone(5);
    // Ingredients under the chest are out of sight and stay where they are.
    pack.act(&mut inv, &mut chest, Collect).unwrap();
    assert_eq!((inv.cursor, inv.craft[0]), (stone(6), stone(7)));
    chest.0[0] = stone(5);
    let item = pack.stack("stone", 1).item;
    let before = (inv.clone(), chest);
    for action in [
        QuickMoveAll {
            slot: Chest(255),
            item,
        },
        QuickMoveAll {
            slot: Craft(0),
            item,
        },
        Spread(vec![Chest(1); 10 + 30 + ChestSlots::LEN + 1]),
        Gather(CraftOutput),
        Swap {
            slot: CraftOutput,
            hotbar: 0,
        },
    ] {
        pack.act(&mut inv, &mut chest, action).expect_err("outside");
        assert_eq!((&inv, &chest), (&before.0, &before.1));
    }
}

/// A drip puts one item down but never exchanges stacks.
#[test]
fn drip_never_swaps() {
    let pack = Pack::load();
    let ctx = pack.context();
    let stone = |count| Some(pack.stack("stone", count));
    let stick = Some(pack.stack("stick", 5));
    let mut inv = Inventory::builder().cursor(stone(9)).build();
    inv.hotbar[0] = stick;
    assert_eq!(inv.apply(&Drip(Hotbar(0)), &ctx), Ok(Outcome::Unchanged));
    assert_eq!((inv.cursor, inv.hotbar[0]), (stone(9), stick));
    inv.apply(&Drip(Hotbar(1)), &ctx).unwrap();
    assert_eq!((inv.cursor, inv.hotbar[1]), (stone(8), stone(1)));
}

/// Gathering near the largest possible stack must not lose the part beyond it.
#[test]
fn gather_keeps_items_at_the_largest_limit() {
    let dir = tempfile::tempdir().unwrap();
    let items = dir.path().join("test/items");
    std::fs::create_dir_all(&items).unwrap();
    let pack = dir.path().join("test/pack.json");
    std::fs::write(pack, r#"{"id":"test"}"#).unwrap();
    std::fs::create_dir(dir.path().join("test/textures")).unwrap();
    std::fs::write(dir.path().join("test/textures/dust.png"), []).unwrap();
    std::fs::write(
        items.join("dust.json"),
        r#"{"code":"dust","texture":"dust","max_stack":65535}"#,
    )
    .unwrap();
    let content = Content::load(dir.path()).unwrap();
    let item = content.items.id("test:dust").unwrap();
    let dust = |count| ItemStack::fresh(item, count, &content);
    let mut inv = Inventory::builder().cursor(dust(65_530)).build();
    inv.hotbar[0] = dust(10);
    let ctx = ItemContext {
        content: &content,
        mode: Survival,
    };
    assert_eq!(inv.apply(&Gather(Hotbar(0)), &ctx), Ok(Outcome::Unchanged));
    assert_eq!((inv.cursor, inv.hotbar[0]), (dust(65_530), dust(10)));
}

/// No sequence of moves may create or lose an item, even with invalid cells.
#[test]
fn random_moves_conserve_items() {
    let pack = Pack::load();
    let mut inv = Inventory::default();
    let mut chest = ChestSlots::default();
    for (i, code) in ["stone", "stick", "blueberry", "stone-axe"]
        .into_iter()
        .cycle()
        .take(16)
        .enumerate()
    {
        let max = if code == "stone-axe" {
            1
        } else {
            13 + i as u16
        };
        inv.backpack[i] = Some(pack.stack(code, max));
        chest.0[i] = Some(pack.stack(code, max));
    }
    let count = |inv: &mut Inventory, chest: &ChestSlots, item: ItemId| {
        inv.slots_mut()
            .map(|slot| *slot)
            .chain(chest.0)
            .flatten()
            .filter(|stack| stack.item == item)
            .map(|stack| u32::from(stack.count))
            .sum::<u32>()
    };
    let items = ["stone", "stick", "blueberry", "stone-axe"]
        .map(|code| pack.stack(code, 1).item);
    let expected = items.map(|item| count(&mut inv, &chest, item));
    let mut rng = SplitMix64(7);
    let mut roll = |n: u64| (rng.draw() % n) as u8;
    for _ in 0..20_000 {
        let slot = |roll: &mut dyn FnMut(u64) -> u8| match roll(4) {
            0 => Hotbar(roll(11)),
            1 => Backpack(roll(30)),
            2 => Craft(roll(9)),
            _ => Chest(roll(28)),
        };
        let cell = slot(&mut roll);
        let action = match roll(9) {
            0 | 1 => Click {
                slot: cell,
                button: if roll(2) == 0 { Left } else { Right },
                shift: roll(3) == 0,
            },
            2 => Spread((0..roll(9)).map(|_| slot(&mut roll)).collect()),
            3 => Collect,
            4 => Gather(cell),
            8 => Drip(cell),
            5 => Scroll {
                slot: cell,
                steps: roll(256).cast_signed(),
            },
            6 => Swap {
                slot: cell,
                hotbar: roll(10),
            },
            _ => QuickMoveAll {
                slot: cell,
                item: items[usize::from(roll(4))],
            },
        };
        // The crafting grid only takes part while no chest covers it.
        let _ = if roll(2) == 0 {
            pack.act(&mut inv, &mut chest, action)
        } else {
            inv.apply(&action, &pack.context())
        };
        assert!(
            inv.slots_mut()
                .map(|slot| *slot)
                .chain(chest.0)
                .flatten()
                .all(|stack| (1..=64).contains(&stack.count))
        );
    }
    assert_eq!(items.map(|item| count(&mut inv, &chest, item)), expected);
}

/// Chests survive a save, and chunks written before chests existed still load.
#[test]
fn chest_roundtrip_and_older_chunks() {
    let pack = Pack::load();
    let id = pack.0.blocks.id("base:chest").expect("chest block");
    assert!(pack.block("chest").container);
    let mut chunk = Chunk::uniform(id);
    chunk.saved_time = 3.5;
    let empty = chunk.to_saved_bytes(&pack.0);
    // The older layout ends right before the list, which is one zero byte when empty.
    let (last, older) = empty.split_last().expect("encoded chunk");
    assert_eq!(*last, 0);
    let restored = Chunk::from_saved_bytes(older, &pack.0).expect("format 8");
    assert_eq!(restored.saved_time.to_bits(), 3.5f64.to_bits());
    assert!(restored.chests.is_empty());

    let mut slots = ChestSlots::default();
    slots.0[0] = Some(pack.stack("blueberry", 7));
    slots.0[26] = Some(pack.stack("stone-axe", 1));
    chunk.chests.insert(LocalIndex(9), slots);
    let bytes = chunk.to_saved_bytes(&pack.0);
    let mut restored = Chunk::from_saved_bytes(&bytes, &pack.0).expect("chest");
    assert_eq!(restored.chests, chunk.chests);
    Chunk::from_saved_bytes(&bytes[..bytes.len() - 1], &pack.0)
        .expect_err("truncated chest list");
    restored.set_edited(LocalIndex(9), BlockId::AIR);
    assert!(restored.chests.is_empty());
}
