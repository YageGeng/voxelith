//! Notes on survival play: what they say, and that they never get in the way.
use std::{
    fs,
    time::{Duration, Instant},
};

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockPos, Coals, DamageCause, FireState, GameMode, HeldSlot,
    InventoryAction, PitTop, Pot, SlotRef, Vitals,
};
use voxelith_protocol::{
    Correction, CraftAction, Hello, Hold, HoldUse, Hurt, Interact,
    InventoryRequest, InventorySnapshot, LocalTransport, MiningTarget,
    PROTOCOL_VERSION, Pat, Pause, Respawn, SetDown, Stab, Welcome,
};
use voxelith_server::{
    ChunkMap, DropSpawn, PlayerVitals, ServerConfig, ServerHandle,
    ServerPlugin, WorldClock,
};

use super::harness::{Harness, Inbox, NOON, TestWorld};

/// Four cells of every row: the event, its detail, its value and where it was.
struct Notes(Vec<[String; 4]>);

impl Notes {
    /// Split a whole file as every reader of CSV does. An open quote swallows lines.
    fn records(text: &str) -> Vec<Vec<&str>> {
        let cut = |text, end| -> Vec<&str> {
            let mut quoted = false;
            let ends = |c| {
                quoted ^= c == '"';
                c == end && !quoted
            };
            str::split(text, ends).collect()
        };
        let lines = cut(text, '\n').into_iter();
        let lines = lines.filter(|line| !line.is_empty());
        lines.map(|line| cut(line, ',')).collect()
    }

    /// Pick the rows about one event, as pairs of detail and value.
    fn about(&self, event: &str) -> Vec<(&str, &str)> {
        self.0
            .iter()
            .filter(|[name, ..]| name == event)
            .map(|[_, detail, value, _]| (detail.as_str(), value.as_str()))
            .collect()
    }

    /// Read one sum of the only day that has ended.
    fn sum(&self, name: &str) -> f64 {
        let days = self.about("day");
        let mut sums = days.iter().filter(|(detail, _)| *detail == name);
        let (_, sum) = sums.next().expect("row of the day");
        assert!(sums.next().is_none(), "a second day");
        sum.parse().expect("number")
    }
}

impl TestWorld {
    /// Read the notes on a player without the header, and check every other cell.
    fn notes(&self, name: &str) -> Notes {
        let name = name.to_ascii_lowercase();
        let path = self.0.world_dir.join(format!("playlog/{name}.csv"));
        let text = fs::read_to_string(path).expect("playlog");
        let mut lines = text.lines();
        assert_eq!(
            lines.next(),
            Some("time,online_seconds,game_date,event,detail,x,y,z,value")
        );
        let mut before = 0;
        let rows = lines
            .map(|line| {
                // Only a reason can contain a comma, and it is quoted.
                let mut parts = line.split('"');
                let head = parts.next().unwrap_or_default();
                let quoted = parts.next();
                let tail = parts.next().unwrap_or_default();
                let cells: Vec<_> =
                    head.split(',').chain(tail.split(',').skip(1)).collect();
                let [time, seconds, date, event, detail, x, y, z, value] =
                    cells[..]
                else {
                    unreachable!("unexpected cells in {line}");
                };
                assert!(time.starts_with("20") && time.ends_with('Z'));
                let seconds: u32 = seconds.parse().expect(line);
                assert!(seconds >= before, "{line}");
                before = seconds;
                let (date, hour) = date.split_once(' ').expect(line);
                assert_eq!((date.split('-').count(), hour.len()), (3, 5));
                for axis in [x, y, z] {
                    assert!(axis.parse::<f64>().is_ok(), "{line}");
                }
                let place = [x, y, z].join(" ");
                [event, quoted.unwrap_or(detail), value, &place]
                    .map(str::to_owned)
            })
            .collect();
        Notes(rows)
    }
}

impl Harness {
    /// Write everything out by pausing for a moment.
    fn notes(&mut self) -> Notes {
        self.server
            .world_mut()
            .resource_mut::<ServerConfig>()
            .pausable = true;
        self.send(0, Pause(true));
        self.pump(3);
        self.send(0, Pause(false));
        self.pump(3);
        self.save.notes("Player0")
    }

    /// Let a long time pass in a single tick.
    fn skip(&mut self, seconds: f64) {
        let clock = self.server.world().resource::<WorldClock>();
        let hours = seconds * clock.calendar().game_hours_per_real_second();
        // The jump aims a quarter of an hour behind the hour that it gets.
        let hour = clock.time().total_hours + hours - 0.25;
        self.jump_to(hour);
    }

    /// Go on to the first tick of the next day.
    fn turn_the_day(&mut self) {
        let time = self.server.world().resource::<WorldClock>().time();
        self.jump_to((time.total_days().floor() + 1.) * 24.);
    }
}

/// Every milestone has one row for all sessions, and online time adds up.
#[test]
fn milestones_count_once_across_sessions() {
    let mut h = Harness::playing(1);
    h.in_hand(0, "base:stone-knife", 1);
    h.refresh();
    let axe = h.stack("base:stone-axe", 1);
    h.player(0).inventory.hotbar[1] = Some(axe);
    // Sticks are new, but no milestone.
    let sticks = h.stack("base:stick", 3);
    h.player(0).inventory.hotbar[2] = Some(sticks);
    h.refresh();
    let knife = h.stack("base:stone-knife", 1);
    h.player(0).inventory.hotbar[3] = Some(knife);
    h.refresh();
    let firsts = [("base:stone-knife", ""), ("base:stone-axe", "")];
    assert_eq!(h.notes().about("first"), firsts);

    let mut h = h.restart();
    h.player(0).inventory.hotbar = default();
    h.refresh();
    h.in_hand(0, "base:stone-knife", 1);
    let vessel = h.stack("base:storage-vessel", 1);
    h.player(0).inventory.hotbar[1] = Some(vessel);
    let meal = h.stack("base:roasted-bolete", 1);
    h.player(0).inventory.hotbar[2] = Some(meal);
    h.player(0).inventory.basket = Some(h.stack("base:basket", 1));
    h.refresh();
    let notes = h.notes();
    let mut found = notes.about("first");
    assert_eq!(found[..2], firsts);
    found.drain(..2);
    found.sort_unstable();
    assert_eq!(
        found,
        ["base:basket", "base:roasted-bolete", "base:storage-vessel"]
            .map(|code| (code, ""))
    );
    assert_eq!(notes.about("join").len(), 2);
    assert_eq!(notes.about("leave").len(), 1);
}

/// A row that a crash has cut short spoils neither the next one nor the time.
#[test]
fn torn_rows_stay_alone() {
    let start = "time,online_seconds,game_date,event,detail,x,y,z,value\n\
        2026-12-25T00:00:00Z,900,1-05-01 09:00,first,base:stone-knife,0,0,0,\n\
        2026-12-25T00:00:01Z,890,1-05-01 09:00,stuck,\"idle, refused\",0,0,0,5\n";
    for torn in [
        "2026-12-25T00:00:01Z,9",
        "2026-12-25T00:00:01Z,901,1-05-01 09:00,first,base:stone-axe",
        "2026-12-25T00:00:01Z,901,1-05-01 09:00,stuck,\"idle, a, b, c, d",
    ] {
        let old = format!("{start}{torn}");
        let world = TestWorld::new();
        let dir = world.0.world_dir.join("playlog");
        fs::create_dir(&dir).unwrap();
        let path = dir.join("player0.csv");
        fs::write(&path, &old).unwrap();
        let mut h = Harness::enter(world, 1);
        h.in_hand(0, "base:stone-knife", 1);
        let axe = h.stack("base:stone-axe", 1);
        h.player(0).inventory.hotbar[1] = Some(axe);
        h.refresh();
        h.server.world_mut().resource_mut::<ServerConfig>().pausable = true;
        h.send(0, Pause(true));
        h.pump(3);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(&old));
        // What is a first is up to the save, not to the old rows. The seconds never go
        // back, and more of them pass while a busy machine loads the world.
        let records = Notes::records(&text);
        let [_, _, _, _, join, knife, axe] = &records[..] else {
            panic!("{text}");
        };
        assert_eq!((join.len(), axe.len()), (9, 9));
        assert_eq!(knife[3..5], ["first", "base:stone-knife"]);
        assert_eq!((join[1], join[3]), ("900", "join"), "{torn}");
        let later: u32 = axe[1].parse().unwrap();
        assert!((900..915).contains(&later), "{later}");
        assert_eq!(axe[3..5], ["first", "base:stone-axe"]);
    }
}

/// A long file goes on at its last whole row, wherever the search for that begins.
#[test]
fn long_files_go_on_where_they_end() {
    let header = "time,online_seconds,game_date,event,detail,x,y,z,value\n";
    let row = |online: usize| {
        format!(
            "2026-12-25T00:00:00Z,{online},1-05-01 09:00,stuck,\"a, b\",0,0,0,5\n"
        )
    };
    let rows: String = (0..2_000).map(row).collect();
    for (tail, online) in [
        (String::new(), "1999"),
        ("2026-12-25T00:00:01Z,5000,1-05".into(), "1999"),
        // Not even the last rows are any good.
        ("x".repeat(40_000), "1999"),
    ] {
        let world = TestWorld::new();
        let dir = world.0.world_dir.join("playlog");
        fs::create_dir(&dir).unwrap();
        let old = format!("{header}{rows}{tail}");
        fs::write(dir.join("player0.csv"), &old).unwrap();
        let mut h = Harness::enter(world, 1);
        h.server.world_mut().resource_mut::<ServerConfig>().pausable = true;
        h.send(0, Pause(true));
        h.pump(3);
        let text = fs::read_to_string(dir.join("player0.csv")).unwrap();
        let new = text.strip_prefix(&old).expect("the old rows");
        let join = new.trim_start().lines().next().unwrap();
        let cells: Vec<_> = join.split(',').collect();
        assert_eq!((cells[1], cells[3]), (online, "join"), "{join}");
    }
}

/// The day adds up what came and went, whatever moves around in between.
#[test]
fn days_sum_up_the_flow() {
    let mut h = Harness::playing(1);
    let logs = h.in_hand(0, "base:log-willow", 6);
    let mut axe = h.stack("base:stone-axe", 1);
    let uses = axe.durability.unwrap();
    h.player(0).inventory.hotbar[1] = Some(axe);
    let berries = h.stack("base:blueberry", 5);
    h.player(0).inventory.backpack[0] = Some(berries);
    h.refresh();
    // Moving a stack is neither a gain nor a loss.
    let mut player = h.player(0);
    player.inventory.backpack[5] = player.inventory.hotbar[0].take();
    h.refresh();
    let left = h.stack("base:log-willow", 2);
    h.player(0).inventory.backpack[5] = Some(left);
    axe.durability = Some(uses - 7);
    h.player(0).inventory.hotbar[1] = Some(axe);
    let left = h.stack("base:blueberry", 3);
    h.player(0).inventory.backpack[0] = Some(left);
    h.refresh();

    let items = &h.content.items;
    let fuel = items.def(logs.item).unwrap().fuel_hours.unwrap();
    h.turn_the_day();
    let notes = h.notes();
    let days = notes.about("day");
    let sums: Vec<(&str, f64)> = days
        .iter()
        .map(|(name, sum)| (*name, sum.parse().unwrap()))
        .collect();
    let round = |sum: f32| (f64::from(sum) * 100.).round() / 100.;
    // Food in the bags is not eaten yet.
    assert_eq!(sums[0], ("satiety_in", 0.));
    assert_eq!(sums[1].0, "satiety_out");
    assert_eq!(
        sums[2..],
        [
            ("fuel_hours_in", round(fuel * 6.)),
            ("fuel_hours_out", round(fuel * 4.)),
            ("durability_in", f64::from(uses)),
            ("durability_out", 7.),
            ("no_room", 0.),
        ]
    );
    // The next day starts from nothing.
    h.turn_the_day();
    let notes = h.notes();
    let days = notes.about("day");
    assert_eq!(days.len(), 14);
}

/// Every item without room counts once, however long it lies there.
#[test]
fn a_full_inventory_counts_each_drop_once() {
    let mut h = Harness::playing(1);
    let stone = h.stack("base:stone", 1);
    let limit = h.content.items.def(stone.item).unwrap().max_stack;
    let full = Some(h.stack("base:stone", limit));
    let mut player = h.player(0);
    player.inventory.hotbar.fill(full);
    player.inventory.backpack.fill(full);
    h.refresh();
    let pos = h.spawn;
    let drop = |code: &str, h: &Harness| {
        DropSpawn::builder()
            .pos(pos)
            .stack(h.stack(code, 1))
            .velocity(Vec3::ZERO)
            .build()
    };
    let stick = drop("base:stick", &h);
    h.server.world_mut().write_message(stick);
    h.pump(40);
    // This one falls out of the cursor, and still has no room afterwards.
    h.player(0).inventory.cursor = Some(h.stack("base:clay", 1));
    h.act(InventoryAction::Close);
    h.pump(40);
    // Throwing something away on purpose is no lack of room.
    h.act(InventoryAction::Drop { all: true });
    h.turn_the_day();
    let notes = h.notes();
    assert!(
        notes.about("day").contains(&("no_room", "2")),
        "{:?}",
        notes.0
    );
}

/// A fish and a bowl of milk fall down like anything else when the bags are full, and the
/// notes tell why.
#[test]
fn hands_overflow_like_everything_else() {
    let fill = |h: &mut Harness| {
        let stone = h.stack("base:stone", 1);
        let limit = h.content.items.def(stone.item).unwrap().max_stack;
        let full = Some(h.stack("base:stone", limit));
        let mut player = h.player(0);
        player
            .inventory
            .hotbar
            .iter_mut()
            .skip(1)
            .for_each(|it| *it = full);
        player.inventory.backpack.fill(full);
        player.inventory.offhand = full;
    };
    let check = |h: &mut Harness, code: &str| {
        let item = h.item(code);
        assert_eq!(h.owned(0, code), 0);
        assert_eq!(h.drops().last().map(|it| it.stack.item), Some(item));
        h.turn_the_day();
        let notes = h.notes();
        let days = notes.about("day");
        assert!(days.contains(&("no_room", "1")), "{code}: {days:?}");
    };
    // Only somebody who has come to survive gets notes.
    let mut h = Harness::pond(16).come_back();
    fill(&mut h);
    h.cast(0);
    let caught = h.tug(1200).expect("a bite");
    let caught = h.content.items.def(caught).expect("an item").code.clone();
    h.reel(0);
    check(&mut h, &caught);

    let herds = [("base:sheep", &[Harness::PEN][..])];
    let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
        (herd.room, herd.stock) = (0, 0.);
        for own in &mut herd.animals {
            Harness::mother(own);
            own.care.nursing = herd.hour + 99.;
        }
    });
    h.fence_in(2, &[]);
    h.in_hand(0, "base:bowl", 5);
    h.player(0).mode = GameMode::Survival;
    let mut h = h.come_back();
    fill(&mut h);
    h.follow(0, 2, 2., 0.6);
    // She may step aside in between.
    for _ in 0..4 {
        if h.drops().is_empty() {
            h.hold_at(0, 45, 2., 0.6);
        }
    }
    check(&mut h, "base:milk-bowl");
}

/// Five minutes without a find are worth a row, with the last refusal.
#[test]
fn long_searches_are_noted_when_they_end() {
    let mut h = Harness::playing(1);
    h.skip(200.);
    h.in_hand(0, "base:stick", 1);
    h.refresh();
    // The stick has started the time again.
    h.skip(200.);
    let pos = Harness::target(h.spawn);
    h.stamp(pos, h.id("base:granite"));
    let slot = h.equip(0, h.id("base:granite"));
    h.place(0, pos, slot);
    h.pump(2);
    // The granite in the hand is new as well.
    h.refresh();
    h.place(0, pos, slot);
    h.pump(2);
    h.skip(310.);
    assert_eq!(h.notes().about("stuck"), []);
    let start = h.spawn;
    h.move_player(start + DVec3::X * 2.);
    h.skip(20.);
    h.in_hand(0, "base:stone-knife", 1);
    h.refresh();
    let notes = h.notes();
    let stuck = notes.about("stuck");
    assert_eq!(stuck.len(), 1, "{:?}", notes.0);
    assert_eq!(stuck[0].0, "idle, refused placement: occupied cell");
    let seconds: f64 = stuck[0].1.parse().unwrap();
    assert!((330. ..335.).contains(&seconds), "{seconds}");
}

/// A fire is a first only once.
#[test]
fn the_first_fire_is_noted() {
    let (mut h, pit) = Harness::pit_scene(false, 5., false);
    h.in_hand(0, "base:torch", 1);
    for _ in 0..2 {
        h.interact(0, pit, HeldSlot::Hotbar(0));
        h.pump(2);
        let lit = h.id("base:fire-pit-lit");
        assert_eq!(h.block(pit), lit);
        // Put it out again without rain.
        h.set(pit, h.id("base:fire-pit").into());
        h.pump(2);
    }
    assert_eq!(h.notes().about("first"), [("fire", "")]);
}

/// Each death has one row with its cause and its place, whatever happens next.
#[test]
fn deaths_are_noted_where_they_happen() {
    let mut h = Harness::shaft();
    let edge = h.spawn + DVec3::X * 2.;
    let ground = BlockPos::from(edge - DVec3::Y);
    h.stamp(ground, h.id("base:granite"));
    h.move_player(edge);
    for y in 1..=6 {
        h.move_to(edge + DVec3::Y * f64::from(y));
    }
    h.survival().vitals.health = 1.;
    // The respawn takes the body away in the very tick of the landing.
    h.send(0, Respawn);
    h.move_to(edge);
    assert_eq!(h.survival().vitals.dead, None);
    assert_eq!(h.received::<Correction>(0).len(), 1);
    h.survival().vitals =
        Vitals::builder().health(0.5).satiety(0.).air(1.).build();
    // Hunger hurts once in a hundred ticks, for which nobody has to wait.
    h.pump(99);
    h.pump_until(|h| h.received::<Hurt>(0).len() == 2, 11);
    assert_eq!(h.survival().vitals.dead, Some(DamageCause::Starvation));
    // Whoever comes back dead has not died again.
    let mut h = h.restart();
    assert_eq!(h.survival().vitals.dead, Some(DamageCause::Starvation));
    let notes = h.notes();
    let causes = notes.about("death");
    assert_eq!(causes, [("fall", ""), ("starvation", "")]);
    let places = notes.0.iter().filter(|[name, ..]| name == "death");
    let places: Vec<_> = places.map(|[.., place]| place.as_str()).collect();
    let place = |pos: DVec3| format!("{:.1} {:.1} {:.1}", pos.x, pos.y, pos.z);
    assert_eq!(places, [place(edge), place(h.spawn)]);
}

/// Whoever dies of a stab finds the spear in the notes.
#[test]
fn a_deadly_stab_is_noted() {
    let mut h = Harness::playing(2);
    h.bare_ground();
    h.face(0, h.spawn - DVec3::Z * 2., 0.);
    h.face(1, h.spawn, 0.);
    h.in_hand(1, "base:stone-spear", 1);
    let world = h.server.world_mut();
    let mut players = world.query::<&mut PlayerVitals>();
    for mut state in players.iter_mut(world) {
        state.vitals.health = 1.;
    }
    h.send(1, Stab);
    h.pump(3);
    assert_eq!(h.received::<Hurt>(0).len(), 1);
    assert_eq!(h.notes().about("death"), [("spear", "")]);
}

/// Satiety comes from meals and goes with activity. A new life is no meal.
#[test]
fn satiety_is_that_of_the_player() {
    let mut h = Harness::shaft();
    let meals = h.in_hand(0, "base:roasted-bolete", 2);
    let food = h.content.items.def(meals.item).unwrap().food.unwrap();
    let start = Vitals::MAX_SATIETY - 5.;
    assert!(food.plain().unwrap().satiety > Some(10.));
    h.survival().vitals.satiety = start;
    let hold = Hold {
        slot: HeldSlot::Hotbar(0),
        target: None,
        press: 1,
    };
    h.send(0, HoldUse::Start(hold));
    let left = |h: &mut Harness| h.player(0).inventory.hotbar[0];
    while left(&mut h).unwrap().count == 2 {
        h.pump(1);
    }
    h.send(0, HoldUse::Release);
    h.pump(20);
    let end = h.survival().vitals.satiety;
    h.fall(12);
    h.send(0, Respawn);
    h.pump(3);
    assert_eq!(h.survival().vitals.dead, None);
    h.turn_the_day();
    let notes = h.notes();
    let [eaten, used] = ["satiety_in", "satiety_out"].map(|sum| notes.sum(sum));
    // Most of the meal is more than anybody can eat.
    assert!((5. ..6.).contains(&eaten), "{eaten}");
    // The ticks before the meal and around the fall take a little more.
    let lost = f64::from(start - end) + eaten;
    assert!(
        (lost..lost + 3.).contains(&(used + 0.01)),
        "{used} of {lost}"
    );
}

/// What finds no room on the first tick of a day belongs to that day.
#[test]
fn midnight_comes_before_the_notes_of_the_day() {
    let mut h = Harness::playing(1);
    let stone = Some(h.stack("base:stone", 64));
    h.player(0).inventory.hotbar.fill(stone);
    h.player(0).inventory.backpack.fill(stone);
    // Nothing lies around for a whole day, so begin shortly before midnight.
    let time = h.server.world().resource::<WorldClock>().time();
    h.jump_to((time.total_days().floor() + 1.) * 24. - 1.);
    let drop = DropSpawn::builder()
        .pos(h.spawn)
        .stack(h.stack("base:stick", 1))
        .velocity(Vec3::ZERO)
        .pickup_delay(Duration::from_secs(1))
        .build();
    h.server.world_mut().write_message(drop);
    h.pump(3);
    // The stick can be picked up from the tick on in which the day changes.
    h.turn_the_day();
    h.turn_the_day();
    let notes = h.notes();
    let mut full = notes.about("day");
    full.retain(|(name, _)| *name == "no_room");
    assert_eq!(full, [("no_room", "0"), ("no_room", "1")]);
}

/// What the body uses up in bed before midnight counts for the evening, as it would awake.
#[test]
fn an_evening_in_bed_belongs_to_the_old_day() {
    let [awake, slept] = [false, true].map(|sleeps| {
        let mut h = Harness::evening(1, Harness::START + 14.);
        let bed = h.make_bed();
        if sleeps {
            h.lie_down(0, bed);
            h.sleep_in(0);
        } else {
            while h.hours() < Harness::START + 18.1 {
                h.pump(20);
            }
        }
        h.notes().sum("satiety_out")
    });
    assert!(awake > 40., "{awake}");
    // Joining takes more ticks when the disk is busy, but the evening is most of it.
    assert!((awake - slept).abs() < 5., "{awake} {slept}");
}

/// A finished piece without room counts even if nobody comes close enough to pick it up.
#[test]
fn pieces_without_room_count_from_afar() {
    let (mut h, pos) = Harness::workplace(1);
    let far = h.spawn - DVec3::X;
    h.move_player(far);
    h.lay(0, pos);
    let pattern = h.pattern("base:stone-shovel-head");
    h.craft(0, pos, CraftAction::Choose(pattern.output));
    let sticks = Some(h.stack("base:stick", 64));
    let mut player = h.player(0);
    player.inventory.hotbar[1..].fill(sticks);
    player.inventory.backpack.fill(sticks);
    for (x, z) in Harness::rim(&pattern) {
        h.craft(0, pos, CraftAction::Shape(x, z));
    }
    h.pump(40);
    assert_eq!(h.spilled(), [("base:stone-shovel-head", 1)]);
    h.turn_the_day();
    assert!((h.notes().sum("no_room") - 1.).abs() < 1e-9);
}

/// Whatever hands do to animals and to each other is noted like everything else.
#[test]
fn refused_hands_are_noted() {
    let mut h = Harness::playing(1);
    let [yaw, pitch] = [0.; 2];
    let refused = |h: &mut Harness, find: &str| {
        h.pump(2);
        h.skip(310.);
        // Anything new ends the search.
        h.in_hand(0, find, 1);
        h.refresh();
    };
    h.send(0, Stab);
    refused(&mut h, "base:stick");
    h.send(
        0,
        Pat {
            yaw,
            pitch,
            bell: false,
        },
    );
    refused(&mut h, "base:stone-knife");
    h.send(0, SetDown { yaw, pitch });
    refused(&mut h, "base:clay");
    let notes = h.notes();
    let stuck = notes.about("stuck");
    let details: Vec<_> = stuck.iter().map(|(detail, _)| *detail).collect();
    assert_eq!(
        details,
        [
            "idle, refused stab: no weapon in the main hand",
            "idle, refused pat: no free hands",
            "idle, refused set down: empty arms",
        ]
    );
}

/// The last refusal names what the player tried, and mining counts as well.
#[test]
fn refused_mining_is_noted() {
    let mut h = Harness::playing(1);
    let near = Harness::target(h.spawn);
    h.stamp(near, h.id("base:granite"));
    let far = BlockPos(near.0 + 20 * IVec3::X);
    let finds = ["base:stick", "base:stone-knife"];
    for (pos, find) in [near, far].into_iter().zip(finds) {
        h.send(0, MiningTarget::from(Some(pos)));
        h.pump(2);
        h.send(0, MiningTarget::from(None));
        h.pump(2);
        h.skip(310.);
        h.in_hand(0, find, 1);
        h.refresh();
    }
    let notes = h.notes();
    let stuck = notes.about("stuck");
    let details: Vec<_> = stuck.iter().map(|(detail, _)| *detail).collect();
    assert_eq!(
        details,
        [
            "idle, refused mining: the held tool is too weak",
            "idle, refused mining: out of reach",
        ]
    );
}

/// A request that comes too late for its container is refused like any other.
#[test]
fn late_container_requests_are_noted() {
    let mut h = Harness::playing(1);
    let pos = Harness::target(h.spawn);
    h.stamp(pos, h.id("base:chest"));
    h.act(InventoryAction::OpenChest(pos));
    let snapshots = h.received::<InventorySnapshot>(0);
    let view = snapshots.last().unwrap().chest;
    assert_eq!(view.map(|view| view.pos), Some(pos));
    let air = h.id("core:air");
    assert!(ChunkMap::set_block(h.server.world_mut(), pos, air));
    // The screen on the other side has not closed yet.
    let request = InventoryRequest {
        seq: 2,
        action: InventoryAction::Gather(SlotRef::Chest(0)),
        chest: Some(pos),
    };
    h.send(0, request);
    h.pump(2);
    h.skip(310.);
    h.in_hand(0, "base:stick", 1);
    h.refresh();
    let refused = "idle, refused container action: the container is closed";
    let notes = h.notes();
    let stuck = notes.about("stuck");
    assert_eq!(stuck.len(), 1);
    assert_eq!(stuck[0].0, refused);
}

/// A click for another slot or another item than the server knows leaves a trace.
#[test]
fn stale_clicks_are_noted() {
    let mut h = Harness::playing(1);
    let pos = Harness::target(h.spawn);
    h.stamp(pos, h.id("base:granite"));
    let clicks = [(1, None), (0, Some(h.item("base:stick")))];
    let finds = ["base:stick", "base:stone-knife"];
    for ((slot, expected_item), find) in clicks.into_iter().zip(finds) {
        h.player(0).inventory.hotbar[0] = None;
        let slot = HeldSlot::Hotbar(slot);
        h.send(
            0,
            Interact::builder()
                .pos(pos)
                .slot(slot)
                .expected_item(expected_item)
                .build(),
        );
        h.pump(2);
        h.skip(310.);
        h.in_hand(0, find, 1);
        h.refresh();
    }
    let notes = h.notes();
    let stuck = notes.about("stuck");
    // Whether the player was idle does not matter here.
    let details: Vec<_> = stuck
        .iter()
        .filter_map(|it| it.0.split_once(", "))
        .collect();
    assert_eq!(details.len(), 2);
    let reasons = [
        "refused click: the slot is not in the hand any more",
        "refused click: the hand holds another item than the click names",
    ];
    assert_eq!([details[0].1, details[1].1], reasons);
}

/// The off-hand leaves a pot over the fire, and says so.
#[test]
fn the_offhand_takes_no_pot() {
    let mut h = Harness::playing(1);
    let pos = BlockPos(Harness::target(h.spawn).0 + IVec3::X * 2);
    h.stamp(BlockPos(pos.0 - IVec3::Y), h.id("base:planks"));
    h.stamp(pos, h.id("base:fire-pit"));
    let top = Some(PitTop::Pot(Pot::WATER));
    h.set_pit(
        pos,
        FireState::Pit(Coals {
            ash: 0.,
            fuel_hours: 1.,
            top,
        }),
    );
    h.interact(0, pos, HeldSlot::Offhand);
    h.pump(2);
    assert_eq!(h.layer(pos).fires[&pos.local()].top().copied(), top);
    h.skip(310.);
    h.in_hand(0, "base:stick", 1);
    h.refresh();
    let notes = h.notes();
    let refused =
        "refused fire pit: only the main hand takes things off a fire";
    assert!(notes.about("stuck")[0].0.ends_with(refused));
}

/// Creative players leave no notes, and neither does the server for them.
#[test]
fn creative_worlds_have_no_notes() {
    let mut world = TestWorld::new();
    world.0.creation.as_mut().unwrap().game_mode = GameMode::Creative;
    let mut h = Harness::enter(world, 1);
    h.in_hand(0, "base:stone-knife", 1);
    h.refresh();
    let h = h.restart();
    assert!(!h.save.0.world_dir.join("playlog").exists());
}

/// A broken folder costs no play, and nothing is lost once it works again.
#[test]
fn failed_writes_wait_for_the_next_save() {
    let world = TestWorld::new();
    let path = world.0.world_dir.join("playlog");
    fs::write(&path, "in the way").unwrap();
    let mut h = Harness::enter(world, 1);
    h.server.world_mut().resource_mut::<ServerConfig>().pausable = true;
    h.send(0, Pause(true));
    h.pump(3);
    h.send(0, Pause(false));
    h.pump(3);
    assert_eq!(fs::read_to_string(&path).unwrap(), "in the way");
    fs::remove_file(&path).unwrap();
    h.in_hand(0, "base:stone-knife", 1);
    h.refresh();
    let notes = h.notes();
    assert_eq!(notes.about("join").len(), 1);
    assert_eq!(notes.about("first"), [("base:stone-knife", "")]);
}

/// Stopping the server ends the notes of everybody who is still there.
#[test]
fn stopping_the_server_says_goodbye() {
    let world = TestWorld::new();
    let (server, client) = LocalTransport::pair();
    let handle = ServerHandle::spawn(world.0.clone(), server).unwrap();
    let mut client = Harness::client(client);
    client.update();
    client.world_mut().write_message(Hello {
        protocol_version: PROTOCOL_VERSION,
        player_name: "Ada".into(),
        view_radius: 1,
    });
    let start = Instant::now();
    while client.world().resource::<Inbox<Welcome>>().0.is_empty() {
        assert!(start.elapsed() < Duration::from_secs(15), "no welcome");
        std::thread::sleep(ServerPlugin::TICK / 10);
        client.update();
    }
    handle.request_stop();
    handle.join().unwrap();
    let notes = world.notes("Ada");
    let events: Vec<_> = notes.0.iter().map(|[name, ..]| name).collect();
    // The day has not ended, but nobody else keeps what it has cost so far.
    assert_eq!(events[0], "join");
    assert_eq!(events[events.len() - 1], "leave");
    assert!(
        events[1..events.len() - 1]
            .iter()
            .all(|name| *name == "day")
    );
}
