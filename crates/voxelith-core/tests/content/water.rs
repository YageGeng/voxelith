//! Blocks that share their cell with water, and the stems that grow in it.
use std::{collections::BTreeMap, sync::Arc};

use glam::IVec3;
use serde_json::{Value, json};
use voxelith_core::{
    BlockPos, CellState, ChestSlots, Chunk, CodecError, Content, Face,
    LocalIndex, TextureRef, WaterUse, WindMode,
};

use super::Fixtures;

impl Fixtures {
    /// Add water, a slab, a stem and a reed pair to the pack of stone, plants and snow.
    pub(super) fn waters() -> tempfile::TempDir {
        let dir = Self::plants();
        Self::write(&dir, "models/tip", Self::card());
        for (code, block) in [
            (
                "water",
                json!({
                    "solid": false, "fluid": true, "textures": {"all": "rock"}
                }),
            ),
            (
                "slab",
                json!({
                    "solid": true, "water": "holds", "textures": {"all": "rock"},
                    "shape": {"boxes": [[0, 0, 0, 16, 8, 16]]}
                }),
            ),
            (
                "stem",
                json!({
                    "solid": false, "water": "needs", "replaceable": true,
                    "support": {"below": ["test:andesite", "test:stem"]},
                    "shape": {"plant": [2, 0, 2, 14, 16, 14]},
                    "models": ["leaf"], "plant": {"tips": ["tip"]}
                }),
            ),
            (
                "reed",
                json!({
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
    pub(super) fn cell(
        content: &Content,
        block: &str,
        inner: Option<&str>,
    ) -> CellState {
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
    for (code, water, tips, wind) in [
        ("andesite", WaterUse::Displaces, 0, WindMode::None),
        ("plant", WaterUse::Displaces, 0, WindMode::Normal),
        ("slab", WaterUse::Holds, 0, WindMode::None),
        ("reed", WaterUse::Holds, 0, WindMode::Normal),
        ("stem", WaterUse::Needs, 1, WindMode::Aquatic),
    ] {
        let id = content.blocks.id(&format!("test:{code}")).unwrap();
        let def = content.blocks.def(id).unwrap();
        let plant = def.plant.as_ref();
        let count = plant.map_or(0, |it| it.tips.len());
        let fields = (def.water, count, def.art.wind);
        assert_eq!(fields, (water, tips, wind), "{code}");
    }
    let cube = json!({"solid": true, "textures": {"all": "rock"}});
    let stem: Value = serde_json::from_slice(
        &std::fs::read(dir.path().join("test/blocks/stem.json")).unwrap(),
    )
    .unwrap();
    let reed = json!({
        "solid": false, "water": "holds",
        "shape": {"plant": [2, 0, 2, 14, 16, 14]}
    });
    let with = |base: &Value, key: &str, value| {
        let mut block = base.clone();
        let place = key.split('.').fold(&mut block, |at, key| &mut at[key]);
        *place = value;
        block
    };
    // A coral lives in water without following the current.
    let single = with(&stem, "plant.tips", json!([]));
    Fixtures::write_block(&dir, "coral", with(&single, "wind", "none".into()));
    let coral = Content::load(dir.path()).unwrap().blocks;
    let coral = Fixtures::block(&coral, "test:coral");
    assert_eq!(
        (coral.water, coral.art.wind),
        (WaterUse::Needs, WindMode::None)
    );
    std::fs::remove_file(dir.path().join("test/blocks/coral.json")).unwrap();
    for (block, key) in [
        // Only the cards of a plant can move.
        (with(&cube, "wind", "normal".into()), "wind"),
        (with(&cube, "wind", "leaves".into()), "wind"),
        // The wind does not reach the ground of a lake, nor a current dry land.
        (with(&stem, "wind", "tall".into()), "wind"),
        (with(&reed, "wind", "aquatic".into()), "wind"),
        // Its root would tremble with it.
        (with(&reed, "wind", "leaves".into()), "wind"),
        (with(&reed, "wind", "stormy".into()), "wind"),
        (with(&cube, "water", "holds".into()), "water"),
        (with(&cube, "water", "maybe".into()), "water"),
        // Light does not see what stands in the water.
        (with(&stem, "light_emission", 9.into()), "water"),
        (
            with(&with(&cube, "fluid", true.into()), "water", "needs".into()),
            "water",
        ),
        (
            with(&stem, "plant.tips", json!(["tip", "tip"])),
            "plant.tips",
        ),
        (with(&stem, "plant.tips", json!(["none"])), "plant.tips[0]"),
        // Nothing can grow on top of a plant that does not carry itself.
        (with(&stem, "support", "below".into()), "plant.tips"),
        // Vines hang in the air only.
        (
            with(
                &with(&stem, "support", "above".into()),
                "plant.tips",
                json!([]),
            ),
            "water",
        ),
    ] {
        Fixtures::write_block(&dir, "stem", block);
        Fixtures::rejected(&dir, "blocks/stem", key, &[]);
    }
}

/// Physics and picking look into water, but only at the surface of snow and stone.
#[test]
fn cells_resolve_what_stands_in_water() {
    let dir = Fixtures::waters();
    let basket = json!({
        "solid": false, "water": "holds", "container": {"slots": 3},
        "textures": {"all": "rock"}, "shape": {"boxes": [[0, 0, 0, 16, 8, 16]]}
    });
    Fixtures::write_block(&dir, "basket", basket);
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
        // A container fits by its shape, but nobody could open it in there.
        ("test:water", Some("test:basket"), "test:basket", true, 0),
        ("test:snow", Some("test:basket"), "test:snow", false, 1),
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
        ("table", json!([[0, 14, 0, 16, 16, 16]])),
        ("low", json!([[0, 0, 0, 16, 12, 16]])),
    ] {
        let block = json!({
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
    // An index beyond the code table cannot name any block. Only the empty tables
    // of blanks, anvils, ropes, signs and farms follow it.
    let broken = Fixtures::forged(&bytes, |body| {
        let last = body.len() - 6;
        body[last] = 9;
    });
    assert!(matches!(
        Chunk::from_saved_bytes(&broken, &content),
        Err(CodecError::Corrupt(_))
    ));
}

/// Only a fluid names a haze, and only one that exists.
#[test]
fn fog_belongs_to_fluids() {
    let base = Fixtures::base();
    let [fresh, salt, sand] =
        ["base:water-fresh", "base:water-salt", "base:sand"]
            .map(|code| Fixtures::block(&base, code).art.fog);
    assert!(fresh.is_some() && fresh == salt && sand.is_none());
    let dir = Fixtures::crafting();
    for (fluid, name, reason) in [
        (false, "base:water-fog", "only a fluid"),
        (true, "missing", "unknown colormap test:missing"),
    ] {
        let block = json!({
            "code": "rock", "solid": false, "fluid": fluid, "fog": name,
            "textures": {"all": "rock"}
        });
        Fixtures::write(&dir, "blocks/rock", &block);
        Fixtures::rejected(&dir, "blocks/rock", "fog", &[reason]);
    }
}

/// A pack may override a single fluid face with an independent strip.
#[test]
fn fluids_accept_independent_strips() {
    let registry = Fixtures::base();
    for (_, fluid) in registry.iter().filter(|(_, def)| def.fluid) {
        for texture in &fluid.art.textures {
            assert!(matches!(texture, TextureRef::Strip { frames: 32, .. }));
            assert!(texture.path().ends_with("block/water_still.png"));
        }
    }
    let dir = Fixtures::crafting();
    let pack = dir.path().join("test");
    for (name, height) in [("a", 32), ("b", 64)] {
        image::RgbaImage::new(16, height)
            .save(pack.join(format!("textures/{name}.png")))
            .unwrap();
    }
    let block = json!({
        "code": "water", "solid": false, "fluid": true,
        "textures": {"all": {"strip":"a"}, "west": {"strip":"b"}}
    });
    Fixtures::write(&dir, "blocks/water", &block);
    let blocks = Content::load(dir.path()).unwrap().blocks;
    let water = Fixtures::block(&blocks, "test:water");
    assert!(
        water.art.textures[Face::West as usize]
            .path()
            .ends_with("b.png")
    );
    assert!(
        water.art.textures[Face::East as usize]
            .path()
            .ends_with("a.png")
    );
}
