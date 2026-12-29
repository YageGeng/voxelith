//! A wooden pan: what goes in there, how it gets empty again, and what comes to light.
use fastrand::Rng;
use serde_json::{Value, json};
use voxelith_core::{
    Content, GameMode, HeldSlot, Inventory, ItemId, ItemStack, Panful,
    SavedStack, UseAction,
};

use super::Fixtures;

impl Fixtures {
    /// Make some new items of the base pack.
    fn some(content: &Content, code: &str, count: u16) -> Option<ItemStack> {
        let item = content.items.id(&format!("base:{code}")).expect(code);
        ItemStack::fresh(item, count, content)
    }

    /// Look up what is in a full pan of the base pack.
    fn load_of<'a>(content: &'a Content, what: &str) -> &'a Panful {
        let code = format!("base:wooden-pan-{what}");
        let def = Self::item(&content.items, &code);
        def.panful.as_ref().expect("a full pan")
    }
}

/// A pan fills itself from the other hand first and from the bags in the end. It is empty
/// after eight stretches, and only whoever pays loses anything.
#[test]
fn a_pan_fills_and_empties_itself() {
    let content = Fixtures::bundled();
    let some = |code: &str, count| Fixtures::some(&content, code, count);
    let hand = HeldSlot::Hotbar(0);
    let mut bags = Inventory::default();
    bags.hotbar[0] = some("wooden-pan", 1);
    let action = |bags: &Inventory| {
        let pan = bags.held(hand).expect("a pan");
        UseAction::bare(pan, true, &content).expect("something to do")
    };
    // Nobody washes an empty pan, and dirt does not help.
    bags.hotbar[1] = some("soil-low", 3);
    assert!(!bags.feeds(action(&bags), &content.items));
    assert_eq!(bags.fill_pan(hand, true, &content), None);
    bags.bag[2] = some("gravel", 1);
    bags.backpack[7] = some("sand-red", 1);
    bags.hotbar[9] = some("bony-soil", 1);
    bags.offhand = some("gravel", 2);
    let order = ["gravel", "gravel", "bones", "sand", "gravel"];
    for (round, load) in order.into_iter().enumerate() {
        assert!(bags.feeds(action(&bags), &content.items));
        let before = bags.clone();
        let full = some(&format!("wooden-pan-{load}"), 1);
        assert_eq!(bags.fill_pan(hand, false, &content), full);
        assert_eq!(bags.offhand, before.offhand, "it was for free");
        bags = before;
        assert_eq!(bags.fill_pan(hand, true, &content), full, "{round}");
        assert_eq!(bags.hotbar[0], full);
        assert_eq!(full.unwrap().durability, Some(8));
        for left in (1..8).rev() {
            let rest = bags.rinse_pan(hand, &content).expect("a pan");
            assert_eq!(rest.item, full.unwrap().item);
            assert_eq!(rest.durability, Some(left));
            assert!(bags.feeds(action(&bags), &content.items));
            // What is in there goes first.
            assert_eq!(bags.fill_pan(hand, true, &content), None);
        }
        assert_eq!(bags.rinse_pan(hand, &content), some("wooden-pan", 1));
        assert_eq!(bags.rinse_pan(hand, &content), None);
    }
    assert!(!bags.feeds(action(&bags), &content.items));
    let left: Vec<_> = bags.slots_mut().flatten().map(|it| it.item).collect();
    let [pan, soil] =
        ["wooden-pan", "soil-low"].map(|code| some(code, 1).unwrap().item);
    assert_eq!(left, [pan, soil]);
}

/// The work belongs to the main hand and to this very pan.
#[test]
fn only_the_main_hand_washes() {
    let content = Fixtures::bundled();
    let pan = Fixtures::some(&content, "wooden-pan-sand", 1);
    let mut bags = Inventory::default();
    bags.hotbar[0] = pan;
    bags.offhand = pan;
    let action = UseAction::bare(&pan.unwrap(), true, &content);
    let action = action.expect("something to do");
    assert_eq!(action.duration().as_millis(), 3750);
    assert!(bags.still_holds(HeldSlot::Hotbar(0), action));
    assert!(!bags.still_holds(HeldSlot::Offhand, action));
    for other in ["wooden-pan", "wooden-pan-gravel", "stone-knife"] {
        bags.hotbar[0] = Fixtures::some(&content, other, 1);
        assert!(!bags.still_holds(HeldSlot::Hotbar(0), action), "{other}");
    }
    // Digging with it costs nothing of what is in there.
    let gravel = Fixtures::block(&content.blocks, "base:gravel");
    let held = Fixtures::item(&content.items, "base:wooden-pan-sand");
    assert!(!gravel.wears(Some(held)));
    assert!(
        gravel
            .mining_seconds(Some(held), GameMode::Survival)
            .is_some()
    );
}

/// Eight tenths of a nugget come out of a block on average, so 40 of them take 50 blocks and
/// 25 minutes. Nothing makes up for bad luck.
#[test]
fn copper_takes_as_long_as_planned() {
    const WANTED: usize = 40;
    let content = Fixtures::bundled();
    let pan = Fixtures::item(&content.items, "base:wooden-pan");
    let stretch = pan.pan.as_ref().expect("a pan").stretch.as_secs_f64();
    let copper = content.items.id("base:copper-nugget").expect("copper");
    let mut rng = Rng::with_seed(29);
    for what in ["sand", "gravel"] {
        let load = Fixtures::load_of(&content, what);
        let stretches = f64::from(load.stretches);
        let mut found = |item: ItemId| {
            load.wash(1., &mut rng).filter(|&it| it == item).count()
        };
        let blocks = 100_000;
        let sum: usize = (0..blocks * load.stretches as usize)
            .map(|_| found(copper))
            .sum();
        let each = sum as f64 / blocks as f64;
        assert!((each / 0.8 - 1.).abs() < 0.02, "{what}: {each}");
        // Count the stretches of many players until each of them has enough.
        let mut runs: Vec<_> = (0..10_000)
            .map(|_| {
                let mut nuggets = 0;
                let mut washed = 0_u32;
                while nuggets < WANTED {
                    nuggets += found(copper);
                    washed += 1;
                }
                f64::from(washed) / stretches
            })
            .collect();
        runs.sort_unstable_by(f64::total_cmp);
        let mean = runs.iter().sum::<f64>() / runs.len() as f64;
        let minutes = mean * stretches * stretch / 60.;
        let share = |part: usize| runs[runs.len() * part / 100];
        let [lucky, usual, unlucky] = [10, 50, 90].map(share);
        println!(
            "{what}: {each:.3} per block, {WANTED} take {mean:.1} blocks and \
             {minutes:.1} minutes, {lucky} / {usual} / {unlucky} blocks for 10, \
             50 and 90 percent of the players"
        );
        assert!((mean / 50. - 1.).abs() < 0.03, "{what}: {mean}");
        assert!((minutes / 25. - 1.).abs() < 0.03, "{what}: {minutes}");
        assert!((40. ..42.).contains(&lucky), "{lucky}");
        assert!((49. ..51.).contains(&usual), "{usual}");
        assert!((58. ..62.).contains(&unlucky), "{unlucky}");
    }
}

/// Everything comes to light by its own chance, and a world can be richer or poorer.
#[test]
fn each_find_has_its_own_chance() {
    let content = Fixtures::bundled();
    let river = [
        ("copper-nugget", 0.1),
        ("stone", 0.12),
        ("flint", 0.06),
        ("quartz-shard", 0.05),
        ("tin-nugget", 0.002),
        ("gold-nugget", 0.001),
    ];
    let bones = [("bone", 0.2), ("flax-fiber", 0.08), ("arrow", 0.04)];
    let mut rng = Rng::with_seed(4);
    for (what, finds) in
        [("sand", &river[..]), ("gravel", &river), ("bones", &bones)]
    {
        let load = Fixtures::load_of(&content, what);
        assert_eq!(load.finds.len(), finds.len());
        for riches in [0.5, 1., 2.] {
            const ROUNDS: usize = 200_000;
            let mut counts = std::collections::BTreeMap::new();
            for item in (0..ROUNDS)
                .flat_map(|_| load.wash(riches, &mut rng).collect::<Vec<_>>())
            {
                *counts.entry(item.0).or_insert(0_u32) += 1;
            }
            for &(code, chance) in finds {
                let item = content.items.id(&format!("base:{code}")).unwrap();
                assert_eq!(load.chance(item), Some(chance), "{code}");
                let expected = f64::from(chance * riches);
                let found = f64::from(counts[&item.0]) / ROUNDS as f64;
                // Four times the usual error of such a count.
                let error = 4. * (expected / ROUNDS as f64).sqrt();
                assert!((found - expected).abs() < error, "{code}: {found}");
            }
        }
    }
    // Nothing is found more often than every time.
    let load = Panful {
        stretches: 1,
        leaves: ItemId(1),
        finds: [(ItemId(2), 0.7)].into(),
    };
    for _ in 0..1000 {
        assert_eq!(load.wash(2., &mut rng).count(), 1);
    }
}

/// Pans that never come back, last for no time or bring up nonsense are refused with the field.
#[test]
fn pans_are_checked() {
    let (empty, full) = ("items/wooden-pan", "items/wooden-pan-sand");
    let tool = json!({"kind": "knife", "tier": 1, "speed": 1, "durability": 5});
    let other: Value = json!({"stretches": 1, "leaves": "bowl", "finds": {}});
    for (file, field, value, place) in [
        (empty, "max_stack", json!(2), "pan"),
        (empty, "tool", tool.clone(), "pan"),
        (empty, "panful", other, "pan"),
        (empty, "pan.seconds", json!(0), "pan.seconds"),
        (empty, "pan.seconds", json!(601), "pan.seconds"),
        (empty, "pan.satiety", json!(-1), "pan.satiety"),
        (empty, "pan.loads", json!({}), "pan.loads"),
        (empty, "pan.loads.sand", json!("bowl"), "pan.loads"),
        (
            empty,
            "pan.loads.wooden-pan",
            json!("wooden-pan-sand"),
            "pan.loads",
        ),
        (full, "model", json!(null), "model"),
        (full, "max_stack", json!(2), "panful"),
        (full, "tool", tool, "panful"),
        (full, "panful.stretches", json!(0), "panful.stretches"),
        (full, "panful.finds.stone", json!(0), "panful.finds"),
        (full, "panful.finds.stone", json!(1.5), "panful.finds"),
        (full, "panful.finds.stone", json!(-0.1), "panful.finds"),
    ] {
        let place = format!("{file}.json at {place}");
        Fixtures::refused(&[(file, field, value)], &place, "expected");
    }
    let sand = "wooden-pan-sand";
    // Both names are the same item, and nobody could tell which chance counts.
    for (file, field, twice) in [
        (empty, "pan.loads", json!({"clay": sand, "base:clay": sand})),
        (full, "panful.finds", json!({"stone": 1, "base:stone": 1})),
    ] {
        let place = format!("{file}.json at {field}");
        let reason = "names the same item twice";
        Fixtures::refused(&[(file, field, twice)], &place, reason);
    }
    // No pan at all makes the one that leaves a bowl.
    let astray = [
        (empty, "pan.loads", json!({"gravel": "wooden-pan-gravel"})),
        (full, "panful.leaves", json!("bowl")),
    ];
    let place = format!("{full}.json at panful.leaves");
    Fixtures::refused(&astray, &place, "expected an empty pan");
}

/// A server that lacks some of it neither fills a pan with that nor ever finds it. Without a
/// full pan it has none at all.
#[test]
fn pans_follow_the_items_of_the_server() {
    let local = Fixtures::bundled();
    let [blocks, items] = Fixtures::turned(&local);
    let without = |gone: &str| {
        let kept = |codes: &[String]| -> Vec<_> {
            codes.iter().filter(|it| *it != gone).cloned().collect()
        };
        local.reordered(&kept(&blocks), &kept(&items))
    };
    let content = without("base:gold-nugget").unwrap();
    let load = Fixtures::load_of(&content, "gravel");
    assert_eq!(load.finds.len(), 5);
    let copper = content.items.id("base:copper-nugget").unwrap();
    assert_eq!(load.chance(copper), Some(0.1));
    let pan = content.items.id("base:wooden-pan").unwrap();
    assert_eq!(load.leaves, pan);
    let content = without("base:sand-red").unwrap();
    let def = Fixtures::item(&content.items, "base:wooden-pan");
    let pan = def.pan.as_ref().unwrap();
    let own = Fixtures::item(&local.items, "base:wooden-pan");
    let own = own.pan.as_ref().unwrap();
    assert_eq!(pan.loads.len() + 1, own.loads.len());
    let gravel = content.items.id("base:gravel").unwrap();
    let full = content.items.id("base:wooden-pan-gravel");
    assert_eq!(pan.filled(gravel), full);
    without("base:wooden-pan-sand").unwrap_err();
}

/// A save that somebody has edited can hold a pan with nothing left in it.
#[test]
fn a_saved_pan_without_a_stretch_is_empty() {
    let content = Fixtures::bundled();
    let id = |code: &str| content.items.id(code).unwrap();
    let full = ItemStack::fresh(id("base:wooden-pan-gravel"), 1, &content);
    let full = full.unwrap();
    for (left, code, durability) in [
        (3, "base:wooden-pan-gravel", Some(3)),
        (0, "base:wooden-pan", None),
    ] {
        let mut stack = full;
        stack.durability = Some(left);
        let saved = SavedStack::from((stack, &content));
        let stack = saved.resolve(&content).unwrap();
        assert_eq!((stack.item, stack.durability), (id(code), durability));
    }
}
