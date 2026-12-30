//! Hang bells on animals, find them again and get the bells back.
use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    DamageCause, GameMode,
    HeldSlot::{Hotbar, Offhand},
    Herd, Individual, Vitals,
};
use voxelith_protocol::{
    AnimalAct, Hold, HoldUse, Noise, Pat, PlayerPose, Posture, Stab,
    WorkStopped,
};

use super::harness::{Harness, NOON};

impl Harness {
    const BELL: &str = "base:copper-bell";
    /// Ticks until the bell hangs, with some for the way of the messages.
    const HANGING: usize = 14;

    /// Stand beside one animal of a generation, which people keep or not, with two bells.
    fn herder(code: &str, generation: u16, kept: bool) -> Self {
        let mut h = Self::beside(NOON, (code, kept), |own| {
            own.generation = generation;
        });
        h.in_hand(0, Self::BELL, 2);
        h
    }

    /// Hold the button with the bell on the only animal until it hangs or not.
    fn put_on(&mut self) {
        self.hold_at(0, Self::HANGING, 1.5, 0.5);
    }

    /// Hold the button with the bell on the only animal while something happens right before
    /// each tick. Tell in which one the bell got there.
    fn hang_while(
        &mut self,
        mut change: impl FnMut(&mut Self, usize),
    ) -> Option<usize> {
        let slot = Hotbar(0);
        let (target, press) = (None, 1);
        self.send(
            0,
            HoldUse::Start(Hold {
                slot,
                target,
                press,
            }),
        );
        let bells = self.owned(0, Self::BELL);
        let hung = (0..Self::HANGING + 4).find(|&tick| {
            change(self, tick);
            self.follow(0, 1, 1.5, 0.5);
            self.owned(0, Self::BELL) < bells
        });
        self.send(0, HoldUse::Release);
        hung
    }

    /// Press the button for the other hand, without any block in sight.
    fn press_offhand(&mut self) {
        self.send(
            0,
            HoldUse::Start(Hold {
                slot: Offhand,
                target: None,
                press: 1,
            }),
        );
    }

    /// Reach out for the bell of the only animal.
    fn unhang(&mut self) {
        self.act_on(0, [1.5, 0.5], |PlayerPose { yaw, pitch, .. }| Pat {
            yaw,
            pitch,
            bell: true,
        });
        self.pump(3);
    }

    /// Read the bell of the only animal on the disk.
    fn bell_on_disk(&self) -> Option<DVec3> {
        let herds = self.herds_on_disk();
        let mut all = herds.iter().flat_map(|herd: &Herd| &herd.animals);
        let own: &Individual = all.next().expect("one animal");
        assert!(all.next().is_none());
        own.bell
    }
}

/// Only an animal that belongs to somebody takes a bell, and only one. Hands get it back.
#[test]
fn bells_hang_on_owned_animals_only() {
    for (code, generation, kept, hangs) in [
        ("base:sheep", 1, true, true),
        ("base:cow", 10, true, true),
        // Caught in the wild, and not on a rope.
        ("base:sheep", 0, true, false),
        ("base:sheep", 0, false, false),
        // Nobody leads a chicken, and it has no neck for this.
        ("base:chicken", 10, true, false),
    ] {
        let mut h = Harness::herder(code, generation, kept);
        h.put_on();
        let context = format!("{code} {generation} {kept}");
        assert_eq!(h.care().bell, hangs, "{context}");
        let left = 2 - u16::from(hangs);
        assert_eq!(h.owned(0, Harness::BELL), left, "{context}");
        if !hangs {
            continue;
        }
        // A second one finds no place.
        h.put_on();
        assert_eq!(h.owned(0, Harness::BELL), 1, "{context}");
        // The hands have to be empty to take it off.
        h.unhang();
        assert!(h.care().bell, "{context}");
        h.player(0).inventory = default();
        h.unhang();
        assert!(!h.care().bell, "{context}");
        assert_eq!(h.owned(0, Harness::BELL), 1, "{context}");
        // Nothing is left to take, however often somebody asks.
        h.player(0).inventory = default();
        for _ in 0..3 {
            h.unhang();
        }
        assert_eq!(h.owned(0, Harness::BELL), 0, "{context}");
        assert!(h.drops().is_empty());
    }
}

/// Whoever leaves with an animal on the rope lets go of it there, also for the disk. It does
/// not walk back to where the bell was hung.
#[test]
fn leaving_lets_go_of_a_led_animal() {
    let mut h = Harness::herder("base:goat", 10, true);
    h.put_on();
    let rope = h.stack("base:rope", 1);
    h.player(0).inventory.hotbar[0] = Some(rope);
    h.hold_at(0, 25, 1.5, 0.5);
    h.pump(20);
    let start = h.animals()[0].at;
    let from = start + DVec3::Z * 2.;
    for step in 0..=110 {
        h.face(0, from + DVec3::X * f64::from(step) * 0.2, 0.);
        h.pump(3);
    }
    h.pump(25);
    let at = h.animals()[0].at;
    assert!(h.care().led && at.distance(start) > 17., "{start} to {at}");
    // The next save finds the place as if somebody had let go there.
    h.saved();
    assert!(h.care().led);
    let post = h.bell_on_disk().expect("a bell");
    assert!(post.distance(at) < 3., "{post} and {at}");
    let mut h = h.restart();
    h.pump_until(|h| h.animals().len() == 1, 100);
    assert!(!h.care().led && h.care().bell);
    let post = h.bell_on_disk().expect("a bell");
    assert!(post.distance(at) < 3., "{post} and {at}");
}

/// A rope makes the animal somebody's own. Letting go keeps the bell on, and the animal
/// then stays around that place.
#[test]
fn a_rope_is_enough_for_a_bell() {
    let mut h = Harness::herder("base:goat", 0, true);
    h.lead();
    assert!(h.care().led);
    h.put_on();
    let care = h.care();
    assert!(care.bell && care.led, "{care:?}");
    // The other hand lets go somewhere else.
    let away = DVec3::new(9., 0., -9.);
    let start = h.animals()[0].at;
    for step in 0..60 {
        let share = f64::from(step) / 60.;
        let place = h.spawn + Harness::PEN * 0.6;
        h.face(0, place.lerp(h.spawn + away, share), 0.);
        h.pump(3);
    }
    h.press_offhand();
    h.follow(0, 25, 1.5, 0.5);
    h.send(0, HoldUse::Release);
    h.pump(25);
    assert!(!h.care().led);
    let at = h.animals()[0].at;
    assert!(at.distance(start) > 4., "{start} to {at}");
    h.saved();
    let post = h.bell_on_disk().expect("a bell");
    assert!(post.distance(at) < 4., "{post} and {at}");
}

/// An animal from the wild belongs to somebody only for as long as the rope holds, up to the
/// very tick in which the bell would hang. One that was bred takes it anyway.
#[test]
fn a_bell_needs_the_rope_to_the_end() {
    let led = |generation| {
        let mut h = Harness::herder("base:goat", generation, true);
        h.lead();
        assert!(h.care().led);
        h
    };
    let last = led(0).hang_while(|_, _| {}).expect("a bell in the end");
    for (generation, early) in [(0, 5), (0, 1), (0, 0), (1, 1), (1, 0)] {
        let context = format!("{generation}, {early} ticks early");
        let mut h = led(generation);
        let hung = h.hang_while(|h, tick| {
            if tick + early == last {
                h.player(0).inventory.offhand = None;
            }
        });
        let owned = generation > 0;
        assert_eq!(hung, owned.then_some(last), "{context}");
        // The client sees the rope, but not that it is gone here.
        let stops = h.received::<WorkStopped>(0).len();
        assert_eq!(stops, usize::from(!owned), "{context}");
        h.pump(25);
        let care = h.care();
        assert_eq!((care.bell, care.led), (owned, false), "{context}");
        let left = 2 - u16::from(owned);
        assert_eq!(h.owned(0, Harness::BELL), left, "{context}");
    }
    // Whoever has let go on purpose has nothing to hang it on either.
    let mut h = led(0);
    h.press_offhand();
    h.follow(0, 25, 1.5, 0.5);
    h.send(0, HoldUse::Release);
    h.follow(0, 25, 1.5, 0.5);
    assert!(!h.care().led);
    assert_eq!(h.hang_while(|_, _| {}), None);
    // It fights its way out in the very tick in which the bell would hang, or one later.
    for late in [0, 1] {
        let mut h = Harness::herder("base:goat", 0, true);
        let rope = h.stack("base:rope", 1);
        let bells = h.player(0).inventory.hotbar[0].replace(rope);
        h.send(
            0,
            HoldUse::Start(Hold {
                slot: Hotbar(0),
                target: None,
                press: 1,
            }),
        );
        // The rope wears down as soon as the animal hangs on it.
        while h.player(0).inventory.hotbar[0] == Some(rope) {
            h.follow(0, 1, 1.5, 0.5);
        }
        h.send(0, HoldUse::Release);
        let mut player = h.player(0);
        let hands = &mut player.inventory;
        hands.offhand = std::mem::replace(&mut hands.hotbar[0], bells);
        let fight = Harness::ticks(Individual::STRUGGLE);
        h.follow(0, fight - (last + 1) - late, 1.5, 0.5);
        let hung = h.hang_while(|_, _| {});
        assert_eq!(hung, (late == 1).then_some(last), "{late}");
    }
}

/// Everybody else has to leave an animal on a rope alone, and the dead have no hands.
#[test]
fn strangers_do_not_reach_the_bell() {
    let mut h = Harness::herder("base:sheep", 3, true);
    h.put_on();
    assert!(h.care().bell);
    h.player(0).inventory = default();
    // Too far away, behind a wall and dead.
    for case in 0..3 {
        let at = h.animals()[0].at;
        // The wall ends less than two blocks away, wherever in its cell the animal stands.
        let distance = [4.5, 2.2, 1.5][case];
        h.face_from(at, distance, 0.5);
        let PlayerPose { yaw, pitch, .. } = *h.pose(0);
        // The eyes would look over a single block.
        let wall = [DVec3::Z, DVec3::Z + DVec3::Y]
            .map(|step| voxelith_core::BlockPos::from(at + step));
        if case == 1 {
            for at in wall {
                h.put_up(at, "base:granite");
            }
        }
        if case == 2 {
            h.survival().vitals.dead = Some(DamageCause::Fall);
        }
        let bell = true;
        h.send(0, Pat { yaw, pitch, bell });
        h.pump(3);
        assert!(h.care().bell, "case {case}");
        for at in wall {
            h.put_up(at, "core:air");
        }
    }
    h.survival().vitals = Vitals::fresh();
    // No number gives no direction.
    h.send(
        0,
        Pat {
            yaw: f32::NAN,
            pitch: f32::INFINITY,
            bell: true,
        },
    );
    h.pump(3);
    assert!(h.care().bell);
    h.unhang();
    assert!(!h.care().bell);
}

/// The bell falls down with its owner, once and in the same tick.
#[test]
fn the_dead_leave_their_bell() {
    let mut h = Harness::herder("base:sheep", 3, true);
    h.put_on();
    assert_eq!(h.owned(0, Harness::BELL), 1);
    h.in_hand(0, "base:stone-spear", 1);
    h.pump(2);
    h.act_on(0, [2., 0.5], |_| Stab);
    h.pump(4);
    assert_eq!(h.animals()[0].act, AnimalAct::Dead);
    assert_eq!(h.spilled(), [(Harness::BELL, 1)]);
    h.act_on(0, [2., 0.5], |_| Stab);
    h.pump(25);
    assert_eq!(h.spilled(), [(Harness::BELL, 1)]);
    assert!(!h.care().bell);
}

/// The disk keeps the bell and its place, also of a herd that is asleep.
#[test]
fn bells_survive_the_disk() {
    let mut h = Harness::herder("base:cow", 2, true);
    h.put_on();
    let mut h = h.come_back();
    h.pump_until(|h| h.animals().len() == 1, 100);
    assert!(h.care().bell);
    let post = h.bell_on_disk().expect("a bell");
    assert!(post.distance(h.spawn + Harness::PEN) < 4., "{post}");
    h.pump(30);
    let h = h.come_back();
    assert_eq!(h.bell_on_disk(), Some(post));
}

/// Without any fence, an animal with a bell stays within its range, and it rings on the way.
/// One without a bell is quiet.
#[test]
fn a_bell_keeps_an_animal_near() {
    for bell in [true, false] {
        let mut h = Harness::herder("base:sheep", 10, true);
        if bell {
            h.put_on();
        }
        let post = h.animals()[0].at;
        // Somebody in creative mode on the other side of the meadow scares nobody.
        h.player(0).mode = GameMode::Creative;
        h.pose(0).posture = Posture::Standing;
        let mut farthest = 0_f64;
        // It cannot leave the range by the time that it takes from one side to the other.
        for _ in 0..1200 {
            let at = h.animals()[0].at;
            farthest = farthest.max(at.xz().distance(post.xz()));
            h.face(0, at.with_y(h.spawn.y) + DVec3::Z * 12., 0.);
            h.pump(5);
        }
        let rings = h.heard(Noise::Bell);
        if bell {
            let range = Individual::BELL_RANGE + 1.;
            assert!(farthest < range, "{farthest}");
            assert!(farthest > 4., "it hardly moved: {farthest}");
            // Five minutes, of which it stands around for the most part.
            assert!((20..200).contains(&rings), "{rings} rings");
        } else {
            assert_eq!(rings, 0);
            break;
        }
    }
}
