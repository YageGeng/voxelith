use std::{fs, time::Duration};

use bevy::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, CellState, GameMode, LocalIndex, SEA_LEVEL,
};
use voxelith_protocol::{
    BlockBatch, BlockChanged, ChunkData, DroppedItem, MiningTarget,
    PROTOCOL_VERSION, Pause, TerrainEvent, TimeSync,
};
use voxelith_server::{ChunkMap, ServerConfig, WorldClock, WorldSave};

use super::harness::{Harness, TestWorld};

impl Harness {
    /// Keep each plot within reach but clear of the player's body.
    fn plot(&self) -> BlockPos {
        BlockPos(Self::target(self.spawn).0 + 2 * IVec3::X)
    }

    /// Give a single plant or a lower half a known supporting soil block.
    fn plant(&mut self, pos: BlockPos, code: &str) {
        let soil = self
            .content
            .blocks
            .id("base:soil-medium-grass")
            .expect("plot soil");
        self.stamp(BlockPos(pos.0 - IVec3::Y), soil);
        self.stamp(pos, self.content.blocks.id(code).expect("plot plant"));
    }

    /// Seed a supported pair at a chosen height independently of worldgen.
    fn double_grass(&mut self, lower: BlockPos) -> BlockPos {
        self.plant(lower, "base:grass-double-lower");
        let upper = BlockPos(lower.0 + IVec3::Y);
        self.stamp(
            upper,
            self.content
                .blocks
                .id("base:grass-double-upper")
                .expect("upper half"),
        );
        upper
    }

    /// Check both the authoritative cells and the edits sent for this break.
    fn mine_grass_pair(&mut self, lower: BlockPos, target: BlockPos) {
        let upper = self.double_grass(lower);
        let before = self.received::<BlockChanged>(0).len();
        self.send(0, MiningTarget(Some(target)));
        self.pump(2);
        let edits = self
            .received::<BlockChanged>(0)
            .get(before..)
            .expect("retained edit history");
        for pos in [lower, upper] {
            assert_eq!(self.layer(pos).get(pos.local()), BlockId::AIR);
            assert!(edits.contains(&BlockChanged {
                pos,
                block: BlockId::AIR,
            }));
        }
        assert!(self.drops().is_empty());
    }

    /// Cross the first snowfall through the live worker after a summer admission.
    fn snowy_plot() -> Self {
        let mut h = Self::at_lake(TestWorld::planted_shore());
        let blocks = &h.content.blocks;
        let tall = blocks.id("base:grass-tall").expect("tall grass");
        let lower = blocks.id("base:grass-double-lower").expect("lower half");
        let upper = blocks.id("base:grass-double-upper").expect("upper half");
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
        assert_eq!(cell.buried, Some(plant));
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

    /// Drive both snow burial and lake freezing through the live hourly worker.
    pub(super) fn advance_shore_to(&mut self, hour: f64) {
        let before = self.received::<BlockBatch>(0).len();
        let world = self.server.world_mut();
        let clock = world.resource::<WorldClock>();
        // Land inside the target hour to avoid rounding back across its boundary.
        let seconds = (hour + 0.25 - clock.time().total_hours)
            / clock.calendar().game_hours_per_real_second();
        world
            .resource_mut::<Time<Fixed>>()
            .advance_by(Duration::from_secs_f64(seconds));
        world.run_schedule(FixedUpdate);
        self.pump_until(
            |h| {
                h.received::<BlockBatch>(0)
                    .iter()
                    .skip(before)
                    .any(|batch| batch.chunk == TestWorld::SHORE)
            },
            300,
        );
    }
}

/// Losing the lower half detaches the upper half immediately.
#[test]
fn breaking_lower_removes_upper() {
    let mut h = Harness::playing(1);
    let lower = h.plot();
    h.mine_grass_pair(lower, lower);
}

/// Mining the upper half also removes its otherwise supported partner.
#[test]
fn breaking_upper_removes_lower() {
    let mut h = Harness::playing(1);
    let lower = h.plot();
    h.mine_grass_pair(lower, BlockPos(lower.0 + IVec3::Y));
}

/// Both edit directions must find the partner in the adjacent chunk.
#[test]
fn pair_breaks_across_layer_seam() {
    let mut h = Harness::playing(1);
    let mut lower = Harness::target(h.spawn);
    lower.0.y = SEA_LEVEL - 1;
    let upper = BlockPos(lower.0 + IVec3::Y);
    assert_ne!(lower.chunk(), upper.chunk());
    h.move_player((lower.0 - 2 * IVec3::X).as_dvec3());
    for target in [lower, upper] {
        h.mine_grass_pair(lower, target);
    }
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
    let mut h = Harness::open(save, 1);
    h.hello(0, PROTOCOL_VERSION);
    h.pump_until(
        |h| h.received::<ChunkData>(0).len() == Harness::chunks_for(1),
        300,
    );
    // Creative mining suppresses the targeted half's own reward.
    h.player(0).mode = GameMode::Creative;
    let lower = h.plot();
    let upper = BlockPos(lower.0 + IVec3::Y);
    for (target, detached, item) in
        [(lower, upper, "base:stone"), (upper, lower, "base:stick")]
    {
        h.double_grass(lower);
        let before = h.drops().len();
        h.send(0, MiningTarget(Some(target)));
        h.pump(2);
        let drops = &h.drops()[before..];
        assert_eq!(drops.len(), 1, "detached {detached:?}");
        assert_eq!(drops[0].stack.item, h.content.items.id(item).unwrap());
        // The passive drop belongs to the partner's cell and must not scatter.
        assert_eq!(drops[0].pos.floor().as_ivec3(), detached.0);
        assert_eq!(drops[0].velocity, Vec3::Y);
        assert_eq!(h.layer(detached).get(detached.local()), BlockId::AIR);
    }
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
    h.send(0, MiningTarget(Some(soil)));
    h.pump(2);
    assert_eq!(h.layer(soil).get(soil.local()), BlockId::AIR);
    assert_eq!(h.layer(pos).get(pos.local()), BlockId::AIR);
    assert!(h.drops().is_empty());
    let world = h.server.world_mut();
    assert!(world.query::<&DroppedItem>().iter(world).next().is_none());
}

/// A player can place solid material directly into replaceable grass.
#[test]
fn placing_block_replaces_plant() {
    let mut h = Harness::playing(1);
    let pos = h.plot();
    let planks = h.content.blocks.id("base:planks").unwrap();
    h.plant(pos, "base:grass-tall");
    // Name the equipped hand explicitly when replacing the plant.
    let slot = h.equip(0, planks);
    h.place(0, pos, slot);
    h.pump(2);
    assert_eq!(h.layer(pos).get(pos.local()), planks);
}

/// A solid top cannot substitute for the upper half's specific partner.
#[test]
fn replacing_lower_with_planks_removes_only_upper() {
    let mut h = Harness::playing(1);
    let lower = h.plot();
    let upper = h.double_grass(lower);
    let planks = h.content.blocks.id("base:planks").unwrap();
    let slot = h.equip(0, planks);
    h.place(0, lower, slot);
    h.pump(2);
    assert_eq!(h.layer(lower).get(lower.local()), planks);
    assert_eq!(h.layer(upper).get(upper.local()), BlockId::AIR);
}

/// Rewriting a live half must preserve the still-matching pair.
#[test]
fn rewriting_either_half_keeps_the_pair() {
    let mut h = Harness::playing(1);
    let lower = h.plot();
    let upper = h.double_grass(lower);
    let bottom = h.content.blocks.id("base:grass-double-lower").unwrap();
    let top = h.content.blocks.id("base:grass-double-upper").unwrap();
    for (pos, block) in [(lower, bottom), (upper, top)] {
        assert!(ChunkMap::set_block(h.server.world_mut(), pos, block));
        assert_eq!(h.layer(lower).get(lower.local()), bottom);
        assert_eq!(h.layer(upper).get(upper.local()), top);
    }
}

/// Removing the upper half clears its hidden partner without mining snow.
#[test]
fn breaking_upper_preserves_snow_but_clears_buried_half() {
    let mut h = Harness::playing(1);
    let lower = h.plot();
    let upper = h.double_grass(lower);
    let snow = h.content.blocks.id("base:snow-layer-1").unwrap();
    // Seed a buried plant without depending on seasonal simulation.
    let buried = CellState {
        block: snow,
        buried: Some(h.layer(lower).get(lower.local())),
    };
    h.stamp_cell(lower, buried);
    h.send(0, MiningTarget(Some(upper)));
    h.pump(2);
    assert_eq!(h.layer(upper).get(upper.local()), BlockId::AIR);
    assert_eq!(h.layer(lower).cell(lower.local()), CellState::from(snow));
    assert!(h.received::<BlockChanged>(0).contains(&BlockChanged {
        pos: lower,
        block: snow,
    }));
}

/// Live depth changes and thaw preserve both plants without dirtying the shore.
#[test]
fn seasonal_cycle_buries_and_restores_plants() {
    let mut h = Harness::snowy_plot();
    let tall = h.content.blocks.id("base:grass-tall").unwrap();
    let lower = h.content.blocks.id("base:grass-double-lower").unwrap();
    let upper = h.content.blocks.id("base:grass-double-upper").unwrap();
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
    assert!(h.shore().buried.is_empty());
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
        block: snow,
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
            block: snow,
        }));
    }
    assert_eq!(h.shore().cell(TestWorld::UPPER), BlockId::AIR.into());
}

/// A snow break reveals the plant while retaining this year's snow removal.
#[test]
fn mining_snow_reveals_buried_plant() {
    let mut h = Harness::snowy_plot();
    let plant = h.content.blocks.id("base:grass-tall").unwrap();
    h.shore_edit(TestWorld::TALL, None);
    assert_eq!(h.shore().cell(TestWorld::TALL), plant.into());
    let offset = &h.shore().env_offsets[&TestWorld::TALL];
    assert_eq!(offset.year, 2);
    assert!(offset.snow > 0.);
    assert!(h.received::<BlockChanged>(0).contains(&BlockChanged {
        pos: TestWorld::SHORE.block(TestWorld::TALL),
        block: plant,
    }));
}

/// Placement removes the buried plant even after the snow thaws.
#[test]
fn placing_into_snow_clears_buried_plant() {
    let mut h = Harness::snowy_plot();
    let planks = h.content.blocks.id("base:planks").unwrap();
    h.shore_edit(TestWorld::TALL, Some(planks));
    assert_eq!(h.shore().cell(TestWorld::TALL), planks.into());
    assert!(h.received::<BlockChanged>(0).contains(&BlockChanged {
        pos: TestWorld::SHORE.block(TestWorld::TALL),
        block: planks,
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
    let planks = h.content.blocks.id("base:planks").unwrap();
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
    let plant = h.content.blocks.id("base:grass-tall").unwrap();
    assert_eq!(h.shore().cell(TestWorld::TALL), plant.into());
    assert_eq!(h.shore().get(other), planks);
}

/// An older save must not acknowledge an edit that only removed a buried plant.
#[test]
fn replacing_snow_during_save_does_not_resurrect_grass() {
    let mut h = Harness::snowy_plot();
    let pos = TestWorld::SHORE.block(TestWorld::TALL);
    let snow = h.shore().get(TestWorld::TALL);
    let planks = h.content.blocks.id("base:planks").unwrap();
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
    assert!(h.shore().cell(TestWorld::TALL).buried.is_some());
    // The shore file already exists, so identify the pause snapshot by its contents.
    let journal = h.save.0.world_dir.join("journal.bin");
    h.pump_until(
        |h| {
            h.server
                .world()
                .resource::<WorldSave>()
                .load_chunk(TestWorld::SHORE, &h.content)
                .unwrap()
                .is_some_and(|chunk| {
                    chunk.get(marker) == planks
                        && chunk.cell(TestWorld::TALL).buried.is_some()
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
    let mut h = Harness::at_lake(TestWorld::planted_shore());
    // Force a mismatched upper above single grass without an intervening player edit.
    let above = TestWorld::SHORE.block(LocalIndex::new(2, 2, 0));
    h.stamp(
        above,
        h.content.blocks.id("base:grass-double-upper").unwrap(),
    );
    h.advance_shore_to(TestWorld::LIGHT_SNOW);
    let events = h.received::<TerrainEvent>(0);
    let batch = events.iter().position(|event| matches!(event,
        TerrainEvent::Batch(batch) if batch.chunk == TestWorld::SHORE
            && batch.changes.iter().any(|(index, _)| *index == TestWorld::TALL)
    )).expect("snow at the unsupported plant");
    let detached = events.iter().position(|event| matches!(event,
        TerrainEvent::Edit(change) if change.pos == above && change.block == BlockId::AIR
    )).expect("unsupported upper removed");
    assert!(batch < detached);
    assert_eq!(h.shore().get(above.local()), BlockId::AIR);
}

/// A live subscriber and a new winter arrival must see the same hidden plant.
#[test]
fn batch_carries_buried() {
    let h = Harness::snowy_plot();
    let plant = h.content.blocks.id("base:grass-tall").unwrap();
    let snow = h.shore().get(TestWorld::TALL);
    let buried = CellState {
        block: snow,
        buried: Some(plant),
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
    assert_eq!(data.storage.get(TestWorld::TALL), snow);
    assert_eq!(data.buried.get(&TestWorld::TALL), Some(&plant));
    h.advance_shore_to(TestWorld::THAW);
    assert!(h.received::<BlockBatch>(0).iter().any(|batch| {
        batch.chunk == TestWorld::SHORE
            && batch.changes.contains(&(TestWorld::TALL, plant.into()))
    }));
}
