//! Drags, wheel steps, hover keys and the chest behind the container screens.
use super::*;
// Save compatibility and chest persistence live with the chunk fixtures.
use voxelith_core::{
    BlockPos, ChestSlots, ContainerMenu, HeldSlot, Reject, SplitMix64,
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

/// Off-hand clicks, drags, collection and throws work on either container screen.
#[test]
fn offhand_accepts_container_actions() {
    let pack = Pack::load();
    let stone = |count| Some(pack.stack("stone", count));
    let ctx = pack.context();
    for open in [false, true] {
        let mut inv = Inventory::builder().offhand(stone(7)).build();
        let mut chest = ChestSlots::default();
        let mut menu = ContainerMenu {
            inventory: &mut inv,
            chest: open.then_some(&mut chest),
            ctx: &ctx,
        };
        let click = |button| Click {
            slot: Offhand,
            button,
            shift: false,
        };
        for (action, hand, cursor) in [
            (click(Right), stone(3), stone(4)),
            (Drip(Offhand), stone(4), stone(3)),
            (Gather(Offhand), None, stone(7)),
            (Spread(vec![Offhand, Backpack(0)]), stone(3), stone(1)),
            (Collect, None, stone(7)),
            (click(Left), stone(7), None),
        ] {
            assert_eq!(menu.apply(&action), Ok(Outcome::Changed), "{action:?}");
            assert_eq!(
                (menu.inventory.offhand, menu.inventory.cursor),
                (hand, cursor)
            );
        }
        // Selecting a hotbar cell and swapping twice must not change the count.
        menu.apply(&Select(9)).unwrap();
        let swap = Swap {
            slot: Offhand,
            with: HeldSlot::Hotbar(9),
        };
        menu.apply(&swap).unwrap();
        assert_eq!(
            (menu.inventory.offhand, menu.inventory.hotbar[9]),
            (None, stone(7))
        );
        menu.apply(&swap).unwrap();
        // Cursor actions and changing screens must never route into the off-hand.
        let creative = ItemContext {
            mode: Creative,
            ..ctx
        };
        menu.ctx = &creative;
        menu.apply(&CreativePick(pack.stack("stone", 1).item))
            .unwrap();
        assert_eq!(
            menu.apply(&DropCursor { all: false }),
            Ok(Outcome::Thrown(vec![pack.stack("stone", 1)]))
        );
        menu.apply(&OpenChest(BlockPos(glam::IVec3::ZERO))).unwrap();
        menu.apply(&Close).unwrap();
        assert_eq!(
            (menu.inventory.offhand, menu.inventory.backpack[0]),
            (stone(7), stone(63))
        );
        // World Q has no fallback to the off-hand. A targeted throw does.
        assert_eq!(menu.apply(&Drop { all: true }), Ok(Outcome::Unchanged));
        for (all, count) in [(false, 1), (true, 6)] {
            assert_eq!(
                menu.apply(&Throw { slot: Offhand, all }),
                Ok(Outcome::Thrown(vec![pack.stack("stone", count)]))
            );
        }
        assert_eq!(menu.inventory.offhand, None);
    }
}

/// The off-hand has its own transfer area and is never an automatic destination.
#[test]
fn offhand_transfers_follow_the_open_screen() {
    let pack = Pack::load();
    let stone = |count| Some(pack.stack("stone", count));
    let ctx = pack.context();
    let shift = |slot| Click {
        slot,
        button: Left,
        shift: true,
    };
    for open in [false, true] {
        let mut inv = Inventory::builder().offhand(stone(7)).build();
        let mut chest = ChestSlots::default();
        let mut menu = ContainerMenu {
            inventory: &mut inv,
            chest: open.then_some(&mut chest),
            ctx: &ctx,
        };
        for (steps, count) in [(3, 4), (-1, 5)] {
            menu.apply(&Scroll {
                slot: Offhand,
                steps,
            })
            .unwrap();
            assert_eq!(menu.inventory.offhand, stone(count));
        }
        menu.apply(&shift(Offhand)).unwrap();
        assert_eq!(menu.inventory.offhand, None);
        let destination = if open { Chest(0) } else { Backpack(0) };
        if let Some(chest) = &menu.chest {
            assert_eq!(chest.0[0], stone(7));
            assert_eq!(menu.inventory.backpack[0], None);
        } else {
            assert_eq!(menu.inventory.backpack[0], stone(7));
        }
        menu.inventory.offhand = stone(3);
        menu.apply(&shift(destination)).unwrap();
        assert_eq!(
            (menu.inventory.offhand, menu.inventory.hotbar[0]),
            (stone(3), stone(7))
        );
        // Give both areas a partial stack so merge-first transfer still tests
        // backpack priority. The matching hotbar is not in the off-hand's area.
        if !open {
            menu.inventory.backpack[0] = stone(1);
        }
        menu.apply(&QuickMoveAll {
            slot: Offhand,
            item: pack.stack("stone", 1).item,
        })
        .unwrap();
        assert_eq!(
            (menu.inventory.offhand, menu.inventory.hotbar[0]),
            (None, stone(7))
        );
        if let Some(chest) = &menu.chest {
            assert_eq!(chest.0[0], stone(3));
        } else {
            assert_eq!(menu.inventory.backpack[0], stone(4));
        }
    }
    // Full backpack cells spill into the hotbar only after filling the last gap.
    let mut inv = Inventory::builder()
        .offhand(stone(4))
        .backpack([stone(64); 30])
        .build();
    inv.backpack[29] = stone(63);
    inv.apply(&shift(Offhand), &ctx).unwrap();
    assert_eq!(
        (inv.offhand, inv.backpack[29], inv.hotbar[0]),
        (None, stone(64), stone(3))
    );
}

/// Hand selection gates use, while delayed placement may still address a valid old slot.
#[test]
fn held_slots_distinguish_selection_from_addressability() {
    let pack = Pack::load();
    let mut drill = pack.stack("bow-drill", 1);
    drill.durability = Some(1);
    let mut inv = Inventory::builder()
        .offhand(Some(drill))
        .selected(2)
        .build();
    inv.hotbar[0] = Some(pack.stack("planks", 2));
    assert!(inv.wields(HeldSlot::Hotbar(2)));
    assert!(inv.wields(HeldSlot::Offhand));
    assert!(!inv.wields(HeldSlot::Hotbar(0)));
    assert_eq!(
        inv.take_held(HeldSlot::Hotbar(0)),
        Some(pack.stack("planks", 1))
    );
    assert_eq!(inv.hotbar[0], Some(pack.stack("planks", 1)));
    // Even a corrupt saved selection cannot turn an out-of-range index into a hand.
    inv.selected = u8::MAX;
    let invalid = HeldSlot::Hotbar(u8::MAX);
    assert!(!inv.wields(invalid));
    assert_eq!(inv.held(invalid), None);
    assert_eq!(inv.take_held(invalid), None);
    inv.damage_held(invalid);
    assert_eq!(inv.held(HeldSlot::Offhand), Some(&drill));
    inv.damage_held(HeldSlot::Offhand);
    assert_eq!(inv.offhand, None);
}

/// Both directions of a hand swap share the same checked cell and crafting costs.
#[test]
fn swap_with_offhand() {
    let pack = Pack::load();
    let ctx = pack.context();
    let stick = Some(pack.stack("stick", 3));
    let stone = Some(pack.stack("stone", 7));
    let swap = |slot| Swap {
        slot,
        with: HeldSlot::Offhand,
    };
    let mut inv = Inventory::builder().offhand(stick).build();
    inv.hotbar[2] = stone;
    inv.apply(&swap(Hotbar(2)), &ctx).unwrap();
    assert_eq!((inv.offhand, inv.hotbar[2]), (stone, stick));
    inv.apply(
        &Swap {
            slot: Offhand,
            with: HeldSlot::Hotbar(2),
        },
        &ctx,
    )
    .unwrap();
    assert_eq!((inv.offhand, inv.hotbar[2]), (stick, stone));
    inv.backpack[4] = stone;
    inv.apply(&swap(Backpack(4)), &ctx).unwrap();
    assert_eq!((inv.offhand, inv.backpack[4]), (stone, stick));
    let mut chest = ChestSlots::default();
    chest.0[26] = stick;
    pack.act(&mut inv, &mut chest, swap(Chest(26))).unwrap();
    assert_eq!((inv.offhand, chest.0[26]), (stick, stone));
    assert_eq!(inv.apply(&swap(Offhand), &ctx), Ok(Outcome::Unchanged));

    inv.craft[0] = Some(pack.stack("log-oak", 2));
    inv.craft[1] = Some(pack.stack("stone-axe", 1));
    inv.offhand = None;
    pack.act(&mut inv, &mut chest, swap(CraftOutput))
        .expect_err("hidden grid");
    assert_eq!(inv.apply(&swap(CraftOutput), &ctx), Ok(Outcome::Changed));
    assert_eq!(inv.offhand, Some(pack.stack("planks", 4)));
    assert_eq!(inv.craft[0], Some(pack.stack("log-oak", 1)));
    // Even a matching batch must not merge into a nonempty destination.
    let before = inv.clone();
    assert_eq!(inv.apply(&swap(CraftOutput), &ctx), Ok(Outcome::Unchanged));
    // A chest hides the output regardless of whether the destination is empty.
    pack.act(&mut inv, &mut chest, swap(CraftOutput))
        .expect_err("hidden grid with occupied hand");
    assert_eq!(inv, before);
}

/// Pickups cannot claim a spare hand or merge with a matching held stack.
#[test]
fn pickup_never_enters_the_offhand() {
    let pack = Pack::load();
    let stone = |count| Some(pack.stack("stone", count));
    for hand in [None, stone(3)] {
        let mut inv = Inventory::builder()
            .hotbar([stone(64); 10])
            .backpack([stone(64); 30])
            .offhand(hand)
            .build();
        assert_eq!(
            inv.insert(pack.stack("stone", 4), &pack.context()),
            stone(4)
        );
        inv.backpack[29] = None;
        assert_eq!(inv.insert(pack.stack("stone", 4), &pack.context()), None);
        assert_eq!((inv.offhand, inv.backpack[29]), (hand, stone(4)));
    }
}

/// Exactly one off-hand cell is available in addition to the visible grid.
#[test]
fn spread_limit_counts_the_offhand() {
    let pack = Pack::load();
    let ctx = pack.context();
    for open in [false, true] {
        let mut inv = Inventory::builder()
            .cursor(Some(pack.stack("stone", 50)))
            .build();
        let mut chest = ChestSlots::default();
        // Keep 50 compatible targets on both screens, within a normal stack.
        chest.0[9..].fill(Some(pack.stack("stick", 1)));
        let mut menu = ContainerMenu {
            inventory: &mut inv,
            chest: open.then_some(&mut chest),
            ctx: &ctx,
        };
        let mut cells = vec![Offhand];
        cells.extend((0..10).map(Hotbar));
        cells.extend((0..30).map(Backpack));
        if open {
            cells.extend((0..27).map(Chest));
        } else {
            cells.extend((0..9).map(Craft));
        }
        let mut oversized = cells.clone();
        oversized.push(Offhand);
        menu.apply(&Spread(oversized)).expect_err("extra cell");
        assert_eq!(menu.apply(&Spread(cells)), Ok(Outcome::Changed));
        assert_eq!(menu.inventory.offhand, Some(pack.stack("stone", 1)));
        assert_eq!(menu.inventory.cursor, None);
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
        // Reject the first cell beyond the off-hand-inclusive screen.
        vec![Hotbar(0); 10 + 30 + 9 + 1 + 1],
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
    // Number keys still name a hotbar cell through the shared hand type.
    let swap = |slot, hotbar| Swap {
        slot,
        with: HeldSlot::Hotbar(hotbar),
    };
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
        // Chest screens also expose the off-hand.
        Spread(vec![Chest(1); 10 + 30 + ChestSlots::LEN + 1 + 1]),
        Gather(CraftOutput),
        Swap {
            slot: CraftOutput,
            with: HeldSlot::Hotbar(0),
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
        // Include the off-hand as both a source and a swap target.
        let slot = |roll: &mut dyn FnMut(u64) -> u8| match roll(5) {
            0 => Hotbar(roll(11)),
            1 => Backpack(roll(30)),
            2 => Craft(roll(9)),
            3 => Chest(roll(28)),
            _ => Offhand,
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
                with: if roll(2) == 0 {
                    HeldSlot::Offhand
                } else {
                    HeldSlot::Hotbar(roll(10))
                },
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
