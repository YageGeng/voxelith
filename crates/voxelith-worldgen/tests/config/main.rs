use std::path::{Path, PathBuf};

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

/// Unknown codes retain the originating filename and full block name.
#[test]
fn unknown_block_code_rejected() {
    let err = Fixture::open("unknown_block_code_rejected").error();
    assert!(matches!(err, WorldGenError::UnknownBlock { file, code }
        if file.ends_with("rockstrata.json") && code == "base:missing"));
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
