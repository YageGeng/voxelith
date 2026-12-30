//! Hunt, trap and carry animals, and get through a night with wolves.
use std::{fs, time::Duration};

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    AnimalDef, BlockId, BlockPos, CHUNK_SIZE, ChunkPos, Coals, ColumnPos,
    DamageCause, Feat, FireState, GameMode, HeldSlot::Hotbar, Herd,
    InventoryAction, Kin, Plight, Pregnancy, Sex, Sire, Traits,
};
use voxelith_protocol::{
    AnimalAct, AnimalLook, Carrying, Hello, Hold, HoldUse, Hurt,
    InventoryRequest, MiningTarget, PROTOCOL_VERSION, PlayerName, PlayerPose,
    Posture, Respawn, SetDown, Stab, Welcome,
};
use voxelith_server::{ChunkMap, PlayerSave, PlayerVitals};

use super::harness::{Harness, NOON, Seen, TestWorld};

/// Ten in the evening of the third day.
const NIGHT: f64 = 70.;
impl Harness {
    /// Open a meadow with so many rabbits, each in its own cage in front of the player.
    fn caged(rabbits: usize) -> (Self, Vec<BlockPos>) {
        let places: Vec<_> = (0..rabbits)
            .map(|x| DVec3::new(x as f64, 1. / 16., -2.))
            .collect();
        let herds = [("base:rabbit", places.as_slice())];
        let mut h = Self::meadow_with(NOON, 1, &herds, |own| {
            own.plight = Plight::Trapped {
                trap: BlockPos::from(own.pos),
                until: own.born + 11_000.,
            };
        });
        h.player(0).mode = GameMode::Survival;
        let cell = |place: &DVec3| (h.spawn + *place).floor().as_ivec3();
        let cages: Vec<_> =
            places.iter().map(|it| BlockPos(cell(it))).collect();
        for &cage in &cages {
            assert_eq!(h.code(cage), "cage-trap-shut");
        }
        (h, cages)
    }

    /// List the kinds and the numbers of the herds on the disk around the spawn.
    fn on_disk(&self) -> Vec<(bool, usize)> {
        let herds = self.herds_on_disk().into_iter();
        herds
            .map(|herd| (herd.is_wild(), herd.animals.len()))
            .collect()
    }

    /// Look up what the pack says about a species.
    fn species(&self, code: &str) -> &AnimalDef {
        let animals = &self.content.animals;
        animals.def(animals.id(code).expect(code)).expect(code)
    }

    /// Ask to put the carried animal down along the present sight.
    fn set_down(&mut self) {
        let PlayerPose { yaw, pitch, .. } = *self.pose(0);
        self.send(0, SetDown { yaw, pitch });
    }

    /// Creep up to an animal, and keep the distance until it can mind somebody.
    fn stalk(&mut self, animal: usize, distance: f64) {
        self.pose(0).posture = Posture::Sneaking;
        // Every jump looks like a run, so the last one has to be long ago.
        self.follow(animal, 12, distance, 0.);
        self.player(0).mode = GameMode::Survival;
    }

    /// Wall in the land around a trap, so that nobody strolls out of reach of the bait.
    fn pen(&mut self, trap: BlockPos) {
        const REACH: i32 = 6;
        let granite = self.id("base:granite");
        for x in -REACH..=REACH {
            for z in -REACH..=REACH {
                if x.abs().max(z.abs()) == REACH {
                    for y in 0..2 {
                        let at = BlockPos(trap.0 + IVec3::new(x, y, z));
                        self.stamp(at, granite);
                    }
                }
            }
        }
    }

    /// Keep the world of somebody who has just lifted a rabbit out of the cage in sight.
    fn left_carrying() -> (TestWorld, BlockPos) {
        let (mut h, cages) = Self::caged(1);
        let cage = *cages.first().expect("a cage");
        h.face_from(cage.0.as_dvec3() + DVec3::new(0.5, 0.2, 0.5), 2., 0.);
        h.interact(0, cage, Hotbar(0));
        h.pump(4);
        assert!(h.saved().carried.is_some());
        assert_eq!(h.code(cage), "cage-trap");
        drop(h.server);
        h.save.wait_for_writer();
        (h.save, cage)
    }

    /// Come back after 1000 hours to a lone stray with a baited trap at some distance. The
    /// player may hold another animal, which gets away at once.
    fn stray_on_disk(
        returning: bool,
        away: IVec3,
        plight: impl Fn(f64) -> Plight,
    ) -> (Self, BlockPos, ColumnPos) {
        let (save, _) = Self::left_carrying();
        let content = save.content();
        let bytes = fs::read(save.player_path("Player0")).expect("player");
        let state: PlayerSave = serde_json::from_slice(&bytes).expect("player");
        let at = BlockPos::from(state.pose.position);
        let column = at.column();
        let now = state.last_spoil_hour as f64;
        let mut old = state.carried.expect("rabbit").own;
        old.pos = state.pose.position;
        old.generation = 12;
        old.hour = now - 1000.;
        old.plight = plight(now);
        if !returning {
            Self::edit_player(&save, |state| state.carried = None);
        }
        let herd = Herd::builder()
            .home(at)
            .species(content.animals.id("base:rabbit").expect("rabbit"))
            .room(0)
            .stock(0.)
            .hour(now - 1000.)
            .animals(vec![old])
            .build();
        save.write_herds(column, vec![herd], &content);
        let trap = BlockPos(at.0 + away);
        let baited = content.blocks.id("base:cage-trap-baited").expect("trap");
        save.edit_chunk(trap.chunk(), &content, |chunk| {
            chunk.set_edited(trap.local(), baited);
        });
        let mut h = Self::open(save, 1);
        h.hello(0, PROTOCOL_VERSION);
        (h, trap, column)
    }

    /// The same, but wait until the animals are awake.
    fn stray_by_a_trap(
        returning: bool,
        away: IVec3,
        plight: impl Fn(f64) -> Plight,
    ) -> (Self, BlockPos, ColumnPos) {
        let (mut h, trap, column) =
            Self::stray_on_disk(returning, away, plight);
        h.pump_until(|h| !h.animals().is_empty(), 900);
        h.pump(1);
        (h, trap, column)
    }

    /// Rewrite the file of the first player.
    fn edit_player(save: &TestWorld, change: impl FnOnce(&mut PlayerSave)) {
        let path = save.player_path("Player0");
        let bytes = fs::read(&path).expect("player file");
        let mut state = serde_json::from_slice(&bytes).expect("valid player");
        change(&mut state);
        let bytes = serde_json::to_vec(&state).expect("player");
        fs::write(path, bytes).expect("player file");
    }

    /// Find what the first player carries.
    fn load(&mut self) -> Option<Carrying> {
        let world = self.server.world_mut();
        let mut query = world.query::<&Carrying>();
        query.iter(world).next().cloned()
    }

    /// Run until an animal sits in the trap.
    fn await_catch(&mut self, trap: BlockPos, shut: &str) {
        let shut = self.id(shut);
        for _ in 0..6000 {
            self.pump(1);
            if self.block(trap) == shut {
                return;
            }
        }
        assert_eq!(self.block(trap), shut, "{:?}", self.animals());
    }
}

/// The way that the handbook teaches: sneak up, throw twice, and cut the deer up.
#[test]
fn two_spears_from_hiding_fell_a_deer() {
    let place = [DVec3::new(0., 0., -12.)];
    let mut h = Harness::meadow_with(NOON, 1, &[("base:deer", &place)], |it| {
        it.sex = Sex::Male;
    });
    h.stalk(0, 8.);
    // It strolls around, so not every throw hits. A miss alone frightens nobody.
    for _ in 0..8 {
        h.in_hand(0, "base:stone-spear", 1);
        h.hold_at(0, 14, 8., 1.8);
        h.follow(0, 4, 8., 1.8);
        if h.animals()[0].act == AnimalAct::Flee {
            break;
        }
    }
    assert_eq!(h.animals()[0].act, AnimalAct::Flee, "{:?}", h.animals());
    assert_eq!(h.deeds().feats, [Feat::Ambush].into());
    // The wound slows it down, so that anybody can keep up.
    let from = h.animals()[0].at;
    h.pump(20);
    let way = h.animals()[0].at.distance(from);
    let run = f64::from(h.species("base:deer").speed.run);
    assert!((0.3..0.75).contains(&(way / run)), "{way}");
    h.in_hand(0, "base:stone-spear", 1);
    h.hold_at(0, 14, 2., 0.9);
    assert_eq!(h.animals()[0].act, AnimalAct::Dead, "{:?}", h.animals());

    let knife = h.in_hand(0, "base:stone-knife", 1);
    h.pump(25);
    let before = h.drops().len();
    // Anything shorter leaves the carcass whole.
    h.hold_at(0, 40, 2., 0.3);
    assert_eq!(h.animals().len(), 1);
    h.hold_at(0, 54, 2., 0.3);
    assert!(h.animals().is_empty());
    let mut yields = h.spilled().split_off(before);
    yields.sort_unstable();
    let whole = [
        ("base:antler", 2),
        ("base:bone", 3),
        ("base:fat", 1),
        ("base:raw-hide", 3),
        ("base:raw-meat", 8),
    ];
    assert_eq!(yields, whole);
    let left = h.player(0).inventory.hotbar[0].expect("knife").durability;
    let full = h.content.items.def(knife.item).unwrap().durability();
    assert_eq!(left, full.map(|full| full - 1));
    assert!(h.deeds().feats.contains(&Feat::Butcher));
}

/// One of them sees the hunter, all look up, and then all run.
#[test]
fn a_walker_scares_the_whole_herd() {
    let places = [-13., -15., -17., -19.].map(|z| DVec3::new(0., 0., z));
    let mut h = Harness::meadow(NOON, 1, &[("base:deer", &places)]);
    h.hunter(0, true);
    // Low on the ground, nobody is noticed from here.
    for _ in 0..60 {
        h.pump(1);
        let calm =
            |it: &Seen| matches!(it.act, AnimalAct::Idle | AnimalAct::Graze);
        assert!(h.animals().iter().all(calm), "{:?}", h.animals());
    }
    h.pose(0).posture = Posture::Standing;
    // The first tick in which any of them looks up or runs, and the first with all of them.
    let [mut any, mut all] = [[None; 2]; 2];
    for step in 0..100 {
        // Pace up and down.
        let side = f64::from((step % 20 - 10_i32).abs()) * 0.2;
        h.face(0, h.spawn + DVec3::X * side, 0.);
        h.pump(1);
        let animals = h.animals();
        for (i, act) in [AnimalAct::Alert, AnimalAct::Flee].iter().enumerate() {
            if animals.iter().any(|it| it.act == *act) {
                any[i].get_or_insert(step);
            }
            if animals.iter().all(|it| it.act == *act) {
                all[i].get_or_insert(step);
            }
        }
        if all[1].is_some() {
            break;
        }
    }
    let ([Some(look), Some(run)], [Some(looked), Some(ran)]) = (any, all)
    else {
        panic!("{any:?} {all:?}: {:?}", h.animals());
    };
    // Each of them thinks every five ticks, and so does the herd. It stares for two seconds.
    assert!(looked - look < 5 && ran - run < 5, "{any:?} {all:?}");
    assert!((40..50).contains(&(run - look)), "{any:?} {all:?}");
}

/// Whoever claims to sneak but is fast gets noticed all the same.
#[test]
fn only_slow_players_sneak() {
    let mut h =
        Harness::meadow(NOON, 1, &[("base:deer", &[DVec3::new(0., 0., -20.)])]);
    h.stalk(0, 10.5);
    let mut noticed = false;
    for step in 0..60 {
        // To and fro at the speed of a walk, always more than ten blocks away. Nobody gets
        // anywhere that way, but every step counts.
        let deer = h.animals()[0].at;
        let side = f64::from(step % 2) * 0.2;
        h.face(0, DVec3::new(deer.x + side, h.spawn.y, deer.z + 10.5), 0.);
        h.pump(1);
        noticed |= h.animals()[0].act == AnimalAct::Alert;
    }
    assert!(noticed);
}

/// Moves that come late and all at once are still slow, so a dropped frame scares nothing.
#[test]
fn late_frames_give_no_sneaker_away() {
    let mut h =
        Harness::meadow(NOON, 1, &[("base:deer", &[DVec3::new(0., 0., -20.)])]);
    h.stalk(0, 12.);
    let from = h.pose(0).position;
    for step in 0..60_u32 {
        // Three of four ticks bring no news, and the fourth one brings all of the way.
        let way = f64::from(step - step % 4) * 0.08;
        h.face(0, from + DVec3::X * way, 0.);
        h.pump(1);
        let act = h.animals()[0].act;
        assert!(act != AnimalAct::Alert && act != AnimalAct::Flee, "{step}");
    }
}

/// A bow takes arrows, needs a real draw, and shoots when the button goes up.
#[test]
fn a_bow_shoots_on_release() {
    let mut h = Harness::meadow(
        NOON,
        1,
        &[("base:chicken", &[DVec3::new(0., 0., -12.)])],
    );
    h.stalk(0, 6.);
    h.in_hand(0, "base:simple-bow", 1);
    h.hold_at(0, 30, 6., 0.65);
    assert!(h.drops().is_empty(), "there was no arrow");
    let arrows = h.stack("base:arrow", 5);
    h.player(0).inventory.hotbar[1] = Some(arrows);
    h.hold_at(0, 3, 6., 0.65);
    assert!(h.drops().is_empty(), "nobody shoots by accident");
    let count = |h: &mut Harness| {
        h.player(0).inventory.hotbar[1].map_or(0, |it| it.count)
    };
    // A full draw kills it from hiding, if the one arrow in ten that strays did not.
    for shot in 1..=4_u16 {
        h.hold_at(0, 27, 6., 0.65);
        h.follow(0, 5, 6., 0.65);
        assert_eq!(h.drops().len(), usize::from(shot));
        assert_eq!(count(&mut h), 5 - shot);
        let speed = h.drops().last().expect("arrow").velocity.length();
        assert!((speed - 30.).abs() < 0.1, "{speed}");
        if h.animals()[0].act == AnimalAct::Dead {
            let bow = h.player(0).inventory.hotbar[0].expect("bow");
            assert_eq!(bow.durability, Some(120 - shot));
            return;
        }
    }
    panic!("four arrows missed");
}

/// Raw meat goes down like any food, but half of the time it makes sick.
#[test]
fn raw_meat_makes_sick() {
    let mut h = Harness::meadow(NOON, 1, &[]);
    h.hunter(0, false);
    let mut sick = 0;
    for _ in 0..20 {
        let mut state = h.survival();
        state.vitals.satiety = 100.;
        state.vitals.sick_hours = 0.;
        h.in_hand(0, "base:raw-meat", 1);
        h.send(
            0,
            HoldUse::Start(Hold {
                slot: Hotbar(0),
                target: None,
                press: 1,
            }),
        );
        h.pump(35);
        h.send(0, HoldUse::Release);
        h.pump(2);
        assert_eq!(h.player(0).inventory.hotbar[0], None);
        sick += usize::from(h.survival().vitals.sick_hours > 1.);
    }
    // Both ends are less likely than one in a million.
    assert!((1..20).contains(&sick), "{sick}");
}

/// Bait, trap, lift, carry, put down: the whole way of a live chicken.
#[test]
fn a_chicken_goes_from_the_trap_into_the_arms() {
    let places = [DVec3::new(4., 0., -5.)];
    let mut h = Harness::meadow(NOON, 1, &[("base:chicken", &places)]);
    let trap = BlockPos(h.spawn.floor().as_ivec3() + IVec3::new(0, 0, -3));
    h.pen(trap);
    h.put_up(trap, "base:cage-trap");
    h.face_from(trap.0.as_dvec3() + DVec3::new(0.5, 0.2, 0.5), 2., 0.);
    h.pump(60);
    assert_eq!(h.code(trap), "cage-trap", "nothing walks in without bait");
    h.hunter(0, true);
    h.in_hand(0, "base:grain-seeds", 1);
    let target = Some(trap);
    h.send(
        0,
        HoldUse::Start(Hold {
            slot: Hotbar(0),
            target,
            press: 1,
        }),
    );
    h.pump(25);
    h.send(0, HoldUse::Release);
    assert_eq!(h.code(trap), "cage-trap-baited");
    h.player(0).mode = GameMode::Creative;
    h.await_catch(trap, "base:cage-trap-shut");
    h.player(0).mode = GameMode::Survival;
    h.pump(6);
    assert_eq!(h.animals()[0].act, AnimalAct::Held);

    // Full hands lift nothing.
    h.in_hand(0, "base:stick", 1);
    h.interact(0, trap, Hotbar(0));
    h.pump(3);
    assert_eq!(h.load(), None);
    h.player(0).inventory.hotbar[0] = None;
    h.interact(0, trap, Hotbar(0));
    h.pump(3);
    let load = h.load().expect("a chicken");
    assert_eq!(&*load.look.species, "base:chicken");
    assert!((88..=90).contains(&load.seconds), "{load:?}");
    assert_eq!(h.code(trap), "cage-trap");
    assert!(h.animals().is_empty());
    assert!(h.deeds().feats.contains(&Feat::Capture));

    // Both arms are full: no digging and no building.
    h.send(0, MiningTarget::from(Some(trap)));
    h.pump(60);
    assert_eq!(h.code(trap), "cage-trap");
    h.send(0, MiningTarget::from(None));
    let beside = BlockPos(trap.0 + IVec3::X);
    h.in_hand(0, "base:planks", 1);
    h.place(0, beside, Hotbar(0));
    h.pump(3);
    assert_eq!(h.block(beside), BlockId::AIR);

    // Back into the trap, and out again onto the ground. The player has turned around in
    // this very moment, and the server has yet to hear of that.
    let PlayerPose { yaw, pitch, .. } = *h.pose(0);
    h.pose(0).yaw += std::f32::consts::PI;
    let nowhere = SetDown {
        yaw: f32::NAN,
        pitch,
    };
    h.send(0, nowhere);
    h.pump(3);
    assert!(h.load().is_some());
    h.send(0, SetDown { yaw, pitch });
    h.pump(3);
    assert_eq!(h.code(trap), "cage-trap-shut");
    h.pump(25);
    assert_eq!(h.animals()[0].act, AnimalAct::Held);
    h.player(0).inventory.hotbar[0] = None;
    h.interact(0, trap, Hotbar(0));
    h.pump(3);
    h.face(0, h.spawn + DVec3::new(0., 0., 3.), std::f32::consts::PI);
    h.set_down();
    h.pump(25);
    assert_eq!(h.load(), None);
    assert_eq!(h.animals()[0].act, AnimalAct::Flee, "{:?}", h.animals());
}

/// Another animal hides an empty trap from full arms, so theirs ends up on the ground.
#[test]
fn nobody_puts_an_animal_past_another_one() {
    let places = [DVec3::new(0., 1. / 16., -2.), DVec3::new(0., 0., -5.)];
    for blocked in [false, true] {
        let sheep = if blocked { &places[1..] } else { &[] };
        let herds = [("base:rabbit", &places[..1]), ("base:sheep", sheep)];
        let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
            for own in &mut herd.animals {
                if own.pos.y.fract() > 0. {
                    let until = herd.hour + 48.;
                    let trap = BlockPos::from(own.pos);
                    own.plight = Plight::Trapped { trap, until };
                }
            }
        });
        let cage = BlockPos::from(h.spawn + places[0]);
        h.interact(0, cage, Hotbar(0));
        h.pump(3);
        assert!(h.load().is_some());
        // Look over the back of the sheep at the trap behind it.
        let at = h.animals().first().map_or(h.spawn + places[1], |it| it.at);
        let trap = BlockPos::from(at - DVec3::Z * 1.2);
        h.put_up(trap, "base:cage-trap");
        h.face_from(at, 1.8, 0.8);
        h.set_down();
        h.pump(3);
        assert_eq!(h.load(), None, "{blocked}");
        let shut = h.code(trap) == "cage-trap-shut";
        assert_eq!(shut, !blocked, "{:?}", h.animals());
    }
}

/// An animal that is put down stays the only one, whatever the herds do in that tick.
#[test]
fn nobody_doubles_an_animal_by_carrying_it() {
    let places = [DVec3::new(3., 0., -4.)];
    let mut h = Harness::meadow(NOON, 1, &[("base:rabbit", &places)]);
    let trap = BlockPos(h.spawn.floor().as_ivec3() + IVec3::new(0, 0, -3));
    h.pen(trap);
    h.put_up(trap, "base:cage-trap-baited");
    h.await_catch(trap, "base:cage-trap-shut");
    h.hunter(0, true);
    h.face_from(trap.0.as_dvec3() + DVec3::new(0.5, 0.2, 0.5), 2., 0.);
    // The herds are counted every twenty ticks, so one of these rounds meets the count.
    for round in 0..20 {
        h.interact(0, trap, Hotbar(0));
        h.pump(3);
        assert!(h.load().is_some(), "round {round}");
        h.set_down();
        h.pump(38);
        assert_eq!(h.code(trap), "cage-trap-shut", "round {round}");
        let animals = h.animals();
        assert_eq!(animals.len(), 1, "round {round}: {animals:?}");
        assert_eq!(animals[0].act, AnimalAct::Held);
    }
}

/// A basket holds a rabbit for half a day, and is broken afterwards.
#[test]
fn a_basket_does_not_hold_for_ever() {
    let places = [DVec3::new(3., 0., -4.)];
    let mut h = Harness::meadow(NOON, 1, &[("base:rabbit", &places)]);
    let trap = BlockPos(h.spawn.floor().as_ivec3() + IVec3::new(0, 0, -3));
    h.pen(trap);
    h.put_up(trap, "base:basket-trap-baited");
    h.await_catch(trap, "base:basket-trap-shut");
    let now = h.server.world().resource::<voxelith_server::WorldClock>();
    let now = now.time().total_hours;
    h.jump_to(now + 11.);
    h.pump(10);
    assert_eq!(h.code(trap), "basket-trap-shut");
    h.jump_to(now + 13.);
    h.pump(10);
    assert_eq!(h.block(trap), BlockId::AIR);
    assert_ne!(h.animals()[0].act, AnimalAct::Held);
}

/// Nobody can take an animal along by leaving, and no crash can lose it.
#[test]
fn a_carried_animal_survives_a_restart() {
    let mut h = Harness::meadow_with(
        NOON,
        1,
        &[("base:rabbit", &[DVec3::new(3., 0., -4.)])],
        |it| {
            it.generation = 3;
            it.tameness = 0.75;
        },
    );
    let trap = BlockPos(h.spawn.floor().as_ivec3() + IVec3::new(0, 0, -3));
    h.pen(trap);
    h.put_up(trap, "base:cage-trap-baited");
    h.await_catch(trap, "base:cage-trap-shut");
    h.hunter(0, true);
    h.face_from(trap.0.as_dvec3() + DVec3::new(0.5, 0.2, 0.5), 2., 0.);
    h.interact(0, trap, Hotbar(0));
    h.pump(3);
    assert!(h.load().is_some());
    let mut h = h.restart();
    h.pump(25);
    assert_eq!(h.load(), None);
    let animals = h.animals();
    assert_eq!(animals.len(), 1, "{animals:?}");
    assert_eq!(animals[0].species, "base:rabbit");
    // It runs around, but its herd is the one of the column where it got out.
    let center = BlockPos::from(h.spawn).column();
    let herds = [-1, 0, 1].into_iter().flat_map(|x| {
        [-1, 0, 1].map(|z| h.save.herds(center + IVec2::new(x, z), &h.content))
    });
    let mut own = herds.flatten().flat_map(|herd| herd.animals);
    assert!(own.next().is_none(), "nobody is out there yet");
    let bytes = fs::read(h.save.player_path("Player0")).expect("player");
    let player: PlayerSave = serde_json::from_slice(&bytes).expect("valid");
    let carried = player.carried.expect("the rabbit stays with its holder");
    assert_eq!(&*carried.species, "base:rabbit");
    assert_eq!((carried.own.generation, carried.own.tameness), (3, 0.75));
}

/// Of two clicks in one tick only the first lifts anything, and the other animal stays.
#[test]
fn two_lifts_in_a_tick_lose_nobody() {
    let (mut h, cages) = Harness::caged(2);
    for &cage in &cages {
        h.interact(0, cage, Hotbar(0));
    }
    h.pump(4);
    assert!(h.load().is_some());
    assert_eq!(h.animals().len(), 1);
    assert_eq!(
        cages.iter().map(|&it| h.code(it)).collect::<Vec<_>>(),
        ["cage-trap", "cage-trap-shut"]
    );
}

/// Nobody reaches a trap through a wall, neither to lift an animal nor to put bait in.
#[test]
fn walls_keep_hands_out_of_traps() {
    let (mut h, cages) = Harness::caged(1);
    let cage = cages[0];
    let wall = [0, 1, 2].map(|y| BlockPos(cage.0 + IVec3::new(0, y, 1)));
    for at in wall {
        h.put_up(at, "base:granite");
    }
    h.interact(0, cage, Hotbar(0));
    h.pump(4);
    assert!(h.load().is_none());
    assert_eq!(h.code(cage), "cage-trap-shut");

    h.put_up(cage, "base:cage-trap");
    h.in_hand(0, "base:grain-seeds", 1);
    let hold = Hold {
        slot: Hotbar(0),
        target: Some(cage),
        press: 1,
    };
    h.send(0, HoldUse::Start(hold));
    h.pump(25);
    assert_eq!(h.code(cage), "cage-trap");
    for at in wall {
        h.stamp(at, BlockId::AIR);
    }
    h.send(0, HoldUse::Release);
    h.pump(2);
    h.send(0, HoldUse::Start(hold));
    h.pump(25);
    assert_eq!(h.code(cage), "cage-trap-baited");
}

/// Whoever carries an animal has it in the own file. No column ever gets a copy, and the
/// herds that stay behind lose nobody.
#[test]
fn a_carried_animal_is_saved_once() {
    let (mut h, cages) = Harness::caged(2);
    h.interact(0, cages[0], Hotbar(0));
    h.pump(4);
    assert!(h.load().is_some());
    for step in [DVec3::ZERO, DVec3::X * 32., DVec3::Z * 32.] {
        h.move_player(h.spawn + step);
        h.pump(5);
        assert!(h.saved().carried.is_some());
        assert_eq!(h.on_disk(), [(false, 1)], "{step}");
    }
    // Neither the one that was caught nor the one that was put down belongs to the wild.
    h.move_player(h.spawn);
    h.set_down();
    h.set_down();
    h.pump(4);
    assert!(h.load().is_none());
    assert_eq!(h.saved().carried, None);
    assert_eq!(h.on_disk(), [(false, 1), (false, 1)]);

    // The last player who leaves takes nobody along but the own load.
    h.interact(0, cages[1], Hotbar(0));
    h.pump(4);
    assert!(h.load().is_some());
    let player = h.save.player_path("Player0");
    let journal = h.save.journal();
    fs::remove_file(&player).expect("saved before");
    h.clients.clear();
    h.pump_until(|_| player.is_file() && !journal.exists(), 300);
    let all = h.on_disk();
    assert_eq!(all.iter().map(|(_, count)| count).sum::<usize>(), 1);
}

/// Hands with an animal in them move nothing, but another slot is fine.
#[test]
fn full_arms_leave_the_bags_alone() {
    let (mut h, cages) = Harness::caged(1);
    let sticks = h.stack("base:stick", 4);
    h.player(0).inventory.hotbar[1] = Some(sticks);
    h.interact(0, cages[0], Hotbar(0));
    h.pump(4);
    assert!(h.load().is_some());
    let actions = [
        InventoryAction::Select(1),
        InventoryAction::Drop { all: true },
    ];
    for (seq, action) in (1..).zip(actions) {
        let chest = None;
        h.send(0, InventoryRequest { seq, action, chest });
    }
    h.pump(4);
    assert_eq!(h.player(0).inventory.selected, 1);
    assert_eq!(h.player(0).inventory.hotbar[1], Some(sticks));
    assert!(h.drops().is_empty());
}

/// Whoever dies lets go where that happens, even with a new life in the same tick.
#[test]
fn nobody_carries_an_animal_through_death() {
    let place = [DVec3::new(0., 1. / 16., -4.)];
    let mut h =
        Harness::meadow_with(NOON, 2, &[("base:rabbit", &place)], |own| {
            own.plight = Plight::Trapped {
                trap: BlockPos::from(own.pos),
                until: own.born + 11_000.,
            };
        });
    let victim = h.spawn - DVec3::Z * 2.;
    h.face(0, h.spawn, 0.);
    h.face(1, victim, 0.);
    h.player(0).mode = GameMode::Survival;
    h.player(1).mode = GameMode::Survival;
    h.in_hand(0, "base:stone-spear", 1);
    let cage = BlockPos::from(h.spawn + place[0]);
    h.interact(1, cage, Hotbar(0));
    h.pump(4);
    assert!(h.load().is_some());
    let world = h.server.world_mut();
    let mut query =
        world.query::<(&PlayerName, &mut voxelith_server::PlayerVitals)>();
    let mut players = query.iter_mut(world);
    let state = players.find(|(name, _)| name.0 == "Player1");
    state.expect("victim").1.vitals.health = 1.;
    h.send(0, Stab);
    h.send(1, Respawn);
    h.pump(5);
    assert_eq!(h.received::<Hurt>(1).len(), 1);
    assert!(h.load().is_none());
    assert_eq!(h.animals().len(), 1);
}

/// A trap whose column is out of memory still holds, and a trap whose time is up gives
/// nobody away any more.
#[test]
fn traps_hold_exactly_as_long_as_they_should() {
    let (mut h, cages) = Harness::caged(1);
    h.move_player(h.spawn + DVec3::Z * 96.);
    h.pump(50);
    h.move_player(h.spawn);
    h.pump_until(|h| !h.animals().is_empty(), 200);
    h.pump(5);
    assert_eq!(h.code(cages[0]), "cage-trap-shut");
    assert_eq!(h.animals()[0].act, AnimalAct::Held);
    let now = h.hours();
    h.jump_to(now + 2000.);
    h.interact(0, cages[0], Hotbar(0));
    h.pump(4);
    assert!(h.load().is_none());
    h.pump(10);
    assert_eq!(h.code(cages[0]), "cage-trap");
    assert_ne!(h.animals()[0].act, AnimalAct::Held);
}

/// Everything that has happened is in the next save, however soon that comes.
#[test]
fn a_carcass_is_not_whole_again_after_a_save() {
    let places = [DVec3::new(0., 0., -2.), DVec3::new(2., 0., -2.)];
    let mut h =
        Harness::meadow_with(NOON, 1, &[("base:deer", &places)], |own| {
            own.health = 0.;
            let since = own.born + 10_000.;
            own.plight = Plight::Dead { since };
        });
    h.player(0).mode = GameMode::Survival;
    h.in_hand(0, "base:stone-knife", 1);
    let first = h.animals()[0].at;
    let second = h.animals()[1].at;
    h.face_from(first, 2., 0.3);
    let hold = Hold {
        slot: Hotbar(0),
        target: None,
        press: 1,
    };
    h.send(0, HoldUse::Start(hold));
    h.pump(46);
    // The time on one carcass is no work on another.
    h.face_from(second, 2., 0.3);
    h.pump(8);
    assert_eq!(h.animals().len(), 2);
    h.pump(38);
    h.saved();
    // The pause has ended the work.
    h.send(0, HoldUse::Start(hold));
    // The last cut falls between two counts of the herds.
    for left in [1, 0] {
        for _ in 0..60 {
            h.pump(1);
            if h.animals().len() == left {
                break;
            }
        }
        assert_eq!(h.animals().len(), left);
        h.saved();
        assert_eq!(h.on_disk(), [(true, left)]);
        h.face_from(first, 2., 0.3);
        h.send(0, HoldUse::Release);
        h.pump(1);
        h.send(0, HoldUse::Start(hold));
    }
}

/// Strays count for the limit like everybody else, and those who find no room stay asleep.
#[test]
fn no_more_animals_are_awake_than_allowed() {
    let deer = [DVec3::new(2., 0., 2.); 252];
    let rabbits = [DVec3::X; 10];
    let herds: [(&str, &[DVec3]); 2] =
        [("base:deer", &deer), ("base:rabbit", &rabbits)];
    let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
        if herd.animals.len() == 10 {
            (herd.room, herd.stock) = (0, 0.);
        }
    });
    h.pump(60);
    assert_eq!(h.animals().len(), 252);
    h.saved();
    let kept: usize = h.on_disk().iter().map(|(_, heads)| heads).sum();
    assert_eq!(kept, 262);
}

/// A young animal grows up in front of everybody, and a dead one never does.
#[test]
fn the_young_grow_up_in_time() {
    for dead in [false, true] {
        let mut h = Harness::meadow_with(
            NOON,
            1,
            &[("base:chicken", &[DVec3::new(4., 0., -6.)])],
            |own| {
                // One hour is left of its six days, which is the time of an average one.
                own.traits.growth = 0.5;
                own.born += 10_000. - 6. * 24. + 1.;
                if dead {
                    let since = own.born + 6. * 24. - 1.;
                    own.plight = Plight::Dead { since };
                }
            },
        );
        let grown = |h: &Harness| {
            let world = h.clients[0].world();
            let mut looks = world.try_query::<&AnimalLook>().expect("known");
            looks.single(world).expect("one chicken").grown
        };
        h.pump(3);
        assert!(!grown(&h));
        let now = h.hours();
        h.jump_to(now + 3.);
        h.pump(30);
        assert_eq!(grown(&h), !dead);
    }
}

/// A hunted herd finds nobody new in the middle of a night, but the next day.
#[test]
fn newcomers_come_by_day() {
    let places = [DVec3::new(0., 0., -20.)];
    for (hour, heads) in [(NIGHT, 1), (NOON, 4)] {
        let mut h =
            Harness::meadow_of(hour, 1, &[("base:deer", &places)], |herd| {
                (herd.room, herd.stock) = (4, 4.);
            });
        // Nobody ever appears in front of a player.
        h.pump(60);
        assert_eq!(h.animals().len(), 1);
        h.face(0, h.spawn + DVec3::X * 40., 0.);
        h.pump(400);
        assert_eq!(h.animals().len(), heads);
    }
}

/// Only an open hand shoots. Anything else relaxes the string, and a new press
/// right after a shot draws again.
#[test]
fn only_letting_go_shoots() {
    let mut h = Harness::meadow(NOON, 1, &[]);
    h.player(0).mode = GameMode::Survival;
    h.in_hand(0, "base:simple-bow", 1);
    let arrows = h.stack("base:arrow", 4);
    h.player(0).inventory.hotbar[1] = Some(arrows);
    let slot = Hotbar(0);
    let draw = HoldUse::Start(Hold {
        slot,
        target: None,
        press: 1,
    });
    let ground = Some(BlockPos(h.spawn.floor().as_ivec3() - IVec3::Y));
    h.send(0, draw);
    h.pump(30);
    let target = ground;
    h.send(
        0,
        HoldUse::Start(Hold {
            slot,
            target,
            press: 1,
        }),
    );
    // The string is loose before the button goes up.
    h.send(0, HoldUse::Release);
    h.pump(4);
    assert!(h.drops().is_empty());
    // A menu relaxes it as well, with or without a button that goes up behind it.
    let before = h.player(0).inventory.clone();
    for ends in [&[HoldUse::Cancel][..], &[HoldUse::Cancel, HoldUse::Release]] {
        h.send(0, draw);
        h.pump(30);
        for &end in ends {
            h.send(0, end);
        }
        h.pump(4);
        assert!(h.drops().is_empty(), "{ends:?}");
        assert!(h.player(0).inventory == before, "{ends:?}");
    }
    h.send(0, draw);
    h.pump(30);
    h.send(0, HoldUse::Release);
    h.send(0, draw);
    h.pump(4);
    assert_eq!(h.drops().len(), 1);
    h.pump(26);
    h.send(0, HoldUse::Release);
    h.pump(4);
    assert_eq!(h.drops().len(), 2, "the second press counts from its tick");
}

/// In the first night wolves run from whoever comes near, and also from whoever hits them.
#[test]
fn wolves_bite_nobody_in_the_first_night() {
    let mut h =
        Harness::meadow(14., 1, &[("base:wolf", &[DVec3::new(0., 0., -3.)])]);
    h.pose(0).posture = Posture::Sneaking;
    h.in_hand(0, "base:stone-spear", 1);
    h.pump(10);
    h.player(0).mode = GameMode::Survival;
    h.act_on(0, [2., 0.5], |_| Stab);
    let mut fled = false;
    for _ in 0..100 {
        h.pump(1);
        fled |= h.animals()[0].act == AnimalAct::Flee;
    }
    assert!(fled);
    assert_eq!(h.bites("base:wolf"), 0);
}

/// An animal gets out of the arms after its time, and at once when its holder dies.
#[test]
fn arms_do_not_hold_for_ever() {
    for dies in [false, true] {
        let mut h = Harness::meadow(
            NOON,
            1,
            &[("base:rabbit", &[DVec3::new(3., 0., -4.)])],
        );
        let trap = BlockPos(h.spawn.floor().as_ivec3() + IVec3::new(0, 0, -3));
        h.pen(trap);
        h.put_up(trap, "base:cage-trap-baited");
        h.await_catch(trap, "base:cage-trap-shut");
        h.hunter(0, true);
        h.face_from(trap.0.as_dvec3() + DVec3::new(0.5, 0.2, 0.5), 2., 0.);
        h.interact(0, trap, Hotbar(0));
        h.pump(3);
        assert!(h.load().is_some());
        if dies {
            h.survival().vitals.dead = Some(DamageCause::Fall);
            h.pump(4);
        } else {
            h.pump(1100);
            assert!(h.load().is_some());
            h.pump(110);
        }
        assert_eq!(h.load(), None, "dies: {dies}");
        assert_eq!(h.animals().len(), 1);
    }
}

/// A covered pit takes a deer and holds it, and it carries a chicken.
#[test]
fn heavy_animals_fall_into_covered_pits() {
    for (species, falls) in [("base:deer", true), ("base:chicken", false)] {
        let mut h =
            Harness::meadow(NOON, 1, &[(species, &[DVec3::new(0., 0., -6.)])]);
        let under = BlockPos(h.animals()[0].at.floor().as_ivec3() - IVec3::Y);
        let cover = h.id("base:pitfall-cover");
        // Wherever it goes now, there is a pit of three by three below.
        for x in -14..=14 {
            for z in -14..=14 {
                let at = under.0 + IVec3::new(x, 0, z);
                let pit = x.rem_euclid(4) != 0 && z.rem_euclid(4) != 0;
                if pit {
                    h.stamp(BlockPos(at), cover);
                    h.stamp(BlockPos(at - IVec3::Y), BlockId::AIR);
                    h.stamp(BlockPos(at - IVec3::Y * 2), BlockId::AIR);
                }
            }
        }
        let deep = |h: &Harness| h.animals()[0].at.y < h.spawn.y - 1.5;
        for _ in 0..if falls { 8000 } else { 2000 } {
            h.pump(1);
            if deep(&h) {
                break;
            }
        }
        assert_eq!(deep(&h), falls, "{species}");
        if falls {
            h.player(0).mode = GameMode::Survival;
            h.pump(200);
            assert!(deep(&h), "it cannot get out: {:?}", h.animals());
        }
    }
}

/// Rabbits eat what they can reach, and a fence keeps them out.
#[test]
fn rabbits_eat_unfenced_crops() {
    for fenced in [false, true] {
        let mut h = Harness::meadow(
            NOON,
            1,
            &[("base:rabbit", &[DVec3::new(4., 0., -6.)])],
        );
        let crop = BlockPos(h.spawn.floor().as_ivec3() + IVec3::new(0, 0, -5));
        h.stamp(BlockPos(crop.0 - IVec3::Y), h.id("base:farmland-high"));
        h.stamp(crop, h.id("base:crop-carrot-5"));
        if fenced {
            for x in -1..=1 {
                for z in -1..=1 {
                    if (x, z) != (0, 0) {
                        h.put_up(
                            BlockPos(crop.0 + IVec3::new(x, 0, z)),
                            "base:fence-planks",
                        );
                    }
                }
            }
        }
        for _ in 0..900 {
            h.pump(1);
            if h.block(crop) == BlockId::AIR {
                break;
            }
        }
        assert_eq!(h.block(crop) == BlockId::AIR, !fenced);
        let seeds = if fenced {
            vec![]
        } else {
            vec![("base:carrot-seeds", 1)]
        };
        assert_eq!(h.spilled(), seeds);
    }
}

/// A pack circles a lonely player with growls, and then bites until the end.
#[test]
fn wolves_hunt_whoever_is_alone_at_night() {
    let places = [-18., -20., -22.].map(|z| DVec3::new(0., 0., z));
    let mut h = Harness::meadow(NIGHT, 1, &[("base:wolf", &places)]);
    h.hunter(0, false);
    h.pump(100);
    assert_eq!(h.bites("base:wolf"), 0, "five seconds are a fair warning");
    assert!(h.animals().iter().any(|it| it.act == AnimalAct::Stalk));
    for _ in 0..1200 {
        h.pump(1);
        if h.survival().vitals.dead.is_some() {
            break;
        }
    }
    assert_eq!(
        h.survival().vitals.dead,
        Some(DamageCause::Bite("base:wolf".into()))
    );
    // Fifteen points of health, two at a time.
    assert!(h.bites("base:wolf") >= 7, "{}", h.bites("base:wolf"));
}

/// Fire, height, fences, company, daylight and the first night all keep wolves away.
#[test]
fn everybody_can_stay_safe_from_wolves() {
    for case in ["fire", "height", "fence", "company", "day", "first night"] {
        let places = [-18., -20., -22.].map(|z| DVec3::new(0., 0., z));
        let hour = match case {
            "day" => NOON,
            // The world begins in the morning.
            "first night" => 14.,
            _ => NIGHT,
        };
        let players = if case == "company" { 2 } else { 1 };
        let mut h = Harness::meadow(hour, players, &[("base:wolf", &places)]);
        let feet = h.spawn.floor().as_ivec3();
        h.face(0, h.spawn, 0.);
        match case {
            "fire" => {
                // Rain would put it out.
                h.put_up(BlockPos(feet + IVec3::new(2, 3, 0)), "base:granite");
                let pit = BlockPos(feet + IVec3::X * 2);
                h.put_up(pit, "base:fire-pit-lit");
                let fire = FireState::Pit(Coals {
                    ash: 0.,
                    fuel_hours: 8.,
                    top: None,
                });
                h.set_pit(pit, fire);
            },
            "height" => {
                h.put_up(BlockPos(feet), "base:granite");
                h.put_up(BlockPos(feet + IVec3::Y), "base:granite");
                h.face(0, h.spawn + DVec3::Y * 2., 0.);
            },
            "fence" => {
                for x in -2..=2_i32 {
                    for z in -2..=2_i32 {
                        if x.abs().max(z.abs()) == 2 {
                            h.put_up(
                                BlockPos(feet + IVec3::new(x, 0, z)),
                                "base:fence-planks",
                            );
                        }
                    }
                }
            },
            _ => {},
        }
        for player in 0..players {
            h.player(player).mode = GameMode::Survival;
        }
        h.pump(600);
        assert_eq!(
            h.bites("base:wolf"),
            0,
            "{case}: {:?} {:?}",
            h.animals(),
            h.code(BlockPos(feet + IVec3::X * 2))
        );
        assert_eq!(h.survivors(), players, "{case}");
    }
}

impl Harness {
    /// Count the players that are alive.
    fn survivors(&mut self) -> usize {
        let world = self.server.world_mut();
        let mut query = world.query::<&voxelith_server::PlayerVitals>();
        query
            .iter(world)
            .filter(|it| it.vitals.dead.is_none())
            .count()
    }
}

/// Everything about an individual comes back from the disk, also what nothing uses yet.
#[test]
fn individuals_survive_a_restart() {
    let traits = Traits::builder()
        .output(0.1)
        .growth(0.2)
        .temper(0.3)
        .hardiness(0.4)
        .resistance(0.5)
        .build();
    let father = Sire {
        kin: Kin {
            own: 7,
            parents: Some([8, 9]),
        },
        traits,
    };
    let places = [DVec3::new(0., 0., -9.), DVec3::new(3., 0., -9.)];
    let mut h = Harness::meadow_with(NOON, 1, &[("base:pig", &places)], |it| {
        it.sex = Sex::Female;
        it.generation = 4;
        it.tameness = 0.5;
        it.traits = traits;
        it.health = 5.;
        it.weight = 0.7;
        it.pregnancy = Some(Pregnancy {
            due: 9999.,
            father,
            litter: 6,
        });
    });
    let content = h.save.content();
    let column = BlockPos::from(h.spawn).column();
    h.pump(60);
    // Force the player file, which the restart waits for.
    let kept: Vec<_> = {
        let h = h.restart();
        let herds = h.save.herds(column, &content);
        let pigs = herds.into_iter().flat_map(|herd| herd.animals);
        pigs.collect()
    };
    assert_eq!(kept.len(), 2);
    for own in kept {
        assert_eq!(
            (own.sex, own.generation, own.tameness),
            (Sex::Female, 4, 0.5)
        );
        assert_eq!(own.traits, traits);
        assert_eq!(
            own.pregnancy,
            Some(Pregnancy {
                due: 9999.,
                father,
                litter: 6,
            })
        );
        assert_eq!(own.plight, Plight::Free);
        // Wounds heal by a quarter per day, and the weight follows slowly.
        assert!((5. ..5.5).contains(&own.health), "{}", own.health);
        assert!((0.7..0.75).contains(&own.weight), "{}", own.weight);
    }
}

/// Each client hears only of animals near it, and herds without anybody near sleep.
#[test]
fn far_animals_are_nobodys_business() {
    let mut h =
        Harness::meadow(NOON, 2, &[("base:pig", &[DVec3::new(0., 0., -20.)])]);
    h.pump(5);
    // Other herds may live where the land goes on.
    let known = |h: &Harness, client: usize| {
        let seen = Harness::seen_in(h.clients[client].world());
        seen.iter()
            .filter(|it| it.at.distance(h.spawn) < 64.)
            .count()
    };
    assert_eq!([known(&h, 0), known(&h, 1)], [1, 1]);
    let away = h.spawn + DVec3::X * f64::from(8 * CHUNK_SIZE);
    h.face(1, away, 0.);
    h.pump(30);
    assert_eq!([known(&h, 0), known(&h, 1)], [1, 0]);
    h.face(0, away, 0.);
    h.pump(60);
    let here = |h: &Harness| {
        h.animals().iter().any(|it| it.at.distance(h.spawn) < 64.)
    };
    assert!(!here(&h));
    h.face(1, h.spawn, 0.);
    h.face(0, h.spawn, 0.);
    h.pump_until(|h| [known(h, 0), known(h, 1)] == [1, 1], 300);
}

/// Nobody can read a damaged file of animals, but it is still there for whoever can repair
/// it, and the land goes on without them.
#[test]
fn damaged_animals_are_kept_for_repair() {
    let mut h = Harness::meadow(NOON, 1, &[]);
    h.pump(5);
    let mut h = h.come_back();
    let at = BlockPos::from(h.spawn - DVec3::Z * 2.);
    let column = at.column();
    let path = h.save.herd_path(column);
    // Whatever comes after a valid state is damage as well.
    let mut longer = fs::read(&path).expect("a file");
    longer.push(7);
    let damage = [b"no animals".to_vec(), longer];
    for bytes in &damage {
        drop(h.server);
        h.save.wait_for_writer();
        fs::write(&path, bytes).expect("damage");
        h = Harness::enter(h.save, 1);
        // Fish and hives write the file again.
        h.put_up(at, "base:skep");
        h.pump(45);
        h = h.come_back();
        let fauna = h.save.fauna(column, &h.content);
        assert_eq!(fauna.hives.len(), 1);
    }
    let mut kept = Harness::put_aside(&path);
    kept.sort_by_key(Vec::len);
    let mut damage = damage.to_vec();
    damage.sort_by_key(Vec::len);
    assert_eq!(kept, damage);
}

/// If the disk does not give a file away right now, that says nothing about the file. Nobody
/// moves it or writes another one in its place.
#[test]
fn an_unreadable_file_of_animals_stays_there() {
    let mut h = Harness::meadow(NOON, 1, &[]);
    h.pump(5);
    let h = h.come_back();
    let at = BlockPos::from(h.spawn - DVec3::Z * 2.);
    let path = h.save.herd_path(at.column());
    drop(h.server);
    h.save.wait_for_writer();
    // Nobody can read a folder like a file.
    fs::remove_file(&path).expect("a file");
    fs::create_dir(&path).expect("a folder");
    let mut h = Harness::enter(h.save, 1);
    h.put_up(at, "base:skep");
    h.pump(45);
    let h = h.come_back();
    assert_eq!(h.code(at), "skep");
    assert!(path.is_dir());
    assert!(Harness::put_aside(&path).is_empty());
}

/// Whatever moves to a column that the disk must not hear of would be gone tomorrow. An animal
/// that gets away as soon as its holder is back stays in the arms there.
#[test]
fn nobody_leaves_an_animal_where_it_gets_lost() {
    for lost in [false, true] {
        let (save, _) = Harness::left_carrying();
        let bytes = fs::read(save.player_path("Player0")).expect("player");
        let state: PlayerSave = serde_json::from_slice(&bytes).expect("player");
        let column = BlockPos::from(state.pose.position).column();
        let path = save.herd_path(column);
        if lost {
            fs::remove_file(&path).expect("a file");
            fs::create_dir(&path).expect("a folder");
        }
        let mut h = Harness::enter(save, 1);
        h.pump(25);
        assert_eq!(h.load().is_some(), lost);
        assert_eq!(h.animals().len(), usize::from(!lost));
        assert_eq!(h.saved().carried.is_some(), lost);
        // Nobody has to stay dead for that. The animal is free in the first good place.
        h.survival().vitals.dead = Some(DamageCause::Fall);
        h.pump(3);
        h.send(0, Respawn);
        h.pump(5);
        assert!(h.survival().vitals.dead.is_none());
    }
}

impl Harness {
    /// Read everything that the server has moved away from this path.
    fn put_aside(path: &std::path::Path) -> Vec<Vec<u8>> {
        let name = path.file_name().expect("a file").to_string_lossy();
        let name = format!("{name}.damaged-");
        let folder = path.parent().expect("a folder");
        let files = fs::read_dir(folder).expect("a folder").flatten();
        files
            .filter(|it| it.file_name().to_string_lossy().starts_with(&name))
            .map(|it| fs::read(it.path()).expect("kept"))
            .collect()
    }
}

/// One player file admits one player at a time, whatever the exact name.
#[test]
fn a_player_file_is_open_only_once() {
    let (save, _) = Harness::left_carrying();
    let mut h = Harness::open(save, 4);
    let hello = |name: &str| Hello {
        protocol_version: PROTOCOL_VERSION,
        player_name: name.into(),
        view_radius: 1,
    };
    h.send(0, hello("Player0"));
    h.send(1, hello("Player0"));
    h.pump_until(|h| !h.animals().is_empty(), 200);
    // The dot is no part of the file name.
    h.send(2, hello("Player.0"));
    h.pump(30);
    let welcome = |client| h.received::<Welcome>(client).len();
    assert_eq!([0, 1, 2].map(welcome), [1, 0, 0]);
    assert_eq!(h.animals().len(), 1);
    // Whoever has left can come back.
    drop(h.clients.remove(0));
    h.pump(5);
    h.send(2, hello("Player0"));
    h.pump(10);
    assert_eq!(h.received::<Welcome>(2).len(), 1);
}

/// Nobody picks a trap after the time is up, neither the dead nor somebody who comes back.
#[test]
fn late_hands_reach_no_trap() {
    let (save, cage) = Harness::left_carrying();
    let mut look = SetDown { yaw: 0., pitch: 0. };
    Harness::edit_player(&save, |state| {
        let PlayerPose { yaw, pitch, .. } = state.pose;
        look = SetDown { yaw, pitch };
    });
    let mut h = Harness::open(save, 2);
    h.hello(1, PROTOCOL_VERSION);
    let there =
        |h: &Harness| h.server.world().resource::<ChunkMap>().block(cage);
    h.pump_until(|h| there(h).is_some(), 200);
    h.hello(0, PROTOCOL_VERSION);
    h.send(0, look);
    // The rabbit is out as soon as the player and the land around are there.
    h.pump_until(|h| !h.animals().is_empty(), 300);
    h.pump(5);
    assert_eq!(h.code(cage), "cage-trap");
    assert_eq!(h.animals().len(), 1);

    let (mut h, cages) = Harness::caged(1);
    h.face_from(cages[0].0.as_dvec3() + DVec3::new(0.5, 0.2, 0.5), 2., 0.);
    h.interact(0, cages[0], Hotbar(0));
    h.pump(4);
    assert!(h.load().is_some());
    h.set_down();
    h.clients[0].update();
    h.survival().vitals.dead = Some(DamageCause::Fall);
    h.pump(10);
    assert_eq!(h.code(cages[0]), "cage-trap");
}

/// An animal stays where its holder died, also when that land is not in memory yet.
#[test]
fn a_new_life_waits_for_the_animal() {
    let (save, _) = Harness::left_carrying();
    let mut place = DVec3::ZERO;
    Harness::edit_player(&save, |state| {
        state.pose.position.x += 32.;
        state.game_mode = Some(GameMode::Survival);
        state.vitals.health = 0.5;
        state.vitals.sick_hours = 1e-6;
    });
    let mut h = Harness::open(save, 1);
    place.x = h.spawn.x + 32.;
    h.hello(0, PROTOCOL_VERSION);
    h.send(0, Respawn);
    h.pump_until(|h| !h.animals().is_empty(), 200);
    assert_eq!(h.received::<Hurt>(0).len(), 1);
    assert!((h.animals()[0].at.x - place.x).abs() < 4.);
    // The request is not forgotten meanwhile.
    h.pump(5);
    assert!(h.survival().vitals.dead.is_none());
}

/// Whoever was just put down has not been here while the others were alone, and the others
/// lose nothing by that.
#[test]
fn newcomers_have_no_past() {
    let gone: fn(f64) -> Plight = |now| Plight::Dead { since: now - 1000. };
    // The time in another trap is no time at large either.
    let late = |now| Plight::Trapped {
        trap: BlockPos(IVec3::new(100, 163, 40)),
        until: now - 0.25,
    };
    for plight in [gone, late] {
        let (h, trap, _) =
            Harness::stray_by_a_trap(true, IVec3::X * 12, plight);
        assert_eq!(h.code(trap), "cage-trap-baited");
    }
    // Whoever has got out of another trap in the meantime counts as well.
    let out = |now| Plight::Trapped {
        trap: BlockPos(IVec3::new(100, 163, 40)),
        until: now - 952.,
    };
    let free: fn(f64) -> Plight = |_| Plight::Free;
    for (returning, plight) in
        [(false, free), (true, free), (false, out), (true, out)]
    {
        let (mut h, trap, column) =
            Harness::stray_by_a_trap(returning, IVec3::X * 12, plight);
        assert_eq!(h.code(trap), "cage-trap-shut");
        h.saved();
        let herds = h.save.herds(column, &h.content);
        let old = herds.iter().flat_map(|it| &it.animals);
        let old = old.filter(|own| own.generation == 12);
        let old: Vec<_> = old.map(|own| own.plight).collect();
        assert!(
            matches!(old[..], [Plight::Trapped { .. }]),
            "with a newcomer: {returning}, {old:?}"
        );
    }
}

/// Whoever has been at large for longest is in the trap, wherever it stands in the list.
#[test]
fn the_longest_at_large_meets_the_trap() {
    let (h, _, column) =
        Harness::stray_on_disk(false, IVec3::X * 12, |_| Plight::Free);
    let mut herds = h.save.herds(column, &h.content);
    drop(h.server);
    h.save.wait_for_writer();
    let animals = &mut herds.first_mut().expect("the herd").animals;
    let mut young = *animals.first().expect("the stray");
    (young.generation, young.hour) = (13, young.hour + 998.);
    animals.insert(0, young);
    h.save.write_herds(column, herds, &h.content);
    let mut h = Harness::open(h.save, 1);
    h.hello(0, PROTOCOL_VERSION);
    h.pump_until(|h| !h.animals().is_empty(), 900);
    h.pump(1);
    h.saved();
    let plight = [12, 13].map(|who| h.plight_on_disk(column, who));
    assert!(matches!(plight, [Plight::Trapped { .. }, Plight::Free]));
}

/// The last animal of a column that moves to a trap in the next one is gone from the file
/// of the first.
#[test]
fn a_move_to_another_column_is_saved_on_both_sides() {
    let (mut h, trap, column) =
        Harness::stray_by_a_trap(false, IVec3::NEG_Z * 12, |_| Plight::Free);
    let target = trap.column();
    assert_ne!(target, column);
    assert_eq!(h.code(trap), "cage-trap-shut");
    h.saved();
    let count = |column| {
        let herds = h.save.herds(column, &h.content);
        herds.iter().map(|it| it.animals.len()).sum::<usize>()
    };
    assert_eq!((count(column), count(target)), (0, 1));
    drop(h.server);
    h.save.wait_for_writer();
    let mut h = Harness::enter(h.save, 1);
    h.pump(50);
    assert_eq!(h.animals().len(), 1, "{:?}", h.animals());
}

impl Harness {
    /// Fill the crowd with deer, so that two rabbits in their traps stay plain numbers. Their
    /// generations tell them apart.
    fn waiting_rabbits() -> (Self, [BlockPos; 2]) {
        let deer = [DVec3::new(15., 0., 5.); Harness::CROWD];
        let floor = 1. / 16.;
        let rabbits = [DVec3::new(0., floor, 2.), DVec3::new(2., floor, 2.)];
        let herds: [(&str, &[DVec3]); 2] =
            [("base:deer", &deer), ("base:rabbit", &rabbits)];
        let mut h = Self::meadow_of(NOON, 2, &herds, |herd| {
            if herd.animals.len() == rabbits.len() {
                for (generation, own) in (11..).zip(&mut herd.animals) {
                    own.generation = generation;
                    own.plight = Plight::Trapped {
                        trap: BlockPos::from(own.pos),
                        until: herd.hour + 48.,
                    };
                }
            }
            (herd.room, herd.stock) = (0, 0.);
        });
        h.pump(64);
        assert!(h.animals().iter().all(|it| it.species == "base:deer"));
        let spawn = h.spawn;
        let cages = rabbits.map(|at| BlockPos::from(spawn + at));
        (h, cages)
    }

    /// Stand in front of a trap with the eyes on it.
    fn face_trap(&mut self, trap: BlockPos) {
        self.face_from(trap.0.as_dvec3() + DVec3::splat(0.5), 2., 0.);
    }

    /// Read from the disk what has become of the animal of this generation.
    fn plight_on_disk(&self, column: ColumnPos, generation: u16) -> Plight {
        let herds = self.save.herds(column, &self.content);
        let mut all = herds.iter().flat_map(|it| &it.animals);
        let own = all.find(|own| own.generation == generation);
        own.expect("the animal is on disk").plight
    }
}

/// Whoever sat in a trap that is gone is free, even if it waits for a place in the crowd, the
/// world stops in that very tick, or somebody was just putting it in there.
#[test]
fn a_new_trap_does_not_inherit_the_old_prey() {
    for case in ["mined", "saved", "closing"] {
        let (mut h, [old, other]) = Harness::waiting_rabbits();
        h.face(1, h.spawn + DVec3::X * 1.5, 0.);
        h.face_trap(old);
        match case {
            "mined" => h.break_down(old),
            "saved" => h.send(0, MiningTarget::from(Some(old))),
            _ => {
                h.interact(0, old, Hotbar(0));
                h.pump(6);
                assert!(h.load().is_some());
                h.set_down();
                h.send(1, MiningTarget::from(Some(old)));
                h.pump(3);
            },
        }
        h.saved();
        assert_eq!(h.block(old), BlockId::AIR, "{case}");
        assert_eq!(h.plight_on_disk(h.center(), 11), Plight::Free, "{case}");
        h.put_up(old, "base:cage-trap");
        h.face_trap(other);
        h.interact(0, other, Hotbar(0));
        h.pump(6);
        assert!(h.load().is_some(), "{case}");
        h.face_trap(old);
        h.set_down();
        h.pump(3);
        assert!(h.load().is_none(), "{case}");
        assert_eq!(h.code(old), "cage-trap-shut", "{case}");
        h.interact(0, old, Hotbar(0));
        h.pump(6);
        let held = h.saved().carried.map(|it| it.own.generation);
        assert_eq!(held, Some(12), "{case}");
    }
}

/// The time alone counts against the traps of the next column as well, however late that one
/// arrives.
#[cfg(unix)]
#[test]
fn a_herd_waits_for_the_land_around() {
    for returning in [false, true] {
        let (h, trap, column) =
            Harness::stray_on_disk(returning, IVec3::NEG_Z * 12, |_| {
                Plight::Free
            });
        drop(h.server);
        h.save.wait_for_writer();
        // The loader waits at a pipe until somebody writes into it.
        let next = h.save.herd_path(trap.column());
        let bytes = fs::read(&next).expect("herds");
        fs::remove_file(&next).expect("herds");
        let pipe = std::process::Command::new("mkfifo").arg(&next).status();
        assert!(pipe.expect("mkfifo").success());
        let mut h = Harness::open(h.save, 1);
        h.hello(0, PROTOCOL_VERSION);
        let here = ChunkPos(IVec3::new(column.x, 0, column.y));
        let is_there = |h: &Harness| {
            let chunks = h.server.world().resource::<ChunkMap>();
            chunks.0.contains_key(&here)
        };
        h.pump_until(is_there, 900);
        // At least one round of the herds.
        h.pump(25);
        assert!(h.animals().is_empty(), "{returning}");
        // Whoever comes along has nothing to do with that.
        assert!(h.load().is_none());
        fs::write(&next, &bytes).expect("pipe");
        fs::remove_file(&next).expect("pipe");
        fs::write(&next, bytes).expect("herds");
        h.pump_until(|h| !h.animals().is_empty(), 900);
        h.pump(1);
        assert_eq!(h.code(trap), "cage-trap-shut", "{returning}");
    }
}

/// A herd that recovers sends nobody into a trap who was not there before.
#[test]
fn recruits_have_met_no_trap() {
    let (h, trap, column) =
        Harness::stray_on_disk(false, IVec3::X * 15, |_| Plight::Free);
    let herds = h.save.herds(column, &h.content);
    drop(h.server);
    h.save.wait_for_writer();
    // The same land, but with a wild herd without anybody left. Its place is out of sight.
    let mut herd = herds.into_iter().next().expect("the herd");
    (herd.room, herd.stock) = (3, 0.);
    herd.animals.clear();
    h.save.write_herds(column, vec![herd], &h.content);
    Harness::edit_player(&h.save, |state| state.pose.position.x += 43.);
    let mut h = Harness::open(h.save, 1);
    h.hello(0, PROTOCOL_VERSION);
    h.pump_until(|h| !h.animals().is_empty(), 200);
    h.pump(1);
    assert_eq!(h.code(trap), "cage-trap-baited");
}

/// Hands do not reach through land that is not there yet.
#[test]
fn nobody_reaches_through_unknown_land() {
    let (mut h, cages) = Harness::caged(1);
    h.interact(0, cages[0], Hotbar(0));
    h.pump(4);
    assert!(h.load().is_some());
    let origin = h.center().origin();
    let corner = DVec3::new(
        f64::from(origin.x + CHUNK_SIZE),
        h.spawn.y,
        f64::from(origin.y),
    );
    let target = corner + DVec3::new(0.5, 0., -1.5);
    let target = BlockPos::from(target);
    h.put_up(target, "base:cage-trap");
    let feet = corner + DVec3::new(-0.7, 0., 0.75);
    let way = target.0.as_dvec3() + DVec3::new(0.5, 0.25, 0.5)
        - feet
        - DVec3::Y * PlayerPose::EYE_HEIGHT;
    let gap = corner + DVec3::new(-0.2, 0.9, -0.2);
    let gap = BlockPos::from(gap).chunk();
    let world = h.server.world_mut();
    let mut poses = world.query::<&mut PlayerPose>();
    let mut pose = poses.single_mut(world).expect("one player");
    pose.position = feet;
    pose.yaw = (-way.x).atan2(-way.z) as f32;
    pose.pitch = way.y.atan2(way.xz().length()) as f32;
    let mut chunks = world.resource_mut::<ChunkMap>();
    let missing = chunks.0.remove(&gap).expect("resident");
    h.set_down();
    h.pump(3);
    let world = h.server.world_mut();
    world.resource_mut::<ChunkMap>().0.insert(gap, missing);
    assert_eq!(h.code(target), "cage-trap");
}

/// Nobody aims from a place that is not there yet, not even at a trap that is.
#[test]
fn nobody_aims_out_of_unknown_land() {
    let (mut h, cages) = Harness::caged(1);
    let cage = cages[0];
    h.face_from(cage.0.as_dvec3() + DVec3::new(0.5, 0.25, 0.5), 1.63, 0.);
    h.interact(0, cage, Hotbar(0));
    h.pump(4);
    assert!(h.load().is_some());
    let gap = BlockPos::from(h.pose(0).eye()).chunk();
    assert_ne!(gap, cage.chunk());
    let world = h.server.world_mut();
    let mut chunks = world.resource_mut::<ChunkMap>();
    let missing = chunks.0.remove(&gap).expect("resident");
    h.set_down();
    h.pump(3);
    let world = h.server.world_mut();
    world.resource_mut::<ChunkMap>().0.insert(gap, missing);
    assert_eq!(h.code(cage), "cage-trap");
}

/// An animal moves to the column of the trap that has caught it, and both are always in
/// memory together.
#[test]
fn a_trap_and_its_prey_share_a_column() {
    let h = Harness::meadow(NOON, 1, &[]);
    let border = f64::from(h.center().y * CHUNK_SIZE);
    let rabbit = [DVec3::new(0., 0., border + 2.5 - h.spawn.z)];
    drop(h);
    let mut h = Harness::meadow(NOON, 1, &[("base:rabbit", &rabbit)]);
    // The bait lies on the other side of the border.
    let near = DVec3::new(h.spawn.x, h.spawn.y, border + 0.5);
    let trap = BlockPos::from(near - DVec3::Z);
    assert_ne!(trap.column(), h.center());
    h.pen(trap);
    h.put_up(trap, "base:cage-trap-baited");
    h.move_player(near + DVec3::X * 3.);
    h.await_catch(trap, "base:cage-trap-shut");
    h.run_until(|h| h.animals().len() == 1, 20);
    assert_eq!(h.animals()[0].act, AnimalAct::Held);
    h.saved();
    let caught = h.save.herds(trap.column(), &h.content);
    let caught: Vec<_> = caught.iter().flat_map(|it| &it.animals).collect();
    assert!(
        matches!(caught[..], [own] if matches!(own.plight, Plight::Trapped { trap: at, .. } if at == trap))
    );
    assert!(
        h.save
            .herds(h.center(), &h.content)
            .iter()
            .all(|herd| herd.animals.is_empty() && herd.stock < 0.1)
    );
}

/// The time in a trap runs out while nobody is there, and the trap knows about it.
#[test]
fn traps_open_behind_the_back() {
    let (mut h, cages) = Harness::caged(1);
    let cage = cages[0];
    h.put_up(cage, "base:basket-trap-shut");
    h.move_player(h.spawn + DVec3::Z * 128.);
    let there =
        move |h: &Harness| h.server.world().resource::<ChunkMap>().cell(cage);
    h.pump_until(|h| there(h).is_none(), 100);
    let now = h.hours();
    h.jump_to(now + 2000.);
    h.pump(60);
    h.move_player(h.spawn);
    h.pump_until(|h| there(h).is_some(), 300);
    h.pump(80);
    assert_eq!(h.block(cage), BlockId::AIR);
}

/// Animals that wait for a place in the crowd get out in time and into arms as well.
#[test]
fn a_crowd_does_not_lock_traps() {
    let rabbit = [DVec3::new(0., 1. / 16., 2.)];
    let deer = [DVec3::new(15., 0., 5.); Harness::CROWD];
    let herds = [("base:deer", &deer[..]), ("base:rabbit", &rabbit)];
    let open = || {
        let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
            if let [own] = &mut herd.animals[..] {
                own.plight = Plight::Trapped {
                    trap: BlockPos::from(own.pos),
                    until: herd.hour + 48.,
                };
            }
            (herd.room, herd.stock) = (0, 0.);
        });
        h.pump(60);
        let cage = BlockPos::from(h.spawn + rabbit[0]);
        h.face_from(cage.0.as_dvec3() + DVec3::new(0.5, 0.25, 0.5), 2., 0.);
        assert_eq!(h.animals().len(), Harness::CROWD);
        (h, cage)
    };
    let (mut h, cage) = open();
    let waits = !h.animals().iter().any(|it| it.species == "base:rabbit");
    h.interact(0, cage, Hotbar(0));
    h.pump(4);
    assert!(h.load().is_some(), "waits: {waits}");
    let (mut h, cage) = open();
    let now = h.hours();
    h.jump_to(now + 49.);
    h.pump(60);
    assert_eq!(h.code(cage), "cage-trap");
}

/// What nobody can see any more takes no place in the crowd, and a herd that is larger than
/// the whole crowd wakes up in parts.
#[test]
fn even_large_herds_wake_up() {
    let rabbits = [DVec3::X; Harness::CROWD + 1];
    let herds = [("base:rabbit", &rabbits[..])];
    for (dead, awake) in [(Harness::CROWD, 1), (0, Harness::CROWD)] {
        let mut h = Harness::meadow_of(NOON, 1, &herds, |herd| {
            (herd.room, herd.stock) = (0, 0.);
            for own in &mut herd.animals[..dead] {
                own.health = 0.;
                own.plight = Plight::Dead {
                    since: herd.hour - 25.,
                };
            }
        });
        h.pump(60);
        assert_eq!(h.animals().len(), awake, "{dead} dead");
    }
}

/// A wolf that can hardly walk starts no hunt, also right after it was loaded.
#[test]
fn hurt_wolves_hunt_nobody() {
    let wolf = [DVec3::new(0., 0., -10.)];
    let mut h =
        Harness::meadow_with(NIGHT, 1, &[("base:wolf", &wolf)], |own| {
            own.health = 2.;
        });
    h.hunter(0, false);
    h.pump(400);
    assert_eq!(h.bites("base:wolf"), 0);
}

/// Two players who hit back in turn do not make a pack bite faster, even when the first
/// bite has killed one of them.
#[test]
fn wolves_take_turns_between_two_players() {
    let wolves = [DVec3::X * 4., DVec3::NEG_X * 4.];
    for health in [15., 1.] {
        let mut h = Harness::meadow(NOON, 2, &[("base:wolf", &wolves)]);
        for player in 0..2 {
            h.in_hand(player, "base:stone-spear", 1);
            h.player(player).mode = GameMode::Survival;
        }
        let world = h.server.world_mut();
        let mut states = world.query::<(&PlayerName, &mut PlayerVitals)>();
        for (name, mut state) in states.iter_mut(world) {
            if name.0 == "Player0" {
                state.vitals.health = health;
            }
        }
        h.send(0, Stab);
        let mut bites = [None; 2];
        let mut before = h.animals();
        for tick in 0..60 {
            let animals = h.animals();
            let world = h.server.world_mut();
            let mut poses = world.query::<(&PlayerName, &mut PlayerPose)>();
            for (name, mut pose) in poses.iter_mut(world) {
                // A wolf that runs is out of the way of a stab in a single tick.
                let own = usize::from(name.0 == "Player1");
                let ahead = animals[own].at * 2. - before[own].at;
                pose.position = ahead + DVec3::Z * 1.1;
                pose.yaw = 0.;
                let fall = 0.42 - PlayerPose::EYE_HEIGHT;
                pose.pitch = fall.atan2(1.1) as f32;
            }
            before = animals;
            for (player, bite) in bites.iter_mut().enumerate() {
                if bite.is_none() && !h.received::<Hurt>(player).is_empty() {
                    *bite = Some(tick);
                }
            }
            // The dead leave the mind of the pack first.
            if bites[0].is_some_and(|first| tick == first + 6) {
                h.send(1, Stab);
            }
            if bites[1].is_some() {
                break;
            }
            h.pump(1);
        }
        let [Some(first), Some(second)] = bites else {
            panic!("somebody was not bitten: {bites:?}");
        };
        assert!(second - first >= 15, "{first} and {second} at {health}");
    }
}

/// The pack stays tired from its last bite, even if the land has left the memory since then.
#[test]
fn wolves_stay_tired_while_nobody_is_there() {
    let wolves = [DVec3::X * 4., DVec3::NEG_X * 4.];
    let h = Harness::meadow(NOON, 2, &[("base:wolf", &wolves)]);
    drop(h.server);
    h.save.wait_for_writer();
    let mut h = Harness::open(h.save, 2);
    // Stand right behind the wolf on one's own side, stab it once and wait for a bite.
    let stab = |h: &mut Harness, player: usize, health: f32| {
        h.in_hand(player, "base:stone-spear", 1);
        h.player(player).mode = GameMode::Survival;
        h.survival().vitals.health = health;
        h.send(player, Stab);
        for _ in 0..100 {
            let mut wolves = h.animals();
            wolves.sort_by(|one, two| one.at.x.total_cmp(&two.at.x));
            let at = wolves.get(player).expect("a wolf").at;
            let mut pose = h.pose(player);
            pose.position = at + DVec3::Z * 1.1;
            pose.yaw = 0.;
            let fall = 0.42 - PlayerPose::EYE_HEIGHT;
            pose.pitch = fall.atan2(1.1) as f32;
            h.pump(1);
            if !h.received::<Hurt>(player).is_empty() {
                let time = h.server.world().resource::<Time<Fixed>>();
                return time.elapsed();
            }
        }
        panic!("nobody bit {player}: {:?}", h.animals());
    };
    h.hello(1, PROTOCOL_VERSION);
    // The herds are counted once per second. Bite right before that, so that the pack is back
    // as soon as possible.
    let second = |h: &Harness| {
        let time = h.server.world().resource::<Time<Fixed>>();
        time.elapsed().subsec_millis()
    };
    h.pump_until(|h| h.animals().len() == 2, 200);
    // Wolves that have just come wait as well.
    h.pump(30);
    h.pump_until(|h| second(h) == 500, 20);
    let first = stab(&mut h, 1, 1.);
    drop(h.clients.pop());
    h.hello(0, PROTOCOL_VERSION);
    h.pump(1);
    assert!(h.animals().is_empty());
    h.pump_until(|h| h.animals().len() == 2, 200);
    let second = stab(&mut h, 0, 15.);
    // Nobody can tell whether it is the same wolf, so all of them need the time of one.
    let gap = second.saturating_sub(first);
    assert!(gap >= Duration::from_millis(1500), "{gap:?}");
}

/// Nobody comes back with an animal in the arms that could never have been there.
#[test]
fn damaged_loads_are_refused() {
    let (save, _) = Harness::left_carrying();
    Harness::edit_player(&save, |state| {
        let load = state.carried.as_mut().expect("rabbit");
        load.own.plight = Plight::Dead {
            since: load.own.born,
        };
    });
    let mut h = Harness::open(save, 1);
    h.hello(0, PROTOCOL_VERSION);
    h.pump(60);
    assert!(h.received::<Welcome>(0).is_empty());

    let (save, _) = Harness::left_carrying();
    Harness::edit_player(&save, |state| {
        let load = state.carried.as_mut().expect("rabbit");
        load.species = "base:wolf".into();
    });
    let mut h = Harness::open(save, 1);
    h.hello(0, PROTOCOL_VERSION);
    h.pump(60);
    assert_eq!(h.received::<Welcome>(0).len(), 1);
    assert!(h.animals().is_empty());
}

/// Nobody sees a carcass stand for a moment.
#[test]
fn the_dead_lie_from_the_first_moment() {
    let places = [DVec3::X * 3.; 20];
    let herds = [("base:deer", &places[..])];
    let h = Harness::meadow_with(NOON, 1, &herds, |own| {
        own.health = 0.;
        own.plight = Plight::Dead {
            since: own.born + 10_000.,
        };
    });
    assert!(h.animals().iter().all(|it| it.act == AnimalAct::Dead));
}

/// A pack hunts as long as one of its wolves is near enough. A straggler neither calls the
/// others off nor keeps them from starting.
#[test]
fn a_straggler_does_not_call_off_the_hunt() {
    let places = [DVec3::new(0., 0., -20.), DVec3::new(-47., 0., -47.)];
    let mut h = Harness::meadow(NIGHT, 1, &[("base:wolf", &places)]);
    h.hunter(0, false);
    h.run_until(|h| h.bites("base:wolf") > 0, 900);
}

/// Whoever comes right out of the arms of somebody runs where that player looks, and not
/// always east.
#[test]
fn an_animal_runs_where_it_is_put_down() {
    for yaw in [0., 0.5, 1., 1.5] {
        let (mut h, cages) = Harness::caged(1);
        let cage = *cages.first().expect("a cage");
        h.face_from(cage.0.as_dvec3() + DVec3::new(0.5, 0.2, 0.5), 2., 0.);
        h.interact(0, cage, Hotbar(0));
        h.pump(4);
        assert!(h.load().is_some());
        let place = h.spawn + DVec3::Z * 3.;
        h.face(0, place, yaw * std::f32::consts::PI);
        let ahead = h.pose(0).look();
        h.set_down();
        h.pump(25);
        assert!(h.load().is_none());
        let way = h.animals()[0].at - place;
        assert!(way.dot(ahead) > 0.5, "{yaw}: {way} instead of {ahead}");
    }
}
