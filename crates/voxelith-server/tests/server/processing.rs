//! Grind, ferment, evaporate, bake and fertilize over the real transport.
use std::time::Duration;

use bevy::prelude::*;
use voxelith_climate::CalendarConfig;
use voxelith_core::{
    BlockPos, ChestSlots, ClickButton, Coals, Feat, FireState, GameMode,
    HeldSlot, HeldSlot::Hotbar, InventoryAction, PitTop, Rack, SlotRef,
};
use voxelith_protocol::{
    FarmBatch, FarmView, Hold, HoldUse, InventoryRequest, InventorySnapshot,
    MiningTarget, WorkStopped,
};
use voxelith_server::ChunkMap;

use super::harness::{Harness, TestWorld};

impl Harness {
    /// Stand at a block to work at, with a stack in the first slot.
    pub(crate) fn workshop(
        station: &str,
        code: &str,
        count: u16,
    ) -> (Self, BlockPos) {
        let mut h = Self::shaft();
        h.player(0).mode = GameMode::Survival;
        let pos = h.plot();
        h.set(BlockPos(pos.0 - IVec3::Y), h.id("base:granite").into());
        h.set(pos, h.id(&format!("base:{station}")).into());
        h.in_hand(0, &format!("base:{code}"), count);
        (h, pos)
    }

    /// Tell for each time that the server ended work whether somebody was in the way.
    fn stops(&self) -> Vec<bool> {
        let news = self.received::<WorkStopped>(0).iter();
        news.map(|it| it.crowded).collect()
    }

    /// Hold the button at a block for some batches of this many seconds.
    pub(crate) fn toil(&mut self, pos: BlockPos, slot: HeldSlot, seconds: f32) {
        let hold = Hold {
            slot,
            target: Some(pos),
            press: 1,
        };
        self.send(0, HoldUse::Start(hold));
        self.pump(2 + Self::ticks(Duration::from_secs_f32(seconds)));
    }
}

/// One press grinds for as long as the hand holds a whole batch, and not a moment faster.
#[test]
fn a_quern_grinds_batch_by_batch() {
    let (mut h, pos) = Harness::workshop("quern", "grain", 5);
    h.toil(pos, Hotbar(0), 2.8);
    assert_eq!((h.owned(0, "base:grain"), h.owned(0, "base:flour")), (5, 0));
    h.pump(Harness::ticks(Duration::from_secs_f32(0.3)));
    assert_eq!((h.owned(0, "base:grain"), h.owned(0, "base:flour")), (3, 2));
    h.pump(Harness::ticks(Duration::from_secs(10)));
    assert_eq!((h.owned(0, "base:grain"), h.owned(0, "base:flour")), (1, 4));
    let seen = h.received::<InventorySnapshot>(0).last().expect("news");
    let left = seen.inventory.hotbar[0].expect("the last grain");
    assert_eq!(left.count, 1);
    // The client hears of the end, even if more grain came in just now.
    assert_eq!(h.stops(), [false]);
    // Letting go loses the batch that is not done yet, but no grain.
    h.in_hand(0, "base:grain", 4);
    h.toil(pos, Hotbar(0), 2.);
    h.send(0, HoldUse::Release);
    h.pump(Harness::ticks(Duration::from_secs(2)));
    assert_eq!((h.owned(0, "base:grain"), h.owned(0, "base:flour")), (4, 4));
    assert!(h.drops().is_empty());
}

/// The server grinds nothing that a client only claims.
#[test]
fn a_quern_checks_the_hand_and_the_place() {
    let (mut h, pos) = Harness::workshop("quern", "grain", 4);
    let spawn = h.spawn;
    let beside = BlockPos(pos.0 - IVec3::Y);
    let nothing = |h: &mut Harness, case: &str| {
        h.send(0, HoldUse::Release);
        h.pump(2);
        assert_eq!(h.owned(0, "base:flour"), 0, "{case}");
    };
    h.toil(beside, Hotbar(0), 4.);
    nothing(&mut h, "no quern");
    h.toil(pos, Hotbar(1), 4.);
    nothing(&mut h, "another slot");
    h.move_player(spawn.with_x(spawn.x + 11.));
    h.toil(pos, Hotbar(0), 4.);
    nothing(&mut h, "out of reach");
    h.move_player(spawn);
    for (code, count) in [("grain", 1), ("rot", 8), ("flour", 0)] {
        if count > 0 {
            h.in_hand(0, &format!("base:{code}"), count);
        } else {
            h.player(0).inventory.hotbar[0] = None;
        }
        h.toil(pos, Hotbar(0), 4.);
        nothing(&mut h, code);
    }
    // The quern can go away under the hands.
    h.in_hand(0, "base:grain", 4);
    h.toil(pos, Hotbar(0), 2.);
    h.set(pos, h.id("base:granite").into());
    h.pump(Harness::ticks(Duration::from_secs(3)));
    nothing(&mut h, "no quern any more");
    assert_eq!(h.owned(0, "base:grain"), 4);
}

/// Work that takes just as long is still other work, so it needs a new press.
#[test]
fn a_changed_station_ends_the_work() {
    let (mut h, pos) = Harness::workshop("basket-trap", "carrot", 4);
    h.toil(pos, Hotbar(0), 0.6);
    let cage = h.id("base:cage-trap");
    h.set(pos, cage.into());
    h.pump(Harness::ticks(Duration::from_secs(2)));
    assert_eq!((h.owned(0, "base:carrot"), h.block(pos)), (4, cage));
    assert_eq!(h.stops(), [false]);
}

/// What finds no room in full bags falls to the feet.
#[test]
fn full_bags_lose_no_product() {
    let (mut h, pos) = Harness::workshop("oil-press", "soybean", 9);
    let stone = h.stack("base:granite", 64);
    let mut player = h.player(0);
    let inventory = &mut player.inventory;
    inventory.hotbar[1..].fill(Some(stone));
    inventory.backpack.fill(Some(stone));
    h.toil(pos, Hotbar(0), 4.);
    assert_eq!(h.owned(0, "base:soybean"), 5);
    assert_eq!(h.spilled(), [("base:oil", 1), ("base:oil-cake", 1)]);
}

/// What comes out of a mill or a press counts for the handbook, also if it lay on the ground
/// first because the bags were full.
#[test]
fn products_count_for_the_handbook() {
    for (station, input, goal) in
        [("quern", "grain", "flour"), ("oil-press", "soybean", "oil")]
    {
        for full in [false, true] {
            // Some of it stays in the hand, so that the slot is not free either.
            let (mut h, pos) = Harness::workshop(station, input, 5);
            let stone = h.stack("base:granite", 64);
            if full {
                let mut player = h.player(0);
                player.inventory.hotbar[1..].fill(Some(stone));
                player.inventory.backpack.fill(Some(stone));
            }
            assert!(!h.reached(goal));
            h.toil(pos, Hotbar(0), 4.2);
            h.send(0, HoldUse::Release);
            // Nobody has what only lies there.
            h.pump(20);
            assert_eq!(h.reached(goal), !full, "{goal}, full={full}");
            if full {
                h.player(0).inventory.backpack.fill(None);
            }
            h.pump(20);
            let code = format!("base:{goal}");
            assert!(h.owned(0, &code) > 0, "{goal}, full={full}");
            assert!(h.deeds().items.contains(&code), "{goal}, full={full}");
            assert!(h.reached(goal), "{goal}, full={full}");
        }
    }
}

/// Wool becomes yarn, cloth and a coat, and flax a shirt, with every step at its own station.
#[test]
fn fleece_and_flax_become_clothes() {
    let (wool, yarn, linen) =
        (Some("wool-cloth"), Some("wool-yarn"), Some("linen-cloth"));
    let coat = [wool, None, wool, wool, yarn, wool];
    let shirt = [linen, linen, linen, None, linen, None];
    for (raw, thread, cloth, garment, shape) in [
        ("wool", "wool-yarn", "wool-cloth", "wool-coat", coat),
        (
            "flax-fiber",
            "linen-thread",
            "linen-cloth",
            "flax-shirt",
            shirt,
        ),
    ] {
        let (mut h, pos) = Harness::workshop("spinning-wheel-east", raw, 9);
        let code = |name: &str| format!("base:{name}");
        h.toil(pos, Hotbar(0), 27.);
        assert_eq!(h.owned(0, &code(raw)), 0);
        assert_eq!(h.owned(0, &code(thread)), 18);
        // The wheel takes no yarn, and the loom no wool.
        h.player(0).inventory = default();
        h.in_hand(0, &code(thread), 18);
        h.toil(pos, Hotbar(0), 4.);
        assert_eq!(h.owned(0, &code(thread)), 18);
        h.set(pos, h.id("base:loom-south").into());
        h.toil(pos, Hotbar(0), 24.);
        h.send(0, HoldUse::Release);
        h.pump(2);
        // Two are left, which are too few for another piece.
        assert_eq!(h.owned(0, &code(cloth)), 4);
        assert_eq!(h.owned(0, &code(thread)), 2);
        // Four pieces and what is left of the yarn make the garment.
        h.player(0).inventory = default();
        let mut grid = [None; 9];
        for (cell, name) in grid.iter_mut().zip(shape) {
            *cell = name.map(|name| h.stack(&code(name), 1));
        }
        h.player(0).inventory.craft = grid;
        let action = InventoryAction::Click {
            slot: SlotRef::CraftOutput,
            button: ClickButton::Left,
            shift: true,
        };
        let (seq, chest) = (1, None);
        h.send(0, InventoryRequest { seq, action, chest });
        h.pump(2);
        assert_eq!(h.owned(0, &code(garment)), 1);
        assert_eq!(h.owned(0, &code(cloth)), 0);
        assert!(h.deeds().items.contains(&code(garment)));
    }
}

/// Whichever way somebody puts a wheel or a loom down, it works.
#[test]
fn stations_work_in_every_direction() {
    for (station, input, count) in
        [("spinning-wheel", "wool", 1), ("loom", "wool-yarn", 4)]
    {
        for look in ["", "-east", "-south", "-west"] {
            let turned = format!("{station}{look}");
            let (mut h, pos) = Harness::workshop(&turned, input, count);
            h.toil(pos, Hotbar(0), 6.2);
            assert_eq!(h.owned(0, &format!("base:{input}")), 0, "{turned}");
        }
    }
}

/// Only a pickaxe gets salt out of the rock, which counts as much as salt from the sea.
#[test]
fn rock_salt_takes_a_pickaxe() {
    let (mut h, pos) = Harness::workshop("rock-salt", "stone-axe", 1);
    for tool in ["stone-axe", "stone-shovel", ""] {
        h.player(0).inventory.hotbar[0] = None;
        if !tool.is_empty() {
            h.in_hand(0, &format!("base:{tool}"), 1);
        }
        h.send(0, MiningTarget::from(Some(pos)));
        h.pump(Harness::ticks(Duration::from_secs(6)));
        h.send(0, MiningTarget::from(None));
        h.pump(2);
        assert_eq!(h.code(pos), "rock-salt", "{tool}");
    }
    assert!(h.spilled().is_empty() && !h.reached("salt"));
    h.in_hand(0, "base:stone-pickaxe", 1);
    h.break_down(pos);
    let [("base:salt", count @ 1..=2)] = h.spilled()[..] else {
        unreachable!("no salt but {:?}", h.spilled());
    };
    // It fell down two blocks away.
    let drop = pos.0.as_dvec3() + bevy::math::DVec3::new(0.5, 0., 0.5);
    h.move_player(drop);
    h.pump(20);
    assert_eq!(h.owned(0, "base:salt"), count);
    assert!(h.deeds().items.contains("base:salt") && h.reached("salt"));
}

/// Either way of curing counts as soon as it is out of the crafting grid.
#[test]
fn curing_counts_for_the_handbook() {
    for (food, salt, cured) in
        [("carrot", 1, "pickles"), ("raw-meat", 2, "salted-meat")]
    {
        for shift in [false, true] {
            let mut h = Harness::yard(1);
            let grid = [(food, 4), ("salt", salt), ("crock", 1)].map(
                |(code, count)| Some(h.stack(&format!("base:{code}"), count)),
            );
            h.player(0).inventory.craft[..3].copy_from_slice(&grid);
            assert!(!h.reached("cure"));
            let action = InventoryAction::Click {
                slot: SlotRef::CraftOutput,
                button: ClickButton::Left,
                shift,
            };
            let (seq, chest) = (1, None);
            h.send(0, InventoryRequest { seq, action, chest });
            h.pump(2);
            let code = format!("base:{cured}");
            assert!(h.deeds().items.contains(&code), "{cured}, {shift}");
            assert!(h.reached("cure"), "{cured}, {shift}");
        }
    }
}

/// Compost and ash both count, on bare farmland as well as through the crop on it.
#[test]
fn either_fertilizer_counts_for_the_handbook() {
    for fertilizer in ["base:compost", "base:ash"] {
        for grown in [false, true] {
            let mut h = Harness::shaft();
            h.player(0).mode = GameMode::Survival;
            let soil = h.plot();
            h.set(soil, h.id("base:farmland-low").into());
            let crop = BlockPos(soil.0 + IVec3::Y);
            if grown {
                h.set(crop, h.id("base:crop-grain-2").into());
            }
            h.in_hand(0, fertilizer, 1);
            assert!(!h.reached("feed"));
            let target = if grown { crop } else { soil };
            h.interact(0, target, Hotbar(0));
            h.pump(2);
            let place = format!("{fertilizer}, grown={grown}");
            assert_eq!(h.owned(0, fertilizer), 0, "{place}");
            assert!(h.deeds().feats.contains(&Feat::Feed), "{place}");
            assert!(h.reached("feed"), "{place}");
        }
    }
}

/// Rot turns into compost while nobody works on it, and a broken bin gives the rot back.
#[test]
fn a_bin_makes_compost_in_days() {
    let (mut h, pos) = Harness::workshop("compost-bin", "rot", 20);
    h.toil(pos, Hotbar(0), 1.);
    assert_eq!(h.code(pos), "compost-bin-full");
    assert_eq!(h.owned(0, "base:rot"), 12);
    // A full bin takes no more, and gives nothing yet.
    h.toil(pos, Hotbar(0), 2.);
    h.player(0).inventory.hotbar[0] = None;
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!((h.owned(0, "base:rot"), h.owned(0, "base:compost")), (0, 0));
    assert_eq!(h.code(pos), "compost-bin-full");
    h.player(0).mode = GameMode::Creative;
    let hour = *h.layer(pos).tended.get(&pos.local()).expect("its hour");
    h.jump_to(f64::from(hour + 5 * 24 - 1));
    h.pump(40);
    assert_eq!(h.code(pos), "compost-bin-full");
    let ready = h.id("base:compost-bin-ready");
    h.jump_to(f64::from(hour + 6 * 24 + 1));
    h.pump_until(|h| h.block(pos) == ready, 200);
    h.player(0).mode = GameMode::Survival;
    for _ in 0..2 {
        h.interact(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!(h.owned(0, "base:compost"), 4);
        assert_eq!(h.code(pos), "compost-bin");
    }
    h.in_hand(0, "base:rot", 8);
    h.toil(pos, Hotbar(0), 1.);
    h.break_down(pos);
    let spilled = h.spilled();
    assert!(spilled.contains(&("base:rot", 8)), "{spilled:?}");
    assert!(spilled.contains(&("base:compost-bin", 1)), "{spilled:?}");
}

/// The lid of a full bin does not close on somebody who stands in it.
#[test]
fn a_bin_closes_on_nobody() {
    let (mut h, pos) = Harness::workshop("compost-bin", "rot", 8);
    let inside = pos.0.as_dvec3() + bevy::math::DVec3::new(0.5, 1. / 16., 0.5);
    h.move_player(inside);
    h.toil(pos, Hotbar(0), 1.);
    assert_eq!(h.code(pos), "compost-bin");
    assert_eq!(h.owned(0, "base:rot"), 8);
    // The client hears why, once for each press.
    assert_eq!(h.stops(), [true]);
}

/// The sun turns a pot of sea water into salt, and the pot comes back at once.
#[test]
fn a_pan_dries_salt_while_the_world_is_closed() {
    let (mut h, pos) = Harness::workshop("salt-pan", "cooking-pot-brine", 1);
    h.toil(pos, Hotbar(0), 1.);
    assert_eq!(h.code(pos), "salt-pan-brine");
    assert_eq!(
        (h.owned(0, "base:cooking-pot"), h.owned(0, "base:salt")),
        (1, 0)
    );
    let hour = *h.layer(pos).tended.get(&pos.local()).expect("its hour");
    h.clients.clear();
    h.pump_until(|h| h.save.player_path("Player0").is_file(), 300);
    let mut h = h.reopen_at(f64::from(hour + 4 * 24 + 1));
    assert_eq!(h.code(pos), "salt-pan-salt");
    h.player(0).inventory.hotbar[0] = None;
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!((h.owned(0, "base:salt"), h.code(pos)), (2, "salt-pan"));
    // Nobody pays in creative mode, and gets no empty pot either.
    let pots = h.owned(0, "base:cooking-pot");
    h.player(0).mode = GameMode::Creative;
    h.in_hand(0, "base:cooking-pot-brine", 1);
    h.drill(pos);
    h.pump(40);
    assert_eq!(h.code(pos), "salt-pan-brine");
    assert_eq!(h.owned(0, "base:cooking-pot"), pots);
    assert!(h.deeds().items.contains("base:salt") && h.reached("salt"));
}

/// Twelve loaves bake on little fuel, whether somebody waits for them or not. What the fire
/// leaves is good for the field.
#[test]
fn an_oven_works_for_a_player() {
    let start = CalendarConfig::default()
        .new_world_in(Default::default())
        .total_hours;
    let mut results = Vec::new();
    for hours in [0., 0.5, 2.] {
        let mut save = TestWorld::new();
        let rules = save.0.creation.as_mut().expect("new world");
        // An hour takes 25 seconds.
        rules.calendar.minutes_per_day = 10.;
        let h = Harness::open(save, 1);
        let pos = h.plot();
        let fire = FireState::Oven {
            coals: Coals {
                fuel_hours: 0.55,
                top: Some(PitTop::Rack(Rack {
                    stack: h.stack("base:dough", 12),
                    cooked_hours: 0.,
                })),
                ash: 2.,
            },
            heat: 0.,
        };
        h.seed_cell(BlockPos(pos.0 - IVec3::Y), "base:planks", None, start);
        h.seed_cell(pos, "base:oven-lit", Some(fire), start);
        h.seed_cell(BlockPos(pos.0 + IVec3::Y * 3), "base:planks", None, start);
        let mut h = h.reopen_at(start + hours);
        h.player(0).mode = GameMode::Survival;
        // The fuel of half an hour burns for a whole one.
        let ticks = Harness::ticks(Duration::from_secs(30));
        h.pump_until(|h| h.code(pos) == "oven", ticks);
        for slot in 1..=2 {
            h.interact(0, pos, Hotbar(0));
            h.pump(2);
            // The next one needs an empty hand.
            h.player(0).inventory.hotbar.swap(0, slot);
        }
        assert!(h.deeds().items.contains("base:bread") && h.reached("bread"));
        results.push((h.owned(0, "base:bread"), h.owned(0, "base:ash")));
    }
    assert_eq!(results, [(12, 2); 3]);

    // By hand: raw dough goes in, twelve at most, and nothing burns without fuel.
    let (mut h, pos) = Harness::workshop("oven", "dough", 16);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.owned(0, "base:dough"), 4);
    h.in_hand(0, "base:torch", 1);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.code(pos), "oven", "no fuel");
    h.in_hand(0, "base:planks", 2);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    h.in_hand(0, "base:torch", 1);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.code(pos), "oven-lit");
    let fire = h.layer(pos).fires.get(&pos.local()).expect("a fire");
    let fires = h.content.fire.as_ref().expect("fires");
    assert!(fire.heat_percent(fires) < Some(5));
}

/// Fertilizer goes into the soil once, shows on the client, and is not wasted.
#[test]
fn a_field_takes_fertilizer() {
    let mut h = Harness::shaft();
    h.player(0).mode = GameMode::Survival;
    let soil = h.plot();
    h.set(soil, h.id("base:farmland-low").into());
    let farm = |h: &Harness| h.layer(soil).farms[&soil.local()];
    h.layer_mut(soil)
        .farms
        .get_mut(&soil.local())
        .unwrap()
        .nutrients = [10.; 3];
    h.in_hand(0, "base:compost", 5);
    for left in [4, 3, 3] {
        h.interact(0, soil, Hotbar(0));
        h.pump(2);
        assert_eq!(h.owned(0, "base:compost"), left);
    }
    assert_eq!(farm(&h).feed, [40., 40., 0.]);
    let sent = h.received::<FarmBatch>(0).last().expect("the field");
    let (_, view) = sent.farms.last().unwrap();
    assert_eq!(view.feed, [40, 40, 0]);
    assert_eq!(*view, FarmView::from(&farm(&h)));
    h.in_hand(0, "base:ash", 6);
    for left in [5, 4, 3, 2, 2] {
        h.interact(0, soil, Hotbar(0));
        h.pump(2);
        assert_eq!(h.owned(0, "base:ash"), left);
    }
    assert!((farm(&h).ash - 20.).abs() < 1e-3);
    let hour = h.hour();
    h.player(0).mode = GameMode::Creative;
    h.jump_to(f64::from(hour + 48));
    h.pump_until(|h| farm(h).settled >= hour + 48, 200);
    let after = farm(&h);
    assert!(after.nutrients[0] > 19., "{after:?}");
    assert!(after.nutrients[2] < after.nutrients[0], "{after:?}");
    // Grass is no field.
    let grass = BlockPos(soil.0 + IVec3::X);
    h.stamp(grass, h.id("base:soil-low"));
    h.player(0).mode = GameMode::Survival;
    h.in_hand(0, "base:compost", 1);
    h.interact(0, grass, Hotbar(0));
    h.pump(2);
    assert_eq!(h.owned(0, "base:compost"), 1);
    assert!(h.deeds().feats.contains(&Feat::Feed));
}

/// A crop that spares what the last one took is a rotation. The same one again is not.
#[test]
fn a_rotation_spares_what_is_missing() {
    let shared = [
        ("medium", [65., 65., 65.], 0., "soybean"),
        // Ash makes room for more potassium, but nobody has used up any.
        ("medium", [65., 65., 65.], 10., "grain-seeds"),
        ("medium", [40., 65., 65.], 0., "grain-seeds"),
        // This one spares the potassium, but starves for want of nitrogen.
        ("medium", [15., 65., 5.], 0., "grain-seeds"),
        // Flax takes as much of two nutrients, and a rotation has to spare both.
        ("medium", [53., 53., 65.], 0., "grain-seeds"),
        ("medium", [53., 53., 65.], 0., "sunflower-seeds"),
        ("medium", [53., 52.999_9, 65.], 0., "grain-seeds"),
        ("poor", [25., 25., 24.], 0., "soybean"),
        // Fallow land after carrots, one hour too late.
        ("medium", [65., 65., 57.075], 0., "soybean"),
    ];
    for good in [
        ("medium", [40., 65., 65.], 0., "soybean"),
        // So little is missing after a harvest of beets from thin soil.
        ("poor", [25., 25., 20.2], 0., "soybean"),
        // The hours of fallow land add up to a little more than 57.
        ("medium", [65., 65., 57.000_13], 0., "soybean"),
    ] {
        let mut h = Harness::shaft();
        h.player(0).mode = GameMode::Survival;
        let soil = h.plot();
        let above = BlockPos(soil.0 + IVec3::Y);
        // Nobody forgets a deed, so the good one comes last.
        for case in shared.into_iter().chain([good]) {
            let (fertility, nutrients, ash, seed) = case;
            h.set(above, voxelith_core::BlockId::AIR.into());
            h.set(soil, h.id(&format!("base:farmland-{fertility}")).into());
            let farms = &mut h.layer_mut(soil).farms;
            let farm = farms.get_mut(&soil.local()).unwrap();
            (farm.nutrients, farm.ash) = (nutrients, ash);
            h.in_hand(0, &format!("base:{seed}"), 1);
            h.place(0, above, Hotbar(0));
            h.pump(3);
            assert!(h.content.blocks.crop(h.block(above)).is_some(), "{seed}");
            let done = h.deeds().feats.contains(&Feat::Rotate);
            assert_eq!(done, case == good, "{case:?}");
            assert_eq!(h.reached("rotate"), done, "{case:?}");
        }
    }
}

/// Whatever a builder does with a stack, it stays in the hand.
#[test]
fn a_builder_never_pays() {
    let mut h = Harness::shaft();
    h.player(0).mode = GameMode::Creative;
    let pos = h.plot();
    let above = BlockPos(pos.0 + IVec3::Y);
    let ground = |h: &mut Harness, code: &str| {
        // The same block again would keep what it holds.
        h.set(above, voxelith_core::BlockId::AIR.into());
        h.set(pos, voxelith_core::BlockId::AIR.into());
        h.set(pos, h.id(&format!("base:{code}")).into());
    };
    let kept = |h: &mut Harness, code: &str, count| {
        h.pump(2);
        let held = h.player(0).inventory.hotbar[0].expect(code);
        let name = h.content.items.def(held.item).unwrap().code.clone();
        assert_eq!((name, held.count), (format!("base:{code}"), count));
    };
    // Fertilize and sow.
    ground(&mut h, "farmland-low");
    h.in_hand(0, "base:compost", 2);
    h.interact(0, pos, Hotbar(0));
    kept(&mut h, "compost", 2);
    assert!(h.layer(pos).farms[&pos.local()].feed[0] > 0.);
    h.in_hand(0, "base:grain-seeds", 2);
    h.place(0, above, Hotbar(0));
    kept(&mut h, "grain-seeds", 2);
    assert!(h.content.blocks.crop(h.block(above)).is_some());
    // Water the field.
    h.in_hand(0, "base:cooking-pot-water", 1);
    h.interact(0, pos, Hotbar(0));
    kept(&mut h, "cooking-pot-water", 1);
    assert!(h.layer(pos).farms[&pos.local()].moisture > 0.9);
    // Add fuel, hang up food, and put a pot over the fire instead.
    ground(&mut h, "fire-pit");
    h.in_hand(0, "base:log-oak", 2);
    h.interact(0, pos, Hotbar(0));
    kept(&mut h, "log-oak", 2);
    let fuel = h.layer(pos).fires[&pos.local()];
    let FireState::Pit(Coals { fuel_hours, .. }) = fuel else {
        unreachable!("no pit but {fuel:?}")
    };
    assert!(fuel_hours > 0.);
    for (code, is_there) in [
        (
            "bolete",
            (|top| matches!(top, PitTop::Rack(_))) as fn(&_) -> bool,
        ),
        ("cooking-pot-water", |top| matches!(top, PitTop::Pot(_))),
    ] {
        ground(&mut h, "fire-pit");
        h.in_hand(0, &format!("base:{code}"), 1);
        h.interact(0, pos, Hotbar(0));
        kept(&mut h, code, 1);
        let top = h.layer(pos).fires[&pos.local()].top().copied();
        assert!(top.as_ref().is_some_and(is_there), "{code}: {top:?}");
    }
    // Work at a station, and place a block.
    ground(&mut h, "compost-bin");
    h.in_hand(0, "base:rot", 8);
    h.toil(pos, Hotbar(0), 1.2);
    kept(&mut h, "rot", 8);
    assert_eq!(h.block(pos), h.id("base:compost-bin-full"));
    ground(&mut h, "granite");
    h.in_hand(0, "base:planks", 1);
    h.place(0, above, Hotbar(0));
    kept(&mut h, "planks", 1);
    assert_eq!(h.block(above), h.id("base:planks"));
}

/// Nothing fresh lasts from late summer to spring. Salted meat and pickles hardly age.
#[test]
fn salted_meat_outlasts_the_winter() {
    let mut h = Harness::yard(1);
    h.player(0).mode = GameMode::Creative;
    let pos = BlockPos(h.spawn.floor().as_ivec3() + IVec3::new(0, 0, -5));
    // A new world begins in August, and 1805 hours later it is April.
    let start = h.hours();
    let chest = h.id("base:chest");
    assert!(ChunkMap::set_block(h.server.world_mut(), pos, chest));
    let codes = [
        "salted-meat",
        "pickles",
        "raw-meat",
        "carrot",
        "grain-ears",
        "grain",
        "flour",
    ];
    let mut slots = ChestSlots::default();
    for (slot, code) in slots.0.iter_mut().zip(codes) {
        *slot = Some(h.stack(&format!("base:{code}"), 4));
    }
    h.layer_mut(pos).chests.insert(pos.local(), slots);
    h.layer_mut(pos).dirty = true;
    h.pump(2);
    h.clients.clear();
    h.pump_until(|h| h.save.player_path("Player0").is_file(), 300);
    let h = h.reopen_at(start + 1805.);
    let slots = &h.layer(pos).chests[&pos.local()];
    let left = slots.0.iter().flatten().map(|stack| {
        let def = h.content.items.def(stack.item).expect("known item");
        def.code.trim_start_matches("base:")
    });
    let left: Vec<_> = left.collect();
    let rot = ["rot"; 5];
    assert_eq!(left, [&["salted-meat", "pickles"][..], &rot].concat());
}

/// Raw food that joins a batch brings no heat of its own, so the progress spreads over all.
#[test]
fn late_food_slows_the_batch_down() {
    for (station, food, done, late) in [
        ("fire-pit", "bolete", 0.225, 3),
        ("oven", "dough", 0.45, 11),
    ] {
        let (mut h, pos) = Harness::workshop(station, food, late);
        h.player(0).mode = GameMode::Survival;
        let first = Some(PitTop::Rack(Rack {
            stack: h.stack(&format!("base:{food}"), 1),
            cooked_hours: done,
        }));
        let fires = &mut h.layer_mut(pos).fires;
        let fire = fires.get_mut(&pos.local()).expect("a fire");
        fire.coals_mut().expect("a hearth").top = first;
        h.interact(0, pos, Hotbar(0));
        h.pump(2);
        let fire = &h.layer(pos).fires[&pos.local()];
        let Some(PitTop::Rack(rack)) = fire.top() else {
            unreachable!("no rack in {fire:?}")
        };
        assert_eq!(rack.stack.count, 1 + late);
        let expected = done / f64::from(1 + late);
        assert!((rack.cooked_hours - expected).abs() < 1e-9, "{rack:?}");
        // The heat that the first piece still lacked is no longer enough for anything.
        let mut fire = *fire;
        fire.coals_mut().expect("a hearth").fuel_hours = 12.;
        let rules = h.content.fire.expect("fires");
        let (kind, _) = rules.hearth(h.block(pos)).expect("a hearth");
        let rules = rules.def(kind).expect("a hearth");
        let missing = f64::from(rules.cook_hours) - done;
        fire.burn(rules.preheat_hours + missing as f32, &h.content);
        let raw = |fire: &FireState| {
            let Some(PitTop::Rack(rack)) = fire.top() else {
                unreachable!("no rack in {fire:?}")
            };
            rack.stack.item == h.item(&format!("base:{food}"))
        };
        assert!(raw(&fire));
        fire.burn(rules.cook_hours, &h.content);
        assert!(!raw(&fire));
    }
}
