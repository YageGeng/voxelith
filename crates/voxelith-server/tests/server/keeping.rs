//! Get through the winter: cellars, crocks, clothes, and the cold itself.
use std::time::Duration;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockPos, CHUNK_SIZE, ChestSlots, ClickButton, DamageCause, FireState,
    GameMode, HeldSlot, InventoryAction, ItemStack, PitTop, Pot, Rack, SlotRef,
    Vitals, Wear,
};
use voxelith_protocol::{
    BodyWarmth, Correction, Hurt, InventoryRequest, InventorySnapshot,
    PlayerMove, PlayerName, PlayerPose, ReplicatedVitals, Respawn,
};
use voxelith_server::{
    ChunkMap, DeathPenalty, PlayerVitals, ServerPlugin, WorldClock, WorldRules,
};

use super::harness::{Harness, TestWorld};

impl Harness {
    /// Change a cell the way that the game does, so that every answer about rooms follows.
    fn erect(&mut self, pos: BlockPos, code: &str) {
        let id = self.id(code);
        let world = self.server.world_mut();
        assert!(ChunkMap::set_block(world, pos, id), "{pos:?} is loaded");
    }

    /// Wait for all columns that this box touches. Before that, nobody can judge a space.
    fn await_box(&mut self, min: IVec3, max: IVec3) {
        let corners = [min, max.with_x(min.x), max.with_z(min.z), max];
        self.pump_until(
            |h| corners.iter().all(|&corner| h.is_loaded(BlockPos(corner))),
            300,
        );
    }

    /// Put walls of one block around a cell, with this many cells of air on each side of it.
    pub(super) fn walls(&mut self, center: BlockPos, air: i32, code: &str) {
        let wall = air + 1;
        for x in -wall..=wall {
            for y in -wall..=wall {
                for z in -wall..=wall {
                    let way = IVec3::new(x, y, z);
                    if way.abs().max_element() == wall {
                        self.erect(BlockPos(center.0 + way), code);
                    }
                }
            }
        }
    }

    /// Put a container down with one kind of food in its first slots.
    fn stock(&mut self, pos: BlockPos, code: &str, food: &[ItemStack]) {
        self.erect(pos, code);
        let mut slots = ChestSlots::default();
        for (slot, stack) in slots.0.iter_mut().zip(food) {
            *slot = Some(*stack);
        }
        self.layer_mut(pos).chests.insert(pos.local(), slots);
    }

    /// Read how old the food in a container is.
    fn aged(&self, pos: BlockPos) -> Vec<u32> {
        let chests = &self.layer(pos).chests;
        let slots = chests.get(&pos.local()).expect("a container");
        slots.0.iter().flatten().filter_map(|it| it.spoil).collect()
    }

    /// Stand in the yard in a night of the first winter.
    pub(super) fn winter_night() -> Self {
        let mut h = Self::yard(1);
        h.player(0).mode = GameMode::Creative;
        // Two in the morning in the middle of January.
        h.jump_to(108. * 24. + 5. * 24. + 2.);
        h.player(0).mode = GameMode::Survival;
        h
    }
}

/// The same food keeps longest where several things slow its decay, and only whole cellars
/// of earth, clay or stone count.
#[test]
fn cellars_add_to_their_containers() {
    let mut h = Harness::yard(1);
    h.player(0).mode = GameMode::Creative;
    let feet = h.spawn.floor().as_ivec3();
    let center = BlockPos(feet + IVec3::new(9, 2, 4));
    let near = |x, z| BlockPos(center.0 + IVec3::new(x, -1, z));
    h.walls(center, 1, "base:granite");
    let berry = h.stack("base:blueberry", 1);
    let mut meal = h.stack("base:crock-sealed", 1);
    meal.meal = None;
    let away = |x| BlockPos(feet + IVec3::new(x, 0, -5));
    let sites = [
        (away(0), "base:chest"),
        (away(2), "base:storage-vessel"),
        (near(0, 0), "base:chest"),
        (near(1, 0), "base:storage-vessel"),
    ];
    for (pos, code) in sites {
        h.stock(pos, code, &[berry, meal]);
    }
    let start = Harness::START + 6.;
    h.jump_to(start);
    let ages = |h: &Harness| sites.map(|(pos, _)| h.aged(pos));
    // Follow one hour, and return the minutes that each berry and each meal aged in it.
    let mut hour = start;
    let mut pass = |h: &mut Harness| {
        let before = ages(h);
        hour += 1.;
        h.jump_to(hour);
        let mut after = ages(h);
        for (after, before) in after.iter_mut().zip(before) {
            for (after, before) in after.iter_mut().zip(before) {
                *after -= before;
            }
        }
        after
    };
    let open = pass(&mut h);
    let [chest, vessel, cellar, both] = [0, 1, 2, 3].map(|i| open[i][0]);
    assert_eq!(cellar, 15);
    assert!((7..=8).contains(&both), "{open:?}");
    assert!(chest > vessel && vessel > cellar, "{open:?}");
    assert!((vessel * 2).abs_diff(chest) <= 1, "{open:?}");
    // Nothing keeps a sealed meal for longer than a twentieth of the usual speed.
    assert!(open[0][1] < both && open[0][1] > 3, "{open:?}");
    assert_eq!([open[2][1], open[3][1]], [3, 3]);

    // Whatever spoils the walls ends the cellar with the same hour, and so does the repair.
    let wall = BlockPos(center.0 + IVec3::X * 2);
    for (code, works) in [
        ("core:air", false),
        ("base:granite", true),
        ("base:planks", false),
        ("base:glass-red", false),
        ("base:rammed-earth", true),
    ] {
        h.erect(wall, code);
        let ages = pass(&mut h);
        assert_eq!(ages[2][0] < ages[1][0], works, "{code}: {ages:?}");
        // It is a little colder up there than on the ground.
        let same = ages[2][0].abs_diff(ages[0][0]) <= 2;
        assert_eq!(same, !works, "{code}: {ages:?}");
    }

    // A door in that wall does no harm, and least of all while it stands open.
    let doorway = BlockPos(wall.0 - IVec3::Y);
    for (lower, upper) in [
        ("base:door-east", "base:door-upper-east"),
        ("base:door-open-east", "base:door-open-upper-east"),
    ] {
        h.erect(doorway, lower);
        h.erect(wall, upper);
        let ages = pass(&mut h);
        assert_eq!(ages[2][0], 15, "{lower}: {ages:?}");
    }

    // Food in an unloaded cellar ages as if somebody had stayed.
    let before = ages(&h);
    let left = h.server.world().resource::<WorldClock>().time();
    h.clients.clear();
    h.pump_until(|h| h.save.player_path("Player0").is_file(), 300);
    let h = h.reopen_at(left.total_hours + 6.);
    let after = ages(&h);
    assert_eq!(after[2][0] - before[2][0], 90);
    assert_eq!(after[3][0] - before[3][0], 45);
}

/// A wall can leave the memory before the hour is over and before its cellar does. What it
/// was like to the end still counts for the food.
#[test]
fn a_changed_wall_counts_before_it_leaves() {
    let mut h = Harness::yard(1);
    h.player(0).mode = GameMode::Creative;
    let home = h.spawn.floor().as_ivec3();
    // The chest stands in the column of the player, and the wall behind it in the next one.
    let edge = (home.x.div_euclid(CHUNK_SIZE) + 1) * CHUNK_SIZE;
    let center = BlockPos(home.with_x(edge - 2) + IVec3::Y * 20);
    let chest = BlockPos(center.0 + IVec3::new(1, -1, 0));
    let wall = BlockPos(center.0 + IVec3::X * 2);
    assert_ne!(chest.chunk(), wall.chunk());
    let grain = h.stack("base:grain", 1);
    for (code, limit) in [("base:granite", Some(0.25)), ("base:planks", None)] {
        h.move_player(h.spawn);
        h.await_box(center.0 - 2, center.0 + 2);
        if limit.is_some() {
            h.walls(center, 1, "base:granite");
            h.stock(chest, "base:chest", &[grain]);
            let hour = h.server.world().resource::<WorldClock>().time();
            h.jump_to(hour.total_hours.floor() + 1.);
        }
        h.erect(wall, code);
        // Far enough away for the wall to go, and near enough for the chest to stay.
        h.move_player(h.spawn - DVec3::X * f64::from(2 * CHUNK_SIZE));
        h.pump_until(|h| !h.is_loaded(wall), 300);
        assert!(h.is_loaded(chest));
        let notes = &h.layer(chest).cellars;
        assert_eq!(notes.get(&chest.local()).copied(), limit, "{code}");
    }
}

/// From one end of the longest cellar, the light behind a window at the other end comes from
/// the column after the next.
#[test]
fn a_far_window_counts_before_its_light_leaves() {
    let mut h = Harness::yard(1);
    h.player(0).mode = GameMode::Creative;
    let home = h.spawn.floor().as_ivec3();
    let edge = (home.x.div_euclid(CHUNK_SIZE) + 1) * CHUNK_SIZE;
    let chest = BlockPos(home.with_x(edge - 1) + IVec3::Y * 20);
    h.move_player(h.spawn + DVec3::X * f64::from(CHUNK_SIZE));
    h.await_box(chest.0 - 1, chest.0 + IVec3::new(33, 1, 1));
    for x in -1..=32 {
        for y in -1..=1 {
            for z in -1..=1 {
                let way = IVec3::new(x, y, z);
                if y != 0 || z != 0 || x == -1 || x == 32 {
                    h.erect(BlockPos(chest.0 + way), "base:granite");
                }
            }
        }
    }
    let grain = h.stack("base:grain", 1);
    h.stock(chest, "base:chest", &[grain]);
    let hour = h.server.world().resource::<WorldClock>().time();
    h.jump_to(hour.total_hours.floor() + 1.);
    let note = |h: &Harness| {
        let notes = &h.layer(chest).cellars;
        notes.get(&chest.local()).copied()
    };
    assert_eq!(note(&h), Some(0.25));
    let window = BlockPos(chest.0 + IVec3::X * 32);
    let light = BlockPos(window.0 + IVec3::X);
    assert_eq!(light.chunk().0.x, chest.chunk().0.x + 2);
    h.erect(window, "base:glass");
    // One column after the other, until just the light is gone.
    for step in 0.. {
        h.move_player(h.spawn - DVec3::X * f64::from(step * CHUNK_SIZE));
        h.pump(30);
        if !h.is_loaded(light) {
            break;
        }
    }
    assert!(h.is_loaded(window) && h.is_loaded(chest));
    assert_eq!(note(&h), None);
}

/// The age alone does not write a chunk again every hour. A crash still loses none of it.
#[test]
fn a_crash_loses_no_age_of_food() {
    let mut h = Harness::yard(1);
    h.player(0).mode = GameMode::Creative;
    let feet = h.spawn.floor().as_ivec3();
    let vessel = BlockPos(feet + IVec3::new(4, 0, 4));
    let pit = BlockPos(vessel.0 + IVec3::X);
    let column = vessel.chunk().0;
    assert_eq!(pit.chunk().0, column);
    // Right after a checkpoint of this column, whose next one is twelve hours away.
    let turn = (column.x + column.z * 5).rem_euclid(12);
    let start = 100 * 24 + 12 - turn;
    h.jump_to(f64::from(start));
    let food = [h.stack("base:grain", 1), h.stack("base:salted-meat", 3)];
    h.stock(vessel, "base:storage-vessel", &food);
    h.erect(pit, "base:fire-pit");
    let raw = h.stack("base:bolete", 1);
    let rack = Rack {
        stack: raw,
        cooked_hours: 0.,
    };
    let fire = FireState::Pit {
        fuel_hours: 0.,
        top: Some(PitTop::Rack(rack)),
        ash: 0.,
    };
    h.layer_mut(pit).fires.insert(pit.local(), fire);
    let ages = |h: &Harness| {
        let mut fire = h.layer(pit).fires[&pit.local()];
        let rack = fire.food_mut().find_map(|it| it.spoil);
        (h.aged(vessel), rack.expect("food over the pit"))
    };
    // An autosave writes the hour of the world last.
    let saved = |h: &mut Harness| {
        let hour = h.server.world().resource::<WorldClock>().time().total_hours;
        h.pump(Harness::ticks(ServerPlugin::AUTOSAVE));
        let journal = h.save.journal();
        h.pump_until(
            |h| {
                let written = h.save.metadata()["total_hours"].as_f64();
                written >= Some(hour) && !journal.exists()
            },
            100,
        );
    };
    saved(&mut h);
    let file = h.save.chunk_path(vessel.chunk());
    let first = std::fs::read(&file).unwrap();
    let young = ages(&h);
    for hour in 1..=9 {
        h.jump_to(f64::from(start + hour));
    }
    saved(&mut h);
    let old = ages(&h);
    assert!(
        old.0[0] > young.0[0] && old.1 > young.1,
        "{young:?} {old:?}"
    );
    // Only the hour of the world is new on the disk.
    assert_eq!(std::fs::read(&file).unwrap(), first);
    drop(h.server);
    h.save.wait_for_writer();
    let mut h = Harness::enter(h.save, 1);
    assert_eq!(ages(&h), old);
    // The next checkpoint keeps what has to be worked out again short.
    for hour in 10..=13 {
        h.jump_to(f64::from(start + hour));
    }
    saved(&mut h);
    assert_ne!(std::fs::read(&file).unwrap(), first);
}

/// Every hour has its own weather, whether somebody was there to feel it or not.
#[test]
fn food_ages_alike_with_and_without_company() {
    let mut results = Vec::new();
    for stays in [true, false] {
        let mut h = Harness::yard(1);
        h.player(0).mode = GameMode::Creative;
        let feet = h.spawn.floor().as_ivec3();
        let center = BlockPos(feet + IVec3::new(9, 2, 4));
        h.walls(center, 1, "base:granite");
        let sites = [
            (BlockPos(center.0 - IVec3::Y), "base:chest"),
            (BlockPos(feet + IVec3::Z * -5), "base:storage-vessel"),
        ];
        // The nights of this season freeze, and its days do not.
        let start = 90. * 24. + 6.;
        h.jump_to(start);
        // A sealed meal keeps longer than what lies beside it.
        let grain = h.stack("base:grain", 1);
        let mut meal = h.stack("base:crock-sealed", 1);
        meal.meal = h.meal(3);
        // This one rots within the first hour, long before the rest.
        let mut old = grain;
        old.spoil = Some(600 * 60 - 1);
        for (pos, code) in sites {
            h.stock(pos, code, &[old, grain, meal, grain]);
        }
        let mut hours = Vec::new();
        if stays {
            let mut before = [0; 2];
            for hour in 1..=30 {
                h.jump_to(start + f64::from(hour));
                let now = sites.map(|(pos, _)| h.aged(pos)[0]);
                hours.push(now[0] - before[0]);
                before = now;
            }
            // The cold does more than the cellar for a part of the time.
            assert!(hours.contains(&15), "{hours:?}");
            assert!(hours.iter().any(|&minutes| minutes < 12), "{hours:?}");
        } else {
            h.clients.clear();
            h.pump_until(|h| h.save.player_path("Player0").is_file(), 300);
            h = h.reopen_at(start + 30.);
        }
        results.push(sites.map(|(pos, _)| h.aged(pos)));
    }
    assert_eq!(results[0], results[1]);
    // Each food keeps in its own way, whatever comes before it.
    for ages in &results[0] {
        assert_eq!(ages.len(), 3);
        assert_eq!(ages[0], ages[2]);
        assert!(ages[1] < ages[0], "{ages:?}");
    }
}

/// Many small steps lead no further than the time allows, and least of all in the cold.
#[test]
fn nobody_outruns_the_cold() {
    let mut h = Harness::yard(1);
    h.survival().vitals.chill_hours = 2. * Vitals::CHILL_GRACE_HOURS;
    let pace = h.survival().vitals.pace();
    let mut place = h.spawn + DVec3::Y * 0.5;
    h.move_player(place);
    // The speed of an honest runner in the cold, and then three times as much.
    for (factor, honest) in [(1., true), (3., false)] {
        let step = factor * pace * PlayerPose::SPRINT_SPEED / 20.;
        for i in 0..60 {
            // The yard itself is warm.
            h.survival().vitals.chill_hours = 2. * Vitals::CHILL_GRACE_HOURS;
            // Up and down the yard, because it ends somewhere.
            let way = if i / 10 % 2 == 0 { step } else { -step };
            place += DVec3::X * way;
            h.send(
                0,
                PlayerMove(
                    PlayerPose::builder()
                        .position(place)
                        .yaw(0.)
                        .pitch(0.)
                        .build(),
                ),
            );
            h.pump(1);
        }
        h.pump(2);
        let refused = !h.received::<Correction>(0).is_empty();
        assert_eq!(refused, !honest, "{factor}");
    }
}

/// Flying straight up is no way around the cold either.
#[test]
fn nobody_rises_faster_than_the_cold_allows() {
    let mut h = Harness::yard(1);
    h.survival().vitals.chill_hours = 2. * Vitals::CHILL_GRACE_HOURS;
    let pace = h.survival().vitals.pace();
    let mut place = h.spawn + DVec3::Y * 0.5;
    h.move_player(place);
    for (factor, honest) in [(1., true), (2.5, false)] {
        for _ in 0..40 {
            // The yard itself is warm.
            h.survival().vitals.chill_hours = 2. * Vitals::CHILL_GRACE_HOURS;
            place.y += factor * pace * PlayerPose::FLY_SPEED / 20.;
            h.send(
                0,
                PlayerMove(
                    PlayerPose::builder()
                        .position(place)
                        .yaw(0.)
                        .pitch(0.)
                        .build(),
                ),
            );
            h.pump(1);
        }
        h.pump(2);
        let refused = !h.received::<Correction>(0).is_empty();
        assert_eq!(refused, !honest, "{factor}");
    }
}

/// The dead do not wear out what they keep.
#[test]
fn clothes_rest_with_the_dead() {
    let mut save = TestWorld::new();
    let rules = WorldRules::builder().death_penalty(DeathPenalty::Keep);
    save.0.creation = Some(rules.name("winter".into()).build());
    let mut h = Harness::yard_in(save, 1);
    let mut coat = h.stack("base:reed-coat", 1);
    coat.durability = Some(1);
    h.player(0).inventory.garments[0] = Some(coat);
    h.survival().vitals.dead = Some(DamageCause::Cold);
    let hour = h.server.world().resource::<WorldClock>().time();
    h.jump_to(hour.total_hours.floor() + 1.);
    assert_eq!(h.player(0).inventory.garments[0], Some(coat));
    h.send(0, Respawn);
    h.pump(2);
    h.jump_to(hour.total_hours.floor() + 2.);
    assert_eq!(h.player(0).inventory.garments[0], None);
}

/// Whoever comes back as a creative player has left the cold behind.
#[test]
fn creative_players_do_not_freeze() {
    let mut h = Harness::winter_night();
    h.survival().vitals.chill_hours = 2. * Vitals::CHILL_GRACE_HOURS;
    h.survival().vitals.wetness = 1.;
    h.pump(5);
    let time = h.server.world().resource::<WorldClock>().time();
    h.clients.clear();
    let path = h.save.player_path("Player0");
    let journal = h.save.journal();
    h.pump_until(|_| path.is_file() && !journal.exists(), 300);
    let saved = std::fs::read(&path).unwrap();
    let mut saved: serde_json::Value = serde_json::from_slice(&saved).unwrap();
    assert!(saved["vitals"]["chill_hours"].as_f64().unwrap() > 3.);
    saved["game_mode"] = "creative".into();
    std::fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
    let mut h = h.reopen_at(time.total_hours);
    h.pump(20);
    let vitals = h.survival().vitals.clone();
    assert_eq!((vitals.felt, vitals.wetness), (None, 0.));
    assert_eq!(vitals.pace().to_bits(), 1_f64.to_bits());
}

/// Each player hears about the own warmth, and nobody else does.
#[test]
fn warmth_is_private() {
    let mut h = Harness::yard(2);
    h.pump(20);
    let mut world = h
        .server
        .world_mut()
        .query::<(&PlayerName, &mut PlayerVitals)>();
    for (name, mut state) in world.iter_mut(h.server.world_mut()) {
        if name.0 == "Player0" {
            state.vitals.wetness = 0.5;
        }
    }
    h.pump(3);
    // Rounding moves no limit, neither that of the panel nor the end of the grace.
    let mut close = Vitals::fresh();
    (close.felt, close.chill_hours) = (Some(4.8), 176.5 / 60.);
    BodyWarmth::from(&close.clone()).apply(&mut close);
    assert_eq!(close.felt, Some(4.));
    assert!((close.chill_hours * 60. - 176.).abs() < 1e-9);
    let mut near = Vitals::fresh();
    h.received::<BodyWarmth>(0).last().unwrap().apply(&mut near);
    assert!(near.wetness > 0.4 && near.felt.is_some());
    for &other in h.received::<BodyWarmth>(1) {
        let mut heard = Vitals::fresh();
        other.apply(&mut heard);
        // A little rain falls on everybody.
        assert!(heard.wetness < 0.4);
    }
    for client in &mut h.clients {
        let world = client.world_mut();
        for vitals in world.query::<&ReplicatedVitals>().iter(world) {
            let public =
                (vitals.0.felt, vitals.0.wetness, vitals.0.chill_hours);
            assert_eq!(public, (None, 0., 0.));
        }
    }
}

/// Mending uses up the old piece, which is no loss that anybody has to hear about.
#[test]
fn mended_clothes_did_not_break() {
    let mut h = Harness::yard(1);
    let mut shirt = h.stack("base:flax-shirt", 1);
    shirt.durability = Some(100);
    let fibers = h.stack("base:flax-fiber", 2);
    h.player(0).inventory.craft[..2]
        .copy_from_slice(&[Some(shirt), Some(fibers)]);
    let action = InventoryAction::Click {
        slot: SlotRef::CraftOutput,
        button: ClickButton::Left,
        shift: false,
    };
    let (seq, chest) = (1, None);
    h.send(0, InventoryRequest { seq, action, chest });
    h.pump(2);
    let mended = h.player(0).inventory.cursor.expect("a shirt");
    assert_eq!((mended.item, mended.durability), (shirt.item, Some(220)));
    let news = h.received::<InventorySnapshot>(0);
    assert!(news.iter().all(|it| it.worn.is_none()));
}

/// Filling up a crock takes what is there, and the rest of it stays in the hand.
#[test]
fn crocks_serve_several_portions() {
    let (mut h, pos) = Harness::pit_scene(false, 1., false);
    let mut stew = h.stew(1);
    (stew.count, stew.spoil) = (6, Some(70));
    h.cook(pos, 1., Pot::Meal(stew));
    for (portions, left) in [(4, 2), (2, 0)] {
        h.in_hand(0, "base:crock", 1);
        h.interact(0, pos, HeldSlot::Hotbar(0));
        h.pump(2);
        let filled = h
            .player(0)
            .inventory
            .slots_mut()
            .find_map(|slot| slot.take_if(|stack| stack.meal.is_some()));
        let filled = filled.expect("a full crock");
        assert_eq!(filled.item, h.item("base:crock-meal"));
        assert_eq!(filled.meal, h.meal(portions));
        assert_eq!(filled.spoil, Some(70));
        match h.kettle(pos) {
            Pot::Meal(rest) => assert_eq!(rest.count, left),
            pot => assert_eq!((pot, left), (Pot::Empty, 0)),
        }
    }
    h.survival().vitals.satiety = 100.;
    let mut sealed = h.stack("base:crock-sealed", 1);
    sealed.meal = h.meal(3);
    h.player(0).inventory.hotbar[0] = Some(sealed);
    for (portions, code) in [
        (2, "base:crock-meal"),
        (1, "base:crock-meal"),
        (0, "base:crock"),
    ] {
        let before = h.survival().vitals.satiety;
        h.dine();
        assert!(h.survival().vitals.satiety > before);
        let rest = h.player(0).inventory.hotbar[0].expect("the crock");
        assert_eq!(rest.item, h.item(code), "{portions}");
        let left = rest.meal.map_or(0, |meal| meal.portions);
        assert_eq!(left, portions);
    }
}

/// A winter night outdoors gives fair warning before it hurts, and a fire at home ends it.
#[test]
fn a_fire_at_home_beats_a_winter_night() {
    let mut h = Harness::winter_night();
    h.pump(20);
    let felt = h.survival().vitals.felt.expect("the night has a weather");
    assert!(felt < 0., "{felt}");
    assert!(!h.survival().vitals.is_frozen());
    let chill = h.survival().vitals.chill_hours;
    assert!(chill > 0. && chill < 0.1, "{chill}");
    // The rest of the grace passes in no time here.
    h.survival().vitals.chill_hours = Vitals::CHILL_GRACE_HOURS;
    let health = h.survival().vitals.health;
    h.pump(Harness::ticks(Duration::from_secs(21)));
    let vitals = h.survival().vitals.clone();
    assert_eq!((health - vitals.health).to_bits(), 1_f32.to_bits());
    let hurt = h.received::<Hurt>(0);
    assert_eq!(hurt.len(), 2);
    assert!(hurt.iter().all(|it| it.cause == DamageCause::Cold));

    // Walls alone keep the worst out. With a fire it is as good as summer.
    let head = BlockPos(h.spawn.floor().as_ivec3() + IVec3::Y);
    h.walls(head, 2, "base:planks");
    h.pump(15);
    let vitals = h.survival().vitals.clone();
    let sheltered = vitals.felt.expect("a room");
    assert!(sheltered > 0. && !vitals.is_frozen(), "{sheltered}");
    // A door lets nothing out, whether it is shut or not.
    let doorway = BlockPos(head.0 + IVec3::new(3, -1, 0));
    for (lower, upper) in [
        ("base:door-east", "base:door-upper-east"),
        ("base:door-open-east", "base:door-open-upper-east"),
    ] {
        h.erect(doorway, lower);
        h.erect(BlockPos(doorway.0 + IVec3::Y), upper);
        h.pump(15);
        let felt = h.survival().vitals.felt.expect("a room");
        assert!((felt - sheltered).abs() < 0.5, "{lower}: {felt}");
    }
    let pit = BlockPos(head.0 + IVec3::new(2, -1, 2));
    h.erect(pit, "base:fire-pit-lit");
    let fuel = FireState::Pit {
        ash: 0.,
        fuel_hours: 4.,
        top: None,
    };
    h.set_pit(pit, fuel);
    h.pump(15);
    let warm = h.survival().vitals.felt.expect("a room");
    assert!((warm - sheltered - 15.).abs() < 0.5, "{sheltered} {warm}");
    // The same fire outside the walls is no use.
    h.erect(pit, "core:air");
    let outside = BlockPos(head.0 + IVec3::new(4, -1, 0));
    h.erect(outside, "base:fire-pit-lit");
    h.set_pit(outside, fuel);
    h.pump(15);
    let felt = h.survival().vitals.felt.expect("a room");
    assert!((felt - sheltered).abs() < 0.5, "{sheltered} {felt}");
}

/// Clothes warm their owner, and an hour on a survival player wears them down.
#[test]
fn clothes_warm_and_wear() {
    let mut h = Harness::winter_night();
    h.pump(20);
    let bare = h.survival().vitals.felt.expect("a weather");
    let mut coat = h.stack("base:reed-coat", 1);
    let leggings = h.stack("base:reed-leggings", 1);
    let armor = h.stack("base:wooden-armor", 1);
    let full = coat.durability.expect("a garment wears");
    coat.durability = Some(1);
    h.player(0).inventory.garments = [Some(leggings), Some(leggings), None];
    h.pump(15);
    let warm = h.survival().vitals.felt.expect("a weather");
    assert!((warm - bare - 4.).abs() < 0.5, "{bare} {warm}");
    h.player(0).inventory.garments = [Some(coat), Some(leggings), Some(armor)];
    for mode in [GameMode::Creative, GameMode::Survival] {
        h.player(0).mode = mode;
        let hour = h.server.world().resource::<WorldClock>().time();
        h.jump_to(hour.total_hours.floor() + 1.);
        let worn = h.player(0).inventory.garments;
        let left = worn.map(|it| it.and_then(|it| it.durability));
        let expected = match mode {
            GameMode::Creative => [Some(1), Some(full), Some(80)],
            // Hours do nothing to the armour.
            GameMode::Survival => [None, Some(full - 1), Some(80)],
        };
        assert_eq!(left, expected);
    }
    h.pump(2);
    let news = h.received::<InventorySnapshot>(0);
    let news = news.iter().filter_map(|it| it.worn).collect::<Vec<_>>();
    assert_eq!(news, [Wear::Broken(coat.item)]);
}

/// Only what belongs there goes into each half of a granary, whatever a client claims.
#[test]
fn granaries_sort_what_they_take() {
    let mut h = Harness::yard(1);
    let pos = BlockPos(h.spawn.floor().as_ivec3() + IVec3::X * 2);
    h.erect(pos, "base:granary");
    let send = |h: &mut Harness, seq, chest, action| {
        let request = InventoryRequest { seq, action, chest };
        h.send(0, request);
        h.pump(2);
    };
    send(&mut h, 1, None, InventoryAction::OpenChest(pos));
    for (seq, code, cells) in [
        (2, "base:grain", 0..8),
        (3, "base:flax-seeds", 8..16),
        (4, "base:carrot", 0..0),
    ] {
        h.in_hand(0, code, 5);
        send(
            &mut h,
            seq,
            Some(pos),
            InventoryAction::Click {
                slot: SlotRef::Hotbar(0),
                button: ClickButton::Left,
                shift: true,
            },
        );
        let slots = h.layer(pos).chests[&pos.local()];
        let item = h.item(code);
        let found = slots
            .0
            .iter()
            .position(|it| it.is_some_and(|it| it.item == item));
        assert_eq!(found.is_some(), !cells.is_empty(), "{code}");
        assert!(found.is_none_or(|at| cells.contains(&at)), "{code}");
    }
}
