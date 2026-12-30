//! Meals from the ingredients in a pot to the player who eats them.
use voxelith_core::{
    BlockId, ChestSlots, Chunk,
    ClickButton::{self, Left, Right},
    Coals, ContainerMenu, Content, CookingPot, FireContent, FireState,
    FoodCategory, GameMode, Hearth, HearthView, HeldSlot, Inventory,
    InventoryAction::{self, *},
    ItemStack, Lighter, LocalIndex, Meal, MixError, PitAction, PitTop, Pot,
    Rack, SavedStack,
    SlotRef::{self, *},
    Vitals,
};

use super::Shipped;

/// The shipped items and meals.
struct Kitchen(Content);

type Slots = [Option<ItemStack>; Pot::SLOTS];

impl Kitchen {
    /// Cook with the same definitions as the game.
    fn load() -> Self {
        Self(Shipped::content())
    }

    /// Take fresh pieces of one item.
    fn stack(&self, code: &str, count: u16) -> ItemStack {
        let item = self.0.items.id(&format!("base:{code}")).expect(code);
        ItemStack::fresh(item, count, &self.0).expect("registered item")
    }

    /// Name an item without its namespace.
    fn code(&self, stack: ItemStack) -> &str {
        let def = self.0.items.def(stack.item).expect("registered item");
        def.code.trim_start_matches("base:")
    }

    /// Fill the slots in order. An empty name leaves one free.
    fn slots(&self, codes: [&str; Pot::SLOTS], count: u16) -> Slots {
        codes.map(|code| (!code.is_empty()).then(|| self.stack(code, count)))
    }

    /// Mix one portion.
    fn mix(&self, codes: [&str; Pot::SLOTS]) -> Result<ItemStack, MixError> {
        self.0.meals.mix(&self.slots(codes, 1), &self.0)
    }

    /// Put a pot with these ingredients over a pit with this much fuel.
    fn pit(&self, fuel_hours: f32, slots: Slots) -> FireState {
        let mut pit = FireState::Pit(Coals {
            ash: 0.,
            fuel_hours,
            top: Some(PitTop::Pot(Pot::Raw {
                slots,
                cooked_hours: None,
            })),
        });
        pit.settle_pot(&self.0);
        pit
    }

    /// Look up how a pot cooks.
    fn cooking(&self) -> CookingPot {
        let fires = FireContent::try_from(&self.0).expect("complete fires");
        fires.pot.expect("a pot")
    }

    /// Act on the slots of a pot like the server does.
    fn act(
        &self,
        inventory: &mut Inventory,
        slots: &mut Slots,
        action: &InventoryAction,
    ) {
        ContainerMenu::builder()
            .inventory(inventory)
            .chest(Some(slots))
            .pot(true)
            .content(&self.0)
            .build()
            .apply(action, GameMode::Survival)
            .expect("an allowed click");
    }
}

/// Only the groups of the ingredients decide, and the first two slots choose the meal.
#[test]
fn recipes_go_by_groups() {
    let kitchen = Kitchen::load();
    for (codes, meal) in [
        (["carrot", "bolete", "", ""], "meal-stew"),
        (["cattail-root", "carrot", "grain", "bolete"], "meal-stew"),
        (["carrot", "grain", "", ""], "meal-soup"),
        (["grain", "carrot", "", "flax-seeds"], "meal-soup"),
        (["grain", "grain", "", ""], "meal-porridge"),
        (
            ["flax-seeds", "grain", "blueberry", "carrot"],
            "meal-porridge",
        ),
        (["blueberry", "acerola", "", ""], "meal-compote"),
        (
            ["strawberry", "strawberry", "lingonberry", "grain"],
            "meal-compote",
        ),
    ] {
        let mixed = kitchen.mix(codes);
        assert_eq!(mixed.map(|it| kitchen.code(it)), Ok(meal), "{codes:?}");
        // Neither pair has an order.
        let [a, b, c, d] = codes;
        for turned in [[b, a, c, d], [a, b, d, c]] {
            assert_eq!(kitchen.mix(turned), mixed, "{turned:?}");
        }
    }
    for (codes, reason) in [
        (["", "", "", ""], MixError::Empty),
        (["carrot", "", "", ""], MixError::NoBase),
        (["", "carrot", "carrot", ""], MixError::NoBase),
        (["", "", "carrot", "carrot"], MixError::NoBase),
        (["carrot", "blueberry", "", ""], MixError::Unknown),
        (["blueberry", "grain", "", ""], MixError::Unknown),
        (["carrot", "carrot", "blueberry", ""], MixError::Extra),
        (["carrot", "grain", "", "blueberry"], MixError::Extra),
        (["blueberry", "blueberry", "carrot", ""], MixError::Extra),
        // Roasted food has had its share of the fire. The others are no food at all.
        (["roasted-bolete", "carrot", "", ""], MixError::Spoilt),
        (["carrot", "carrot", "", "rot"], MixError::Spoilt),
        (["carrot", "stick", "", ""], MixError::Spoilt),
        (["meal-stew", "carrot", "", ""], MixError::Spoilt),
    ] {
        assert_eq!(kitchen.mix(codes), Err(reason), "{codes:?}");
    }
    let mut slots = kitchen.slots(["carrot", "carrot", "grain", ""], 3);
    kitchen.0.meals.mix(&slots, &kitchen.0).unwrap();
    for (slot, count) in [(0, 2), (1, 4), (2, 1)] {
        let before = slots;
        slots[slot].as_mut().unwrap().count = count;
        let mixed = kitchen.0.meals.mix(&slots, &kitchen.0);
        assert_eq!(mixed, Err(MixError::Uneven), "{slot}");
        slots = before;
    }
}

/// One to six portions take the same share of every ingredient and give the same each.
#[test]
fn portions_scale() {
    let kitchen = Kitchen::load();
    let codes = ["carrot", "grain", "bolete", ""];
    let empty = kitchen.stack("bowl", 1).item;
    for portions in 1..=Pot::PORTIONS {
        let hours = 1. + 0.1 * f32::from(portions - 1);
        let mut pit = kitchen.pit(12., kitchen.slots(codes, portions));
        let events = pit.burn(hours - 0.01, &kitchen.0);
        assert!(!events.cooked, "{portions}");
        assert!(pit.burn(0.02, &kitchen.0).cooked, "{portions}");
        let pot = pit.pot_mut().unwrap();
        for left in (0..portions).rev() {
            let bowl = pot.serve(empty, &kitchen.0).unwrap();
            assert_eq!(bowl.count, 1);
            let food = bowl.nourishment(&kitchen.0).unwrap();
            assert!(food.meal);
            assert_eq!(food.total(), 150. + 120. + 160.);
            let of = |category| food.satiety[category as usize];
            assert_eq!(of(FoodCategory::Vegetable), 310.);
            assert_eq!(of(FoodCategory::Grain), 120.);
            assert_eq!(of(FoodCategory::Fruit), 0.);
            assert_eq!(matches!(pot, Pot::Meal(_)), left > 0);
        }
        assert_eq!(pot.serve(empty, &kitchen.0), None);
        assert_eq!(*pot, Pot::Empty);
    }
}

/// Three slots give 360 to 450 and four 480 to 600, about half more than raw food. Only a
/// whole pumpkin, meat and cheese are worth more, because players get few of them.
#[test]
fn stew_values_stay_in_their_range() {
    let kitchen = Kitchen::load();
    let foods = kitchen.0.items.iter().filter_map(|(_, def)| {
        let food = def.food?.plain()?;
        Some((def.code.as_str(), food, food.stew?))
    });
    let mut count = 0;
    for (code, food, stew) in foods {
        let large = ["pumpkin", "meat", "cheese"]
            .iter()
            .any(|end| code.ends_with(end));
        let most = if large { 220. } else { 160. };
        assert!((120. ..=most).contains(&stew), "{code}");
        assert!(Some(stew) > food.satiety, "{code}");
        count += 1;
    }
    assert!(count >= 9, "{count}");
    let roasted = kitchen.stack("roasted-bolete", 1);
    let def = kitchen.0.items.def(roasted.item).unwrap();
    assert_eq!(def.food.unwrap().plain().unwrap().stew, None);
    // Grain feeds nobody before it has been in the pot.
    let grain = kitchen.stack("grain", 1);
    assert_eq!(grain.nourishment(&kitchen.0), None);
    assert!(kitchen.0.items.def(grain.item).unwrap().edible().is_none());
    assert!(kitchen.stack("carrot", 1).nourishment(&kitchen.0).is_some());
}

/// Only a valid mix over a fire takes time, and each change to it starts again.
#[test]
fn changes_restart_the_clock() {
    let kitchen = Kitchen::load();
    let content = &kitchen.0;
    let cooked = |pit: &mut FireState| match pit.pot_mut() {
        Some(Pot::Raw { cooked_hours, .. }) => *cooked_hours,
        other => panic!("{other:?}"),
    };
    let mut pit =
        kitchen.pit(0.5, kitchen.slots(["carrot", "carrot", "", ""], 1));
    // The fuel ends first. The pot waits for more and goes on from there.
    let events = pit.burn(5., content);
    assert!(events.went_out && !events.cooked);
    assert_eq!(cooked(&mut pit), Some(0.5));
    assert_eq!(pit.burn(5., content), Default::default());
    let FireState::Pit(Coals { fuel_hours, .. }) = &mut pit else {
        unreachable!()
    };
    *fuel_hours = 12.;
    pit.burn(0.25, content);
    assert_eq!(cooked(&mut pit), Some(0.75));
    // A piece that does not belong stops everything.
    let Some(Pot::Raw { slots, .. }) = pit.pot_mut() else {
        unreachable!()
    };
    slots[2] = Some(kitchen.stack("blueberry", 1));
    let raw = *slots;
    pit.settle_pot(content);
    assert_eq!(cooked(&mut pit), None);
    assert!(!pit.burn(5., content).cooked);
    // Nothing of it is lost.
    assert_eq!(
        pit.pot_mut().copied(),
        Some(Pot::Raw {
            slots: raw,
            cooked_hours: None
        })
    );
    // Without that piece it starts from the beginning.
    let Some(Pot::Raw { slots, .. }) = pit.pot_mut() else {
        unreachable!()
    };
    slots[2] = None;
    pit.settle_pot(content);
    assert_eq!(cooked(&mut pit), Some(0.));
    assert!(pit.burn(1., content).cooked);
    // Water alone never boils down.
    let mut water = kitchen.pit(12., [None; Pot::SLOTS]);
    assert!(!water.burn(11., content).cooked);
    assert_eq!(water.pot_mut().copied(), Some(Pot::WATER));
}

/// One long absence ends like the same time in small steps, before and after the end.
#[test]
fn catch_up_equals_steps() {
    let kitchen = Kitchen::load();
    let slots = kitchen.slots(["blueberry", "acerola", "grain", ""], 4);
    // Four portions need 1.3 hours. Quarters have no rounding errors.
    for quarters in [1_u8, 4, 5, 6, 20] {
        let mut once = kitchen.pit(4., slots);
        let mut steps = once;
        once.burn(f32::from(quarters) * 0.25, &kitchen.0);
        for _ in 0..quarters {
            steps.burn(0.25, &kitchen.0);
        }
        assert_eq!(once, steps, "{quarters}");
        let done = matches!(once.pot_mut(), Some(Pot::Meal(_)));
        assert_eq!(done, quarters > 5, "{quarters}");
    }
}

/// Fuel for exactly the needed time is enough, also in the short steps of the server.
#[test]
fn exact_fuel_finishes_the_food() {
    let kitchen = Kitchen::load();
    let content = &kitchen.0;
    let rack = |code: &str| {
        Some(PitTop::Rack(Rack {
            stack: kitchen.stack(code, 1),
            cooked_hours: 0.,
        }))
    };
    for (minutes_per_day, step) in [(48., 0.05), (48., 0.016), (10., 0.05)] {
        let hours = 24. / (minutes_per_day * 60.) * step;
        let pots = (1..=Pot::PORTIONS).map(|count| {
            let slots = kitchen.slots(["carrot", "carrot", "", ""], count);
            kitchen.pit(kitchen.cooking().time(&slots), slots)
        });
        let fires = FireContent::try_from(content).unwrap();
        let fuel_hours = fires.pit.cook_hours;
        let top = rack("bolete");
        for mut pit in pots.chain([FireState::Pit(Coals {
            ash: 0.,
            fuel_hours,
            top,
        })]) {
            // The server carries what the fuel could not represent over to the next step.
            let mut error = 0.;
            loop {
                let before = pit.hours_left(&fires);
                let due = hours + error;
                let events = pit.burn(due as f32, content);
                error = due - f64::from(before - pit.hours_left(&fires));
                if events.went_out {
                    break;
                }
            }
            let done = match pit.top() {
                Some(PitTop::Pot(pot)) => matches!(pot, Pot::Meal(_)),
                top => top.copied() == rack("roasted-bolete"),
            };
            assert!(done, "{minutes_per_day} {step}: {pit:?}");
        }
    }
}

/// Fuel that arrives a bit at a time is worth as much as all of it at once.
#[test]
fn small_refuels_add_up() {
    let kitchen = Kitchen::load();
    for (count, bits) in [(1, 4), (6, 6)] {
        for step in 1..=40_u8 {
            let slots = kitchen.slots(["carrot", "carrot", "", ""], count);
            let mut pit = kitchen.pit(0.25, slots);
            let mut waiting = bits - 1;
            loop {
                let hours = f32::from(step) / 2400.;
                if pit.burn(hours, &kitchen.0).went_out {
                    break;
                }
                let FireState::Pit(Coals { fuel_hours, .. }) = &mut pit else {
                    unreachable!()
                };
                if waiting > 0 && *fuel_hours < 0.125 {
                    *fuel_hours += 0.25;
                    waiting -= 1;
                }
            }
            assert!(matches!(pit.pot(), Some(Pot::Meal(_))), "{step}: {pit:?}");
        }
    }
}

/// Until its last moment a pot has no use for the recipes, and with wrong ingredients it
/// never has.
#[test]
fn cooking_needs_the_recipe_only_at_the_end() {
    let kitchen = Kitchen::load();
    let mut blind = kitchen.0.clone();
    blind.meals = Default::default();
    let mut pit =
        kitchen.pit(4., kitchen.slots(["carrot", "carrot", "", ""], 1));
    for _ in 0..3 {
        pit.burn(0.25, &blind);
    }
    assert!(
        matches!(pit.pot(), Some(Pot::Raw { cooked_hours: Some(cooked), .. }) if (cooked - 0.75).abs() < f64::EPSILON)
    );
    assert!(pit.burn(0.25, &kitchen.0).cooked);
    // These would cook without the check, so a tick does not even look at them.
    let mut pit = kitchen.pit(4., kitchen.slots(["carrot"; 4], 1));
    let mut wrong = kitchen.pit(4., kitchen.slots(["carrot", "", "", ""], 1));
    let (Some(Pot::Raw { slots: right, .. }), Some(Pot::Raw { slots, .. })) =
        (pit.pot_mut(), wrong.pot_mut())
    else {
        unreachable!("raw pots")
    };
    *slots = *right;
    assert!(!wrong.burn(4., &kitchen.0).cooked);
    assert!(pit.burn(4., &kitchen.0).cooked);
}

/// Old ingredients make an old meal, and no stack of fresh ones hides it.
#[test]
fn decay_goes_into_the_meal() {
    let kitchen = Kitchen::load();
    let content = &kitchen.0;
    let fresh = kitchen.mix(["carrot", "carrot", "", ""]).unwrap();
    assert_eq!(fresh.spoil, Some(0));
    // A carrot keeps for 120 hours and rots for 48, a meal for 72 and 48.
    for (hours, expected) in [(60, 36), (120, 72), (144, 96), (156, 108)] {
        let mut slots = kitchen.slots(["carrot", "bolete", "", ""], 1);
        slots[0].as_mut().unwrap().spoil = Some(hours * 60);
        let meal = content.meals.mix(&slots, content).unwrap();
        assert_eq!(meal.spoil, Some(expected * 60), "{hours}");
        // The freshness of the worst one goes over to the whole meal.
        let share = meal.nourishment(content).unwrap().total() / 310.;
        let worst = slots[0].unwrap().nourishment(content).unwrap().total();
        assert!((share - worst / 100.).abs() < 1e-5, "{hours}");
    }
    let mut slots = kitchen.slots(["carrot", "carrot", "", ""], 1);
    // In its last minute it still arrives as a meal.
    slots[1].as_mut().unwrap().spoil = Some(168 * 60 - 1);
    let mut old = content.meals.mix(&slots, content).unwrap();
    assert_eq!(kitchen.code(old), "meal-stew");
    let mut other = fresh;
    assert!(!old.compatible(&fresh));
    assert_eq!((old.merge_from(fresh, 4), other.merge_from(old, 4)), (0, 0));
    assert_eq!(old.merge_from(old, 4), 1);
    // Another mix with the same name stays apart as well.
    let mut mixed = kitchen.mix(["carrot", "carrot", "grain", ""]).unwrap();
    assert_eq!(mixed.item, fresh.item);
    assert_eq!(mixed.merge_from(fresh, 4), 0);
    // Only the bowls are left in the end.
    assert!(old.age(60 * 24, content));
    assert_eq!(old, kitchen.stack("bowl", 2));
}

/// A meal keeps its ingredients in a save, and survives a pack that lost one.
#[test]
fn meals_survive_saves() {
    let kitchen = Kitchen::load();
    let content = &kitchen.0;
    let meal = kitchen.mix(["grain", "grain", "blueberry", ""]).unwrap();
    let saved = SavedStack::from((meal, content));
    let text = serde_json::to_string(&saved).unwrap();
    assert!(text.contains("base:blueberry"), "{text}");
    let saved: SavedStack = serde_json::from_str(&text).unwrap();
    assert_eq!(saved.clone().resolve(content), Some(meal));
    let other = |code: &str| content.items.id(code).unwrap();
    let mut lost = saved.clone();
    lost.meal.as_mut().unwrap().items[2] = Some("base:gone".into());
    let lost = lost.resolve(content).unwrap();
    let grain = Some(other("base:grain"));
    let items = [grain, grain, None, None];
    assert_eq!(lost.meal, Some(Meal { items, portions: 1 }));
    assert_eq!(lost.nourishment(content).unwrap().total(), 240.);
    let mut gone = saved.clone();
    gone.item = "base:meal-gone".into();
    assert_eq!(gone.resolve(content), None);
    // Nobody could tell what a meal without ingredients is worth.
    let mut plain = saved.clone();
    plain.meal = None;
    assert_eq!(plain.resolve(content), None);
    // Nothing is no stack.
    let mut none = saved;
    none.count = 0;
    assert_eq!(none.resolve(content), None);
}

/// Only a piece that leaves the hand pays for another one.
#[test]
fn exchanges_need_something_in_the_hand() {
    let kitchen = Kitchen::load();
    let content = &kitchen.0;
    let [pot, water] =
        ["cooking-pot", "cooking-pot-water"].map(|it| kitchen.stack(it, 1));
    let hand = HeldSlot::Hotbar(0);
    let mut bag = Inventory::default();
    for held in [None, Some(ItemStack { count: 0, ..pot })] {
        bag.hotbar[0] = held;
        let before = bag.clone();
        bag.exchange(hand, water, content).expect_err("no pot");
        assert_eq!(bag, before);
    }
    bag.hotbar[0] = Some(pot);
    assert_eq!(bag.exchange(hand, water, content), Ok(None));
    assert_eq!(bag.hotbar[0], Some(water));
}

/// Every state of a pot on a pit comes back from the disk, even with other packs.
#[test]
fn pots_survive_saves() {
    let kitchen = Kitchen::load();
    let content = &kitchen.0;
    let meal = kitchen.mix(["grain", "grain", "blueberry", ""]).unwrap();
    let raw = Pot::Raw {
        slots: kitchen.slots(["carrot", "carrot", "", "grain"], 6),
        cooked_hours: Some(0.75),
    };
    let block = content.blocks.id("base:fire-pit-lit").unwrap();
    let save = |pot| {
        let mut chunk = Chunk::uniform(BlockId::AIR);
        let index = LocalIndex(7);
        chunk.set_edited(index, block);
        let top = Some(PitTop::Pot(pot));
        let fuel_hours = 2.;
        chunk.fires.insert(
            index,
            FireState::Pit(Coals {
                ash: 0.,
                fuel_hours,
                top,
            }),
        );
        chunk.to_saved_bytes(content)
    };
    let load = |bytes: &[u8], content: &Content| {
        let chunk = Chunk::from_saved_bytes(bytes, content);
        chunk.map(|mut chunk| {
            let pit = chunk.fires.values_mut().next().unwrap();
            pit.pot_mut().copied().unwrap()
        })
    };
    for pot in [raw, Pot::Meal(meal), Pot::Empty, Pot::WATER] {
        assert_eq!(load(&save(pot), content).unwrap(), pot);
    }
    // A pack without grain loses that and starts again, but keeps the pot and the carrots.
    let codes = content.items.codes();
    let without = |gone: &str| {
        let codes: Vec<_> =
            codes.iter().filter(|code| *code != gone).cloned().collect();
        content.reordered(&content.blocks.codes(), &codes).unwrap()
    };
    let other = without("base:grain");
    let left = load(&save(raw), &other).unwrap();
    let carrots = other.items.id("base:carrot").unwrap();
    let carrots = ItemStack::fresh(carrots, 6, &other);
    assert_eq!(
        left,
        Pot::Raw {
            slots: [carrots, carrots, None, None],
            cooked_hours: Some(0.)
        }
    );
    let other = without("base:meal-porridge");
    assert_eq!(load(&save(Pot::Meal(meal)), &other).unwrap(), Pot::Empty);
    assert!(other.meals.all().len() < content.meals.all().len());
    // Nobody can put that many or that few in, or cook for less than nothing.
    let of = |count| Pot::Meal(ItemStack { count, ..meal });
    let timed = |hours| Pot::Raw {
        slots: kitchen.slots(["carrot", "carrot", "", ""], 1),
        cooked_hours: Some(hours),
    };
    // Another pack may have let it cook for longer.
    assert_eq!(load(&save(timed(9.)), content).unwrap(), timed(9.));
    let dry = |count| Pot::Dry(kitchen.stack("sugar", count));
    assert_eq!(load(&save(dry(24)), content).unwrap(), dry(24));
    for pot in [of(0), of(7), timed(-1.), timed(f64::NAN), dry(0), dry(25)] {
        assert!(load(&save(pot), content).is_err(), "{pot:?}");
    }
}

/// A pit that goes gives back the pot and all that is raw. The meal needs bowls.
#[test]
fn mined_pits_give_the_pot_back() {
    let kitchen = Kitchen::load();
    let content = &kitchen.0;
    let fires = FireContent::try_from(content).unwrap();
    let meal = kitchen.mix(["carrot", "carrot", "", ""]).unwrap();
    let slots = kitchen.slots(["carrot", "grain", "", "bolete"], 2);
    let raw = Pot::Raw {
        slots,
        cooked_hours: Some(0.5),
    };
    let full = kitchen.stack("cooking-pot-water", 1);
    let empty = kitchen.stack("cooking-pot", 1);
    let all = slots.into_iter().flatten().chain([full]).collect();
    for (pot, expected) in [
        (raw, all),
        (Pot::WATER, vec![full]),
        (Pot::Meal(meal), vec![empty]),
        (Pot::Empty, vec![empty]),
    ] {
        let mut chunk = Chunk::uniform(BlockId::AIR);
        let index = LocalIndex(7);
        assert!(fires.replace(&mut chunk, index, fires.pit.cold).is_empty());
        let top = Some(PitTop::Pot(pot));
        let fuel_hours = 2.;
        let pit = FireState::Pit(Coals {
            ash: 0.,
            fuel_hours,
            top,
        });
        chunk.fires.insert(index, pit);
        // Fire and rain leave the pot where it is.
        for block in [fires.pit.lit, fires.pit.cold] {
            assert!(fires.replace(&mut chunk, index, block).is_empty());
            assert_eq!(chunk.fires[&index], pit);
        }
        let left = fires.replace(&mut chunk, index, BlockId::AIR);
        assert_eq!(left, expected);
        assert!(chunk.fires.is_empty());
    }
}

/// Fuel and fire come first. A bowl gets its meal, and only an empty pit takes a pot.
#[test]
fn clicks_on_a_pot() {
    let kitchen = Kitchen::load();
    let content = &kitchen.0;
    let fires = FireContent::try_from(content).unwrap();
    let meal = kitchen.mix(["carrot", "carrot", "", ""]).unwrap();
    let [water, ready, empty] =
        [Pot::WATER, Pot::Meal(meal), Pot::Empty].map(PitTop::Pot);
    let raw = kitchen.stack("bolete", 1);
    let rack = PitTop::Rack(voxelith_core::Rack {
        stack: raw,
        cooked_hours: 0.,
    });
    let choose = |lit, top: Option<PitTop>, held: Option<&str>| {
        let held = held.map(|code| kitchen.stack(code, 1));
        let items = &content.items;
        let view = HearthView::builder().kind(Hearth::Pit).lit(lit).fuel(1.);
        fires.choose(view.top(top.as_ref()).build(), held.as_ref(), items)
    };
    let filled = Some("cooking-pot-water");
    assert_eq!(
        choose(false, None, filled),
        Some(PitAction::PutPot(Pot::WATER))
    );
    assert_eq!(
        choose(true, None, filled),
        Some(PitAction::PutPot(Pot::WATER))
    );
    assert_eq!(choose(true, None, Some("cooking-pot")), None);
    for top in [rack, water, ready, empty] {
        assert_eq!(choose(true, Some(top), filled), None);
    }
    for top in [water, ready, empty] {
        assert_eq!(choose(true, Some(top), None), Some(PitAction::TakePot));
        let torch = Some(PitAction::Light(Lighter::Torch));
        assert_eq!(choose(false, Some(top), Some("torch")), torch);
        let log = choose(true, Some(top), Some("log-oak"));
        assert!(matches!(log, Some(PitAction::AddFuel(_))));
        // The rack is not there.
        assert_eq!(choose(true, Some(top), Some("bolete")), None);
        let served = (top == ready).then_some(PitAction::Serve);
        assert_eq!(choose(true, Some(top), Some("bowl")), served);
    }
}

impl Kitchen {
    /// Click on one cell.
    fn click(
        slot: SlotRef,
        button: ClickButton,
        shift: bool,
    ) -> InventoryAction {
        Click {
            slot,
            button,
            shift,
        }
    }
}

/// A slot of a pot takes six pieces of an ingredient by every way in, and nothing else.
#[test]
fn pot_slots_have_their_own_limit() {
    let kitchen = Kitchen::load();
    let carrots = |count| Some(kitchen.stack("carrot", count));
    let sticks = Some(kitchen.stack("stick", 3));
    let click = Kitchen::click;
    let total = |inventory: &Inventory, slots: &Slots| -> u16 {
        inventory
            .stacks()
            .chain(slots.iter().flatten())
            .map(|it| it.count)
            .sum()
    };
    // From the hand, and never more than there is room for.
    for (action, counts) in [
        (click(Chest(0), Left, false), [6, 0, 0, 0]),
        (click(Chest(0), Right, false), [1, 0, 0, 0]),
        (Drip(Chest(1)), [0, 1, 0, 0]),
        (Spread((0..4).map(Chest).collect()), [5, 5, 5, 5]),
        (Spread(vec![Chest(0), Chest(3)]), [6, 0, 0, 6]),
        // From the hotbar, all of it at once or piece by piece.
        (click(Hotbar(0), Left, true), [6, 6, 6, 2]),
        (
            Scroll {
                slot: Hotbar(0),
                steps: 8,
            },
            [6, 2, 0, 0],
        ),
        // A swap would have to put down twenty.
        (
            Swap {
                slot: Chest(0),
                with: HeldSlot::Hotbar(0),
            },
            [0; 4],
        ),
        (
            Swap {
                slot: Chest(0),
                with: HeldSlot::Hotbar(1),
            },
            [6, 0, 0, 0],
        ),
    ] {
        for wrong in [false, true] {
            let mut inventory = Inventory::default();
            let mut slots = [None; Pot::SLOTS];
            let held = if wrong { sticks } else { carrots(20) };
            inventory.cursor = held;
            inventory.hotbar[0] = held;
            inventory.hotbar[1] = if wrong { sticks } else { carrots(6) };
            let before = total(&inventory, &slots);
            kitchen.act(&mut inventory, &mut slots, &action);
            let found = slots.map(|slot| slot.map_or(0, |it| it.count));
            assert_eq!(
                found,
                if wrong { [0; 4] } else { counts },
                "{action:?}"
            );
            assert_eq!(total(&inventory, &slots), before, "{action:?}");
        }
    }
    // The way back out works as with any chest, and an exchange has to fit as well.
    let mut inventory = Inventory::default();
    let mut slots = [None, carrots(4), None, None];
    inventory.cursor = Some(kitchen.stack("grain", 7));
    kitchen.act(&mut inventory, &mut slots, &click(Chest(1), Left, false));
    assert_eq!(slots[1], carrots(4));
    inventory.cursor = Some(kitchen.stack("grain", 6));
    kitchen.act(&mut inventory, &mut slots, &click(Chest(1), Left, false));
    assert_eq!(
        (slots[1], inventory.cursor),
        (Some(kitchen.stack("grain", 6)), carrots(4))
    );
    inventory.backpack[29] = Some(kitchen.stack("grain", 9));
    kitchen.act(
        &mut inventory,
        &mut slots,
        &Scroll {
            slot: Chest(1),
            steps: -5,
        },
    );
    assert_eq!(slots[1].unwrap().count, 6);
    kitchen.act(&mut inventory, &mut slots, &click(Chest(1), Left, true));
    assert_eq!(slots, [None; Pot::SLOTS]);
    // A pot with a finished meal offers no slot at all.
    let refused = ContainerMenu::builder()
        .inventory(&mut inventory)
        .chest(Some(&mut []))
        .pot(true)
        .content(&kitchen.0)
        .build()
        .apply(&click(Chest(0), Left, false), GameMode::Survival);
    refused.unwrap_err();
    // An ordinary chest still takes whole stacks of anything.
    let mut chest = ChestSlots::default();
    inventory.cursor = carrots(20);
    ContainerMenu::builder()
        .inventory(&mut inventory)
        .chest(Some(&mut chest.0))
        .content(&kitchen.0)
        .build()
        .apply(&click(Chest(0), Left, false), GameMode::Survival)
        .unwrap();
    assert_eq!(chest.0[0], carrots(20));
}

/// A meal nourishes every group of its ingredients and lasts for a while.
#[test]
fn eating_a_meal() {
    let kitchen = Kitchen::load();
    let meal = kitchen.mix(["carrot", "grain", "bolete", ""]).unwrap();
    let mut player = Vitals::fresh();
    player.satiety = 0.;
    player.eat(&meal.nourishment(&kitchen.0).unwrap());
    assert_eq!(player.satiety, 430.);
    assert!(
        (player.nutrition.get(FoodCategory::Vegetable) - 100.).abs() < 1e-4
    );
    assert!((player.nutrition.get(FoodCategory::Grain) - 48.).abs() < 1e-4);
    assert_eq!(player.max_health(), 17.5);
    assert!((player.sated_hours - 0.5).abs() < 1e-9);
    let mut player = Vitals::fresh();
    player.satiety = 0.;
    player.eat(&kitchen.stack("carrot", 1).nourishment(&kitchen.0).unwrap());
    assert_eq!(player.sated_hours, 0.);
}

/// Salt water and beets boil down to something dry, which needs no bowl.
#[test]
fn pots_boil_down() {
    let kitchen = Kitchen::load();
    let pit = |pot| {
        FireState::Pit(Coals {
            ash: 0.,
            fuel_hours: 4.,
            top: Some(PitTop::Pot(pot)),
        })
    };
    let mut fire = pit(Pot::Brine { cooked_hours: 0. });
    assert!(!fire.burn(0.9, &kitchen.0).cooked);
    assert!(fire.burn(0.2, &kitchen.0).cooked);
    let salt = Pot::Dry(kitchen.stack("salt", 2));
    assert_eq!(fire.pot(), Some(&salt));
    assert!(!fire.burn(1., &kitchen.0).cooked);

    let beets = |codes| Pot::Raw {
        slots: kitchen.slots(codes, 2),
        cooked_hours: Some(0.),
    };
    let mut fire = pit(beets(["beet", "beet", "beet", "beet"]));
    assert!(fire.burn(1.2, &kitchen.0).cooked);
    let Some(Pot::Dry(sugar)) = fire.pot() else {
        unreachable!("no sugar but {:?}", fire.pot());
    };
    assert_eq!(kitchen.code(*sugar), "sugar");
    // Four slots make four times the sugar of one, but take no longer.
    let slots = kitchen.slots(["beet", "beet", "beet", "beet"], 6);
    assert_eq!(kitchen.cooking().time(&slots), 1.5);
    let mut fire = pit(Pot::Raw {
        slots,
        cooked_hours: Some(0.),
    });
    assert!(!fire.burn(1.45, &kitchen.0).cooked);
    assert!(fire.burn(0.1, &kitchen.0).cooked);
    let sugar = Pot::Dry(kitchen.stack("sugar", 24));
    assert_eq!(fire.pot(), Some(&sugar));
    // With something else in the pot it is a soup of beets.
    let mut fire = pit(beets(["beet", "beet", "carrot", ""]));
    assert!(fire.burn(1.2, &kitchen.0).cooked);
    assert!(matches!(fire.pot(), Some(Pot::Meal(_))));
}

/// Players can put sugar and oil only into the slots for extras, by every way there is.
#[test]
fn seasonings_go_into_the_extras() {
    let kitchen = Kitchen::load();
    for code in ["sugar", "oil"] {
        for (action, counts) in [
            (Kitchen::click(Chest(0), Left, false), [0, 0, 0, 0]),
            (Kitchen::click(Chest(1), Right, false), [0, 0, 0, 0]),
            (Kitchen::click(Chest(2), Left, false), [0, 0, 6, 0]),
            (Kitchen::click(Hotbar(0), Left, true), [0, 0, 6, 2]),
        ] {
            let mut inventory = Inventory::default();
            let mut slots = [None; Pot::SLOTS];
            let held = Some(kitchen.stack(code, 8));
            inventory.cursor = held;
            inventory.hotbar[0] = held;
            kitchen.act(&mut inventory, &mut slots, &action);
            let found = slots.map(|slot| slot.map_or(0, |it| it.count));
            assert_eq!(found, counts, "{code} {action:?}");
        }
    }
    // The whole way of jam: fruit, then sugar, then the fire.
    let mut inventory = Inventory::default();
    let mut slots = [None; Pot::SLOTS];
    for (cell, code) in [(0, "blueberry"), (1, "blueberry"), (2, "sugar")] {
        inventory.cursor = Some(kitchen.stack(code, 2));
        let action = Kitchen::click(Chest(cell), Left, false);
        kitchen.act(&mut inventory, &mut slots, &action);
        assert_eq!(inventory.cursor, None, "{code}");
    }
    let mut fire = kitchen.pit(4., slots);
    assert!(fire.burn(1.2, &kitchen.0).cooked);
    let Some(Pot::Meal(jam)) = fire.pot() else {
        unreachable!("no jam but {:?}", fire.pot());
    };
    assert_eq!((kitchen.code(*jam), jam.count), ("meal-jam", 2));
}

/// Sugar turns fruit into jam, and a crock keeps it for more than a season.
#[test]
fn jam_keeps_in_a_crock() {
    let kitchen = Kitchen::load();
    let mut jam = kitchen
        .mix(["blueberry", "blueberry", "sugar", ""])
        .unwrap();
    assert_eq!(kitchen.code(jam), "meal-jam");
    let plain = kitchen.mix(["blueberry", "blueberry", "", ""]).unwrap();
    assert_ne!(plain.item, jam.item);
    // One sugar makes the jam, and a second one is no more than a wrong extra.
    let sweeter = kitchen.mix(["blueberry", "blueberry", "sugar", "sugar"]);
    assert_eq!(sweeter, Err(MixError::Extra));
    jam.count = 5;
    let mut pot = Pot::Meal(jam);
    let crock = kitchen.stack("crock", 1).item;
    let filled = pot.serve(crock, &kitchen.0).expect("a crock of jam");
    assert_eq!(kitchen.code(filled), "crock-jam");
    assert_eq!(filled.meal.unwrap().portions, 4);
    assert!(matches!(pot, Pot::Meal(rest) if rest.count == 1));
    let season = 27. * 24.;
    let food = kitchen.0.items.def(filled.item).unwrap().food.unwrap();
    assert!(food.remaining_hours(filled.spoil.unwrap()) > season);
}

/// Fat is as good as oil in every meal, and a pot with it gets done. Fruit takes neither.
#[test]
fn fat_goes_wherever_oil_does() {
    let kitchen = Kitchen::load();
    let sample = |group| match group {
        FoodCategory::Protein => "raw-meat",
        FoodCategory::Vegetable => "carrot",
        FoodCategory::Grain => "grain",
        FoodCategory::Fruit => "blueberry",
        FoodCategory::Dairy => unreachable!("no meal begins with milk"),
    };
    let mut cooked = 0;
    for meal in kitchen.0.meals.all() {
        let [a, b] = meal.base.map(sample);
        let [plain, fat, oil] =
            ["", "fat", "oil"].map(|extra| kitchen.mix([a, b, extra, ""]));
        let made = |mixed: Result<ItemStack, _>| mixed.map(|it| it.item);
        assert_eq!(made(fat), made(oil), "{a} and {b}");
        if meal.base.contains(&FoodCategory::Fruit) {
            assert_eq!(made(fat), Err(MixError::Extra));
            continue;
        }
        let worth = |stack: ItemStack| {
            stack.nourishment(&kitchen.0).expect("a meal").total()
        };
        let (plain, fat) = (plain.expect("a meal"), fat.expect("a meal"));
        assert_eq!(worth(fat), worth(plain) + 100., "{a} and {b}");
        let mut fire = kitchen.pit(4., kitchen.slots([a, b, "", "fat"], 1));
        assert!(fire.burn(1.1, &kitchen.0).cooked, "{a} and {b}");
        assert!(matches!(fire.pot(), Some(Pot::Meal(_))));
        cooked += 1;
    }
    assert_eq!(cooked, 5);
}
