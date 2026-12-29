//! Spears: thrown with a long press, lying around afterwards, and stabbed with.
use std::time::Duration;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, DamageCause, GameMode,
    HeldSlot::{self, Hotbar, Offhand},
    InventoryAction, ItemStack, Vitals, WeaponDef, Wear,
};
use voxelith_protocol::*;
use voxelith_server::{ChunkMap, DeathPenalty, ItemBody, PlayerVitals};

use super::harness::{Harness, TestWorld};

impl Harness {
    /// Ticks of the long press, and one more for the transport.
    const AIM: usize = 13;

    /// Line players up to the north of the first one, who holds a new spear.
    fn duel(distances: &[f64]) -> (Self, ItemStack) {
        let mut h = Self::playing(distances.len() + 1);
        h.bare_ground();
        for (i, distance) in distances.iter().enumerate() {
            h.face(i + 1, h.spawn - DVec3::Z * *distance, 0.);
        }
        h.face(0, h.spawn, 0.);
        let spear = h.in_hand(0, "base:stone-spear", 1);
        (h, spear)
    }

    /// Reach the live meters of any player.
    fn fighter(&mut self, player: usize) -> Mut<'_, PlayerVitals> {
        let world = self.server.world_mut();
        let name = format!("Player{player}");
        let mut players = world.query::<(&PlayerName, &mut PlayerVitals)>();
        let found = players.iter_mut(world).find(|(it, _)| it.0 == name);
        found.expect("admitted player").1
    }

    /// Read how much health a player has lost, in whole points because it grows back.
    fn wounds(&mut self, player: usize) -> f32 {
        (Vitals::BASE_HEALTH - self.fighter(player).vitals.health).round()
    }

    /// Build a wall three blocks high, this far to the north of the first player.
    fn wall(&mut self, distance: i32) -> [BlockPos; 3] {
        let feet = self.spawn.floor().as_ivec3() - IVec3::Z * distance;
        let wall = [0, 1, 2].map(|y| BlockPos(feet + IVec3::Y * y));
        for pos in wall {
            self.stamp(pos, self.id("base:granite"));
        }
        wall
    }

    /// Hold the use button with a hand and without any target.
    fn aim(&mut self, slot: HeldSlot) {
        self.send(0, HoldUse::Start(Hold { slot, target: None }));
    }

    /// Throw what the first player holds and wait until it leaves the hand.
    fn throw(&mut self) {
        self.aim(Hotbar(0));
        self.pump(Self::AIM);
        assert_eq!(self.player(0).inventory.hotbar[0], None);
    }

    /// Throw a spear into a wall and let it come to rest.
    fn stuck(distance: i32) -> (Self, DVec3, ItemStack) {
        let (mut h, _) = Self::duel(&[]);
        h.wall(distance);
        h.throw();
        h.pump(10);
        let [(pos, stack, _)] = h.ground_items()[..] else {
            unreachable!("one spear");
        };
        (h, pos, stack)
    }

    /// Read what the owner has heard about worn tools.
    fn worn(&self) -> Vec<Wear> {
        let replies = self.received::<InventorySnapshot>(0).iter();
        replies.filter_map(|reply| reply.worn).collect()
    }

    /// Leave until the layers around both cells are gone, and come back for them.
    fn leave_and_return(&mut self, cells: [BlockPos; 2]) {
        for away in [10, 0] {
            let shift = DVec3::Z * f64::from(away * CHUNK_SIZE);
            self.move_player(self.spawn + shift);
            let loaded = |h: &Self| {
                let chunks = h.server.world().resource::<ChunkMap>();
                cells.map(|at| chunks.0.contains_key(&at.chunk()))
            };
            self.pump_until(|h| loaded(h) == [away == 0; 2], 300);
        }
    }

    /// Read where the only spear is and which way it points, if it was thrown.
    fn lodged(&mut self) -> (DVec3, Option<Vec3>) {
        let world = self.server.world_mut();
        let mut spears = world.query::<(&ItemPosition, Option<&ItemHeading>)>();
        let (pos, heading) = spears.single(world).expect("one spear");
        (pos.0, heading.map(|heading| heading.0))
    }

    /// Stab with the first player and wait for the next survival tick.
    fn stab(&mut self) {
        self.send(0, Stab);
        self.pump(3);
    }
}

/// A spear leaves the hand after 0.6 s, sticks to the first wall and falls with it.
#[test]
fn a_thrown_spear_sticks_until_its_wall_is_gone() {
    let (mut h, spear) = Harness::duel(&[]);
    assert_eq!(WeaponDef::AIM_DURATION, Duration::from_millis(600));
    let wall = h.wall(6);
    h.aim(Hotbar(0));
    h.pump(Harness::AIM - 1);
    assert_eq!(h.player(0).inventory.hotbar[0], Some(spear));
    h.pump(1);
    assert_eq!(h.player(0).inventory.hotbar[0], None);
    let [drop] = h.drops() else {
        unreachable!("one spear");
    };
    assert!((drop.velocity.length() - 22.).abs() < 1e-3);
    h.pump(10);
    let mut used = spear;
    used.durability = Some(79);
    let [(pos, stack, _)] = h.ground_items()[..] else {
        unreachable!("one spear");
    };
    assert_eq!(stack, used);
    // It touches the wall in the height of the eyes, without sliding down.
    let face = f64::from(wall[0].0.z) + 1.;
    assert!((pos.z - face - ItemPosition::HALF).abs() < 1e-6, "{pos}");
    assert!((1. ..1.7).contains(&(pos.y - h.spawn.y)), "{pos}");
    let heading = |h: &mut Harness| {
        let client = h.clients[0].world_mut();
        let mut spears = client.query::<(&ItemPosition, &ItemHeading)>();
        let (pos, heading) = spears.single(client).expect("replicated spear");
        (pos.0, heading.0)
    };
    let (seen, way) = heading(&mut h);
    assert_eq!(seen, pos);
    assert!(way.z < -0.9 && way.y < 0., "{way}");
    // Another block in the same place holds it just as well.
    let hit = wall[1];
    h.set(hit, h.id("base:planks").into());
    h.pump(20);
    assert_eq!(h.ground_items()[0].0, pos);
    h.set(hit, BlockId::AIR.into());
    let (fallen, way) = heading(&mut h);
    assert!(fallen.y < pos.y);
    assert_eq!(fallen.xz(), pos.xz());
    assert!(way.abs_diff_eq(Vec3::NEG_Y, 1e-3), "{way}");
}

/// Letting go, changing the slot, losing the spear or dying ends the aim for good.
#[test]
fn aiming_ends_with_its_reason() {
    for case in 0..4 {
        let (mut h, spear) = Harness::duel(&[]);
        h.player(0).inventory.hotbar[1] = Some(spear);
        h.aim(Hotbar(0));
        h.pump(6);
        match case {
            0 => h.send(0, HoldUse::Release),
            1 => h.player(0).inventory.selected = 1,
            2 => {
                h.player(0).inventory.hotbar[0].as_mut().unwrap().durability =
                    Some(5);
            },
            _ => h.survival().vitals.dead = Some(DamageCause::Fall),
        }
        h.pump(1);
        // Nothing goes on from where it stopped.
        h.player(0).inventory.selected = 0;
        h.pump(2 * Harness::AIM);
        assert!(h.drops().is_empty(), "case {case}");
        assert!(h.player(0).inventory.hotbar[0].is_some(), "case {case}");
    }
}

/// Nobody throws from a hand that holds no spear, or that is not the active one.
#[test]
fn forged_throws_are_refused() {
    let (mut h, spear) = Harness::duel(&[]);
    let stick = h.stack("base:stick", 1);
    for held in [None, Some(stick)] {
        let mut player = h.player(0);
        player.inventory.hotbar[0] = held;
        player.inventory.hotbar[1] = Some(spear);
        let before = player.inventory.clone();
        for slot in [Hotbar(0), Hotbar(1), Hotbar(u8::MAX), Offhand] {
            h.aim(slot);
            h.pump(2 * Harness::AIM);
        }
        assert_eq!(h.player(0).inventory, before);
    }
    // Aiming at a block belongs to the other uses of the button.
    h.player(0).inventory.selected = 1;
    let target = Some(h.plot());
    let slot = Hotbar(1);
    h.send(0, HoldUse::Start(Hold { slot, target }));
    h.pump(2 * Harness::AIM);
    assert!(h.drops().is_empty());
    // The spear would land in a chunk that nobody can save.
    let eye = BlockPos(h.spawn.floor().as_ivec3() + IVec3::Y);
    h.aim(slot);
    h.pump(Harness::AIM - 1);
    let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
    let layer = chunks.0.remove(&eye.chunk()).unwrap();
    h.pump(1);
    let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
    chunks.0.insert(eye.chunk(), layer);
    h.pump(Harness::AIM);
    assert!(h.drops().is_empty());
    assert_eq!(h.player(0).inventory.hotbar[1], Some(spear));
}

/// Creative players throw their spear away as well, but without wearing it down.
#[test]
fn creative_throws_do_not_wear() {
    let (mut h, spear) = Harness::duel(&[]);
    h.wall(6);
    h.player(0).mode = GameMode::Creative;
    h.throw();
    h.pump(10);
    assert_eq!(h.ground_items()[0].1, spear);
}

/// A spear comes back like any other item, which needs room for it.
#[test]
fn spears_are_picked_up_with_room_for_them() {
    let (mut h, pos, spear) = Harness::stuck(6);
    let stick = Some(h.stack("base:stick", 64));
    let mut player = h.player(0);
    player.inventory.hotbar.fill(stick);
    player.inventory.backpack.fill(stick);
    h.face(0, pos + DVec3::Z, 0.);
    h.pump(20);
    assert_eq!(h.ground_items().len(), 1);
    // The dead have room, but no use for it.
    h.player(0).inventory.hotbar[3] = None;
    h.survival().vitals.dead = Some(DamageCause::Fall);
    h.pump(2);
    assert_eq!(h.ground_items().len(), 1);
    h.survival().vitals.dead = None;
    h.pump(2);
    assert!(h.ground_items().is_empty());
    assert_eq!(h.player(0).inventory.hotbar[3], Some(spear));
}

/// Two players beside the same spear share neither it nor a copy of it.
#[test]
fn two_players_pick_one_spear_up_once() {
    let (mut h, _) = Harness::duel(&[20.]);
    h.wall(6);
    h.throw();
    h.pump(10);
    let [(pos, spear, _)] = h.ground_items()[..] else {
        unreachable!("one spear");
    };
    for player in 0..2 {
        h.face(player, pos + DVec3::Z, 0.);
    }
    h.pump(3);
    assert!(h.ground_items().is_empty());
    let found: Vec<_> = (0..2)
        .flat_map(|i| h.player(i).inventory.hotbar)
        .flatten()
        .collect();
    assert_eq!(found, [spear]);
}

/// Spears wait for half an hour, also in a chunk that leaves memory meanwhile.
#[test]
fn spears_wait_for_their_owner() {
    let (mut h, pos, spear) = Harness::stuck(6);
    let lifetime = |h: &mut Harness| {
        let world = h.server.world_mut();
        let mut bodies = world.query::<&ItemBody>();
        bodies.single(world).expect("one spear").lifetime()
    };
    assert_eq!(lifetime(&mut h), Duration::from_secs(1800));
    h.round_trip();
    let chunk = BlockPos::from(pos).chunk();
    let chunks = |h: &Harness| {
        let chunks = h.server.world().resource::<ChunkMap>();
        chunks.0.contains_key(&chunk)
    };
    h.pump_until(chunks, 300);
    let [(back, stack, _)] = h.ground_items()[..] else {
        unreachable!("one spear");
    };
    assert_eq!(stack, spear);
    assert_eq!(back.xz(), pos.xz());
    assert_eq!(lifetime(&mut h), Duration::from_secs(1800));
}

/// The last use flies as well. It breaks where it lands, and only its owner hears of it.
#[test]
fn the_last_throw_breaks_the_spear() {
    let (mut h, spear) = Harness::duel(&[]);
    h.wall(8);
    h.player(0).inventory.hotbar[0].as_mut().unwrap().durability = Some(1);
    h.throw();
    h.pump(5);
    assert_eq!(h.ground_items().len(), 1);
    assert_eq!(h.worn(), []);
    h.pump(20);
    assert!(h.ground_items().is_empty());
    assert_eq!(h.worn(), [Wear::Broken(spear.item)]);
}

/// A throw costs the first living player on its way five points, and stops there.
#[test]
fn a_thrown_spear_hits_the_first_player() {
    let (mut h, mut spear) = Harness::duel(&[3., 5., 8.]);
    h.fighter(1).vitals.dead = Some(DamageCause::Fall);
    h.throw();
    h.pump(10);
    let wounds = [0, 1, 2, 3].map(|i| h.wounds(i));
    assert_eq!(wounds, [0., 0., 5., 0.]);
    let cause = DamageCause::Spear;
    assert_eq!(h.received::<Hurt>(2), [Hurt { cause }]);
    // It drops at the feet of whoever it hit, who has room for it.
    spear.durability = Some(79);
    assert!(h.ground_items().is_empty());
    assert_eq!(h.player(2).inventory.hotbar[0], Some(spear));
}

/// A wall stops a throw, and creative players only take the force out of it.
#[test]
fn some_throws_hurt_nobody() {
    let (mut h, _) = Harness::duel(&[8.]);
    h.wall(6);
    h.throw();
    h.pump(10);
    assert_eq!(h.wounds(1), 0.);
    let (mut h, _) = Harness::duel(&[5., 8.]);
    h.player(1).mode = GameMode::Creative;
    h.throw();
    h.pump(10);
    assert_eq!([h.wounds(1), h.wounds(2)], [0., 0.]);
    assert!(h.received::<Hurt>(1).is_empty());
}

/// A stab reaches 3.5 blocks, hits only the nearest player, and wears the spear if it hits.
#[test]
fn stabs_reach_the_nearest_player() {
    // The body starts 0.3 blocks before the middle of a player.
    for (distance, wound) in [(3.79, 3.), (3.81, 0.)] {
        let (mut h, spear) = Harness::duel(&[distance, 3.9]);
        h.stab();
        let wounds = [0, 1, 2].map(|i| h.wounds(i));
        assert_eq!(wounds, [0., wound, 0.], "{distance}");
        let uses = spear.durability.unwrap() - u16::from(wound > 0.);
        let held = h.player(0).inventory.hotbar[0].unwrap();
        assert_eq!(held.durability, Some(uses), "{distance}");
    }
}

/// Nobody stabs faster than every 0.8 s, however many requests arrive. Only two ticks are
/// left to messages on their way, and the next pause makes up for them.
#[test]
fn stabs_need_their_time() {
    let (mut h, _) = Harness::duel(&[2.]);
    let mut stabs = Vec::new();
    for tick in 0..=32 {
        let before = h.wounds(1);
        for _ in 0..3 {
            h.send(0, Stab);
        }
        h.pump(1);
        if h.wounds(1) > before {
            stabs.push(tick);
        }
    }
    let gaps: Vec<_> = stabs.windows(2).map(|it| it[1] - it[0]).collect();
    assert_eq!(gaps, [14, 16]);
}

/// Without combat between players a spear stops at them as usual, but hurts nobody.
#[test]
fn peaceful_worlds_keep_players_unhurt() {
    let mut save = TestWorld::new();
    save.0.creation.as_mut().unwrap().pvp = false;
    let mut h = Harness::enter(save, 2);
    h.bare_ground();
    h.face(1, h.spawn - DVec3::Z * 3., 0.);
    h.face(0, h.spawn, 0.);
    let spear = h.in_hand(0, "base:stone-spear", 1);
    h.stab();
    assert_eq!(h.wounds(1), 0.);
    assert_eq!(h.player(0).inventory.hotbar[0], Some(spear));
    // Nobody can catch the spear at once, so look at it where it has stopped.
    h.throw();
    h.pump(3);
    let (pos, _) = h.lodged();
    assert!(pos.z > h.spawn.z - 3., "{pos}");
    h.pump(20);
    assert_eq!(h.wounds(1), 0.);
    assert!(h.received::<Hurt>(1).is_empty());
    // Players are spared by each other only, not by the ground.
    h.fall(6);
    h.pump(3);
    assert_eq!(
        h.received::<Hurt>(0),
        [Hurt {
            cause: DamageCause::Fall
        }]
    );
    assert!(h.wounds(0) > 0.);
}

/// Blocks in between, the dead and creative players absorb a stab without any wear.
#[test]
fn stabs_that_hurt_nobody() {
    let (mut h, spear) = Harness::duel(&[3.]);
    h.wall(1);
    h.stab();
    assert_eq!(h.wounds(1), 0., "through a wall");
    let (mut h, _) = Harness::duel(&[3.]);
    h.player(1).mode = GameMode::Creative;
    h.stab();
    assert_eq!(h.wounds(1), 0., "creative");
    assert_eq!(h.player(0).inventory.hotbar[0], Some(spear));
    let (mut h, _) = Harness::duel(&[2., 3.]);
    h.fighter(1).vitals.dead = Some(DamageCause::Fall);
    h.stab();
    assert_eq!([h.wounds(1), h.wounds(2)], [0., 3.], "over a body");
    // Creative attackers hurt others, but keep their spear as it is.
    let (mut h, _) = Harness::duel(&[3.]);
    h.player(0).mode = GameMode::Creative;
    h.stab();
    assert_eq!(h.wounds(1), 3.);
    assert_eq!(h.player(0).inventory.hotbar[0], Some(spear));
}

/// Only a living player with a spear in the main hand can stab.
#[test]
fn forged_stabs_are_refused() {
    let (mut h, spear) = Harness::duel(&[2.]);
    let hoe = h.stack("base:stone-hoe", 1);
    for held in [None, Some(hoe)] {
        let mut player = h.player(0);
        player.inventory.hotbar[0] = held;
        player.inventory.hotbar[1] = Some(spear);
        player.inventory.offhand = Some(spear);
        h.stab();
        assert_eq!(h.wounds(1), 0., "{held:?}");
    }
    h.player(0).inventory.hotbar[0] = Some(spear);
    h.fighter(0).vitals.dead = Some(DamageCause::Fall);
    h.stab();
    assert_eq!(h.wounds(1), 0., "a dead attacker");
    h.fighter(0).vitals.dead = None;
    let eye = BlockPos(h.spawn.floor().as_ivec3() + IVec3::Y);
    let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
    let layer = chunks.0.remove(&eye.chunk()).unwrap();
    h.send(0, Stab);
    h.pump(2);
    let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
    chunks.0.insert(eye.chunk(), layer);
    h.pump(1);
    assert_eq!(h.wounds(1), 0., "a chunk that is not loaded");
    h.stab();
    assert_eq!(h.wounds(1), 3.);
}

/// A deadly stab goes the usual way: one death, one set of drops, and only then a new life.
#[test]
fn stabs_can_kill() {
    let (mut h, _) = Harness::duel(&[2.]);
    h.fighter(1).vitals.health = 1.;
    let stick = h.stack("base:stick", 3);
    h.player(1).inventory.hotbar[0] = Some(stick);
    // The body must not get up before its things have dropped.
    h.send(1, Respawn);
    h.send(0, Stab);
    h.pump(1);
    h.send(1, Respawn);
    h.pump(4);
    let cause = DamageCause::Spear;
    assert_eq!(h.received::<Hurt>(1), [Hurt { cause }]);
    assert_eq!(h.spilled(), [("base:stick", 3)]);
    assert_eq!(h.player(1).inventory.hotbar[0], None);
}

/// Whoever a spear kills leaves everything behind in that very tick, so neither a
/// disconnect nor the end of the server can come before the drops.
#[test]
fn deadly_spears_leave_no_time_to_disconnect() {
    for thrown in [false, true] {
        let (mut h, _) = Harness::duel(&[3.]);
        h.fighter(1).vitals.health = 1.;
        h.in_hand(1, "base:stick", 3);
        if thrown {
            h.aim(Hotbar(0));
        } else {
            h.send(0, Stab);
        }
        for _ in 0..30 {
            if h.fighter(1).vitals.dead.is_some() {
                break;
            }
            h.pump(1);
        }
        assert_eq!(h.fighter(1).vitals.dead, Some(DamageCause::Spear));
        // The final save of a server writes the items that lie in the world by now.
        let stick = h.item("base:stick");
        let lying = |h: &mut Harness| {
            let items = h.ground_items().into_iter();
            items
                .filter(|(_, stack, _)| stack.item == stick)
                .map(|(_, stack, _)| stack.count)
                .sum::<u16>()
        };
        assert_eq!(lying(&mut h), 3, "thrown: {thrown}");
        assert_eq!(h.player(1).inventory.hotbar[0], None);
        // The body disconnects at once, and its file must not hold a copy.
        h.clients.pop();
        let path = h.save.player_path("Player1");
        h.pump_until(|_| path.is_file(), 300);
        let saved = std::fs::read(path).expect("saved player");
        let saved: serde_json::Value =
            serde_json::from_slice(&saved).expect("player JSON");
        assert_eq!(saved["vitals"]["dead"], "Spear", "thrown: {thrown}");
        assert!(!saved["inventory"].to_string().contains("base:stick"));
        assert_eq!(lying(&mut h), 3, "thrown: {thrown}");
        assert_eq!(h.drops().len(), 1 + usize::from(thrown));
    }
}

/// A stab stops at whatever the crosshair would stop at, even if one can walk through it.
#[test]
fn high_grass_takes_a_stab() {
    let (mut h, spear) = Harness::duel(&[2.5]);
    let between = BlockPos(h.spawn.floor().as_ivec3() + IVec3::Y - IVec3::Z);
    h.stamp(between, h.id("base:grass-tall"));
    h.stab();
    assert_eq!(h.wounds(1), 0.);
    assert_eq!(h.player(0).inventory.hotbar[0], Some(spear));
    h.pump(16);
    h.stamp(between, BlockId::AIR);
    h.stab();
    assert_eq!(h.wounds(1), 3.);
}

/// Nothing ever loads beyond the border, so a throw against it falls down inside.
#[test]
fn a_spear_falls_at_the_border() {
    let mut h = Harness::bounded(32);
    h.bare_ground();
    let feet = DVec3::new(0.5, 175., -28.5);
    let ground = feet.floor().as_ivec3() - IVec3::Y;
    for z in -32..=-28 {
        h.stamp(BlockPos(ground.with_z(z)), h.id("base:granite"));
    }
    h.face(0, feet, 0.);
    h.in_hand(0, "base:stone-spear", 1);
    h.throw();
    h.pump(30);
    let (pos, _) = h.lodged();
    assert_eq!(pos.y, feet.y + ItemPosition::HALF);
    assert!(
        (-32. ..-31.).contains(&(pos.z - ItemPosition::HALF)),
        "{pos}"
    );
    h.face(0, feet - DVec3::Z * 2., 0.);
    h.pump(2);
    assert!(h.ground_items().is_empty());
    assert!(h.player(0).inventory.hotbar[0].is_some());
}

/// A slanted throw does not slide along the border.
#[test]
fn a_slanted_spear_falls_at_the_border() {
    let mut h = Harness::bounded(32);
    h.bare_ground();
    let feet = DVec3::new(0.5, 175., -31.5);
    h.face(0, feet, std::f32::consts::FRAC_PI_4);
    h.in_hand(0, "base:stone-spear", 1);
    h.throw();
    h.pump(1);
    let (contact, _) = h.lodged();
    assert!(contact.z < -31.8, "{contact}");
    h.pump(8);
    let (later, _) = h.lodged();
    assert!(later.y < contact.y);
    assert_eq!(later.xz(), contact.xz());
}

/// A spear at the edge of the loaded terrain waits for the wall behind it.
#[test]
fn a_spear_waits_for_the_wall_ahead() {
    let mut stops = [false, true].map(|late| {
        let (mut h, _) = Harness::duel(&[]);
        let seam = h.spawn.z - h.spawn.z.rem_euclid(f64::from(CHUNK_SIZE));
        h.spawn.z = seam + 4.5;
        h.bare_ground();
        h.face(0, h.spawn, 0.);
        let wall = h.wall(5);
        let layers = |h: &mut Harness| {
            let world = h.server.world_mut();
            std::mem::take(&mut world.resource_mut::<ChunkMap>().0)
        };
        let mut kept = layers(&mut h);
        let ahead = kept.remove(&wall[0].chunk()).unwrap();
        let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
        chunks.0 = kept;
        if !late {
            chunks.0.insert(wall[0].chunk(), ahead);
            h.throw();
            h.pump(20);
            return h.lodged().0;
        }
        h.throw();
        h.pump(20);
        assert!(h.lodged().0.z - ItemPosition::HALF >= seam);
        let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
        chunks.0.insert(wall[0].chunk(), ahead);
        h.pump(20);
        h.lodged().0
    });
    // It hangs in the air meanwhile, so only the height may differ a little.
    stops.iter_mut().for_each(|pos| pos.y = 0.);
    assert_eq!(stops[0], stops[1]);
}

/// Whoever dies and comes back within one tick has let go of the spear.
#[test]
fn a_new_life_does_not_finish_the_throw() {
    let mut save = TestWorld::new();
    let rules = save.0.creation.as_mut().unwrap();
    rules.death_penalty = DeathPenalty::Keep;
    let mut h = Harness::enter(save, 2);
    h.bare_ground();
    h.face(1, h.spawn - DVec3::Z * 2., 0.);
    h.face(0, h.spawn, 0.);
    h.in_hand(0, "base:stone-spear", 1);
    let spear = h.in_hand(1, "base:stone-spear", 1);
    h.fighter(1).vitals.health = 1.;
    let (slot, target) = (Hotbar(0), None);
    h.send(1, HoldUse::Start(Hold { slot, target }));
    h.pump(Harness::AIM - 3);
    h.send(0, Stab);
    h.send(1, Respawn);
    h.pump(2);
    assert_eq!(h.received::<Hurt>(1).len(), 1);
    assert_eq!(h.fighter(1).vitals.dead, None);
    h.pump(Harness::AIM);
    assert_eq!(h.player(1).inventory.hotbar[0], Some(spear));
}

/// A spear in a wall stays there through a reload, and falls if the wall is gone by then.
#[test]
fn stuck_spears_stay_in_their_wall() {
    for walled in [true, false] {
        // The wall stands in the next column, which arrives on its own.
        let (mut h, _) = Harness::duel(&[]);
        let seam = h.spawn.z - h.spawn.z.rem_euclid(f64::from(CHUNK_SIZE));
        h.spawn.z = seam + 4.5;
        h.bare_ground();
        h.face(0, h.spawn, 0.);
        let wall = h.wall(5);
        h.throw();
        h.pump(20);
        let before = h.lodged();
        let (pos, heading) = before;
        assert!(heading.expect("a thrown spear").z < -0.8);
        let place = BlockPos::from(pos);
        assert_ne!(place.chunk(), wall[0].chunk(), "{pos}");
        for at in wall {
            // Only an edit reaches the disk.
            let edit = if walled { "base:granite" } else { "core:air" };
            let block = h.id(edit);
            h.layer_mut(at).set_edited(at.local(), block);
        }
        h.leave_and_return([place, wall[0]]);
        h.pump(20);
        if walled {
            assert_eq!(h.lodged(), before);
            h.set(wall[1], BlockId::AIR.into());
            h.set(wall[2], BlockId::AIR.into());
        }
        let (fallen, way) = h.lodged();
        assert!(fallen.y < pos.y, "walled: {walled}");
        let way = way.expect("still a thrown spear");
        assert!(way.abs_diff_eq(Vec3::NEG_Y, 1e-3), "{way}");
    }
}

/// A stab in front of an open chest is as deadly as a fall: what is on the cursor lies there
/// as long as everything else.
#[test]
fn a_deadly_stab_beats_the_closing_chest() {
    let (mut h, _) = Harness::duel(&[2.]);
    let chest = h.plot();
    h.stamp(chest, h.id("base:chest"));
    // Nothing on the cursor could go back into this bag.
    let stone = Some(h.stack("base:stone", 64));
    let gift = h.stack("base:blueberry", 1);
    let mut player = h.player(1);
    player.inventory.hotbar.fill(stone);
    player.inventory.backpack.fill(stone);
    player.inventory.cursor = Some(gift);
    h.fighter(1).vitals.health = 1.;
    let action = InventoryAction::OpenChest(chest);
    let chest = None;
    h.send(
        1,
        InventoryRequest {
            seq: 1,
            action,
            chest,
        },
    );
    h.pump(2);
    let reply = h.received::<InventorySnapshot>(1).last().expect("a reply");
    assert!(reply.chest.is_some());
    h.stab();
    assert_eq!(h.fighter(1).vitals.dead, Some(DamageCause::Spear));
    assert!(h.drops().iter().any(|drop| drop.stack.item == gift.item));
    assert!(h.drops().iter().all(|drop| drop.keep_separate));
}
