//! Chunk cell state and the trailing tables in saved chunks.
use std::{path::Path, sync::Arc};

use voxelith_core::{
    BlockId, BlockRegistry, CellState, ChestSlots, Chunk, CodecError, Content,
    ItemStack, LocalIndex,
};

use super::Fixtures;

impl Fixtures {
    // Captured once with Chunk::to_saved_bytes before streaming the format-10
    // plant table. The old layouts are fixed prefixes, independent of future
    // encoder changes. A uniform base:chest at 3.5 hours omitted both empty
    // trailing lists (two zero bytes) for format 8.
    const FORMAT_8: &[u8] = b"\0\x0abase:chest\0\0\0\0\0\0\0\0\0\0\x0c\x40";

    // At time zero, index 9 holds three sticks in slot 0. Only the final
    // empty plant list (one zero byte) was removed for format 9.
    const FORMAT_9: &[u8] = b"\0\x0abase:chest\0\0\0\0\0\0\0\0\0\0\0\0\
        \x01\x09\x01\x0abase:stick\x03\0\0\
        \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";

    // The original Vec encoder wrote these two plants in index order under
    // uniform snow. Keep the full payload, including the multi-byte index.
    const FORMAT_10: &[u8] = b"\0\x09test:snow\0\0\0\0\0\0\0\0\0\0\0\0\0\
        \x02\x0d\x0atest:plant\xff\xff\x01\x10test:plant-lower";
}

/// Even a plain write of the same snow block must forget the buried plant.
#[test]
fn set_environment_clears_buried() {
    let mut chunk = Chunk::uniform(BlockId::AIR);
    let index = LocalIndex(42);
    let snow = BlockId(1);
    let buried = CellState {
        block: snow,
        buried: Some(BlockId(2)),
    };
    chunk.set_cell_environment(index, buried);
    assert_eq!(chunk.cell(index), buried);
    assert!(!chunk.dirty);

    // An unrelated write must leave the worker's shared table of buried plants alone.
    let mut snapshot = chunk.clone();
    chunk.set_environment(LocalIndex(43), BlockId::AIR);
    assert!(Arc::ptr_eq(&chunk.buried, &snapshot.buried));
    chunk.set_environment(index, snow);
    assert_eq!(chunk.cell(index), snow.into());
    assert_eq!(snapshot.cell(index), buried);
    assert!(!chunk.dirty);

    // A complete cell write can explicitly remove a buried plant.
    snapshot.set_cell_environment(index, snow.into());
    assert_eq!(snapshot.cell(index), snow.into());
    assert!(!snapshot.dirty);
}

/// Removing a plant beneath unchanged snow must leave the shared palette alone.
#[test]
fn buried_only_change_shares_block_storage() {
    let mut chunk = Chunk::uniform(BlockId::AIR);
    let index = LocalIndex(42);
    let snow = CellState {
        block: BlockId(1),
        buried: Some(BlockId(2)),
    };
    chunk.set_cell_environment(index, snow);
    let snapshot = chunk.clone();
    chunk.set_cell_environment(index, snow.block.into());
    assert_eq!(chunk.cell(index), snow.block.into());
    assert_eq!(snapshot.cell(index), snow);
    assert!(Arc::ptr_eq(&chunk.storage, &snapshot.storage));
}

/// A change in snow depth must not detach the plant table from a save snapshot.
#[test]
fn snow_depth_change_shares_buried_plants() {
    let mut chunk = Chunk::uniform(BlockId::AIR);
    let index = LocalIndex(42);
    let thin = CellState {
        block: BlockId(1),
        buried: Some(BlockId(2)),
    };
    chunk.set_cell_environment(index, thin);
    let snapshot = chunk.clone();
    let deep = CellState {
        block: BlockId(3),
        ..thin
    };
    chunk.set_cell_environment(index, deep);
    assert_eq!(chunk.cell(index), deep);
    assert_eq!(snapshot.cell(index), thin);
    assert!(Arc::ptr_eq(&chunk.buried, &snapshot.buried));
}

/// Keep both buried plants and a populated chest across the format-10 boundary.
#[test]
fn buried_round_trips_format_10() {
    let dir = Fixtures::plants();
    std::fs::write(
        dir.path().join("test/blocks/chest.json"),
        r#"{"code":"chest","solid":true,"container":true,"textures":{"all":"rock"}}"#,
    )
    .expect("write chest fixture");
    let content = Content::load(dir.path()).unwrap();
    let mut chunk = Chunk::uniform(BlockId::AIR);
    let snow = content.blocks.id("test:snow").unwrap();
    let plant = content.blocks.id("test:plant").unwrap();
    let lower = content.blocks.id("test:plant-lower").unwrap();
    for (index, id) in [(LocalIndex(13), plant), (LocalIndex(32767), lower)] {
        chunk.set_cell_environment(
            index,
            CellState {
                block: snow,
                buried: Some(id),
            },
        );
    }
    let chest = LocalIndex(9);
    chunk.set_environment(chest, content.blocks.id("test:chest").unwrap());
    let mut slots = ChestSlots::default();
    let axe = content.items.id("test:axe").unwrap();
    slots.0[0] = Some(ItemStack::fresh(axe, 1, &content).unwrap());
    chunk.chests.insert(chest, slots);

    let bytes = chunk.to_saved_bytes(&content);
    let restored = Chunk::from_saved_bytes(&bytes, &content).unwrap();
    assert_eq!(restored.buried.len(), 2);
    assert_eq!(restored.buried, chunk.buried);
    assert_eq!(restored.storage, chunk.storage);
    assert_eq!(restored.chests, chunk.chests);

    // Swapping only the buried IDs exposes accidental persistence of runtime IDs.
    let mut codes = content.blocks.codes();
    codes.swap(usize::from(plant.0), usize::from(lower.0));
    let other = content.reordered(&codes, &content.items.codes()).unwrap();
    let remapped = Chunk::from_saved_bytes(&bytes, &other).unwrap();
    assert_eq!(remapped.cell(LocalIndex(13)).buried, Some(lower));
    assert_eq!(remapped.cell(LocalIndex(32767)).buried, Some(plant));
}

/// A format-8 chunk ends after the timestamp and has neither trailing table.
#[test]
fn format_8_bytes_load_without_chests_or_buried() {
    let content =
        Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
    let restored =
        Chunk::from_saved_bytes(Fixtures::FORMAT_8, &content).unwrap();
    assert_eq!(
        restored.get(LocalIndex(9)),
        content.blocks.id("base:chest").unwrap()
    );
    assert_eq!(restored.saved_time.to_bits(), 3.5f64.to_bits());
    assert!(restored.chests.is_empty());
    assert!(restored.buried.is_empty());
}

/// Read a populated format-9 chest without requiring a trailing plant table.
#[test]
fn format_9_bytes_load_without_buried() {
    let content =
        Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
    let restored =
        Chunk::from_saved_bytes(Fixtures::FORMAT_9, &content).unwrap();
    let mut slots = ChestSlots::default();
    let stick = content.items.id("base:stick").unwrap();
    slots.0[0] = Some(ItemStack::fresh(stick, 3, &content).unwrap());
    let index = LocalIndex(9);
    assert_eq!(
        restored.get(index),
        content.blocks.id("base:chest").unwrap()
    );
    assert!(restored.buried.is_empty());
    assert_eq!(restored.chests.len(), 1);
    assert_eq!(restored.chests[&index], slots);
    // A truncated chest must not be mistaken for an older, complete chunk.
    let (_, truncated) = Fixtures::FORMAT_9.split_last().unwrap();
    Chunk::from_saved_bytes(truncated, &content)
        .expect_err("truncated chest list");
}

/// Preserve both end slots of a chest until the block itself is replaced.
#[test]
fn chest_roundtrip_and_replacement() {
    let content =
        Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
    let id = content.blocks.id("base:chest").unwrap();
    assert!(content.blocks.def(id).unwrap().container);
    let mut chunk = Chunk::uniform(id);
    let mut slots = ChestSlots::default();
    for (slot, code, count) in
        [(0, "base:blueberry", 7), (26, "base:stone-axe", 1)]
    {
        let item = content.items.id(code).unwrap();
        slots.0[slot] = Some(ItemStack::fresh(item, count, &content).unwrap());
    }
    chunk.chests.insert(LocalIndex(9), slots);
    let bytes = chunk.to_saved_bytes(&content);
    let mut restored = Chunk::from_saved_bytes(&bytes, &content).unwrap();
    assert_eq!(restored.chests, chunk.chests);
    restored.set_edited(LocalIndex(9), BlockId::AIR);
    assert!(restored.chests.is_empty());
}

/// Streaming codes must preserve the version and byte layout of the Vec encoder.
#[test]
fn format_10_plant_bytes_are_stable() {
    let dir = Fixtures::plants();
    let content = Content::load(dir.path()).unwrap();
    let snow = content.blocks.id("test:snow").unwrap();
    let mut chunk = Chunk::uniform(snow);
    for (index, code) in [(32767, "test:plant-lower"), (13, "test:plant")] {
        chunk.set_cell_environment(
            LocalIndex(index),
            CellState {
                block: snow,
                buried: Some(content.blocks.id(code).unwrap()),
            },
        );
    }
    assert_eq!(Chunk::SAVE_FORMAT, 10);
    assert_eq!(chunk.to_saved_bytes(&content), Fixtures::FORMAT_10);
}

/// An understated plant count and unrelated trailing bytes both invalidate the save.
#[test]
fn format_10_rejects_unconsumed_buried_bytes() {
    let dir = Fixtures::plants();
    let content = Content::load(dir.path()).unwrap();
    let mut wrong_count = Fixtures::FORMAT_10.to_vec();
    // The two-entry list starts after uniform storage, the timestamp and empty tables.
    assert_eq!(wrong_count[24], 2);
    wrong_count[24] = 1;
    let mut trailing = Fixtures::FORMAT_10.to_vec();
    trailing.push(0);
    for bytes in [wrong_count, trailing] {
        assert!(matches!(
            Chunk::from_saved_bytes(&bytes, &content),
            Err(CodecError::Corrupt(_))
        ));
    }
}

/// Unknown block codes must fail even when only a buried plant uses them.
#[test]
fn unknown_buried_code_rejected() {
    let dir = Fixtures::plants();
    // The frozen chunk names this lower half only in its buried plant table.
    std::fs::remove_file(dir.path().join("test/blocks/plant-lower.json"))
        .unwrap();
    let content = Content::load(dir.path()).unwrap();
    assert!(matches!(
        Chunk::from_saved_bytes(Fixtures::FORMAT_10, &content),
        Err(CodecError::UnknownCode(code)) if code == "test:plant-lower"
    ));
}

/// A pack change may leave known codes that no longer belong under snow.
#[test]
fn loading_drops_only_non_buriable_blocks() {
    let dir = Fixtures::plants();
    let content = Content::load(dir.path()).unwrap();
    let snow = content.blocks.id("test:snow").unwrap();
    let mut chunk = Chunk::uniform(snow);
    // Neither a solid block nor the upper half of a cross can be buried.
    for (index, code) in [(1, "andesite"), (2, "plant-upper"), (3, "plant")] {
        let id = content.blocks.id(&format!("test:{code}")).unwrap();
        chunk.set_cell_environment(
            LocalIndex(index),
            CellState {
                block: snow,
                buried: Some(id),
            },
        );
    }
    let bytes = chunk.to_saved_bytes(&content);
    let restored = Chunk::from_saved_bytes(&bytes, &content).unwrap();
    assert_eq!(restored.storage, chunk.storage);
    assert_eq!(restored.buried.len(), 1);
    assert_eq!(restored.cell(LocalIndex(3)), chunk.cell(LocalIndex(3)));
}
