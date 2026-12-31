//! Chunk cell state and the trailing tables in saved chunks.
use std::{path::Path, sync::Arc};

use glam::{DVec3, IVec3, Vec3};
use voxelith_core::{
    BlockId, CELL_COUNT, CellNote, CellState, ChestSlots, Chunk, ChunkCells,
    ChunkStorage, CodecError, Content, ContentError, EnvOffset, ItemStack,
    LocalIndex, Meal, SavedItem, Strung,
};

use super::Fixtures;

impl Fixtures {
    /// Build a chunk with occupied entries in both required trailing tables.
    fn chest_and_plants(root: &Path) -> (Content, Chunk) {
        std::fs::write(
            root.join("test/blocks/chest.json"),
            r#"{"code":"chest","solid":true,"container":{"slots":27},"textures":{"all":"rock"}}"#,
        )
        .expect("write chest fixture");
        let content = Content::load(root).expect("chest and plant pack");
        let mut chunk = Chunk::uniform(BlockId::AIR);
        let snow = content.blocks.id("test:snow").expect("snow");
        for (index, code) in [(13, "test:plant"), (32767, "test:plant-lower")] {
            chunk.set_environment(
                LocalIndex(index),
                CellState {
                    block: snow,
                    inner: Some(content.blocks.id(code).expect(code)),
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
        inner: Some(BlockId(2)),
    };
    chunk.set_environment(index, buried);
    assert_eq!(chunk.cell(index), buried);
    assert!(!chunk.dirty);

    // An unrelated write must leave the worker's shared table of buried plants alone.
    let mut snapshot = chunk.clone();
    chunk.set_environment(LocalIndex(43), BlockId::AIR);
    assert!(Arc::ptr_eq(&chunk.cells.inner, &snapshot.cells.inner));
    chunk.set_environment(index, snow);
    assert_eq!(chunk.cell(index), snow.into());
    assert_eq!(snapshot.cell(index), buried);
    assert!(!chunk.dirty);

    // A complete cell write can explicitly remove a buried plant.
    snapshot.set_environment(index, snow);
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
        inner: Some(BlockId(2)),
    };
    chunk.set_environment(index, snow);
    let snapshot = chunk.clone();
    chunk.set_environment(index, snow.block);
    assert_eq!(chunk.cell(index), snow.block.into());
    assert_eq!(snapshot.cell(index), snow);
    assert!(Arc::ptr_eq(&chunk.cells.storage, &snapshot.cells.storage));
}

/// A change in snow depth must not detach the plant table from a save snapshot.
#[test]
fn snow_depth_change_shares_buried_plants() {
    let mut chunk = Chunk::uniform(BlockId::AIR);
    let index = LocalIndex(42);
    let thin = CellState {
        block: BlockId(1),
        inner: Some(BlockId(2)),
    };
    chunk.set_environment(index, thin);
    let snapshot = chunk.clone();
    let deep = CellState {
        block: BlockId(3),
        ..thin
    };
    chunk.set_environment(index, deep);
    assert_eq!(chunk.cell(index), deep);
    assert_eq!(snapshot.cell(index), thin);
    assert!(Arc::ptr_eq(&chunk.cells.inner, &snapshot.cells.inner));
}

/// Both plant IDs and chest contents must survive a save and reload.
#[test]
fn buried_plants_and_chest_round_trip() {
    let dir = Fixtures::plants();
    let (content, mut chunk) = Fixtures::chest_and_plants(dir.path());
    // An old world counts more hours than sixteen bits can hold.
    chunk.tended.insert(LocalIndex(13), 70_000);
    let bytes = chunk.to_saved_bytes(&content);
    let restored = Chunk::from_saved_bytes(&bytes, &content).unwrap();
    assert_eq!(restored.tended, chunk.tended);
    assert_eq!(restored.cells.inner.len(), 2);
    assert_eq!(restored.cells, chunk.cells);
    assert_eq!(restored.chests, chunk.chests);

    // Swapping only the buried IDs exposes accidental persistence of runtime IDs.
    let plant = content.blocks.id("test:plant").unwrap();
    let lower = content.blocks.id("test:plant-lower").unwrap();
    let mut codes = content.blocks.codes();
    codes.swap(usize::from(plant.0), usize::from(lower.0));
    let other = content.reordered(&codes, &content.items.codes()).unwrap();
    let remapped = Chunk::from_saved_bytes(&bytes, &other).unwrap();
    assert_eq!(remapped.cell(LocalIndex(13)).inner, Some(lower));
    assert_eq!(remapped.cell(LocalIndex(32767)).inner, Some(plant));
}

/// Preserve both end slots of a chest until the block itself is replaced.
#[test]
fn chest_roundtrip_and_replacement() {
    let content = Fixtures::bundled();
    let id = content.blocks.id("base:chest").unwrap();
    assert!(content.blocks.def(id).unwrap().container.is_some());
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
    let bytes = chunk.to_saved_bytes(&content);
    for end in 0..bytes.len() - 4 {
        // Neither the checksum nor the layout may let a part of the file pass.
        for part in [bytes[..end].to_vec(), Fixtures::sealed(&bytes[..end])] {
            assert!(
                Chunk::from_saved_bytes(&part, &content).is_err(),
                "accepted a {end}-byte prefix of a {}-byte chunk",
                bytes.len()
            );
        }
    }
    let longer = Fixtures::forged(&bytes, |body| body.push(0));
    assert!(matches!(
        Chunk::from_saved_bytes(&longer, &content),
        Err(CodecError::Corrupt(_))
    ));
}

/// A flipped bit can turn one block, one count or one letter into another valid one.
#[test]
fn every_flipped_bit_is_noticed() {
    let dir = Fixtures::plants();
    let (content, chunk) = Fixtures::chest_and_plants(dir.path());
    let bytes = chunk.to_saved_bytes(&content);
    for at in 0..bytes.len() {
        let mut bytes = bytes.clone();
        bytes[at] ^= 1 << (at % 8);
        assert!(matches!(
            Chunk::from_saved_bytes(&bytes, &content),
            Err(CodecError::Checksum)
        ));
    }
}

/// A block that somebody took away again leaves nothing behind in the file, and one that an
/// old palette still lists needs no pack.
#[test]
fn only_blocks_in_use_reach_the_disk() {
    let content = Fixtures::bundled();
    let torch = content.blocks.id("base:torch").unwrap();
    let mut chunk = Chunk::uniform(BlockId::AIR);
    let empty = chunk.to_saved_bytes(&content);
    chunk.set_environment(LocalIndex(7), torch);
    chunk.set_environment(LocalIndex(7), BlockId::AIR);
    assert_eq!(chunk.cells.storage.palette().len(), 2);
    assert_eq!(chunk.to_saved_bytes(&content), empty);
    // Many kinds in passing also give their width back.
    for id in 1..40 {
        chunk.set_environment(LocalIndex(7), BlockId(id));
    }
    chunk.set_environment(LocalIndex(8), torch);
    let bytes = chunk.to_saved_bytes(&content);
    let restored = Chunk::from_saved_bytes(&bytes, &content).unwrap();
    assert_eq!(restored.cells.storage.palette().len(), 3);
    assert_eq!(restored.get(LocalIndex(7)), BlockId(39));
    assert_eq!(restored.get(LocalIndex(8)), torch);

    // The encoder writes no such file, so spell one out with the empty tables of another.
    let (body, _) = empty.split_last_chunk::<4>().unwrap();
    let uniform = postcard::to_allocvec(&(0u8, "core:air")).unwrap();
    let tables = body.strip_prefix(&uniform[..]).unwrap();
    let file = |last: u64| {
        let mut words = vec![0u64; 2048];
        words[0] = last;
        let palette = ["core:air", "gone:lamp", "base:torch"];
        let saved = (1u8, palette.as_slice(), 4u8, words);
        let saved = postcard::to_allocvec(&saved).unwrap();
        Fixtures::sealed(&[&saved, tables].concat())
    };
    let idle = Chunk::from_saved_bytes(&file(2), &content).unwrap();
    assert_eq!(idle.cells.storage.palette(), [torch, BlockId::AIR]);
    assert_eq!(idle.get(LocalIndex(0)), torch);
    let idle = Chunk::from_saved_bytes(&file(0), &content).unwrap();
    assert_eq!(*idle.cells.storage, ChunkStorage::Uniform(BlockId::AIR));
    assert!(matches!(
        Chunk::from_saved_bytes(&file(1), &content),
        Err(CodecError::UnknownCode(code)) if code == "gone:lamp"
    ));
}

/// Neither a time that nobody can count up from nor an impossible stack gets into the world.
#[test]
fn impossible_numbers_are_refused() {
    let content = Fixtures::bundled();
    let item = |code: &str| content.items.id(code).unwrap();
    let chest = content.blocks.id("base:chest").unwrap();
    let mut chunk = Chunk::uniform(chest);
    let stick = ItemStack::fresh(item("base:stick"), 3, &content).unwrap();
    let mut slots = ChestSlots::default();
    slots.0[0] = Some(stick);
    chunk.chests.insert(LocalIndex(0), slots);
    chunk.items.push(
        SavedItem::builder()
            .pos(DVec3::splat(3.5))
            .stack(stick)
            .age(1.)
            .build(),
    );
    chunk.saved_time = 1e12;
    let read = |chunk: &Chunk| {
        let bytes = chunk.to_saved_bytes(&content);
        Chunk::from_saved_bytes(&bytes, &content)
    };
    read(&chunk).expect("the last hour of all");
    let meal = |portions| {
        let items = [None; 4];
        let bowl = item("base:crock-meal");
        let mut stack = ItemStack::fresh(bowl, 1, &content).unwrap();
        stack.meal = Some(Meal { items, portions });
        Some(stack)
    };
    let mut fed = chunk.clone();
    fed.chests.get_mut(&LocalIndex(0)).unwrap().0[1] = meal(6);
    read(&fed).expect("a full crock");
    let bad: [&dyn Fn(&mut Chunk); 11] = [
        &|it| it.saved_time = -1.,
        &|it| it.saved_time = -1e300,
        &|it| it.saved_time = 1e300,
        &|it| it.saved_time = f64::NAN,
        &|it| it.items[0].stack.count = 0,
        &|it| it.items[0].pos.y = 1e9,
        &|it| it.items[0].pos.y = -3.,
        &|it| it.items[0].age = -1.,
        &|it| it.items[0].stack = meal(255).unwrap(),
        &|it| it.chests.get_mut(&LocalIndex(0)).unwrap().0[1] = meal(0),
        &|it| it.chests.get_mut(&LocalIndex(0)).unwrap().0[1] = meal(7),
    ];
    for (i, harm) in bad.into_iter().enumerate() {
        let mut chunk = chunk.clone();
        harm(&mut chunk);
        assert!(
            matches!(read(&chunk), Err(CodecError::Corrupt(_))),
            "case {i}"
        );
    }
    // More than one slot takes is only odd, and must not overflow when somebody counts it.
    let heap = |portions| {
        let mut stack = meal(portions).unwrap();
        stack.count = u16::MAX;
        let mut slots = ChestSlots::default();
        slots.0[0] = Some(stack);
        slots
    };
    assert!(heap(6).gained_food(&heap(5)));
    assert!(!heap(5).gained_food(&heap(5)));
}

/// What nobody can see any more belongs to the block that was there.
#[test]
fn a_new_block_takes_the_cellar_along() {
    let mut chunk = Chunk::uniform(BlockId(1));
    for index in [LocalIndex(4), LocalIndex(5)] {
        chunk.cellars.insert(index, 0.25);
    }
    chunk.set_environment(LocalIndex(4), BlockId::AIR);
    assert_eq!(
        chunk.cellars.keys().copied().collect::<Vec<_>>(),
        [LocalIndex(5)]
    );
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
        chunk.set_environment(
            LocalIndex(index),
            CellState {
                block: snow,
                inner: Some(id),
            },
        );
    }
    let bytes = chunk.to_saved_bytes(&content);
    let restored = Chunk::from_saved_bytes(&bytes, &content).unwrap();
    assert_eq!(restored.cells.storage, chunk.cells.storage);
    assert_eq!(restored.cells.inner.len(), 1);
    assert_eq!(restored.cell(LocalIndex(3)), chunk.cell(LocalIndex(3)));
}

/// Both storage variants must survive registry changes without persisting runtime IDs.
#[test]
fn saved_chunk_roundtrip() {
    let content = Fixtures::bundled();
    let granite = content.blocks.id("base:granite").unwrap();
    let mut codes = content.blocks.codes();
    codes[1..].reverse();
    let mut items = content.items.codes();
    // State-only blocks have no entry in the corresponding item prefix.
    let prefix = content
        .items
        .iter()
        .take_while(|(_, def)| def.block.is_some())
        .count();
    items[..prefix].reverse();
    let reversed = content.reordered(&codes, &items).unwrap();
    let partial = content.reordered(&codes[..1], &[]).unwrap();
    let uniform = ChunkStorage::Uniform(granite);
    let mut mixed = uniform.clone();
    mixed.set(LocalIndex(32767), BlockId::AIR);
    // Widened chunks keep their width even when only two types remain.
    let wide = |bits: u8, count, shift| {
        let mut words = vec![0u64; count];
        words[count - 1] = 1_u64 << shift;
        // Use a wire fixture to build valid wider storage without exposing its fields.
        let bytes = postcard::to_allocvec(&(
            1u8,
            [granite, BlockId::AIR].as_slice(),
            bits,
            words,
        ))
        .unwrap();
        postcard::from_bytes::<ChunkStorage>(&bytes).unwrap()
    };
    for storage in [uniform, mixed, wide(8, 4096, 56), wide(16, 8192, 48)] {
        // Format four keeps local offsets independent of registry ordering.
        let mut chunk = Chunk::from(ChunkCells::from(storage));
        Arc::make_mut(&mut chunk.env_offsets).insert(
            LocalIndex(42),
            EnvOffset {
                snow: 1.5,
                ice: 12.,
                year: 17,
            },
        );
        let bytes = chunk.to_saved_bytes(&content);
        let same = Chunk::from_saved_bytes(&bytes, &content).unwrap();
        assert_eq!(same.cells, chunk.cells);
        let restored = Chunk::from_saved_bytes(&bytes, &reversed).unwrap();
        assert_eq!(restored.env_offsets, chunk.env_offsets);
        assert_eq!(
            restored.get(LocalIndex(0)),
            reversed.blocks.id("base:granite").unwrap()
        );
        assert!(matches!(Chunk::from_saved_bytes(&bytes, &partial),
            Err(CodecError::UnknownCode(code)) if code == "base:granite"));
    }
}

/// Construct malformed postcard payloads independently of the save encoder.
#[test]
fn corrupt_saved_chunk_rejected() {
    let content = Fixtures::bundled();
    // Only the storage or the offsets are wrong, and valid empty tables follow.
    let empty = Chunk::uniform(BlockId::AIR).to_saved_bytes(&content);
    let uniform = postcard::to_allocvec(&(0u8, "core:air")).unwrap();
    let (empty, _) = empty.split_last_chunk::<4>().unwrap();
    let tables = empty.strip_prefix(&uniform[..]).unwrap();
    let mut invalid_last = vec![0u64; 2048];
    invalid_last[2047] = 1 << 60;
    for (bits, count, words) in [
        (0u8, 1, vec![]),
        (2, 1, vec![0; 1024]),
        (64, 1, vec![0; CELL_COUNT]),
        (4, 1, vec![0; 2047]),
        (4, 1, vec![0; 2049]),
        (4, 1, invalid_last),
        (4, 0, vec![0; 2048]),
        (4, 17, vec![0; 2048]),
        // The same block twice, both times in use.
        (4, 2, [vec![1], vec![0; 2047]].concat()),
    ] {
        // Both formats use the same structural checks, with different palette types.
        let live = (1u8, vec![BlockId::AIR; count], bits, &words);
        let live = postcard::to_allocvec(&live).unwrap();
        postcard::from_bytes::<ChunkStorage>(&live).unwrap_err();
        let saved = (1u8, vec!["core:air"; count], bits, &words);
        let saved = postcard::to_allocvec(&saved).unwrap();
        let saved = Fixtures::sealed(&[&saved, tables].concat());
        assert!(matches!(
            Chunk::from_saved_bytes(&saved, &content),
            Err(CodecError::Corrupt(_))
        ));
    }
    let offsets = vec![(u16::MAX, EnvOffset::default())];
    let offsets = postcard::to_allocvec(&offsets).unwrap();
    let (none, rest) = tables.split_first().unwrap();
    assert_eq!(*none, 0);
    let saved = Fixtures::sealed(&[&uniform, &offsets, rest].concat());
    assert!(matches!(
        Chunk::from_saved_bytes(&saved, &content),
        Err(CodecError::Decode(_))
    ));
}

/// Reordering keeps tool wear and food age, dropping only removed codes.
#[test]
fn saved_items_survive_content_reorder() {
    let content = Fixtures::bundled();
    let blocks = content.blocks.codes();
    let mut codes = content.items.codes();
    let mut chunk = Chunk::uniform(BlockId::AIR);
    for (code, durability, spoil) in [
        ("base:stone-pickaxe", Some(17), None),
        ("base:blueberry", None, Some(137)),
        ("base:stick", None, None),
    ] {
        // Exercise both lifetime classes through code remapping.
        chunk.items.push(
            SavedItem::builder()
                .pos(DVec3::Y)
                .stack(
                    ItemStack::builder()
                        .item(content.items.id(code).unwrap())
                        .count(1)
                        .durability(durability)
                        .spoil(spoil)
                        .build(),
                )
                .age(4.)
                .keep_separate(spoil.is_some())
                // A stuck weapon remembers which way it points.
                .stuck(durability.map(|_| Vec3::NEG_Z))
                .build(),
        );
    }
    let bytes = chunk.to_saved_bytes(&content);
    let prefix = content
        .items
        .iter()
        .take_while(|(_, def)| def.block.is_some())
        .count();
    codes[prefix..].reverse();
    codes.retain(|code| code != "base:stick");
    let reordered = content.reordered(&blocks, &codes).unwrap();
    let item = reordered.items.id("base:stone-pickaxe").unwrap();
    assert_ne!(item, chunk.items[0].stack.item);
    chunk.items[0].stack.item = item;
    // Both the saved berry and its decay product must follow the new IDs.
    let berry = reordered.items.id("base:blueberry").unwrap();
    chunk.items[1].stack.item = berry;
    let food = reordered.items.def(berry).unwrap().food.unwrap();
    assert_eq!(food.rots_into, reordered.items.id("base:rot").unwrap());
    let restored = Chunk::from_saved_bytes(&bytes, &reordered).unwrap();
    assert_eq!(restored.items, chunk.items[..2]);

    codes.push("test:missing".into());
    assert!(
        matches!(content.reordered(&blocks, &codes), Err(ContentError::MissingItems(missing)) if missing == ["test:missing"])
    );
}

/// A strap comes back from the disk only as players could have hung it up: with as many pieces
/// as its way takes, and across the shaft of its pulley.
#[test]
fn only_sound_straps_come_back() {
    let content = Fixtures::bundled();
    let pulley = content.blocks.id("base:pulley").unwrap();
    let chain = content.items.id("base:iron-chain").unwrap();
    let hang = |way: IVec3, count: u16| {
        let at = LocalIndex(9);
        let mut chunk = Chunk::uniform(BlockId::AIR);
        chunk.set_environment(at, pulley);
        let stack = ItemStack::fresh(chain, count, &content).unwrap();
        let strung = Strung { way, stack };
        chunk.set_note(at, Some(CellNote::Strap(strung)));
        let bytes = chunk.to_saved_bytes(&content);
        let read = Chunk::from_saved_bytes(&bytes, &content).unwrap();
        read.strap(at).map(|it| it.stack.count)
    };
    let across = IVec3::X * 6;
    assert_eq!(hang(across, 2), Some(2));
    assert_eq!(hang(across, 17), None);
    assert_eq!(hang(IVec3::Z * 6, 2), None);
}
