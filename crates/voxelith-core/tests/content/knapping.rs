//! Blanks, the patterns struck out of them, and the unfinished ones in saved chunks.
use serde_json::{Value, json};
use voxelith_core::{
    Blank, BlockId, Chunk, CodecError, Content, ContentError, Ingredient,
    ItemId, LocalIndex, Pattern, RecipeShape, Translations, VoxelLayer,
};

use super::Fixtures;

impl Fixtures {
    /// Add a blank, a hammerstone that places it, a head and its pattern to the pack of stone.
    fn workshop() -> tempfile::TempDir {
        let dir = Self::crafting();
        Self::write_block(&dir, "blank", Self::blank());
        for (file, body) in [
            (
                "items/pebble",
                json!({"code": "pebble", "texture": "rock",
                       "tags": ["hammerstone"], "places": "blank"}),
            ),
            ("items/head", json!({"code": "head", "texture": "rock"})),
            ("knapping/head", Self::square()),
        ] {
            Self::write(&dir, file, &body);
        }
        dir
    }

    /// Replace one file of the test pack.
    fn write(dir: &tempfile::TempDir, file: &str, body: &Value) {
        let path = dir.path().join(format!("test/{file}.json"));
        let folder = path.parent().expect("file inside the pack");
        std::fs::create_dir_all(folder).expect("pack directory");
        std::fs::write(path, body.to_string()).expect("pack file");
    }

    /// The fields of a valid blank.
    fn blank() -> Value {
        json!({"solid": false, "knapping": true, "no_item": true,
               "support": "below", "textures": {"all": "rock"}})
    }

    /// A pattern that keeps four voxels in the middle of the plate.
    fn square() -> Value {
        let rows: Vec<_> = (0..10)
            .map(|z| match z {
                4 | 5 => "....##....",
                _ => "..........",
            })
            .collect();
        json!({"blank": "blank", "pattern": rows, "output": "head"})
    }

    /// Name the path of the field that a pack fails on.
    fn invalid_field(dir: &tempfile::TempDir) -> String {
        match Self::error(dir.path()) {
            ContentError::Invalid { path, .. }
            | ContentError::Json { path, .. } => path,
            // No field has the name of another kind of failure.
            error => error.to_string(),
        }
    }
}

/// Patterns, hammers and placed blocks follow the server's order and its smaller tables.
#[test]
fn patterns_follow_negotiated_ids() {
    let dir = Fixtures::workshop();
    let local = Content::load(dir.path()).unwrap();
    let check = |content: &Content, whole: bool| {
        let item = |code: &str| content.items.id(code);
        let blank = content.blocks.id("test:blank");
        let pebble = content.items.def(item("test:pebble").unwrap()).unwrap();
        let axe = content.items.def(item("test:axe").unwrap()).unwrap();
        assert!(content.patterns.is_hammer(pebble));
        assert!(!content.patterns.is_hammer(axe));
        // The item keeps its own look and only names what it lays down.
        assert_eq!((pebble.block, pebble.places), (None, blank));
        assert_eq!(pebble.placed(), blank);
        assert_eq!(axe.placed(), None);
        let rock = item("test:andesite").unwrap();
        let rock = content.items.def(rock).unwrap();
        assert_eq!(rock.placed(), rock.block);
        let Some(blank) = blank else { return };
        let def = content.blocks.def(blank).unwrap();
        assert!(def.knapping && def.shape.boxes() == [Pattern::PLATE]);
        let shapes: Vec<_> = content.patterns.of(blank).collect();
        assert_eq!(shapes.len(), usize::from(whole));
        for pattern in shapes {
            assert_eq!(pattern.blank, blank);
            assert_eq!(Some(pattern.output), item("test:head"));
            assert_eq!(pattern.waste(&Pattern::WHOLE), 96);
            assert_eq!(
                content.patterns.get(blank, pattern.output),
                Some(pattern)
            );
        }
        assert_eq!(content.patterns.of(rock.block.unwrap()).count(), 0);
        assert!(
            content
                .patterns
                .get(blank, item("test:axe").unwrap())
                .is_none()
        );
    };
    check(&local, true);
    let mut blocks = local.blocks.codes();
    blocks[1..].reverse();
    let mut items = local.items.codes();
    items[1..].reverse();
    assert_eq!(items[0], "test:andesite");
    check(&local.reordered(&blocks, &items).unwrap(), true);
    // A server without the head offers no shape, and one without the blank nothing to place.
    items.retain(|code| code != "test:head");
    check(&local.reordered(&blocks, &items).unwrap(), false);
    blocks.retain(|code| code != "test:blank");
    check(&local.reordered(&blocks, &items).unwrap(), false);
}

/// Each mistake in a pattern names its field.
#[test]
fn pattern_files_are_checked() {
    let dir = Fixtures::workshop();
    let empty = vec![".........."; 10];
    let with = |rows: &[(usize, &str)]| {
        let mut all = empty.clone();
        for &(index, row) in rows {
            all[index] = row;
        }
        json!(all)
    };
    for (field, value, expected) in [
        ("blank", json!("nothing"), "blank"),
        // The block exists, but nobody can strike it.
        ("blank", json!("andesite"), "blank"),
        ("output", json!("nothing"), "output"),
        ("pattern", json!(empty[..9]), "pattern"),
        ("pattern", with(&[(3, ".........")]), "pattern[3]"),
        ("pattern", with(&[(3, "...........")]), "pattern[3]"),
        ("pattern", with(&[(9, "....x.....")]), "pattern[9]"),
        ("pattern", with(&[(0, "....石..")]), "pattern[0]"),
        ("pattern", with(&[(3, "#.#.......")]), "pattern"),
        ("height", json!(2), "height"),
    ] {
        let mut file = Fixtures::square();
        file[field] = value;
        Fixtures::write(&dir, "knapping/head", &file);
        assert_eq!(Fixtures::invalid_field(&dir), expected, "{file}");
    }
    // The finished piece names the pattern, so a blank can make it in one way only.
    Fixtures::write(&dir, "knapping/head", &Fixtures::square());
    Fixtures::write(&dir, "knapping/other", &Fixtures::square());
    assert_eq!(Fixtures::invalid_field(&dir), "output");
    Fixtures::write_block(&dir, "flint", Fixtures::blank());
    let mut file = Fixtures::square();
    file["blank"] = json!("test:flint");
    Fixtures::write(&dir, "knapping/other", &file);
    let content = Content::load(dir.path()).unwrap();
    let flint = content.blocks.id("test:flint").unwrap();
    assert_eq!(content.patterns.of(flint).count(), 1);
}

/// A blank has a fixed shape, no item and no place in the water.
#[test]
fn blanks_and_placed_blocks_are_checked() {
    let dir = Fixtures::workshop();
    for (field, value, expected) in [
        ("shape", json!({"boxes": [[0, 0, 0, 16, 1, 16]]}), "shape"),
        ("shape", json!("cube"), "shape"),
        ("no_item", json!(false), "no_item"),
        ("render", json!("translucent"), "render"),
        ("fluid", json!(true), "render"),
        ("water", json!("holds"), "water"),
    ] {
        let mut block = Fixtures::blank();
        block[field] = value;
        Fixtures::write_block(&dir, "blank", block);
        assert_eq!(Fixtures::invalid_field(&dir), expected);
    }
    Fixtures::write_block(&dir, "blank", Fixtures::blank());
    // Omission alone selects the plate or the cube, for a blank and for any other block.
    for (code, mut block) in [
        ("blank", Fixtures::blank()),
        ("cube", json!({"solid": true, "textures": {"all": "rock"}})),
    ] {
        let valid = block.clone();
        block["shape"] = Value::Null;
        Fixtures::write_block(&dir, code, block);
        assert_eq!(Fixtures::invalid_field(&dir), "shape", "{code}");
        Fixtures::write_block(&dir, code, valid);
    }
    let pebble =
        |places| json!({"code": "pebble", "texture": "rock", "places": places});
    Fixtures::write(&dir, "items/pebble", &pebble("nothing"));
    assert_eq!(Fixtures::invalid_field(&dir), "places");
    // Any block of any pack can be laid down, also one with an item of its own.
    Fixtures::write(&dir, "items/pebble", &pebble("test:andesite"));
    let content = Content::load(dir.path()).unwrap();
    let id = content.items.id("test:pebble").unwrap();
    assert_eq!(
        content.items.def(id).unwrap().placed(),
        content.blocks.id("test:andesite")
    );
    // Nothing carries the tag any more, so nothing strikes.
    assert!(
        content
            .items
            .iter()
            .all(|(_, def)| !content.patterns.is_hammer(def))
    );
}

/// Any order of strikes ends with exactly the shape, and its rim is the shortest one.
#[test]
fn every_shipped_shape_can_be_finished() {
    let content = Fixtures::bundled();
    let blank = content.blocks.id("base:stone-blank").unwrap();
    let mut rng = fastrand::Rng::with_seed(7);
    let mut names = Vec::new();
    for pattern in content.patterns.of(blank) {
        let code = &content.items.def(pattern.output).unwrap().code;
        names.push(code.as_str());
        let whole = Pattern::WHOLE;
        let shape: VoxelLayer = whole
            .voxels()
            .filter(|&v| !pattern.is_waste(&whole, v))
            .collect();
        // Voxels beside the shape never lose their hold, so each takes a strike.
        let rim: Vec<_> = whole
            .voxels()
            .filter(|&(x, z)| {
                pattern.is_waste(&whole, (x, z))
                    && [(x - 1, z), (x + 1, z), (x, z - 1), (x, z + 1)]
                        .into_iter()
                        .any(|(x, z)| shape.has(x, z))
            })
            .collect();
        assert!((18..=28).contains(&rim.len()), "{code}: {}", rim.len());
        for round in 0..200 {
            let mut voxels = whole;
            let mut strikes = 0;
            while !pattern.is_done(&voxels) {
                assert!(pattern.fits(&voxels), "{code}");
                let left: Vec<_> = voxels
                    .voxels()
                    .filter(|&v| pattern.is_waste(&voxels, v))
                    .collect();
                assert_eq!(left.len() as u32, pattern.waste(&voxels));
                let mut choice = left;
                if round == 0 {
                    choice.retain(|voxel| rim.contains(voxel));
                }
                let at = *rng.choice(&choice).unwrap();
                let next = pattern.strike(voxels, at).unwrap();
                assert!(next.count() < voxels.count());
                voxels = next;
                strikes += 1;
            }
            assert_eq!(voxels, shape, "{code}");
            if round == 0 {
                assert_eq!(strikes, rim.len(), "{code}");
            }
        }
    }
    assert_eq!(
        names,
        [
            "base:stone-axe-head",
            "base:stone-knife-blade",
            "base:stone-pickaxe-head",
            "base:stone-shovel-head",
        ]
    );
}

/// A head looks like the shape it was struck from, and one stick makes the tool.
#[test]
fn shipped_heads_match_their_patterns_and_make_tools() {
    let content = Fixtures::bundled();
    let id = |name: &str| content.items.id(&format!("base:{name}")).unwrap();
    let blank = content.blocks.id("base:stone-blank").unwrap();
    let stone = content.items.def(id("stone")).unwrap();
    assert_eq!(stone.placed(), Some(blank));
    assert!(content.patterns.is_hammer(stone));
    let hammers = content
        .items
        .iter()
        .filter(|(_, def)| content.patterns.is_hammer(def));
    assert_eq!(hammers.count(), 1);
    Fixtures::assert_drops(&content, "stone-blank", "stone");
    for (head, tool) in [
        ("stone-axe-head", "stone-axe"),
        ("stone-knife-blade", "stone-knife"),
        ("stone-pickaxe-head", "stone-pickaxe"),
        ("stone-shovel-head", "stone-shovel"),
    ] {
        let output = id(head);
        let pattern = content.patterns.get(blank, output).unwrap();
        let def = content.items.def(output).unwrap();
        assert_eq!(def.max_stack, 64);
        // It stands on the palm with the northern edge up, so rows of the plate are heights.
        let boxes = def.model.as_ref().unwrap().shape.boxes();
        let whole = Pattern::WHOLE;
        let lowest = whole
            .voxels()
            .filter(|&voxel| !pattern.is_waste(&whole, voxel))
            .map(|(_, z)| z)
            .max()
            .unwrap();
        assert_eq!(boxes.iter().map(|part| part.min[1]).min(), Some(0));
        let outline: VoxelLayer = boxes
            .iter()
            .flat_map(|part| {
                (part.min[1]..part.max[1]).flat_map(move |y| {
                    (part.min[0]..part.max[0]).map(move |x| (x, lowest - y))
                })
            })
            .collect();
        assert!(pattern.is_done(&outline), "{head}");
        // The icon draws one big pixel per voxel, inside a dark outline.
        let icon = image::open(&def.texture).unwrap().to_rgba8();
        let drawn: VoxelLayer = whole
            .voxels()
            .filter(|&(x, z)| {
                let pixel = icon.get_pixel(2 * u32::from(x), 2 * u32::from(z));
                pixel[0] > 46
            })
            .collect();
        assert!(pattern.is_done(&drawn), "icon of {head}");
        let ways: Vec<_> = content
            .recipes
            .all()
            .iter()
            .filter(|recipe| recipe.output.0 == id(tool))
            .collect();
        assert_eq!(ways.len(), 1, "{tool}");
        assert_eq!((ways[0].output.1, ways[0].temporary), (1, false));
        assert_eq!(
            ways[0].shape,
            RecipeShape::Shaped {
                width: 1,
                height: 2,
                cells: vec![
                    Some(Ingredient::Item(output)),
                    Some(Ingredient::Item(id("stick"))),
                ],
                occupied_count: 2,
            }
        );
    }
    // Blocks without an item are named only by the hint above the hotbar.
    let root =
        std::path::Path::new(voxelith_core::BlockRegistry::BUNDLED_CONTENT);
    let lang = Translations::load(root).unwrap();
    assert_eq!(lang.get("zh_cn", "block.base.stone-blank"), Some("石坯"));
}

/// Unfinished work survives a save, and forgets nothing but the runtime IDs.
#[test]
fn started_blanks_round_trip() {
    let dir = Fixtures::workshop();
    let content = Content::load(dir.path()).unwrap();
    let blank = content.blocks.id("test:blank").unwrap();
    let head = content.items.id("test:head").unwrap();
    let pattern = *content.patterns.get(blank, head).unwrap();
    let mut chunk = Chunk::uniform(BlockId::AIR);
    let voxels = pattern.strike(Pattern::WHOLE, (3, 12)).unwrap();
    for (index, voxels) in [(5, Pattern::WHOLE), (32767, voxels)] {
        chunk.set_edited(LocalIndex(index), blank);
        let work = Blank {
            output: head,
            voxels,
        };
        chunk.blanks.insert(LocalIndex(index), work);
    }
    // A third blank without a choice needs no entry.
    chunk.set_edited(LocalIndex(6), blank);
    let bytes = chunk.to_saved_bytes(&content);
    let restored = Chunk::from_saved_bytes(&bytes, &content).unwrap();
    assert_eq!(restored.blanks, chunk.blanks);
    assert_eq!(restored.cells, chunk.cells);

    let mut items = content.items.codes();
    items[1..].rotate_left(1);
    let other = content.reordered(&content.blocks.codes(), &items).unwrap();
    let moved = Chunk::from_saved_bytes(&bytes, &other).unwrap();
    let output = other.items.id("test:head").unwrap();
    assert_ne!(output, head);
    assert_eq!(moved.blanks[&LocalIndex(5)].output, output);
    assert_eq!(moved.blanks[&LocalIndex(32767)].voxels, voxels);

    // The work belongs to the block, so nothing inherits it.
    let mut chunk = restored;
    chunk.set_edited(LocalIndex(5), blank);
    assert_eq!(chunk.blanks.len(), 2, "the same block keeps its work");
    chunk.set_environment(LocalIndex(5), BlockId::AIR);
    chunk.set_edited(LocalIndex(5), blank);
    assert_eq!(
        chunk.blanks.keys().copied().collect::<Vec<_>>(),
        [LocalIndex(32767)]
    );
}

/// Work that no longer leads anywhere turns into a whole blank instead of a lost chunk.
#[test]
fn unusable_work_restores_a_whole_blank() {
    let dir = Fixtures::workshop();
    let content = Content::load(dir.path()).unwrap();
    let blank = content.blocks.id("test:blank").unwrap();
    let head = content.items.id("test:head").unwrap();
    let pattern = *content.patterns.get(blank, head).unwrap();
    let rock = content.blocks.id("test:andesite").unwrap();
    let index = LocalIndex(77);
    let save = |block: BlockId, output: ItemId, voxels: VoxelLayer| {
        let mut chunk = Chunk::uniform(BlockId::AIR);
        chunk.set_edited(index, block);
        chunk.blanks.insert(index, Blank { output, voxels });
        chunk.to_saved_bytes(&content)
    };
    let started = pattern.strike(Pattern::WHOLE, (3, 3)).unwrap();
    let shape: VoxelLayer =
        [(7, 7), (8, 7), (7, 8), (8, 8)].into_iter().collect();
    assert!(pattern.is_done(&shape));
    let good = save(blank, head, started);
    let load = |bytes: &[u8], content: &Content| {
        let chunk = Chunk::from_saved_bytes(bytes, content).unwrap();
        assert!(!chunk.dirty);
        (chunk.get(index), chunk.blanks.get(&index).copied())
    };
    assert_eq!(load(&good, &content).1.unwrap().voxels, started);
    let axe = content.items.id("test:axe").unwrap();
    for (block, output, voxels) in [
        // Another block, no such pattern, nothing left to do, and a missing part.
        (rock, head, started),
        (blank, axe, started),
        (blank, head, shape),
        (blank, head, VoxelLayer::default()),
    ] {
        let bytes = save(block, output, voxels);
        assert_eq!(load(&bytes, &content), (block, None));
    }
    // The next version of the pack changes the shape, then drops the head altogether.
    let mut file = Fixtures::square();
    file["pattern"][0] = json!("##########");
    for row in 1..4 {
        file["pattern"][row] = json!("....#.....");
    }
    Fixtures::write(&dir, "knapping/head", &file);
    let changed = Content::load(dir.path()).unwrap();
    assert_eq!(load(&good, &changed), (blank, None));
    std::fs::remove_file(dir.path().join("test/knapping/head.json")).unwrap();
    assert_eq!(
        load(&good, &Content::load(dir.path()).unwrap()),
        (blank, None)
    );
    std::fs::remove_file(dir.path().join("test/items/head.json")).unwrap();
    std::fs::remove_dir(dir.path().join("test/knapping")).unwrap();
    assert_eq!(
        load(&good, &Content::load(dir.path()).unwrap()),
        (blank, None)
    );
}

/// Two entries for one cell mean a damaged file, like in every other table.
#[test]
fn duplicate_work_is_corrupt() {
    let dir = Fixtures::workshop();
    let content = Content::load(dir.path()).unwrap();
    let work = (LocalIndex(5), "test:head", Pattern::WHOLE);
    // A layer of blanks alone, with empty tables before the one with the work.
    let bytes = postcard::to_allocvec(&(
        0u8,
        "test:blank",
        [0u8; 4],
        0f64,
        [0u8; 3],
        vec![work; 2],
    ))
    .unwrap();
    assert!(matches!(
        Chunk::from_saved_bytes(&bytes, &content),
        Err(CodecError::Corrupt(reason)) if reason == "duplicate blank cell"
    ));
}
