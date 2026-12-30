//! The basket on the back: one at the most, and nothing lost on the way in or out.
use std::collections::BTreeMap;

use voxelith_core::{ChestSlots, SavedInventory, SplitMix64};

use super::*;

impl Pack {
    /// Wear a basket with some stones in its first two cells.
    fn packed(&self) -> Inventory {
        let basket = Some(self.stack("basket", 1));
        let mut inv = Inventory::builder().basket(basket).build();
        inv.bag[0] = Some(self.stack("stone", 5));
        inv.bag[1] = Some(self.stack("stone", 7));
        inv
    }

    /// Lay the recipe of a basket into the empty grid.
    fn weave(&self, inv: &mut Inventory) {
        let reeds = |count| Some(self.stack("reed", count));
        inv.craft = [
            reeds(1),
            None,
            reeds(1),
            reeds(1),
            None,
            reeds(1),
            reeds(2),
            reeds(2),
            reeds(2),
        ];
    }

    /// Swap two cells with a number key or another hover key.
    fn swap(slot: SlotRef, with: HeldSlot) -> InventoryAction {
        Swap { slot, with }
    }

    /// Send a whole cell away.
    fn shift(slot: SlotRef) -> InventoryAction {
        Click {
            slot,
            button: Left,
            shift: true,
        }
    }

    /// Require that at most one basket is on the body, in one of its two places.
    fn check(&self, inv: &Inventory, chest: &ChestSlots) {
        let basket = |stack: &ItemStack| self.0.carrier(stack.item).is_some();
        let stored = inv
            .hotbar
            .iter()
            .chain(&inv.backpack)
            .chain(&inv.craft)
            .chain(&inv.bag)
            .chain([&inv.offhand])
            .chain(&chest.0);
        assert!(!stored.flatten().any(basket), "stored basket: {inv:?}");
        let held = inv.cursor.as_ref().filter(|stack| basket(stack));
        assert!(held.is_none() || inv.basket.is_none(), "{inv:?}");
        assert!(inv.basket.as_ref().is_none_or(basket), "{inv:?}");
        let packed = inv.bag.iter().any(Option::is_some);
        assert!(!packed || inv.basket.is_some(), "orphans: {inv:?}");
    }
}

/// An empty basket moves between its slot and the hand, and no other cell takes it.
#[test]
fn baskets_fit_only_their_own_slot() {
    let pack = Pack::load();
    let stack = pack.stack("basket", 1);
    let basket = Some(stack);
    let stone = Some(pack.stack("stone", 5));
    let mut inv = Inventory::builder()
        .cursor(basket)
        .hotbar({
            let mut hotbar = [None; 10];
            hotbar[1] = stone;
            hotbar
        })
        .build();
    for slot in [Hotbar(0), Hotbar(1), Backpack(3), Craft(4), Offhand] {
        for button in [Left, Right] {
            inv.idle(
                &Click {
                    slot,
                    button,
                    shift: false,
                },
                &pack.0,
            );
        }
        inv.idle(&Drip(slot), &pack.0);
        inv.idle(&Spread(vec![slot]), &pack.0);
    }
    let mut chest = ChestSlots::default();
    ContainerMenu::builder()
        .inventory(&mut inv)
        .chest(Some(&mut chest.0))
        .content(&pack.0)
        .build()
        .apply(
            &Click {
                slot: Chest(0),
                button: Left,
                shift: false,
            },
            Survival,
        )
        .unwrap();
    assert_eq!(chest, ChestSlots::default());
    pack.click(&mut inv, Basket, Left, false);
    assert_eq!((inv.cursor, inv.basket), (None, basket));
    // Keys and transfers cannot bring it anywhere else either.
    for action in [
        Pack::swap(Basket, HeldSlot::Hotbar(0)),
        Pack::swap(Basket, HeldSlot::Hotbar(1)),
        Pack::swap(Basket, HeldSlot::Offhand),
        Pack::swap(Hotbar(1), HeldSlot::Basket),
        Pack::shift(Basket),
        Scroll {
            slot: Basket,
            steps: 3,
        },
        Scroll {
            slot: Basket,
            steps: -3,
        },
        QuickMoveAll {
            slot: Basket,
            item: stack.item,
        },
    ] {
        inv.idle(&action, &pack.0);
    }
    // Other things stay out of the slot while it is empty.
    pack.click(&mut inv, Basket, Left, false);
    inv.idle(&Pack::swap(Hotbar(1), HeldSlot::Basket), &pack.0);
    inv.basket = inv.cursor.take();
    inv.cursor = stone;
    inv.idle(
        &Click {
            slot: Basket,
            button: Left,
            shift: false,
        },
        &pack.0,
    );
    // Closing the screen puts a lifted basket back on.
    inv.cursor = inv.basket.take();
    assert_eq!(inv.apply(&Close, &pack.0), Ok(vec![]));
    assert_eq!((inv.cursor, inv.basket), (None, basket));
    // It can also be thrown away.
    let throw = Throw {
        slot: Basket,
        all: false,
    };
    assert_eq!(inv.apply(&throw, &pack.0), Ok(vec![stack]));
    assert_eq!(inv.basket, None);
}

/// A basket with something in it can neither be lifted nor thrown.
#[test]
fn packed_baskets_stay_on_the_back() {
    let pack = Pack::load();
    let mut inv = pack.packed();
    let before = inv.clone();
    for action in [
        Click {
            slot: Basket,
            button: Left,
            shift: false,
        },
        Pack::shift(Basket),
        Throw {
            slot: Basket,
            all: true,
        },
        Pack::swap(Basket, HeldSlot::Hotbar(0)),
        Pack::swap(Hotbar(0), HeldSlot::Basket),
        Scroll {
            slot: Basket,
            steps: 1,
        },
    ] {
        inv.apply(&action, &pack.0).expect_err("packed basket");
        assert_eq!(inv, before, "{action:?}");
    }
    let contents = inv.unload().expect("worn basket");
    assert_eq!(contents.0[..2], before.bag[..2]);
    assert_eq!(inv, Inventory::default());
    assert_eq!(inv.unload(), None);
    assert!(inv.load(pack.stack("basket", 1), &contents, &pack.0));
    assert_eq!(inv, before);
    assert!(!inv.load(pack.stack("basket", 1), &contents, &pack.0));
    assert_eq!(inv, before);
}

/// Nobody gets a second basket by crafting, picking one up or taking one from the catalog.
#[test]
fn one_basket_is_the_most() {
    let pack = Pack::load();
    let basket = pack.stack("basket", 1);
    let click = Click {
        slot: CraftOutput,
        button: Left,
        shift: false,
    };
    let mut worn = pack.packed();
    pack.weave(&mut worn);
    let mut lifted = Inventory::builder().cursor(Some(basket)).build();
    pack.weave(&mut lifted);
    for mut inv in [worn, lifted] {
        assert_eq!(inv.craft_output(&pack.0), Some(basket));
        for action in [
            click.clone(),
            Pack::shift(CraftOutput),
            Gather(CraftOutput),
            Throw {
                slot: CraftOutput,
                all: false,
            },
            Pack::swap(CraftOutput, HeldSlot::Hotbar(0)),
            Pack::swap(CraftOutput, HeldSlot::Offhand),
        ] {
            inv.idle(&action, &pack.0);
        }
        let before = inv.clone();
        let _ = inv.apply(&Pack::swap(CraftOutput, HeldSlot::Basket), &pack.0);
        inv.pick(basket.item, &pack.0).expect_err("second basket");
        assert_eq!(inv.insert(basket, &pack.0), Some(basket));
        assert_eq!(inv, before);
    }
    // With a free back, one batch goes to the hand or straight onto the back.
    for (action, hand) in [
        (click, true),
        (Pack::shift(CraftOutput), false),
        (Pack::swap(CraftOutput, HeldSlot::Basket), false),
    ] {
        let mut inv = Inventory::default();
        pack.weave(&mut inv);
        // A second batch would fit the grid, but not the back.
        for slot in inv.craft.iter_mut().flatten() {
            slot.count *= 2;
        }
        assert_eq!(inv.apply(&action, &pack.0), Ok(vec![]));
        assert_eq!(inv.cursor, hand.then_some(basket), "{action:?}");
        assert_eq!(inv.basket, (!hand).then_some(basket), "{action:?}");
        let left = inv.craft.iter().flatten().map(|stack| stack.count);
        assert_eq!(left.sum::<u16>(), 10);
    }
    // A hotbar cell cannot take it, and the reeds stay in the grid.
    let mut inv = Inventory::default();
    pack.weave(&mut inv);
    inv.idle(&Pack::swap(CraftOutput, HeldSlot::Hotbar(0)), &pack.0);
}

/// The basket fills last, and transfers go through it in the order of the design.
#[test]
fn transfers_know_the_basket() {
    let pack = Pack::load();
    let stone = |count| Some(pack.stack("stone", count));
    let mut inv = pack.packed();
    inv.bag = Default::default();
    inv.hotbar.fill(stone(64));
    inv.backpack.fill(stone(64));
    inv.backpack[29] = None;
    assert_eq!(inv.insert(pack.stack("stone", 70), &pack.0), None);
    assert_eq!((inv.backpack[29], inv.bag[0]), (stone(64), stone(6)));
    // Without a chest: hotbar to backpack and basket, basket to backpack and hotbar.
    inv.apply(&Pack::shift(Hotbar(2)), &pack.0).unwrap();
    assert_eq!((inv.hotbar[2], inv.bag[0]), (None, stone(64)));
    assert_eq!(inv.bag[1], stone(6));
    inv.apply(&Pack::shift(BasketCell(1)), &pack.0).unwrap();
    assert_eq!((inv.hotbar[2], inv.bag[1]), (stone(6), None));
    inv.apply(&Pack::shift(Backpack(4)), &pack.0).unwrap();
    assert_eq!((inv.hotbar[2], inv.backpack[4]), (stone(64), stone(6)));
    inv.apply(&Pack::shift(BasketCell(0)), &pack.0).unwrap();
    assert_eq!((inv.backpack[4], inv.bag[0]), (stone(64), stone(6)));
    // With one, the basket sends into it and receives from it last.
    let mut chest = ChestSlots::default();
    let mut act = |inv: &mut Inventory, action| {
        ContainerMenu::builder()
            .inventory(inv)
            .chest(Some(&mut chest.0))
            .content(&pack.0)
            .build()
            .apply(&action, Survival)
            .unwrap();
        chest.0[0]
    };
    let six = act(&mut inv, Pack::shift(BasketCell(0)));
    assert_eq!((inv.bag[0], six), (None, stone(6)));
    let none = act(&mut inv, Pack::shift(Chest(0)));
    assert_eq!((inv.bag[0], none), (stone(6), None));
    // Wheel, keys, drags and double clicks treat its cells like the backpack.
    inv.backpack[0] = None;
    inv.apply(
        &Scroll {
            slot: BasketCell(0),
            steps: 2,
        },
        &pack.0,
    )
    .unwrap();
    assert_eq!((inv.backpack[0], inv.bag[0]), (stone(2), stone(4)));
    inv.hotbar[5] = None;
    inv.apply(&Pack::swap(BasketCell(0), HeldSlot::Hotbar(5)), &pack.0)
        .unwrap();
    assert_eq!((inv.hotbar[5], inv.bag[0]), (stone(4), None));
    inv.cursor = stone(12);
    let cells = (0..12).map(BasketCell).collect();
    inv.apply(&Spread(cells), &pack.0).unwrap();
    let full =
        |count: Option<_>| std::array::from_fn(|at| count.filter(|_| at < 12));
    assert_eq!((inv.cursor, inv.bag), (None, full(stone(1))));
    let item = pack.stack("stone", 1).item;
    (inv.backpack[0], inv.hotbar[5]) = (None, stone(64));
    let all = QuickMoveAll {
        slot: BasketCell(0),
        item,
    };
    inv.apply(&all, &pack.0).unwrap();
    assert_eq!((inv.backpack[0], inv.bag), (stone(12), full(None)));
    // Without a basket there are no cells to reach.
    let mut bare = Inventory::builder().cursor(stone(3)).build();
    let before = bare.clone();
    for slot in [BasketCell(0), BasketCell(12), BasketCell(255)] {
        for action in [
            Drip(slot),
            Gather(slot),
            Spread(vec![slot]),
            Pack::shift(slot),
        ] {
            bare.apply(&action, &pack.0).expect_err("no basket");
            assert_eq!(bare, before);
        }
    }
    inv.apply(&Drip(BasketCell(12)), &pack.0)
        .expect_err("outside");
}

/// The basket and its contents survive the translation into codes and back.
#[test]
fn saves_keep_the_basket() {
    let pack = Pack::load();
    let inv = pack.packed();
    let saved = SavedInventory::from((&inv, &pack.0));
    let json = serde_json::to_string(&saved).expect("encode save");
    assert!(json.contains("base:basket"));
    let saved: SavedInventory = serde_json::from_str(&json).expect("decode");
    assert_eq!(saved.resolve(&pack.0), inv);
}

/// No sequence of actions loses reeds or stones, or finds room for a second basket.
#[test]
fn random_moves_never_nest_baskets() {
    let pack = Pack::load();
    // Count woven things by the reeds that went into them.
    let worth: BTreeMap<_, _> = [
        ("reed", (1, 0)),
        ("basket", (10, 0)),
        ("reed-chest", (24, 0)),
        ("stone", (0, 1)),
    ]
    .map(|(code, worth)| (pack.stack(code, 1).item.0, worth))
    .into();
    let sum = |stacks: &mut dyn Iterator<Item = ItemStack>| {
        stacks.fold((0, 0), |(reeds, stones), stack| {
            let count = u32::from(stack.count);
            let (a, b) = worth[&stack.item.0];
            (reeds + a * count, stones + b * count)
        })
    };
    let mut inv = pack.packed();
    let mut chest = ChestSlots::default();
    let mut thrown = Vec::new();
    for i in 0..12 {
        inv.backpack[i] = Some(pack.stack("reed", 20 + i as u16));
        chest.0[i] = Some(pack.stack("stone", 1 + i as u16));
    }
    let mut woven = 0;
    let mut expected =
        sum(&mut inv.slots_mut().map(|slot| *slot).chain(chest.0).flatten());
    let mut rng = SplitMix64(11);
    let mut roll = |n: u64| (rng.draw() % n) as u8;
    for step in 0..40_000 {
        if step % 40 == 0 && inv.craft == [None; 9] {
            pack.weave(&mut inv);
            expected.0 += 10;
        }
        let slot = |roll: &mut dyn FnMut(u64) -> u8| match roll(8) {
            0 => Hotbar(roll(11)),
            1 => Backpack(roll(31)),
            2 => Craft(roll(9)),
            3 => Chest(roll(28)),
            4 => Offhand,
            5 => Basket,
            6 => BasketCell(roll(13)),
            _ => CraftOutput,
        };
        let cell = slot(&mut roll);
        let action = match roll(11) {
            0 | 1 => Click {
                slot: cell,
                button: if roll(2) == 0 { Left } else { Right },
                shift: roll(3) == 0,
            },
            2 => Spread((0..roll(9)).map(|_| slot(&mut roll)).collect()),
            3 => Collect,
            4 => Gather(cell),
            5 => Drip(cell),
            6 => Scroll {
                slot: cell,
                steps: roll(256).cast_signed(),
            },
            7 => Swap {
                slot: cell,
                with: match roll(4) {
                    0 => HeldSlot::Offhand,
                    1 => HeldSlot::Basket,
                    _ => HeldSlot::Hotbar(roll(10)),
                },
            },
            8 if roll(20) == 0 => Close,
            9 if roll(20) == 0 => Throw {
                slot: cell,
                all: roll(2) == 0,
            },
            _ => QuickMoveAll {
                slot: cell,
                item: ItemId(*worth.keys().nth(roll(4).into()).unwrap()),
            },
        };
        let had = inv.basket;
        // The crafting grid only takes part while no chest covers it.
        let result = if roll(2) == 0 {
            pack.act(&mut inv, &mut chest, action.clone())
        } else {
            inv.apply(&action, &pack.0)
        };
        thrown.extend(result.into_iter().flatten());
        woven += u32::from(had.is_none() && inv.basket.is_some());
        pack.check(&inv, &chest);
        let slots = inv.slots_mut().map(|slot| *slot).chain(chest.0);
        let left = sum(&mut slots.flatten().chain(thrown.iter().copied()));
        assert_eq!(left, expected, "after {action:?}");
    }
    assert!(woven > 20, "only {woven} baskets went onto the back");
}

/// Every cell of a ring has to hold its three reeds before a chest comes out.
#[test]
fn reed_chests_take_two_dozen_reeds() {
    let pack = Pack::load();
    let mut inv = Inventory {
        craft: [Some(pack.stack("reed", 3)); 9],
        ..Inventory::default()
    };
    inv.craft[4] = None;
    let chest = pack.stack("reed-chest", 1);
    assert_eq!(inv.craft_output(&pack.0), Some(chest));
    inv.craft[8] = Some(pack.stack("reed", 2));
    assert_eq!(inv.craft_output(&pack.0), None);
    inv.craft[8] = Some(pack.stack("reed", 4));
    inv.apply(&Pack::shift(SlotRef::CraftOutput), &pack.0)
        .unwrap();
    assert!(inv.hotbar.contains(&Some(chest)));
    assert_eq!(inv.craft[8], Some(pack.stack("reed", 1)));
    assert!(inv.craft[..8].iter().all(Option::is_none));
}

/// The leftovers of a new basket fit into it as soon as it is on the back.
#[test]
fn closing_puts_the_basket_on_first() {
    let pack = Pack::load();
    let mut inv = Inventory::default();
    inv.hotbar.fill(Some(pack.stack("stone", 64)));
    inv.backpack.fill(Some(pack.stack("stone", 64)));
    pack.weave(&mut inv);
    inv.craft[0].as_mut().unwrap().count += 1;
    pack.click(&mut inv, CraftOutput, Left, false);
    assert_eq!(inv.cursor, Some(pack.stack("basket", 1)));
    assert_eq!(inv.apply(&Close, &pack.0), Ok(vec![]));
    assert_eq!(inv.basket, Some(pack.stack("basket", 1)));
    assert_eq!(inv.bag[0].map(|stack| stack.count), Some(1));
}

/// One slot that does not exist spoils a request, even where the stack would not fit.
#[test]
fn spreads_check_every_slot_first() {
    let pack = Pack::load();
    let basket = Some(pack.stack("basket", 1));
    let mut inv = Inventory::builder().cursor(basket).build();
    let spread = Spread(vec![BasketCell(255), Basket]);
    inv.apply(&spread, &pack.0).unwrap_err();
    assert_eq!((inv.cursor, inv.basket), (basket, None));
    // An empty hand is no excuse.
    let mut inv = Inventory::default();
    inv.apply(&spread, &pack.0).unwrap_err();
    inv.apply(&Gather(BasketCell(255)), &pack.0).unwrap_err();
    for slot in [Hotbar(0), CraftOutput] {
        assert_eq!(inv.apply(&Gather(slot), &pack.0), Ok(vec![]));
    }
    // The slot of a packed basket is real, but takes no stones.
    let stones = Some(pack.stack("stone", 2));
    let mut inv = Inventory::builder().cursor(stones).basket(basket).build();
    inv.bag[0] = Some(pack.stack("stick", 1));
    let spread = Spread(vec![Basket, Hotbar(0), Hotbar(1)]);
    assert_eq!(inv.apply(&spread, &pack.0), Ok(vec![]));
    assert_eq!(inv.hotbar[..2], [Some(pack.stack("stone", 1)); 2]);
}
