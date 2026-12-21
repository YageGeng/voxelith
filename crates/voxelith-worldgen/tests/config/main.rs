use std::{
    fs,
    path::{Path, PathBuf},
};

use serde_json::json;
use voxelith_core::{BlockRegistry, Content};
use voxelith_worldgen::{WorldGenConfig, WorldGenError};

struct Fixture {
    root: PathBuf,
    registry: BlockRegistry,
}

impl Fixture {
    /// Load each fixture's own pack metadata, blocks and textures.
    fn open(name: &str) -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/config/fixtures")
            .join(name);
        // Validate fixture content before checking worldgen references.
        let registry =
            Content::load(&root).expect("load fixture blocks").blocks;
        Self { root, registry }
    }

    /// Report only errors from worldgen after the registry has succeeded.
    fn error(&self) -> WorldGenError {
        WorldGenConfig::load(&self.root, &self.registry)
            .expect_err("invalid config")
    }
}

/// Corrupt one field per fixture and require its precise path in the load error.
#[test]
fn invalid_vegetation_names_the_field() {
    let base = Path::new(BlockRegistry::BUNDLED_CONTENT);
    let registry = Content::load(base).unwrap().blocks;
    let root = std::env::temp_dir()
        .join(format!("voxelith-vegetation-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let dir = root.join("base/worldgen");
    fs::create_dir_all(&dir).unwrap();
    for name in ["landforms", "rockstrata", "blocklayers", "trees"] {
        let file = format!("{name}.json");
        fs::copy(base.join("base/worldgen").join(&file), dir.join(file))
            .unwrap();
    }
    // A one-block wavelength and both probability endpoints are legal. Grass
    // weights are relative, so values above one must remain valid.
    let valid = json!({
        "ground": ["base:soil-high-grass"],
        "cover": {"rain": [[0, 0], [1, 1]], "forest_penalty": 0},
        "grass": [{"block": "base:grass-double-lower",
                   "fallback": "base:grass-short", "weight": [[0, 1.25]]}],
        "ferns": {"min_forest": 0, "share": [[0, 0], [1, 1]],
                  "blocks": [{"block": "base:fern-large-lower",
                              "fallback": "base:grass-medium", "weight": 1}]},
        "flowers": [{"block": "base:flower-lupine-lower",
                     "fallback": "base:flower-daisy", "min_temp": 2,
                     "max_temp": 22, "min_rain": 0.4, "patch": 1,
                     "cover": 0.05, "density": 0.4}]
    });
    let file = dir.join("vegetation.json");
    fs::write(&file, valid.to_string()).unwrap();
    WorldGenConfig::load(&root, &registry).expect("valid vegetation fixture");
    for (pointer, value, path) in [
        ("/ground/0", json!("base:missing"), "ground[0]"),
        ("/ground/0", json!("base:water-fresh"), "ground[0]"),
        ("/grass/0/block", json!("base:granite"), "grass[0].block"),
        (
            "/ferns/blocks/0/block",
            json!("base:granite"),
            "ferns.blocks[0].block",
        ),
        (
            "/flowers/0/block",
            json!("base:granite"),
            "flowers[0].block",
        ),
        (
            "/flowers/0/block",
            json!("base:missing"),
            "flowers[0].block",
        ),
        (
            "/flowers/0/block",
            json!("base:flower-lupine-upper"),
            "flowers[0].block",
        ),
        // A single root cannot declare a fallback, and neither half can be one.
        (
            "/grass/0/block",
            json!("base:grass-short"),
            "grass[0].fallback",
        ),
        (
            "/grass/0/fallback",
            json!("base:missing"),
            "grass[0].fallback",
        ),
        (
            "/ferns/blocks/0/fallback",
            json!("base:granite"),
            "ferns.blocks[0].fallback",
        ),
        (
            "/flowers/0/fallback",
            json!("base:flower-lupine-lower"),
            "flowers[0].fallback",
        ),
        (
            "/flowers/0/fallback",
            json!("base:flower-lupine-upper"),
            "flowers[0].fallback",
        ),
        ("/cover/rain", json!([[0, 0], [0, 1]]), "cover.rain"),
        (
            "/grass/0/weight",
            json!([[1, 1], [0, 1]]),
            "grass[0].weight",
        ),
        ("/grass/0/weight", json!([[0, -1]]), "grass[0].weight"),
        ("/ferns/share", json!([[0, -1]]), "ferns.share"),
        ("/ferns/share/1/1", json!(1.25), "ferns.share"),
        ("/cover/rain/1/1", json!(1.25), "cover.rain"),
        ("/cover/rain/0/1", json!(-0.1), "cover.rain"),
        ("/cover/rain", json!([]), "cover.rain"),
        ("/cover/forest_penalty", json!(-0.1), "cover.forest_penalty"),
        ("/ferns/min_forest", json!(1.1), "ferns.min_forest"),
        ("/flowers/0/cover", json!(1.1), "flowers[0].cover"),
        ("/flowers/0/density", json!(-0.1), "flowers[0].density"),
        (
            "/flowers/0/min_temp",
            json!(23),
            "flowers[0].min_temp/max_temp",
        ),
        ("/flowers/0/min_rain", json!(1.2), "flowers[0].min_rain"),
        ("/flowers/0/min_rain", json!(-0.1), "flowers[0].min_rain"),
        ("/flowers/0/patch", json!(0.999999), "flowers[0].patch"),
        ("/flowers/0/patch", json!(1e-20), "flowers[0].patch"),
        ("/flowers/0/patch", json!(0), "flowers[0].patch"),
        ("/flowers/0/patch", json!(-1), "flowers[0].patch"),
    ] {
        let mut fixture = valid.clone();
        *fixture.pointer_mut(pointer).expect("fixture field") = value;
        fs::write(&file, fixture.to_string()).unwrap();
        let err = WorldGenConfig::load(&root, &registry).expect_err(path);
        let message = err.to_string();
        // Unknown roots, supports and fallbacks use the same typed error.
        if fixture.pointer(pointer).unwrap() == "base:missing" {
            assert!(
                matches!(&err, WorldGenError::UnknownBlock { code, path: actual, .. }
                if code == "base:missing" && actual == path),
                "{message}"
            );
        }
        assert!(
            message.contains("vegetation.json") && message.contains(path),
            "expected {path} in {message}"
        );
    }
    fs::remove_dir_all(root).unwrap();
}

/// Duplicate key positions would divide by zero during interpolation.
#[test]
fn y_keys_must_increase() {
    let err = Fixture::open("y_keys_must_increase").error();
    assert!(matches!(err, WorldGenError::Invalid { file, reason }
        if file.ends_with("landforms.json") && reason.contains("y_keys")));
}

/// The density curve must cover the full height range.
#[test]
fn y_keys_must_span_0_to_1() {
    let err = Fixture::open("y_keys_must_span_0_to_1").error();
    assert!(
        matches!(err, WorldGenError::Invalid { reason, .. } if reason.contains("y_keys"))
    );
}

/// Fixed-size noise arrays must identify the malformed field.
#[test]
fn octave_arrays_match_lattice_bandwidth() {
    for (fixture, key) in [
        ("too_few_octaves", "octaves"),
        ("too_many_thresholds", "thresholds"),
    ] {
        let err = Fixture::open(fixture).error();
        assert!(
            matches!(err, WorldGenError::Json { path, .. } if path == format!("landforms[0].{key}"))
        );
    }
}

/// The shared resolver preserves the exact code and field outside vegetation too.
#[test]
fn unknown_block_code_rejected() {
    let err = Fixture::open("unknown_block_code_rejected").error();
    assert!(
        matches!(err, WorldGenError::UnknownBlock { file, path, code }
        if file.ends_with("rockstrata.json") && path == "base_rock" && code == "base:missing")
    );
}

/// A typo in a nested layer must not silently disable a climate gate.
#[test]
fn unknown_field_rejected() {
    let err = Fixture::open("unknown_field_rejected").error();
    assert!(matches!(err, WorldGenError::Json { .. }));
    let message = err.to_string();
    assert!(
        message.contains("blocklayers.json")
            && message.contains("max_rainn")
            && message.contains("layers[0]"),
        "{message}"
    );
}

/// Reject ambiguous providers in stable directory order.
#[test]
fn two_packs_with_worldgen_rejected() {
    let err = Fixture::open("two_packs_with_worldgen_rejected").error();
    assert!(
        matches!(err, WorldGenError::MultiplePacks(names) if names == ["a", "b"])
    );
}

/// Invalid divisors must be rejected before any generation thread starts.
#[test]
fn invalid_divisors_rejected_at_load() {
    let fixture = Fixture::open("valid");
    let root = std::env::temp_dir()
        .join(format!("voxelith-worldgen-{}", std::process::id()));
    // Only clean up a directory created exclusively by this test.
    std::fs::create_dir(&root).unwrap();
    let dir = root.join("base/worldgen");
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["landforms", "rockstrata", "blocklayers", "trees"] {
        let file = format!("{name}.json");
        std::fs::copy(
            fixture.root.join("base/worldgen").join(&file),
            dir.join(&file),
        )
        .unwrap();
    }
    for (file, key) in [
        ("trees.json", "spacing"),
        ("rockstrata.json", "wavelength"),
        ("landforms.json", "octaves"),
    ] {
        let path = dir.join(file);
        let bytes = std::fs::read(&path).unwrap();
        let mut data: serde_json::Value =
            serde_json::from_slice(&bytes).unwrap();
        match key {
            "spacing" => data[key] = 0.into(),
            "wavelength" => data["strata"][0][key] = 0.into(),
            _ => {
                data["landforms"][0][key] =
                    serde_json::json!([0, 0, 0, 0, 0, 0, 0, 0])
            },
        }
        std::fs::write(&path, data.to_string()).unwrap();
        let error = WorldGenConfig::load(&root, &fixture.registry)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(file)
                && error.contains(key)
                && error.contains("positive"),
            "{error}"
        );
        std::fs::write(&path, bytes).unwrap();
    }
    std::fs::remove_dir_all(root).unwrap();
}
