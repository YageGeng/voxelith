//! Sow, water and harvest over the real transport, and refuse whatever a client makes up.
use std::time::Duration;

use bevy::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, CellState, DamageCause, Farm, FarmWater,
    Feat, GameMode, HeldSlot::Hotbar, ItemStack, PitTop, Pot,
};
use voxelith_protocol::{
    ChunkData, FarmBatch, FarmView, Interact, InventorySnapshot, MiningTarget,
    PlaceBlock,
};

use voxelith_server::ChunkMap;

use super::harness::{Harness, TestWorld};

impl Harness {
    /// Put new farmland in reach of the only player, with something on it.
    fn field(tier: &str, plant: &str) -> (Self, BlockPos) {
        let mut h = Self::shaft();
        let soil = h.plot();
        h.set(soil, h.id(&format!("base:farmland-{tier}")).into());
        if !plant.is_empty() {
            h.stamp(BlockPos(soil.0 + IVec3::Y), h.id(plant));
        }
        (h, soil)
    }

    /// Read the record of some farmland.
    pub(super) fn farm(&self, soil: BlockPos) -> Farm {
        let farms = &self.layer(soil).farms;
        *farms.get(&soil.local()).expect("a record of the farmland")
    }

    /// Name what the first player holds, with its number.
    fn held(&mut self) -> Option<(String, u16)> {
        let stack = self.player(0).inventory.hotbar[0]?;
        let def = self.content.items.def(stack.item).expect("known item");
        Some((def.code.clone(), stack.count))
    }

    /// Try the same click under every condition that a server has to refuse.
    fn refused(
        &mut self,
        click: impl Fn(&mut Self),
        check: impl Fn(&mut Self),
    ) {
        let spawn = self.spawn;
        self.move_player(spawn.with_x(spawn.x + 11.));
        click(self);
        self.pump(2);
        check(self);
        self.move_player(spawn);
        self.survival().vitals.dead = Some(DamageCause::Fall);
        click(self);
        self.pump(2);
        check(self);
        self.survival().vitals.dead = None;
    }

    /// Let a request reach the server in the very tick in which many hours pass.
    ///
    /// No job had a chance to settle them before.
    fn owing(&mut self, hours: u32, request: impl FnOnce(&mut Self)) {
        request(self);
        self.clients.first_mut().expect("a client").update();
        self.server.world_mut().run_schedule(PreUpdate);
        let now = self.hour();
        self.jump_to(f64::from(now + hours));
    }

    /// Click with whatever is in the hand by now.
    fn use_of(pos: BlockPos, held: Option<ItemStack>) -> impl Fn(&mut Self) {
        move |h| {
            h.send(
                0,
                Interact::builder()
                    .pos(pos)
                    .slot(Hotbar(0))
                    .expected_item(held.map(|stack| stack.item))
                    .build(),
            );
        }
    }

    /// Try a click with a slot that the player no longer has in the hand.
    ///
    /// Only a placement may still name it, because the client has charged it already.
    fn unselected(
        &mut self,
        click: impl Fn(&mut Self),
        check: impl Fn(&mut Self),
    ) {
        self.player(0).inventory.selected = 1;
        click(self);
        self.pump(2);
        check(self);
        self.player(0).inventory.selected = 0;
    }
}

/// One seed goes into one empty field, and nowhere else.
#[test]
fn seeds_need_empty_farmland() {
    let (mut h, soil) = Harness::field("low", "");
    let above = BlockPos(soil.0 + IVec3::Y);
    let seeds = h.in_hand(0, "base:carrot-seeds", 5);
    let sprout = h.id("base:crop-carrot-1");
    let sow = move |h: &mut Harness| {
        let expected_item = Some(seeds.item);
        let slot = Hotbar(0);
        h.send(
            0,
            PlaceBlock::builder()
                .pos(above)
                .face(voxelith_core::Face::Up)
                .slot(slot)
                .expected_item(expected_item)
                .build(),
        );
    };
    h.refused(sow, |h| {
        assert_eq!(h.block(above), BlockId::AIR);
        assert_eq!(h.held().unwrap().1, 5);
        assert!(!h.deeds().feats.contains(&Feat::Sow));
    });
    // Another item in the hand than the client says.
    h.in_hand(0, "base:grain-seeds", 5);
    sow(&mut h);
    h.pump(2);
    assert_eq!(h.block(above), BlockId::AIR);
    // Soil without a hoe is no field, and neither is a taken one.
    h.in_hand(0, "base:carrot-seeds", 5);
    let other = BlockPos(soil.0 + IVec3::Z);
    for ground in ["base:soil-high", "base:sand", "base:granite"] {
        h.stamp(other, h.id(ground));
        h.place(0, BlockPos(other.0 + IVec3::Y), Hotbar(0));
        h.pump(2);
        let found = h.block(BlockPos(other.0 + IVec3::Y));
        assert_eq!(found, BlockId::AIR, "{ground}");
        assert_eq!(h.held().unwrap().1, 5, "{ground}");
    }
    let grown = h.id("base:crop-grain-4");
    h.stamp(above, grown);
    sow(&mut h);
    h.pump(2);
    assert_eq!(h.block(above), grown);
    h.stamp(above, BlockId::AIR);
    // An old crop must not leave its progress to the next one.
    let layer = h.layer_mut(soil);
    layer.farms.get_mut(&soil.local()).unwrap().growth = 0.7;
    // Two requests in the same tick sow once.
    sow(&mut h);
    sow(&mut h);
    h.pump(2);
    assert_eq!(h.block(above), sprout);
    assert_eq!(h.held().unwrap().1, 4);
    assert_eq!(h.farm(soil).growth.to_bits(), 0_f32.to_bits());
    assert!(h.deeds().feats.contains(&Feat::Sow));
    // The view of the client follows the record.
    let told = h.received::<FarmBatch>(0).last().unwrap();
    assert_eq!(
        *told,
        FarmBatch {
            chunk: soil.chunk(),
            farms: vec![(soil.local(), FarmView::from(&h.farm(soil)))],
        }
    );
}

/// Either button brings a ripe crop in, and only that counts for the goal.
#[test]
fn both_buttons_harvest_a_ripe_crop() {
    let (mut h, soil) = Harness::field("medium", "base:crop-carrot-6");
    let above = BlockPos(soil.0 + IVec3::Y);
    let ripe = h.block(above);
    let reap = move |h: &mut Harness| {
        h.send(
            0,
            Interact::builder()
                .pos(above)
                .slot(Hotbar(0))
                .expected_item(None)
                .build(),
        );
    };
    let still = |h: &mut Harness| {
        assert_eq!(h.block(above), ripe);
        assert!(h.drops().is_empty());
    };
    h.refused(reap, still);
    // The second slot is as empty as the first, but nobody has selected the first.
    h.unselected(reap, still);
    // Whatever still grows ignores the click.
    let young = h.id("base:crop-carrot-5");
    h.stamp(above, young);
    reap(&mut h);
    h.pump(2);
    assert_eq!(h.block(above), young);
    h.break_down(above);
    assert!(!h.deeds().feats.contains(&Feat::Harvest));
    h.clear_ground();
    let before = h.drops().len();
    h.stamp(above, ripe);
    // The second click finds nothing left.
    reap(&mut h);
    reap(&mut h);
    h.pump(2);
    assert_eq!(h.block(above), BlockId::AIR);
    let carrots: u16 = h.spilled()[before..]
        .iter()
        .filter(|(code, _)| *code == "base:carrot")
        .map(|(_, count)| count)
        .sum();
    assert!((2..=4).contains(&carrots), "{carrots}");
    assert!(h.deeds().feats.contains(&Feat::Harvest));
    assert!(h.layer(soil).farms.contains_key(&soil.local()));

    let (mut h, soil) = Harness::field("medium", "base:crop-grain-6");
    h.break_down(BlockPos(soil.0 + IVec3::Y));
    assert!(
        h.spilled()
            .iter()
            .any(|(code, _)| *code == "base:grain-ears")
    );
    assert!(h.deeds().feats.contains(&Feat::Harvest));
}

/// Digging the soil away takes the crop along but never pays for the soil.
#[test]
fn a_crop_falls_with_its_field() {
    let (mut h, soil) = Harness::field("medium", "base:crop-grain-6");
    let above = BlockPos(soil.0 + IVec3::Y);
    h.in_hand(0, "base:stone-shovel", 1);
    h.break_down(soil);
    assert_eq!([h.block(soil), h.block(above)], [BlockId::AIR; 2]);
    assert!(!h.layer(soil).farms.contains_key(&soil.local()));
    let spilled = h.spilled();
    assert!(spilled.iter().any(|(code, _)| *code == "base:grain-ears"));
    assert!(!spilled.iter().any(|(code, _)| code.contains("soil")));
}

/// One pot soaks nine fields, and is empty after that.
#[test]
fn a_pot_waters_three_by_three() {
    let (mut h, soil) = Harness::field("low", "base:crop-flax-2");
    let low = h.id("base:farmland-low");
    let cells: Vec<_> = (-2..=1)
        .flat_map(|x| (-1..=2).map(move |z| IVec3::new(x, 0, z)))
        .map(|side| (BlockPos(soil.0 + side), side))
        .collect();
    for &(pos, side) in &cells {
        if side != IVec3::ZERO {
            h.set(pos, low.into());
        }
    }
    let dry =
        |h: &Harness| cells.iter().all(|&(pos, _)| h.farm(pos).moisture < 0.01);
    assert!(dry(&h));
    let water = h.in_hand(0, "base:cooking-pot-water", 1);
    // On the plant or on the soil, both mean the field.
    let above = BlockPos(soil.0 + IVec3::Y);
    let pour = move |h: &mut Harness| {
        h.send(
            0,
            Interact::builder()
                .pos(above)
                .slot(Hotbar(0))
                .expected_item(Some(water.item))
                .build(),
        );
    };
    let still = |h: &mut Harness| {
        assert!(dry(h));
        assert_eq!(h.held().unwrap().0, "base:cooking-pot-water");
    };
    h.refused(pour, still);
    h.unselected(pour, still);
    h.in_hand(0, "base:cooking-pot", 1);
    pour(&mut h);
    h.pump(2);
    assert!(dry(&h), "an empty pot");
    let stone = BlockPos(soil.0 + IVec3::Y * 2);
    h.stamp(stone, h.id("base:granite"));
    h.in_hand(0, "base:cooking-pot-water", 1);
    h.interact(0, stone, Hotbar(0));
    h.pump(2);
    assert_eq!(h.held().unwrap().0, "base:cooking-pot-water", "no field");
    pour(&mut h);
    pour(&mut h);
    h.pump(2);
    assert_eq!(h.held(), Some(("base:cooking-pot".into(), 1)));
    let reply = h.received::<InventorySnapshot>(0).last().unwrap();
    let held = reply.inventory.hotbar[0].unwrap().item;
    assert_eq!(held, h.item("base:cooking-pot"));
    for &(pos, side) in &cells {
        let near = side.abs().max_element() < 2;
        let moisture = h.farm(pos).moisture;
        assert_eq!(moisture > 0.98, near, "{side}: {moisture}");
        assert!(near || moisture < 0.01, "{side}: {moisture}");
    }
}

/// Fresh water in reach fills the pot. The sea fills it with brine, and dry land with nothing.
#[test]
fn water_in_reach_fills_a_pot() {
    let mut h = Harness::shaft();
    let pos = h.plot();
    let fresh = h.id("base:water-fresh");
    let pot = h.in_hand(0, "base:cooking-pot", 1);
    for (code, left) in [
        ("base:granite", "base:cooking-pot"),
        ("base:water-salt", "base:cooking-pot-brine"),
    ] {
        h.stamp(pos, h.id(code));
        h.interact(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!(h.held().unwrap().0, left, "{code}");
    }
    h.in_hand(0, "base:cooking-pot", 1);
    h.stamp(pos, fresh);
    let fill = move |h: &mut Harness| {
        h.send(
            0,
            Interact::builder()
                .pos(pos)
                .slot(Hotbar(0))
                .expected_item(Some(pot.item))
                .build(),
        );
    };
    let still = |h: &mut Harness| {
        assert_eq!(h.held().unwrap().0, "base:cooking-pot");
    };
    h.refused(fill, still);
    h.unselected(fill, still);
    fill(&mut h);
    h.pump(2);
    assert_eq!(h.held(), Some(("base:cooking-pot-water".into(), 1)));
    // The lake is as full as before.
    assert_eq!(h.block(pos), fresh);
}

/// A wild plant comes back after picking, but not after digging it up.
#[test]
fn wild_crops_grow_back_after_picking() {
    let mut h = Harness::shaft();
    // Nobody starves on the way.
    h.player(0).mode = GameMode::Creative;
    let pos = h.plot();
    let [ripe, young] =
        ["base:wild-carrot", "base:wild-carrot-young"].map(|it| h.id(it));
    h.stamp(BlockPos(pos.0 - IVec3::Y), h.id("base:soil-medium-grass"));
    h.stamp(pos, young);
    let hour = h.hour();
    h.layer_mut(pos).tended.insert(pos.local(), hour);
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert!(h.drops().is_empty());
    h.layer_mut(pos).tended.clear();
    h.stamp(pos, ripe);
    h.interact(0, pos, Hotbar(0));
    h.interact(0, pos, Hotbar(0));
    h.pump(2);
    assert_eq!(h.block(pos), young);
    let seeds = |h: &Harness| -> u16 {
        let spilled = h.spilled();
        let seeds = spilled.iter().filter(|(code, _)| code.ends_with("seeds"));
        seeds.map(|(_, count)| count).sum()
    };
    assert!((1..=3).contains(&seeds(&h)), "{}", seeds(&h));
    // Whoever only picks has not harvested a field.
    assert!(!h.deeds().feats.contains(&Feat::Harvest));
    let hour = *h.layer(pos).tended.get(&pos.local()).expect("its hour");
    h.jump_to(f64::from(hour + 143));
    h.pump(40);
    assert_eq!(h.block(pos), young);
    h.jump_to(f64::from(hour + 145));
    h.pump_until(|h| h.block(pos) == ripe, 200);
    h.player(0).mode = GameMode::Survival;
    let before = seeds(&h);
    h.break_down(pos);
    assert_eq!(h.block(pos), BlockId::AIR);
    assert!((1..=3).contains(&(seeds(&h) - before)));
    assert_eq!(h.layer(pos).tended.get(&pos.local()), None);
}

/// A field goes on while the world is closed, and a newcomer hears how it is doing.
#[test]
fn a_field_grows_while_the_world_is_closed() {
    let mut h = Harness::enter(TestWorld::new(), 1);
    h.player(0).mode = GameMode::Creative;
    let soil = h.plot();
    let [above, bank] = [IVec3::Y, IVec3::X].map(|it| BlockPos(soil.0 + it));
    h.set(BlockPos(bank.0 - IVec3::Y), h.id("base:granite").into());
    h.set(bank, h.id("base:water-fresh").into());
    h.set(soil, h.id("base:farmland-high").into());
    h.in_hand(0, "base:grain-seeds", 1);
    h.place(0, above, Hotbar(0));
    h.pump(2);
    let sprout = h.id("base:crop-grain-1");
    assert_eq!(h.block(above), sprout);
    let farm = h.farm(soil);
    assert!(farm.moisture >= 0.75, "{}", farm.moisture);
    let mut h = h.restart();
    let saved = h.farm(soil);
    assert_eq!(saved.nutrients, farm.nutrients);
    assert_eq!(saved.water, farm.water);
    let mut sent = h.received::<ChunkData>(0).iter();
    let sent = sent.rfind(|data| data.pos == soil.chunk()).unwrap();
    let view = sent.farms.get(&soil.local()).copied();
    assert_eq!(view, Some(FarmView::from(&saved)));
    h.clients.clear();
    h.pump(5);
    let h = h.reopen_at(f64::from(farm.settled) + 24. * 6.);
    let plant = h.content.blocks.crop(h.block(above)).expect("a crop");
    assert!(plant.stage(h.block(above)) > Some(0));
    assert_eq!(h.farm(soil).settled, farm.settled + 24 * 6);
}

/// The hours that a field still owes belong to its old crop, not to the new one.
#[test]
fn an_edit_owes_no_hours() {
    // A fallow field gets its seed after five days, which nobody survives without food.
    let (mut h, soil) = Harness::field("high", "");
    h.player(0).mode = GameMode::Creative;
    let above = BlockPos(soil.0 + IVec3::Y);
    h.in_hand(0, "base:carrot-seeds", 1);
    h.owing(120, |h| {
        h.place(0, above, Hotbar(0));
    });
    let sprout = h.id("base:crop-carrot-1");
    let hour = h.hour();
    // Whatever job is still on its way finds nothing left to do either.
    for ticks in [0, 40] {
        h.pump(ticks);
        assert_eq!(h.block(above), sprout);
        let farm = h.farm(soil);
        assert_eq!((farm.growth, farm.damage, farm.settled), (0., 0., hour));
    }

    // Water does not help in the hours before it came.
    let (mut h, soil) = Harness::field("medium", "base:crop-flax-2");
    let above = BlockPos(soil.0 + IVec3::Y);
    let twin = BlockPos(soil.0 + IVec3::Z * 2);
    h.set(twin, h.id("base:farmland-medium").into());
    let plant = h.block(above);
    h.stamp(BlockPos(twin.0 + IVec3::Y), plant);
    // Rain would make them alike.
    let roof = h.id("base:granite");
    for field in [soil, twin] {
        h.stamp(BlockPos(field.0 + IVec3::Y * 3), roof);
    }
    let water = h.in_hand(0, "base:cooking-pot-water", 1);
    h.owing(24, Harness::use_of(above, Some(water)));
    h.pump(40);
    let [wet, dry] = [soil, twin].map(|pos| h.farm(pos));
    assert!(wet.moisture > 0.98 && dry.moisture < 0.01);
    assert_eq!([wet, dry].map(|it| it.growth.to_bits()), [0; 2]);

    // A crop that has become ripe by now is one for the basket, with every tool and hand.
    for dig in [false, true] {
        let (mut h, soil) = Harness::field("high", "base:crop-carrot-5");
        let above = BlockPos(soil.0 + IVec3::Y);
        let layer = h.layer_mut(soil);
        let farm = layer.farms.get_mut(&soil.local()).unwrap();
        (farm.moisture, farm.growth) = (1., 0.99);
        h.owing(3, |h| match dig {
            false => Harness::use_of(above, None)(h),
            true => h.send(0, MiningTarget::from(Some(above))),
        });
        h.pump(3);
        assert_eq!(h.block(above), BlockId::AIR, "{dig}");
        let carrots = h.spilled();
        let carrots = carrots.iter().find(|(code, _)| *code == "base:carrot");
        assert!(carrots.is_some_and(|(_, count)| *count > 1), "{dig}");
        assert!(h.deeds().feats.contains(&Feat::Harvest));
        h.pump(40);
        assert_eq!(h.block(above), BlockId::AIR, "{dig}");
    }
}

/// A full pot waters farmland and its own crop, and goes onto a fire pit that stands there.
#[test]
fn only_a_field_takes_the_water() {
    let (mut h, pit) = Harness::pit_scene(false, 1., false);
    let soil = BlockPos(pit.0 - IVec3::Y);
    h.set(soil, h.id("base:farmland-low").into());
    let water = h.in_hand(0, "base:cooking-pot-water", 1);
    h.interact(0, pit, Hotbar(0));
    h.pump(2);
    let top = h.layer(pit).fires[&pit.local()].top().copied();
    assert_eq!(top, Some(PitTop::Pot(Pot::WATER)));
    assert_eq!(h.held(), None);
    assert!(h.farm(soil).moisture < 0.01);

    // Somebody else has just taken the crop, or something else grows there.
    let (mut h, soil) = Harness::field("low", "base:crop-flax-2");
    let above = BlockPos(soil.0 + IVec3::Y);
    let others = ["base:crop-dead", "base:granite"].map(|code| h.id(code));
    for block in [BlockId::AIR, others[0], others[1]] {
        h.stamp(above, block);
        h.in_hand(0, "base:cooking-pot-water", 1);
        Harness::use_of(above, Some(water))(&mut h);
        h.pump(2);
        assert_eq!(h.held().unwrap().0, "base:cooking-pot-water", "{block:?}");
        assert!(h.farm(soil).moisture < 0.01, "{block:?}");
    }
}

/// Clients and the disk hear once of the fields that a pot has changed, and of no others.
#[test]
fn a_second_pot_changes_nothing() {
    let (mut h, soil) = Harness::field("low", "");
    let cells: Vec<_> = (-1..=1)
        .flat_map(|x| (-1..=1).map(move |z| IVec3::new(x, 0, z)))
        .map(|side| BlockPos(soil.0 + side))
        .collect();
    for &pos in cells.iter().filter(|&&pos| pos != soil) {
        h.set(pos, h.id("base:farmland-low").into());
    }
    // One of them has all the water it can hold.
    let wet = BlockPos(soil.0 + IVec3::X);
    let farms = &mut h.layer_mut(wet).farms;
    let farm = farms.get_mut(&wet.local()).unwrap();
    farm.moisture = 1.;
    farm.stall = None;
    let mut chunks: Vec<_> = cells.iter().map(|pos| pos.chunk()).collect();
    chunks.sort_unstable_by_key(|chunk| chunk.0.to_array());
    chunks.dedup();
    let water = h.in_hand(0, "base:cooking-pot-water", 1);
    for first in [true, false] {
        for &pos in &cells {
            h.layer_mut(pos).dirty = false;
        }
        h.in_hand(0, "base:cooking-pot-water", 1);
        let before = h.received::<FarmBatch>(0).len();
        Harness::use_of(soil, Some(water))(&mut h);
        h.pump(3);
        let sent = &h.received::<FarmBatch>(0)[before..];
        assert_eq!(sent.len(), if first { chunks.len() } else { 0 });
        let mut told: Vec<_> = sent
            .iter()
            .flat_map(|batch| {
                let base = batch.chunk;
                batch.farms.iter().map(move |(index, _)| (base, *index))
            })
            .collect();
        assert!(!told.contains(&(wet.chunk(), wet.local())));
        told.dedup();
        assert_eq!(told.len(), if first { 8 } else { 0 });
        let dirty = |&pos: &BlockPos| h.layer(pos).dirty;
        assert_eq!(cells.iter().any(dirty), first);
        // The water is gone in any case.
        assert_eq!(h.held().unwrap().0, "base:cooking-pot");
    }
}

/// A wild carrot below the snow is as old as one beside it.
#[test]
fn a_buried_plant_takes_no_other_hour() {
    let mut h = Harness::shaft();
    h.player(0).mode = GameMode::Creative;
    let pos = h.plot();
    h.stamp(BlockPos(pos.0 - IVec3::Y), h.id("base:soil-medium-grass"));
    let [ripe, young] =
        ["base:wild-carrot", "base:wild-carrot-young"].map(|it| h.id(it));
    let hour = h.hour();
    let snow = h.id("base:snow-layer-2");
    let index = pos.local();
    let layer = h.layer_mut(pos);
    layer.set_environment(
        index,
        CellState {
            block: snow,
            inner: Some(young),
        },
    );
    layer.tended.insert(index, hour);
    h.jump_to(f64::from(hour + 145));
    h.pump_until(|h| h.cell(pos).occupant() == ripe, 200);
}

/// The fields of a column go to the disk with every edit there, in whatever layer it is.
///
/// A crash would otherwise put the new roof over the hours before it.
#[test]
fn an_edit_saves_the_fields_below() {
    let (mut h, soil) = Harness::field("low", "");
    let roof = BlockPos(soil.0 + IVec3::Y * CHUNK_SIZE);
    assert_ne!(roof.chunk(), soil.chunk());
    h.layer_mut(soil).dirty = false;
    h.set(roof, h.id("base:granite").into());
    assert!(h.layer(soil).dirty);
    // A column without fields has nothing to save besides the edit.
    let other = BlockPos(soil.0 - IVec3::X * CHUNK_SIZE);
    let below = BlockPos(other.0 - IVec3::Y * CHUNK_SIZE);
    h.layer_mut(below).dirty = false;
    h.set(other, h.id("base:granite").into());
    assert!(!h.layer(below).dirty);
}

/// Water that comes or goes changes nothing about the hours before, and everything about
/// the hours after, even in another column that nobody looks at any more.
#[test]
fn water_edits_settle_the_fields_around() {
    let mut h = Harness::shaft();
    // The last cell of one column, with its bank in the next one.
    let mut soil = h.plot();
    soil.0.x |= CHUNK_SIZE - 1;
    let [above, bank] = [IVec3::Y, IVec3::X].map(|it| BlockPos(soil.0 + it));
    assert_ne!(bank.chunk(), soil.chunk());
    let [stone, planks, fresh, salt, field, crop] = [
        "granite",
        "planks",
        "water-fresh",
        "water-salt",
        "farmland-low",
        "crop-carrot-2",
    ]
    .map(|code| h.id(&format!("base:{code}")));
    // No rain falls here.
    h.stamp(BlockPos(soil.0 + IVec3::Y * 3), stone);
    h.stamp(BlockPos(bank.0 - IVec3::Y), stone);
    for (old, new, before, after) in [
        (fresh, stone, FarmWater::Fresh(1), FarmWater::Dry),
        (stone, fresh, FarmWater::Dry, FarmWater::Fresh(1)),
        (stone, salt, FarmWater::Dry, FarmWater::Salt),
        (salt, stone, FarmWater::Salt, FarmWater::Dry),
        (fresh, salt, FarmWater::Fresh(1), FarmWater::Salt),
        (stone, planks, FarmWater::Dry, FarmWater::Dry),
    ] {
        let case = format!("{before:?} to {after:?}");
        h.stamp(soil, BlockId::AIR);
        h.stamp(bank, old);
        h.set(soil, field.into());
        h.stamp(above, crop);
        let start = h.farm(soil);
        assert_eq!(start.water, before, "{case}");
        let hour = h.hour();
        h.jump_to(f64::from(hour + 6));
        h.layer_mut(soil).dirty = false;
        let world = h.server.world_mut();
        assert!(ChunkMap::set_block(world, bank, new));
        let farm = h.farm(soil);
        if new == planks {
            // Only water is worth a look at other columns.
            assert_eq!(farm, start);
            assert!(!h.layer(soil).dirty);
            continue;
        }
        assert_eq!((farm.settled, farm.water), (hour + 6, after), "{case}");
        assert!(h.layer(soil).dirty, "{case}");
        // Dry soil has none to lose, and the water of the bank held the rest.
        assert_eq!(farm.moisture.to_bits(), start.moisture.to_bits(), "{case}");
        let alive = before != FarmWater::Salt;
        assert_eq!(h.block(above) == crop, alive, "{case}");
        // The job of the old water must not come back.
        h.jump_to(f64::from(hour + 7));
        h.pump_until(|h| h.farm(soil).settled == hour + 7, 100);
        let alive = alive && after != FarmWater::Salt;
        assert_eq!(h.block(above) == crop, alive, "{case}");
        assert_eq!(h.farm(soil).water, after, "{case}");
    }
}

/// A seed outlives the salt that was there before it, also on the disk.
#[test]
fn a_filled_up_sea_spares_the_next_seed() {
    let mut h = Harness::enter(TestWorld::new(), 1);
    h.player(0).mode = GameMode::Creative;
    let soil = h.plot();
    let [above, bank] = [IVec3::Y, IVec3::X].map(|it| BlockPos(soil.0 + it));
    let stone = h.id("base:granite");
    h.set(BlockPos(bank.0 - IVec3::Y), stone.into());
    h.set(bank, h.id("base:water-salt").into());
    h.set(soil, h.id("base:farmland-high").into());
    h.set(bank, stone.into());
    h.in_hand(0, "base:grain-seeds", 1);
    h.place(0, above, Hotbar(0));
    h.pump(2);
    let hour = h.farm(soil).settled;
    let mut h = h.restart();
    h.clients.clear();
    h.pump(5);
    let h = h.reopen_at(f64::from(hour) + 3.);
    assert_eq!(h.block(above), h.id("base:crop-grain-1"));
    assert_eq!(h.farm(soil).settled, hour + 3);
}

/// A wild plant pays for the form that it has by now, not for the one that still shows.
#[test]
fn stale_wild_crops_do_not_pay() {
    let ripe_seeds = |h: &Harness| -> u16 {
        let spilled = h.spilled();
        let seeds = spilled.iter().filter(|(code, _)| code.ends_with("seeds"));
        seeds.map(|(_, count)| count).sum()
    };
    // Ripe from the sixth to the fifteenth day after a harvest.
    for (age, ripe_now) in [(359, false), (143, true)] {
        for dig in [None, Some(IVec3::ZERO), Some(IVec3::NEG_Y)] {
            let case = format!("{age} hours, {dig:?}");
            let mut h = Harness::shaft();
            let pos = h.plot();
            let [ripe, young] = ["base:wild-carrot", "base:wild-carrot-young"]
                .map(|it| h.id(it));
            let ground = BlockPos(pos.0 - IVec3::Y);
            h.stamp(ground, h.id("base:sand"));
            h.stamp(pos, if ripe_now { young } else { ripe });
            let picked = h.hour() - age;
            h.layer_mut(pos).tended.insert(pos.local(), picked);
            h.owing(2, |h| match dig {
                None => Harness::use_of(pos, None)(h),
                Some(side) => {
                    h.send(0, MiningTarget::from(Some(BlockPos(pos.0 + side))));
                },
            });
            h.pump(3);
            if let Some(side) = dig {
                assert_eq!(h.block(BlockPos(pos.0 + side)), BlockId::AIR);
            }
            assert_eq!(
                ripe_seeds(&h) > 0,
                ripe_now,
                "{case}: {:?}",
                h.spilled()
            );
        }
    }
}

/// The far half of a bed also pushes a wild plant out in the form that it has by now.
#[test]
fn both_halves_of_a_bed_find_the_present_plant() {
    for (age, ripe_now) in [(359, false), (143, true)] {
        let mut h = Harness::shaft();
        let foot = h.plot();
        h.face(0, h.spawn, 0.);
        let head = BlockPos(foot.0 + IVec3::NEG_Z);
        let shown = if ripe_now { "-young" } else { "" };
        for pos in [foot, head] {
            h.stamp(BlockPos(pos.0 - IVec3::Y), h.id("base:sand"));
            h.stamp(pos, BlockId::AIR);
        }
        h.stamp(head, h.id(&format!("base:wild-carrot{shown}")));
        let picked = h.hour() - age;
        h.layer_mut(head).tended.insert(head.local(), picked);
        h.in_hand(0, "base:hay-bed", 1);
        h.owing(2, |h| {
            h.place(0, foot, Hotbar(0));
        });
        h.pump(3);
        assert_eq!(h.block(head), h.id("base:hay-bed-head"), "{age} hours");
        let seeds = |(code, _): &(&str, u16)| code.ends_with("seeds");
        assert_eq!(h.spilled().iter().any(seeds), ripe_now, "{age} hours");
    }
}

/// Digging stops when something else has taken the place of what the player aimed at.
#[test]
fn digging_spares_what_turned_up_meanwhile() {
    let (mut h, soil) = Harness::field("low", "base:crop-carrot-6");
    let crop = BlockPos(soil.0 + IVec3::Y);
    // Nobody has noticed the sea yet, so the crop dies in the hours that it owes.
    h.stamp(BlockPos(soil.0 + IVec3::X), h.id("base:water-salt"));
    h.owing(2, |h| h.send(0, MiningTarget::from(Some(crop))));
    h.pump(3);
    assert_eq!(h.block(crop), h.id("base:crop-dead"));
    assert_eq!(h.spilled(), []);
}

/// The hours pass over a field even if each tick brings a new one.
#[test]
fn a_field_keeps_up_with_a_fast_clock() {
    let (mut h, soil) = Harness::field("low", "");
    h.player(0).mode = GameMode::Creative;
    let hour = h.hour();
    // A busy machine can need longer for a job, but then a later one is in time. A field that
    // loses its jobs to the clock only falls behind.
    let keeps_up = (hour + 1..=hour + 200).any(|next| {
        h.jump_to(f64::from(next));
        // The time that a job needs, but no tick for its result.
        std::thread::sleep(Duration::from_millis(20));
        next >= hour + 10 && h.farm(soil).settled >= next - 2
    });
    assert!(keeps_up, "{} since {hour}", h.farm(soil).settled);
}

/// No water comes out of a pot that is not there.
#[test]
fn a_missing_pot_waters_nothing() {
    let (mut h, soil) = Harness::field("low", "");
    let mut water = h.in_hand(0, "base:cooking-pot-water", 1);
    water.count = 0;
    h.player(0).inventory.hotbar[0] = Some(water);
    Harness::use_of(soil, Some(water))(&mut h);
    h.pump(2);
    assert!(h.farm(soil).moisture < 0.01);
}
