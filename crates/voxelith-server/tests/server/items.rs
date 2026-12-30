use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, Hot, InventoryAction, ItemStack,
};
use voxelith_protocol::*;
use voxelith_server::{ChunkMap, DropSpawn, ItemBody, ServerPlugin, WorldSave};

use super::harness::Harness;

impl Harness {
    /// Place a flat, unedited test floor in air, independent of the spawn biome.
    fn item_floor() -> Self {
        let mut h = Self::bounded(8);
        h.spawn = DVec3::new(0.5, 300., 0.5);
        let world = h.server.world_mut();
        world
            .query::<&mut PlayerPose>()
            .single_mut(world)
            .expect("single player")
            .position = h.spawn;
        let rock = h.id("base:granite");
        for x in -1..=7 {
            h.stamp(BlockPos(IVec3::new(x, 299, 0)), rock);
        }
        h
    }

    /// Feed ordinary drops through the same queue used by mining.
    fn drop_stones(&mut self, pos: DVec3, count: u16) -> ItemStack {
        // Use stack defaults so non-food fixtures carry no spoilage.
        let stack = ItemStack::builder()
            .item(self.item("base:stone"))
            .count(count)
            .build();
        self.server.world_mut().write_message(
            DropSpawn::builder()
                .pos(pos)
                .stack(stack)
                .velocity(Vec3::ZERO)
                .build(),
        );
        stack
    }
}

/// Check the half extent of the box and the position seen by a real client.
#[test]
fn item_falls_and_rests_on_ground() {
    let mut h = Harness::item_floor();
    let feet = h.spawn + DVec3::X * 3.;
    let stack = h.drop_stones(feet + DVec3::Y * 3., 2);
    h.pump(1);
    // One 20 Hz tick at 16 m/s² gravity falls 16 / 20² = 0.04 m.
    assert!((h.ground_items()[0].0.y - feet.y - 2.96).abs() < 1e-6);
    h.pump(30);
    let rest = feet + DVec3::Y * 0.125;
    assert_eq!(h.ground_items()[0].0, rest);
    let client = h.clients[0].world_mut();
    let (p, item) = client
        .query::<(&ItemPosition, &DroppedItem)>()
        .single(client)
        .unwrap();
    assert_eq!((p.0, item.stack), (rest, stack));
    assert_eq!(client.query::<&ItemBody>().iter(client).count(), 0);

    // A full second on the floor must leave 2% of horizontal speed.
    let world = h.server.world_mut();
    world
        .query::<&mut ItemBody>()
        .single_mut(world)
        .unwrap()
        .velocity = Vec3::X;
    h.pump(20);
    let world = h.server.world_mut();
    let velocity = world.query::<&ItemBody>().single(world).unwrap().velocity;
    assert!((velocity.x - 0.02).abs() < 1e-6);

    // Start a second drop in water with enough depth to measure terminal speed.
    let water = h.id("base:water-fresh");
    let surface = feet + DVec3::Y * 5.5;
    h.stamp(BlockPos::from(surface), water);
    h.drop_stones(surface, 1);
    // The first tick reaches only 0.8 m/s, then the 1 m/s fluid cap holds: 0.04 + 7 * 0.05.
    h.pump(8);
    assert!(
        h.ground_items()
            .iter()
            .any(|i| (i.0.y - surface.y + 0.39).abs() < 1e-6)
    );
}

/// Only nearby stacks combine, and no transfer may exceed the pack limit.
#[test]
fn drops_merge_within_one_block() {
    let mut h = Harness::item_floor();
    let p = h.spawn + DVec3::new(3., 0.125, 0.);
    h.drop_stones(p, 30);
    h.drop_stones(p + DVec3::X, 40);
    h.drop_stones(p + DVec3::X * 0.5, 4);
    h.drop_stones(p + DVec3::X * 2.01, 3);
    h.pump(9);
    assert_eq!(h.ground_items().len(), 4);
    h.pump(1);
    let mut counts = h
        .ground_items()
        .iter()
        .map(|i| i.1.count)
        .collect::<Vec<_>>();
    counts.sort();
    assert_eq!(counts, [3, 10, 64]);

    // Different durability must prevent a merge even at identical positions.
    let mut worn = h.drops()[0].clone();
    worn.stack.durability = Some(2);
    h.server.world_mut().write_message(worn);
    h.pump(10);
    assert!(
        h.ground_items()
            .iter()
            .any(|i| i.1.durability == Some(2) && i.1.count == 30)
    );

    // Ground entities must use the same weighted age as an inventory merge.
    let item = h.item("base:blueberry");
    for (count, age) in [(3, 600), (1, 0)] {
        let stack = ItemStack::builder()
            .item(item)
            .count(count)
            .spoil(Some(age))
            .build();
        h.server.world_mut().write_message(
            DropSpawn::builder()
                .pos(p)
                .stack(stack)
                .velocity(Vec3::ZERO)
                .build(),
        );
    }
    h.pump(10);
    assert!(
        h.ground_items()
            .iter()
            .any(|(_, stack, _)| stack.item == item
                && stack.count == 4
                && stack.spoil == Some(450))
    );
}

/// Ingots that have cooled down on the ground are like any other, and hot ones are not.
#[test]
fn cold_metal_merges_with_the_rest() {
    for (degrees, piles) in [(21, 1), (900, 2)] {
        let mut h = Harness::item_floor();
        let at = h.spawn + DVec3::X * 3.;
        let cold = h.stack("base:copper-ingot", 1);
        let hot = ItemStack {
            hot: Some(Hot::new(degrees, h.hours())),
            ..cold
        };
        for stack in [hot, cold] {
            let drop = DropSpawn::builder().pos(at).stack(stack);
            let drop = drop.velocity(Vec3::ZERO).build();
            h.server.world_mut().write_message(drop);
        }
        h.pump(40);
        let left = h.ground_items();
        assert_eq!(left.len(), piles, "{degrees}: {left:?}");
        let count: u16 = left.iter().map(|(_, stack, _)| stack.count).sum();
        assert_eq!(count, 2);
        if piles == 1 {
            assert_eq!(left[0].1.hot, None);
        }
    }
}

/// The youngest stones set the lifetime regardless of the merge sweep direction.
#[test]
fn merged_stones_keep_the_youngest_age() {
    for offset in [-0.4, 0.4] {
        let mut h = Harness::item_floor();
        let pos = h.spawn + DVec3::new(3., 0.125, 0.);
        h.drop_stones(pos, 1);
        h.pump(1);
        let world = h.server.world_mut();
        world
            .query::<&mut ItemBody>()
            .single_mut(world)
            .unwrap()
            .age = std::time::Duration::from_secs(595);
        h.drop_stones(pos + DVec3::X * offset, 40);
        h.pump(9);
        let merged = h.ground_items();
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].1.count, 41);
        h.pump(110);
        let remaining = h.ground_items();
        assert_eq!(remaining.len(), 1, "offset {offset}");
        assert_eq!(remaining[0].1, merged[0].1);
    }
}

/// A throw that joins a pickup-ready pile must wait its full 1.5 seconds.
#[test]
fn merged_stones_keep_the_throw_delay() {
    let mut h = Harness::item_floor();
    let pos = h.spawn + DVec3::new(3., 0.125, 0.);
    let stone = h.drop_stones(pos, 1);
    h.pump(19);
    // Land the throw just before a merge tick, with the older stone on the left.
    h.server.world_mut().write_message(
        DropSpawn::builder()
            .pos(pos + DVec3::X * 0.4)
            .stack(stone)
            .velocity(Vec3::ZERO)
            .pickup_delay(std::time::Duration::from_millis(1500))
            .build(),
    );
    h.move_player(pos);
    h.pump(10);
    assert_eq!(h.ground_items()[0].1.count, 2);
    // A younger mined stone must neither shorten nor restart the remaining second.
    h.drop_stones(pos + DVec3::X * 0.4, 1);
    h.pump(19);
    let items = h.ground_items();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].1.count, 3);
    assert!(h.player(0).inventory.hotbar[0].is_none());
    h.pump(1);
    assert!(h.ground_items().is_empty());
    assert_eq!(h.player(0).inventory.hotbar[0].unwrap().count, 3);
}

/// A partial pickup changes one slot and returns a single private receipt.
#[test]
fn pickup_respects_capacity_and_delay() {
    let mut h = Harness::item_floor();
    let stack = h.drop_stones(h.spawn + DVec3::Y, 5);
    // Vary only capacity, retaining all metadata from the dropped stack.
    let mut filled = stack;
    filled.count = 64;
    let full = Some(filled);
    let mut player = h.player(0);
    player.inventory.hotbar.fill(full);
    player.inventory.backpack.fill(full);
    filled.count = 62;
    player.inventory.backpack[29] = Some(filled);
    // A matching off-hand stack must not absorb the three units left on the floor.
    player.inventory.offhand = Some(stack);
    h.pump(9);
    assert_eq!(h.ground_items()[0].1, stack);
    assert_eq!(h.received::<InventorySnapshot>(0).len(), 1);
    h.pump(1);
    assert_eq!(h.ground_items()[0].1.count, 3);
    h.pump(3);
    let snapshots = h.received::<InventorySnapshot>(0);
    assert_eq!(snapshots.len(), 2);
    assert_eq!(snapshots[1].inventory.backpack[29], full);
    assert_eq!(snapshots[1].inventory.offhand, Some(stack));
}

/// A mined drop must survive repeated pickup attempts with no available slot.
#[test]
fn full_inventory_leaves_drops_on_ground() {
    let mut h = Harness::item_floor();
    let pos = Harness::target(h.spawn);
    h.stamp(pos, h.id("base:loose-stones"));
    let full = Some(
        ItemStack::builder()
            .item(h.item("base:stone"))
            .count(64)
            .build(),
    );
    let mut player = h.player(0);
    player.inventory.hotbar.fill(full);
    player.inventory.backpack.fill(full);
    h.send(0, MiningTarget::from(Some(pos)));
    h.pump(40);
    let items = h.ground_items();
    assert_eq!(items.len(), 1);
    assert!(items[0].0.distance(h.spawn) < 1.5);
    assert_eq!(items[0].1, h.drops()[0].stack);
    // A full inventory and an instant break produce no private changes.
    assert_eq!(h.received::<InventorySnapshot>(0).len(), 1);
}

/// Throw straight down so distance cannot mask an early pickup.
#[test]
fn thrown_item_not_picked_up_for_1_5_s() {
    let mut h = Harness::item_floor();
    // Track the original hand across the throw and its delayed pickup.
    let slot = h.equip(0, h.id("base:andesite"));
    let world = h.server.world_mut();
    world
        .query::<&mut PlayerPose>()
        .single_mut(world)
        .unwrap()
        .pitch = -std::f32::consts::FRAC_PI_2;
    h.send(
        0,
        InventoryRequest {
            seq: 1,
            action: InventoryAction::Drop { all: true },
            chest: None,
        },
    );
    h.pump_until(|h| !h.drops().is_empty(), 4);
    h.pump(28);
    assert!(h.player(0).inventory.held(slot).is_none());
    assert!(h.ground_items()[0].0.distance(h.spawn) < 1.5);
    h.pump(1);
    assert!(h.ground_items().is_empty());
    assert!(h.player(0).inventory.held(slot).is_some());
}

/// Exercise the final two ticks without simulating ten minutes of terrain work.
#[test]
fn item_despawns_after_600_s() {
    let mut h = Harness::item_floor();
    h.drop_stones(h.spawn + DVec3::X * 3. + DVec3::Y, 1);
    h.pump(1);
    let world = h.server.world_mut();
    world
        .query::<&mut ItemBody>()
        .single_mut(world)
        .unwrap()
        .age = std::time::Duration::from_millis(599_900);
    h.pump(1);
    assert_eq!(h.ground_items().len(), 1);
    h.pump(1);
    assert!(h.ground_items().is_empty());
}

/// Both the supporting chunk and the containing chunk gate the simulation.
#[test]
fn item_over_unloaded_chunk_stays_put() {
    let mut h = Harness::item_floor();
    let p = DVec3::new(3.5, 320.5, 0.5);
    let below = BlockPos(p.floor().as_ivec3() - IVec3::Y).chunk();
    let layer = h
        .server
        .world_mut()
        .resource_mut::<ChunkMap>()
        .0
        .remove(&below)
        .unwrap();
    let stack = h.drop_stones(p, 1);
    h.drop_stones(p - DVec3::Y, 1);
    h.pump(30);
    let items = h.ground_items();
    assert_eq!(items.len(), 2);
    assert!(items.contains(&(p, stack, 0.)));
    assert!(items.contains(&(p - DVec3::Y, stack, 0.)));
    h.server
        .world_mut()
        .resource_mut::<ChunkMap>()
        .0
        .insert(below, layer);
    h.pump(1);
    assert!(h.ground_items().iter().all(|i| i.0.y < p.y && i.2 > 0.));
}

/// An unedited chunk must save its items, then persist removal of the last one.
#[test]
fn dropped_items_persist_with_chunk() {
    let mut h = Harness::playing(1);
    let p = DVec3::new(h.spawn.x, 300.125, h.spawn.z);
    let floor = BlockPos(p.floor().as_ivec3() - IVec3::Y);
    h.stamp(floor, h.id("base:granite"));
    let stack = h.drop_stones(p, 7);
    h.pump(21);
    let age = h.ground_items()[0].2;
    let pos = floor.chunk();
    assert!(!h.server.world().resource::<ChunkMap>().0[&pos].dirty);
    let world = h.server.world_mut();
    world
        .query::<&mut PlayerPose>()
        .single_mut(world)
        .unwrap()
        .position
        .z += f64::from(3 * CHUNK_SIZE);
    h.pump(20);
    assert!(h.ground_items().is_empty());
    // Writing the chunk without its player could duplicate a carried item.
    assert!(!h.save.chunk_path(pos).exists());
    h.pump(Harness::ticks(ServerPlugin::AUTOSAVE));
    h.pump_until(|h| h.save.chunk_path(pos).is_file(), 300);
    let disk = h
        .server
        .world()
        .resource::<WorldSave>()
        .load_chunk(pos, &h.content)
        .unwrap()
        .unwrap();
    assert_eq!(disk.items.len(), 1);
    assert_eq!(
        (disk.items[0].pos, disk.items[0].stack, disk.items[0].age),
        (p, stack, age)
    );
    let world = h.server.world_mut();
    world
        .query::<&mut PlayerPose>()
        .single_mut(world)
        .unwrap()
        .position = h.spawn;
    h.pump_until(
        |h| h.server.world().resource::<ChunkMap>().0.contains_key(&pos),
        300,
    );
    let items = h.ground_items();
    assert_eq!(items.len(), 1);
    assert_eq!((items[0].0, items[0].1), (p, stack));
    assert!(items[0].2 >= age);
    let world = h.server.world_mut();
    world
        .query::<&mut PlayerPose>()
        .single_mut(world)
        .unwrap()
        .position = p;
    h.pump(12);
    assert!(h.ground_items().is_empty());
    h.clients.clear();
    h.pump_until(
        |h| {
            h.server
                .world()
                .resource::<WorldSave>()
                .load_chunk(pos, &h.content)
                .unwrap()
                .unwrap()
                .items
                .is_empty()
        },
        300,
    );
}

/// Two eligible players must not both receive a deferred-despawn entity.
#[test]
fn two_players_same_drop_same_tick() {
    let mut h = Harness::playing(2);
    let stack = h.drop_stones(h.spawn + DVec3::Y * 0.125, 5);
    h.pump(10);
    assert!(h.ground_items().is_empty());
    let mut stacks = Vec::new();
    for client in 0..2 {
        let player = h.player(client);
        let inventory = &player.inventory;
        stacks.extend(
            inventory
                .hotbar
                .iter()
                .chain(&inventory.backpack)
                .flatten()
                .copied(),
        );
    }
    assert_eq!(stacks, [stack]);
}

/// A real pickup into the selected stack must preserve the original timer.
#[test]
fn pickup_into_held_stack_keeps_mining() {
    let mut h = Harness::item_floor();
    let pos = Harness::target(h.spawn);
    let soil = h.id("base:soil-medium");
    h.stamp(pos, soil);
    let stack = h.drop_stones(h.spawn + DVec3::Y, 2);
    h.player(0).inventory.hotbar[0] = Some(stack);
    h.send(0, MiningTarget::from(Some(pos)));
    h.pump(11);
    assert_eq!(h.player(0).inventory.hotbar[0].unwrap().count, 4);
    assert!(h.received::<BlockChanged>(0).is_empty());
    h.pump(11);
    assert_eq!(
        h.received::<BlockChanged>(0),
        [BlockChanged {
            pos,
            cell: BlockId::AIR.into()
        }]
    );
}

/// A cached support must wake immediately when its block is removed.
#[test]
fn resting_drop_falls_when_support_is_removed() {
    let mut h = Harness::item_floor();
    let pos = h.spawn + DVec3::new(3., 0.125, 0.);
    h.drop_stones(pos, 1);
    h.pump(5);
    assert_eq!(h.ground_items()[0].0, pos);
    h.stamp(BlockPos(pos.floor().as_ivec3() - IVec3::Y), BlockId::AIR);
    h.pump(1);
    assert!(h.ground_items()[0].0.y < pos.y);
}

/// A late arrival must not schedule another merge between shared half-second ticks.
#[test]
fn staggered_drops_share_one_merge_timer() {
    let mut h = Harness::item_floor();
    let p = h.spawn + DVec3::new(3., 0.125, 0.);
    h.drop_stones(p, 1);
    h.pump(5);
    h.drop_stones(p + DVec3::X * 2., 1);
    h.pump(5);
    assert_eq!(h.ground_items().len(), 2);
    h.drop_stones(p + DVec3::X * 2., 1);
    h.pump(9);
    assert_eq!(h.ground_items().len(), 3);
    h.pump(1);
    let items = h.ground_items();
    assert_eq!(items.len(), 2);
    assert!(items.iter().any(|(_, stack, _)| stack.count == 2));
}

/// Items leave the inventory even above the world, so they must stay saveable.
#[test]
fn drops_above_the_world_fall_back_into_it() {
    let mut h = Harness::playing(1);
    let top = f64::from(voxelith_core::WORLD_HEIGHT);
    h.move_player(h.spawn.with_y(top + 40.));
    let world = h.server.world_mut();
    world
        .query::<&mut PlayerPose>()
        .single_mut(world)
        .unwrap()
        .pitch = std::f32::consts::FRAC_PI_2;
    h.equip(0, h.id("base:andesite"));
    h.send(
        0,
        InventoryRequest {
            seq: 1,
            action: InventoryAction::Drop { all: true },
            chest: None,
        },
    );
    h.pump_until(|h| !h.drops().is_empty(), 4);
    let start = h.ground_items();
    assert_eq!(start.len(), 1);
    assert!(start[0].0.y < top);
    // The upward throw must not pin the item to the ceiling.
    h.pump(20);
    assert!(h.ground_items()[0].0.y < top - 1.);
}

/// The last copy in memory keeps its age, so repeated visits cannot renew a drop.
#[test]
fn drop_age_survives_repeated_unloads() {
    let mut h = Harness::playing(1);
    let p = DVec3::new(h.spawn.x, 300.125, h.spawn.z);
    let floor = BlockPos(p.floor().as_ivec3() - IVec3::Y);
    h.stamp(floor, h.id("base:granite"));
    h.drop_stones(p, 7);
    let mut age = 0.;
    for _ in 0..3 {
        h.pump(40);
        h.round_trip();
        let next = h.ground_items()[0].2;
        assert!(next >= age + 1.9, "{next} after {age}");
        age = next;
    }
}

/// Chance comes from the world and not from the machine, so the same block jumps the same way
/// again in a world that is the same.
#[test]
fn the_same_world_scatters_the_same() {
    let [first, again] = [(); 2].map(|()| {
        let mut h = Harness::playing(1);
        let pos = Harness::target(h.spawn);
        h.stamp(pos, h.id("base:loose-stones"));
        h.break_down(pos);
        h.drops().first().expect("a stone").velocity
    });
    assert_ne!(first.x, 0.);
    assert_eq!(first, again);
}

/// How a crowd of drops looks to whoever merges them.
#[derive(Clone, Copy, Debug)]
enum Crowd {
    /// Nothing can take any more.
    Full,
    /// Full and nearly full stacks of several kinds, all of them in one place.
    Mixed,
    /// Food of every age.
    Aging,
    /// Partial stacks that nobody may pick up yet.
    Waiting,
}

impl Harness {
    /// Drop so many stacks into one cell, each a little beside the others.
    fn crowd(&mut self, crowd: Crowd, count: u32) {
        let codes = ["base:stone", "base:stick", "base:clay", "base:granite"];
        let rock = codes.map(|code| self.stack(code, 1));
        let food = self.stack("base:bolete", 1);
        let place = self.spawn + DVec3::new(4., 0.5, 0.);
        let kinds = rock.into_iter().cycle();
        for (i, kind) in (0..count).zip(kinds) {
            let mut stack = match crowd {
                Crowd::Full | Crowd::Waiting => rock[0],
                Crowd::Mixed => kind,
                Crowd::Aging => food,
            };
            let def = self.content.items.def(stack.item).expect("known");
            let most = def.max_stack;
            stack.count = match crowd {
                Crowd::Mixed if i % 5 == 0 => most - 1,
                Crowd::Waiting => 1,
                _ => most,
            };
            stack.spoil = stack.spoil.map(|_| i);
            let turn = f64::from(i) * 2.4;
            let away = 0.4 * (f64::from(i) / f64::from(count)).sqrt();
            let drop = DropSpawn::builder()
                .pos(place + DVec3::new(turn.cos(), 0., turn.sin()) * away)
                .stack(stack)
                .velocity(Vec3::ZERO)
                .pickup_delay(std::time::Duration::from_secs(600));
            self.server.world_mut().write_message(drop.build());
        }
        self.pump(1);
    }

    /// Add up the pieces on the ground.
    fn pieces(&mut self) -> u32 {
        let items = self.ground_items();
        items.iter().map(|(_, it, _)| u32::from(it.count)).sum()
    }
}

/// However crowded a place is, nothing gets lost, unlike things stay apart, and as few
/// stacks as possible are left where partial ones can take from others.
#[test]
fn crowds_of_drops_merge_without_loss() {
    for (crowd, left) in [
        (Crowd::Full, Some(200)),
        (Crowd::Mixed, None),
        (Crowd::Aging, Some(200)),
        (Crowd::Waiting, Some(4)),
    ] {
        let mut h = Harness::item_floor();
        h.crowd(crowd, 200);
        let before = h.pieces();
        h.pump(80);
        assert_eq!(h.pieces(), before, "{crowd:?}");
        let items = h.ground_items();
        if let Some(left) = left {
            assert_eq!(items.len(), left, "{crowd:?}");
        }
        for (_, stack, _) in &items {
            let most = h.content.items.def(stack.item).unwrap().max_stack;
            assert!(stack.count <= most, "{crowd:?}: {stack:?}");
        }
        // At most one stack of each kind is still a partial one.
        let mut partial: Vec<_> = items
            .iter()
            .filter(|(_, it, _)| {
                let def = h.content.items.def(it.item).unwrap();
                it.count < def.max_stack
            })
            .map(|(_, it, _)| it.item)
            .collect();
        let all = partial.len();
        partial.sort_unstable_by_key(|it| it.0);
        partial.dedup();
        assert_eq!(partial.len(), all, "{crowd:?}");
    }
}

/// The first drop on the line takes what it lacks from a full one, too. That one is only a
/// partial stack from then on, and still as old and as shut off as before.
#[test]
fn a_partial_drop_takes_from_a_full_one() {
    let mut h = Harness::item_floor();
    let most = h.content.items.def(h.item("base:stone")).unwrap().max_stack;
    let feet = h.spawn + DVec3::X * 3.;
    h.drop_stones(feet, most - 3);
    h.drop_stones(feet + DVec3::X * 0.5, most);
    // The third one is too far away from the first, and the second one takes from it.
    h.drop_stones(feet + DVec3::X * 1.3, most);
    h.pump(15);
    let mut items = h.ground_items();
    items.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
    let counts: Vec<_> = items.iter().map(|it| it.1.count).collect();
    assert_eq!(counts, [most, most, most - 3]);
}

/// Report the slowest ticks around a crowd of drops.
#[test]
#[ignore = "a measurement for release builds"]
fn the_cost_of_crowded_drops() {
    for crowd in [Crowd::Full, Crowd::Mixed, Crowd::Aging, Crowd::Waiting] {
        for count in [512, 1024, 1536] {
            let mut h = Harness::item_floor();
            h.crowd(crowd, count);
            let mut times: Vec<_> = (0..40)
                .map(|_| {
                    let start = std::time::Instant::now();
                    h.server.update();
                    start.elapsed()
                })
                .collect();
            times.sort_unstable();
            println!(
                "{crowd:?} {count}: slowest {:.2?}, median {:.2?}",
                times[39], times[20]
            );
        }
    }
}
