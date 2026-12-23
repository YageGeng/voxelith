//! Chunk cell state and the trailing tables in saved chunks.
use std::{path::Path, sync::Arc};

use voxelith_core::{
    BlockId, BlockRegistry, CellState, ChestSlots, Chunk, CodecError, Content,
    ItemStack, LocalIndex,
};

use super::Fixtures;

impl Fixtures {
    /// Build a chunk with occupied entries in both required trailing tables.
    fn chest_and_plants(root: &Path) -> (Content, Chunk) {
        std::fs::write(
            root.join("test/blocks/chest.json"),
            r#"{"code":"chest","solid":true,"container":true,"textures":{"all":"rock"}}"#,
        )
        .expect("write chest fixture");
        let content = Content::load(root).expect("chest and plant pack");
        let mut chunk = Chunk::uniform(BlockId::AIR);
        let snow = content.blocks.id("test:snow").expect("snow");
        for (index, code) in [(13, "test:plant"), (32767, "test:plant-lower")] {
            chunk.set_cell_environment(
                LocalIndex(index),
                CellState {
                    block: snow,
                    buried: Some(content.blocks.id(code).expect(code)),
                },
            );
        }
        let chest = LocalIndex(9);
        let chest_id = content.blocks.id("test:chest").expect("chest");
        chunk.set_environment(chest, chest_id);
        let mut slots = ChestSlots::default();
        let axe = content.items.id("test:axe").expect("axe");
        slots.0[0] =
            Some(ItemStack::fresh(axe, 1, &content).expect("axe stack"));
        chunk.chests.insert(chest, slots);
        (content, chunk)
    }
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

/// Both plant IDs and chest contents must survive a save and reload.
#[test]
fn buried_plants_and_chest_round_trip() {
    let dir = Fixtures::plants();
    let (content, chunk) = Fixtures::chest_and_plants(dir.path());
    let bytes = chunk.to_saved_bytes(&content);
    let restored = Chunk::from_saved_bytes(&bytes, &content).unwrap();
    assert_eq!(restored.buried.len(), 2);
    assert_eq!(restored.buried, chunk.buried);
    assert_eq!(restored.storage, chunk.storage);
    assert_eq!(restored.chests, chunk.chests);

    // Swapping only the buried IDs exposes accidental persistence of runtime IDs.
    let plant = content.blocks.id("test:plant").unwrap();
    let lower = content.blocks.id("test:plant-lower").unwrap();
    let mut codes = content.blocks.codes();
    codes.swap(usize::from(plant.0), usize::from(lower.0));
    let other = content.reordered(&codes, &content.items.codes()).unwrap();
    let remapped = Chunk::from_saved_bytes(&bytes, &other).unwrap();
    assert_eq!(remapped.cell(LocalIndex(13)).buried, Some(lower));
    assert_eq!(remapped.cell(LocalIndex(32767)).buried, Some(plant));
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

/// Reject truncation even at table boundaries, and reject bytes after the last table.
#[test]
fn saved_chunk_rejects_strict_prefixes_and_trailing_bytes() {
    let dir = Fixtures::plants();
    let (content, chunk) = Fixtures::chest_and_plants(dir.path());
    let mut bytes = chunk.to_saved_bytes(&content);
    for end in 0..bytes.len() {
        assert!(
            Chunk::from_saved_bytes(&bytes[..end], &content).is_err(),
            "accepted a {end}-byte prefix of a {}-byte chunk",
            bytes.len()
        );
    }
    bytes.push(0);
    assert!(matches!(
        Chunk::from_saved_bytes(&bytes, &content),
        Err(CodecError::Corrupt(_))
    ));
}

/// Unknown block codes must fail even when only a buried plant uses them.
#[test]
fn unknown_buried_code_rejected() {
    let dir = Fixtures::plants();
    let (content, chunk) = Fixtures::chest_and_plants(dir.path());
    let bytes = chunk.to_saved_bytes(&content);
    // Only the buried plant table refers to this lower half. An upper half cannot
    // stay without it, because it has no model of its own.
    for half in ["plant-lower", "plant-upper"] {
        let file = dir.path().join(format!("test/blocks/{half}.json"));
        std::fs::remove_file(file).unwrap();
    }
    let content = Content::load(dir.path()).unwrap();
    assert!(matches!(
        Chunk::from_saved_bytes(&bytes, &content),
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
    // Neither a solid block nor the upper half of a plant can be buried.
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
