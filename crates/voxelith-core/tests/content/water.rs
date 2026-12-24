//! Blocks that share their cell with water, and the stems that grow in it.
use std::{collections::BTreeMap, sync::Arc};

use glam::IVec3;
use voxelith_core::{
    BlockPos, CellState, ChestSlots, Chunk, CodecError, Content, LocalIndex,
    WaterUse,
};

use super::Fixtures;

impl Fixtures {
    /// Add water, a slab, a stem and a reed pair to the pack of stone, plants and snow.
    fn waters() -> tempfile::TempDir {
        let dir = Self::plants();
        let pack = dir.path().join("test");
        std::fs::write(pack.join("models/tip.json"), Self::card().to_string())
            .expect("write tip model");
        for (code, block) in [
            (
                "water",
                serde_json::json!({
                    "solid": false, "fluid": true, "textures": {"all": "rock"}
                }),
            ),
            (
                "slab",
                serde_json::json!({
                    "solid": true, "water": "holds", "textures": {"all": "rock"},
                    "shape": {"boxes": [[0, 0, 0, 16, 8, 16]]}
                }),
            ),
            (
                "stem",
                serde_json::json!({
                    "solid": false, "water": "needs", "replaceable": true,
                    "support": {"below": ["test:andesite", "test:stem"]},
                    "shape": {"plant": [2, 0, 2, 14, 16, 14]},
                    "models": ["leaf"], "tips": ["tip"]
                }),
            ),
            (
                "reed",
                serde_json::json!({
                    "solid": false, "water": "holds", "replaceable": true,
                    "support": "below", "shape": {"plant": [2, 0, 2, 14, 16, 14]},
                    "models": ["leaf"]
                }),
            ),
        ] {
            Self::write_block(&dir, code, block);
        }
        dir
    }

    /// Put one block into the cell of another.
    fn cell(content: &Content, block: &str, inner: Option<&str>) -> CellState {
        let id = |code: &str| content.blocks.id(code).expect(code);
        CellState {
            block: id(block),
            inner: inner.map(id),
        }
    }
}

/// Blocks without room for water and stems without a matching tip name their field.
#[test]
fn water_fields_are_checked() {
    let dir = Fixtures::waters();
    let content = Content::load(dir.path()).unwrap();
    for (code, water, tips, sways) in [
        ("andesite", WaterUse::Displaces, 0, false),
        ("plant", WaterUse::Displaces, 0, false),
        ("slab", WaterUse::Holds, 0, false),
        ("reed", WaterUse::Holds, 0, false),
        ("stem", WaterUse::Needs, 1, true),
    ] {
        let id = content.blocks.id(&format!("test:{code}")).unwrap();
        let def = content.blocks.def(id).unwrap();
        let fields = (def.water, def.tips.len(), def.sways);
        assert_eq!(fields, (water, tips, sways), "{code}");
    }
    let cube = serde_json::json!({"solid": true, "textures": {"all": "rock"}});
    let stem: serde_json::Value = serde_json::from_slice(
        &std::fs::read(dir.path().join("test/blocks/stem.json")).unwrap(),
    )
    .unwrap();
    let with = |base: &serde_json::Value, key: &str, value| {
        let mut block = base.clone();
        block[key] = value;
        block
    };
    // A coral lives in water without following the current.
    let single = with(&stem, "tips", serde_json::json!([]));
    Fixtures::write_block(&dir, "coral", with(&single, "sways", false.into()));
    let coral = Content::load(dir.path()).unwrap().blocks;
    let coral = coral.def(coral.id("test:coral").unwrap()).unwrap();
    assert_eq!((coral.water, coral.sways), (WaterUse::Needs, false));
    std::fs::remove_file(dir.path().join("test/blocks/coral.json")).unwrap();
    for (block, key) in [
        // Only the cards of a plant can move.
        (with(&cube, "sways", true.into()), "sways"),
        (with(&cube, "water", "holds".into()), "water"),
        (with(&cube, "water", "maybe".into()), "water"),
        // Light does not see what stands in the water.
        (with(&stem, "light_emission", 9.into()), "water"),
        (
            with(&with(&cube, "fluid", true.into()), "water", "needs".into()),
            "water",
        ),
        (
            with(&stem, "tips", serde_json::json!(["tip", "tip"])),
            "tips",
        ),
        (with(&stem, "tips", serde_json::json!(["none"])), "tips[0]"),
        // Nothing can grow on top of a plant that does not carry itself.
        (with(&stem, "support", "below".into()), "tips"),
        // Vines hang in the air only.
        (
            with(
                &with(&stem, "support", "above".into()),
                "tips",
                serde_json::json!([]),
            ),
            "water",
        ),
    ] {
        Fixtures::write_block(&dir, "stem", block);
        let error = Fixtures::error(dir.path());
        assert!(
            error.to_string().contains(&format!(" at {key}: ")),
            "{key}: {error}"
        );
    }
}

/// Physics and picking look into water, but only at the surface of snow and stone.
#[test]
fn cells_resolve_what_stands_in_water() {
    let dir = Fixtures::waters();
    let content = Content::load(dir.path()).unwrap();
    let blocks = &content.blocks;
    for (block, inner, target, valid, boxes) in [
        ("core:air", None, "core:air", true, 0),
        ("test:andesite", None, "test:andesite", true, 1),
        ("test:water", None, "test:water", true, 0),
        ("test:water", Some("test:slab"), "test:slab", true, 1),
        ("test:water", Some("test:stem"), "test:stem", true, 0),
        ("test:water", Some("test:reed"), "test:reed", true, 0),
        // Land plants and full blocks stay out of the water.
        ("test:water", Some("test:plant"), "test:plant", false, 0),
        (
            "test:water",
            Some("test:andesite"),
            "test:andesite",
            false,
            1,
        ),
        ("test:snow", Some("test:plant"), "test:snow", true, 1),
        ("test:snow", Some("test:reed"), "test:snow", true, 1),
        ("test:snow", Some("test:andesite"), "test:snow", false, 2),
        // Snow and ice would lock a slab away.
        ("test:snow", Some("test:slab"), "test:snow", false, 2),
    ] {
        let cell = Fixtures::cell(&content, block, inner);
        assert_eq!(
            Some(blocks.target(cell)),
            blocks.id(target),
            "{block} with {inner:?}"
        );
        assert_eq!(blocks.encloses(cell), valid, "{block} with {inner:?}");
        let mut out = Vec::new();
        blocks.collision_boxes(cell, BlockPos(IVec3::ZERO), &mut out);
        assert_eq!(out.len(), boxes, "{block} with {inner:?}");
    }
}

/// Every block keeps to its side of the waterline, or keeps the water around it.
#[test]
fn placement_respects_the_waterline() {
    let dir = Fixtures::waters();
    let content = Content::load(dir.path()).unwrap();
    let blocks = &content.blocks;
    let inside =
        |code| Some(Fixtures::cell(&content, "test:water", Some(code)));
    let alone = |code| Some(Fixtures::cell(&content, code, None));
    for (code, dry, wet) in [
        (
            "test:andesite",
            alone("test:andesite"),
            alone("test:andesite"),
        ),
        ("test:plant", alone("test:plant"), None),
        ("test:slab", alone("test:slab"), inside("test:slab")),
        ("test:reed", alone("test:reed"), inside("test:reed")),
        ("test:stem", None, inside("test:stem")),
    ] {
        let block = blocks.id(code).unwrap();
        let air = Fixtures::cell(&content, "core:air", None);
        assert_eq!(blocks.placed(air, block), dry, "{code}");
        // A replaceable plant gives way without taking the water along.
        for old in [None, Some("test:reed")] {
            let old = Fixtures::cell(&content, "test:water", old);
            assert_eq!(blocks.placed(old, block), wet, "{code} in {old:?}");
        }
    }
}

/// A table in the water carries the same things as on land.
#[test]
fn inner_blocks_are_floors() {
    let dir = Fixtures::waters();
    for (code, boxes) in [
        ("table", serde_json::json!([[0, 14, 0, 16, 16, 16]])),
        ("low", serde_json::json!([[0, 0, 0, 16, 12, 16]])),
    ] {
        let block = serde_json::json!({
            "solid": true, "water": "holds", "textures": {"all": "rock"},
            "shape": {"boxes": boxes}
        });
        Fixtures::write_block(&dir, code, block);
    }
    let content = Content::load(dir.path()).unwrap();
    let reed = content.blocks.id("test:reed").unwrap();
    for (code, firm) in [("test:table", true), ("test:low", false)] {
        for cell in [
            Fixtures::cell(&content, code, None),
            Fixtures::cell(&content, "test:water", Some(code)),
        ] {
            assert_eq!(
                content.blocks.is_attached(reed, cell, None),
                firm,
                "{cell:?}"
            );
        }
    }
}

/// A stem carries the next one inside the water, and nothing else does.
#[test]
fn stems_stand_on_each_other() {
    let dir = Fixtures::waters();
    let content = Content::load(dir.path()).unwrap();
    let blocks = &content.blocks;
    let stem = blocks.id("test:stem").unwrap();
    for (block, inner, attached) in [
        ("test:andesite", None, true),
        ("test:water", Some("test:stem"), true),
        ("test:water", Some("test:reed"), false),
        ("test:water", None, false),
        ("core:air", None, false),
    ] {
        let below = Fixtures::cell(&content, block, inner);
        assert_eq!(
            blocks.is_attached(stem, below, None),
            attached,
            "{block} with {inner:?}"
        );
    }
}

/// A meadow under water costs a few bytes per cell, not a block code each.
#[test]
fn inner_blocks_are_saved_compactly() {
    let dir = Fixtures::waters();
    let content = Content::load(dir.path()).unwrap();
    let id = |code: &str| content.blocks.id(code).unwrap();
    let bare = Chunk::uniform(id("test:water"));
    let mut chunk = bare.clone();
    chunk.cells.inner = Arc::new(
        (0..3000)
            .map(|i| {
                let code = if i % 3 == 0 { "test:reed" } else { "test:stem" };
                (LocalIndex(i * 10), id(code))
            })
            .collect::<BTreeMap<_, _>>(),
    );
    let bytes = chunk.to_saved_bytes(&content);
    let restored = Chunk::from_saved_bytes(&bytes, &content).unwrap();
    assert_eq!(restored.cells, chunk.cells);
    let added = bytes.len() - bare.to_saved_bytes(&content).len();
    assert!(added < 3000 * 4 + 64, "{added} bytes");
}

/// Ice around a chest leaves its contents alone. Taking the chest away does not.
#[test]
fn state_belongs_to_the_inner_block() {
    let dir = Fixtures::waters();
    let content = Content::load(dir.path()).unwrap();
    let slab = |outer| Fixtures::cell(&content, outer, Some("test:slab"));
    let mut chunk = Chunk::uniform(content.blocks.id("test:water").unwrap());
    let index = LocalIndex(5);
    chunk.set_environment(index, slab("test:water"));
    chunk.chests.insert(index, ChestSlots::default());
    for outer in ["test:snow", "test:water"] {
        chunk.set_environment(index, slab(outer));
        assert!(chunk.chests.contains_key(&index), "{outer}");
    }
    let water = chunk.get(index);
    chunk.set_environment(index, water);
    assert!(chunk.chests.is_empty());
}

/// A chest that a changed pack keeps out of water stands dry with all its contents.
#[test]
fn loading_keeps_filled_chests() {
    let dir = Fixtures::waters();
    let content = Content::load(dir.path()).unwrap();
    let id = |code: &str| content.blocks.id(code).unwrap();
    let mut chunk = Chunk::uniform(id("test:water"));
    let index = LocalIndex(5);
    chunk.set_environment(
        index,
        Fixtures::cell(&content, "test:water", Some("test:andesite")),
    );
    chunk.chests.insert(index, ChestSlots::default());
    let bytes = chunk.to_saved_bytes(&content);
    let restored = Chunk::from_saved_bytes(&bytes, &content).unwrap();
    assert_eq!(restored.cell(index), id("test:andesite").into());
    assert!(restored.chests.contains_key(&index));
    assert_eq!(restored.get(LocalIndex(6)), id("test:water"));
}

/// Combinations that a changed pack no longer allows disappear, and their water stays.
#[test]
fn loading_drops_what_water_cannot_hold() {
    let dir = Fixtures::waters();
    let content = Content::load(dir.path()).unwrap();
    let water = content.blocks.id("test:water").unwrap();
    let mut chunk = Chunk::uniform(water);
    for (index, code) in [(1, "andesite"), (2, "plant"), (3, "stem")] {
        let inner = Some(content.blocks.id(&format!("test:{code}")).unwrap());
        chunk.set_environment(
            LocalIndex(index),
            CellState {
                block: water,
                inner,
            },
        );
    }
    let bytes = chunk.to_saved_bytes(&content);
    let restored = Chunk::from_saved_bytes(&bytes, &content).unwrap();
    assert_eq!(restored.cells.storage, chunk.cells.storage);
    assert_eq!(
        restored.cells.inner.keys().copied().collect::<Vec<_>>(),
        [LocalIndex(3)]
    );
    // An index beyond the code table cannot name any block. Only the empty table of
    // blanks follows it.
    let mut broken = bytes;
    let last = broken.len() - 2;
    broken[last] = 9;
    assert!(matches!(
        Chunk::from_saved_bytes(&broken, &content),
        Err(CodecError::Corrupt(_))
    ));
}
