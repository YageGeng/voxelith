//! Lumps of clay, the patterns built up from them, and the shapes of the finished pieces.
use std::path::Path;

use serde_json::{Value, json};
use voxelith_core::{
    Blank, BlockId, BlockRegistry, BlockShape, BlockSupport, CellNote, Chunk,
    Content, DropEntry, LocalIndex, Pattern, ShapeBox, ToolKind, Translations,
    VoxelFace, VoxelLayer, Work,
};

use super::Fixtures;

impl Fixtures {
    /// Add clay, its lump and a raw pot with a pattern to the pack of stone.
    pub(super) fn pottery() -> tempfile::TempDir {
        let dir = Self::crafting();
        Self::write_block(&dir, "lump", Self::lump());
        Self::write_block(&dir, "pot", Self::pot());
        let clay = json!({"code": "clay", "texture": "rock",
                          "tags": ["clay"], "places": "lump"});
        Self::write(&dir, "items/clay", clay);
        Self::write(&dir, "clayforming/pot", Self::cup());
        dir
    }

    /// The fields of a valid lump of clay.
    fn lump() -> Value {
        json!({"solid": false, "craft": {"work": "clay"}, "no_item": true,
               "support": "below", "textures": {"all": "rock"},
               "shape": {"boxes": [[4, 0, 4, 12, 3, 12]]}})
    }

    /// The fields of a block that takes its form from the pattern.
    pub(super) fn pot() -> Value {
        json!({"solid": true, "support": "below",
               "shape": {"pattern": "pot"}, "textures": {"all": "rock"}})
    }

    /// A pattern with a floor of 36 voxels and two layers of 20 for the wall.
    fn cup() -> Value {
        json!({"blank": "lump", "output": "pot", "layers": [
            {"rows": vec!["######"; 6]},
            {"rows": ["######", "#....#", "#....#", "#....#", "#....#", "######"],
             "repeat": 2},
        ]})
    }

    /// Finish a shape by dabs in random order, and keep every step of the work.
    fn build(pattern: &Pattern, rng: &mut fastrand::Rng) -> Vec<Blank> {
        let mut steps = vec![pattern.start()];
        while let Some(blank) = steps.last().filter(|b| !pattern.is_done(b)) {
            let left: Vec<_> = pattern.todo(blank).voxels().collect();
            let at = *rng.choice(&left).expect("work left");
            steps.push(pattern.shape(*blank, at).expect("a voxel to fill"));
        }
        steps
    }

    /// Turn the order of all blocks and items around, so that most IDs change.
    pub(super) fn turned(content: &Content) -> [Vec<String>; 2] {
        let mut blocks = content.blocks.codes();
        // The air keeps its place.
        blocks.split_at_mut(1).1.reverse();
        let mut items = content.items.codes();
        // The items of blocks come first, in the order of their blocks.
        let defs = content.items.iter().map(|(_, def)| def);
        let blocks_first = defs.filter(|def| def.block.is_some()).count();
        let (placed, others) = items.split_at_mut(blocks_first);
        placed.reverse();
        others.reverse();
        [blocks, items]
    }
}

/// Patterns, clay and lumps follow the server's order and its smaller tables.
#[test]
fn clay_follows_negotiated_ids() {
    let dir = Fixtures::pottery();
    let local = Content::load(dir.path()).unwrap();
    let check = |content: &Content, whole: bool| {
        let item = |code: &str| content.items.id(code).unwrap();
        let clay = content.items.def(item("test:clay")).unwrap();
        let axe = content.items.def(item("test:axe")).unwrap();
        assert!(content.patterns.is_tool(clay, Work::Clay));
        // Neither craft lends its material to the other one.
        assert!(!content.patterns.is_tool(clay, Work::Knapping));
        assert!(!content.patterns.is_tool(axe, Work::Clay));
        let lump = content.blocks.id("test:lump").unwrap();
        assert_eq!(clay.placed(), Some(lump));
        assert_eq!(content.becomes_blank(clay), Some(Work::Clay));
        assert_eq!(content.becomes_blank(axe), None);
        assert_eq!(content.blocks.work(lump), Some(Work::Clay));
        assert_eq!(content.blocks.work(BlockId::AIR), None);
        let shapes: Vec<_> = content.patterns.of(lump).collect();
        assert_eq!(shapes.len(), usize::from(whole));
        for pattern in shapes {
            assert_eq!((pattern.blank, pattern.work), (lump, Work::Clay));
            assert_eq!(pattern.output, item("test:pot"));
            assert_eq!(pattern.layers.len(), 3);
        }
        // The form of the block does not depend on the pattern once it is loaded.
        let Some(pot) = content.blocks.id("test:pot") else {
            return;
        };
        let pot = content.blocks.def(pot).unwrap();
        assert!(!pot.shape.faces().is_empty() && pot.work().is_none());
    };
    check(&local, true);
    let [mut blocks, mut items] = Fixtures::turned(&local);
    check(&local.reordered(&blocks, &items).unwrap(), true);
    // A server without the pot offers no shape for the same lump.
    items.retain(|code| code != "test:pot");
    blocks.retain(|code| code != "test:pot");
    check(&local.reordered(&blocks, &items).unwrap(), false);
}

/// Each mistake in a clay pattern names its field, and no pack needs one.
#[test]
fn clay_files_are_checked() {
    let dir = Fixtures::pottery();
    let layer = |rows: Value| json!({"rows": rows});
    let solid = || layer(json!(vec!["######"; 6]));
    let row = |index: usize, row: &str| {
        let mut rows = vec!["######"; 6];
        rows[index] = row;
        json!([layer(json!(rows))])
    };
    let on_floor = |rows: [&str; 4]| json!([solid(), layer(json!(rows))]);
    let repeated = |count: u32| json!([solid(), {"rows": vec!["######"; 6], "repeat": count}]);
    for (field, value, expected) in [
        ("blank", json!("nothing"), "blank"),
        ("blank", json!("andesite"), "blank"),
        ("output", json!("nothing"), "output"),
        ("height", json!(3), "height"),
        ("layers", json!([]), "layers"),
        ("layers", repeated(16), "layers"),
        ("layers", repeated(0), "layers[1].repeat"),
        ("layers", repeated(256), "layers[1].repeat"),
        // Only even squares up to a whole cell have their middle in its middle.
        ("layers", json!([layer(json!([]))]), "layers[0].rows"),
        ("layers", json!([layer(json!(["#"]))]), "layers[0].rows"),
        (
            "layers",
            json!([layer(json!(vec!["#####"; 5]))]),
            "layers[0].rows",
        ),
        (
            "layers",
            json!([layer(json!(vec!["#".repeat(18); 18]))]),
            "layers[0].rows",
        ),
        ("layers", row(2, "#####"), "layers[0].rows[2]"),
        ("layers", row(5, "#######"), "layers[0].rows[5]"),
        ("layers", row(0, "##o###"), "layers[0].rows[0]"),
        ("layers", row(4, "##土#"), "layers[0].rows[4]"),
        (
            "layers",
            on_floor(["....", "....", "....", "...."]),
            "layers[1].rows",
        ),
    ] {
        Fixtures::write(&dir, "clayforming/pot", Fixtures::cup());
        Fixtures::change(&dir, "clayforming/pot", field, value);
        Fixtures::rejected(&dir, "clayforming/pot", expected, &[]);
    }
    // Every part of a layer needs clay below it, and corners give no hold.
    for (rows, valid) in [
        (["#......#", "........"], true),
        (["##......", "........"], true),
        (["#.......", ".#......"], false),
        ([".#......", "........"], false),
    ] {
        let mut upper = vec!["........"; 8];
        upper[..2].copy_from_slice(&rows);
        let posts = ["#......#"].into_iter().chain(vec!["........"; 7]);
        let posts: Vec<_> = posts.collect();
        let layers = json!([layer(json!(posts)), layer(json!(upper))]);
        Fixtures::write(&dir, "clayforming/pot", Fixtures::cup());
        Fixtures::change(&dir, "clayforming/pot", "layers", layers);
        if valid {
            Content::load(dir.path()).expect("supported layer");
        } else {
            Fixtures::rejected(&dir, "clayforming/pot", "layers[1].rows", &[]);
        }
    }
    // The finished piece names the pattern, so a lump can make it in one way only.
    Fixtures::write(&dir, "clayforming/pot", Fixtures::cup());
    Fixtures::write(&dir, "clayforming/twin", Fixtures::cup());
    Fixtures::rejected(&dir, "clayforming/twin", "output", &[]);
    Fixtures::change(&dir, "clayforming/twin", "output", "andesite");
    let content = Content::load(dir.path()).unwrap();
    let lump = content.blocks.id("test:lump").unwrap();
    assert_eq!(content.patterns.of(lump).count(), 2);
}

/// Each craft accepts only its own blanks, and a pack may know just one of them.
#[test]
fn crafts_keep_to_their_own_blanks() {
    let dir = Fixtures::workshop();
    let content = Content::load(dir.path()).expect("no clay in this pack");
    let mut items = content.items.iter().map(|(_, def)| def);
    assert!(!items.any(|def| content.patterns.is_tool(def, Work::Clay)));
    Fixtures::write_block(&dir, "lump", Fixtures::lump());
    let cup = Fixtures::cup();
    Fixtures::write(&dir, "clayforming/head", cup);
    Fixtures::change(&dir, "clayforming/head", "output", "head");
    Content::load(dir.path()).expect("both crafts at once");
    Fixtures::change(&dir, "clayforming/head", "blank", "blank");
    Fixtures::rejected(&dir, "clayforming/head", "blank", &["clay"]);
    Fixtures::change(&dir, "clayforming/head", "blank", "lump");
    Fixtures::change(&dir, "knapping/head", "blank", "lump");
    Fixtures::rejected(&dir, "knapping/head", "blank", &["knapping"]);
}

/// A lump shows its own boxes, has no item and stays out of the water.
#[test]
fn lumps_are_checked() {
    let dir = Fixtures::pottery();
    let full = json!({"boxes": [[0, 0, 0, 16, 16, 16]]});
    let painted = json!({"boxes": [
        {"box": [0, 0, 0, 16, 16, 16], "texture": "rock"},
    ]});
    let airy = json!({"boxes": [
        {"box": [4, 0, 4, 12, 3, 12], "no_collision": true},
    ]});
    let plant = json!({"plant": [4, 0, 4, 12, 3, 12]});
    for (field, value, expected) in [
        ("shape", json!("cube"), "shape"),
        ("shape", full, "shape"),
        // Its own texture keeps the box from becoming a plain cube.
        ("shape", painted, "shape"),
        // Nobody could aim at it.
        ("shape", airy, "shape"),
        ("shape", json!({"boxes": []}), "shape"),
        ("shape", plant, "shape"),
        ("shape", json!({"pattern": "pot"}), "shape"),
        ("no_item", json!(false), "no_item"),
        ("render", json!("cutout"), "render"),
        ("fluid", json!(true), "render"),
        ("water", json!("holds"), "water"),
        ("craft.work", json!("glazing"), "craft.work"),
        ("craft.work", json!(true), "craft.work"),
        // The old name of the field for stone.
        ("knapping", json!(true), "knapping"),
    ] {
        Fixtures::write_block(&dir, "lump", Fixtures::lump());
        Fixtures::change(&dir, "blocks/lump", field, value);
        Fixtures::rejected(&dir, "blocks/lump", expected, &[]);
    }
    let mut bare = Fixtures::lump();
    bare.as_object_mut().unwrap().remove("shape");
    Fixtures::write_block(&dir, "lump", bare);
    Fixtures::rejected(&dir, "blocks/lump", "shape", &[]);
}

/// A block may take its form from a pattern of its pack, and add boxes to it.
#[test]
fn pattern_shapes_are_checked() {
    let dir = Fixtures::pottery();
    let pot = |shape: Value| {
        Fixtures::write_block(&dir, "pot", Fixtures::pot());
        Fixtures::change(&dir, "blocks/pot", "shape", shape);
    };
    for (shape, expected, word) in [
        (json!({"pattern": "jug"}), "shape.pattern", "jug"),
        // No name leads out of the folder.
        (
            json!({"pattern": "../clayforming/pot"}),
            "shape.pattern",
            "",
        ),
        (json!({"pattern": 5}), "shape", "pattern"),
        (
            json!({"pattern": "pot", "plant": [4, 0, 4, 12, 3, 12]}),
            "shape",
            "pattern",
        ),
        (
            json!({"pattern": "pot", "boxes": [[0, 0, 0, 17, 1, 1]]}),
            "shape",
            "boxes[0]",
        ),
    ] {
        pot(shape);
        Fixtures::rejected(&dir, "blocks/pot", expected, &[word]);
    }
    let soil = ShapeBox {
        min: [6, 1, 6],
        max: [10, 2, 10],
    };
    pot(json!({"pattern": "pot", "boxes": [[6, 1, 6, 10, 2, 10]]}));
    let content = Content::load(dir.path()).unwrap();
    let filled = Fixtures::block(&content.blocks, "test:pot");
    assert_eq!(filled.shape.boxes(), [soil]);
    assert_eq!(filled.art.part_textures.len(), 1);
    // An item has no pack of patterns to look into, its model stands on its own.
    pot(json!({"pattern": "pot"}));
    Fixtures::change(&dir, "items/clay", "model", json!({"pattern": "pot"}));
    Fixtures::change(&dir, "items/clay", "textures", json!({"all": "rock"}));
    Fixtures::rejected(&dir, "items/clay", "model", &["pattern"]);
}

/// The finished block has exactly the form of the work that led to it.
#[test]
fn blocks_look_like_the_finished_work() {
    let dir = Fixtures::pottery();
    let test = Content::load(dir.path()).unwrap();
    let base = Fixtures::bundled();
    let mut rng = fastrand::Rng::with_seed(3);
    for (content, lump, count) in
        [(&test, "test:lump", 1), (&base, "base:clay-lump", 18)]
    {
        let lump = content.blocks.id(lump).unwrap();
        let patterns: Vec<_> = content.patterns.of(lump).collect();
        assert_eq!(patterns.len(), count);
        for pattern in patterns {
            let done = Fixtures::build(pattern, &mut rng).pop().unwrap();
            let item = content.items.def(pattern.output).unwrap();
            let block = content.blocks.def(item.block.unwrap()).unwrap();
            if block.code == "base:bowl-raw" {
                // The panel shapes one of the four bowls that stand in each other.
                continue;
            }
            let built = pattern.built(&done);
            assert_eq!(block.shape.faces(), VoxelLayer::faces(&built));
            // Players walk around the whole piece and aim at it as a single box.
            let [bounds] =
                block.shape.collision_boxes().collect::<Vec<_>>()[..]
            else {
                panic!("one box around {}", block.code);
            };
            let height = pattern.layers.len() as u8;
            assert_eq!((bounds.min[1], bounds.max[1]), (0, height));
            let inside = |(x, z)| {
                (bounds.min[0]..bounds.max[0]).contains(&x)
                    && (bounds.min[2]..bounds.max[2]).contains(&z)
            };
            let voxels = pattern.layers.iter().copied();
            assert!(voxels.flat_map(VoxelLayer::voxels).all(inside));
            assert!(!block.shape.is_full() && !block.shape.is_plant());
            assert_eq!(block.shape.covered_faces(), 0);
            // Light passes, and nothing stands on a rim.
            assert_eq!((block.light_opacity, block.supports()), (0, false));
        }
    }
    // The pot of the test pack is 6 wide and 3 high in the middle of its cell.
    let pot = Fixtures::block(&test.blocks, "test:pot");
    let expected = ShapeBox {
        min: [5, 0, 5],
        max: [11, 3, 11],
    };
    assert!(matches!(
        &pot.shape,
        BlockShape::Pattern { bounds, .. } if *bounds == expected
    ));
}

/// Any order of dabs ends with exactly the shape, and never takes two pieces at once.
#[test]
fn every_shipped_pot_can_be_built() {
    let content = Fixtures::bundled();
    let lump = content.blocks.id("base:clay-lump").unwrap();
    let mut rng = fastrand::Rng::with_seed(7);
    let mut names = Vec::new();
    for pattern in content.patterns.of(lump) {
        let item = content.items.def(pattern.output).unwrap();
        names.push(item.code.as_str());
        let voxels: u32 = pattern.layers.iter().map(VoxelLayer::count).sum();
        for _ in 0..200 {
            let steps = Fixtures::build(pattern, &mut rng);
            assert_eq!(pattern.material(&steps[0]), 1);
            for pair in steps.windows(2) {
                assert!(pattern.fits(&pair[0]), "{}", item.code);
                let [before, after] =
                    [&pair[0], &pair[1]].map(|step| pattern.material(step));
                assert!(before <= after && after <= before + 1);
            }
            let [.., before, done] = &steps[..] else {
                panic!("more than one dab");
            };
            // The exact amount of clay is enough, because it runs out with the last dab.
            let clay = pattern.material(done);
            assert_eq!(u32::from(clay), voxels.div_ceil(25));
            assert_eq!(pattern.material(before), clay - 1);
            let mut built = pattern.built(done);
            assert_eq!(built.pop(), Some(VoxelLayer::default()));
            assert_eq!(built, *pattern.layers);
        }
    }
    assert_eq!(
        names,
        [
            "bowl",
            "cooking-pot",
            "crock",
            "crucible",
            "flowerpot",
            "mould-anvil",
            "mould-axe",
            "mould-bell",
            "mould-hammer",
            "mould-helve-head",
            "mould-hoe",
            "mould-ingot",
            "mould-knife",
            "mould-pickaxe",
            "mould-prospecting-pick",
            "mould-shovel",
            "mould-sword",
            "storage-vessel"
        ]
        .map(|name| format!("base:{name}-raw"))
    );
}

/// The shipped pots stay within the size, the clay and the detail that were agreed on.
#[test]
fn shipped_pots_keep_their_limits() {
    let content = Fixtures::bundled();
    let lump = content.blocks.id("base:clay-lump").unwrap();
    for (code, pieces, quads) in [
        ("flowerpot-raw", 9, 200),
        ("bowl-raw", 9, 200),
        ("cooking-pot-raw", 18, 450),
        ("storage-vessel-raw", 24, 450),
    ] {
        let code = format!("base:{code}");
        let output = content.items.id(&code).unwrap();
        let pattern = content.patterns.get(lump, output).unwrap();
        let block = Fixtures::block(&content.blocks, &code);
        let faces: &[VoxelFace] = block.shape.faces();
        assert!(faces.len() <= quads, "{code} has {} faces", faces.len());
        let done = Blank {
            layer: pattern.layers.len() as u8,
            voxels: VoxelLayer::default(),
            ..pattern.start()
        };
        let clay = pattern.material(&done);
        assert!(clay <= pieces, "{code} takes {clay} pieces");
        let inside = |(x, z)| (1..15).contains(&x) && (1..15).contains(&z);
        let voxels = pattern.layers.iter().copied();
        assert!(voxels.flat_map(VoxelLayer::voxels).all(inside), "{code}");
        assert!(pattern.layers.len() <= 15, "{code}");
        // A raw piece breaks by hand, drops itself and needs firm ground.
        assert_eq!((block.solid, block.mining.tool), (true, None), "{code}");
        assert_eq!(block.support, Some(BlockSupport::Below), "{code}");
        assert_eq!(block.mining.drops, [DropEntry::one(output)], "{code}");
    }
}

/// Clay comes out of its soils by the shovel, and goes down as a lump of its own.
#[test]
fn shipped_clay_is_complete() {
    let content = Fixtures::bundled();
    let clay = content.items.id("base:clay").unwrap();
    let def = content.items.def(clay).unwrap();
    let lump = content.blocks.id("base:clay-lump").unwrap();
    assert_eq!((def.placed(), def.max_stack), (Some(lump), 64));
    let tools = content
        .items
        .iter()
        .filter(|(_, def)| content.patterns.is_tool(def, Work::Clay));
    assert_eq!(tools.map(|(id, _)| id).collect::<Vec<_>>(), [clay]);
    Fixtures::assert_drops(&content, "clay-lump", "clay");
    let four = [DropEntry {
        count: 4..=4,
        ..DropEntry::one(clay)
    }];
    for code in ["base:clay-soil", "base:clay-soil-grass"] {
        let soil = Fixtures::block(&content.blocks, code);
        assert!(soil.solid && soil.shape.is_full(), "{code}");
        assert_eq!(
            (soil.mining.tool, soil.mining.tier),
            (Some(ToolKind::Shovel), 0),
            "{code}"
        );
        assert_eq!(soil.mining.drops, four, "{code}");
    }
    let lang =
        Translations::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
    // The lump has no item, so only the hint above the hotbar names it.
    for (language, name) in [("zh_cn", "黏土坯"), ("en_us", "Clay Lump")] {
        assert_eq!(lang.get(language, "block.base.clay-lump"), Some(name));
    }
}

/// Unfinished pots survive a save with their layer, under whatever IDs they get.
#[test]
fn started_clay_round_trips() {
    let dir = Fixtures::pottery();
    let content = Content::load(dir.path()).unwrap();
    let lump = content.blocks.id("test:lump").unwrap();
    let pot = content.items.id("test:pot").unwrap();
    let pattern = content.patterns.get(lump, pot).unwrap();
    let mut rng = fastrand::Rng::with_seed(5);
    let mut steps = Fixtures::build(pattern, &mut rng);
    // The last step is a finished pot, which leaves the cell at once.
    steps.pop();
    assert_eq!(steps.last().unwrap().layer, 2);
    let mut chunk = Chunk::uniform(BlockId::AIR);
    for (index, &blank) in (0..).zip(&steps) {
        chunk.set_edited(LocalIndex(index), lump);
        chunk
            .notes
            .insert(LocalIndex(index), CellNote::Blank(blank));
    }
    // One more lump waits for the choice of a shape.
    chunk.set_edited(LocalIndex(32767), lump);
    let bytes = chunk.to_saved_bytes(&content);
    let restored = Chunk::from_saved_bytes(&bytes, &content).unwrap();
    assert_eq!(restored.notes, chunk.notes);
    assert_eq!(restored.cells, chunk.cells);

    let [blocks, items] = Fixtures::turned(&content);
    let other = content.reordered(&blocks, &items).unwrap();
    let moved = Chunk::from_saved_bytes(&bytes, &other).unwrap();
    let output = other.items.id("test:pot").unwrap();
    assert_ne!(output, pot);
    let expected = steps
        .iter()
        .map(|&step| CellNote::Blank(Blank { output, ..step }));
    assert!(moved.notes.into_values().eq(expected));
}

/// Clay that no longer leads anywhere turns into an untouched lump instead of a lost chunk.
#[test]
fn unusable_clay_restores_an_untouched_lump() {
    let dir = Fixtures::pottery();
    let content = Content::load(dir.path()).unwrap();
    let lump = content.blocks.id("test:lump").unwrap();
    let pot = content.items.id("test:pot").unwrap();
    let pattern = content.patterns.get(lump, pot).unwrap();
    let rock = content.blocks.id("test:andesite").unwrap();
    // One voxel in the first layer of the wall.
    let started: VoxelLayer = [(5, 7)].into_iter().collect();
    let work = Blank {
        output: pot,
        layer: 1,
        voxels: started,
    };
    let good = Fixtures::save_work(&content, lump, work);
    let load = |content: &Content| Fixtures::load_work(content, &good);
    assert_eq!(load(&content), (lump, Some(work)));
    let clay = content.items.id("test:clay").unwrap();
    let hollow: VoxelLayer = [(7, 7)].into_iter().collect();
    for (block, output, layer, voxels) in [
        // Another block, no such pattern, and a layer that never comes.
        (rock, pot, 1, started),
        (lump, clay, 1, started),
        (lump, pot, 3, VoxelLayer::default()),
        (lump, pot, 200, VoxelLayer::default()),
        // Clay in the hollow, and a wall that should have led to the next layer.
        (lump, pot, 1, hollow),
        (lump, pot, 1, pattern.layers[1]),
    ] {
        let work = Blank {
            output,
            layer,
            voxels,
        };
        let bytes = Fixtures::save_work(&content, block, work);
        assert_eq!(Fixtures::load_work(&content, &bytes), (block, None));
    }
    // The next version of the pack makes the pot smaller, then drops it altogether.
    let mut file = Fixtures::cup();
    file["layers"] = json!([{"rows": vec!["####"; 4], "repeat": 3}]);
    Fixtures::write(&dir, "clayforming/pot", &file);
    assert_eq!(load(&Content::load(dir.path()).unwrap()), (lump, None));
    std::fs::remove_file(dir.path().join("test/blocks/pot.json")).unwrap();
    std::fs::remove_dir_all(dir.path().join("test/clayforming")).unwrap();
    let without = Content::load(dir.path()).unwrap();
    let lump = without.blocks.id("test:lump").unwrap();
    assert_eq!(load(&without), (lump, None));
}
