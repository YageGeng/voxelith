//! Wash sand and gravel in a pond, and be disturbed in every way.
use std::fs;

use bevy::{math::DVec3, prelude::*};
use serde_json::{Value, json};
use voxelith_core::{
    Abundance, BlockPos, DamageCause, Feat, GameMode, HeldSlot,
    HeldSlot::Hotbar, InventoryAction, SlotRef,
};
use voxelith_protocol::{
    Hold, HoldUse, Noise, Pause, PlayerMove, Posture, WorkStopped,
};
use voxelith_server::ServerConfig;

use super::harness::{Harness, TestWorld};

/// The ticks of one stretch.
const STRETCH: usize = 75;
/// A press takes this long to get through, and the work begins in the second of these ticks.
const SENT: usize = 2;

impl TestWorld {
    /// Let every stretch in gravel bring up exactly these things.
    fn with_finds(finds: &Value) -> Self {
        let save = Self::with_private_content();
        let path = save
            .0
            .content_root
            .join("base/items/wooden-pan-gravel.json");
        let text = fs::read(&path).expect("the pan");
        let mut pan: Value = serde_json::from_slice(&text).expect("json");
        let place = pan.pointer_mut("/panful/finds").expect("its finds");
        *place = finds.clone();
        fs::write(path, pan.to_string()).expect("the pan");
        save
    }
}

impl Harness {
    /// Put the first player into the middle of a pond of this depth, with a pan in the main
    /// hand and gravel in the other one.
    fn wading(save: TestWorld, depth: i32, gravel: u16) -> Self {
        let mut h = Self::flood(save, 16, depth, 1);
        let bed = h.corner() + IVec3::new(6, 1 - depth, 6);
        let at = bed.as_dvec3() + DVec3::new(0.5, 0., 0.5);
        h.face(0, at, 0.);
        h.in_hand(0, "base:wooden-pan", 1);
        h.player(0).inventory.offhand = Some(h.stack("base:gravel", gravel));
        h
    }

    /// Press the button with this hand.
    fn wash(&mut self, slot: HeldSlot) {
        self.send(
            0,
            HoldUse::Start(Hold {
                slot,
                target: None,
                press: 1,
            }),
        );
        self.pump(SENT);
    }

    /// Read what the main hand holds, with the stretches that are left in it.
    fn pan(&mut self) -> (String, Option<u16>) {
        let held = self.player(0).inventory.hotbar[0].expect("a pan");
        let def = self.content.items.def(held.item).expect("an item");
        let code = def.code.trim_start_matches("base:").to_owned();
        (code, held.durability)
    }

    /// Count the gravel in the other hand.
    fn gravel(&mut self) -> u16 {
        self.player(0).inventory.offhand.map_or(0, |it| it.count)
    }

    /// Count how often the server has ended the work.
    fn ends(&self) -> usize {
        let news = self.received::<WorkStopped>(0).iter();
        news.filter(|it| it.press == 1 && !it.crowded).count()
    }
}

/// One press washes one block after the other, each of them for exactly thirty seconds, until
/// nothing is left. Everything that comes to light is in the bags.
#[test]
fn one_press_washes_all_of_it() {
    let sure = json!({"copper-nugget": 1, "quartz-shard": 1});
    let mut h = Harness::wading(TestWorld::with_finds(&sure), 1, 2);
    h.player(0).inventory.backpack[4] = Some(h.stack("base:gravel", 1));
    h.survival().vitals.satiety = 1000.;
    let copper = "base:copper-nugget";
    assert!(!h.praise().contains(&Feat::Pan));
    h.wash(Hotbar(0));
    assert_eq!(
        (h.pan(), h.gravel()),
        (("wooden-pan-gravel".into(), Some(8)), 1)
    );
    // The first tick of the work has passed already.
    h.pump(STRETCH - 2);
    assert_eq!((h.pan().1, h.owned(0, copper)), (Some(8), 0));
    h.pump(1);
    assert_eq!((h.pan().1, h.owned(0, copper)), (Some(7), 1));
    h.pump(2);
    assert!(h.praise().contains(&Feat::Pan));
    h.pump(STRETCH * 7 - 3);
    assert_eq!((h.pan().1, h.gravel()), (Some(1), 1));
    h.pump(1);
    // The next block is in the pan at once.
    assert_eq!((h.pan().1, h.gravel()), (Some(8), 0));
    assert_eq!(h.owned(0, copper), 8);
    h.pump(STRETCH * 16 - 1);
    assert_eq!((h.pan().1, h.ends()), (Some(1), 0));
    h.pump(1);
    assert_eq!(h.pan(), ("wooden-pan".into(), None));
    assert_eq!(h.owned(0, copper), 24);
    assert_eq!(h.owned(0, "base:quartz-shard"), 24);
    assert_eq!(h.owned(0, "base:gravel"), 0);
    // Nothing goes on, and the client hears of it.
    h.pump(STRETCH * 2);
    assert_eq!((h.owned(0, copper), h.ends()), (24, 1));
    assert_eq!(h.heard(Noise::Panning), 24);
    // Ninety seconds take 45 satiety anyway, and the work one for each stretch.
    let ticks = (SENT + STRETCH * 26 + 2) as f32;
    let left = 1000. - ticks * 0.05 * 0.5 - 24.;
    let satiety = h.survival().vitals.satiety;
    assert!((satiety - left).abs() < 0.2, "{satiety} instead of {left}");
}

/// The news of an end names the press that it belongs to, whatever number that has. The same
/// press sent again goes on, and the last number counts.
#[test]
fn an_end_names_its_press() {
    let sure = json!({"copper-nugget": 1});
    let mut h = Harness::wading(TestWorld::with_finds(&sure), 1, 9);
    let slot = Hotbar(0);
    let start = |press| {
        HoldUse::Start(Hold {
            slot,
            target: None,
            press,
        })
    };
    let ends = |h: &Harness| -> Vec<_> {
        let news = h.received::<WorkStopped>(0).iter();
        news.map(|it| it.press).collect()
    };
    let step = |h: &mut Harness| {
        let mut aside = *h.pose(0);
        aside.position.x += 0.01;
        h.send(0, PlayerMove(aside));
        h.pump(SENT + 1);
    };
    h.send(0, start(u32::MAX));
    h.pump(SENT);
    step(&mut h);
    assert_eq!(ends(&h), [u32::MAX]);
    h.send(0, start(7));
    h.pump(STRETCH / 2);
    h.send(0, start(8));
    // The time so far still counts.
    h.pump(STRETCH / 2 + SENT);
    assert_eq!(h.owned(0, "base:copper-nugget"), 1);
    step(&mut h);
    assert_eq!(ends(&h), [u32::MAX, 8]);
}

/// A step aside ends the stretch, also if the feet are back within the same tick. A pause
/// ends it as well, since nobody hears of the button in there.
#[test]
fn a_moment_away_is_enough() {
    let sure = json!({"copper-nugget": 1});
    let mut h = Harness::wading(TestWorld::with_finds(&sure), 1, 2);
    let from = *h.pose(0);
    h.wash(Hotbar(0));
    h.pump(STRETCH - 5);
    let mut aside = from;
    aside.position.x += 0.01;
    h.send(0, PlayerMove(aside));
    h.send(0, PlayerMove(from));
    h.pump(STRETCH);
    assert_eq!((h.owned(0, "base:copper-nugget"), h.ends()), (0, 1));
    assert_eq!(h.pan().1, Some(8));
    h.wash(Hotbar(0));
    h.pump(30);
    let mut config = h.server.world_mut().resource_mut::<ServerConfig>();
    config.pausable = true;
    h.send(0, Pause(true));
    h.pump(5);
    h.send(0, HoldUse::Cancel);
    h.pump(5);
    h.send(0, Pause(false));
    h.pump(STRETCH * 2);
    assert_eq!(h.owned(0, "base:copper-nugget"), 0);
    assert_eq!(h.pan().1, Some(8));
}

/// The world decides how much there is. Half a chance is a certain one in a rich world, and
/// only a quarter in a poor one.
#[test]
fn the_world_sets_the_yield() {
    let washed = [Abundance::Scarce, Abundance::Rich].map(|panning| {
        let mut save = TestWorld::with_finds(&json!({"copper-nugget": 0.5}));
        let rules = save.0.creation.as_mut().expect("a new world");
        rules.panning = panning;
        let mut h = Harness::wading(save, 1, 5);
        h.wash(Hotbar(0));
        h.pump(STRETCH * 40);
        h.owned(0, "base:copper-nugget")
    });
    assert_eq!(washed[1], 40);
    assert!((2..=20).contains(&washed[0]), "{washed:?}");
}

/// A step, another posture, another item or no more water end the stretch. What is in the pan
/// stays there, and the next press goes on with it.
#[test]
fn nothing_is_lost_or_won_by_a_disturbance() {
    type Change<'a> = &'a dyn Fn(&mut Harness);
    let sure = json!({"copper-nugget": 1});
    let mut h = Harness::wading(TestWorld::with_finds(&sure), 1, 5);
    let water = BlockPos::from(h.feet(0));
    let swap = |h: &mut Harness| {
        h.act(InventoryAction::Swap {
            slot: SlotRef::Hotbar(0),
            with: HeldSlot::Offhand,
        });
    };
    let disturb: [(&str, Change<'_>, Change<'_>); 7] = [
        (
            "a step",
            &|h| {
                let mut aside = *h.pose(0);
                aside.position.x += 0.01;
                h.send(0, PlayerMove(aside));
            },
            &|_| {},
        ),
        (
            "a stroke",
            &|h| h.pose(0).posture = Posture::Swimming,
            &|h| h.pose(0).posture = Posture::Standing,
        ),
        ("a jump", &|h| h.pose(0).position.y += 0.3, &|h| {
            h.pose(0).position.y -= 0.3
        }),
        ("no water", &|h| h.put_up(water, "core:air"), &|h| {
            h.put_up(water, "base:water-fresh")
        }),
        (
            "another slot",
            &|h| h.act(InventoryAction::Select(3)),
            &|h| h.act(InventoryAction::Select(0)),
        ),
        ("the other hand", &swap, &swap),
        ("a release", &|h| h.send(0, HoldUse::Release), &|_| {}),
    ];
    for (round, (what, change, back)) in (1..).zip(disturb) {
        h.wash(Hotbar(0));
        h.pump(STRETCH - 5);
        // The last ticks of the stretch never come.
        change(&mut h);
        h.pump(10);
        let copper = h.owned(0, "base:copper-nugget");
        assert_eq!(copper, round - 1, "{what}");
        back(&mut h);
        h.pump(STRETCH);
        assert_eq!(h.owned(0, "base:copper-nugget"), copper, "{what}");
        let left = Some(9 - round);
        assert_eq!(h.pan(), ("wooden-pan-gravel".into(), left), "{what}");
        // A new press takes the whole stretch again.
        h.wash(Hotbar(0));
        h.pump(STRETCH - 2);
        assert_eq!(h.owned(0, "base:copper-nugget"), copper, "{what}");
        h.pump(1);
        assert_eq!(h.owned(0, "base:copper-nugget"), round, "{what}");
        h.send(0, HoldUse::Cancel);
        h.pump(2);
        assert_eq!(h.gravel(), 4, "{what}");
    }
    assert_eq!(h.pan().1, Some(1));
    assert_eq!(h.spilled(), []);
    // Whoever throws the pan away has thrown away what is in there, and nothing more.
    h.wash(Hotbar(0));
    h.pump(10);
    h.act(InventoryAction::Drop { all: false });
    h.pump(STRETCH);
    assert_eq!(h.spilled(), [("base:wooden-pan-gravel", 1)]);
    assert_eq!(h.drops()[0].stack.durability, Some(1));
    assert_eq!(h.owned(0, "base:copper-nugget"), 7);
    assert_eq!(h.gravel(), 4);
}

/// A blow makes the hands stop, and hunger does not. An empty stomach still washes.
#[test]
fn blows_disturb_and_hunger_does_not() {
    let sure = json!({"copper-nugget": 1});
    let mut h = Harness::wading(TestWorld::with_finds(&sure), 2, 1);
    let drowned = |h: &Harness| h.hits(DamageCause::Drowning);
    h.survival().vitals.satiety = 0.;
    h.wash(Hotbar(0));
    h.pump(STRETCH * 4);
    assert!(h.hits(DamageCause::Starvation) >= 2);
    assert_eq!(h.survival().vitals.satiety, 0.);
    assert_eq!((h.pan().1, h.ends(), drowned(&h)), (Some(4), 0, 0));
    // The head is under water all the time.
    h.survival().vitals.air = 0.;
    h.pump(STRETCH - 10);
    assert!(drowned(&h) >= 1);
    assert_eq!((h.pan().1, h.ends()), (Some(4), 1));
    // Nobody washes on in a new life either, although the button is still down.
    h.survival().vitals.air = 20.;
    h.wash(Hotbar(0));
    h.pump(5);
    h.die();
    h.pump(STRETCH * 2);
    assert_eq!(h.owned(0, "base:copper-nugget"), 4);
}

/// Creative players get everything without paying for any of it.
#[test]
fn builders_wash_for_free() {
    let sure = json!({"copper-nugget": 1});
    let mut h = Harness::wading(TestWorld::with_finds(&sure), 1, 1);
    h.player(0).mode = GameMode::Creative;
    let satiety = h.survival().vitals.satiety;
    h.wash(Hotbar(0));
    h.pump(STRETCH * 10);
    assert_eq!(h.owned(0, "base:copper-nugget"), 10);
    let full = ("wooden-pan-gravel".into(), Some(8));
    assert_eq!((h.pan(), h.gravel()), (full, 1));
    assert_eq!(h.survival().vitals.satiety, satiety);
}

/// A forged client washes neither on land nor with the other hand, not without anything to
/// wash, and no faster than others by pressing all the time.
#[test]
fn forged_presses_win_nothing() {
    let sure = json!({"copper-nugget": 1});
    let mut h = Harness::wading(TestWorld::with_finds(&sure), 1, 1);
    let water = h.feet(0);
    let bank = (h.corner() + IVec3::new(16, 1, 3)).as_dvec3();
    let empty = ("wooden-pan".to_owned(), None);
    h.face(0, bank + DVec3::new(0.5, 0., 0.5), 0.);
    h.wash(Hotbar(0));
    h.pump(STRETCH * 2);
    assert_eq!((h.pan(), h.gravel()), (empty.clone(), 1));
    h.face(0, water, 0.);
    let gravel = h.player(0).inventory.offhand.take();
    h.wash(Hotbar(0));
    h.pump(STRETCH * 2);
    assert_eq!(h.pan(), empty);
    // The pan is in the wrong hand.
    let bags = &mut h.player(0).inventory;
    bags.offhand = bags.hotbar[0].take();
    bags.hotbar[1] = gravel;
    h.wash(HeldSlot::Offhand);
    h.pump(STRETCH * 2);
    let bags = &mut h.player(0).inventory;
    assert_eq!(bags.hotbar[1], gravel);
    bags.hotbar[0] = bags.offhand.take();
    assert_eq!(h.owned(0, "base:copper-nugget"), 0);
    let quiet = h.heard(Noise::Panning);
    // Letting go and pressing again in every tick never gets anywhere, and makes no noise.
    for _ in 0..STRETCH * 2 {
        h.send(0, HoldUse::Cancel);
        h.wash(Hotbar(0));
    }
    assert_eq!((h.heard(Noise::Panning), h.pan().1), (quiet, Some(8)));
    assert_eq!(h.owned(0, "base:copper-nugget"), 0);
    // The same press over and over is one press.
    h.send(0, HoldUse::Cancel);
    h.pump(2);
    for _ in 0..STRETCH * 2 {
        h.wash(Hotbar(0));
    }
    assert_eq!(h.owned(0, "base:copper-nugget"), 3);
    assert_eq!(h.heard(Noise::Panning), quiet + 4);
}

/// What does not fit into the bags falls down. A slab in the water carries the feet as well.
#[test]
fn full_bags_spill_what_is_found() {
    let sure = json!({"copper-nugget": 1});
    let mut h = Harness::wading(TestWorld::with_finds(&sure), 1, 1);
    let water = BlockPos::from(h.feet(0));
    let slab = h.holding("base:water-fresh", Some("base:slab-planks"));
    h.set(water, slab);
    h.pose(0).position.y += 0.5;
    let stone = h.stack("base:stone", 64);
    let bags = &mut h.player(0).inventory;
    bags.hotbar[1..].fill(Some(stone));
    bags.backpack.fill(Some(stone));
    h.wash(Hotbar(0));
    h.pump(STRETCH);
    assert_eq!(h.spilled(), [("base:copper-nugget", 1)]);
    assert_eq!(h.pan().1, Some(7));
}

/// What is left in a pan is saved with the player, who goes on after coming back.
#[test]
fn a_full_pan_survives_a_restart() {
    let mut h = Harness::wading(TestWorld::new(), 1, 3);
    h.wash(Hotbar(0));
    h.pump(STRETCH * 2 + 40);
    let full = |left| ("wooden-pan-gravel".to_owned(), Some(left));
    assert_eq!((h.pan(), h.gravel()), (full(6), 2));
    let mut h = h.come_back();
    assert_eq!((h.pan(), h.gravel()), (full(6), 2));
    h.pump(STRETCH * 2);
    assert_eq!(h.pan(), full(6), "nobody holds the button any more");
    h.wash(Hotbar(0));
    h.pump(STRETCH);
    assert_eq!((h.pan(), h.gravel()), (full(5), 2));
}
