//! Crocks, granaries and clothes on the way through the slots.
use voxelith_core::{
    Blow, ChestSlots, Container, Force, Garment, GarmentSlot, MealVessel, Pot,
};

use super::*;

impl Pack {
    /// Cook some portions of a soup of this age, right in the pot.
    fn soup(&self, portions: u16, spoil: u32) -> Pot {
        let slots = ["carrot", "grain", "", ""]
            .map(|code| (!code.is_empty()).then(|| self.stack(code, portions)));
        let mut soup = self.0.meals.mix(&slots, &self.0).expect("a soup");
        soup.spoil = Some(spoil);
        Pot::Meal(soup)
    }

    /// Fill a crock with this many portions.
    fn crock(&self, portions: u16, spoil: u32) -> ItemStack {
        let empty = self.stack("crock", 1).item;
        let mut pot = self.soup(portions, spoil);
        pot.serve(empty, &self.0).expect("a filled crock")
    }

    /// Lay these stacks into the grid and look at what comes out.
    pub(super) fn craft(&self, cells: &[ItemStack]) -> Option<ItemStack> {
        let mut inv = Inventory::default();
        for (cell, stack) in inv.craft.iter_mut().zip(cells) {
            *cell = Some(*stack);
        }
        inv.craft_output(&self.0)
    }

    /// Click so that a stack goes away.
    fn send(slot: SlotRef) -> InventoryAction {
        Click {
            slot,
            button: Left,
            shift: true,
        }
    }

    /// Read the clothes of an item.
    pub(super) fn garment(&self, code: &str) -> &Garment {
        let def = self.0.items.def(self.stack(code, 1).item);
        def.and_then(|def| def.garment.as_ref()).expect(code)
    }
}

/// Whoever swaps a pot for a fuller one or for another meal has stored food.
#[test]
fn fuller_crocks_are_more_food() {
    let pack = Pack::load();
    let held = |stack| {
        let mut slots = ChestSlots::default();
        slots.0[0] = Some(stack);
        slots
    };
    let [one, four] = [1, 4].map(|portions| held(pack.crock(portions, 9)));
    assert!(four.gained_food(&one) && !one.gained_food(&four));
    assert!(!four.gained_food(&held(pack.crock(4, 700))));
    let mut other = pack.crock(4, 9);
    other.meal.as_mut().unwrap().items[0] = Some(pack.stack("bolete", 1).item);
    assert!(held(other).gained_food(&four));
    assert!(!held(pack.stack("clay", 9)).gained_food(&one));
}

/// A crock takes four portions at most, and never makes them any fresher.
#[test]
fn crocks_hold_four_portions() {
    let pack = Pack::load();
    let empty = pack.stack("crock", 1).item;
    let def = pack.0.items.def(empty).unwrap();
    let meal = pack.stack("crock-meal", 1).item;
    assert_eq!(def.holds, Some(MealVessel { meal, portions: 4 }));
    assert_eq!(def.max_stack, 1);
    let mut pot = pack.soup(6, 700);
    for (portions, left) in [(4, 2), (2, 0)] {
        let crock = pot.serve(empty, &pack.0).unwrap();
        assert_eq!((crock.item, crock.count), (meal, 1));
        assert_eq!(crock.spoil, Some(700));
        assert_eq!(crock.meal.unwrap().portions, portions);
        match pot {
            Pot::Meal(rest) => assert_eq!(rest.count, left),
            _ => assert_eq!(left, 0),
        }
    }
    // Each portion feeds as much as a bowl of the same meal.
    let bowl = pack.stack("bowl", 1).item;
    let bowl = pack.soup(1, 0).serve(bowl, &pack.0).unwrap();
    assert_eq!(
        pack.crock(4, 0).nourishment(&pack.0),
        bowl.nourishment(&pack.0)
    );
}

/// Clay seals a crock with everything in it, and the first bite opens it again.
#[test]
fn seals_keep_the_meal_until_the_first_bite() {
    let pack = Pack::load();
    let open = pack.crock(3, 4321);
    let clay = pack.stack("clay", 5);
    let sealed = pack.craft(&[open, clay]).expect("a sealed crock");
    assert_eq!(sealed.item, pack.stack("crock-sealed", 1).item);
    assert_eq!((sealed.spoil, sealed.meal), (Some(4321), open.meal));
    assert_eq!(pack.craft(&[open, pack.stack("butter", 1)]), Some(sealed));
    // Not a single age gets any younger under the clay, however it divides.
    for age in 0..1000 {
        let sealed = pack.craft(&[pack.crock(3, age), clay]).unwrap();
        assert_eq!(sealed.spoil, Some(age));
    }
    assert_eq!(pack.craft(&[pack.stack("crock", 1), clay]), None);
    assert_eq!(pack.craft(&[sealed, clay]), None);
    let keeps = |stack: ItemStack| {
        let food = pack.0.items.def(stack.item).unwrap().food.unwrap();
        food.keeps
    };
    assert_eq!((keeps(open), keeps(sealed)), (1., 0.1));
    // Three portions leave two in an open crock, then one, and then only the crock.
    let mut left = sealed.leftover(&pack.0).unwrap();
    for portions in [2, 1] {
        assert_eq!((left.item, left.spoil), (open.item, Some(4321)));
        assert_eq!(left.meal.unwrap().portions, portions);
        left = left.leftover(&pack.0).unwrap();
    }
    assert_eq!(left, pack.stack("crock", 1));
    assert_eq!(left.leftover(&pack.0), None);
    let bowl = pack.stack("bowl", 1);
    let soup = pack.soup(2, 9).serve(bowl.item, &pack.0).unwrap();
    assert_eq!(soup.leftover(&pack.0), Some(bowl));
    assert_eq!(pack.stack("blueberry", 2).leftover(&pack.0), None);
    // Rot takes the meal, but never the crock.
    let mut rotten = sealed;
    assert!(rotten.age(u32::MAX, &pack.0));
    assert_eq!(rotten, pack.stack("crock", 1));
    // Neither the disk nor the wire loses a portion.
    let saved = SavedStack::from((sealed, &pack.0));
    assert_eq!(saved.resolve(&pack.0), Some(sealed));
}

/// Every way of keeping food multiplies, down to a limit, and cold needs no cellar.
#[test]
fn ways_to_keep_food_add_up() {
    let crock = 0.1;
    for (temperature, cellar, factor, rate) in [
        (20., None, 1., 1.),
        (20., None, 0.75, 0.75),
        (20., None, 0.5, 0.5),
        (20., Some(0.25), 1., 0.25),
        (20., Some(0.25), 0.5, 0.125),
        (20., None, crock, 0.1),
        (20., Some(0.25), crock, 0.05),
        (35., Some(0.25), 1., 0.25),
        (20., Some(0.4), 1., 0.4),
        (0., Some(0.25), 1., 0.1),
        (-9., None, 0.5, 0.05),
        (-9., Some(0.25), crock, 0.05),
    ] {
        let decay = FoodDef::decay(temperature, cellar, factor);
        let case = format!("{temperature} {cellar:?} {factor}: {decay}");
        assert!((decay - rate).abs() < 1e-6, "{case}");
    }
}

/// Grain goes into one half of a granary and seeds into the other, by any click.
#[test]
fn granaries_sort_grain_and_seeds() {
    let pack = Pack::load();
    let block = pack.0.blocks.id("base:granary").unwrap();
    let granary = pack.0.blocks.def(block).unwrap().container.unwrap();
    assert_eq!((granary.slots, granary.spoilage), (16, 0.75));
    let act = |inv: &mut Inventory, chest: &mut ChestSlots, action| {
        let offered = ChestSlots::offered(chest, Some(granary));
        ContainerMenu::builder()
            .inventory(inv)
            .chest(Some(offered))
            .container(Some(granary))
            .content(&pack.0)
            .build()
            .apply(&action, Survival)
            .unwrap()
    };
    for (code, half) in [
        ("grain", Some(0)),
        ("grain-seeds", Some(8)),
        ("carrot-seeds", Some(8)),
        ("flax-seeds", Some(8)),
        ("carrot", None),
        ("stone", None),
        ("basket", None),
    ] {
        let one = pack.stack(code, 1);
        let mut chest = ChestSlots::default();
        let mut inv = Inventory::default();
        inv.backpack[0] = Some(one);
        act(&mut inv, &mut chest, Pack::send(Backpack(0)));
        let place = chest.0.iter().position(Option::is_some);
        assert_eq!(place, half, "{code}");
        for index in [0, 7, 8, 15] {
            let fits = half.is_some_and(|half| index / 8 * 8 == half as u8);
            let slot = Chest(index);
            let place = |button| Click {
                slot,
                button,
                shift: false,
            };
            let swap = Swap {
                slot,
                with: HeldSlot::Hotbar(0),
            };
            for action in [
                place(Left),
                place(Right),
                Drip(slot),
                Spread(vec![slot]),
                swap,
            ] {
                let mut chest = ChestSlots::default();
                let mut inv = Inventory::default();
                inv.hotbar[0] = Some(one);
                inv.cursor = Some(one);
                act(&mut inv, &mut chest, action.clone());
                let stored = chest.0[usize::from(index)].is_some();
                assert_eq!(stored, fits, "{code} {action:?}");
            }
        }
    }
    // Twenty stacks fill only their half. The rest stays in the bag.
    let mut chest = ChestSlots::default();
    let mut inv = Inventory::default();
    let grain = pack.stack("grain", 64);
    inv.backpack[..20].fill(Some(grain));
    let all = QuickMoveAll {
        slot: Backpack(0),
        item: grain.item,
    };
    act(&mut inv, &mut chest, all);
    assert_eq!(chest.0.iter().flatten().count(), 8);
    assert_eq!(inv.backpack.iter().flatten().count(), 12);
}

/// Clothes only go onto their part of the body, and a shifted click puts them on.
#[test]
fn clothes_have_slots_of_their_own() {
    let pack = Pack::load();
    for (upper, lower, warmth) in [
        ("flax-shirt", "flax-trousers", 3.),
        ("reed-coat", "reed-leggings", 5.),
    ] {
        assert_eq!(pack.garment(upper).slot, GarmentSlot::Upper);
        let [upper, lower] = [upper, lower].map(|code| pack.stack(code, 1));
        let mut inv = Inventory::default();
        inv.hotbar[3] = Some(upper);
        inv.backpack[9] = Some(lower);
        inv.apply(&Pack::send(Hotbar(3)), &pack.0).unwrap();
        inv.apply(&Pack::send(Backpack(9)), &pack.0).unwrap();
        assert_eq!(inv.garments[..2], [Some(upper), Some(lower)]);
        assert_eq!(inv.garments[2..], [None; 3]);
        assert!((inv.warmth(0., &pack.0) - warmth).abs() < 1e-6);
        // They come off again the same way.
        inv.apply(&Pack::send(SlotRef::Garment(0)), &pack.0)
            .unwrap();
        assert_eq!(inv.garments, [None, Some(lower), None, None, None]);
        assert_eq!(inv.backpack[0], Some(upper));
        // Neither the wrong part nor anything else gets in.
        inv.garments = [None; 5];
        for (stack, index) in [
            (upper, 1),
            (lower, 0),
            (pack.stack("stone", 1), 0),
            (upper, 2),
        ] {
            inv.cursor = Some(stack);
            let place = Click {
                slot: SlotRef::Garment(index),
                button: Left,
                shift: false,
            };
            inv.idle(&place, &pack.0);
        }
        inv.apply(&Pack::send(SlotRef::Garment(5)), &pack.0)
            .expect_err("five parts only");
    }
    // Picking clothes up never puts them on.
    let mut inv = Inventory::default();
    inv.insert(pack.stack("flax-shirt", 1), &pack.0);
    assert_eq!(inv.garments, [None; 5]);
}

/// Armour and shields weaken a blow in this order and wear down by it, one use for each.
#[test]
fn armor_and_shields_weaken_blows() {
    let pack = Pack::load();
    let armor = pack.stack("wooden-armor", 1);
    let shield = pack.stack("wooden-shield", 1);
    // A wolf bites with 2, everything else is a spear of stone.
    let blow = |damage: f32, front, raised| Blow {
        force: Force {
            damage,
            level: if (damage - 2.).abs() < 1e-6 { 2 } else { 1 },
        },
        front,
        raised,
    };
    for (wears, holds, blow, left, blocked) in [
        // The bite of a wolf, and a thrown spear.
        (false, false, blow(2., true, true), 2., false),
        (true, false, blow(2., true, false), 1.275, false),
        (true, false, blow(5., false, false), 3.6, false),
        (false, true, blow(2., true, false), 1., true),
        (false, true, blow(2., true, true), 0., true),
        (false, true, blow(5., true, true), 2., true),
        (true, true, blow(5., true, true), 1.2, true),
        // Nothing helps from behind but the armour, and that never against the last bit.
        (true, true, blow(5., false, true), 3.6, false),
        (true, true, blow(0.4, false, false), 0.4, false),
    ] {
        let mut inv = Inventory::default();
        inv.garments[4] = wears.then_some(armor);
        inv.offhand = holds.then_some(shield);
        let (rest, met) = inv.parry(blow, &pack.0);
        assert!((rest - left).abs() < 1e-6, "{blow:?}: {rest}");
        assert_eq!(met, blocked, "{blow:?}");
        let used = |now: Option<ItemStack>, new: ItemStack| {
            now.map_or(0, |now| {
                new.durability.unwrap() - now.durability.unwrap()
            })
        };
        assert_eq!(used(inv.offhand, shield), u16::from(blocked));
        // What the shield stops altogether never reaches the armour.
        let reaches = wears && !(blocked && blow.force.damage <= 3.);
        assert_eq!(used(inv.garments[4], armor), u16::from(reaches));
    }
    // A shield in the main hand is only a piece of wood, and the last blow breaks it.
    let mut inv = Inventory::default();
    inv.hotbar[0] = Some(shield);
    let full = blow(2., true, true);
    assert_eq!(inv.parry(full, &pack.0), (2., false));
    inv.offhand = Some(shield);
    inv.garments[4] = Some(armor);
    for _ in 0..60 {
        assert_eq!(inv.parry(full, &pack.0), (0., true));
    }
    assert_eq!(inv.offhand, None);
    for _ in 0..80 {
        inv.parry(full, &pack.0);
    }
    assert_eq!(inv.garments, [None; 5]);
    // It goes over the clothes and warms nobody.
    inv.hotbar[3] = Some(armor);
    inv.apply(&Pack::send(Hotbar(3)), &pack.0).unwrap();
    assert_eq!(inv.garments, [None, None, None, None, Some(armor)]);
    assert_eq!(inv.warmth(0., &pack.0), 0.);
}

/// Whoever drinks the milk keeps the bowl, and so does whoever lets it go bad.
#[test]
fn milk_leaves_its_bowl() {
    let pack = Pack::load();
    let bowl = pack.stack("bowl", 1);
    let mut milk = pack.stack("milk-bowl", 1);
    assert_eq!(milk.leftover(&pack.0), Some(bowl));
    assert_eq!(pack.stack("egg", 1).leftover(&pack.0), None);
    milk.age(60 * 61, &pack.0);
    assert_eq!(milk, bowl);
}

/// Below half of its life a garment warms less and less, and patches bring it back.
#[test]
fn clothes_wear_thin_and_get_mended() {
    let pack = Pack::load();
    for (code, material, hours) in [
        ("flax-shirt", "linen-cloth", 480),
        ("flax-trousers", "linen-cloth", 480),
        ("wool-coat", "wool-cloth", 600),
        ("wool-trousers", "wool-cloth", 600),
        ("reed-coat", "reed", 240),
        ("reed-leggings", "reed", 240),
    ] {
        let garment = pack.garment(code);
        assert_eq!(garment.life, hours);
        for (left, share) in
            [(hours, 1.), (hours / 2, 1.), (hours / 4, 0.5), (0, 0.)]
        {
            let warmth = garment.warmth(left) / garment.warmth;
            assert!((warmth - share).abs() < 1e-6, "{code} {left}");
        }
        let new = pack.stack(code, 1);
        assert_eq!(new.durability, Some(hours));
        let material = pack.stack(material, 9);
        assert_eq!(pack.craft(&[new, material]), None, "{code}");
        for (left, mended) in [
            (1, hours / 4 + 1),
            (hours / 2, hours / 4 * 3),
            (hours - 1, hours),
        ] {
            let mut worn = new;
            worn.durability = Some(left);
            let fixed = pack.craft(&[worn, material]).unwrap();
            assert_eq!(
                (fixed.item, fixed.durability),
                (new.item, Some(mended))
            );
        }
        // Repairs on an anvil lower what a patch can reach, and then it helps no more.
        let most = hours - 2 * hours * 5 / 100;
        for (left, mended) in
            [(most, None), (hours - 1, None), (most - 1, Some(most))]
        {
            let worn = ItemStack {
                durability: Some(left),
                mends: 2,
                ..new
            };
            let fixed = pack.craft(&[worn, material]);
            let fixed = fixed.map(|it| it.durability);
            assert_eq!(fixed, mended.map(Some), "{code} {left}");
        }
    }
}

/// Half a container is a half only where the file says so.
#[test]
fn plain_containers_take_everything() {
    let pack = Pack::load();
    let chest = Container::builder().slots(27).build();
    let items = pack.0.items.iter();
    assert!(items.into_iter().all(|(_, item)| chest.takes(26, item)));
}
