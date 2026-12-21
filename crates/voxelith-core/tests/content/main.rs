// Exercise the save codec with the same plant registry as the shape tests.
mod chunk;
// Exercise the colormap schema and sampling through the public registry.
mod colormap;
mod lang;

use std::path::Path;

use glam::{DVec3, ivec3};
use voxelith_core::{
    Aabb, BlockId, BlockPos, BlockRegistry, BlockShape, CellState, Chunk,
    ChunkStorage, CodecError, Content, ContentError, DropEntry, Face,
    Ingredient, ItemId, LocalIndex, RecipeShape, RenderLayer, ShapeBox,
    TextureRef, TintSample, ToolKind,
};

/// Resolve both shipped and intentionally invalid packs from this crate.
struct Fixtures;

impl Fixtures {
    /// The pack owns each plant's selection bounds, so only list the codes here.
    const VEGETATION: [&'static str; 15] = [
        "base:grass-short",
        "base:grass-medium",
        "base:grass-tall",
        "base:grass-double-lower",
        "base:grass-double-upper",
        "base:fern",
        "base:fern-large-lower",
        "base:fern-large-upper",
        "base:flower-dandelion",
        "base:flower-poppy",
        "base:flower-cornflower",
        "base:flower-daisy",
        "base:flower-heather",
        "base:flower-lupine-lower",
        "base:flower-lupine-upper",
    ];

    /// Exercise union tests through the same validated decoder as content packs.
    fn shape(parts: &[ShapeBox]) -> BlockShape {
        let boxes: Vec<_> = parts
            .iter()
            .map(|part| [part.min, part.max].concat())
            .collect();
        let dir = Self::crafting();
        let block = serde_json::json!({"code":"rock","solid":true,"textures":{"all":"rock"},"shape":{"boxes":boxes}});
        std::fs::write(
            dir.path().join("test/blocks/rock.json"),
            block.to_string(),
        )
        .expect("write shape fixture");
        let content = Content::load(dir.path()).expect("load shape fixture");
        content
            .blocks
            .def(content.blocks.id("test:rock").expect("registered shape"))
            .expect("registered block")
            .shape
            .clone()
    }

    /// Create an isolated pack for testing invalid definitions without editing assets.
    fn pack() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("temporary content root");
        let pack = dir.path().join("test");
        std::fs::create_dir(&pack).expect("create test pack");
        std::fs::write(pack.join("pack.json"), r#"{"id":"test"}"#)
            .expect("write pack metadata");
        dir
    }

    /// Build a tiny pack with one block and artwork for standalone items.
    fn crafting() -> tempfile::TempDir {
        let dir = Self::pack();
        let pack = dir.path().join("test");
        for subdir in ["blocks", "textures", "items", "recipes"] {
            std::fs::create_dir(pack.join(subdir))
                .expect("create crafting fixture");
        }
        std::fs::write(pack.join("textures/rock.png"), [])
            .expect("create crafting fixture");
        std::fs::write(
            pack.join("blocks/rock.json"),
            r#"{"code":"andesite","solid":true,"textures":{"all":"rock"}}"#,
        )
        .expect("create crafting fixture");
        std::fs::write(
            pack.join("items/axe.json"),
            r#"{"code":"axe","texture":"rock",
                "tool":{"kind":"axe","tier":2,"speed":3,"durability":5}}"#,
        )
        .expect("write tool fixture");
        dir
    }

    /// Add a single plant, a forward-referenced pair and thin snow to the stone pack.
    fn plants() -> tempfile::TempDir {
        let dir = Self::crafting();
        let blocks = dir.path().join("test/blocks");
        for (code, bounds, upper) in [
            ("plant", [2, 0, 2, 14, 10, 14], None),
            ("plant-lower", [0, 0, 0, 16, 16, 16], Some("plant-upper")),
            ("plant-upper", [2, 0, 2, 14, 12, 14], None),
        ] {
            // Only the lower half names a partner, which loads later in file order.
            let block = serde_json::json!({
                "code": code, "shape": {"cross": bounds}, "solid": false,
                "needs_support": true, "no_item": true, "upper": upper,
                "textures": {"all": "rock"}
            });
            std::fs::write(
                blocks.join(format!("{code}.json")),
                block.to_string(),
            )
            .expect("write plant fixture");
        }
        std::fs::write(
            blocks.join("snow.json"),
            r#"{"code":"snow","solid":true,"textures":{"all":"rock"},
                "shape":{"boxes":[[0,0,0,16,2,16]]}}"#,
        )
        .expect("write snow fixture");
        dir
    }

    /// Load the shipped pack independently of the caller's working directory.
    fn base() -> BlockRegistry {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        Content::load(root).expect("load base pack").blocks
    }

    /// Accept checked-in fixture names and absolute paths to isolated test packs.
    fn load(name: impl AsRef<Path>) -> Result<BlockRegistry, ContentError> {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/content/fixtures");
        Content::load(&fixtures.join(name)).map(|content| content.blocks)
    }

    /// Keep malformed temporary packs on the same path as checked-in fixtures.
    fn error(name: impl AsRef<Path>) -> ContentError {
        Self::load(name).expect_err("invalid pack")
    }
}

/// Check reserved air, stable IDs and face-specific texture fallback.
#[test]
fn loads_base_pack() {
    let reg = Fixtures::base();
    // Both halves of tall plants occupy distinct slots in the ordered table.
    assert_eq!(reg.len(), 64);
    assert_eq!(
        reg.codes(),
        [
            "core:air",
            "base:andesite",
            "base:basalt",
            "base:berry-bush-blueberry",
            "base:berry-bush-blueberry-ripe",
            "base:bricks",
            "base:chest",
            "base:cobblestone",
            "base:fern",
            "base:fern-large-lower",
            "base:fern-large-upper",
            "base:fire-pit",
            "base:fire-pit-lit",
            "base:flower-cornflower",
            "base:flower-daisy",
            "base:flower-dandelion",
            "base:flower-heather",
            "base:flower-lupine-lower",
            "base:flower-lupine-upper",
            "base:flower-poppy",
            "base:granite",
            "base:grass-double-lower",
            "base:grass-double-upper",
            "base:grass-medium",
            "base:grass-short",
            "base:grass-tall",
            "base:gravel",
            "base:ice",
            "base:lake-ice",
            "base:leaves-birch",
            "base:leaves-oak",
            "base:leaves-pine",
            "base:limestone",
            "base:log-birch",
            "base:log-oak",
            "base:log-pine",
            "base:loose-sticks",
            "base:loose-stones",
            "base:mushroom-bolete",
            "base:planks",
            "base:sand",
            "base:sandstone",
            "base:slab-cobblestone",
            "base:slab-planks",
            "base:slate",
            "base:snow",
            "base:snow-layer-1",
            "base:snow-layer-2",
            "base:snow-layer-3",
            "base:snow-layer-4",
            "base:snow-layer-5",
            "base:snow-layer-6",
            "base:snow-layer-7",
            "base:snow-layer-8",
            "base:soil-high",
            "base:soil-high-grass",
            "base:soil-low",
            "base:soil-low-grass",
            "base:soil-medium",
            "base:soil-medium-grass",
            "base:torch",
            "base:torch-out",
            "base:water-fresh",
            "base:water-salt",
        ]
    );
    assert!(
        reg.id("base:bricks").unwrap().0
            < reg.id("base:cobblestone").unwrap().0
    );
    let air = reg.def(BlockId::AIR).unwrap();
    assert_eq!(air.code, "core:air");
    assert!(!air.solid);
    assert!(air.textures.iter().all(|p| p.path().as_os_str().is_empty()));
    let grass = reg.def(reg.id("base:soil-medium-grass").unwrap()).unwrap();
    assert!(grass.solid);
    assert!(
        grass
            .textures
            .iter()
            .all(|p| p.path().is_absolute() && p.path().is_file())
    );
    assert!(
        grass.textures[Face::Up as usize]
            .path()
            .ends_with("grass_top.png")
    );
    assert!(
        grass.textures[Face::North as usize]
            .path()
            .ends_with("grass_side_medium.png")
    );
    assert!(
        grass.textures[Face::Down as usize]
            .path()
            .ends_with("soil_medium.png")
    );
    // Water adds an annual map alongside the four vegetation maps.
    assert_eq!(reg.colormaps().len(), 5);
    let leaves = reg.def(reg.id("base:leaves-oak").unwrap()).unwrap();
    assert!(leaves.tint.is_some());
    let tint = grass.tint.expect("grass tint");
    // Grass tint covers only the up face; side faces keep their own texture.
    assert_eq!(tint.faces, Face::ALL.map(|face| face == Face::Up));
    // Snow layers are replaceable, span the full footprint and grow evenly.
    for n in 1..=8_u8 {
        let code = format!("base:snow-layer-{n}");
        let layer = reg.def(reg.id(&code).unwrap()).unwrap();
        assert!(layer.replaceable, "{code}");
        assert_eq!(
            layer.shape.boxes(),
            [ShapeBox {
                min: [0; 3],
                max: [16, 2 * n, 16]
            }],
            "{code}"
        );
    }
    let layer3 = reg.def(reg.id("base:snow-layer-3").unwrap()).unwrap();
    assert_eq!(
        layer3.shape.boxes(),
        [ShapeBox {
            min: [0; 3],
            max: [16, 6, 16]
        }]
    );
    let layer8 = reg.def(reg.id("base:snow-layer-8").unwrap()).unwrap();
    assert!(layer8.shape.is_full());
    let slab = reg.def(reg.id("base:slab-planks").unwrap()).unwrap();
    assert!(!slab.shape.is_full());
}

/// Keep every shipped plant decorative and pair both halves of tall plants.
#[test]
fn base_pack_vegetation_is_decorative() {
    let reg = Fixtures::base();
    let grass = reg.def(reg.id("base:soil-medium-grass").unwrap()).unwrap();
    let grass_map = grass.tint.unwrap().colormap;
    for code in Fixtures::VEGETATION {
        let id = reg.id(code).unwrap_or_else(|| panic!("missing {code}"));
        let block = reg.def(id).unwrap();
        // The shared cross geometry matters here, independent of each sprite's height.
        assert!(block.shape.is_cross(), "{code}");
        assert!(block.no_item && block.drops.is_empty(), "{code}");
        assert!(!block.solid && block.replaceable, "{code}");
        assert!(block.needs_support, "{code}");
        assert_eq!(block.hardness, 0., "{code}");
        assert_eq!(block.light_opacity, 0, "{code}");
        assert_eq!(block.render, RenderLayer::Cutout, "{code}");

        // All faces share one tile, but flowers keep their original colors.
        let name = code.strip_prefix("base:").unwrap().replace('-', "_");
        let tile = format!("block/{name}.png");
        assert!(
            block.textures.iter().all(|t| t.path().ends_with(&tile)),
            "{code}"
        );
        if code.starts_with("base:flower-") {
            assert!(block.tint.is_none(), "{code}");
        } else {
            let tint = block.tint.unwrap_or_else(|| panic!("untinted {code}"));
            assert_eq!(tint.colormap, grass_map, "{code}");
            assert_eq!(tint.faces, [true; 6], "{code}");
        }

        // Only a lower half declares a partner, and loading creates the reverse link.
        if let Some(stem) = code.strip_suffix("-lower") {
            let upper = reg.id(&format!("{stem}-upper")).unwrap();
            assert_eq!(block.upper, Some(upper), "{code}");
            assert_eq!(reg.def(upper).unwrap().lower, Some(id), "{code}");
        } else {
            assert!(block.upper.is_none(), "{code}");
        }
    }
}

/// Omitted layer and fluid fields default to ordinary stone.
#[test]
fn render_and_fluid_default() {
    let registry = Fixtures::base();
    let bricks = registry.def(registry.id("base:bricks").unwrap()).unwrap();
    assert_eq!(bricks.render, RenderLayer::Opaque);
    assert!(!bricks.fluid);
}

/// A non-solid fluid must retain its own render layer through pack resolution.
#[test]
fn explicit_layers_and_fluid_load() {
    // Share the layered pack with the face tint tests.
    let registry = Fixtures::load("layers").unwrap();
    let water = registry.def(registry.id("test:water").unwrap()).unwrap();
    // The fluid flag takes precedence over the legacy translucent hint.
    assert_eq!(water.render, RenderLayer::Fluid);
    assert!(water.fluid && !water.solid);
    let leaves = registry.def(registry.id("test:leaves").unwrap()).unwrap();
    assert_eq!(leaves.render, RenderLayer::Cutout);
    assert!(leaves.solid && !leaves.fluid);
}

/// Invalid layer names must report the source file, field and offending value.
#[test]
fn unknown_render_rejected() {
    assert!(matches!(Fixtures::error("unknown_render"),
        ContentError::Json { file, path, source }
            if file.ends_with("blocks/rock.json") && path == "render"
                && source.to_string().contains("glass")));
}

/// Different file names must not hide duplicate qualified codes.
#[test]
fn duplicate_code_rejected() {
    assert!(matches!(Fixtures::error("duplicate_code"),
        ContentError::Invalid { path, reason, .. } if path == "code" && reason.contains("test:rock")));
}

/// Reject a reference to a PNG that does not exist.
#[test]
fn missing_texture_rejected() {
    assert!(matches!(
        Fixtures::error("missing_texture"),
        ContentError::MissingTexture { file,face:Face::Up,texture:Some(texture) }
            if file.ends_with("blocks/rock.json") && texture=="block/stone"
    ));
}

/// A missing assignment must identify the face without inventing a PNG name.
#[test]
fn missing_face_rejected() {
    assert!(matches!(Fixtures::error("missing_face"),
        ContentError::MissingTexture{file,face:Face::Down,texture:None} if file.ends_with("blocks/rock.json")));
}

/// Nested schema errors must identify both the file and the misspelled key.
#[test]
fn unknown_field_rejected() {
    let error = Fixtures::error("unknown_field");
    assert!(matches!(error, ContentError::Json { .. }));
    let message = error.to_string();
    assert!(
        message.contains("rock.json") && message.contains("nroth"),
        "{message}"
    );
}

/// Reverse all assignable IDs while retaining the reserved air slot.
#[test]
fn reordered_follows_server() {
    let reg = Fixtures::base();
    let mut codes = reg.codes();
    codes[1..].reverse();
    let reordered = reg.reordered(&codes).unwrap();
    assert_eq!(reordered.codes(), codes);
    for (i, code) in codes.iter().enumerate() {
        let id = BlockId(i as u16);
        assert_eq!(reordered.id(code), Some(id));
        assert_eq!(reordered.def(id).unwrap().code, *code);
    }
    // Even a complete table is unusable if it moves air away from zero.
    codes.swap(0, 1);
    assert!(matches!(
        reg.reordered(&codes),
        Err(ContentError::InvalidRegistry(_))
    ));
    codes.swap(0, 1);
    codes.push("x:nope".into());
    assert!(matches!(reg.reordered(&codes),
        Err(ContentError::MissingBlocks(missing)) if missing == ["x:nope"]));
}

/// Both storage variants must survive registry changes without persisting runtime IDs.
#[test]
fn saved_chunk_roundtrip() {
    let content =
        Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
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
        let mut chunk = Chunk::from(storage.clone());
        std::sync::Arc::make_mut(&mut chunk.env_offsets).insert(
            LocalIndex(42),
            voxelith_core::EnvOffset {
                snow: 1.5,
                ice: 12.,
                year: 17,
            },
        );
        let bytes = chunk.to_saved_bytes(&content);
        assert_eq!(
            *Chunk::from_saved_bytes(&bytes, &content).unwrap().storage,
            storage
        );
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
    let content =
        Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
    let mut invalid_last = vec![0u64; 2048];
    invalid_last[2047] = 1 << 60;
    for (bits, count, words) in [
        (0u8, 1, vec![]),
        (2, 1, vec![0; 1024]),
        (64, 1, vec![0; voxelith_core::CELL_COUNT]),
        (4, 1, vec![0; 2047]),
        (4, 1, vec![0; 2049]),
        (4, 1, invalid_last),
        (4, 0, vec![0; 2048]),
        (4, 17, vec![0; 2048]),
        (4, 2, vec![0; 2048]),
    ] {
        // Both formats use the same structural checks, with different palette types.
        let wire = postcard::to_allocvec(&(
            1u8,
            vec![BlockId::AIR; count],
            bits,
            &words,
        ))
        .unwrap();
        postcard::from_bytes::<ChunkStorage>(&wire).unwrap_err();
        let bytes = postcard::to_allocvec(&(
            1u8,
            vec!["core:air"; count],
            bits,
            words,
            0u8,
            // Include empty items, harvests, fires and time to reach palette validation.
            0u8,
            0u8,
            0u8,
            0f64,
        ))
        .unwrap();
        assert!(matches!(
            Chunk::from_saved_bytes(&bytes, &content),
            Err(CodecError::Corrupt(_))
        ));
    }
    let bytes = postcard::to_allocvec(&(
        0u8,
        "core:air",
        vec![(u16::MAX, voxelith_core::EnvOffset::default())],
        // Keep the offset as the only malformed field in the timestamped v7 fixture.
        0u8,
        0u8,
        0u8,
        0f64,
    ))
    .unwrap();
    assert!(matches!(
        Chunk::from_saved_bytes(&bytes, &content),
        Err(CodecError::Decode(_))
    ));
}

/// Reordering keeps tool wear and food age, dropping only removed codes.
#[test]
fn saved_items_survive_content_reorder() {
    use voxelith_core::{ItemStack, SavedItem};
    let content =
        Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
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
                .pos(glam::DVec3::Y)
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

/// An omitted shape defaults to one unit collision box.
#[test]
fn shape_default_cube() {
    let reg = Fixtures::base();
    let shape = &reg.def(reg.id("base:bricks").unwrap()).unwrap().shape;
    assert_eq!(shape, &BlockShape::Cube);
    assert_eq!(shape.boxes(), &[ShapeBox::FULL]);
    assert!(shape.is_full());
}

/// Keep a cross selectable without occluding neighbours or making a solid floor.
#[test]
fn cross_shape_parses_and_is_not_full() {
    let dir = Fixtures::plants();
    let reg = Fixtures::load(dir.path()).unwrap();
    let id = reg.id("test:plant").unwrap();
    let def = reg.def(id).unwrap();
    let bounds = ShapeBox {
        min: [2, 0, 2],
        max: [14, 10, 14],
    };
    assert_eq!(def.shape, BlockShape::Cross(bounds));
    assert!(!def.shape.is_full());
    assert_eq!(def.shape.covered_faces(), 0);
    assert_eq!(def.shape.boxes(), &[bounds]);
    assert!(def.shape.collision_boxes().eq([&bounds]));
    assert_eq!(def.part_textures.as_ref(), &[None]);
    assert!(!def.supports());
    assert!(def.buriable());
    // An unattached cross is decoration that snow cannot bury.
    let mut decoration = def.clone();
    decoration.needs_support = false;
    assert!(!decoration.buriable());
    let mut hits = Vec::new();
    reg.collision_boxes(id, BlockPos(ivec3(0, 64, 0)), &mut hits);
    assert!(hits.is_empty());
}

/// Both plant halves need the same bounded horizontal shift, even at negative coordinates.
#[test]
fn cross_offset_is_bounded_and_positional() {
    let cross = BlockShape::Cross(ShapeBox::FULL);
    let offset = |x, y, z| cross.offset(BlockPos(ivec3(x, y, z)));
    for x in -32..32 {
        for z in -32..32 {
            let delta = offset(x, 64, z);
            assert!((-0.25..=0.25).contains(&delta.x));
            assert!((-0.25..=0.25).contains(&delta.z));
            assert_eq!(delta.y, 0.);
            assert_eq!(offset(x, 10, z), offset(x, 90, z));
        }
    }
    let origin = offset(0, 64, 0);
    assert_ne!(origin, offset(1, 64, 0));
    assert_ne!(origin, offset(0, 64, 1));
    assert_ne!(origin.x, origin.z);
    // Ordinary cubes and partial box unions stay on the grid.
    let slab = Fixtures::shape(&[ShapeBox {
        min: [0; 3],
        max: [16, 8, 16],
    }]);
    let pos = BlockPos(ivec3(1, 64, 2));
    assert_eq!(BlockShape::Cube.offset(pos), DVec3::ZERO);
    assert_eq!(slab.offset(pos), DVec3::ZERO);
}

/// Clip both extremes of the plant offset without moving the rendered planes.
#[test]
fn cross_selection_stays_inside_the_owning_cell() {
    let cross = BlockShape::Cross(ShapeBox {
        min: [2, 0, 2],
        max: [14, 10, 14],
    });
    // These coordinates select the two extreme shifts on both horizontal axes.
    for (cell, shift, start, end) in [
        (ivec3(7, 64, -8), -0.25, 0., 0.625),
        (ivec3(6, 64, -6), 0.25, 0.375, 1.),
    ] {
        let pos = BlockPos(cell);
        assert_eq!(cross.offset(pos), DVec3::new(shift, 0., shift));
        let origin = cell.as_dvec3();
        assert!(cross.selection_aabbs(pos).eq([Aabb {
            min: origin + DVec3::new(start, 0., start),
            max: origin + DVec3::new(end, 0.625, end),
        }]));
    }
}

/// A ray starting inside the overhang must still hit the owner's entry face.
#[test]
fn cross_selection_hits_at_the_cell_boundary() {
    use voxelith_core::{Ray, RayHit};

    let pos = BlockPos(ivec3(6, 64, -6));
    let cross = BlockShape::Cross(ShapeBox::FULL);
    let ray = Ray {
        origin: pos.0.as_dvec3() + DVec3::new(1.125, 0.5, 0.5),
        dir: DVec3::NEG_X,
        max_dist: 0.125,
    };
    let hit = ray.cast(|cell, out| {
        if cell == pos {
            out.extend(cross.selection_aabbs(cell));
        }
    });
    assert_eq!(
        hit,
        Some(RayHit {
            pos,
            face: Face::East
        })
    );
}

/// A narrow cross may only touch the cell boundary or fall entirely outside it.
#[test]
fn cross_selection_drops_empty_intersections() {
    let pos = BlockPos(ivec3(7, 64, -8));
    for width in [3, 4] {
        let cross = BlockShape::Cross(ShapeBox {
            min: [0; 3],
            max: [width, 16, 16],
        });
        assert_eq!(cross.selection_aabbs(pos).next(), None);
    }
}

/// Follow both IDs through negotiation, including a full-size cross selection box.
#[test]
fn upper_pairs_resolve_both_ways() {
    let dir = Fixtures::plants();
    let local = Fixtures::load(dir.path()).unwrap();
    let mut codes = local.codes();
    codes.swap(
        usize::from(local.id("test:plant-lower").unwrap().0),
        usize::from(local.id("test:plant-upper").unwrap().0),
    );
    let reordered = local.reordered(&codes).unwrap();
    assert_eq!(reordered.codes(), codes);
    for reg in [&local, &reordered] {
        let lower_id = reg.id("test:plant-lower").unwrap();
        let upper_id = reg.id("test:plant-upper").unwrap();
        let lower = reg.def(lower_id).unwrap();
        let upper = reg.def(upper_id).unwrap();
        assert_eq!(lower.upper, Some(upper_id));
        assert_eq!(upper.lower, Some(lower_id));
        assert!(lower.buriable());
        assert!(!upper.buriable());
        assert!(!lower.shape.is_full());
        assert_eq!(lower.shape.covered_faces(), 0);
    }
    // A partial table must drop links to an absent partner to avoid stale IDs.
    for kept in ["test:plant-lower", "test:plant-upper"] {
        let partial = local
            .reordered(&[
                "core:air".into(),
                kept.into(),
                "test:andesite".into(),
            ])
            .unwrap();
        let kept_id = partial.id(kept).unwrap();
        let def = partial.def(kept_id).unwrap();
        assert_eq!((def.lower, def.upper), (None, None));
        // Dropping the lower ID must never turn an upper into an ordinary plant.
        let stone = partial.id("test:andesite").unwrap();
        let is_lower = kept == "test:plant-lower";
        assert_eq!(def.buriable(), is_lower);
        assert_eq!(partial.supports_above(stone.into(), kept_id), is_lower);
    }
}

/// Only the matching lower half supports an upper half, even under a snow layer.
#[test]
fn supports_above_follows_pair_and_buried_plant() {
    let dir = Fixtures::plants();
    let reg = Fixtures::load(dir.path()).unwrap();
    let lower = reg.id("test:plant-lower").unwrap();
    let upper = reg.id("test:plant-upper").unwrap();
    let stone = reg.id("test:andesite").unwrap();
    let snow = reg.id("test:snow").unwrap();
    let plant = reg.id("test:plant").unwrap();
    // Ordinary replacements must not preserve a formerly buried plant.
    assert_eq!(CellState::from(snow).buried, None);
    assert!(reg.supports_above(lower.into(), upper));
    assert!(!reg.supports_above(stone.into(), upper));
    assert!(!reg.supports_above(snow.into(), upper));
    let buried = CellState {
        block: snow,
        buried: Some(lower),
    };
    assert!(reg.supports_above(buried, upper));
    assert!(!reg.supports_above(
        CellState {
            buried: Some(plant),
            ..buried
        },
        upper
    ));
    assert!(reg.supports_above(stone.into(), plant));
    assert!(!reg.supports_above(BlockId::AIR.into(), plant));
    assert!(!reg.supports_above(buried, plant));
}

/// Report the offending target and source field for all invalid upper references.
#[test]
fn upper_errors_rejected() {
    let dir = Fixtures::plants();
    let file = dir.path().join("test/blocks/second-lower.json");
    // This later file sorts first by code. Duplicate owners must still blame
    // the second declaration, even when block IDs are assigned in reverse order.
    for upper in ["missing", "andesite", "plant-upper", "another-lower"] {
        let block = serde_json::json!({
            "code": "another-lower", "upper": upper, "solid": false,
            "shape": {"cross": [2, 0, 2, 14, 16, 14]}, "textures": {"all": "rock"}
        });
        std::fs::write(&file, block.to_string()).unwrap();
        let error = Fixtures::error(dir.path());
        assert!(
            matches!(&error, ContentError::Invalid { file: source, path, reason }
                if source.ends_with("blocks/second-lower.json") && path == "upper"
                    && reason.contains(&format!("test:{upper}"))),
            "{error}"
        );
    }
}

/// Unsupported upper halves would float after their lower half disappears.
#[test]
fn upper_requires_support() {
    let dir = Fixtures::plants();
    let file = dir.path().join("test/blocks/plant-upper.json");
    let mut block: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    // An omitted field defaults to false, just like an explicit opt-out.
    block.as_object_mut().unwrap().remove("needs_support");
    let mut disabled = block.clone();
    disabled["needs_support"] = false.into();
    for block in [block, disabled] {
        std::fs::write(&file, block.to_string()).unwrap();
        let error = Fixtures::error(dir.path());
        assert!(
            matches!(&error, ContentError::Invalid { file, path, reason }
                if file.ends_with("blocks/plant-lower.json") && path == "upper"
                    && reason.contains("test:plant-upper") && reason.contains("needs_support")),
            "{error}"
        );
    }
}

/// A cross has a selection box only and cannot declare a solid collision shape.
#[test]
fn solid_cross_rejected() {
    let dir = Fixtures::plants();
    let file = dir.path().join("test/blocks/plant.json");
    let mut block: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    block["solid"] = true.into();
    std::fs::write(&file, block.to_string()).unwrap();
    let error = Fixtures::error(dir.path());
    assert!(
        matches!(&error, ContentError::Invalid { file: source, path, reason }
            if source.ends_with("blocks/plant.json") && path == "solid"
                && reason.contains("test:plant")),
        "{error}"
    );
}

/// Reject the declaration that creates a chain or cycle in either load order.
#[test]
fn upper_pairs_reject_chains_and_cycles() {
    let dir = Fixtures::plants();
    let blocks = dir.path().join("test/blocks");
    let file = blocks.join("plant-upper.json");
    let mut block: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    // Loading the middle block first exercises the reverse conflict at the target.
    for (name, offending) in [
        ("plant-upper.json", "plant-upper.json"),
        ("first.json", "plant-lower.json"),
    ] {
        let source = blocks.join(name);
        for target in ["plant", "plant-lower"] {
            block["upper"] = serde_json::json!(target);
            std::fs::write(&source, block.to_string()).unwrap();
            let error = Fixtures::error(dir.path());
            assert!(
                matches!(&error, ContentError::Invalid { file, path, reason }
                    if file.ends_with(offending) && path == "upper"
                        && reason.contains("test:plant-upper")),
                "{error}"
            );
        }
        std::fs::remove_file(source).unwrap();
    }
}

/// Convert sixteenths directly to world coordinates and ignore non-solids.
#[test]
fn slab_shape_loads() {
    let reg = Fixtures::load("layers").unwrap();
    let id = reg.id("test:slab").unwrap();
    let def = reg.def(id).unwrap();
    assert!(def.replaceable);
    assert!(!def.shape.is_full());
    assert_eq!(
        def.shape.boxes(),
        &[ShapeBox {
            min: [0; 3],
            max: [16, 8, 16]
        }]
    );
    let pos = BlockPos(glam::ivec3(-29_000_000, 5, 4));
    let mut out = Vec::new();
    reg.collision_boxes(id, pos, &mut out);
    reg.collision_boxes(reg.id("test:water").unwrap(), pos, &mut out);
    // An unshifted slab keeps the same geometry for picking and physics.
    assert!(def.shape.selection_aabbs(pos).eq(out.iter().copied()));
    let min = pos.0.as_dvec3();
    assert_eq!(
        out,
        [Aabb {
            min,
            max: min + glam::dvec3(1., 0.5, 1.)
        }]
    );
}

/// Reject degenerate, out-of-cell and excessive boxes with pack context.
#[test]
fn box_bounds_validated() {
    for name in ["flat", "oversize", "too_many"] {
        let error = Fixtures::error(name).to_string();
        assert!(
            error.contains(&format!("blocks/{name}.json"))
                && error.contains("shape.boxes"),
            "{error}"
        );
    }
}

/// Overlapping boxes can fill a cell, but duplicate volume cannot fill a gap.
#[test]
fn full_boxes_equivalent_to_cube() {
    let reg = Fixtures::load("layers").unwrap();
    let full = reg.def(reg.id("test:full").unwrap()).unwrap();
    assert_eq!(full.shape, BlockShape::Cube);
    assert!(Fixtures::shape(&[ShapeBox::FULL]).is_full());
    let slab = ShapeBox {
        min: [0; 3],
        max: [16, 8, 16],
    };
    assert!(!Fixtures::shape(&[slab, slab]).is_full());
}

/// Ordinary blocks must remain protected from replacement by default.
#[test]
fn replaceable_defaults_false() {
    let reg = Fixtures::base();
    assert!(!reg.def(reg.id("base:bricks").unwrap()).unwrap().replaceable);
}

/// Resolve opacity from geometry and render layer unless the pack overrides it.
#[test]
fn light_opacity_defaults_and_bounds() {
    let reg = Fixtures::base();
    for (name, expected) in [
        ("andesite", 15),
        ("leaves-oak", 1),
        ("leaves-pine", 1),
        ("leaves-birch", 1),
        ("water-fresh", 1),
        ("water-salt", 1),
        ("slab-planks", 0),
        ("snow-layer-3", 0),
        ("snow-layer-8", 15),
    ] {
        let id = reg.id(&format!("base:{name}")).unwrap();
        assert_eq!(reg.def(id).unwrap().light_opacity, expected, "{name}");
    }
    // Air has no pack definition, but ID zero retains its built-in entry.
    assert!(reg.id("base:air").is_none());
    assert_eq!(reg.def(BlockId::AIR).unwrap().light_opacity, 0);
    let layers = Fixtures::load("layers").unwrap();
    for code in ["test:leaves", "test:water"] {
        let def = layers.def(layers.id(code).unwrap()).unwrap();
        assert_eq!(def.light_opacity, 0, "{code}");
    }
    let error = Fixtures::error("invalid_opacity").to_string();
    assert!(
        error.contains("blocks/rock.json") && error.contains("light_opacity"),
        "{error}"
    );
}

/// Rotate only the selected materials and tint only the grass fringe on sides.
#[test]
fn random_rotation_and_overlay_parse() {
    let reg = Fixtures::base();
    for (_, def) in reg.iter() {
        let grass = matches!(
            def.code.as_str(),
            "base:soil-low-grass"
                | "base:soil-medium-grass"
                | "base:soil-high-grass"
        );
        let rotates = grass
            || matches!(
                def.code.as_str(),
                "base:soil-medium" | "base:soil-high" | "base:sand"
            );
        assert_eq!(def.random_rotation, rotates, "{}", def.code);
        assert_eq!(def.overlay.is_some(), grass, "{}", def.code);
        if let Some(overlay) = &def.overlay {
            assert_eq!(overlay.faces, [false, false, true, true, true, true]);
            assert!(overlay.texture.ends_with("block/grass_side_overlay.png"));
            assert!(overlay.texture.is_file());
            assert!(overlay.tint);
        }
    }
}

/// Only a completely covered boundary blocks light, even for a union of boxes.
#[test]
fn covered_faces_of_slab_and_snow_layer() {
    let reg = Fixtures::base();
    let down = 1 << Face::Down as u8;
    for code in ["base:slab-planks", "base:snow-layer-3"] {
        let def = reg.def(reg.id(code).unwrap()).unwrap();
        assert_eq!(def.shape.covered_faces(), down, "{code}");
    }
    assert_eq!(BlockShape::Cube.covered_faces(), 0b11_1111);
    let left = ShapeBox {
        min: [0; 3],
        max: [8, 8, 16],
    };
    let right = ShapeBox {
        min: [8, 0, 0],
        max: [16, 8, 16],
    };
    assert_eq!(Fixtures::shape(&[left, right]).covered_faces(), down);
    assert_eq!(Fixtures::shape(&[left, left]).covered_faces(), 0);
    // Check the sign and projection axes of all six boundary planes.
    for face in Face::ALL {
        let mut slice = ShapeBox::FULL;
        for (axis, step) in face.normal().to_array().into_iter().enumerate() {
            match step {
                1 => slice.min[axis] = 15,
                -1 => slice.max[axis] = 1,
                _ => {},
            }
        }
        assert_eq!(Fixtures::shape(&[slice]).covered_faces(), 1 << face as u8);
    }
}

/// Water clamps and interpolates in linear RGB independently of weather and season.
#[test]
fn temperature_stops_colormap() {
    let registry = Fixtures::base();
    let water = registry
        .def(registry.id("base:water-fresh").unwrap())
        .unwrap();
    let map =
        &registry.colormaps()[usize::from(water.tint.unwrap().colormap.0)];
    // All four reference colors are above the linear segment of the sRGB curve.
    let linear = |rgb: [u8; 3]| {
        glam::Vec3::from(
            rgb.map(|v| ((f32::from(v) / 255. + 0.055) / 1.055).powf(2.4)),
        )
    };
    for (mean, expected) in [
        (-10., linear([0x39, 0x38, 0xc9])),
        (40., linear([0x43, 0xd5, 0xee])),
        (
            17.,
            (linear([0x3f, 0x76, 0xe4]) + linear([0x45, 0xad, 0xf2])) * 0.5,
        ),
    ] {
        let mut sample = TintSample::builder()
            .mean_temperature(mean)
            .rainfall(0.)
            .season(map.season_at(0.))
            .seasonal_temperature(-20.)
            .build();
        let winter = map.sample_with(sample);
        assert!(glam::Vec3::from(winter).abs_diff_eq(expected, 1e-6));
        sample.season = map.season_at(0.5);
        sample.rainfall = 1.;
        sample.seasonal_temperature = 25.;
        assert_eq!(map.sample_with(sample), winter);
    }
}

/// Reject incomplete or unordered interpolation intervals at the source file.
#[test]
fn temperature_stops_validation() {
    let dir = Fixtures::pack();
    let maps = dir.path().join("test/colormaps");
    std::fs::create_dir(&maps).unwrap();
    for temps in [vec![12, 5], vec![12, 12], vec![12], vec![]] {
        let stops: Vec<_> = temps.iter().map(|t| (t, "#112233")).collect();
        let json = serde_json::json!({"temperature_stops": stops});
        std::fs::write(maps.join("bad.json"), json.to_string()).unwrap();
        let error = Content::load(dir.path()).unwrap_err().to_string();
        assert!(
            error.contains("bad.json") && error.contains("temperature_stops"),
            "{error}"
        );
    }
}

/// A pack may override a single fluid face with an independent strip.
#[test]
fn fluids_accept_independent_strips() {
    let registry = Fixtures::base();
    for (_, fluid) in registry.iter().filter(|(_, def)| def.fluid) {
        for texture in &fluid.textures {
            assert!(matches!(texture, TextureRef::Strip { frames: 32, .. }));
            assert!(texture.path().ends_with("block/water_still.png"));
        }
    }
    let dir = Fixtures::crafting();
    let pack = dir.path().join("test");
    for (name, height) in [("a", 32), ("b", 48)] {
        image::RgbaImage::new(16, height)
            .save(pack.join(format!("textures/{name}.png")))
            .unwrap();
    }
    let block = serde_json::json!({
        "code": "water", "solid": false, "fluid": true,
        "textures": {"all": {"strip":"a"}, "west": {"strip":"b"}}
    });
    std::fs::write(pack.join("blocks/water.json"), block.to_string()).unwrap();
    let blocks = Content::load(dir.path()).unwrap().blocks;
    let water = blocks.def(blocks.id("test:water").unwrap()).unwrap();
    assert!(
        water.textures[Face::West as usize]
            .path()
            .ends_with("b.png")
    );
    assert!(
        water.textures[Face::East as usize]
            .path()
            .ends_with("a.png")
    );
}

/// Fresh and salt water share the same annual map on all six faces.
#[test]
fn water_blocks_tinted_by_water_colormap() {
    let registry = Fixtures::base();
    let [fresh, salt] = ["base:water-fresh", "base:water-salt"].map(|code| {
        let block = registry.def(registry.id(code).unwrap()).unwrap();
        assert!(block.fluid);
        let tint = block.tint.unwrap();
        assert_eq!(tint.faces, [true; 6]);
        // Sample the annual map through its public API instead of matching its storage.
        let map = &registry.colormaps()[usize::from(tint.colormap.0)];
        assert_eq!(
            map.sample_with(
                TintSample::builder()
                    .season(Default::default())
                    .mean_temperature(12.)
                    .rainfall(0.)
                    .seasonal_temperature(-10.)
                    .build()
            ),
            map.sample_with(
                TintSample::builder()
                    .season(Default::default())
                    .mean_temperature(12.)
                    .rainfall(1.)
                    .seasonal_temperature(25.)
                    .build()
            )
        );
        tint.colormap
    });
    assert_eq!(fresh, salt);
}

/// Block items share the block prefix but air has no usable item.
#[test]
fn item_and_block_codes_share_namespace() {
    let content =
        Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
    let items = &content.items;
    assert_eq!(items.def(ItemId(3)).unwrap().block, Some(BlockId(3)));
    assert!(items.def(ItemId(0)).is_none());
    assert!(items.id("core:air").is_none());
    // Air, the lit pit and decorative plants have no item. Eleven items are standalone.
    let no_item = 2 + Fixtures::VEGETATION.len();
    assert_eq!(items.len(), content.blocks.len() - no_item + 11);
    for (id, block) in content.blocks.iter().skip(1) {
        if block.no_item {
            assert!(items.id(&block.code).is_none());
            continue;
        }
        let item = items.id(&block.code).unwrap();
        assert_eq!(items.def(item).unwrap().block, Some(id));
        // Only explicit sprites may diverge from the north-face fallback.
        assert_eq!(
            items.def(item).unwrap().texture,
            block
                .item_texture
                .as_deref()
                .unwrap_or_else(|| block.textures[Face::North as usize].path())
        );
    }
    let dir = Fixtures::crafting();
    std::fs::write(
        dir.path().join("test/items/duplicate.json"),
        r#"{"code":"andesite","texture":"rock"}"#,
    )
    .unwrap();
    let error = Content::load(dir.path()).unwrap_err().to_string();
    assert!(
        error.contains("duplicate.json")
            && error.contains("code")
            && error.contains("test:andesite"),
        "{error}"
    );
}

/// Distinguish omitted drops from explicit empty tables and named yields.
#[test]
fn block_mining_fields_and_defaults() {
    let content =
        Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
    let block = |name| {
        content
            .blocks
            .def(content.blocks.id(name).unwrap())
            .unwrap()
    };
    let granite = block("base:granite");
    assert_eq!(
        (granite.hardness, granite.tool, granite.tier),
        (6., Some(ToolKind::Pickaxe), 1)
    );
    assert_eq!(
        granite.drops,
        [DropEntry::builder()
            .item(content.items.id("base:stone").unwrap())
            .count(2..=4)
            .chance(1.)
            .build()]
    );
    assert!(block("base:water-fresh").hardness < 0.);
    assert!(block("base:lake-ice").drops.is_empty());
    for code in ["base:loose-sticks", "base:loose-stones"] {
        let loose = block(code);
        assert!(!loose.solid && loose.replaceable && !loose.shape.is_full());
        assert_eq!(loose.hardness, 0.);
        assert_eq!(loose.drops[0].count, 1..=2);
    }
    let dir = Fixtures::crafting();
    let content = Content::load(dir.path()).unwrap();
    let rock = content.blocks.def(BlockId(1)).unwrap();
    assert_eq!((rock.hardness, rock.tool, rock.tier), (1., None, 0));
    assert_eq!(
        rock.drops,
        [DropEntry::builder()
            .item(ItemId(1))
            .count(1..=1)
            .chance(1.)
            .build()]
    );
    // Drop references are resolved after registration but retain their source.
    std::fs::write(
        dir.path().join("test/blocks/rock.json"),
        r#"{"code":"rock","solid":true,"textures":{"all":"rock"},
            "drops":[{"item":"unknown","count":[1,2],"chance":1}]}"#,
    )
    .unwrap();
    let error = Content::load(dir.path()).unwrap_err().to_string();
    assert!(
        error.contains("rock.json") && error.contains("drops[0].item"),
        "{error}"
    );
}

/// An explicit stack limit cannot turn a tool into a stackable item.
#[test]
fn tool_items_require_stack_one() {
    let dir = Fixtures::crafting();
    let items = Content::load(dir.path()).unwrap().items;
    assert_eq!(
        items.def(items.id("test:axe").unwrap()).unwrap().max_stack,
        1
    );
    assert_eq!(items.def(ItemId(1)).unwrap().max_stack, 64);
    // Reject explicit limits instead of silently rewriting the source data.
    let file = dir.path().join("test/items/axe.json");
    let mut axe: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    for limit in [0, 23] {
        axe["max_stack"] = limit.into();
        std::fs::write(&file, axe.to_string()).unwrap();
        assert!(
            matches!(Content::load(dir.path()), Err(ContentError::Invalid {path, ..}) if path == "max_stack")
        );
    }
    let items = Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
        .unwrap()
        .items;
    for (code, kind, speed, durability) in [
        ("base:stone-pickaxe", ToolKind::Pickaxe, 3., 100),
        ("base:stone-axe", ToolKind::Axe, 3., 80),
        ("base:stone-shovel", ToolKind::Shovel, 3., 80),
        ("base:stone-knife", ToolKind::Knife, 2., 50),
    ] {
        let item = items.def(items.id(code).unwrap()).unwrap();
        let tool = item.tool.unwrap();
        assert_eq!(item.max_stack, 1);
        assert_eq!(
            (tool.kind, tool.tier, tool.speed, tool.durability),
            (kind, 1, speed, durability)
        );
    }
}

/// A tool is usable immediately when rolled, before any inventory handles it.
#[test]
fn tool_drops_roll_with_full_durability() {
    let dir = Fixtures::crafting();
    std::fs::write(
        dir.path().join("test/blocks/rock.json"),
        r#"{"code":"rock","solid":true,"textures":{"all":"rock"},
            "drops":[{"item":"axe","count":[1,1],"chance":1}]}"#,
    )
    .unwrap();
    let content = Content::load(dir.path()).unwrap();
    let drop = &content.blocks.def(BlockId(1)).unwrap().drops[0];
    let stack = drop.roll(&mut fastrand::Rng::with_seed(0)).unwrap();
    assert_eq!(stack.item, content.items.id("test:axe").unwrap());
    assert_eq!(stack.durability, Some(5));
}

/// Reject translated patterns, reordered multisets and overlapping tool predicates.
#[test]
fn ambiguous_recipes_rejected_at_load() {
    let dir = Fixtures::crafting();
    let recipes = dir.path().join("test/recipes");
    let loose = r#""ingredients":["andesite",{"tool":"axe"}]"#;
    let shaped = r#""shape":[" A "," R "],"keys":{"A":"axe","R":"andesite"}"#;
    for (first, second) in [
        (loose, r#""ingredients":[{"tool":"axe"},"andesite"]"#),
        (loose, shaped),
        (
            shaped,
            r#""shape":["  ","T ","S "],"keys":{"T":{"tool":"axe"},"S":"andesite"}"#,
        ),
    ] {
        for (name, body) in [("first", first), ("second", second)] {
            std::fs::write(
                recipes.join(format!("{name}.json")),
                format!(
                    r#"{{{body},"output":{{"item":"andesite","count":1}}}}"#
                ),
            )
            .unwrap();
        }
        let error = Content::load(dir.path()).unwrap_err().to_string();
        assert!(
            error.contains("first.json") && error.contains("second.json"),
            "{error}"
        );
    }
    // A malformed recipe must identify its own key before overlap checking.
    for (bad, key) in [
        (r#""shape":["AAAA"],"keys":{"A":"axe"}"#, "shape[0]"),
        (r#""shape":["A"],"keys":{"A":"missing"}"#, "keys.A"),
        (r#""ingredients":["unknown"]"#, "ingredients[0]"),
        (r#""ingredients":[{"tool":"axe","typo":true}]"#, "typo"),
        (r#""ingredients":[{"tool":"saw"}]"#, "ingredients[0].tool"),
    ] {
        std::fs::write(
            recipes.join("first.json"),
            format!(r#"{{{bad},"output":{{"item":"andesite","count":1}}}}"#),
        )
        .unwrap();
        let error = Content::load(dir.path()).unwrap_err().to_string();
        assert!(
            error.contains("first.json") && error.contains(key),
            "{error}"
        );
    }
}

/// Check every shipped grid, output count and temporary stone tool.
#[test]
fn base_recipes_load() {
    let content =
        Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
    let id = |name: &str| content.items.id(&format!("base:{name}")).unwrap();
    let recipes = content.recipes.all();
    assert_eq!(recipes.len(), 14);
    for (output, count, rows) in [
        ("bow-drill", 1, "T  / T /  T"),
        ("fire-pit", 1, "STS/T T/STS"),
        ("stone-pickaxe", 1, "SSS/ T / T "),
        ("stone-axe", 1, "SS/ST/ T"),
        ("stone-shovel", 1, "S/T/T"),
        ("stone-knife", 1, "S/T"),
        ("stick", 4, "P/P"),
        ("chest", 1, "PPP/P P/PPP"),
        ("cobblestone", 1, "SS/SS"),
        ("slab-planks", 6, "PPP"),
        ("slab-cobblestone", 6, "CCC"),
    ] {
        let recipe = recipes
            .iter()
            .find(|r| r.output == (id(output), count))
            .unwrap();
        let item = content.items.def(id(output)).unwrap();
        // The two temporary grids produce permanent fire content.
        let stone = output.starts_with("stone-");
        assert_eq!(
            recipe.temporary,
            stone || matches!(output, "bow-drill" | "fire-pit")
        );
        assert_eq!(item.temporary, stone);
        assert_eq!(item.tool.is_some(), stone || output == "bow-drill");
        let cells = rows
            .chars()
            .filter(|c| *c != '/')
            .map(|c| match c {
                'S' => Some(Ingredient::Item(id("stone"))),
                'T' => Some(Ingredient::Item(id("stick"))),
                'C' => Some(Ingredient::Item(id("cobblestone"))),
                'P' => Some(Ingredient::Item(id("planks"))),
                _ => None,
            })
            .collect();
        assert_eq!(
            recipe.shape,
            RecipeShape::Shaped {
                width: rows.split('/').next().unwrap().len() as u8,
                height: rows.split('/').count() as u8,
                occupied_count: rows
                    .chars()
                    .filter(|c| c.is_ascii_uppercase())
                    .count(),
                cells
            }
        );
    }
    for log in ["log-oak", "log-birch", "log-pine"] {
        assert!(recipes.iter().any(|r| r.output == (id("planks"), 4)
            && !r.temporary
            && r.shape
                == RecipeShape::Shapeless(vec![
                    Ingredient::Item(id(log)),
                    Ingredient::Tool(ToolKind::Axe)
                ])));
    }
}

/// An omitted product in a standalone pack must resolve outside its namespace.
#[test]
fn food_defaults_to_base_rot() {
    let dir = Fixtures::crafting();
    let base = dir.path().join("base");
    std::fs::create_dir_all(base.join("items")).unwrap();
    std::fs::create_dir(base.join("textures")).unwrap();
    std::fs::write(base.join("pack.json"), r#"{"id":"base"}"#).unwrap();
    std::fs::write(base.join("textures/rot.png"), []).unwrap();
    std::fs::write(
        base.join("items/rot.json"),
        r#"{"code":"rot","texture":"rot"}"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("test/items/apple.json"),
        r#"{"code":"apple","texture":"rock","food":{
            "satiety":1,"category":"fruit","fresh_hours":1,"rot_hours":1
        }}"#,
    )
    .unwrap();
    let items = Content::load(dir.path()).unwrap().items;
    let apple = items.def(items.id("test:apple").unwrap()).unwrap();
    assert_eq!(apple.food.unwrap().rots_into, items.id("base:rot").unwrap());
}

/// Reject products that cannot represent a complete, nonperishable stack without wear.
#[test]
fn rejects_invalid_rot_products() {
    for (product, limit, reason) in [
        ("axe", 1, "tool"),
        ("pear", 64, "food"),
        ("compost", 64, "full stack"),
    ] {
        let dir = Fixtures::crafting();
        let items = dir.path().join("test/items");
        // Pear follows apple in registry order and itself has a valid product.
        std::fs::write(
            items.join("pear.json"),
            r#"{"code":"pear","texture":"rock","food":{
                "satiety":1,"category":"fruit","fresh_hours":1,"rot_hours":1,
                "rots_into":"andesite"
            }}"#,
        )
        .unwrap();
        std::fs::write(
            items.join("compost.json"),
            r#"{"code":"compost","texture":"rock","max_stack":63}"#,
        )
        .unwrap();
        let apple = serde_json::json!({
            "code": "apple", "texture": "rock", "max_stack": limit,
            "food": {
                "satiety": 1, "category": "fruit", "fresh_hours": 1,
                "rot_hours": 1, "rots_into": product
            }
        });
        std::fs::write(items.join("apple.json"), apple.to_string()).unwrap();
        let error = Content::load(dir.path()).unwrap_err();
        assert!(
            matches!(error, ContentError::Invalid {path, reason: detail, ..}
            if path == "food.rots_into" && detail.contains(reason)),
            "{product}"
        );
    }
}

/// Sprite overrides must preserve placement while ordinary blocks keep their cube.
#[test]
fn fire_item_textures_override_block_faces() {
    let content =
        Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
    for (code, path, cube) in [
        ("base:torch", "item/torch.png", false),
        ("base:torch-out", "item/torch_out.png", false),
        ("base:fire-pit", "item/fire_pit.png", false),
        ("base:planks", "block/planks.png", true),
    ] {
        let item = content.items.def(content.items.id(code).unwrap()).unwrap();
        assert_eq!(item.block, content.blocks.id(code));
        assert_eq!(item.cube_block(&content.blocks).is_some(), cube, "{code}");
        assert!(item.texture.ends_with(path), "{code}");
    }
}

/// Pin the full set of supported blocks, fuels, light sources and fire products.
#[test]
fn fire_content_loads() {
    let content =
        Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
    let items = &content.items;
    let item = |code| items.def(items.id(code).unwrap()).unwrap();
    let drill = item("base:bow-drill").tool.unwrap();
    assert_eq!((drill.kind, drill.durability), (ToolKind::Firestarter, 10));
    assert_eq!(
        item("base:bolete").cooks_into,
        items.id("base:roasted-bolete")
    );
    let food = item("base:roasted-bolete").food.unwrap();
    assert_eq!(
        (
            food.satiety,
            food.fresh_hours,
            food.rot_hours,
            food.category
        ),
        (200., 96., 48., voxelith_core::FoodCategory::Vegetable)
    );
    assert_eq!(item("base:stick").fuel_hours, None);
    assert_eq!(items.id("base:fire-pit-lit"), None);
    for (_, block) in content.blocks.iter() {
        let code = block.code.as_str();
        // Plants also need support, including the upper halves of paired plants.
        let plant = Fixtures::VEGETATION.contains(&code);
        assert_eq!(
            block.needs_support,
            matches!(
                code,
                "base:loose-stones"
                    | "base:loose-sticks"
                    | "base:berry-bush-blueberry"
                    | "base:berry-bush-blueberry-ripe"
                    | "base:mushroom-bolete"
                    | "base:torch"
                    | "base:torch-out"
                    | "base:fire-pit"
                    | "base:fire-pit-lit"
            ) || plant,
            "{code}"
        );
        assert_eq!(
            block.light_emission,
            match code {
                "base:torch" => 14,
                "base:fire-pit-lit" => 15,
                _ => 0,
            }
        );
        let fuel = match code {
            "base:planks" => Some(1.),
            code if code.starts_with("base:log-") => Some(3.),
            _ => None,
        };
        if let Some(id) = items.id(code) {
            assert_eq!(items.def(id).unwrap().fuel_hours, fuel);
        }
        if matches!(
            code,
            "base:torch"
                | "base:torch-out"
                | "base:fire-pit"
                | "base:fire-pit-lit"
        ) {
            let torch = code.starts_with("base:torch");
            assert_eq!(block.render, RenderLayer::Cutout);
            assert_eq!(block.solid, !torch);
            assert_eq!(
                (block.hardness, block.tool),
                (if torch { 0. } else { 0.5 }, None)
            );
            let drop = if torch { code } else { "base:fire-pit" };
            assert_eq!(
                block.drops,
                [DropEntry::builder()
                    .item(items.id(drop).unwrap())
                    .count(1..=1)
                    .chance(1.)
                    .build()]
            );
        }
    }
}

/// Only the two flame planes override the log material and neither is solid.
#[test]
fn box_texture_and_strip_refs_parse() {
    let blocks = Fixtures::base();
    for (_, block) in blocks.iter() {
        assert_eq!(block.shape.boxes().len(), block.part_textures.len());
    }
    let id = blocks.id("base:fire-pit-lit").unwrap();
    let pit = blocks.def(id).unwrap();
    assert_eq!(pit.part_textures.len(), 6);
    assert!(pit.part_textures[..4].iter().all(Option::is_none));
    for texture in &pit.part_textures[4..] {
        let texture = texture.as_ref().expect("flame override");
        assert!(matches!(texture, TextureRef::Strip { frames: 8, .. }));
        assert!(texture.path().ends_with("block/fire.png"));
        assert_eq!(image::image_dimensions(texture).unwrap(), (16, 128));
    }
    let mut collision = Vec::new();
    blocks.collision_boxes(id, BlockPos(glam::IVec3::ZERO), &mut collision);
    assert_eq!(collision.len(), 4);
    assert!(collision.iter().all(|part| part.max.y <= 7. / 16.));
    // Decorative flames must stay out of the new selection iterator as well.
    assert!(
        pit.shape
            .selection_aabbs(BlockPos(glam::IVec3::ZERO))
            .eq(collision)
    );
}

/// Reject malformed fire values and strips with file-local key diagnostics.
#[test]
fn content_rejects_bad_fire_fields() {
    let dir = Fixtures::crafting();
    let pack = dir.path().join("test");
    image::RgbaImage::new(16, 40)
        .save(pack.join("textures/bad.png"))
        .unwrap();
    for (key, value) in [
        // A missing sprite must report its own key instead of a face error.
        ("item_texture", r#""item/missing""#),
        ("tool", r#""firestarter""#),
        ("light_emission", "16"),
        ("fuel_hours", "0"),
        ("fuel_hours", "NaN"),
        ("fuel_hours", "1e100"),
        ("textures", r#"{"all":{"strip":"bad"}}"#),
    ] {
        let textures = if key == "textures" {
            ""
        } else {
            r#","textures":{"all":"rock"}"#
        };
        std::fs::write(
            pack.join("blocks/bad.json"),
            format!(
                r#"{{"code":"bad","solid":false,"{key}":{value}{textures}}}"#
            ),
        )
        .unwrap();
        let error = Content::load(dir.path()).unwrap_err().to_string();
        assert!(error.contains("bad.json") && error.contains(key), "{error}");
    }
    std::fs::remove_file(pack.join("blocks/bad.json")).unwrap();
    for (key, value) in [
        ("fuel_hours", "-1"),
        ("cooks_into", r#""axe""#),
        ("cooks_into", r#""missing""#),
    ] {
        std::fs::write(
            pack.join("items/bad.json"),
            format!(r#"{{"code":"bad","texture":"rock","{key}":{value}}}"#),
        )
        .unwrap();
        let error = Content::load(dir.path()).unwrap_err().to_string();
        assert!(error.contains("bad.json") && error.contains(key), "{error}");
    }
}

/// Reject unsupported layouts even on a headless server without an atlas.
#[test]
fn strip_layout_limits_are_checked_by_core() {
    let dir = Fixtures::crafting();
    let pack = dir.path().join("test");
    std::fs::write(
        pack.join("blocks/rock.json"),
        r#"{"code":"rock","solid":true,"textures":{"all":{"strip":"rock"}}}"#,
    )
    .unwrap();
    for (width, height) in [(3, 6), (1, 256), (1, 255)] {
        image::RgbaImage::new(width, height)
            .save(pack.join("textures/rock.png"))
            .unwrap();
        let result = Content::load(dir.path());
        if height == 255 {
            let blocks = result.unwrap().blocks;
            assert_eq!(
                blocks
                    .def(blocks.id("test:rock").unwrap())
                    .unwrap()
                    .textures[0]
                    .frames(),
                255
            );
        } else {
            assert!(result.unwrap_err().to_string().contains("textures.all"));
        }
    }
}

/// Each stage needs its own quarter hour, however the burn is divided.
#[test]
fn chained_cooking_splits_heat_between_stages() {
    use voxelith_core::{FireState, ItemStack, Rack};
    let dir = Fixtures::crafting();
    let items = dir.path().join("test/items");
    for (code, next) in
        [("raw", Some("warm")), ("warm", Some("hot")), ("hot", None)]
    {
        let food = serde_json::json!({
            "code": code, "texture": "rock", "cooks_into": next,
            "food": {"category":"vegetable","satiety":1,"fresh_hours":1,"rot_hours":1,"rots_into":"andesite"}
        });
        std::fs::write(items.join(format!("{code}.json")), food.to_string())
            .unwrap();
    }
    let content = Content::load(dir.path()).unwrap();
    let stack = |code| {
        ItemStack::fresh(content.items.id(code).unwrap(), 1, &content).unwrap()
    };
    let fresh = FireState::Pit {
        fuel_hours: 1.,
        rack: Some(Rack {
            stack: stack("test:raw"),
            cooked_hours: 0.,
        }),
    };
    let mut pit = fresh;
    assert!(pit.burn(0.25, &content).cooked);
    assert!(!pit.burn(0.125, &content).cooked);
    assert!(
        matches!(pit, FireState::Pit { rack: Some(rack), .. } if rack.stack == stack("test:warm"))
    );
    assert!(pit.burn(0.125, &content).cooked);
    assert!(
        matches!(pit, FireState::Pit { rack: Some(rack), .. } if rack.stack == stack("test:hot") && rack.cooked_hours == 0.)
    );
    // A catch-up burns many hours at once and must reach the same state.
    for eighths in [3_u8, 4, 6] {
        let (mut once, mut steps) = (fresh, fresh);
        once.burn(f32::from(eighths) / 8., &content);
        for _ in 0..eighths {
            steps.burn(0.125, &content);
        }
        assert_eq!(once, steps, "{eighths} eighths");
    }
}
