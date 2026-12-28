//! Beds: the night passes at once, exactly as if it had been waited out, and the dead return.
use bevy::{math::DVec3, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_climate::{ClimateClock, GameTime};
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, CellState, ChestSlots, DamageCause, Feat,
    GameMode, HeldSlot, InventoryAction, ItemStack, SEA_LEVEL, SignText,
    Vitals,
};
use voxelith_protocol::{
    BedNotice, ColumnClimate, Correction, Craft, CraftAction, Hold, HoldUse,
    InventoryRequest, MiningTarget, Pause, PlayerMove, PlayerName, PlayerPose,
    Progress, Respawn, Rise, Stab, WriteSign,
};
use voxelith_server::{
    ChunkMap, DropSpawn, PlayerVitals, ServerConfig, WorldClock,
};

use super::harness::{Harness, TestWorld};

const HAND: HeldSlot = HeldSlot::Hotbar(0);

/// Everything that a night changes, read at one moment.
#[derive(Debug, TypedBuilder)]
struct Morning {
    hours: f64,
    vitals: Vitals,
    /// Food in the bag, in the chest, on the ground and over the fire.
    food: Vec<ItemStack>,
    /// The blocks of the open pit, the dry pit, the kiln and the stub.
    cells: [CellState; 4],
    fuel: [f32; 2],
}

impl Harness {
    /// The first hour of a new world, six in the morning on the first of August.
    pub(super) const START: f64 = 1518.;

    /// Make days short enough to wait for a morning, and start in the given hour.
    pub(super) fn evening(players: usize, hour: f64) -> Self {
        Self::evening_of(10., players, hour)
    }

    /// Start in the given hour of a day with this many minutes.
    fn evening_of(minutes: f64, players: usize, hour: f64) -> Self {
        let mut save = TestWorld::new();
        let rules = save.0.creation.as_mut().expect("new world");
        rules.calendar.minutes_per_day = minutes;
        let mut h = Self::yard_in(save, players);
        // The jump is no meal missed.
        h.modes(GameMode::Creative);
        h.jump_to(hour);
        h.modes(GameMode::Survival);
        h
    }

    /// Switch all players.
    fn modes(&mut self, mode: GameMode) {
        for player in 0..self.clients.len() {
            self.player(player).mode = mode;
        }
    }

    /// Name a cell by its distance from the feet of a player at the spawn.
    fn near(&self, x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos(self.spawn.floor().as_ivec3() + IVec3::new(x, y, z))
    }

    /// Name the place of an open and of a roofed pit, low enough for rain and beside the yard.
    fn pits(&self) -> [BlockPos; 2] {
        [-3, 3].map(|z| {
            let pos = self.near(-8, 0, z);
            BlockPos(pos.0.with_y(SEA_LEVEL + 4))
        })
    }

    /// Put a bed next to the spawn, with its head in the north.
    pub(super) fn make_bed(&mut self) -> BlockPos {
        // Spawns lie on a grid of 16, so both halves are in the chunk of the feet.
        let bed = self.near(2, 0, 1);
        for (code, z) in [("base:hay-bed", 0), ("base:hay-bed-head", -1)] {
            let id = self.id(code);
            // Both halves are known edits, which a restart has to bring back.
            let layer = self.layer_mut(bed);
            let pos = BlockPos(bed.0 + IVec3::Z * z);
            assert_eq!(pos.chunk(), bed.chunk(), "one file holds the bed");
            layer.set_edited(pos.local(), id);
        }
        bed
    }

    /// Click on the bed and wait for the answer.
    pub(super) fn lie_down(&mut self, client: usize, bed: BlockPos) {
        self.interact(client, bed, HAND);
        self.pump(2);
    }

    /// Wait until a sleeper has seen the whole night pass, however many ticks that takes.
    pub(super) fn sleep_in(&mut self, client: usize) {
        // Nothing passes before the screen has turned black.
        self.pump(38);
        let morning = Some(&BedNotice::Morning);
        self.pump_until(
            |h| h.received::<BedNotice>(client).last() == morning,
            200,
        );
    }

    /// Read the clock in hours.
    pub(super) fn hours(&self) -> f64 {
        let clock = self.server.world().resource::<WorldClock>();
        clock.time().total_hours
    }

    /// Read where a player stands according to the server.
    fn feet(&mut self, client: usize) -> DVec3 {
        let world = self.server.world_mut();
        let name = format!("Player{client}");
        world
            .query::<(&PlayerName, &PlayerPose)>()
            .iter(world)
            .find(|(player, _)| player.0 == name)
            .expect("admitted player")
            .1
            .position
    }

    /// Kill the first player and send the body back at once.
    pub(super) fn die(&mut self) -> DVec3 {
        let world = self.server.world_mut();
        let mut players = world.query::<&mut PlayerVitals>();
        let mut state = players.single_mut(world).expect("only player");
        state.vitals.dead = Some(DamageCause::Fall);
        self.send(0, Respawn);
        self.pump(2);
        assert!(self.survival().vitals.dead.is_none());
        self.feet(0)
    }

    /// Find an evening that stays dry until rain falls on an open cell in the night.
    fn rainy_night(&self, pos: BlockPos) -> f64 {
        let generator = self.generator();
        let calendar = self.server.world().resource::<WorldClock>().calendar();
        let clock = ClimateClock::new(generator.climate_seed(), calendar);
        let column = pos.column();
        let grid =
            ColumnClimate::from((column, &generator.column_climate(column)));
        let rains = |start: f64, minutes: std::ops::Range<i32>| {
            minutes.into_iter().any(|minute| {
                let total_hours = start + f64::from(minute) / 60.;
                let instant = clock.instant(&GameTime { total_hours });
                grid.weather_at(pos, &instant).is_rain()
            })
        };
        (67..2000)
            .map(|day| f64::from(day * 24 + 20))
            .find(|&start| !rains(start, 0..90) && rains(start, 90..480))
            .expect("a night with rain")
    }

    /// Prepare everything that a night can change, right after the evening has come.
    fn camp(&mut self) {
        let food = self.stack("base:bolete", 5);
        self.player(0).inventory.backpack[3] = Some(food);
        let mut state = self.survival();
        state.vitals = Vitals::builder()
            .health(6.)
            .satiety(1000.)
            .air(Vitals::MAX_AIR)
            .build();

        // Both pits have fuel for longer than the night, and only one has a roof.
        let granite = self.id("base:granite");
        for pit in self.pits() {
            self.stamp(BlockPos(pit.0 - IVec3::Y), granite);
            self.set(pit, self.id("base:fire-pit-lit").into());
            self.set_pit(pit, self.raw_pit(20.));
        }
        let [_, dry] = self.pits();
        self.stamp(BlockPos(dry.0 + 3 * IVec3::Y), granite);

        // The kiln is done hours before the morning.
        let kiln = self.near(4, 0, 4);
        let raw = "base:storage-vessel-raw";
        self.dig_in(kiln, raw);
        self.set(kiln, self.holding("base:kiln-lit", Some(raw)));
        self.hurry(kiln, 6.);

        // Three days are over for this stub in the middle of the night at the latest.
        let stub = self.near(-5, 0, 0);
        let soil = self.id("base:soil-medium-grass");
        self.stamp(BlockPos(stub.0 - IVec3::Y), soil);
        self.stamp(stub, self.id("base:reed-cut"));
        #[expect(clippy::cast_sign_loss, reason = "days after the start")]
        let cut = self.hours() as u32 - 68;
        self.layer_mut(stub).tended.insert(stub.local(), cut);

        let chest = self.near(4, 0, -4);
        self.stamp(chest, self.id("base:chest"));
        let mut slots = ChestSlots::default();
        slots.0[2] = Some(food);
        self.layer_mut(chest).chests.insert(chest.local(), slots);
        let drop = DropSpawn::builder()
            .pos(self.spawn + DVec3::Z * 5.)
            .stack(food)
            .velocity(Vec3::ZERO)
            .build();
        self.server.world_mut().write_message(drop);
        self.pump(2);
    }

    /// Read what has become of the camp.
    fn morning(&mut self) -> Morning {
        let [open, dry] = self.pits();
        let (kiln, stub) = (self.near(4, 0, 4), self.near(-5, 0, 0));
        let chest = self.near(4, 0, -4);
        let stored = self.layer(chest).chests.get(&chest.local());
        let stored = stored.expect("chest").0[2].expect("stored food");
        let own = self.player(0).inventory.backpack[3].expect("own food");
        let mut food = vec![own, stored];
        food.extend(self.ground_items().iter().map(|(_, stack, _)| *stack));
        food.extend(
            [open, dry].map(|pit| self.pit(pit).1.expect("full rack").stack),
        );
        Morning::builder()
            .hours(self.hours())
            .vitals(self.survival().vitals.clone())
            .food(food)
            .cells([open, dry, kiln, stub].map(|pos| self.cell(pos)))
            .fuel([open, dry].map(|pit| self.pit(pit).0))
            .build()
    }
}

/// Meters, food, fires, a kiln, rain and a stub cannot tell sleep from patience.
#[test]
fn a_night_in_bed_equals_a_night_awake() {
    let mut start = None;
    let [awake, slept] = [false, true].map(|sleeps| {
        let mut h = Harness::evening(1, Harness::START + 14.);
        let night = *start.get_or_insert_with(|| h.rainy_night(h.pits()[0]));
        h.modes(GameMode::Creative);
        h.jump_to(night);
        h.modes(GameMode::Survival);
        h.camp();
        let bed = h.make_bed();
        let morning = night + 10.;
        assert_eq!(morning % 24., 6.);
        if sleeps {
            h.lie_down(0, bed);
            h.sleep_in(0);
            assert_eq!(
                h.received::<BedNotice>(0),
                [BedNotice::Lying, BedNotice::Morning]
            );
        } else {
            while h.hours() < morning {
                h.pump(20);
            }
        }
        // The season catches up on another thread.
        let stub = h.near(-5, 0, 0);
        h.pump_until(|h| h.cell(stub) != h.id("base:reed-cut").into(), 200);
        while h.hours() < morning + 0.5 {
            h.pump(1);
        }
        let state = h.morning();
        assert_eq!(
            state.cells,
            [
                h.id("base:fire-pit").into(),
                h.id("base:fire-pit-lit").into(),
                h.id("base:storage-vessel").into(),
                h.id("base:reed-lower").into(),
            ]
        );
        state
    });
    // Two ticks are the most that rounding and the loop above can differ by.
    let near = |a: f32, b: f32, by: f32| (a - b).abs() <= by;
    assert!((awake.hours - slept.hours).abs() < 0.01);
    assert_eq!(awake.cells, slept.cells);
    assert_eq!(awake.food, slept.food);
    assert!(awake.food.iter().all(|food| food.spoil != Some(0)));
    for (a, b) in awake.fuel.into_iter().zip(slept.fuel) {
        assert!(near(a, b, 0.01), "{awake:?}\n{slept:?}");
        assert!(a > 0. && a < 19.);
    }
    assert!(awake.fuel[0] > awake.fuel[1] + 0.5, "{awake:?}");
    let (a, b) = (awake.vitals, slept.vitals);
    assert!(near(a.satiety, b.satiety, 0.1), "{a:?} {b:?}");
    assert!(a.satiety < 1000. - 200., "{a:?}");
    assert!(
        near(a.health, b.health, 0.02) && a.health > 7.,
        "{a:?} {b:?}"
    );
}

/// The meter can reach zero in bed, but hunger bites only after the morning.
#[test]
fn nobody_starves_in_bed() {
    let mut h = Harness::evening(1, Harness::START + 14.);
    let bed = h.make_bed();
    h.survival().vitals = Vitals::builder()
        .health(3.)
        .satiety(4.)
        .air(Vitals::MAX_AIR)
        .build();
    h.lie_down(0, bed);
    h.sleep_in(0);
    let vitals = h.survival().vitals.clone();
    assert_eq!((vitals.health, vitals.satiety, vitals.dead), (3., 0., None));
    // The hours that are gone are no budget for a jump across the yard.
    let place = h.feet(0);
    h.move_to(place + DVec3::NEG_X * 5.);
    assert_eq!(h.received::<Correction>(0).len(), 1);
    assert_eq!(h.feet(0), place);
    h.pump(101);
    assert_eq!(h.survival().vitals.health, 2.5);
}

/// Whoever gets up before the morning has only spent the seconds in bed.
#[test]
fn a_sleeper_can_get_up() {
    let mut h = Harness::evening(1, Harness::START + 14.);
    let bed = h.make_bed();
    let ways: [fn(&mut Harness, BlockPos); 4] = [
        |h, _| h.send(0, Rise),
        |h, bed| h.interact(0, bed, HAND),
        |h, _| {
            let mut pose = PlayerPose::builder()
                .position(h.feet(0))
                .yaw(0.)
                .pitch(0.)
                .build();
            pose.position.x -= 0.1;
            h.send(0, PlayerMove(pose));
        },
        |h, _| {
            let feet = h.near(0, 0, 0);
            h.set(feet, h.id("base:fire-pit-lit").into());
        },
    ];
    for (round, way) in ways.into_iter().enumerate() {
        let before = h.hours();
        h.lie_down(0, bed);
        way(&mut h, bed);
        h.pump(60);
        let notices = h.received::<BedNotice>(0);
        assert_eq!(notices.len(), 2 * round + 2, "{round}: {notices:?}");
        assert!(notices.ends_with(&[BedNotice::Lying, BedNotice::Risen]));
        assert!(h.hours() - before < 0.5, "round {round}");
    }
}

/// A second click still counts in the very tick that would let the night pass.
#[test]
fn a_click_beats_the_morning() {
    for wait in 30.. {
        let mut h = Harness::evening(1, Harness::START + 14.);
        let bed = h.make_bed();
        let before = h.hours();
        h.lie_down(0, bed);
        h.pump(wait);
        if h.hours() - before > 0.5 {
            assert!(wait > 30, "the night passed too soon");
            break;
        }
        assert!(wait < 60, "the night never passed");
        h.interact(0, bed, HAND);
        h.clients[0].update();
        h.pump(5);
        let notices = h.received::<BedNotice>(0);
        assert_eq!(notices, [BedNotice::Lying, BedNotice::Risen], "{wait}");
        assert!(h.hours() - before < 0.5, "{wait}");
    }
}

/// Whatever a sleeper wants to do means getting up first, and then it happens.
#[test]
fn every_request_wakes_the_sleeper() {
    use BedNotice::{Lying, Morning, Risen};
    let requests: [fn(&mut Harness); 10] = [
        |h| {
            let pos = h.near(0, 0, -2);
            h.place(0, pos, HAND);
        },
        |h| {
            let pos = h.near(0, -1, -2);
            h.send(0, MiningTarget(Some(pos)));
        },
        |h| {
            let pos = h.near(0, -1, -2);
            h.interact(0, pos, HAND);
        },
        |h| {
            let pos = h.near(0, -1, -2);
            let action = CraftAction::Choose(h.item("base:stone-axe"));
            h.send(0, Craft { pos, action });
        },
        |h| h.send(0, Stab),
        |h| {
            let (pos, text) = (h.near(0, -1, -2), SignText::default());
            h.send(0, WriteSign { pos, text });
        },
        |h| {
            let (seq, action, chest) = (1, InventoryAction::Select(1), None);
            h.send(0, InventoryRequest { seq, action, chest });
        },
        |h| {
            let action = InventoryAction::Drop { all: false };
            let (seq, chest) = (1, None);
            h.send(0, InventoryRequest { seq, action, chest });
        },
        |h| {
            let target = None;
            h.send(0, HoldUse::Start(Hold { slot: HAND, target }));
        },
        |h| {
            // Letting go of a button in the same tick changes nothing about it.
            let pos = h.near(0, -1, -2);
            h.send(0, MiningTarget(Some(pos)));
            h.send(0, MiningTarget(None));
        },
    ];
    for (round, request) in requests.into_iter().enumerate() {
        let mut h = Harness::evening(1, Harness::START + 14.);
        let bed = h.make_bed();
        h.in_hand(0, "base:planks", 2);
        let before = h.hours();
        h.lie_down(0, bed);
        request(&mut h);
        h.pump(60);
        assert_eq!(h.received::<BedNotice>(0), [Lying, Risen], "{round}");
        assert!(h.hours() - before < 0.5, "round {round}");
        let placed = h.code(h.near(0, 0, -2)) == "planks";
        assert_eq!(placed, round == 0, "round {round}");
    }
    // The client lets go of everything by itself as soon as the eyes are closed.
    let mut h = Harness::evening(1, Harness::START + 14.);
    let bed = h.make_bed();
    h.lie_down(0, bed);
    h.send(0, MiningTarget(None));
    h.send(0, HoldUse::Release);
    h.sleep_in(0);
    assert_eq!(h.received::<BedNotice>(0), [Lying, Morning]);
}

/// Requests of the very tick in which a player lies down count in the order in which the
/// server answers them.
#[test]
fn requests_after_lying_down_wake_at_once() {
    use BedNotice::{Lying, Morning, Risen};
    type Way = fn(&mut Harness, BlockPos, BlockPos);
    let ways: [(Way, bool); 9] = [
        (|h, bed, _| h.interact(0, bed, HAND), false),
        (
            |h, bed, door| {
                h.interact(0, bed, HAND);
                h.interact(0, door, HAND);
            },
            true,
        ),
        (
            |h, bed, door| {
                h.interact(0, door, HAND);
                h.interact(0, bed, HAND);
            },
            false,
        ),
        (
            |h, bed, door| {
                for pos in [bed, door, bed] {
                    h.interact(0, pos, HAND);
                }
            },
            true,
        ),
        (
            |h, bed, _| {
                h.interact(0, bed, HAND);
                h.send(0, Rise);
            },
            true,
        ),
        (
            |h, bed, door| {
                h.interact(0, bed, HAND);
                h.send(0, MiningTarget(Some(door)));
            },
            true,
        ),
        (
            |h, bed, _| {
                h.interact(0, bed, HAND);
                let target = None;
                h.send(0, HoldUse::Start(Hold { slot: HAND, target }));
            },
            true,
        ),
        (
            |h, bed, pos| {
                h.interact(0, bed, HAND);
                let action = CraftAction::Shape(0, 0);
                h.send(0, Craft { pos, action });
            },
            true,
        ),
        (
            // Whoever picks another slot and then clicks has every right to sleep.
            |h, bed, _| {
                let action = InventoryAction::Drop { all: false };
                let (seq, chest) = (1, None);
                h.send(0, InventoryRequest { seq, action, chest });
                h.interact(0, bed, HAND);
            },
            false,
        ),
    ];
    for (round, (way, risen)) in ways.into_iter().enumerate() {
        let mut h = Harness::evening(1, Harness::START + 14.);
        let bed = h.make_bed();
        let door = h.near(0, 0, -2);
        h.stamp(door, h.id("base:door"));
        h.stamp(BlockPos(door.0 + IVec3::Y), h.id("base:door-upper"));
        h.in_hand(0, "base:blueberry", 3);
        h.survival().vitals.satiety = 750.;
        let before = h.hours();
        way(&mut h, bed, door);
        h.pump_until(|h| h.received::<BedNotice>(0).len() == 2, 200);
        let notices = [Lying, if risen { Risen } else { Morning }];
        assert_eq!(h.received::<BedNotice>(0), notices, "round {round}");
        assert_eq!(h.hours() - before < 0.5, risen, "round {round}");
        let open = h.code(door) == "door-open";
        assert_eq!(open, (1..=3).contains(&round), "round {round}");
    }
}

/// Food from the fire fills the hand, so the last click names a hand that is not there any
/// more. The one before has already ended the night.
#[test]
fn a_stale_click_does_not_hide_the_one_before() {
    let mut h = Harness::evening(1, Harness::START + 14.);
    let bed = h.make_bed();
    let pit = h.near(0, 0, -2);
    h.set(pit, h.id("base:fire-pit").into());
    h.set_pit(pit, h.raw_pit(0.));
    let before = h.hours();
    for pos in [bed, pit, bed] {
        h.interact(0, pos, HAND);
    }
    h.pump(60);
    let food = h.player(0).inventory.held(HAND).map(|stack| stack.count);
    assert_eq!(food, Some(3), "the food came along");
    let notices = h.received::<BedNotice>(0);
    assert_eq!(notices, [BedNotice::Lying, BedNotice::Risen]);
    assert!(h.hours() - before < 0.5);
}

/// The tools and weapons of this age get a sleeper up like everything else, and then do
/// what they are for.
#[test]
fn work_and_weapons_wake_the_sleeper() {
    type Way = fn(&mut Harness, BlockPos);
    type Done = fn(&Harness, BlockPos) -> bool;
    let ways: [(&str, &str, Way, Done); 4] = [
        (
            "base:sign",
            "base:stick",
            |h, pos| {
                let text = SignText::try_from("up".to_owned()).unwrap();
                h.send(0, WriteSign { pos, text });
            },
            |h, pos| h.layer(pos).signs.contains_key(&pos.local()),
        ),
        (
            "base:soil-low",
            "base:stone-hoe",
            |h, pos| h.interact(0, pos, HAND),
            |h, pos| h.code(pos) == "farmland-low",
        ),
        (
            "base:scaffold",
            "base:scaffold",
            |h, pos| {
                h.place(0, pos, HAND);
            },
            |h, pos| h.code(BlockPos(pos.0 + IVec3::Y)) == "scaffold",
        ),
        (
            "base:granite",
            "base:stone-spear",
            |h, _| {
                let target = None;
                h.send(0, HoldUse::Start(Hold { slot: HAND, target }));
            },
            |h, _| h.spilled() == [("base:stone-spear", 1)],
        ),
    ];
    for (block, item, way, done) in ways {
        let mut h = Harness::evening(1, Harness::START + 14.);
        let bed = h.make_bed();
        let pos = h.near(0, 0, -2);
        h.stamp(pos, h.id(block));
        h.in_hand(0, item, 1);
        let before = h.hours();
        h.lie_down(0, bed);
        way(&mut h, pos);
        h.pump(60);
        let notices = h.received::<BedNotice>(0);
        assert_eq!(notices, [BedNotice::Lying, BedNotice::Risen], "{item}");
        assert!(h.hours() - before < 0.5, "{item}");
        assert!(done(&h, pos), "{item}");
    }
}

/// Whatever the hands were doing ends in bed, even if no release ever arrives.
#[test]
fn hands_rest_in_bed() {
    let mut h = Harness::evening(1, Harness::START + 14.);
    let bed = h.make_bed();
    let planks = h.near(0, 0, -2);
    h.stamp(planks, h.id("base:planks"));
    let food = h.in_hand(0, "base:blueberry", 3);
    h.survival().vitals.satiety = 750.;
    h.send(0, MiningTarget(Some(planks)));
    let target = None;
    h.send(0, HoldUse::Start(Hold { slot: HAND, target }));
    h.pump(5);
    h.interact(0, bed, HAND);
    // Both would be done long before the night passes.
    h.pump(39);
    assert_eq!(h.received::<BedNotice>(0), [BedNotice::Lying]);
    let held = h.player(0).inventory.held(HAND).copied();
    assert_eq!(held, Some(food));
    h.pump(5);
    assert_eq!(h.code(planks), "planks");
}

/// The menu stops the night at once, and the sleeper goes on from there.
#[test]
fn a_pause_stops_the_night() {
    let minutes = 120.;
    let mut h = Harness::evening_of(minutes, 1, Harness::START + 14.);
    let world = h.server.world_mut();
    world.resource_mut::<ServerConfig>().pausable = true;
    let bed = h.make_bed();
    let before = h.hours();
    h.lie_down(0, bed);
    h.pump_until(|h| h.hours() > before + 0.2, 120);
    let start = h.hours();
    h.send(0, Pause(true));
    h.clients[0].update();
    h.pump(1);
    let paused = h.hours();
    let step = 24. / (minutes * 60. * 20.);
    assert!(paused - start < 1.5 * step, "{} hours", paused - start);
    h.pump(20);
    assert_eq!(h.hours().to_bits(), paused.to_bits());
    h.send(0, Pause(false));
    h.pump_until(
        |h| h.received::<BedNotice>(0).last() == Some(&BedNotice::Morning),
        400,
    );
}

/// Every click moves the respawn point, but only the night invites to sleep.
#[test]
fn a_bed_by_day_is_only_a_respawn_point() {
    use BedNotice::{Lying, Risen, TooEarly};
    let mut h = Harness::evening(1, Harness::START + 1.);
    let bed = h.make_bed();
    // Each jump ends a quarter past the hour, and a world starts at six in the morning.
    for (hour, answer) in [
        (Harness::START + 2., TooEarly),
        (Harness::START + 12., TooEarly),
        (Harness::START + 13., Lying),
        (Harness::START + 22., Lying),
        (Harness::START + 23., TooEarly),
    ] {
        h.modes(GameMode::Creative);
        h.jump_to(hour);
        h.modes(GameMode::Survival);
        let seen = h.received::<BedNotice>(0).len();
        h.lie_down(0, bed);
        assert_eq!(h.received::<BedNotice>(0)[seen..], [answer], "{hour}");
        if answer == Lying {
            h.send(0, Rise);
            h.pump(2);
            assert_eq!(h.received::<BedNotice>(0).last(), Some(&Risen));
        }
        let top = bed.0.as_dvec3() + DVec3::new(0.5, 5. / 16., 0.5);
        assert_eq!(h.die(), top);
        let spawn = h.spawn;
        h.move_player(spawn);
    }
}

/// A bed that is gone or walled up sends the body to the world spawn and says why.
#[test]
fn the_dead_need_a_bed_with_room() {
    let mut h = Harness::evening(1, Harness::START + 2.);
    let bed = h.make_bed();
    let head = BlockPos(bed.0 - IVec3::Z);
    let granite = h.id("base:granite");
    h.lie_down(0, bed);
    // The other half serves while there is a stone over the one that was clicked.
    h.set(BlockPos(bed.0 + IVec3::Y), granite.into());
    let top = |pos: BlockPos, height: f64| {
        pos.0.as_dvec3() + DVec3::new(0.5, height / 16., 0.5)
    };
    // The pillow is a little higher than the rest.
    assert_eq!(h.die(), top(head, 6.));
    h.set(BlockPos(head.0 + 2 * IVec3::Y), granite.into());
    // The head has room below the stone only for somebody shorter.
    assert_eq!(h.die(), h.spawn);
    assert_eq!(h.received::<BedNotice>(0)[1..], [BedNotice::Blocked]);
    // A blocked bed is remembered, and serves again once it is free.
    h.set(BlockPos(bed.0 + IVec3::Y), BlockId::AIR.into());
    assert_eq!(h.die(), top(bed, 5.));
    let spawn = h.spawn;
    h.move_player(spawn);
    h.break_down(head);
    assert_eq!(h.die(), h.spawn);
    assert_eq!(h.received::<BedNotice>(0)[2..], [BedNotice::Missing]);
    // The reason is given once, because nothing is left to look for.
    assert_eq!(h.die(), h.spawn);
    assert_eq!(h.received::<BedNotice>(0).len(), 3);
}

/// Distance and a restart keep the bed, whose chunk is read before anybody judges it.
#[test]
fn a_bed_far_away_is_loaded_first() {
    for exists in [true, false] {
        let mut h = Harness::evening(1, Harness::START + 2.);
        let bed = h.make_bed();
        h.lie_down(0, bed);
        if !exists {
            h.break_down(bed);
        }
        let away = h.spawn + DVec3::X * f64::from(5 * CHUNK_SIZE);
        h.move_player(away);
        h.pump_until(
            |h| {
                let chunks = h.server.world().resource::<ChunkMap>();
                !chunks.0.contains_key(&bed.chunk())
            },
            300,
        );
        let top = bed.0.as_dvec3() + DVec3::new(0.5, 5. / 16., 0.5);
        let expected = if exists { top } else { h.spawn };
        assert_eq!(h.die(), expected);
        let notices = h.received::<BedNotice>(0);
        assert_eq!(notices.contains(&BedNotice::Missing), !exists);
    }
}

/// A disk that fails for a moment costs one trip to the bed, not the bed itself.
#[test]
fn an_unreadable_chunk_does_not_forget_the_bed() {
    let mut h = Harness::evening(1, Harness::START + 2.);
    let bed = h.make_bed();
    h.lie_down(0, bed);
    // Only the file knows the bed after a restart and a long walk.
    let mut h = h.restart();
    let away = h.spawn + DVec3::X * f64::from(5 * CHUNK_SIZE);
    h.move_player(away);
    h.pump_until(
        |h| {
            let chunks = h.server.world().resource::<ChunkMap>();
            !chunks.0.contains_key(&bed.chunk())
        },
        300,
    );
    let path = h.save.chunk_path(bed.chunk());
    let intact = std::fs::read(&path).expect("saved bed");
    std::fs::write(&path, b"scratched").expect("damage the file");
    assert_eq!(h.die(), h.spawn);
    assert_eq!(
        h.received::<BedNotice>(0).last(),
        Some(&BedNotice::Unreadable)
    );
    std::fs::write(&path, intact).expect("repair the file");
    // Leave again, because the spawn is close enough to load the bed.
    h.move_player(away);
    let top = bed.0.as_dvec3() + DVec3::new(0.5, 5. / 16., 0.5);
    assert_eq!(h.die(), top);
}

/// The respawn point is part of the player file.
#[test]
fn the_bed_survives_a_restart() {
    let mut h = Harness::evening(1, Harness::START + 2.);
    let bed = h.make_bed();
    h.lie_down(0, bed);
    let mut h = h.restart();
    let top = bed.0.as_dvec3() + DVec3::new(0.5, 5. / 16., 0.5);
    assert_eq!(h.die(), top);
}

/// One player awake holds the night back, unless that player is a mere spectator.
#[test]
fn the_night_waits_for_everybody() {
    use BedNotice::{Lying, Morning, Risen};
    let mut h = Harness::evening(2, Harness::START + 14.);
    let bed = h.make_bed();
    let before = h.hours();
    h.lie_down(0, bed);
    h.pump(100);
    assert_eq!(h.received::<BedNotice>(0), [Lying]);
    assert!(h.hours() - before < 1.);
    // The second one may even choose the other half of the same bed.
    h.lie_down(1, BlockPos(bed.0 - IVec3::Z));
    h.pump(20);
    assert_eq!(h.received::<BedNotice>(1), [Lying]);
    h.sleep_in(1);
    for client in [0, 1] {
        assert_eq!(h.received::<BedNotice>(client), [Lying, Morning]);
    }
    let morning = h.hours();
    assert!(morning % 24. >= 6. && morning % 24. < 6.5, "{morning}");

    h.modes(GameMode::Creative);
    h.jump_to(morning.floor() + 16.);
    h.player(0).mode = GameMode::Survival;
    h.lie_down(0, bed);
    h.sleep_in(0);
    assert_eq!(h.received::<BedNotice>(0)[2..], [Lying, Morning]);
    assert_eq!(h.received::<BedNotice>(1), [Lying, Morning]);
    assert!(!h.received::<BedNotice>(0).contains(&Risen));
}

/// Losing any part of the bed ends the night for whoever lies in it, but never well.
#[test]
fn a_broken_bed_wakes_the_sleeper() {
    use BedNotice::{Lying, Risen};
    let mut h = Harness::evening(2, Harness::START + 14.);
    h.player(0).mode = GameMode::Creative;
    for round in 0..2 {
        let bed = h.make_bed();
        let head = BlockPos(bed.0 - IVec3::Z);
        let before = h.hours();
        h.lie_down(1, bed);
        if round == 0 {
            h.break_down(head);
        } else {
            // Something else took the place of one half, and nobody noticed.
            h.stamp(head, h.id("base:granite"));
        }
        h.pump(60);
        let notices = &h.received::<BedNotice>(1)[2 * round..];
        assert_eq!(notices, [Lying, Risen], "round {round}");
        assert!(h.hours() - before < 0.5, "round {round}");
        h.stamp(bed, BlockId::AIR);
        h.stamp(head, BlockId::AIR);
    }
    let deeds = h.received::<Progress>(1).last().expect("news on arrival");
    assert!(!deeds.0.feats.contains(&Feat::Sleep));
}

/// Half a bed is good for nothing: neither to sleep in nor to return to.
#[test]
fn a_bed_needs_both_halves() {
    let mut h = Harness::evening(1, Harness::START + 14.);
    let bed = h.make_bed();
    let head = BlockPos(bed.0 - IVec3::Z);
    h.stamp(head, BlockId::AIR);
    h.lie_down(0, bed);
    assert_eq!(h.received::<BedNotice>(0), []);
    h.make_bed();
    h.lie_down(0, bed);
    h.stamp(head, BlockId::AIR);
    h.pump(2);
    assert_eq!(h.die(), h.spawn);
    assert_eq!(
        h.received::<BedNotice>(0),
        [BedNotice::Lying, BedNotice::Risen, BedNotice::Missing]
    );
}

/// The second of two clicks takes back the first one, even if both arrive together.
#[test]
fn two_clicks_in_one_tick_change_nothing() {
    let mut h = Harness::evening(1, Harness::START + 14.);
    let bed = h.make_bed();
    let before = h.hours();
    for _ in 0..2 {
        h.interact(0, bed, HAND);
    }
    h.pump(60);
    assert_eq!(
        h.received::<BedNotice>(0),
        [BedNotice::Lying, BedNotice::Risen]
    );
    assert!(h.hours() - before < 0.5);
}

/// A long night passes in many short ticks, and whoever gets up between two of them
/// finds the hour that it has become by then.
#[test]
fn a_long_night_can_be_left_halfway() {
    let mut save = TestWorld::new();
    let rules = save.0.creation.as_mut().expect("new world");
    rules.calendar.minutes_per_day = 120.;
    let mut h = Harness::yard_in(save, 1);
    h.modes(GameMode::Creative);
    h.jump_to(Harness::START + 13.);
    h.modes(GameMode::Survival);
    let bed = h.make_bed();
    for i in 0..100 {
        let pos = IVec3::new(3 + i % 10 * 2, 0, i / 10 * 2);
        let pos = h.spawn + pos.as_dvec3() + DVec3::Y * 0.5;
        let floor = BlockPos(pos.floor().as_ivec3() - IVec3::Y);
        h.stamp(floor, h.id("base:granite"));
        let drop = DropSpawn::builder()
            .pos(pos)
            .stack(h.stack("base:stone", 1))
            .velocity(Vec3::ZERO)
            .build();
        h.server.world_mut().write_message(drop);
    }
    h.pump(40);
    let evening = h.hours();
    h.lie_down(0, bed);
    while h.hours() < evening + 0.1 {
        h.pump(1);
    }
    let halfway = h.hours();
    assert!(halfway % 24. >= 19. || halfway % 24. < 6., "{halfway}");
    assert_eq!(h.received::<BedNotice>(0), [BedNotice::Lying]);
    h.send(0, Rise);
    h.clients[0].update();
    h.pump(1);
    let risen = h.hours();
    h.pump(20);
    assert_eq!(
        h.received::<BedNotice>(0),
        [BedNotice::Lying, BedNotice::Risen]
    );
    // The clock runs on from there at its usual pace.
    assert!(h.hours() - risen < 0.01, "{risen}");
    assert!(risen % 24. >= 19. || risen % 24. < 6., "{risen}");
}
