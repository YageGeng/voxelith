use std::fs;

use bevy::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, CellState, GameMode, LocalIndex, SEA_LEVEL,
};
use voxelith_protocol::{
    BlockBatch, BlockChanged, ChunkData, DroppedItem, MiningTarget, Pause,
    TerrainEvent, TimeSync,
};
use voxelith_server::{ChunkMap, ServerConfig, WorldSave};

use super::harness::{Harness, TestWorld};

impl Harness {
    /// Give a single plant or a lower half a known supporting soil block.
    fn plant(&mut self, pos: BlockPos, code: &str) {
        let soil = self.id("base:soil-medium-grass");
        self.stamp(BlockPos(pos.0 - IVec3::Y), soil);
        self.stamp(pos, self.id(code));
    }

    /// Seed a supported pair at a chosen height independently of worldgen.
    fn double_grass(&mut self, lower: BlockPos) -> BlockPos {
        self.plant(lower, "base:grass-double-lower");
        let upper = BlockPos(lower.0 + IVec3::Y);
        self.stamp(upper, self.id("base:grass-double-upper"));
        upper
    }

    /// Mine one plant and count the bundles of dry grass, the only thing that may fall out.
    fn mow(&mut self, target: BlockPos) -> u16 {
        let before = self.drops().len();
        for aim in [Some(target), None] {
            self.send(0, MiningTarget::from(aim));
            self.pump(2);
        }
        assert_eq!(self.block(target), BlockId::AIR);
        let drops = self.spilled().split_off(before);
        assert!(drops.iter().all(|(code, _)| *code == "base:dry-grass"));
        drops.iter().map(|(_, count)| *count).sum()
    }

    /// Cross the first snowfall through the live worker after a summer admission.
    fn snowy_plot() -> Self {
        let mut h = Self::enter(TestWorld::planted_shore(), 1);
        let tall = h.id("base:grass-tall");
        let lower = h.id("base:grass-double-lower");
        let upper = h.id("base:grass-double-upper");
        assert_eq!(h.shore().cell(TestWorld::TALL), tall.into());
        assert_eq!(h.shore().cell(TestWorld::LOWER), lower.into());
        assert_eq!(h.shore().cell(TestWorld::UPPER), upper.into());
        h.advance_shore_to(TestWorld::LIGHT_SNOW);
        h.buried_depth(TestWorld::TALL, tall);
        h.buried_depth(TestWorld::LOWER, lower);
        h
    }

    /// Check the plant and read the actual snow depth without fixing the weather.
    #[track_caller]
    fn buried_depth(&self, index: LocalIndex, plant: BlockId) -> u8 {
        let cell = self.shore().cell(index);
        assert_eq!(cell.inner, Some(plant));
        let depth = self
            .content
            .blocks
            .def(cell.block)
            .expect("registered snow block")
            .code
            .strip_prefix("base:snow-layer-")
            .expect("snow above plant")
            .parse::<u8>()
            .expect("numeric snow depth");
        assert!(depth > 0);
        depth
    }
}

/// Mining either half takes the other one along, also across the seam between two chunks.
#[test]
fn both_halves_break_together() {
    let mut h = Harness::playing(1);
    let mut seam = Harness::target(h.spawn);
    seam.0.y = SEA_LEVEL - 1;
    for lower in [h.plot(), seam] {
        let upper = BlockPos(lower.0 + IVec3::Y);
        assert_eq!(lower.chunk() == upper.chunk(), lower != seam);
        h.move_player((lower.0 - 2 * IVec3::X).as_dvec3());
        for target in [lower, upper] {
            h.double_grass(lower);
            let before = h.received::<BlockChanged>(0).len();
            h.send(0, MiningTarget::from(Some(target)));
            h.pump(2);
            for pos in [lower, upper] {
                assert_eq!(h.block(pos), BlockId::AIR);
                let cell = BlockId::AIR.into();
                let edits = &h.received::<BlockChanged>(0)[before..];
                assert!(edits.contains(&BlockChanged { pos, cell }));
            }
        }
    }
    assert!(h.drops().is_empty());
}

/// Breaking either half must spill the detached partner's own drop exactly once.
#[test]
fn detaching_either_half_spills_its_drop() {
    let save = TestWorld::with_private_content();
    // Give the two halves distinct, guaranteed drops so a wrong table is observable.
    for (half, item) in [("lower", "stick"), ("upper", "stone")] {
        let path = save
            .0
            .content_root
            .join(format!("base/blocks/grass-double-{half}.json"));
        let mut block: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        block["drops"] =
            serde_json::json!([{"item": item, "count": [1, 1], "chance": 1.0}]);
        fs::write(path, block.to_string()).unwrap();
    }
    let mut h = Harness::enter(save, 1);
    let lower = h.plot();
    let upper = BlockPos(lower.0 + IVec3::Y);
    for (mode, target, detached, items) in [
        (
            GameMode::Survival,
            lower,
            upper,
            ["base:stick", "base:stone"],
        ),
        (
            GameMode::Survival,
            upper,
            lower,
            ["base:stone", "base:stick"],
        ),
        // Creative players get neither, whichever half they break.
        (GameMode::Creative, lower, upper, [""; 2]),
        (GameMode::Creative, upper, lower, [""; 2]),
    ] {
        h.player(0).mode = mode;
        h.double_grass(lower);
        let before = h.drops().len();
        h.send(0, MiningTarget::from(Some(target)));
        h.pump(2);
        assert_eq!(h.block(target), BlockId::AIR);
        assert_eq!(h.block(detached), BlockId::AIR);
        let drops = &h.drops()[before..];
        if mode == GameMode::Creative {
            assert!(drops.is_empty(), "{target:?}");
            continue;
        }
        let [own, passive] = drops else {
            panic!("two drops expected at {target:?}: {drops:?}");
        };
        let found = [own, passive].map(|drop| drop.stack.item);
        assert_eq!(found, items.map(|item| h.item(item)));
        // The passive drop belongs to the partner's cell and must not scatter.
        assert_eq!(passive.pos.floor().as_ivec3(), detached.0);
        assert_eq!(passive.velocity, Vec3::Y);
    }
}

/// Every grass but the shortest is worth a bundle, and a pair of halves is worth two.
#[test]
fn a_knife_cuts_dry_grass() {
    let mut h = Harness::playing(1);
    let lower = h.plot();
    let upper = BlockPos(lower.0 + IVec3::Y);
    let knife = h.in_hand(0, "base:stone-knife", 1);
    for (code, bundles) in [
        ("base:grass-short", 0),
        ("base:grass-medium", 1),
        ("base:grass-tall", 1),
        ("base:bunchgrass", 1),
    ] {
        h.plant(lower, code);
        assert_eq!(h.mow(lower), bundles, "{code}");
    }
    for kind in ["double", "savanna"] {
        for target in [lower, upper] {
            h.plant(lower, &format!("base:grass-{kind}-lower"));
            h.stamp(upper, h.id(&format!("base:grass-{kind}-upper")));
            assert_eq!(h.mow(target), 2, "{kind} at {target:?}");
            assert_eq!(h.block(lower), BlockId::AIR);
            assert_eq!(h.block(upper), BlockId::AIR);
        }
    }
    // Cutting grass never wears the blade.
    assert_eq!(h.player(0).inventory.hotbar[0], Some(knife));
}

/// Dry grass takes a knife in the main hand, and creative players get nothing.
#[test]
fn grass_without_a_knife_is_lost() {
    let mut h = Harness::playing(1);
    let pos = h.plot();
    let [knife, axe, planks] =
        ["base:stone-knife", "base:stone-axe", "base:planks"]
            .map(|code| Some(h.stack(code, 1)));
    for (main, offhand, mode) in [
        (None, None, GameMode::Survival),
        (axe, None, GameMode::Survival),
        (planks, knife, GameMode::Survival),
        (None, knife, GameMode::Survival),
        (knife, None, GameMode::Creative),
    ] {
        let mut player = h.player(0);
        player.mode = mode;
        player.inventory.hotbar[0] = main;
        player.inventory.offhand = offhand;
        h.plant(pos, "base:grass-tall");
        assert_eq!(h.mow(pos), 0, "{main:?} {offhand:?} {mode:?}");
        h.double_grass(pos);
        assert_eq!(h.mow(pos), 0, "{main:?} {offhand:?} {mode:?}");
    }
}

/// Grass that loses its ground or its place is lost, whatever the player holds.
#[test]
fn only_cutting_the_grass_itself_counts() {
    let mut h = Harness::playing(1);
    let pos = h.plot();
    let soil = BlockPos(pos.0 - IVec3::Y);
    h.double_grass(pos);
    let knife = h.in_hand(0, "base:stone-knife", 1);
    h.send(0, MiningTarget::from(Some(soil)));
    h.pump_until(|h| h.block(soil) == BlockId::AIR, 100);
    h.send(0, MiningTarget::from(None));
    h.pump(2);
    assert_eq!(h.block(pos), BlockId::AIR);

    h.plant(pos, "base:grass-tall");
    let planks = h.id("base:planks");
    let slot = h.equip(0, planks);
    h.player(0).inventory.offhand = Some(knife);
    h.place(0, pos, slot);
    h.pump(2);
    assert_eq!(h.block(pos), planks);
    // Only the soil has fallen out.
    let [(code, 1)] = h.spilled()[..] else {
        panic!("{:?}", h.spilled());
    };
    assert_ne!(code, "base:dry-grass");
}

/// A detached single plant vanishes without generating a pickup.
#[test]
fn digging_soil_removes_plant() {
    let mut h = Harness::playing(1);
    let pos = h.plot();
    let soil = BlockPos(pos.0 - IVec3::Y);
    h.plant(pos, "base:grass-medium");
    // Suppress the soil's own reward so only passive drops are observable.
    h.player(0).mode = GameMode::Creative;
    h.send(0, MiningTarget::from(Some(soil)));
    h.pump(2);
    assert_eq!(h.block(soil), BlockId::AIR);
    assert_eq!(h.block(pos), BlockId::AIR);
    assert!(h.drops().is_empty());
    let world = h.server.world_mut();
    assert!(world.query::<&DroppedItem>().iter(world).next().is_none());
}

/// A player can place solid material directly into replaceable grass.
#[test]
fn placing_block_replaces_plant() {
    let mut h = Harness::playing(1);
    let pos = h.plot();
    let planks = h.id("base:planks");
    h.plant(pos, "base:grass-tall");
    // Name the equipped hand explicitly when replacing the plant.
    let slot = h.equip(0, planks);
    h.place(0, pos, slot);
    h.pump(2);
    assert_eq!(h.block(pos), planks);
}

/// A solid top cannot substitute for the upper half's specific partner.
#[test]
fn replacing_lower_with_planks_removes_only_upper() {
    let mut h = Harness::playing(1);
    let lower = h.plot();
    let upper = h.double_grass(lower);
    let planks = h.id("base:planks");
    let slot = h.equip(0, planks);
    h.place(0, lower, slot);
    h.pump(2);
    assert_eq!(h.block(lower), planks);
    assert_eq!(h.block(upper), BlockId::AIR);
}

/// Rewriting a live half must preserve the still-matching pair.
#[test]
fn rewriting_either_half_keeps_the_pair() {
    let mut h = Harness::playing(1);
    let lower = h.plot();
    let upper = h.double_grass(lower);
    let bottom = h.id("base:grass-double-lower");
    let top = h.id("base:grass-double-upper");
    for (pos, block) in [(lower, bottom), (upper, top)] {
        assert!(ChunkMap::set_block(h.server.world_mut(), pos, block));
        assert_eq!(h.block(lower), bottom);
        assert_eq!(h.block(upper), top);
    }
}

/// Removing the upper half clears its hidden partner without mining snow.
#[test]
fn breaking_upper_preserves_snow_but_clears_buried_half() {
    let mut h = Harness::playing(1);
    let lower = h.plot();
    let upper = h.double_grass(lower);
    let snow = h.id("base:snow-layer-1");
    // Seed a buried plant without depending on seasonal simulation.
    let buried = CellState {
        block: snow,
        inner: Some(h.block(lower)),
    };
    h.stamp(lower, buried);
    h.send(0, MiningTarget::from(Some(upper)));
    h.pump(2);
    assert_eq!(h.block(upper), BlockId::AIR);
    assert_eq!(h.cell(lower), CellState::from(snow));
    assert!(h.received::<BlockChanged>(0).contains(&BlockChanged {
        pos: lower,
        cell: snow.into(),
    }));
}

/// Live depth changes and thaw preserve both plants without dirtying the shore.
#[test]
fn seasonal_cycle_buries_and_restores_plants() {
    let mut h = Harness::snowy_plot();
    let tall = h.id("base:grass-tall");
    let lower = h.id("base:grass-double-lower");
    let upper = h.id("base:grass-double-upper");
    let plants = [(TestWorld::TALL, tall), (TestWorld::LOWER, lower)];
    let light = plants.map(|(index, plant)| h.buried_depth(index, plant));
    assert_eq!(h.shore().cell(TestWorld::UPPER), upper.into());
    assert!(!h.shore().dirty);

    h.advance_shore_to(TestWorld::DEEP_SNOW);
    for ((index, plant), depth) in plants.into_iter().zip(light) {
        assert!(h.buried_depth(index, plant) > depth);
    }
    assert_eq!(h.shore().cell(TestWorld::UPPER), upper.into());
    assert!(!h.shore().dirty);

    h.advance_shore_to(TestWorld::THAW);
    for (index, plant) in plants {
        assert_eq!(h.shore().cell(index), plant.into());
    }
    assert_eq!(h.shore().cell(TestWorld::UPPER), upper.into());
    assert!(h.shore().cells.inner.is_empty());
    assert!(!h.shore().dirty);
    assert!(h.received::<BlockChanged>(0).is_empty());
}

/// Mining the exposed half must revoke the hidden partner before a later melt.
#[test]
fn mining_upper_clears_buried_lower() {
    let mut h = Harness::snowy_plot();
    let snow = h.shore().get(TestWorld::LOWER);
    h.shore_edit(TestWorld::UPPER, None);
    assert_eq!(h.shore().get(TestWorld::UPPER), BlockId::AIR);
    assert_eq!(h.shore().cell(TestWorld::LOWER), snow.into());
    assert!(h.received::<BlockChanged>(0).contains(&BlockChanged {
        pos: TestWorld::SHORE.block(TestWorld::LOWER),
        cell: snow.into(),
    }));
    h.advance_shore_to(TestWorld::THAW);
    assert_eq!(h.shore().cell(TestWorld::LOWER), BlockId::AIR.into());
}

/// Removing soil clears hidden plants and propagates through snow to the upper half.
#[test]
fn digging_soil_clears_buried_plant() {
    let mut h = Harness::snowy_plot();
    for index in [TestWorld::TALL, TestWorld::LOWER] {
        let snow = h.shore().get(index);
        let soil = LocalIndex::new(index.xyz().0, 0, 0);
        h.shore_edit(soil, None);
        assert_eq!(h.shore().get(soil), BlockId::AIR);
        assert_eq!(h.shore().cell(index), snow.into());
        assert!(h.received::<BlockChanged>(0).contains(&BlockChanged {
            pos: TestWorld::SHORE.block(index),
            cell: snow.into(),
        }));
    }
    assert_eq!(h.shore().cell(TestWorld::UPPER), BlockId::AIR.into());
}

/// A snow break reveals the plant while retaining this year's snow removal.
#[test]
fn mining_snow_reveals_buried_plant() {
    let mut h = Harness::snowy_plot();
    let plant = h.id("base:grass-tall");
    h.shore_edit(TestWorld::TALL, None);
    assert_eq!(h.shore().cell(TestWorld::TALL), plant.into());
    let offset = &h.shore().env_offsets[&TestWorld::TALL];
    assert_eq!(offset.year, 2);
    assert!(offset.snow > 0.);
    assert!(h.received::<BlockChanged>(0).contains(&BlockChanged {
        pos: TestWorld::SHORE.block(TestWorld::TALL),
        cell: plant.into(),
    }));
}

/// Placement removes the buried plant even after the snow thaws.
#[test]
fn placing_into_snow_clears_buried_plant() {
    let mut h = Harness::snowy_plot();
    let planks = h.id("base:planks");
    h.shore_edit(TestWorld::TALL, Some(planks));
    assert_eq!(h.shore().cell(TestWorld::TALL), planks.into());
    assert!(h.received::<BlockChanged>(0).contains(&BlockChanged {
        pos: TestWorld::SHORE.block(TestWorld::TALL),
        cell: planks.into(),
    }));
    h.advance_shore_to(TestWorld::THAW);
    assert_eq!(h.shore().cell(TestWorld::TALL), planks.into());
}

/// An unrelated edit must preserve buried plants through a save and reload.
#[test]
fn buried_plant_survives_save_and_melts() {
    let mut h = Harness::snowy_plot();
    let buried = h.shore().cell(TestWorld::TALL);
    let other = LocalIndex::new(4, 1, 0);
    let planks = h.id("base:planks");
    assert!(!h.shore().dirty);
    h.shore_edit(other, Some(planks));
    h.unload_shore();
    // Inspect disk before the loader can rematerialize winter from bare grass.
    let disk = h
        .server
        .world()
        .resource::<WorldSave>()
        .load_chunk(TestWorld::SHORE, &h.content)
        .unwrap()
        .unwrap();
    assert_eq!(disk.get(other), planks);
    assert_eq!(disk.cell(TestWorld::TALL), buried);
    let mut h = h.reopen_at(TestWorld::LIGHT_SNOW);
    assert_eq!(h.shore().cell(TestWorld::TALL), buried);
    h.advance_shore_to(TestWorld::THAW);
    let plant = h.id("base:grass-tall");
    assert_eq!(h.shore().cell(TestWorld::TALL), plant.into());
    assert_eq!(h.shore().get(other), planks);
}

/// An older save must not acknowledge an edit that only removed a buried plant.
#[test]
fn replacing_snow_during_save_does_not_resurrect_grass() {
    let mut h = Harness::snowy_plot();
    let pos = TestWorld::SHORE.block(TestWorld::TALL);
    let snow = h.shore().get(TestWorld::TALL);
    let planks = h.id("base:planks");
    let marker = LocalIndex::new(4, 1, 0);
    h.shore_edit(marker, Some(planks));
    h.server.world_mut().resource_mut::<ServerConfig>().pausable = true;
    let slot = h.equip(0, snow);
    h.send(0, Pause(true));
    h.pump(1);
    // Send the replacement on the resume tick, before the first writer poll.
    h.send(0, Pause(false));
    h.place(0, pos, slot);
    h.pump(1);
    assert!(h.received::<TimeSync>(0).last().unwrap().paused);
    assert!(h.shore().cell(TestWorld::TALL).inner.is_some());
    // The shore file already exists, so identify the pause snapshot by its contents.
    let journal = h.save.journal();
    h.pump_until(
        |h| {
            h.server
                .world()
                .resource::<WorldSave>()
                .load_chunk(TestWorld::SHORE, &h.content)
                .unwrap()
                .is_some_and(|chunk| {
                    chunk.get(marker) == planks
                        && chunk.cell(TestWorld::TALL).inner.is_some()
                })
                && !journal.exists()
        },
        300,
    );
    assert_eq!(h.shore().cell(TestWorld::TALL), snow.into());
    assert!(h.shore().dirty);
    h.unload_shore();
    let h = h.reopen_at(TestWorld::THAW);
    assert_eq!(h.shore().cell(TestWorld::TALL), BlockId::AIR.into());
}

/// Publishing the snow before its side effects keeps the wire order authoritative.
#[test]
fn snow_batch_precedes_detachment_of_unsupported_upper() {
    let mut h = Harness::enter(TestWorld::planted_shore(), 1);
    // Force a mismatched upper above single grass without an intervening player edit.
    let above = TestWorld::SHORE.block(LocalIndex::new(2, 2, 0));
    h.stamp(above, h.id("base:grass-double-upper"));
    h.advance_shore_to(TestWorld::LIGHT_SNOW);
    let events = h.received::<TerrainEvent>(0);
    let batch = events.iter().position(|event| matches!(event,
        TerrainEvent::Batch(batch) if batch.chunk == TestWorld::SHORE
            && batch.changes.iter().any(|(index, _)| *index == TestWorld::TALL)
    )).expect("snow at the unsupported plant");
    let detached = events.iter().position(|event| matches!(event,
        TerrainEvent::Edit(change) if change.pos == above && change.cell.block == BlockId::AIR
    )).expect("unsupported upper removed");
    assert!(batch < detached);
    assert_eq!(h.shore().get(above.local()), BlockId::AIR);
}

/// A live subscriber and a new winter arrival must see the same hidden plant.
#[test]
fn batch_carries_buried() {
    let h = Harness::snowy_plot();
    let plant = h.id("base:grass-tall");
    let snow = h.shore().get(TestWorld::TALL);
    let buried = CellState {
        block: snow,
        inner: Some(plant),
    };
    assert!(h.received::<TerrainEvent>(0).iter().any(|event| {
        matches!(event, TerrainEvent::Batch(batch)
            if batch.chunk == TestWorld::SHORE
                && batch.changes.contains(&(TestWorld::TALL, buried)))
    }));
    // The clean layer on disk still has the summer plant. Publication must
    // bury the plant before sending the very first winter snapshot.
    let mut h = h.reopen_at(TestWorld::LIGHT_SNOW);
    let data = h
        .received::<ChunkData>(0)
        .iter()
        .find(|data| data.pos == TestWorld::SHORE)
        .expect("shore snapshot");
    assert_eq!(data.cells.cell(TestWorld::TALL), buried);
    h.advance_shore_to(TestWorld::THAW);
    assert!(h.received::<BlockBatch>(0).iter().any(|batch| {
        batch.chunk == TestWorld::SHORE
            && batch.changes.contains(&(TestWorld::TALL, plant.into()))
    }));
}
