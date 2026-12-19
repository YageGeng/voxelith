// Exercise the colormap schema and sampling through the public registry.
mod colormap;

use std::path::Path;

use voxelith_core::{
    BlockId, BlockRegistry, ChunkStorage, CodecError, ContentError, Face,
    LocalIndex, RenderLayer,
};

/// Resolve both shipped and intentionally invalid packs from this crate.
struct Fixtures;

impl Fixtures {
    /// Load the shipped pack independently of the caller's working directory.
    fn base() -> BlockRegistry {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        BlockRegistry::load(root).expect("load base pack")
    }

    /// Resolve fixture paths consistently for valid and malformed packs.
    fn load(name: &str) -> Result<BlockRegistry, ContentError> {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/content/fixtures");
        BlockRegistry::load(&fixtures.join(name))
    }

    /// Exercise malformed packs through the same directory loader as real assets.
    fn error(name: &str) -> ContentError {
        Self::load(name).expect_err("invalid pack")
    }
}

/// Check reserved air, stable IDs and face-specific texture fallback.
#[test]
fn loads_base_pack() {
    let reg = Fixtures::base();
    assert_eq!(reg.len(), 28);
    assert_eq!(
        reg.codes(),
        [
            "core:air",
            "base:andesite",
            "base:basalt",
            "base:bricks",
            "base:cobblestone",
            "base:granite",
            "base:gravel",
            "base:ice",
            "base:leaves-birch",
            "base:leaves-oak",
            "base:leaves-pine",
            "base:limestone",
            "base:log-birch",
            "base:log-oak",
            "base:log-pine",
            "base:planks",
            "base:sand",
            "base:sandstone",
            "base:slate",
            "base:snow",
            "base:soil-high",
            "base:soil-high-grass",
            "base:soil-low",
            "base:soil-low-grass",
            "base:soil-medium",
            "base:soil-medium-grass",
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
    assert!(air.textures.iter().all(|p| p.as_os_str().is_empty()));
    let grass = reg.def(reg.id("base:soil-medium-grass").unwrap()).unwrap();
    assert!(grass.solid);
    assert!(
        grass
            .textures
            .iter()
            .all(|p| p.is_absolute() && p.is_file())
    );
    assert!(grass.textures[Face::Up as usize].ends_with("grass_top.png"));
    assert!(
        grass.textures[Face::North as usize].ends_with("grass_side_medium.png")
    );
    assert!(grass.textures[Face::Down as usize].ends_with("soil_medium.png"));
    // The shipped pack carries one colormap per canopy family.
    assert_eq!(reg.colormaps().len(), 4);
    let leaves = reg.def(reg.id("base:leaves-oak").unwrap()).unwrap();
    assert!(leaves.tint.is_some());
    let tint = grass.tint.expect("grass tint");
    // Grass tint covers only the up face; side faces keep their own texture.
    assert_eq!(tint.faces, Face::ALL.map(|face| face == Face::Up));
}

/// Existing packs omit both fields and must retain ordinary stone behavior.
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
    assert_eq!(water.render, RenderLayer::Translucent);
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
        ContentError::DuplicateCode(code) if code == "test:rock"));
}

/// Reject a reference to a PNG that does not exist.
#[test]
fn missing_texture_rejected() {
    assert!(matches!(
        Fixtures::error("missing_texture"),
        ContentError::MissingTexture { block, texture }
            if block == "test:rock" && texture == "block/stone"
    ));
}

/// A named behavior must be registered before a pack can use it.
#[test]
fn unknown_behavior_rejected() {
    assert!(matches!(
        Fixtures::error("unknown_behavior"),
        ContentError::UnknownBehavior { block, name }
            if block == "test:rock" && name == "fall"
    ));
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
    let reg = Fixtures::base();
    let granite = reg.id("base:granite").unwrap();
    let mut codes = reg.codes();
    codes[1..].reverse();
    let reversed = reg.reordered(&codes).unwrap();
    let partial = reg.reordered(&codes[..1]).unwrap();
    let uniform = ChunkStorage::Uniform(granite);
    let mut mixed = uniform.clone();
    mixed.set(LocalIndex(32767), BlockId::AIR);
    // Widened chunks keep their width even when only two types remain.
    let wide = |bits, count, shift| {
        let mut words = vec![0; count];
        words[count - 1] = 1_u64 << shift;
        ChunkStorage::Paletted {
            palette: vec![granite, BlockId::AIR],
            bits,
            words,
        }
    };
    for storage in [uniform, mixed, wide(8, 4096, 56), wide(16, 8192, 48)] {
        let bytes = storage.to_saved_bytes(&reg);
        assert_eq!(
            ChunkStorage::from_saved_bytes(&bytes, &reg).unwrap(),
            storage
        );
        let restored =
            ChunkStorage::from_saved_bytes(&bytes, &reversed).unwrap();
        assert_eq!(
            restored.get(LocalIndex(0)),
            reversed.id("base:granite").unwrap()
        );
        assert!(matches!(ChunkStorage::from_saved_bytes(&bytes, &partial),
            Err(CodecError::UnknownCode(code)) if code == "base:granite"));
    }
}

/// Construct malformed postcard payloads independently of the save encoder.
#[test]
fn corrupt_saved_chunk_rejected() {
    let reg = Fixtures::base();
    let packed = |bits, palette, words| ChunkStorage::Paletted {
        palette,
        bits,
        words,
    };
    let air = BlockId(0);
    let mut invalid_last = vec![0; 2048];
    invalid_last[2047] = 1 << 60;
    for storage in [
        packed(0, vec![air], vec![]),
        // This length counts two-bit entries in u64 words, independent of grid area.
        packed(
            2,
            vec![air],
            vec![0; voxelith_core::CELL_COUNT * 2 / u64::BITS as usize],
        ),
        packed(64, vec![air], vec![0; voxelith_core::CELL_COUNT]),
        packed(4, vec![air], vec![0; 2047]),
        packed(4, vec![air], vec![0; 2049]),
        packed(4, vec![air], invalid_last),
        packed(4, vec![], vec![0; 2048]),
        packed(4, vec![air; 17], vec![0; 2048]),
        packed(4, vec![BlockId(1)], vec![0; 2048]),
        ChunkStorage::Uniform(BlockId(1)),
    ] {
        let bytes =
            postcard::to_allocvec(&(vec!["core:air"], storage)).unwrap();
        assert!(matches!(
            ChunkStorage::from_saved_bytes(&bytes, &reg),
            Err(CodecError::Corrupt(_))
        ));
    }
}
