//! Pots over a fire: filling, cooking, serving and eating, and everything that is refused.
use bevy::prelude::*;
use voxelith_climate::CalendarConfig;
use voxelith_core::{
    BlockPos, ChestSlots, ClickButton, DamageCause, Feat, FireState,
    FoodCategory, FoodDef,
    HeldSlot::{self, Hotbar, Offhand},
    InventoryAction, ItemStack, Meal, PitTop, Pot, SlotRef,
};
use voxelith_protocol::{
    FirePit, Hold, HoldUse, InventoryRequest, InventorySnapshot, PlayerPose,
};
use voxelith_server::WorldClock;

use super::harness::{Harness, TestWorld};

impl Harness {
    /// Shift-click the first hotbar slot into the open pot.
    const FILL: InventoryAction = InventoryAction::Click {
        slot: SlotRef::Hotbar(0),
        button: ClickButton::Left,
        shift: true,
    };

    /// Take a whole slot of the open pot with the cursor.
    const GRAB: InventoryAction = InventoryAction::Click {
        slot: SlotRef::Chest(0),
        button: ClickButton::Left,
        shift: false,
    };

    /// Put a pot over the fuel of a pit, whatever stood there before.
    pub(super) fn cook(&mut self, pos: BlockPos, fuel_hours: f32, pot: Pot) {
        let top = Some(PitTop::Pot(pot));
        self.set_pit(
            pos,
            FireState::Pit {
                ash: 0.,
                fuel_hours,
                top,
            },
        );
    }

    /// Fill the slots of a pot in order, where an empty name leaves one free.
    fn raw(&self, slots: [(&str, u16); 4], cooked_hours: f64) -> Pot {
        let stack = |(code, count): (&str, u16)| {
            (count > 0).then(|| self.stack(&format!("base:{code}"), count))
        };
        Pot::Raw {
            slots: slots.map(stack),
            cooked_hours: Some(cooked_hours),
        }
    }

    /// Make a stew of carrots and boletes with some portions.
    pub(super) fn stew(&self, count: u16) -> ItemStack {
        let Pot::Raw { slots, .. } = self
            .raw([("carrot", count), ("bolete", count), ("", 0), ("", 0)], 0.)
        else {
            unreachable!()
        };
        self.content.meals.mix(&slots, &self.content).expect("stew")
    }

    /// Look at what stands over the fuel of a pit.
    fn top(&self, pos: BlockPos) -> Option<PitTop> {
        self.layer(pos).fires.get(&pos.local())?.top().copied()
    }

    /// Look into the pot.
    pub(super) fn kettle(&self, pos: BlockPos) -> Pot {
        match self.top(pos) {
            Some(PitTop::Pot(pot)) => pot,
            other => unreachable!("no pot but {other:?} at {pos:?}"),
        }
    }

    /// Send a click from the screen of the pot.
    fn at_pot(
        &mut self,
        client: usize,
        seq: u32,
        chest: Option<BlockPos>,
        action: InventoryAction,
    ) {
        self.send(client, InventoryRequest { seq, action, chest });
    }

    /// Read the slots that the newest snapshot shows, and how many of them are open.
    fn seen(&self, client: usize) -> Option<(ChestSlots, Option<u8>)> {
        let last = self.received::<InventorySnapshot>(client).last();
        let view = last.expect("inventory snapshot").chest;
        view.map(|view| (view.slots, view.pot))
    }

    /// Name what is in some portions of a stew.
    pub(super) fn meal(&self, portions: u8) -> Option<Meal> {
        let meal = self.stew(1).meal;
        meal.map(|meal| Meal { portions, ..meal })
    }

    /// Bite into the first stack of the hotbar for as long as one piece takes.
    pub(super) fn dine(&mut self) {
        let hold = Hold {
            slot: Hotbar(0),
            target: None,
        };
        self.send(0, HoldUse::Start(hold));
        self.pump(1 + Self::ticks(FoodDef::BITE_DURATION));
        self.send(0, HoldUse::Release);
        self.pump(2);
    }

    /// Stand two players at a cold pit with a pot over it.
    fn shared_pot(pot: impl FnOnce(&Self) -> Pot) -> (Self, BlockPos) {
        let mut h = Self::playing(2);
        let pos = BlockPos(Self::target(h.spawn).0 + IVec3::X * 2);
        h.stamp(BlockPos(pos.0 - IVec3::Y), h.id("base:planks"));
        h.stamp(pos, h.id("base:fire-pit"));
        let pot = pot(&h);
        h.cook(pos, 1., pot);
        (h, pos)
    }

    /// Count the pieces of an item in the bags of all players and in the pot.
    fn everywhere(&mut self, pos: BlockPos, code: &str) -> u16 {
        let item = self.item(code);
        let mut stacks: Vec<_> = match self.top(pos) {
            Some(PitTop::Pot(Pot::Raw { slots, .. })) => slots.to_vec(),
            Some(PitTop::Pot(Pot::Meal(meal))) => vec![Some(meal)],
            _ => Vec::new(),
        };
        stacks.extend(self.drops().iter().map(|drop| Some(drop.stack)));
        for client in 0..self.clients.len() {
            let inventory = self.player(client).inventory.clone();
            stacks.extend(inventory.hotbar);
            stacks.extend(inventory.backpack);
            stacks.extend([inventory.cursor, inventory.offhand]);
        }
        let found = stacks.into_iter().flatten();
        found.filter(|s| s.item == item).map(|s| s.count).sum()
    }
}

/// A pot of sea water boils dry, and one click takes the salt and the empty pot off the fire.
#[test]
fn a_dry_pot_comes_off_with_its_salt() {
    let (mut h, pos) = Harness::pit_scene(true, 5., false);
    h.cook(pos, 5., Pot::Brine { cooked_hours: 0.99 });
    h.pump_until(|h| matches!(h.kettle(pos), Pot::Dry(_)), 200);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.top(pos), None);
    assert_eq!(h.owned(0, "base:salt"), 2);
    assert_eq!(h.owned(0, "base:cooking-pot"), 1);
    assert!(h.deeds().items.contains("base:salt") && h.reached("salt"));
}

/// Beets boil down to sugar, which only an empty hand takes out.
#[test]
fn boiled_sugar_counts_for_the_handbook() {
    let (mut h, pos) = Harness::pit_scene(true, 5., false);
    let beets = h.raw([("beet", 2), ("", 0), ("", 0), ("", 0)], 1.09);
    h.cook(pos, 5., beets);
    h.pump_until(|h| matches!(h.kettle(pos), Pot::Dry(_)), 200);
    // No vessel takes it, so nobody misses the goal by using one.
    for vessel in ["base:bowl", "base:crock"] {
        h.in_hand(0, vessel, 1);
        h.interact(0, pos, Hotbar(0));
        h.pump(2);
        assert!(matches!(h.kettle(pos), Pot::Dry(_)), "{vessel}");
    }
    assert!(!h.reached("sugar"));
    h.player(0).inventory.hotbar[0] = None;
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.top(pos), None);
    assert_eq!(h.owned(0, "base:sugar"), 2);
    assert_eq!(h.owned(0, "base:cooking-pot"), 1);
    assert!(h.deeds().items.contains("base:sugar") && h.reached("sugar"));
}

/// The way from a pot of water to an empty bowl, with nothing lost and nothing gained.
#[test]
fn a_pot_cooks_two_portions() {
    let (mut h, pos) = Harness::pit_scene(true, 5., false);
    h.in_hand(0, "base:cooking-pot-water", 1);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.kettle(pos), Pot::WATER);
    assert_eq!(h.player(0).inventory.hotbar[0], None);

    // An empty pot of water shows its four slots.
    h.at_pot(0, 1, None, InventoryAction::OpenChest(pos));
    h.in_hand(0, "base:carrot", 2);
    h.at_pot(0, 2, Some(pos), Harness::FILL);
    h.pump(2);
    h.in_hand(0, "base:grain", 2);
    h.at_pot(0, 3, Some(pos), Harness::FILL);
    h.pump(2);
    assert_eq!(h.player(0).inventory.hotbar[0], None);
    let (slots, open) = h.seen(0).expect("open pot");
    assert_eq!(open, Some(4));
    let filled = [
        Some(h.stack("base:carrot", 2)),
        Some(h.stack("base:grain", 2)),
    ];
    assert_eq!(slots.0[..2], filled);
    assert!(slots.0[2..].iter().all(Option::is_none));

    // Skip most of the hour, but let the server finish it.
    let mut slots = [None; 4];
    slots[..2].copy_from_slice(&filled);
    h.cook(
        pos,
        5.,
        Pot::Raw {
            slots,
            cooked_hours: Some(1.09),
        },
    );
    let meal = h.content.meals.mix(&slots, &h.content).unwrap();
    assert_eq!((meal.item, meal.count), (h.item("base:meal-soup"), 2));
    h.pump(60);
    assert_eq!(h.kettle(pos), Pot::Meal(meal));
    // Whoever looks on sees the slots vanish, and cannot reach them any more.
    assert_eq!(h.seen(0).expect("open pot"), (default(), Some(0)));
    let carrots = h.in_hand(0, "base:carrot", 2);
    h.at_pot(0, 4, Some(pos), Harness::FILL);
    h.at_pot(0, 5, Some(pos), Harness::GRAB);
    h.pump(2);
    assert_eq!(h.kettle(pos), Pot::Meal(meal));
    let inventory = h.player(0).inventory.clone();
    assert_eq!(
        (inventory.hotbar[0], inventory.cursor),
        (Some(carrots), None)
    );

    // One bowl for each portion. The pot stays until the last one is out.
    h.player(0).inventory.hotbar[0] = None;
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.kettle(pos), Pot::Meal(meal), "the pot still holds a meal");
    h.in_hand(0, "base:bowl", 3);
    for left in [1, 0] {
        h.interact(0, pos, Hotbar(0));
        h.pump(2);
        let expected = match left {
            0 => Pot::Empty,
            count => Pot::Meal(ItemStack { count, ..meal }),
        };
        assert_eq!(h.kettle(pos), expected);
    }
    let bowls = h.player(0).inventory.hotbar[0].unwrap();
    assert_eq!((bowls.item, bowls.count), (h.item("base:bowl"), 1));
    assert_eq!(h.everywhere(pos, "base:meal-soup"), 2);
    // Another bowl finds nothing left.
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.player(0).inventory.hotbar[0], Some(bowls));

    h.player(0).inventory.hotbar[0] = None;
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.top(pos), None);
    let pot = h.player(0).inventory.hotbar[0].unwrap();
    assert_eq!((pot.item, pot.count), (h.item("base:cooking-pot"), 1));
    // Without a pot there is nothing to look into.
    assert_eq!(h.seen(0), None);
    assert!(h.drops().is_empty());
}

/// Fuel and fire reach the pit below a pot, and only the first change of a minute goes out.
#[test]
fn a_pot_leaves_the_fire_in_reach() {
    let (mut h, pos) = Harness::pit_scene(true, 1., false);
    let raw = h.raw([("carrot", 1), ("bolete", 1), ("", 0), ("", 0)], 0.5);
    h.cook(pos, 1., raw);
    h.in_hand(0, "base:planks", 1);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    let Some(FireState::Pit { fuel_hours, .. }) =
        h.layer(pos).fires.get(&pos.local())
    else {
        unreachable!()
    };
    assert!(*fuel_hours > 1.5, "{fuel_hours}");
    let client = h.clients[0].world_mut();
    let shown = client.query::<&FirePit>().single(client).unwrap();
    let Some(PitTop::Pot(Pot::Raw {
        cooked_hours: Some(cooked),
        ..
    })) = shown.top
    else {
        unreachable!("no raw pot in {shown:?}")
    };
    assert_eq!((cooked * 60.).round(), 30.);
}

/// A cold pot waits where it is, and any change to the ingredients starts over.
#[test]
fn only_the_same_pot_goes_on_cooking() {
    let (mut h, pos) = Harness::pit_scene(false, 5., false);
    let raw = h.raw([("carrot", 1), ("bolete", 1), ("", 0), ("", 0)], 0.7);
    h.cook(pos, 5., raw);
    h.pump(120);
    assert_eq!(h.kettle(pos), raw);
    h.at_pot(0, 1, None, InventoryAction::OpenChest(pos));
    h.pump(2);
    assert_eq!(h.kettle(pos), raw, "a look into the pot changes nothing");
    h.at_pot(0, 2, Some(pos), Harness::GRAB);
    h.pump(2);
    let Pot::Raw {
        slots,
        cooked_hours,
    } = h.kettle(pos)
    else {
        unreachable!()
    };
    assert_eq!((slots[0], cooked_hours), (None, None));
    // Nobody can put more than six into a slot, or anything that does not cook.
    h.player(0).inventory.cursor = None;
    h.in_hand(0, "base:carrot", 9);
    h.at_pot(0, 3, Some(pos), Harness::FILL);
    h.pump(2);
    assert_eq!(h.everywhere(pos, "base:carrot"), 9);
    let Pot::Raw { slots, .. } = h.kettle(pos) else {
        unreachable!()
    };
    assert!(slots.iter().flatten().all(|stack| stack.count <= 6));
    let before = h.kettle(pos);
    let roasted = h.in_hand(0, "base:roasted-bolete", 1);
    h.at_pot(0, 4, Some(pos), Harness::FILL);
    h.pump(2);
    assert_eq!(h.kettle(pos), before);
    assert_eq!(h.player(0).inventory.hotbar[0], Some(roasted));
}

/// Two players at one pot get every piece exactly once, whatever they do in one tick.
#[test]
fn two_players_share_one_pot() {
    // Both reach for the same slot.
    let (mut h, pos) = Harness::shared_pot(|h| {
        h.raw([("carrot", 5), ("bolete", 5), ("", 0), ("", 0)], 0.)
    });
    for client in 0..2 {
        h.at_pot(client, 1, None, InventoryAction::OpenChest(pos));
        h.at_pot(client, 2, Some(pos), Harness::GRAB);
    }
    h.pump(3);
    assert_eq!(h.everywhere(pos, "base:carrot"), 5);
    let held = [0, 1].map(|client| h.player(client).inventory.cursor);
    assert_eq!(held.iter().flatten().count(), 1, "{held:?}");
    // The one who came too late sees the same slots as the other.
    assert_eq!(h.seen(0), h.seen(1));

    // One of them takes the pot away, and the other one's screen closes.
    for client in 0..2 {
        h.player(client).inventory.cursor = None;
        h.interact(client, pos, Hotbar(0));
    }
    h.pump(3);
    assert_eq!(h.top(pos), None);
    assert_eq!(h.everywhere(pos, "base:cooking-pot-water"), 1);
    assert_eq!(h.everywhere(pos, "base:bolete"), 5);
    assert_eq!([h.seen(0), h.seen(1)], [None, None]);

    // One portion fills one bowl.
    let (mut h, pos) = Harness::shared_pot(|h| Pot::Meal(h.stew(1)));
    for client in 0..2 {
        h.in_hand(client, "base:bowl", 1);
        h.interact(client, pos, Hotbar(0));
    }
    h.pump(3);
    assert_eq!(h.kettle(pos), Pot::Empty);
    assert_eq!(h.everywhere(pos, "base:meal-stew"), 1);
    assert_eq!(h.everywhere(pos, "base:bowl"), 1);

    // Two pots do not fit over one fire.
    let (mut h, pos) = Harness::shared_pot(|_| Pot::WATER);
    h.set_pit(
        pos,
        FireState::Pit {
            ash: 0.,
            fuel_hours: 1.,
            top: None,
        },
    );
    for client in 0..2 {
        h.in_hand(client, "base:cooking-pot-water", 1);
        h.interact(client, pos, Hotbar(0));
    }
    h.pump(3);
    assert_eq!(h.kettle(pos), Pot::WATER);
    assert_eq!(h.everywhere(pos, "base:cooking-pot-water"), 1);
}

/// The server never trusts a click on a pit: nothing moves, and nothing is lost.
#[test]
fn clicks_on_a_pit_are_checked() {
    /// What makes a click impossible, if it is not the stack in the hand.
    #[derive(Clone, Copy, PartialEq)]
    enum Trouble {
        None,
        Far,
        Dead,
        /// The hand holds something else than the click says.
        Stale,
    }
    let empty = |_: &Harness| None;
    let water = |_: &Harness| Some(PitTop::Pot(Pot::WATER));
    let meal = |h: &Harness| Some(PitTop::Pot(Pot::Meal(h.stew(2))));
    let rack = |h: &Harness| h.raw_pit(1.).top().copied();
    type Top = fn(&Harness) -> Option<PitTop>;
    for (name, top, hand, trouble) in [
        ("put", empty as Top, "cooking-pot-water", Trouble::Far),
        ("put", empty, "cooking-pot-water", Trouble::Dead),
        ("put", empty, "cooking-pot-water", Trouble::Stale),
        ("put a dry pot", empty, "cooking-pot", Trouble::None),
        ("put over food", rack, "cooking-pot-water", Trouble::None),
        (
            "put a second pot",
            water,
            "cooking-pot-water",
            Trouble::None,
        ),
        ("roast in a pot", water, "bolete", Trouble::None),
        ("take", water, "", Trouble::Far),
        ("take", water, "", Trouble::Dead),
        ("take a full pot", meal, "", Trouble::None),
        ("serve", meal, "bowl", Trouble::Far),
        ("serve", meal, "bowl", Trouble::Dead),
        ("serve", meal, "bowl", Trouble::Stale),
        ("serve without a bowl", meal, "stick", Trouble::None),
        ("serve water", water, "bowl", Trouble::None),
    ] {
        let (mut h, pos) = Harness::pit_scene(false, 1., false);
        let top = top(&h);
        h.set_pit(
            pos,
            FireState::Pit {
                ash: 0.,
                fuel_hours: 1.,
                top,
            },
        );
        if !hand.is_empty() {
            h.in_hand(0, &format!("base:{hand}"), 1);
        }
        h.interact(0, pos, Hotbar(0));
        match trouble {
            Trouble::None => {},
            Trouble::Far => h.move_player(h.spawn + bevy::math::DVec3::Y * 12.),
            Trouble::Dead => h.survival().vitals.dead = Some(DamageCause::Fall),
            Trouble::Stale => {
                h.in_hand(0, "base:stone", 1);
            },
        }
        let before = h.player(0).inventory.clone();
        h.pump(3);
        assert_eq!(h.top(pos), top, "{name}");
        if trouble != Trouble::Dead {
            assert_eq!(h.player(0).inventory, before, "{name}");
            assert!(h.drops().is_empty(), "{name}");
        }
    }
}

/// The slots of a pot are as well guarded as those of a chest.
#[test]
fn pot_slots_are_checked() {
    for case in ["unopened", "far", "dead", "gone"] {
        let (mut h, pos) = Harness::pit_scene(false, 1., false);
        let raw = h.raw([("carrot", 3), ("", 0), ("", 0), ("", 0)], 0.);
        h.cook(pos, 1., raw);
        if case != "unopened" {
            h.at_pot(0, 1, None, InventoryAction::OpenChest(pos));
            h.pump(2);
            assert!(h.seen(0).is_some());
        }
        h.at_pot(0, 2, Some(pos), Harness::GRAB);
        match case {
            "far" => {
                let world = h.server.world_mut();
                let mut pose = world.query::<&mut PlayerPose>();
                pose.single_mut(world).unwrap().position.y += 12.;
            },
            "dead" => h.survival().vitals.dead = Some(DamageCause::Fall),
            "gone" => h.set_pit(
                pos,
                FireState::Pit {
                    ash: 0.,
                    fuel_hours: 1.,
                    top: None,
                },
            ),
            _ => {},
        }
        h.pump(3);
        assert_eq!(h.player(0).inventory.cursor, None, "{case}");
        if case != "gone" {
            assert_eq!(h.kettle(pos), raw, "{case}");
        }
        assert_eq!(h.seen(0), None, "{case}");
    }
}

/// Breaking the pit gives back the pot and what is still raw, but no meal without a bowl.
#[test]
fn a_broken_pit_drops_its_pot() {
    for cooked in [false, true] {
        let (mut h, pos) = Harness::pit_scene(true, 5., false);
        let pot = if cooked {
            Pot::Meal(h.stew(3))
        } else {
            h.raw([("carrot", 2), ("bolete", 2), ("", 0), ("grain", 2)], 0.3)
        };
        h.cook(pos, 5., pot);
        h.break_down(pos);
        let mut spilled = h.spilled();
        spilled.sort_unstable();
        let expected: &[_] = if cooked {
            &[("base:cooking-pot", 1), ("base:fire-pit", 1)]
        } else {
            &[
                ("base:bolete", 2),
                ("base:carrot", 2),
                ("base:cooking-pot-water", 1),
                ("base:fire-pit", 1),
                ("base:grain", 2),
            ]
        };
        assert_eq!(spilled, expected);
    }
}

/// A pot that is not really there takes no water out of the lake.
#[test]
fn an_empty_stack_fills_no_pot() {
    let mut h = Harness::shaft();
    let pos = h.plot();
    h.stamp(pos, h.id("base:water-fresh"));
    let nothing = ItemStack {
        count: 0,
        ..h.stack("base:cooking-pot", 1)
    };
    h.player(0).inventory.hotbar[0] = Some(nothing);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.player(0).inventory.hotbar[0], Some(nothing));
    assert_eq!(h.everywhere(pos, "base:cooking-pot-water"), 0);
}

/// With full bags the ingredients land at the feet, and none of them is lost.
#[test]
fn a_pot_taken_with_full_bags_spills() {
    let (mut h, pos) = Harness::pit_scene(false, 1., false);
    let raw = h.raw([("carrot", 6), ("bolete", 6), ("", 0), ("", 0)], 0.);
    h.cook(pos, 1., raw);
    let stone = Some(h.stack("base:stone", 64));
    h.player(0).inventory.hotbar.fill(stone);
    h.player(0).inventory.backpack.fill(stone);
    h.player(0).inventory.hotbar[0] = None;
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.top(pos), None);
    for (code, count) in [
        ("base:cooking-pot-water", 1),
        ("base:carrot", 6),
        ("base:bolete", 6),
    ] {
        assert_eq!(h.everywhere(pos, code), count, "{code}");
    }
    assert_eq!(h.drops().len(), 2);
}

/// A meal feeds in all its groups, leaves the bowl and counts for the handbook.
#[test]
fn a_meal_leaves_its_bowl() {
    let mut h = Harness::playing(1);
    h.survival().vitals.satiety = 0.;
    // The grain counts for a second group, and leaves room below the limit of the first.
    let raw = [("carrot", 1), ("grain", 1), ("", 0), ("", 0)];
    let Pot::Raw { slots, .. } = h.raw(raw, 0.) else {
        unreachable!()
    };
    let stew = h.content.meals.mix(&slots, &h.content).expect("soup");
    h.player(0).inventory.hotbar[0] = Some(stew);
    h.dine();
    let bowl = h.player(0).inventory.hotbar[0].expect("the bowl");
    assert_eq!((bowl.item, bowl.count), (h.item("base:bowl"), 1));
    let vitals = h.survival().vitals.clone();
    let food = stew.nourishment(&h.content).unwrap();
    // Nothing went down again since the last bite.
    assert_eq!(vitals.satiety.to_bits(), food.total().to_bits());
    for (group, satiety) in
        [(FoodCategory::Vegetable, 150.), (FoodCategory::Grain, 120.)]
    {
        let level = vitals.nutrition.get(group);
        assert!((level - satiety * 0.4).abs() < 1e-3, "{group:?} {level}");
    }
    assert!(vitals.sated_hours > 0.);
    assert!(h.deeds().feats.contains(&Feat::Meal));

    // Without room the bowl falls down, while the rest of the meal stays in the hand.
    let stone = Some(h.stack("base:stone", 64));
    h.player(0).inventory.hotbar.fill(stone);
    h.player(0).inventory.backpack.fill(stone);
    h.player(0).inventory.hotbar[0] = Some(h.stew(2));
    h.dine();
    let rest = Some(h.stew(1));
    assert_eq!(h.player(0).inventory.hotbar[0], rest);
    assert_eq!(h.spilled(), [("base:bowl", 1)]);
}

/// A plain bite counts for its group, but is no meal.
#[test]
fn fruit_is_no_meal() {
    let mut h = Harness::playing(1);
    h.survival().vitals.satiety = 500.;
    h.in_hand(0, "base:blueberry", 1);
    h.dine();
    assert_eq!(h.player(0).inventory.hotbar[0], None);
    let vitals = h.survival().vitals.clone();
    assert!(vitals.nutrition.get(FoodCategory::Fruit) > 39.);
    assert_eq!(vitals.sated_hours, 0.);
    assert!(!h.deeds().feats.contains(&Feat::Meal));
}

/// Grain only becomes food in a pot, whatever a client asks for.
#[test]
fn grain_cannot_be_eaten() {
    let mut h = Harness::playing(1);
    h.survival().vitals.satiety = 100.;
    for code in ["base:grain", "base:flax-seeds"] {
        let stack = h.in_hand(0, code, 2);
        h.dine();
        assert_eq!(h.player(0).inventory.hotbar[0], Some(stack), "{code}");
        assert!(h.survival().vitals.satiety <= 100., "{code}");
    }
    let hold = Hold {
        slot: Offhand,
        target: None,
    };
    let grain = Some(h.stack("base:grain", 1));
    h.player(0).inventory.offhand = grain;
    h.send(0, HoldUse::Start(hold));
    h.pump(2 * Harness::ticks(FoodDef::BITE_DURATION));
    assert_eq!(
        h.player(0).inventory.held(HeldSlot::Offhand),
        grain.as_ref()
    );
}

/// Good food survives death, and a new life begins with all the health it is worth.
#[test]
fn nutrition_survives_death_and_a_restart() {
    let mut h = Harness::playing(1);
    h.survival().vitals.nutrition.0 = [90., 85., 0., 0., 0.];
    h.pump(2);
    let mut h = h.restart();
    let vitals = h.survival().vitals.clone();
    assert!(vitals.nutrition.0[0] > 89.9, "{vitals:?}");
    assert!((vitals.max_health() - 20.).abs() < 1e-3);
    let reborn = vitals.respawned();
    assert_eq!(reborn.nutrition, vitals.nutrition);
    assert_eq!(reborn.health, 20.);
}

/// A pot cooks on while nobody is there, then its meal ages, and the file keeps all of it.
#[test]
fn a_pot_cooks_offline() {
    let start = CalendarConfig::default().new_world().total_hours;
    for (lit, fuel, hours) in [
        (true, 5., 0.5),
        (true, 5., 3.),
        (true, 0.4, 3.),
        (false, 5., 3.),
    ] {
        let h = Harness::connected(1);
        let pos = h.plot();
        let pot = h.raw([("carrot", 1), ("bolete", 1), ("", 0), ("", 0)], 0.25);
        let fire = FireState::Pit {
            ash: 0.,
            fuel_hours: fuel,
            top: Some(PitTop::Pot(pot)),
        };
        h.seed_cell(BlockPos(pos.0 - IVec3::Y), "base:planks", None, start);
        let code = if lit {
            "base:fire-pit-lit"
        } else {
            "base:fire-pit"
        };
        h.seed_cell(pos, code, Some(fire), start);
        h.seed_cell(BlockPos(pos.0 + IVec3::Y * 3), "base:planks", None, start);
        let h = h.reopen_at(start + hours);
        let fuel = f64::from(fuel);
        let cooked = 0.25 + if lit { fuel.min(hours) } else { 0. };
        match h.kettle(pos) {
            Pot::Raw {
                slots,
                cooked_hours,
            } => {
                assert!(cooked < 1., "{lit} {fuel} {hours}");
                let done = cooked_hours.expect("a stew");
                assert!((done - cooked).abs() < 0.05, "{done}");
                assert_eq!(slots.iter().flatten().count(), 2);
            },
            Pot::Meal(meal) => {
                assert!(cooked >= 1., "{lit} {fuel} {hours}");
                assert_eq!(meal.meal, h.stew(1).meal);
                assert!(meal.spoil > h.stew(1).spoil, "{:?}", meal.spoil);
            },
            pot => unreachable!("{pot:?}"),
        }
    }
}

/// Time away from a fire ends like time next to it. The raw food goes bad until its meal is
/// done, and stops the cooking if it does not last that long.
#[test]
fn absence_equals_presence() {
    const START: f64 = 1518.5;
    let none = ("", 0);
    // Minutes that the first ingredient has left, and what the pot is at the end.
    for (left, portions, hours) in [
        (1, 1, 1.25),
        (2000, 1, 1.25),
        (2000, 1, 2.75),
        (2000, 6, 1.25),
    ] {
        let end = |present: bool| {
            let mut save = TestWorld::new();
            let rules = save.0.creation.as_mut().expect("new world");
            rules.calendar.minutes_per_day = 10.;
            let h = Harness::open(save, 1);
            let pos = h.plot();
            let slots =
                [("carrot", portions), ("carrot", portions), none, none];
            let mut pot = h.raw(slots, 0.);
            if let Pot::Raw { slots, .. } = &mut pot {
                let rots = (120 + 48) * 60;
                slots[0].as_mut().expect("carrot").spoil = Some(rots - left);
            }
            let fire = FireState::Pit {
                ash: 0.,
                fuel_hours: 5.,
                top: Some(PitTop::Pot(pot)),
            };
            let [below, above] =
                [-1, 3].map(|y| BlockPos(pos.0 + IVec3::Y * y));
            for (at, code, fire) in [
                (below, "base:planks", None),
                (above, "base:planks", None),
                (pos, "base:fire-pit-lit", Some(fire)),
            ] {
                h.seed_cell(at, code, fire, START);
            }
            let clock = |h: &Harness| {
                h.server.world().resource::<WorldClock>().time().total_hours
            };
            let mut h = h.reopen_at(START + if present { 0. } else { hours });
            while clock(&h) < START + hours {
                h.pump(1);
            }
            // Joining takes a moment as well.
            (h.kettle(pos), clock(&h) - START)
        };
        let case = format!("{left} minutes, {portions} portions, {hours} h");
        // Everything in the pot, and for how long it cooked.
        let parts = |pot: Pot| match pot {
            Pot::Raw {
                slots,
                cooked_hours,
            } => (slots, cooked_hours.unwrap_or_default()),
            Pot::Meal(meal) => ([Some(meal), None, None, None], 9.),
            _ => ([None; Pot::SLOTS], 9.),
        };
        let [here, away] = [true, false].map(|present| {
            let (pot, passed) = end(present);
            let (slots, cooked) = parts(pot);
            let expected = match (left, portions) {
                (1, _) => 0.,
                (_, 6) => passed,
                _ => 9.,
            };
            let lag = (cooked - expected).abs();
            assert!(lag < 0.005, "{case}, {present}: {cooked} {expected}");
            slots
        });
        for (here, away) in here.into_iter().zip(away) {
            // The first tick after an hour measures its own temperature.
            let age = |stack: Option<ItemStack>| {
                f64::from(stack.and_then(|it| it.spoil).unwrap_or_default())
            };
            assert!((age(here) - age(away)).abs() <= 4., "{case}");
            let kind = |stack: Option<ItemStack>| {
                stack.map(|it| ItemStack { spoil: None, ..it })
            };
            assert_eq!(kind(here), kind(away), "{case}");
        }
    }
}

/// A forgotten meal leaves an empty pot, and an old one in the bag an empty bowl.
#[test]
fn spoilt_meals_leave_their_vessels() {
    let (mut h, pos) = Harness::pit_scene(false, 1., false);
    let mut old = h.stew(2);
    old.spoil = Some((72 + 48) * 60 - 1);
    h.cook(pos, 1., Pot::Meal(old));
    h.player(0).inventory.hotbar[0] = Some(old);
    h.at_pot(0, 1, None, InventoryAction::OpenChest(pos));
    h.pump(2);
    let clock = h.server.world().resource::<WorldClock>().time();
    h.jump_to(clock.total_hours.floor() + 1.);
    h.pump_until(|h| h.kettle(pos) == Pot::Empty, 60);
    let bowls = h.player(0).inventory.hotbar[0].expect("bowls");
    assert_eq!((bowls.item, bowls.count), (h.item("base:bowl"), 2));
    assert_eq!(bowls.meal, None);
}

/// A meal of things that a pack no longer cooks is worth nothing, but still can be eaten.
#[test]
fn meals_of_lost_ingredients_only_leave_a_bowl() {
    let mut h = Harness::playing(1);
    let mut strange = h.stew(1);
    // Nobody knows this ingredient any more, so it nourishes nobody.
    strange.meal = Some(Meal {
        items: [Some(h.item("base:stone")), None, None, None],
        portions: 1,
    });
    h.survival().vitals.satiety = 10.;
    h.player(0).inventory.hotbar[0] = Some(strange);
    h.dine();
    assert!(h.survival().vitals.satiety <= 10.);
    let bowl = h.player(0).inventory.hotbar[0].expect("the bowl");
    assert_eq!(bowl.item, h.item("base:bowl"));
}
