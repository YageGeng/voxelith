//! Till with a copper hoe, reap with a sickle and fight with a sword.
use std::time::Duration;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, Facing, Feat, GameMode, HeldSlot::Hotbar, ItemStack,
    Vitals,
};
use voxelith_protocol::{MiningTarget, PlayerName, Stab};
use voxelith_server::PlayerVitals;

use super::harness::{Harness, NOON};

impl Harness {
    /// Stand on a meadow with a new tool in the hand, and name the ground two blocks ahead.
    fn farmer(tool: &str) -> (Self, BlockPos) {
        let mut h = Self::meadow(NOON, 1, &[]);
        h.player(0).mode = GameMode::Survival;
        h.in_hand(0, tool, 1);
        let ground = BlockPos::from(h.spawn - DVec3::Y);
        (h, BlockPos(ground.0 - IVec3::Z * 2))
    }

    /// List the cells of a square around one, by rows.
    fn square(center: BlockPos) -> [BlockPos; 9] {
        std::array::from_fn(|i| {
            let i = i as i32;
            BlockPos(center.0 + IVec3::new(i % 3 - 1, 0, i / 3 - 1))
        })
    }

    /// Put a crop with its field into each of some cells.
    fn grow(&mut self, cells: &[BlockPos], crop: &str) {
        for &at in cells {
            let soil = BlockPos(at.0 - IVec3::Y);
            self.put_up(soil, "base:farmland-medium");
            let crop = self.id(crop);
            self.stamp(at, crop);
        }
    }

    /// Put both halves of a plant into two cells at once.
    fn set_double(&mut self, at: BlockPos, plant: &str) {
        for (up, half) in [(0, "lower"), (1, "upper")] {
            let half = self.id(&format!("{plant}-{half}"));
            self.stamp(BlockPos(at.0 + IVec3::Y * up), half);
        }
    }

    /// Add up everything that has fallen out so far, by its code.
    fn heap(&self) -> std::collections::BTreeMap<String, u32> {
        let mut heap = std::collections::BTreeMap::new();
        for (code, count) in self.spilled() {
            *heap.entry(code.to_owned()).or_default() += u32::from(count);
        }
        heap
    }

    /// Reach the vitals of a player by its number.
    fn vitals(&mut self, player: usize) -> &mut Vitals {
        let name = format!("Player{player}");
        let world = self.server.world_mut();
        let mut players = world.query::<(&PlayerName, &mut PlayerVitals)>();
        let mut found = players.iter_mut(world);
        let (_, state) = found.find(|(it, _)| it.0 == name).expect("player");
        &mut state.into_inner().vitals
    }
}

/// One click tills a row across the view, and every block of it costs one use. A stone hoe
/// still does one at a time.
#[test]
fn a_copper_hoe_tills_a_row() {
    for (tool, facing, wide) in [
        ("base:copper-hoe", Facing::North, true),
        ("base:copper-hoe", Facing::East, true),
        ("base:stone-hoe", Facing::North, false),
    ] {
        let (mut h, _) = Harness::farmer(tool);
        let spawn = h.spawn;
        let yaw = -f32::from(facing as u8) * std::f32::consts::FRAC_PI_2;
        h.face(0, spawn, yaw);
        let ground = BlockPos::from(spawn - DVec3::Y);
        let ahead = voxelith_core::Face::from(facing).normal();
        let middle = BlockPos(ground.0 + ahead * 2);
        let across = IVec3::new(ahead.z, 0, ahead.x);
        let before = h.uses(0).unwrap();
        h.interact(0, middle, Hotbar(0));
        h.pump(2);
        let row = [-2, -1, 0, 1, 2].map(|step| {
            h.code(BlockPos(middle.0 + across * step))
                .starts_with("farmland")
        });
        assert_eq!(row, [false, wide, true, wide, false], "{tool} {facing:?}");
        let used = if wide { 3 } else { 1 };
        assert_eq!(h.uses(0), Some(before - used));
        // Each of them has a record like any other field.
        let fields = [-1, 0, 1].map(|step| {
            let at = BlockPos(middle.0 + across * step);
            h.layer(at).farms.contains_key(&at.local())
        });
        assert_eq!(fields, [wide, true, wide]);
    }
}

/// Whatever cannot be tilled is left out for free, and so is the ground below a wall. A hoe
/// that breaks stops there.
#[test]
fn a_row_skips_what_it_cannot_till() {
    let (mut h, middle) = Harness::farmer("base:copper-hoe");
    let [left, right] = [-1, 1].map(|x| BlockPos(middle.0 + IVec3::X * x));
    let full = h.uses(0).unwrap();
    h.put_up(left, "base:granite");
    h.put_up(BlockPos(right.0 + IVec3::Y), "base:planks");
    h.interact(0, middle, Hotbar(0));
    h.pump(2);
    assert_eq!(h.code(left), "granite");
    assert!(h.code(right).starts_with("soil"), "{}", h.code(right));
    assert_eq!(h.uses(0), Some(full - 1));
    // Without soil in the middle there is no click at all.
    let row = BlockPos(middle.0 - IVec3::Z);
    h.put_up(row, "base:granite");
    h.interact(0, row, Hotbar(0));
    h.pump(2);
    assert_eq!(h.uses(0), Some(full - 1));
    let row = BlockPos(middle.0 + IVec3::X * 4);
    h.player(0).inventory.hotbar[0].as_mut().unwrap().durability = Some(2);
    h.interact(0, row, Hotbar(0));
    h.pump(2);
    let tilled = [-1, 0, 1].map(|x| {
        let at = BlockPos(row.0 + IVec3::X * x);
        h.code(at).starts_with("farmland")
    });
    assert_eq!(tilled.iter().filter(|it| **it).count(), 2, "{tilled:?}");
    assert!(tilled[1]);
    assert_eq!(h.player(0).inventory.hotbar[0], None);
}

/// A sickle takes all ripe crops around the one in sight, and nothing that still grows.
/// Both buttons do so, and every plant costs one use.
#[test]
fn a_sickle_reaps_what_is_ripe() {
    for button in ["use", "attack"] {
        let (mut h, ground) = Harness::farmer("base:copper-sickle");
        let middle = BlockPos(ground.0 + IVec3::Y);
        let cells = Harness::square(middle);
        h.grow(&cells, "base:crop-carrot-6");
        let young = h.id("base:crop-carrot-3");
        h.stamp(cells[0], young);
        h.stamp(cells[5], BlockId::AIR);
        // Another kind is welcome, but not what stands farther away.
        let grain = h.id("base:crop-grain-6");
        h.stamp(cells[7], grain);
        let outside = BlockPos(middle.0 + IVec3::X * 2);
        h.grow(&[outside], "base:crop-carrot-6");
        let full = h.uses(0).unwrap();
        if button == "use" {
            h.interact(0, middle, Hotbar(0));
        } else {
            h.send(0, MiningTarget::from(Some(middle)));
        }
        h.pump(3);
        let left = cells.map(|at| h.block(at));
        let expected: [_; 9] =
            std::array::from_fn(|i| if i == 0 { young } else { BlockId::AIR });
        assert_eq!(left, expected, "{button}");
        assert_eq!(h.code(outside), "crop-carrot-6");
        assert_eq!(h.uses(0), Some(full - 7), "{button}");
        assert!(h.deeds().feats.contains(&Feat::Harvest));
        // The fields stay for the next seeds.
        let soil = BlockPos(cells[1].0 - IVec3::Y);
        assert_eq!(h.code(soil), "farmland-medium");
    }
}

/// On the average the harvest is the same as plant by plant with bare hands.
#[test]
fn a_sickle_yields_as_much_as_bare_hands() {
    const ROUNDS: usize = 60;
    let harvest = |tool: Option<&str>| {
        let (mut h, ground) = Harness::farmer("base:copper-sickle");
        let middle = BlockPos(ground.0 + IVec3::Y);
        let cells = Harness::square(middle);
        for _ in 0..ROUNDS {
            h.clear_ground();
            match tool {
                Some(tool) => {
                    h.in_hand(0, tool, 1);
                },
                None => h.player(0).inventory = default(),
            }
            h.grow(&cells, "base:crop-grain-6");
            let clicks = if tool.is_some() {
                &cells[4..5]
            } else {
                &cells[..]
            };
            for &at in clicks {
                h.interact(0, at, Hotbar(0));
            }
            h.pump(2);
            assert_eq!(cells.map(|at| h.block(at)), [BlockId::AIR; 9]);
        }
        h.heap()
    };
    let [hands, sickle] = [None, Some("base:copper-sickle")].map(harvest);
    let plants = (9 * ROUNDS) as f64;
    // Ears and seeds of one plant, see the table of the crop.
    for (code, mean) in [("base:grain-ears", 3.), ("base:grain-seeds", 1.35)] {
        for heap in [&hands, &sickle] {
            let found = f64::from(heap[code]) / plants;
            assert!((found - mean).abs() < 0.15, "{code}: {found}");
        }
    }
    assert!(hands.keys().eq(sickle.keys()), "{hands:?} {sickle:?}");
}

/// Grass falls in a square as well, and gives what a knife gets out of it. The stubs of
/// reeds stay.
#[test]
fn a_sickle_cuts_grass_like_a_knife() {
    let (mut h, ground) = Harness::farmer("base:copper-sickle");
    let middle = BlockPos(ground.0 + IVec3::Y);
    let cells = Harness::square(middle);
    for at in cells {
        h.put_up(at, "base:grass-tall");
    }
    let flower = h.id("base:flower-poppy");
    h.stamp(cells[8], flower);
    h.set_double(cells[0], "base:grass-double");
    let full = h.uses(0).unwrap();
    h.send(0, MiningTarget::from(Some(middle)));
    h.pump(3);
    assert_eq!(h.block(cells[8]), flower);
    assert!(cells[..8].iter().all(|&at| h.block(at) == BlockId::AIR));
    let top = BlockPos(cells[0].0 + IVec3::Y);
    assert_eq!(h.block(top), BlockId::AIR);
    assert_eq!(h.heap(), [("base:dry-grass".to_owned(), 7 + 2)].into());
    assert_eq!(h.uses(0), Some(full - 8));
    // The upper half of a plant leads to its lower one.
    h.clear_ground();
    h.set_double(middle, "base:reed");
    h.set_double(cells[3], "base:reed");
    h.send(0, MiningTarget::from(Some(BlockPos(middle.0 + IVec3::Y))));
    h.pump(3);
    for at in [middle, cells[3]] {
        assert_eq!(h.code(at), "reed-cut");
        assert_eq!(h.block(BlockPos(at.0 + IVec3::Y)), BlockId::AIR);
    }
    assert_eq!(h.uses(0), Some(full - 10));
    // With one use left it cuts one plant, and the one in sight comes first.
    for at in cells {
        h.put_up(at, "base:grass-tall");
    }
    h.player(0).inventory.hotbar[0].as_mut().unwrap().durability = Some(1);
    h.send(0, MiningTarget::from(Some(middle)));
    h.pump(3);
    assert_eq!(h.block(middle), BlockId::AIR);
    let left = cells.iter().filter(|&&at| h.code(at) == "grass-tall");
    assert_eq!(left.count(), 8);
    assert_eq!(h.player(0).inventory.hotbar[0], None);
}

/// An animal has no moment of grace after a blow, so only the pause of the sword protects it
/// from a client that asks all the time.
#[test]
fn a_flood_of_stabs_hits_no_more_often() {
    let herds = [("base:cow", &[DVec3::new(0., 0., -2.)][..])];
    let mut h = Harness::meadow(NOON, 1, &herds);
    h.player(0).mode = GameMode::Survival;
    h.in_hand(0, "base:copper-sword", 1);
    h.pump(2);
    let full = h.uses(0).expect("a sword");
    let interval = Harness::ticks(Duration::from_millis(500));
    for tick in 1..=2 * interval {
        for _ in 0..4 {
            h.send(0, Stab);
        }
        h.follow(0, 1, 1.8, 0.8);
        // Every hit wears the sword down by one. One can come two ticks early.
        let hits = usize::from(full - h.uses(0).expect("a sword"));
        let most = (tick + 2).div_ceil(interval);
        assert!(hits <= most, "{hits} hits in {tick}");
    }
    assert!(h.uses(0) < Some(full), "no hit at all");
}

/// Requests that a client sends at the pace of its sword can arrive a little early or late,
/// and each of them hits. Whoever always asks too early wins nothing in the long run.
#[test]
fn a_sword_forgives_the_way_of_its_messages() {
    let interval = Harness::ticks(Duration::from_millis(500));
    for (gaps, count, hits) in [
        (&[0, 1, -1, 2, -2, 1, -1][..], 15, 15..=15),
        (&[-1][..], 30, 0..=28),
        (&[-2][..], 30, 0..=25),
    ] {
        let mut h = Harness::playing(2);
        h.bare_ground();
        h.in_hand(0, "base:copper-sword", 1);
        h.player(1).mode = GameMode::Survival;
        h.face(0, h.spawn, 0.);
        h.face(1, h.spawn - DVec3::Z * 2., 0.);
        let mut found = 0;
        for gap in gaps.iter().cycle().take(count) {
            h.vitals(1).health = Vitals::BASE_HEALTH;
            h.send(0, Stab);
            h.pump(interval.saturating_add_signed(*gap));
            let hurt = h.vitals(1).health < Vitals::BASE_HEALTH - 1.;
            found += usize::from(hurt);
        }
        assert!(hits.contains(&found), "{gaps:?}: {found}");
    }
}

/// A sword stabs every half a second, however many requests arrive and whatever is in the
/// hand next. It does not reach as far as a spear and never leaves the hand.
#[test]
fn a_sword_keeps_its_pace() {
    let mut h = Harness::playing(2);
    h.bare_ground();
    let sword: ItemStack = h.stack("base:copper-sword", 1);
    let spear = h.stack("base:stone-spear", 1);
    {
        let mut player = h.player(0);
        player.inventory.hotbar[0] = Some(sword);
        player.inventory.hotbar[1] = Some(spear);
    }
    h.player(1).mode = GameMode::Survival;
    h.face(0, h.spawn, 0.);
    h.face(1, h.spawn - DVec3::Z * 2., 0.);
    let interval = Harness::ticks(Duration::from_millis(500));
    // The victim is safe for a moment after each blow, which is no longer than this pause.
    let mut stabs = 0;
    let mut last = h.vitals(1).health;
    assert!((last - Vitals::BASE_HEALTH).abs() < 0.01);
    for tick in 0..=3 * interval {
        for _ in 0..3 {
            h.send(0, Stab);
        }
        // Another weapon does not shorten the pause of this one.
        h.player(0).inventory.selected = u8::from(tick % interval == 3);
        h.pump(1);
        let health = h.vitals(1).health;
        if health < last - 1. {
            assert!((last - health - 4.).abs() < 0.1, "{last} to {health}");
            stabs += 1;
            h.vitals(1).health = Vitals::BASE_HEALTH;
        }
        last = h.vitals(1).health;
    }
    h.pump(2);
    assert!((3..=4).contains(&stabs), "{stabs} stabs");
    // Three blocks and no more.
    h.player(0).inventory.selected = 0;
    h.pump(interval + 1);
    for (distance, hits) in [(3.2, true), (3.4, false)] {
        h.face(1, h.spawn - DVec3::Z * distance, 0.);
        *h.vitals(1) = Vitals::fresh();
        h.send(0, Stab);
        h.pump(interval + 2);
        let hurt = h.vitals(1).health < Vitals::BASE_HEALTH - 1.;
        assert_eq!(hurt, hits, "{distance}");
    }
}
