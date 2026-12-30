use std::fs;

use bevy::math::{DVec3, IVec3};
use serde_json::json;
use voxelith_climate::CalendarConfig;
use voxelith_core::{
    BlockId, BlockPos, CellNote, Chunk, Coals, GameMode, LocalIndex, PitTop,
};
use voxelith_protocol::{BlockBatch, BlockChanged, ChunkData};
use voxelith_server::{ChunkMap, WorldRules};

use super::harness::{Harness, TestWorld};

impl TestWorld {
    /// Load private attachment definitions without depending on bundled biomes.
    fn with_attachments() -> Self {
        let save = Self::with_private_content();
        // Give the pad and vine inventory forms so placement uses real slot checks.
        for (code, mut block) in [
            (
                "test-stack",
                json!({
                    "solid": true, "no_item": true,
                    "shape": {"boxes": [[1, 0, 1, 15, 16, 15]]},
                    "support": {"below": ["base:sand", "base:test-stack"]},
                    "textures": {"all": "block/granite"}
                }),
            ),
            (
                "test-leaves",
                json!({
                    "solid": true, "no_item": true,
                    "textures": {"all": "leaves/oak_cube"}
                }),
            ),
            (
                "test-vine",
                json!({
                    "solid": false, "replaceable": true,
                    "shape": {"plant": [2, 0, 2, 14, 16, 14]},
                    "support": "above", "models": ["vine-1"]
                }),
            ),
            (
                "test-pad",
                json!({
                    "solid": false, "replaceable": true,
                    "shape": {"plant": [0, 0, 0, 16, 1, 16]},
                    "support": {"below": ["base:water-fresh", "base:lake-ice"]},
                    "models": ["lily-pad-1"]
                }),
            ),
        ] {
            let fields = block.as_object_mut().expect("block object");
            fields.insert("code".into(), code.into());
            fields.insert("drops".into(), json!([]));
            fs::write(
                save.0.content_root.join(format!("base/blocks/{code}.json")),
                block.to_string(),
            )
            .expect("write attachment fixture");
        }
        save
    }
}

impl Harness {
    /// Save only the anchor layer, leaving its neighbour to the current generator.
    fn with_saved_anchor(
        seed: i64,
        plant: BlockPos,
        anchor: BlockPos,
        replacement: &str,
    ) -> Self {
        let mut save = TestWorld::new();
        save.0.creation =
            Some(WorldRules::for_directory(&save.0.world_dir, seed));
        let mut h = Self::open(save, 1);
        assert_ne!(plant.chunk(), anchor.chunk());
        let column = h.generator().generate_column(plant.column());
        // Move the original layer into the fixture without copying its palette.
        let layer = anchor.chunk().0.y.cast_unsigned() as usize;
        let mut saved =
            Chunk::from(column.into_iter().nth(layer).expect("anchor layer"));
        saved.set_edited(anchor.local(), h.id(replacement));
        h.save.write_chunk(anchor.chunk(), &saved, &h.content);
        h.admit();
        h.move_player(plant.0.as_dvec3() + DVec3::new(0., 4., 2.));
        h.pump_until(
            |h| {
                h.received::<ChunkData>(0)
                    .iter()
                    .any(|c| c.pos == plant.chunk())
            },
            400,
        );
        h
    }

    /// Seed a stack, a canopy and a floating pad before admitting the player.
    fn attachment_shore() -> Self {
        let save = TestWorld::with_attachments();
        // Keep the second water cell and the stone at x=2 free for placement.
        let mut plot = vec![
            (LocalIndex::new(0, 1, 0), "base:test-pad"),
            (LocalIndex::new(3, 0, 0), "base:sand"),
            // A solid cover must continue to shield the water below it.
            (LocalIndex::new(8, 0, 0), "base:water-fresh"),
            (LocalIndex::new(8, 1, 0), "base:granite"),
        ];
        for y in 1..=3 {
            plot.push((LocalIndex::new(3, y, 0), "base:test-stack"));
        }
        for x in 3..=5 {
            plot.push((LocalIndex::new(x, 5, 0), "base:test-leaves"));
        }
        for y in 1..=4 {
            plot.push((LocalIndex::new(4, y, 0), "base:test-vine"));
        }
        Self::enter(
            save.lake(TestWorld::SUMMER, Some(&plot), Some(GameMode::Creative)),
            1,
        )
    }
}

/// A saved rock at y=159 must invalidate the generated pad before its first snapshot.
#[test]
fn mixed_seam_removes_lily_pad_over_saved_granite() {
    let pad = BlockPos(IVec3::new(545, 160, 21219));
    let below = BlockPos(pad.0 - IVec3::Y);
    let h = Harness::with_saved_anchor(2, pad, below, "base:granite");
    let raw = h.generator().generate_column(pad.column());
    assert_eq!(raw[5].get(pad.local()), h.id("base:lily-pad"));
    let snapshot = h
        .received::<ChunkData>(0)
        .iter()
        .find(|c| c.pos == pad.chunk())
        .unwrap();
    assert_eq!(snapshot.cells.get(pad.local()), BlockId::AIR);
    assert_eq!(h.block(below), h.id("base:granite"));
}

/// Removing only a saved canopy must clear the generated chain below the seam.
#[test]
fn mixed_seam_removes_vine_tail_below_saved_air() {
    let vine = BlockPos(IVec3::new(-9888, 191, 11313));
    let leaf = BlockPos(vine.0 + IVec3::Y);
    let h = Harness::with_saved_anchor(0, vine, leaf, "core:air");
    let raw = h.generator().generate_column(vine.column());
    let snapshot = h
        .received::<ChunkData>(0)
        .iter()
        .find(|c| c.pos == vine.chunk())
        .unwrap();
    for dy in 0..4 {
        let index = BlockPos(vine.0 - IVec3::Y * dy).local();
        assert_eq!(raw[5].get(index), h.id("base:vine"));
        assert_eq!(snapshot.cells.get(index), BlockId::AIR);
    }
}

/// Keep saved things that yield items over regenerated air, but none of the plants.
#[test]
fn mixed_seam_preserves_loaded_pit_and_container() {
    use voxelith_core::{Blank, CHUNK_LAYERS, ChestSlots, FireState, Pattern};

    // The bundled chest is independent, but a pack can require a floor for it.
    // It can also keep a raw piece or a pot from yielding anything.
    let save = TestWorld::with_private_content();
    for (name, key, value) in [
        ("chest", "support", json!("below")),
        ("flowerpot-raw", "drops", json!([])),
        ("flowerpot", "drops", json!([])),
    ] {
        let file = format!("base/blocks/{name}.json");
        let file = save.0.content_root.join(file);
        let mut def: serde_json::Value =
            serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        def[key] = value;
        fs::write(file, def.to_string()).unwrap();
    }
    let mut h = Harness::open(save, 1);
    let mut layer = BlockPos::from(h.spawn).chunk();
    layer.0.y = CHUNK_LAYERS - 1;
    let [pit, chest, fern] = [1, 2, 3].map(|x| LocalIndex::new(x, 0, 1));
    // Seasonal ice returns below a blank or a shell only after the seam has been repaired.
    let [blank, shell] = [4, 5].map(|x| LocalIndex::new(x, 0, 1));
    // Grass yields something to a knife only.
    let grass = LocalIndex::new(6, 0, 1);
    // A kiln has no drops of its own, but holds a piece under its materials.
    let kiln = LocalIndex::new(7, 0, 1);
    // A pot keeps its flower, but a wild one goes although players can pick it.
    let [pot, wild] = [8, 9].map(|x| LocalIndex::new(x, 0, 1));
    let planted = h.holding("base:flowerpot", Some("base:flower-poppy"));
    let covered = h.holding("base:kiln-grass", Some("base:flowerpot-raw"));
    let work = Blank {
        output: h.item("base:stone-axe-head"),
        layer: 0,
        voxels: Pattern::WHOLE,
    };
    let [pit_id, chest_id, fern_id, blank_id, shell_id] = [
        "base:fire-pit",
        "base:chest",
        "base:fern",
        "base:stone-blank",
        "base:seashell-conch",
    ]
    .map(|code| h.id(code));
    let fire = h.raw_pit(3.);
    let FireState::Pit(Coals {
        top: Some(PitTop::Rack(rack)),
        ..
    }) = fire
    else {
        unreachable!()
    };
    let mut slots = ChestSlots::default();
    slots.0[0] = Some(rack.stack);
    let mut saved = Chunk::uniform(BlockId::AIR);
    saved.set_edited(pit, pit_id);
    saved.set_edited(chest, chest_id);
    saved.set_edited(fern, fern_id);
    saved.set_edited(grass, h.id("base:grass-tall"));
    saved.fires.insert(pit, fire);
    saved.chests.insert(chest, slots);
    saved.set_edited(blank, blank_id);
    saved.notes.insert(blank, CellNote::Blank(work));
    saved.set_edited(shell, shell_id);
    saved.set_edited(kiln, covered);
    saved.set_edited(pot, planted);
    saved.set_edited(wild, h.id("base:flower-poppy"));
    saved.saved_time = CalendarConfig::default()
        .new_world_in(Default::default())
        .total_hours;
    h.save.write_chunk(layer, &saved, &h.content);
    h.admit();

    let below = BlockPos(layer.block(pit).0 - IVec3::Y);
    assert_eq!(h.block(below), BlockId::AIR);
    let loaded = h.layer(layer.block(pit));
    assert_eq!(loaded.get(fern), BlockId::AIR);
    assert_eq!(loaded.get(grass), BlockId::AIR);
    assert_eq!(loaded.get(pit), pit_id);
    assert_eq!(loaded.fires.get(&pit), Some(&fire));
    assert_eq!(loaded.get(chest), chest_id);
    assert_eq!(loaded.chests.get(&chest), Some(&slots));
    assert_eq!(loaded.get(blank), blank_id);
    assert_eq!(loaded.blank(blank).as_ref(), Some(&work));
    assert_eq!(loaded.get(shell), shell_id);
    assert_eq!(loaded.cell(kiln), covered);
    assert_eq!(loaded.cell(pot), planted);
    assert_eq!(loaded.get(wild), BlockId::AIR);
    assert!(h.drops().is_empty());

    // A slab still lacks a full top. The live edit must now spill the rack exactly once.
    let slab = h.id("base:slab-planks");
    assert!(ChunkMap::set_block(h.server.world_mut(), below, slab));
    h.pump(2);
    assert_eq!(h.layer(layer.block(pit)).get(pit), BlockId::AIR);
    assert_eq!(
        h.drops().iter().filter(|d| d.stack == rack.stack).count(),
        1
    );
}

/// Losing the sand must clear every block supported by the stack below it.
#[test]
fn stack_detaches_upward_when_base_removed() {
    let mut h = Harness::attachment_shore();
    let stack = h.id("base:test-stack");
    // The inset stack has no full top face. Its own ID must still support it.
    let bottom = TestWorld::SHORE.block(LocalIndex::new(3, 1, 0));
    assert!(ChunkMap::set_block(h.server.world_mut(), bottom, stack));
    for y in 1..=3 {
        assert_eq!(h.shore().get(LocalIndex::new(3, y, 0)), stack);
    }
    h.shore_edit(LocalIndex::new(3, 0, 0), None);
    for y in 0..=3 {
        assert_eq!(h.shore().get(LocalIndex::new(3, y, 0)), BlockId::AIR);
    }
}

/// Adjacent canopy leaves cannot suspend a chain after its own anchor is gone.
#[test]
fn vine_chain_detaches_below_removed_leaves() {
    let mut h = Harness::attachment_shore();
    let leaves = h.id("base:test-leaves");
    let vine = h.id("base:test-vine");
    for y in 1..=4 {
        assert_eq!(h.shore().get(LocalIndex::new(4, y, 0)), vine);
    }
    h.shore_edit(LocalIndex::new(4, 5, 0), None);
    for y in 1..=5 {
        let index = LocalIndex::new(4, y, 0);
        assert_eq!(h.shore().get(index), BlockId::AIR);
        assert!(h.received::<BlockChanged>(0).contains(&BlockChanged {
            pos: TestWorld::SHORE.block(index),
            cell: BlockId::AIR.into(),
        }));
    }
    for x in [3, 5] {
        assert_eq!(h.shore().get(LocalIndex::new(x, 5, 0)), leaves);
    }
    assert!(h.drops().is_empty());
}

/// The vine above a cut still hangs from leaves while the tail loses support.
#[test]
fn vine_chain_middle_removal_detaches_lower_part_only() {
    let mut h = Harness::attachment_shore();
    let vine = h.id("base:test-vine");
    h.shore_edit(LocalIndex::new(4, 3, 0), None);
    assert_eq!(h.shore().get(LocalIndex::new(4, 4, 0)), vine);
    for y in 1..=3 {
        assert_eq!(h.shore().get(LocalIndex::new(4, y, 0)), BlockId::AIR);
    }
}

/// Publish ice beneath a saved pad in the first winter snapshot, before any hourly tick.
#[test]
fn winter_load_freezes_water_under_lily_pad() {
    let lake = LocalIndex::new(0, 0, 0);
    let pad = LocalIndex::new(0, 1, 0);
    // The shore fixture saves liquid water, so only materialization can freeze it.
    let world = TestWorld::with_attachments().lake(
        TestWorld::WINTER,
        Some(&[(pad, "base:test-pad")]),
        Some(GameMode::Creative),
    );
    let h = Harness::enter(world, 1);
    let snapshot = h
        .received::<ChunkData>(0)
        .iter()
        .find(|data| data.pos == TestWorld::SHORE)
        .expect("first winter shore snapshot");
    let ice = h.id("base:lake-ice");
    let lily = h.id("base:test-pad");
    assert_eq!(snapshot.cells.get(lake), ice);
    assert_eq!(snapshot.cells.get(pad), lily);
    assert_eq!(h.shore().get(lake), ice);
    assert_eq!(h.shore().get(pad), lily);
    assert!(h.received::<BlockBatch>(0).is_empty());
    assert!(h.received::<BlockChanged>(0).is_empty());
}

/// Require the water under the pad itself to freeze and thaw in live batches.
#[test]
fn lily_pad_survives_freeze_and_thaw() {
    let mut h = Harness::attachment_shore();
    let lake = LocalIndex::new(0, 0, 0);
    let pad = LocalIndex::new(0, 1, 0);
    let water = h.id("base:water-fresh");
    let ice = h.id("base:lake-ice");
    let lily = h.id("base:test-pad");
    assert_eq!(h.shore().get(lake), water);
    assert_eq!(h.shore().get(pad), lily);
    let winter = TestWorld::WINTER + CalendarConfig::default().hours_per_year();
    for (hour, expected) in [(winter, ice), (TestWorld::THAW, water)] {
        let before = h.received::<BlockBatch>(0).len();
        h.advance_shore_to(hour);
        // The adjacent bare cell distinguishes a warm winter from a masked pad.
        assert_eq!(h.shore().get(LocalIndex::new(1, 0, 0)), expected);
        assert_eq!(h.shore().get(LocalIndex::new(8, 0, 0)), water);
        assert_eq!(h.shore().get(lake), expected);
        assert_eq!(h.shore().get(pad), lily);
        assert!(h.received::<BlockBatch>(0)[before..].iter().any(|batch| {
            batch.chunk == TestWorld::SHORE
                && batch.changes.contains(&(lake, expected.into()))
        }));
        assert!(!h.shore().dirty);
    }
}

/// A live thaw must also release a vine in the layer just below the lake.
#[test]
fn thaw_detaches_vine_across_layer_seam() {
    let mut h = Harness::attachment_shore();
    let lake = TestWorld::SHORE.block(LocalIndex::new(1, 0, 0));
    let below = BlockPos(lake.0 - IVec3::Y);
    assert_ne!(lake.chunk(), below.chunk());
    h.advance_shore_to(
        TestWorld::WINTER + CalendarConfig::default().hours_per_year(),
    );
    assert_eq!(h.shore().get(lake.local()), h.id("base:lake-ice"));
    h.stamp(below, h.id("base:test-vine"));

    h.advance_shore_to(TestWorld::THAW);
    assert_eq!(h.shore().get(lake.local()), h.id("base:water-fresh"));
    assert_eq!(h.block(below), BlockId::AIR);
    assert!(h.received::<BlockChanged>(0).contains(&BlockChanged {
        pos: below,
        cell: BlockId::AIR.into(),
    }));
}

/// Reject unsupported placement before charging and accept each valid neighbor.
#[test]
fn placement_requires_attachment() {
    let mut h = Harness::attachment_shore();
    h.player(0).mode = GameMode::Survival;
    // Granite below and air above provide neither a pond nor a ceiling.
    let invalid = LocalIndex::new(2, 1, 0);
    for (code, valid) in [
        ("base:test-pad", LocalIndex::new(1, 1, 0)),
        ("base:test-vine", LocalIndex::new(5, 4, 0)),
    ] {
        let block = h.id(code);
        // Reuse the same equipped hand after an unsupported placement is rejected.
        let slot = h.equip(0, block);
        let before = h.received::<BlockChanged>(0).len();
        h.place(0, TestWorld::SHORE.block(invalid), slot);
        h.pump(2);
        assert_eq!(h.received::<BlockChanged>(0).len(), before);
        assert_eq!(h.shore().get(invalid), BlockId::AIR);
        assert!(h.player(0).inventory.hotbar[0].is_some());

        h.place(0, TestWorld::SHORE.block(valid), slot);
        h.pump(2);
        assert_eq!(h.shore().get(valid), block, "{code}");
        assert!(h.player(0).inventory.hotbar[0].is_none());
    }
}
