//! Raw pottery in its pit: covering it, lighting it, waiting for it and tearing it down.
use std::time::Duration;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, DamageCause, FireState, GameMode,
    HeldSlot::{Hotbar, Offhand},
    ItemStack,
};
use voxelith_protocol::{
    BlockChanged, FirePit, InventorySnapshot, MiningTarget,
};
use voxelith_server::WorldClock;

use super::harness::Harness;

impl Harness {
    const PIT: [IVec3; 5] =
        [IVec3::NEG_Y, IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];

    /// The hand and the block of every step, from the raw piece to the fire.
    const STEPS: [(&str, u16, &str); 4] = [
        ("base:dry-grass", 8, "base:kiln-grass"),
        ("base:stick", 8, "base:kiln-sticks"),
        ("base:log-birch", 4, "base:kiln-logs"),
        ("base:torch", 1, "base:kiln-lit"),
    ];

    /// Put a raw piece into a pit of stone, with a roof high above against the rain.
    pub(super) fn dig_in(&mut self, pos: BlockPos, raw: &str) {
        let granite = self.id("base:granite");
        for side in Self::PIT {
            self.stamp(BlockPos(pos.0 + side), granite);
        }
        self.stamp(BlockPos(pos.0 + 3 * IVec3::Y), granite);
        self.stamp(BlockPos(pos.0 + IVec3::Y), BlockId::AIR);
        self.stamp(pos, self.id(raw));
    }

    /// Let everybody in and prepare one pit within their reach.
    fn kiln_scene(players: usize, raw: &str) -> (Self, BlockPos) {
        let mut h = Self::playing(players);
        let pos = h.plot();
        h.dig_in(pos, raw);
        (h, pos)
    }

    /// Click on a cell with the first slot of the hotbar and wait for the answer.
    fn click(&mut self, pos: BlockPos) {
        self.interact(0, pos, Hotbar(0));
        self.pump(2);
    }

    /// Do the given steps in a row, each with one more in the hand than it takes.
    fn stoke(&mut self, pos: BlockPos, steps: std::ops::Range<usize>) {
        for (code, count, _) in Self::STEPS.get(steps).expect("known steps") {
            self.in_hand(0, code, *count + 1);
            self.click(pos);
        }
        self.player(0).inventory.hotbar[0] = None;
    }

    /// Read the time that a finished kiln needs, and the logs that it still contains.
    pub(super) fn kiln(&self, pos: BlockPos) -> (f32, Option<ItemStack>) {
        let fire = self.layer(pos).fires.get(&pos.local());
        let Some(&FireState::Kiln { hours_left, logs }) = fire else {
            unreachable!("no kiln but {fire:?} at {pos:?}")
        };
        (hours_left, logs)
    }

    /// Shorten the time that is left, because eight hours take sixteen minutes.
    pub(super) fn hurry(&mut self, pos: BlockPos, hours_left: f32) {
        let fire = FireState::Kiln {
            hours_left,
            logs: None,
        };
        self.layer_mut(pos).fires.insert(pos.local(), fire);
    }

    /// Read what the first client knows about the clocks of pits and kilns.
    fn clocks(&mut self) -> Vec<FirePit> {
        let world = self.clients.first_mut().expect("client").world_mut();
        world.query::<&FirePit>().iter(world).copied().collect()
    }
}

/// Grass, sticks, logs and a fire of eight hours make pottery out of a raw piece.
#[test]
fn a_raw_piece_becomes_pottery() {
    for piece in ["base:storage-vessel", "base:flowerpot"] {
        let raw = format!("{piece}-raw");
        let (mut h, pos) = Harness::kiln_scene(1, &raw);
        for (code, count, stage) in Harness::STEPS {
            // One more than needed stays in the hand, and the torch does not wear out.
            h.in_hand(0, code, count + 1);
            h.click(pos);
            let cell = h.holding(stage, Some(&raw));
            assert_eq!(h.cell(pos), cell);
            let left = if code == "base:torch" { 2 } else { 1 };
            assert_eq!(h.owned(0, code), left, "{code}");
            // The client learns what is left, which the torch does not change.
            if code != "base:torch" {
                let hand = h.player(0).inventory.hotbar[0];
                let snapshot = h.received::<InventorySnapshot>(0).last();
                assert_eq!(snapshot.unwrap().inventory.hotbar[0], hand);
            }
            let edits = h.received::<BlockChanged>(0);
            assert_eq!(edits.last(), Some(&BlockChanged { pos, cell }));
        }
        assert!(h.layer(pos).dirty);
        let (hours, logs) = h.kiln(pos);
        assert!(hours > 7.99 && logs.is_none(), "{hours}");
        let shown = FirePit {
            pos,
            fuel_minutes: 480,
            rack: None,
        };
        assert_eq!(h.clocks(), [shown]);
        // A twentieth of an hour burns for six seconds.
        h.hurry(pos, 0.05);
        h.pump(Harness::ticks(Duration::from_secs(5)));
        assert_eq!(h.block(pos), h.id("base:kiln-lit"));
        assert_eq!(h.clocks()[0].fuel_minutes, 1);
        h.pump(Harness::ticks(Duration::from_secs(1)) + 1);
        let cell = h.id(piece).into();
        assert_eq!(h.cell(pos), cell);
        let edits = h.received::<BlockChanged>(0);
        assert_eq!(edits.last(), Some(&BlockChanged { pos, cell }));
        assert!(!h.layer(pos).fires.contains_key(&pos.local()));
        assert_eq!(h.clocks(), []);
        assert!(h.drops().is_empty());
    }
}

/// Too little, the wrong material and the wrong order leave both the kiln and the hand.
#[test]
fn a_kiln_takes_only_what_comes_next() {
    let raw = "base:storage-vessel-raw";
    let (mut h, pos) = Harness::kiln_scene(1, raw);
    let grass = ("base:dry-grass", 8);
    let sticks = ("base:stick", 8);
    let logs = ("base:log-oak", 4);
    let torch = ("base:torch", 1);
    let drill = ("base:bow-drill", 1);
    for (step, refused) in [
        [("base:dry-grass", 7), sticks, logs, torch, drill],
        [("base:stick", 7), grass, logs, torch, drill],
        [("base:log-oak", 3), grass, ("base:planks", 4), torch, drill],
        [("base:torch-out", 1), grass, sticks, logs, drill],
        [torch, grass, sticks, logs, drill],
    ]
    .into_iter()
    .enumerate()
    {
        let cell = h.cell(pos);
        for (code, count) in refused {
            h.in_hand(0, code, count);
            let snapshots = h.received::<InventorySnapshot>(0).len();
            h.click(pos);
            assert_eq!(h.cell(pos), cell, "{count} {code} at step {step}");
            assert_eq!(h.owned(0, code), count);
            assert_eq!(h.received::<InventorySnapshot>(0).len(), snapshots);
        }
        h.player(0).inventory.hotbar[0] = None;
        h.click(pos);
        assert_eq!(h.cell(pos), cell, "empty hand at step {step}");
        if step < Harness::STEPS.len() {
            h.stoke(pos, step..step + 1);
        }
    }
    assert_eq!(h.cell(pos), h.holding("base:kiln-lit", Some(raw)));
    assert!(h.drops().is_empty());
}

/// Every material and the torch work out of the off-hand, which pays for them.
#[test]
fn the_offhand_covers_and_lights_a_kiln() {
    let raw = "base:flowerpot-raw";
    let (mut h, pos) = Harness::kiln_scene(1, raw);
    let axe = h.in_hand(0, "base:stone-axe", 1);
    for (code, count, stage) in Harness::STEPS {
        let stack = h.stack(code, count);
        h.player(0).inventory.offhand = Some(stack);
        h.interact(0, pos, Offhand);
        h.pump(2);
        assert_eq!(h.cell(pos), h.holding(stage, Some(raw)));
        let left = (code == "base:torch").then_some(stack);
        assert_eq!(h.player(0).inventory.offhand, left, "{code}");
    }
    assert_eq!(h.player(0).inventory.hotbar[0], Some(axe));
}

/// The first cover needs five firm sides, also where the pit reaches into other chunks.
#[test]
fn raw_pieces_burn_only_in_a_pit() {
    let mut h = Harness::playing(1);
    let raw = "base:storage-vessel-raw";
    let corner = h.plot().chunk().origin().0;
    let far = corner + IVec3::splat(CHUNK_SIZE - 1);
    for (pos, inside) in [(h.plot().0, -2), (corner, 2), (far, -2)]
        .map(|(p, x)| (BlockPos(p), x))
    {
        h.move_player(
            pos.0.as_dvec3() + DVec3::new(f64::from(inside), 1., 0.5),
        );
        h.dig_in(pos, raw);
        h.in_hand(0, "base:dry-grass", 8);
        for side in Harness::PIT {
            let side = BlockPos(pos.0 + side);
            let granite = h.block(side);
            for open in ["core:air", "base:chest", "base:slab-planks"] {
                h.stamp(side, h.id(open));
                h.click(pos);
                assert_eq!(h.block(pos), h.id(raw), "{open} at {side:?}");
            }
            h.stamp(side, granite);
        }
        h.click(pos);
        assert_eq!(h.cell(pos), h.holding("base:kiln-grass", Some(raw)));
        // Nobody looks at the walls again, however the work goes on.
        h.stamp(BlockPos(pos.0 + IVec3::X), BlockId::AIR);
        h.stoke(pos, 1..4);
        assert_eq!(h.cell(pos), h.holding("base:kiln-lit", Some(raw)));
    }
}

/// Creative players need a full step in the hand, but keep it and get nothing back.
#[test]
fn creative_players_fire_for_nothing() {
    let raw = "base:storage-vessel-raw";
    let (mut h, pos) = Harness::kiln_scene(1, raw);
    h.player(0).mode = GameMode::Creative;
    for steps in 1..=4 {
        for (code, count, stage) in Harness::STEPS.into_iter().take(steps) {
            h.in_hand(0, code, count);
            h.click(pos);
            assert_eq!(h.cell(pos), h.holding(stage, Some(raw)));
            assert_eq!(h.owned(0, code), count);
        }
        h.send(0, MiningTarget(Some(pos)));
        h.pump(3);
        assert_eq!(h.cell(pos), h.id(raw).into());
        h.send(0, MiningTarget(None));
    }
    assert!(h.drops().is_empty());
}

/// Two clicks in the same tick pay for one step only.
#[test]
fn two_players_never_pay_twice() {
    let raw = "base:storage-vessel-raw";
    let (mut h, pos) = Harness::kiln_scene(2, raw);
    for (code, count, stage) in Harness::STEPS {
        for player in 0..2 {
            h.in_hand(player, code, count);
            h.interact(player, pos, Hotbar(0));
        }
        h.pump(2);
        assert_eq!(h.cell(pos), h.holding(stage, Some(raw)));
        let mut owned = [0, 1].map(|player| h.owned(player, code));
        owned.sort_unstable();
        let paid = if code == "base:torch" { count } else { 0 };
        assert_eq!(owned, [paid, count], "{code}");
    }
}

/// Rubbing takes three seconds and one use, and it stops as soon as anything changes.
#[test]
fn a_drill_lights_only_a_finished_kiln() {
    let raw = "base:storage-vessel-raw";
    let hold = 1 + Harness::ticks(FireState::IGNITE_DURATION);
    let (mut h, pos) = Harness::kiln_scene(1, raw);
    for step in 0..3 {
        let cell = h.cell(pos);
        let drill = h.in_hand(0, "base:bow-drill", 1);
        h.drill(pos);
        h.pump(hold);
        assert_eq!(h.cell(pos), cell, "step {step}");
        assert_eq!(h.player(0).inventory.hotbar[0], Some(drill));
        h.stoke(pos, step..step + 1);
    }
    let ready = h.cell(pos);
    for cause in ["slot", "reach", "mined", "none"] {
        let drill = h.in_hand(0, "base:bow-drill", 1);
        h.drill(pos);
        h.pump(hold - 2);
        assert_eq!(h.cell(pos), ready, "{cause}");
        match cause {
            "slot" => h.player(0).inventory.selected = 1,
            "reach" => h.move_player(h.spawn + 12. * DVec3::X),
            "mined" => h.set(pos, h.id(raw).into()),
            _ => {},
        }
        h.pump(3);
        let mut player = h.player(0);
        let used = player.inventory.hotbar[0].replace(drill).unwrap();
        player.inventory.selected = 0;
        h.move_player(h.spawn);
        h.pump(hold);
        if cause == "none" {
            assert_eq!(used.durability, Some(9));
            assert_eq!(h.block(pos), h.id("base:kiln-lit"));
            // The new drill in the hand cannot light it once more.
            assert_eq!(h.player(0).inventory.hotbar[0], Some(drill));
        } else {
            assert_eq!(used.durability, Some(10), "{cause}");
            assert_ne!(h.block(pos), h.id("base:kiln-lit"), "{cause}");
            h.set(pos, ready);
        }
    }
}

/// Until the first fire everything comes back, and the raw piece stays in the pit.
#[test]
fn unlit_kilns_return_their_materials() {
    let raw = "base:storage-vessel-raw";
    let materials: Vec<_> = Harness::STEPS[..3]
        .iter()
        .map(|&(code, count, _)| (code, count))
        .collect();
    for ground in [false, true] {
        for steps in 1..=5 {
            let (mut h, pos) = Harness::kiln_scene(1, raw);
            h.stoke(pos, 0..steps.min(4));
            if steps == 5 {
                // Rain has put it out, but the materials are gone.
                h.set(pos, h.holding("base:kiln-logs", Some(raw)));
                assert_eq!(h.kiln(pos).1, None);
            }
            let mut expected = if steps < 4 {
                materials[..steps].to_vec()
            } else {
                Vec::new()
            };
            let target = if ground {
                // The creative player only digs the ground away.
                h.player(0).mode = GameMode::Creative;
                expected.insert(0, (raw, 1));
                BlockPos(pos.0 - IVec3::Y)
            } else {
                pos
            };
            h.send(0, MiningTarget(Some(target)));
            h.pump(if ground { 2 } else { 13 });
            assert_eq!(h.spilled(), expected, "{steps} steps, {ground}");
            let left = if ground { BlockId::AIR } else { h.id(raw) };
            assert_eq!(h.cell(pos), left.into());
            assert!(!h.layer(pos).fires.contains_key(&pos.local()));
            assert_eq!(h.clocks(), []);
            if !ground {
                // The next kiln around the same piece starts from the beginning.
                h.stoke(pos, 0..4);
                assert!(h.kiln(pos).0 > 7.99);
            }
        }
    }
}

/// Rain keeps the time that has burnt. A roof and snow keep the fire.
#[test]
fn only_rain_on_an_open_kiln_puts_it_out() {
    for snow in [false, true] {
        let (mut h, exposed, sheltered, _) = Harness::wet_scene(snow);
        let raw = "base:storage-vessel-raw";
        let [ready, lit] = ["base:kiln-logs", "base:kiln-lit"]
            .map(|code| h.holding(code, Some(raw)));
        // The weather changes once a minute, which takes two seconds.
        let minute = Harness::ticks(Duration::from_secs(2)) + 1;
        for pos in [exposed, sheltered] {
            h.set(pos, lit);
            h.hurry(pos, 5.);
        }
        h.pump(minute);
        assert_eq!(h.cell(exposed), if snow { lit } else { ready });
        assert_eq!(h.cell(sheltered), lit);
        let burnt = 5. - h.kiln(sheltered).0;
        assert!(burnt > 0.01 && burnt < 0.02, "{burnt}");
        if snow {
            continue;
        }
        let (left, logs) = h.kiln(exposed);
        assert!(left > 4.98 && left <= 5. && logs.is_none(), "{left}");
        h.pump(minute);
        assert_eq!(h.kiln(exposed).0.to_bits(), left.to_bits());
        // The next torch goes on where the rain has stopped it.
        h.in_hand(0, "base:torch", 1);
        h.click(exposed);
        assert_eq!(h.cell(exposed), lit);
        let now = h.kiln(exposed).0;
        assert!(now <= left && now > left - 0.01, "{now} of {left}");
    }
}

/// Feet on the glowing logs burn, feet on the rim of the pit or on a cold kiln do not.
#[test]
fn only_a_burning_kiln_hurts() {
    let rim = DVec3::new(1.25, 1., 0.5);
    let top = DVec3::new(0.5, 15. / 16., 0.5);
    for (steps, feet, burns) in
        [(4, top, true), (4, rim, false), (3, top, false)]
    {
        let (mut h, pos) = Harness::kiln_scene(1, "base:storage-vessel-raw");
        h.stoke(pos, 0..steps);
        h.move_player(pos.0.as_dvec3() + feet);
        h.survival().vitals.satiety = 100.;
        h.survival().vitals.health = 2.;
        h.pump(25);
        let dead = h.survival().vitals.dead;
        assert_eq!(dead, burns.then_some(DamageCause::Fire), "{feet}");
    }
}

/// Whoever stands on the piece is in the way, because the cover would hold their feet.
#[test]
fn nobody_gets_stuck_in_a_kiln() {
    let raw = "base:flowerpot-raw";
    let (mut h, pos) = Harness::kiln_scene(1, raw);
    let block = h.content.blocks.def(h.id(raw)).unwrap();
    let height = block.shape.collision_boxes().next().unwrap().max[1];
    let top = DVec3::new(0.5, f64::from(height) / 16., 0.5);
    h.move_player(pos.0.as_dvec3() + top);
    h.in_hand(0, "base:dry-grass", 8);
    h.click(pos);
    assert_eq!(h.cell(pos), h.id(raw).into());
    assert_eq!(h.owned(0, "base:dry-grass"), 8);
    h.move_player(h.spawn);
    h.click(pos);
    assert_eq!(h.cell(pos), h.holding("base:kiln-grass", Some(raw)));
    assert_eq!(h.owned(0, "base:dry-grass"), 0);
}

/// Kilns come back from a restart as they were, and go on burning while nobody is near.
#[test]
fn kilns_outlast_restarts_and_absence() {
    let raw = "base:storage-vessel-raw";
    let hour = |h: &Harness| {
        h.server.world().resource::<WorldClock>().time().total_hours
    };
    for steps in [1, 3, 4] {
        let mut h = Harness::playing(1);
        let pos = Harness::target(h.spawn);
        h.dig_in(pos, raw);
        h.stoke(pos, 0..steps);
        let cell = h.cell(pos);
        let before = h.layer(pos).fires.get(&pos.local()).copied();
        let mut h = h.restart();
        assert_eq!(h.cell(pos), cell);
        let after = h.layer(pos).fires.get(&pos.local()).copied();
        if steps < 4 {
            assert_eq!(after, before);
            continue;
        }
        let (start, (left, _)) = (hour(&h), h.kiln(pos));
        h.round_trip();
        let gone = (hour(&h) - start) as f32;
        assert!((h.kiln(pos).0 - (left - gone)).abs() < 1e-3);
        assert_eq!(h.clocks().len(), 1);
        // The rest of the time runs out while the chunk is not even loaded.
        h.hurry(pos, 1e-4);
        h.round_trip();
        assert_eq!(h.cell(pos), h.id("base:storage-vessel").into());
        assert_eq!(h.clocks(), []);
    }
}
