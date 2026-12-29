//! Oil lamps: a light that lasts, minds no rain, and wants to be filled again.
use std::time::Duration;

use bevy::prelude::*;
use voxelith_core::{BlockId, BlockPos, FireState, HeldSlot::Hotbar};
use voxelith_server::WorldClock;

use super::harness::Harness;

impl Harness {
    const LAMP: &str = "base:oil-lamp";
    const EMPTY: &str = "base:oil-lamp-out";

    /// Read how many hours of oil are left in a lamp that burns.
    fn oil(&self, pos: BlockPos) -> Option<f32> {
        match self.layer(pos).fires.get(&pos.local()) {
            Some(&FireState::Torch { hours_left }) => Some(hours_left),
            Some(other) => unreachable!("no lamp but {other:?}"),
            None => None,
        }
    }

    /// Leave this much oil in a lamp.
    fn drain(&mut self, pos: BlockPos, hours_left: f32) {
        let fire = FireState::Torch { hours_left };
        self.layer_mut(pos).fires.insert(pos.local(), fire);
    }
}

/// A lamp burns down, goes out, and burns again with oil or fat from the hand.
#[test]
fn lamps_burn_out_and_are_filled_again() {
    let mut h = Harness::yard(1);
    let pos = BlockPos(h.plot().0 - 2 * IVec3::Y);
    h.put_up(BlockPos(pos.0 + 3 * IVec3::Y), "base:planks");
    h.in_hand(0, Harness::LAMP, 1);
    h.place(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.code(pos), "oil-lamp");
    assert!(
        h.oil(pos)
            .is_some_and(|left| (191.9..=192.).contains(&left))
    );
    for fuel in ["base:oil", "base:fat"] {
        // One hour of the game takes two minutes.
        h.drain(pos, 1. / 120.);
        h.pump(Harness::ticks(Duration::from_secs(1)) + 1);
        assert_eq!((h.code(pos), h.oil(pos)), ("oil-lamp-out", None));
        // Nothing else burns in there.
        for (code, fills) in [("base:stick", false), (fuel, true)] {
            h.in_hand(0, code, 2);
            h.drill(pos);
            h.pump(1 + Harness::ticks(Duration::from_secs(1)));
            let left = h.player(0).inventory.hotbar[0].unwrap().count;
            assert_eq!(h.oil(pos).is_some(), fills, "{code}");
            assert_eq!(left, 2 - u16::from(fills), "{code}");
        }
    }
    let before = h.drops().len();
    h.break_down(pos);
    assert_eq!(h.spilled()[before..], [(Harness::LAMP, 1)]);
}

/// The rain that puts out a torch leaves the lamp beside it alone.
#[test]
fn rain_spares_lamps() {
    let (mut h, exposed, _, torch) = Harness::wet_scene(false);
    for (pos, code) in [(exposed, Harness::LAMP), (torch, "base:torch")] {
        h.put_up(pos, code);
    }
    h.pump(Harness::ticks(Duration::from_secs(2)) + 1);
    assert_eq!(h.code(torch), "torch-out");
    assert_eq!(h.code(exposed), "oil-lamp");
    assert!(h.oil(exposed).unwrap() < 192.);
}

/// Water puts a lamp out at once, and nobody can light it there.
#[test]
fn water_drowns_lamps() {
    let mut h = Harness::yard(1);
    let pos = BlockPos(h.plot().0 - 2 * IVec3::Y);
    h.stamp(pos, h.id("base:water-fresh"));
    h.in_hand(0, Harness::LAMP, 1);
    h.place(0, pos, Hotbar(0));
    h.pump(2);
    let drowned = h.holding("base:water-fresh", Some(Harness::EMPTY));
    assert_eq!((h.cell(pos), h.oil(pos)), (drowned, None));
    assert_eq!(h.player(0).inventory.hotbar[0], None);
    h.in_hand(0, "base:oil", 1);
    h.drill(pos);
    h.pump(2 + Harness::ticks(Duration::from_secs(1)));
    assert_eq!(h.cell(pos), drowned);
    assert_eq!(h.owned(0, "base:oil"), 1);
    // A torch does not go in there at all.
    h.stamp(pos, h.id("base:water-fresh"));
    h.in_hand(0, "base:torch", 1);
    h.place(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.cell(pos), h.id("base:water-fresh").into());
    assert_eq!(h.owned(0, "base:torch"), 1);
}

/// Whether somebody is there or not, the oil lasts for the same hours.
#[test]
fn lamps_burn_on_through_a_restart() {
    let mut h = Harness::yard(1);
    let [long, short] =
        [0, 1].map(|x| BlockPos(h.plot().0 + IVec3::new(x, -2, 0)));
    for pos in [long, short] {
        h.put_up(pos, Harness::LAMP);
    }
    h.drain(short, 20.);
    h.pump(5);
    let hours = |h: &Harness| {
        h.server.world().resource::<WorldClock>().time().total_hours
    };
    let (before, left) = (hours(&h), h.oil(long).unwrap());
    let restarted = h.restart();
    let mut h = restarted.reopen_at(before + 50.);
    h.pump(3);
    let passed = (hours(&h) - before) as f32;
    let now = h.oil(long).unwrap();
    assert!((left - passed - now).abs() < 0.01, "{left} {passed} {now}");
    assert_eq!((h.code(short), h.oil(short)), ("oil-lamp-out", None));
    // Without its ground it falls like a torch, and takes the clock along.
    h.set(BlockPos(long.0 - IVec3::Y), BlockId::AIR.into());
    assert_eq!((h.block(long), h.oil(long)), (BlockId::AIR, None));
    assert!(h.spilled().contains(&(Harness::LAMP, 1)));
}
