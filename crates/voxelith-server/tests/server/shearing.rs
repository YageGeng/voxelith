//! Shear sheep, look at them afterwards, and come back when the wool has grown.
use std::num::NonZeroU16;

use bevy::prelude::*;
use voxelith_core::{DamageCause, GameMode, HeldSlot::Hotbar, Traits};
use voxelith_protocol::{AnimalCare, Hold, HoldUse, Noise, WorkStopped};

use super::harness::{Harness, NOON};

impl Harness {
    const SHEARS: &str = "base:copper-shears";
    /// Ticks until the wool is off, with some for the way of the messages.
    const SHEARING: usize = 64;

    /// Stand beside one average animal of a generation, which people keep or not, with
    /// shears.
    fn shearer(code: &str, generation: u16, kept: bool) -> Self {
        Self::shearer_at(NOON, code, generation, kept)
    }

    /// Do the same at some hour.
    fn shearer_at(hour: f64, code: &str, generation: u16, kept: bool) -> Self {
        let traits = Traits::builder()
            .output(0.5)
            .growth(0.5)
            .temper(0.5)
            .hardiness(0.5)
            .resistance(0.5)
            .build();
        let mut h = Self::beside(hour, (code, kept), |own| {
            (own.generation, own.traits) = (generation, traits);
        });
        h.in_hand(0, Self::SHEARS, 1);
        h
    }

    /// Hold the button with the shears on the only animal until the wool is off or not.
    fn shear(&mut self) {
        self.hold_at(0, Self::SHEARING, 1.5, 0.5);
    }

    /// Tell whether everybody sees the only animal without its wool, and how it fares.
    fn shorn(&self) -> (bool, AnimalCare) {
        let cares = self.cares();
        let (look, ..) = cares.first().expect("one animal");
        (look.shorn, self.care())
    }
}

/// Only a sheep that belongs to somebody gives wool, and only once until it has grown back.
#[test]
fn only_owned_sheep_give_wool() {
    for (code, generation, kept, gives) in [
        ("base:sheep", 3, true, true),
        // Caught in the wild, and not on a rope.
        ("base:sheep", 0, true, false),
        ("base:sheep", 0, false, false),
        ("base:goat", 10, true, false),
    ] {
        let context = format!("{code} {generation} {kept}");
        let mut h = Harness::shearer(code, generation, kept);
        assert!(!h.shorn().0, "{context}");
        assert_eq!(h.shorn().1.shear, gives, "{context}");
        let uses = h.uses(0).expect("shears");
        h.shear();
        let wool = u16::from(gives) * 3;
        assert_eq!(h.owned(0, "base:wool"), wool, "{context}");
        assert_eq!(h.shorn().0, gives, "{context}");
        assert_eq!(h.uses(0), Some(uses - u16::from(gives)), "{context}");
        assert_eq!(h.heard(Noise::Shearing), usize::from(gives), "{context}");
        // There is nothing left to take, whatever the client claims.
        h.shear();
        assert_eq!(h.owned(0, "base:wool"), wool, "{context}");
        assert_eq!(h.uses(0), Some(uses - u16::from(gives)), "{context}");
    }
}

/// The wool is back after nine days, also if nobody was there and the server slept.
#[test]
fn wool_comes_back_after_nine_days() {
    let mut h = Harness::shearer("base:sheep", 10, true);
    h.fence_in(
        4,
        &[
            (IVec3::new(2, 0, 2), "base:trough-hay-8"),
            (IVec3::new(-2, 0, 2), "base:water-trough-4"),
        ],
    );
    h.shear();
    let (shorn, care) = h.shorn();
    assert!(shorn && !care.shear);
    assert_eq!(care.bald_days, NonZeroU16::new(9));
    let start = h.hours();
    // Nobody has brought any food for the shepherd.
    h.player(0).mode = GameMode::Creative;
    h.wait_hours(49.);
    assert_eq!(h.shorn().1.bald_days, NonZeroU16::new(7));
    for (hours, shorn) in [(9. * 24. - 2., true), (9. * 24. + 2., false)] {
        h = h.come_back().reopen_at(start + hours);
        h.pump_until(|h| h.animals().len() == 1, 200);
        h.pump(45);
        assert_eq!(h.shorn().0, shorn, "after {hours} hours");
    }
    h.player(0).mode = GameMode::Survival;
    h.in_hand(0, Harness::SHEARS, 1);
    h.pump(5);
    let before = h.owned(0, "base:wool");
    // It may stand behind a trough for a while.
    for _ in 0..6 {
        if !h.shorn().0 {
            h.shear();
        }
    }
    assert_eq!(h.owned(0, "base:wool"), before + 3);
}

/// Wool that finds no room in the bags lies at the feet, unless the shears break on it and make
/// some.
#[test]
fn full_bags_lose_no_wool() {
    for uses in [2, 1] {
        let mut h = Harness::shearer("base:sheep", 10, true);
        let stone = h.stack("base:cobblestone", 64);
        let mut bags = h.player(0);
        bags.inventory.backpack.fill(Some(stone));
        bags.inventory.hotbar[1..].fill(Some(stone));
        bags.inventory.offhand = Some(stone);
        if let Some(shears) = &mut bags.inventory.hotbar[0] {
            shears.durability = Some(uses);
        }
        h.shear();
        if uses == 1 {
            assert_eq!(h.owned(0, Harness::SHEARS), 0);
            assert_eq!(h.owned(0, "base:wool"), 3);
            assert!(h.spilled().is_empty());
        } else {
            assert_eq!(h.uses(0), Some(1));
            assert_eq!(h.owned(0, "base:wool"), 0);
            assert_eq!(h.spilled(), [("base:wool", 3)]);
        }
    }
}

/// Holding on before the wool is long enough saves no time, and neither does a rope that is
/// gone at the end.
#[test]
fn nobody_shears_ahead() {
    let mut h = Harness::shearer("base:sheep", 10, true);
    h.shear();
    let wool = h.owned(0, "base:wool");
    h.player(0).mode = GameMode::Creative;
    // It is a day short, so nothing is left of a hold that began now.
    h.wait_hours(8. * 24.);
    h.player(0).mode = GameMode::Survival;
    assert!(!h.shorn().1.shear);
    let slot = Hotbar(0);
    h.send(
        0,
        HoldUse::Start(Hold {
            slot,
            target: None,
            press: 1,
        }),
    );
    h.follow(0, Harness::SHEARING * 2, 1.5, 0.5);
    assert_eq!(h.owned(0, "base:wool"), wool);
    assert!(!h.received::<WorkStopped>(0).is_empty());
    // A sheep that gets out of sight here can still be in sight there.
    let mut h = Harness::shearer("base:sheep", 10, true);
    h.send(
        0,
        HoldUse::Start(Hold {
            slot,
            target: None,
            press: 1,
        }),
    );
    h.follow(0, 20, 1.5, 0.5);
    assert!(h.received::<WorkStopped>(0).is_empty());
    let spawn = h.spawn;
    h.face(0, spawn, std::f32::consts::PI);
    h.pump(5);
    assert_eq!(h.received::<WorkStopped>(0).len(), 1);
    // The rope goes away right before the end.
    let mut h = Harness::shearer("base:sheep", 0, true);
    h.lead();
    h.send(
        0,
        HoldUse::Start(Hold {
            slot,
            target: None,
            press: 1,
        }),
    );
    h.follow(0, 40, 1.5, 0.5);
    h.player(0).inventory.offhand = None;
    h.follow(0, 40, 1.5, 0.5);
    assert_eq!(h.owned(0, "base:wool"), 0);
    assert!(!h.shorn().0 && h.hits(DamageCause::Kick) == 0);
}

/// A sheep from the wild has to be on a rope, and kicks whoever shears it now and then. No
/// wool is lost to a kick.
#[test]
fn wild_sheep_kick() {
    let (mut kicks, mut fleeces) = (0, 0);
    // The same world in the same minute always decides the same, so begin a little later each
    // time until both have happened.
    for minutes in 2..30 {
        if kicks > 0 && fleeces > 0 {
            break;
        }
        let hour = NOON + f64::from(minutes) / 60.;
        let mut h = Harness::shearer_at(hour, "base:sheep", 0, true);
        h.lead();
        let (_, care) = h.shorn();
        assert!(care.led && care.shear, "{care:?}");
        h.shear();
        let kicked = h.hits(DamageCause::Kick);
        let wool = h.owned(0, "base:wool");
        assert_eq!(kicked + usize::from(wool > 0), 1, "{wool}");
        assert_eq!(h.shorn().0, wool > 0);
        // Nothing else tells the client that the work is over.
        assert_eq!(h.received::<WorkStopped>(0).len(), kicked);
        kicks += kicked;
        fleeces += usize::from(wool > 0);
    }
    assert!(kicks > 0 && fleeces > 0, "{kicks} {fleeces}");
}
