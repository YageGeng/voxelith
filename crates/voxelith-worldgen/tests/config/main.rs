use std::{
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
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

    /// Copy the blocks of the real pack, which all tests load only once.
    fn bundled_blocks() -> BlockRegistry {
        static BLOCKS: LazyLock<BlockRegistry> = LazyLock::new(|| {
            let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
            Content::load(root).expect("bundled pack").blocks
        });
        BLOCKS.clone()
    }

    /// Report only errors from worldgen after the registry has succeeded.
    fn error(&self) -> WorldGenError {
        WorldGenConfig::load(&self.root, &self.registry)
            .expect_err("invalid config")
    }

    /// Isolate edits to the biome rules while keeping the fixture's resolved palette.
    fn editable(mut self, case: &str) -> std::io::Result<Self> {
        let root = std::env::temp_dir()
            .join(format!("voxelith-{case}-{}", std::process::id()));
        fs::create_dir(&root)?;
        let dir = root.join("base/worldgen");
        fs::create_dir_all(&dir)?;
        for file in fs::read_dir(self.root.join("base/worldgen"))? {
            let file = file?;
            fs::copy(file.path(), dir.join(file.file_name()))?;
        }
        self.root = root;
        Ok(self)
    }
}

/// Load the real pack and check that narrower climate rules precede their fallbacks.
#[test]
fn base_layers_reference_new_grounds() {
    let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
    let registry = Fixture::bundled_blocks();
    WorldGenConfig::load(root, &registry)
        .expect("resolve bundled ground blocks");
    // Names and file order are pack data, discarded once the gates are resolved.
    let path = root.join("base/worldgen/blocklayers.json");
    let rules: serde_json::Value =
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let layers = rules["layers"].as_array().unwrap();
    let mut iter = layers.iter();
    for (name, block) in [
        ("glacier", "base:ice"),
        ("snowfield", "base:snow"),
        ("red-desert", "base:sand-red"),
        ("desert", "base:sand"),
        ("tundra", "base:soil-tundra"),
        ("podzol", "base:podzol"),
    ] {
        let layer = iter
            .find(|l| l["name"] == name)
            .unwrap_or_else(|| panic!("missing or out of order: {name}"));
        assert_eq!(layer["block"], block, "{name}");
    }
    assert!(iter.any(|l| l["name"] == "topsoil"));
    assert_eq!(rules["shallows"]["block"], "base:mud");
}

/// A misspelled second code must report the original array position and value.
#[test]
fn unknown_landform_in_gate_rejected() {
    let fixture = Fixture::open("valid").editable("layer-landforms").unwrap();
    let path = fixture.root.join("base/worldgen/blocklayers.json");
    let mut rules: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    rules["layers"][2]["landforms"] = json!(["lakeland", "missing-form"]);
    fs::write(&path, rules.to_string()).unwrap();
    let message = fixture.error().to_string();
    fs::remove_dir_all(fixture.root).unwrap();
    assert!(
        message.contains("blocklayers.json")
            && message.contains("layers[2].landforms[1]")
            && message.contains("missing-form"),
        "{message}"
    );
}

/// Reject invalid cover, rainfall, depth and material references before generation.
#[test]
fn invalid_layer_limits_name_the_field() {
    let fixture = Fixture::open("valid").editable("layer-limits").unwrap();
    let path = fixture.root.join("base/worldgen/blocklayers.json");
    let rules: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for (pointer, value, field) in [
        ("/layers/7/min_forest", json!(-0.1), "layers[7].min_forest"),
        ("/layers/7/min_forest", json!(1.1), "layers[7].min_forest"),
        ("/shallows/min_rain", json!(1.1), "shallows.min_rain"),
        ("/shallows/max_depth", json!(0), "shallows.max_depth"),
        ("/shallows/block", json!("base:missing"), "shallows.block"),
    ] {
        let mut invalid = rules.clone();
        *invalid.pointer_mut(pointer).unwrap() = value;
        fs::write(&path, invalid.to_string()).unwrap();
        let message = fixture.error().to_string();
        assert!(
            message.contains("blocklayers.json") && message.contains(field),
            "{message}"
        );
    }
    fs::remove_dir_all(fixture.root).unwrap();
}

/// Resolve the forage whitelist through the same indexed errors as loose-item ground.
#[test]
fn unknown_forage_ground_reports_index() {
    let root = PathBuf::from(BlockRegistry::BUNDLED_CONTENT);
    let registry = Fixture::bundled_blocks();
    let fixture = Fixture { root, registry }
        .editable("forage-ground")
        .unwrap();
    let file = fixture.root.join("base/worldgen/blocklayers.json");
    let mut rules: serde_json::Value =
        serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    rules["forage"]["ground"] = json!(["base:podzol", "base:missing"]);
    fs::write(file, rules.to_string()).unwrap();
    let err = fixture.error();
    fs::remove_dir_all(fixture.root).unwrap();
    assert!(matches!(err, WorldGenError::UnknownBlock { path, code, .. }
        if path == "forage.ground[1]" && code == "base:missing"));
}

/// Allow index 255, but reject a further form before it could alias index zero.
#[test]
fn landform_indices_fit_in_a_byte() {
    let fixture = Fixture::open("defaults")
        .editable("landform-count")
        .unwrap();
    let path = fixture.root.join("base/worldgen/landforms.json");
    let mut rules: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let forms = rules["landforms"].as_array_mut().unwrap();
    for i in 1..=255 {
        let mut form = forms[0].clone();
        form["code"] = json!(format!("form-{i}"));
        forms.push(form);
    }
    fs::write(&path, rules.to_string()).unwrap();
    WorldGenConfig::load(&fixture.root, &fixture.registry).unwrap();
    let mut extra = rules["landforms"][0].clone();
    extra["code"] = json!("overflow");
    rules["landforms"].as_array_mut().unwrap().push(extra);
    fs::write(&path, rules.to_string()).unwrap();
    let message = fixture.error().to_string();
    fs::remove_dir_all(fixture.root).unwrap();
    assert!(message.contains("landforms.json") && message.contains("256"));
}

/// Resolve scalar weights and optional fields before rejecting bad ranges.
#[test]
fn communities_validate() {
    let root = PathBuf::from(BlockRegistry::BUNDLED_CONTENT);
    let registry = Fixture::bundled_blocks();
    let fixture = Fixture { root, registry }.editable("communities").unwrap();
    let file = fixture.root.join("base/worldgen/vegetation.json");
    let valid = json!({"communities": [
        {"name":"bog", "ground":["base:peat"],
         "cover":{"rain":[[0,0.15]]}, "plants":[{"block":"base:cottongrass","weight":1}]},
        {"name":"desert", "ground":["base:sand","base:sand-red"],
         "cover":{"rain":[[0,0.03],[0.25,0.08]]},
         "climate":{"min_temp":20,"max_temp":35,"min_rain":0,"max_rain":0.25,
                    "min_forest":0,"max_forest":0.5},
         "plants":[{"block":"base:cactus","weight":1,"stack":[1,3]}]}
    ]});
    fs::write(&file, valid.to_string()).unwrap();
    WorldGenConfig::load(&fixture.root, &fixture.registry)
        .expect("valid communities");
    for (pointer, value, expected) in [
        ("/name", json!(" "), "name"),
        ("/ground", json!([]), "ground"),
        ("/ground/1", json!("base:missing"), "ground[1]"),
        // The plants of a fluid have a list of their own.
        ("/ground/1", json!("base:water-fresh"), "ground[1]"),
        ("/climate/max_temp", json!(19), "climate.max_temp"),
        ("/climate/min_rain", json!(0.3), "climate.max_rain"),
        ("/climate/min_forest", json!(0.6), "climate.max_forest"),
        ("/climate/min_forest", json!(-0.1), "climate.min_forest"),
        ("/climate/max_forest", json!(1.1), "climate.max_forest"),
        ("/climate/min_rain", json!(-0.1), "climate.min_rain"),
        ("/climate/max_rain", json!(1.1), "climate.max_rain"),
        ("/plants/0/block", json!("base:missing"), "plants[0].block"),
        ("/plants/0/weight", json!(-1), "plants[0].weight"),
        ("/plants/0/stack", json!([0, 1]), "plants[0].stack"),
        ("/plants/0/stack", json!([3, 2]), "plants[0].stack"),
        // A repeated lower half could never form a valid double-height plant.
        (
            "/plants/0/block",
            json!("base:reed-lower"),
            "plants[0].stack",
        ),
    ] {
        let mut bad = valid.clone();
        *bad["communities"][1].pointer_mut(pointer).unwrap() = value;
        fs::write(&file, bad.to_string()).unwrap();
        let message = fixture.error().to_string();
        assert!(
            message.contains("vegetation.json")
                && message.contains(&format!("communities[1].{expected}")),
            "{message}"
        );
    }
    fs::remove_dir_all(fixture.root).unwrap();
}

/// Reject impossible deposits, beds and water plants with the path of the wrong field.
#[test]
fn invalid_ground_and_water_rules_name_the_field() {
    let root = PathBuf::from(BlockRegistry::BUNDLED_CONTENT);
    let registry = Fixture::bundled_blocks();
    let fixture = Fixture { root, registry }.editable("waters").unwrap();
    let dir = fixture.root.join("base/worldgen");
    let plant = |block: &str, depth: [i32; 2]| {
        json!({"block": block, "depth": depth, "min_temp": 5, "max_temp": 30,
               "range": 0.5, "patch": 12, "cover": 0.3, "density": 0.4})
    };
    for (name, root, path, cases) in [
        (
            "blocklayers.json",
            "/deposits",
            "deposits",
            vec![
                ("/0/top", json!("base:x"), "[0].top"),
                ("/0/block", json!("base:x"), "[0].block"),
                ("/0/thickness", json!(0), "[0].thickness"),
                ("/0/max_rise", json!(-1), "[0].max_rise"),
                ("/0/min_temp", json!(1e39), "[0].min_temp"),
                ("/0/min_rain", json!(1.1), "[0].min_rain"),
                ("/0/patch", json!(0.5), "[0].patch"),
                ("/0/cover", json!(-0.1), "[0].cover"),
            ],
        ),
        (
            "blocklayers.json",
            "/lakebed",
            "lakebed",
            vec![
                ("/block", json!("base:x"), ".block"),
                ("/thickness", json!(0), ".thickness"),
                ("/patches/1/block", json!("base:x"), ".patches[1].block"),
                ("/patches/1/depth", json!([5, 1]), ".patches[1].depth"),
                ("/patches/1/patch", json!(0.5), ".patches[1].patch"),
                ("/patches/1/cover", json!(1.1), ".patches[1].cover"),
            ],
        ),
        (
            "blocklayers.json",
            "/oceanbed",
            "oceanbed",
            vec![
                ("/block", json!("base:x"), ".block"),
                ("/thickness", json!(0), ".thickness"),
                ("/rocks/block", json!("base:x"), ".rocks.block"),
                ("/rocks/rim", json!("base:x"), ".rocks.rim"),
                ("/rocks/patch", json!(0.5), ".rocks.patch"),
                ("/rocks/cover", json!(1.1), ".rocks.cover"),
                ("/rocks/height", json!(0), ".rocks.height"),
                ("/reef/min_temp", json!(1e39), ".reef.min_temp"),
                ("/reef/patch", json!(0.5), ".reef.patch"),
                ("/reef/cover", json!(-0.1), ".reef.cover"),
                ("/reef/height", json!(0), ".reef.height"),
                ("/reef/crest", json!(0), ".reef.crest"),
                ("/reef/rim", json!("base:x"), ".reef.rim"),
                ("/reef/block", json!("base:x"), ".reef.block"),
                (
                    "/reef/patches/1/block",
                    json!("base:x"),
                    ".reef.patches[1].block",
                ),
                (
                    "/reef/patches/0/depth",
                    json!([-1, 5]),
                    ".reef.patches[0].depth",
                ),
            ],
        ),
        (
            "blocklayers.json",
            "/outcrops/1",
            "outcrops[1]",
            vec![
                ("/block", json!("base:x"), ".block"),
                ("/min_temp", json!(1e39), ".min_temp"),
                ("/max_rain", json!(1.1), ".max_rain"),
                ("/spacing", json!(0), ".spacing"),
                ("/chance", json!(-0.1), ".chance"),
                ("/size", json!([0, 4]), ".size"),
                ("/size", json!([5, 4]), ".size"),
                ("/size", json!([4, 9]), ".size"),
            ],
        ),
        (
            "blocklayers.json",
            "/scatter/shells",
            "scatter.shells",
            vec![
                ("/blocks", json!([]), ".blocks must not be empty"),
                ("/blocks/1", json!("base:x"), ".blocks[1]"),
                // A starfish would dry out on the beach.
                ("/blocks/0", json!("base:starfish"), ".blocks[0]"),
                ("/ground/1", json!("base:x"), ".ground[1]"),
            ],
        ),
        (
            "ores.json",
            "/ores/0",
            "ores[0]",
            vec![
                ("/code", json!(" "), ".code"),
                ("/code", json!("x".repeat(65)), ".code must be"),
                ("/block", json!("base:x"), ".hosts[base:andesite]"),
                ("/hosts", json!([]), ".grades"),
                ("/hosts", json!({}), ".hosts must not be empty"),
                (
                    "/hosts",
                    json!(["base:slate", "base:slate"]),
                    ".hosts must name base:slate only once",
                ),
                ("/hosts", json!({"base:granite": "good"}), ".hosts"),
                ("/hosts", json!({"base:x": "poor"}), ".hosts[base:x]"),
                // Whatever stands on the ground is no rock.
                (
                    "/hosts",
                    json!({"base:torch": "poor"}),
                    ".hosts[base:torch]",
                ),
                ("/grades", json!([1, 2, 3]), ".grades"),
                ("/grades", json!([0, 0, 0, 0]), ".grades"),
                ("/grades", json!([1, -1, 1, 1]), ".grades"),
                ("/patch", json!(0.5), ".patch"),
                ("/cover", json!(1.1), ".cover"),
                ("/stones", json!("base:x"), ".stones"),
                ("/lodes", json!([]), " needs lodes"),
                ("/lodes/0/place/shallow", json!([9, 4]), ".lodes[0].place"),
                ("/lodes/0/place/shallow", json!([-1, 4]), ".lodes[0].place"),
                ("/lodes/0/place", json!("deep"), ".lodes[0].place"),
                ("/lodes/0/shape/disc", json!([0, 4]), ".lodes[0].shape"),
                ("/lodes/0/shape/disc", json!([3, 17]), ".lodes[0].shape"),
                ("/lodes/0/height", json!([0, 1]), ".lodes[0].height"),
                ("/lodes/0/fill", json!(1.5), ".lodes[0].fill"),
                ("/lodes/0/spacing", json!(0), ".lodes[0].spacing"),
                ("/lodes/0/spacing", json!(5), ".lodes must leave"),
                (
                    "/lodes/0/place",
                    json!({"any": [4, 64]}),
                    ".silent must be true",
                ),
                ("/lodes/1/chance", json!(-0.5), ".lodes[1].chance"),
            ],
        ),
        (
            "ores.json",
            "/ores/3",
            "ores[3]",
            vec![
                ("/code", json!("quartz"), ".code must be unique"),
                // Only ores before this one have their blocks by now.
                ("/child/of", json!("silver"), ".child.of"),
                // The other ore has to be one of the rocks.
                ("/child/of", json!("malachite"), ".child.of"),
                ("/child/depth", json!([80, 16]), ".child.depth"),
                ("/child/chance", json!(2), ".child.chance"),
                ("/child/fill", json!(-1), ".child.fill"),
            ],
        ),
        (
            "ores.json",
            "/crystals",
            "crystals",
            vec![("", json!(1.1), "")],
        ),
        (
            "vegetation.json",
            "/aquatic",
            "aquatic",
            vec![("", json!({"base:mud": []}), ".base:mud must be a fluid")],
        ),
        (
            "vegetation.json",
            "/aquatic/base:water-fresh",
            "aquatic.base:water-fresh",
            vec![
                ("/0", plant("base:x", [2, 4]), "[0].block"),
                ("/0", plant("base:milfoil", [4, 2]), "[0].depth"),
                // Neither in the water nor on it.
                ("/0", plant("base:grass-short", [2, 4]), "[0].block"),
                // These could not stand on dry ground, or would hide their upper half.
                ("/0", plant("base:milfoil", [0, 4]), "[0].depth"),
                ("/0", plant("base:lily-pad", [0, 4]), "[0].depth"),
                ("/0", plant("base:reed-lower", [0, 2]), "[0].depth"),
                ("/0/min_temp", json!(60), "[0].min_temp/max_temp"),
                ("/0/range", json!(1.1), "[0].range"),
                ("/0/patch", json!(0), "[0].patch"),
                ("/0/cover", json!(-0.1), "[0].cover"),
                ("/0/density", json!(1.1), "[0].density"),
                ("/3/stack", json!([1, 2]), "[3].stack"),
                // Tape grass does not grow on itself, and milfoil would cross a chunk border.
                ("/5/stack", json!([1, 2]), "[5].stack"),
                ("/6/depth", json!([2, 33]), "[6].depth"),
            ],
        ),
    ] {
        let file = dir.join(name);
        let original = fs::read(&file).unwrap();
        for (pointer, value, field) in cases {
            let mut rules: serde_json::Value =
                serde_json::from_slice(&original).unwrap();
            let section = rules.pointer_mut(root).unwrap();
            // Single plants omit this field, so make room for the wrong value.
            if let Some(plant) = pointer.strip_suffix("/stack") {
                section.pointer_mut(plant).unwrap()["stack"] = json!([1, 1]);
            }
            *section.pointer_mut(pointer).expect("pack field") = value;
            fs::write(&file, rules.to_string()).unwrap();
            let message = fixture.error().to_string();
            assert!(
                message.contains(name)
                    && message.contains(&format!("{path}{field}")),
                "expected {path}{field} in {message}"
            );
        }
        fs::write(&file, original).unwrap();
    }
    fs::remove_dir_all(fixture.root).unwrap();
}

/// Corrupt one field per fixture and require its precise path in the load error.
#[test]
fn invalid_vegetation_names_the_field() {
    let base = Path::new(BlockRegistry::BUNDLED_CONTENT);
    let registry = Fixture::bundled_blocks();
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
    let valid = json!({"communities": [{
        "name": "meadow",
        "ground": ["base:soil-high-grass"],
        "cover": {"rain": [[0, 0], [1, 1]], "forest_penalty": 0},
        "plants": [{"block": "base:grass-double-lower",
                   "fallback": "base:grass-short", "weight": [[0, 1.25]]}],
        "understory": {"min_forest": 0, "share": [[0, 0], [1, 1]],
                  "blocks": [{"block": "base:fern-large-lower",
                              "fallback": "base:grass-medium", "weight": 1}]},
        "flowers": [{"block": "base:flower-lupine-lower",
                     "fallback": "base:flower-daisy", "min_temp": 2,
                     "max_temp": 22, "min_rain": 0.4, "patch": 1,
                     "cover": 0.05, "density": 0.4}]
    }]});
    let file = dir.join("vegetation.json");
    fs::write(&file, valid.to_string()).unwrap();
    WorldGenConfig::load(&root, &registry).expect("valid vegetation fixture");
    for (pointer, value, path) in [
        ("/ground/0", json!("base:missing"), "ground[0]"),
        ("/ground/0", json!("base:grass-short"), "ground[0]"),
        ("/plants/0/block", json!("base:granite"), "plants[0].block"),
        (
            "/understory/blocks/0/block",
            json!("base:granite"),
            "understory.blocks[0].block",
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
            "/plants/0/block",
            json!("base:grass-short"),
            "plants[0].fallback",
        ),
        (
            "/plants/0/fallback",
            json!("base:missing"),
            "plants[0].fallback",
        ),
        (
            "/understory/blocks/0/fallback",
            json!("base:granite"),
            "understory.blocks[0].fallback",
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
            "/plants/0/weight",
            json!([[1, 1], [0, 1]]),
            "plants[0].weight",
        ),
        ("/plants/0/weight", json!([[0, -1]]), "plants[0].weight"),
        ("/understory/share", json!([[0, -1]]), "understory.share"),
        ("/understory/share/1/1", json!(1.25), "understory.share"),
        ("/cover/rain/1/1", json!(1.25), "cover.rain"),
        ("/cover/rain/0/1", json!(-0.1), "cover.rain"),
        ("/cover/rain", json!([]), "cover.rain"),
        ("/cover/forest_penalty", json!(-0.1), "cover.forest_penalty"),
        (
            "/understory/min_forest",
            json!(1.1),
            "understory.min_forest",
        ),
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
        // Preserve the full community index even for typed block errors.
        let path = &format!("communities[0].{path}");
        *fixture["communities"][0]
            .pointer_mut(pointer)
            .expect("fixture field") = value;
        fs::write(&file, fixture.to_string()).unwrap();
        let err = WorldGenConfig::load(&root, &registry).expect_err(path);
        let message = err.to_string();
        // Unknown roots, supports and fallbacks use the same typed error.
        if fixture["communities"][0].pointer(pointer).unwrap() == "base:missing"
        {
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

/// Each list has a fixed number of noise channels. One entry more would share the noise of
/// something else, which nobody would ever notice.
#[test]
fn lists_beyond_their_noise_channels_are_rejected() {
    const MOST: usize = 1 << 16;
    let root = PathBuf::from(BlockRegistry::BUNDLED_CONTENT);
    let registry = Content::load(&root).unwrap().blocks;
    let fixture = Fixture { root, registry }.editable("channels").unwrap();
    let dir = fixture.root.join("base/worldgen");
    for (file, list, name, count) in [
        ("rockstrata", "/strata", "strata", MOST + 1),
        ("blocklayers", "/deposits", "deposits", MOST + 1),
        ("blocklayers", "/lakebed/patches", "lakebed", MOST + 1),
        ("blocklayers", "/oceanbed/reef/patches", "reef", MOST + 1),
        // The lists of the other communities and fluids count as well.
        ("vegetation", "/communities/8/flowers", "communities", MOST),
        ("vegetation", "/aquatic/base:water-fresh", "aquatic", MOST),
    ] {
        let path = dir.join(format!("{file}.json"));
        let text = fs::read(&path).unwrap();
        let mut rules: serde_json::Value =
            serde_json::from_slice(&text).unwrap();
        let entries = rules.pointer_mut(list).unwrap().as_array_mut().unwrap();
        let entry = entries.first().unwrap().clone();
        entries.resize(count, entry);
        fs::write(&path, rules.to_string()).unwrap();
        let message = fixture.error().to_string();
        assert!(
            message.contains(&format!("{file}.json"))
                && message.contains(name)
                && message.contains("65536"),
            "{message}"
        );
        fs::write(&path, text).unwrap();
    }
    fs::remove_dir_all(fixture.root).unwrap();
}

/// The generator asks for its files by name, so another one has the wrong name.
#[test]
fn stray_worldgen_files_are_named() {
    let fixture = Fixture::open("valid").editable("stray-files").unwrap();
    let dir = fixture.root.join("base/worldgen");
    fs::write(dir.join(".tree.json.swp"), "").unwrap();
    WorldGenConfig::load(&fixture.root, &fixture.registry).unwrap();
    for name in ["tree.json", "trees.jsn"] {
        fs::write(dir.join(name), "{}").unwrap();
        let message = fixture.error().to_string();
        assert!(message.contains(name), "{message}");
        fs::remove_file(dir.join(name)).unwrap();
    }
    fs::create_dir(dir.join("trees")).unwrap();
    let message = fixture.error().to_string();
    assert!(message.contains("worldgen/trees:"), "{message}");
    fs::remove_dir_all(fixture.root).unwrap();
}

/// A pack may do without caves, but every mistake in their rules has its place.
#[test]
fn invalid_caves_name_the_field() {
    let root = PathBuf::from(BlockRegistry::BUNDLED_CONTENT);
    let registry = Fixture::bundled_blocks();
    let fixture = Fixture { root, registry }.editable("caves").unwrap();
    let file = fixture.root.join("base/worldgen/caves.json");
    let load = |rules: &serde_json::Value| {
        fs::write(&file, rules.to_string()).unwrap();
        WorldGenConfig::load(&fixture.root, &fixture.registry)
    };
    let good: serde_json::Value =
        serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    load(&good).unwrap();
    for (path, value, expected) in [
        ("/spacing", json!(7), "spacing must be in 8..=32"),
        ("/spacing", json!(33), "spacing must be in 8..=32"),
        ("/depth", json!(-1), "depth must be in 32..=128"),
        ("/chance", json!(1.1), "chance: expected a share"),
        ("/shafts", json!(-0.1), "shafts: expected a share"),
        ("/water", json!(2), "water: expected a share"),
        ("/dens", json!(2), "dens: expected a share"),
        ("/halls", json!([0, 2]), "halls must be a range"),
        ("/halls", json!([3, 2]), "halls must be a range"),
        ("/halls", json!([1, 9]), "halls must be a range"),
        ("/halls", json!([1]), "halls"),
        ("/extra", json!(1), "extra"),
        (
            "/dripstone/rocks",
            json!({"base:granite": 1.5}),
            "dripstone.rocks[base:granite]: expected a share",
        ),
        (
            "/dripstone/rocks",
            json!({"base:skeleton": 0.5}),
            "base:skeleton is no full solid block",
        ),
        (
            "/dripstone/stalactite/1",
            json!("base:x"),
            "dripstone.stalactite[1]",
        ),
        (
            "/dripstone/stalactite/2",
            json!("base:stalagmite-tip"),
            "dripstone.stalactite[2] must hang",
        ),
        (
            "/dripstone/stalagmite/0",
            json!("base:vine"),
            "dripstone.stalagmite[0] must stand",
        ),
        // Long pieces repeat the thick end, so it has to carry itself.
        (
            "/dripstone/stalactite/0",
            json!("base:stalactite-tip"),
            "dripstone.stalactite[0] must hang",
        ),
        (
            "/dripstone/stalagmite/0",
            json!("base:stalagmite-tip"),
            "dripstone.stalagmite[0] must stand",
        ),
        ("/crust/block", json!("base:x"), "crust.block"),
        (
            "/crust/block",
            json!("base:vine"),
            "base:vine cannot lie on a floor",
        ),
        (
            "/crust/block",
            json!("base:granite"),
            "base:granite cannot lie on a floor",
        ),
        ("/crust/chance", json!(-1), "crust.chance: expected a share"),
    ] {
        let mut rules = good.clone();
        let (parent, key) = path.rsplit_once('/').unwrap();
        match rules.pointer_mut(parent).unwrap() {
            serde_json::Value::Array(list) => {
                list[key.parse::<usize>().unwrap()] = value;
            },
            fields => fields[key] = value,
        }
        let message = load(&rules).unwrap_err().to_string();
        assert!(
            message.contains("caves.json") && message.contains(expected),
            "{path}: expected {expected}, got {message}"
        );
    }
    let mut bare = good;
    for key in ["dripstone", "crust"] {
        bare.as_object_mut().unwrap().remove(key);
    }
    load(&bare).unwrap();
    fs::remove_file(&file).unwrap();
    WorldGenConfig::load(&fixture.root, &fixture.registry).unwrap();
    fs::remove_dir_all(fixture.root).unwrap();
}

/// A pack may do without ores, but every mistake in their rules has its place.
#[test]
fn invalid_ores_name_the_field() {
    let root = PathBuf::from(BlockRegistry::BUNDLED_CONTENT);
    let registry = Fixture::bundled_blocks();
    let fixture = Fixture { root, registry }.editable("ores").unwrap();
    let file = fixture.root.join("base/worldgen/ores.json");
    let good: serde_json::Value =
        serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let load = |rules: &serde_json::Value| {
        fs::write(&file, rules.to_string()).unwrap();
        WorldGenConfig::load(&fixture.root, &fixture.registry)
    };
    let lode = good.pointer("/ores/0/lodes/1").unwrap();
    for (path, value, expected) in [
        ("/crystals", json!(1.5), "crystals: expected a share"),
        ("/ores/1/code", json!("native-copper"), "ores[1].code"),
        ("/ores/0/code", json!(" "), "ores[0].code"),
        (
            "/ores/3/deepening",
            json!(-1),
            "deepening: expected a share",
        ),
        ("/ores/0/patch", json!(0), "ores[0].patch"),
        ("/ores/0/cover", json!(1.1), "ores[0].cover"),
        ("/ores/0/grades/0", json!(-1), "ores[0].grades"),
        ("/ores/0/grades/0", json!(1e39), "ores[0].grades"),
        (
            "/ores/0/lodes/0/fill",
            json!(1.1),
            "ores[0].lodes[0].fill: expected a share",
        ),
        // Too large for the number that holds it, so it would be infinite.
        (
            "/ores/0/lodes/0/fill",
            json!(1e39),
            "ores[0].lodes[0].fill: expected a share",
        ),
        (
            "/ores/0/lodes/0/chance",
            json!(-0.1),
            "ores[0].lodes[0].chance: expected a share",
        ),
        ("/ores/0/lodes/0/fill", json!(null), "ores[0].lodes[0].fill"),
        (
            "/ores/0/lodes/0/spacing",
            json!(0),
            "ores[0].lodes[0].spacing",
        ),
        // The corners of such squares would lie beyond all numbers.
        (
            "/ores/0/lodes/0/spacing",
            json!(i32::MAX),
            "ores[0].lodes[0].spacing must be at least 1 and at most 12288",
        ),
        (
            "/ores/0/lodes/0/height",
            json!([1, 17]),
            "ores[0].lodes[0].height",
        ),
        (
            "/ores/0/lodes",
            json!(vec![lode; 17]),
            "ores[0].lodes has 17 entries, expected at most 16",
        ),
        ("/ores/3/child/chance", json!(2), "chance: expected a share"),
        ("/ores/3/child/fill", json!(-1), "fill: expected a share"),
        ("/ores/3/child/of", json!("coal"), "ores[3].child.of"),
    ] {
        let mut rules = good.clone();
        *rules.pointer_mut(path).unwrap() = value;
        let message = load(&rules).unwrap_err().to_string();
        assert!(
            message.contains("ores.json") && message.contains(expected),
            "{path}: expected {expected}, got {message}"
        );
    }
    let mut rules = good.clone();
    let spacing = rules.pointer_mut("/ores/0/lodes/0/spacing").unwrap();
    *spacing = json!(12288);
    load(&rules).unwrap();
    fs::remove_file(&file).unwrap();
    WorldGenConfig::load(&fixture.root, &fixture.registry).unwrap();
    fs::remove_dir_all(fixture.root).unwrap();
}

/// A pack may do without ruins, but every mistake in their drawings has its place.
#[test]
fn invalid_ruins_name_the_field() {
    let root = PathBuf::from(BlockRegistry::BUNDLED_CONTENT);
    let registry = Fixture::bundled_blocks();
    let fixture = Fixture { root, registry }.editable("ruins").unwrap();
    let file = fixture.root.join("base/worldgen/ruins.json");
    let good = json!({
        "spacing": 64, "chance": 1, "bricks": 0.5, "decay": 0.2,
        "rocks": {"base:granite": "base:weathered-bricks-granite"},
        "vessels": [
            {"block": "base:cracked-vessel-ore", "weight": 1},
            {"block": "base:cracked-vessel-arctic", "weight": 1, "max_temp": 0}
        ],
        "legend": {
            "#": "masonry", "w": "water", "v": "vessel",
            "g": {"block": "base:bony-soil"}, "s": {"block": "base:skeleton"},
            "d": {"block": "base:door"}, "l": {"block": "base:water-fresh"}
        },
        "plans": [
            {"code": "a", "weight": 1, "buried": 1,
             "layers": [["g#."], ["sv#"], ["..#"]]},
            {"code": "b", "weight": 1, "layers": [["#."], ["v."]]}
        ]
    });
    let load = |rules: &serde_json::Value| {
        fs::write(&file, rules.to_string()).unwrap();
        WorldGenConfig::load(&fixture.root, &fixture.registry)
    };
    load(&good).unwrap();
    let wide = "#".repeat(33);
    let tall = vec![vec!["#"]; 65];
    let [vessel, plan] = ["/vessels/0", "/plans/0"]
        .map(|path| good.pointer(path).unwrap().clone());
    for (path, value, expected) in [
        ("/spacing", json!(2), "spacing must be at least 3"),
        ("/spacing", json!(12289), "at most 12288"),
        (
            "/vessels",
            json!(vec![vessel; 257]),
            "vessels has 257 entries, expected at most 256",
        ),
        (
            "/plans",
            json!(vec![plan; 257]),
            "plans has 257 entries, expected at most 256",
        ),
        (
            "/plans/0/layers",
            json!(tall),
            "plans[0].layers has 65 entries, expected at most 64",
        ),
        ("/chance", json!(1.1), "chance: expected a share"),
        ("/bricks", json!(-0.1), "bricks: expected a share"),
        ("/decay", json!(2), "decay: expected a share"),
        ("/rocks", json!({}), "rocks must not be empty"),
        (
            "/rocks/base:granite",
            json!("base:x"),
            "rocks[base:granite]",
        ),
        (
            "/rocks/base:granite",
            json!("base:skeleton"),
            "base:skeleton is no full solid block",
        ),
        ("/vessels/0/block", json!("base:x"), "vessels[0].block"),
        ("/vessels/0/block", json!("base:vine"), "vessels[0].block"),
        ("/vessels/0/weight", json!(0), "vessels[0].weight"),
        ("/vessels/1/weight", json!(1e39), "vessels[1].weight"),
        // Nothing would be left for a warm place.
        (
            "/vessels/0",
            json!({"block": "base:cracked-vessel-ore",
            "weight": 1, "max_temp": 5}),
            "one for every climate",
        ),
        ("/legend", json!({".": "rock"}), "legend must leave"),
        ("/legend", json!({"##": "rock"}), "legend"),
        ("/legend", json!({"#": "wood"}), "legend.#"),
        ("/plans", json!([]), "plans must not be empty"),
        ("/plans/0/code", json!(" "), "plans[0].code"),
        ("/plans/1/code", json!("a"), "plans[1].code"),
        ("/plans/0/weight", json!(-1), "plans[0].weight"),
        ("/plans/0/buried", json!(3), "plans[0].buried"),
        ("/plans/0/layers", json!([]), "plans[0].layers"),
        ("/plans/0/layers", json!([[]]), "plans[0].layers"),
        (
            "/plans/0/layers",
            json!([[wide]]),
            "plans[0].layers must all have the same size of 1 to 32 cells",
        ),
        ("/plans/0/layers/1", json!(["#"]), "plans[0].layers"),
        (
            "/plans/0/layers/1",
            json!(["###", "###"]),
            "plans[0].layers",
        ),
        (
            "/plans/0/layers/1/0",
            json!(".?#"),
            "plans[0].layers[1][0][1]",
        ),
        // Neither the ground nor the air can hold just anything.
        (
            "/plans/0/layers/0/0",
            json!(".v."),
            "plans[0].layers[0][0][1]",
        ),
        (
            "/plans/0/layers/0/0",
            json!(".s."),
            "plans[0].layers[0][0][1]",
        ),
        (
            "/plans/0/layers/0/0",
            json!(".w."),
            "plans[0].layers[1][0][1]",
        ),
        (
            "/plans/0/layers/1/0",
            json!(".w."),
            "plans[0].layers[1][0][1]",
        ),
        (
            "/plans/0/layers/1/0",
            json!(".l."),
            "plans[0].layers[1][0][1]",
        ),
        (
            "/plans/0/layers/1/0",
            json!(".d."),
            "plans[0].layers[1][0][1]",
        ),
        (
            "/plans/0/layers/2/0",
            json!("v.."),
            "plans[0].layers[2][0][0]",
        ),
        (
            "/plans/1/layers/1/0",
            json!(".v"),
            "plans[1].layers[1][0][1]",
        ),
        ("/plans/0/extra", json!(1), "extra"),
    ] {
        let mut rules = good.clone();
        let (parent, key) = path.rsplit_once('/').unwrap();
        match rules.pointer_mut(parent).unwrap() {
            serde_json::Value::Array(list) => {
                list[key.parse::<usize>().unwrap()] = value;
            },
            fields => fields[key] = value,
        }
        let message = load(&rules).unwrap_err().to_string();
        assert!(
            message.contains("ruins.json") && message.contains(expected),
            "{path}: expected {expected}, got {message}"
        );
    }
    fs::remove_file(&file).unwrap();
    WorldGenConfig::load(&fixture.root, &fixture.registry).unwrap();
    fs::remove_dir_all(fixture.root).unwrap();
}

/// A pack may do without villages, but every mistake in their houses has its place.
#[test]
fn invalid_settlements_name_the_field() {
    let root = PathBuf::from(BlockRegistry::BUNDLED_CONTENT);
    let registry = Fixture::bundled_blocks();
    let fixture = Fixture { root, registry };
    let fixture = fixture.editable("settlements").unwrap();
    let file = fixture.root.join("base/worldgen/settlements.json");
    let good = json!({
        "foundation": "base:cobblestone",
        "legend": {
            "p": {"block": "base:planks"},
            "d": {"block": "base:door", "facing": "south"},
            "D": {"block": "base:door-upper", "facing": "south"}
        },
        "houses": [{
            "code": "hut", "buried": 1,
            "layers": [["ppp", "ppp"], ["p p", "pdp"], ["p p", "pDp"]]
        }],
        "kinds": [{
            "code": "farm", "spacing": 100, "chance": 1, "tries": 4,
            "lots": [
                {"house": "hut", "at": [0, 0]},
                {"house": "hut", "at": [9, 0], "turn": 1, "optional": true}
            ]
        }]
    });
    let load = |rules: &serde_json::Value| {
        fs::write(&file, rules.to_string()).unwrap();
        WorldGenConfig::load(&fixture.root, &fixture.registry)
    };
    load(&good).unwrap();
    for (path, value, expected) in [
        ("/foundation", json!("base:torch"), "is no full solid block"),
        ("/legend/ ", json!({"block": "base:planks"}), "legend must"),
        (
            "/legend/p/block",
            json!("base:x"),
            "houses[0].layers[0][0][0]",
        ),
        ("/legend/p/facing", json!("up"), "legend.p.facing"),
        ("/houses/0/code", json!(" "), "houses[0].code"),
        (
            "/houses/0/layers",
            json!(vec![vec!["p"]; 65]),
            "houses[0].layers has 65 entries, expected at most 64",
        ),
        ("/houses/0/buried", json!(0), "houses[0].buried"),
        ("/houses/0/buried", json!(3), "houses[0].buried"),
        ("/houses/0/layers/1", json!(["p p"]), "houses[0].layers"),
        ("/houses/0/layers/2/1", json!("p?p"), "layers[2][1][1]"),
        ("/kinds/0/code", json!(""), "kinds[0].code"),
        ("/kinds/0/spacing", json!(20), "kinds[0].spacing"),
        (
            "/kinds/0/spacing",
            json!(12289),
            "kinds[0].spacing must be at least 23 and at most 12288",
        ),
        ("/kinds/0/chance", json!(2), "chance: expected a share"),
        ("/kinds/0/tries", json!(0), "kinds[0].tries"),
        ("/kinds/0/tries", json!(33), "kinds[0].tries"),
        ("/kinds/0/lots/0/house", json!("inn"), "there is no inn"),
        ("/kinds/0/lots/1/turn", json!(4), "lots[1].turn"),
        ("/kinds/0/lots/1/at", json!([2, 1]), "on another lot"),
        // Side by side only until the settlement turns, because no cell is in the middle.
        ("/kinds/0/lots/1/at", json!([0, 2]), "on another lot"),
        ("/kinds/0/lots/1/at", json!([i32::MAX, 0]), "lots[1].at"),
        (
            "/kinds/0/lots/0/optional",
            json!(true),
            "must not be optional",
        ),
    ] {
        let mut rules = good.clone();
        let (parent, key) = path.rsplit_once('/').unwrap();
        match rules.pointer_mut(parent).unwrap() {
            serde_json::Value::Array(list) => {
                list[key.parse::<usize>().unwrap()] = value;
            },
            fields => fields[key] = value,
        }
        let message = load(&rules).unwrap_err().to_string();
        assert!(
            message.contains("settlements.json") && message.contains(expected),
            "{path}: {message}"
        );
    }
    // No two entries share a name, and no list goes on forever.
    for (list, count, expected) in [
        ("/houses", 2, "houses[1].code"),
        ("/houses", 65, "houses has 65 entries, expected at most 64"),
        ("/kinds", 2, "kinds[1].code"),
        ("/kinds", 257, "kinds has 257 entries, expected at most 256"),
        (
            "/kinds/0/lots",
            65,
            "kinds[0].lots has 65 entries, expected at most 64",
        ),
    ] {
        let mut rules = good.clone();
        let entries = rules.pointer_mut(list).unwrap().as_array_mut().unwrap();
        let entry = entries[0].clone();
        entries.resize(count, entry.clone());
        entries.fill(entry);
        let message = load(&rules).unwrap_err().to_string();
        assert!(message.contains(expected), "{list}: {message}");
    }
    fs::remove_file(&file).unwrap();
    WorldGenConfig::load(&fixture.root, &fixture.registry).unwrap();
    fs::remove_dir_all(fixture.root).unwrap();
}
