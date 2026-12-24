// Exercise the save codec with the same plant registry as the shape tests.
mod chunk;
// Exercise the colormap schema and sampling through the public registry.
mod colormap;
mod lang;
mod reef;
mod water;

use std::path::Path;

use glam::{DVec3, ivec3};
use voxelith_core::{
    Aabb, BlockId, BlockPos, BlockRegistry, BlockShape, BlockSupport,
    BlockTint, CellState, Chunk, ChunkCells, ChunkStorage, CodecError, Content,
    ContentError, DropEntry, Face, Ingredient, ItemGrip, ItemId, LocalIndex,
    RecipeShape, RenderLayer, ShapeBox, TextureRef, TintSample, ToolKind,
    WaterUse,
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

    const GRASS: Option<&'static str> = Some("base:soil-medium-grass");

    /// All biome plants lack items. Green ones share the climate colours of a block.
    const BIOME_PLANTS: [(&'static str, Option<&'static str>); 32] = [
        ("base:shrub-dwarf", Self::GRASS),
        ("base:cottongrass", Self::GRASS),
        ("base:lichen", None),
        ("base:bunchgrass", Self::GRASS),
        ("base:sagebrush", None),
        ("base:dead-bush", None),
        ("base:grass-savanna-lower", None),
        ("base:grass-savanna-upper", None),
        ("base:vine", Self::GRASS),
        ("base:willow-strand", Some("base:leaves-willow")),
        ("base:flower-orchid", None),
        ("base:reed-lower", Self::GRASS),
        ("base:reed-upper", None),
        ("base:cattail-lower", Self::GRASS),
        ("base:cattail-upper", None),
        ("base:cactus", None),
        ("base:lily-pad", Self::GRASS),
        // Plants in and on the water keep their painted colors all year.
        ("base:water-crowfoot", None),
        ("base:papyrus-lower", None),
        ("base:papyrus-upper", None),
        ("base:milfoil", None),
        ("base:pondweed", None),
        ("base:hornwort", None),
        ("base:tape-grass", None),
        ("base:stonewort", None),
        ("base:eelgrass", None),
        ("base:turtle-grass", None),
        ("base:giant-kelp", None),
        ("base:sargassum", None),
        ("base:sugar-kelp", None),
        ("base:bladderwrack", None),
        ("base:red-algae", None),
    ];

    /// Seaweed holds on to rock and gravel instead of rooting in a soft bed.
    const SEAWEED: [&'static str; 5] = [
        "base:giant-kelp",
        "base:sargassum",
        "base:sugar-kelp",
        "base:bladderwrack",
        "base:red-algae",
    ];

    /// Expected display names in palette order, independent of the pack templates.
    const COLOURS: [(&'static str, &'static str, &'static str); 16] = [
        ("white", "White", "白色"),
        ("silver", "Light Gray", "浅灰色"),
        ("gray", "Gray", "灰色"),
        ("black", "Black", "黑色"),
        ("brown", "Brown", "棕色"),
        ("red", "Red", "红色"),
        ("orange", "Orange", "橙色"),
        ("yellow", "Yellow", "黄色"),
        ("lime", "Lime", "黄绿色"),
        ("green", "Green", "绿色"),
        ("cyan", "Cyan", "青色"),
        ("sky", "Light Blue", "浅蓝色"),
        ("blue", "Blue", "蓝色"),
        ("purple", "Purple", "紫色"),
        ("magenta", "Magenta", "品红色"),
        ("pink", "Pink", "粉色"),
    ];

    /// Merge the four palettes into the expected ID order, keeping air at zero.
    fn with_colours(plain: &[&str]) -> Vec<String> {
        let mut codes: Vec<_> =
            plain.iter().map(|&code| code.to_owned()).collect();
        for series in ["terracotta", "plaster", "cloth", "glass"] {
            codes.extend(
                Self::COLOURS
                    .iter()
                    .map(|(colour, _, _)| format!("base:{series}-{colour}")),
            );
        }
        // Only pack definitions join the sort after template expansion.
        let (_, definitions) =
            codes.split_first_mut().expect("reserved air ID");
        definitions.sort_unstable();
        codes
    }

    /// Check selection geometry, attachment and color for both plant collections.
    fn check_plant(reg: &BlockRegistry, code: &str, tinted: Option<&str>) {
        let id = |name: &str| reg.id(name).expect(name);
        let plant = reg.def(id(code)).expect("registered plant");
        assert!(plant.no_item && plant.drops.is_empty(), "{code}");
        let tint = tinted.map(|other| BlockTint {
            colormap: reg
                .def(id(other))
                .expect("registered reference")
                .tint
                .expect("reference tint")
                .colormap,
            faces: [true; 6],
        });
        assert_eq!(plant.tint, tint, "{code}");
        let support = match code {
            "base:cactus" => BlockSupport::BelowAny(Box::new([
                id("base:sand"),
                id("base:sand-red"),
                id("base:cactus"),
            ])),
            "base:lily-pad" | "base:water-crowfoot" => {
                BlockSupport::BelowAny(Box::new([
                    id("base:water-fresh"),
                    id("base:lake-ice"),
                ]))
            },
            "base:tape-grass" | "base:eelgrass" | "base:turtle-grass" => {
                BlockSupport::BelowAny(Box::new([
                    id("base:sand"),
                    id("base:mud"),
                ]))
            },
            _ if plant.water == WaterUse::Needs => {
                let beds: &[_] = if Self::SEAWEED.contains(&code) {
                    &[
                        "base:gravel",
                        "base:andesite",
                        "base:basalt",
                        "base:granite",
                        "base:limestone",
                        "base:sandstone",
                        "base:slate",
                    ]
                } else {
                    &["base:gravel", "base:sand", "base:mud", "base:peat"]
                };
                let mut beds: Vec<_> = beds.iter().map(|bed| id(bed)).collect();
                if matches!(code, "base:giant-kelp" | "base:sargassum") {
                    beds.extend(
                        Self::REEF_ROCKS
                            .map(|rock| id(&format!("base:{rock}"))),
                    );
                }
                // A stem also grows on itself.
                beds.extend((!plant.tips.is_empty()).then(|| id(code)));
                BlockSupport::BelowAny(beds.into())
            },
            "base:willow-strand" => BlockSupport::Above,
            "base:vine" => BlockSupport::Above,
            _ => BlockSupport::Below,
        };
        assert_eq!(plant.support, Some(support), "{code}");
        let (water, tips) = match code {
            "base:hornwort" | "base:milfoil" | "base:pondweed"
            | "base:giant-kelp" | "base:sargassum" => (WaterUse::Needs, 3),
            "base:stonewort" | "base:tape-grass" | "base:eelgrass"
            | "base:turtle-grass" => (WaterUse::Needs, 0),
            _ if Self::SEAWEED.contains(&code) => (WaterUse::Needs, 0),
            "base:reed-lower" | "base:cattail-lower" | "base:papyrus-lower" => {
                (WaterUse::Holds, 0)
            },
            _ => (WaterUse::Displaces, 0),
        };
        assert_eq!((plant.water, plant.tips.len()), (water, tips), "{code}");

        // The cactus must collide even though a pack can disable individual boxes.
        if code == "base:cactus" {
            assert!(plant.solid && !plant.replaceable);
            assert_eq!(plant.hardness, 0.4);
            let shape = ShapeBox::try_from([1, 0, 1, 15, 16, 15])
                .expect("cactus bounds");
            assert_eq!(plant.shape.boxes(), [shape]);
            assert!(plant.shape.collision_boxes().copied().eq([shape]));
            assert!(!plant.models.is_empty());
            return;
        }
        assert!(!plant.solid && plant.replaceable, "{code}");
        assert_eq!(plant.hardness, 0., "{code}");
        assert_eq!(plant.light_opacity, 0, "{code}");
        assert_eq!(plant.render, RenderLayer::Foliage, "{code}");
        assert!(plant.shape.is_plant(), "{code}");
        // The lower half shows a tall plant as a whole.
        assert_eq!(plant.models.is_empty(), code.ends_with("-upper"), "{code}");
        let faces = plant.textures.iter().map(TextureRef::path);
        assert!(faces.eq([Path::new(""); 6]), "{code}");
        let height = match code {
            "base:lily-pad" => 1,
            "base:water-crowfoot" => 3,
            _ => 0,
        };
        if height > 0 {
            let pad = ShapeBox::try_from([0, 0, 0, 16, height, 16])
                .expect("floating bounds");
            let floating = BlockShape::Plant {
                bounds: pad,
                floating: true,
            };
            assert_eq!(plant.shape, floating);
        }
        // Check both directions so the two halves cannot cross species.
        let upper = code
            .strip_suffix("-lower")
            .map(|s| id(&format!("{s}-upper")));
        let lower = code
            .strip_suffix("-upper")
            .map(|s| id(&format!("{s}-lower")));
        assert_eq!((plant.upper, plant.lower), (upper, lower), "{code}");
    }

    /// Build the shape of an ordinary plant on the ground.
    fn plant_shape(bounds: ShapeBox) -> BlockShape {
        BlockShape::Plant {
            bounds,
            floating: false,
        }
    }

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
        let pack = dir.path().join("test");
        image::RgbaImage::new(4, 8)
            .save(pack.join("textures/leaf.png"))
            .expect("write plant texture");
        std::fs::create_dir(pack.join("models")).expect("create models");
        std::fs::write(pack.join("models/leaf.json"), Self::card().to_string())
            .expect("write plant model");
        let blocks = pack.join("blocks");
        for (code, bounds, upper) in [
            ("plant", [2, 0, 2, 14, 10, 14], None),
            ("plant-lower", [0, 0, 0, 16, 16, 16], Some("plant-upper")),
            ("plant-upper", [2, 0, 2, 14, 12, 14], None),
        ] {
            // Give the upper a conflicting list to prove the pair takes priority.
            let support = if code == "plant-upper" {
                serde_json::json!({"below": ["test:andesite"]})
            } else {
                serde_json::json!("below")
            };
            let models: &[&str] = if code == "plant-upper" {
                &[]
            } else {
                &["leaf"]
            };
            let block = serde_json::json!({
                "code": code, "shape": {"plant": bounds}, "solid": false,
                "replaceable": true, "support": support, "no_item": true,
                "upper": upper, "models": models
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

    /// Describe a model of one upright card for tests that change single fields.
    fn card() -> serde_json::Value {
        serde_json::json!({
            "textures": {"green": "leaf"},
            "cards": [{
                "texture": "green", "from": [4, 0, 8], "to": [12, 16, 8],
                "uv": [0, 0, 4, 8], "pivot": [8, 0, 8], "rotate": [0, 0, 0],
                "shade": [0.5, 1]
            }]
        })
    }

    /// Exercise hanging and selective plants against different supporting faces.
    fn attachments() -> BlockRegistry {
        let dir = Self::plants();
        for (code, mut block) in [
            ("sand", serde_json::json!({"solid": true})),
            ("soil", serde_json::json!({"solid": true})),
            (
                "leaves",
                serde_json::json!({"solid": true, "render": "cutout"}),
            ),
            (
                "shelf",
                serde_json::json!({
                    "solid": true, "shape": {"boxes": [[0, 8, 0, 16, 16, 16]]}
                }),
            ),
            (
                "vine",
                serde_json::json!({
                    "solid": false, "shape": {"plant": [2, 0, 2, 14, 16, 14]},
                    "replaceable": true, "models": ["leaf"],
                    "support": "above"
                }),
            ),
            // Both codes sort after the referencing file, including a non-solid.
            (
                "bush",
                serde_json::json!({
                    "solid": false, "shape": {"plant": [2, 0, 2, 14, 10, 14]},
                    "replaceable": true, "models": ["leaf"],
                    "support": {"below": ["test:sand", "test:vine"]}
                }),
            ),
        ] {
            // All blocks look alike to isolate the attachment rule.
            let fields = block.as_object_mut().expect("block object");
            if !fields.contains_key("models") {
                let textures = serde_json::json!({"all": "rock"});
                fields.insert("textures".into(), textures);
            }
            Self::write_block(&dir, code, block);
        }
        Self::load(dir.path()).expect("load attachments")
    }

    /// Save one block of the test pack under its own code.
    fn write_block(
        dir: &tempfile::TempDir,
        code: &str,
        mut block: serde_json::Value,
    ) {
        let fields = block.as_object_mut().expect("block object");
        fields.insert("code".into(), code.into());
        let file = dir.path().join(format!("test/blocks/{code}.json"));
        std::fs::write(file, block.to_string()).expect("write block");
    }

    /// Load the shipped pack independently of the caller's working directory.
    fn bundled() -> Content {
        Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
            .expect("load base pack")
    }

    /// Keep only the blocks of the shipped pack.
    fn base() -> BlockRegistry {
        Self::bundled().blocks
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

/// Only a recognized content directory lets a pack omit its blocks directory.
#[test]
fn worldgen_only_pack_loads_but_metadata_alone_fails() {
    let dir = Fixtures::crafting();
    let pack = dir.path().join("terrain");
    std::fs::create_dir(&pack).unwrap();
    std::fs::write(pack.join("pack.json"), r#"{"id":"terrain"}"#).unwrap();

    let error = Fixtures::error(dir.path());
    assert!(matches!(error, ContentError::Io { file, .. }
        if file.ends_with("terrain/blocks")));

    std::fs::create_dir(pack.join("worldgen")).unwrap();
    let blocks = Fixtures::load(dir.path()).expect("worldgen-only pack");
    assert!(blocks.id("test:andesite").is_some());
}

/// Check reserved air, stable IDs and face-specific texture fallback.
#[test]
fn loads_base_pack() {
    let reg = Fixtures::base();
    // Variants join the existing sorted IDs, with air still reserved at zero.
    assert_eq!(reg.len(), 216);
    assert_eq!(
        reg.codes(),
        Fixtures::with_colours(&[
            "core:air",
            "base:andesite",
            "base:anemone",
            "base:basalt",
            "base:berry-bush-blueberry",
            "base:berry-bush-blueberry-ripe",
            "base:bladderwrack",
            "base:branch-acacia",
            "base:branch-birch",
            "base:branch-jungle",
            "base:branch-mangrove",
            "base:branch-oak",
            "base:branch-pine",
            "base:branch-spruce",
            "base:branch-willow",
            "base:bricks",
            "base:bunchgrass",
            "base:cactus",
            "base:cattail-lower",
            "base:cattail-upper",
            "base:chest",
            "base:cobblestone",
            "base:coral-brain-olive",
            "base:coral-brain-rust",
            "base:coral-fan-gold",
            "base:coral-fan-red",
            "base:coral-fan-violet",
            "base:coral-leather",
            "base:coral-lettuce",
            "base:coral-staghorn-blue",
            "base:coral-staghorn-tan",
            "base:coral-table",
            "base:cottongrass",
            "base:dead-bush",
            "base:eelgrass",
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
            "base:flower-orchid",
            "base:flower-poppy",
            "base:giant-kelp",
            "base:glass",
            "base:granite",
            "base:grass-double-lower",
            "base:grass-double-upper",
            "base:grass-medium",
            "base:grass-savanna-lower",
            "base:grass-savanna-upper",
            "base:grass-short",
            "base:grass-tall",
            "base:gravel",
            "base:hornwort",
            "base:ice",
            "base:lake-ice",
            "base:leaves-acacia",
            "base:leaves-birch",
            "base:leaves-jungle",
            "base:leaves-mangrove",
            "base:leaves-oak",
            "base:leaves-pine",
            "base:leaves-spruce",
            "base:leaves-willow",
            "base:lichen",
            "base:lily-pad",
            "base:limestone",
            "base:log-acacia",
            "base:log-birch",
            "base:log-jungle",
            "base:log-mangrove",
            "base:log-oak",
            "base:log-pine",
            "base:log-spruce",
            "base:log-willow",
            "base:loose-sticks",
            "base:loose-stones",
            "base:milfoil",
            "base:mud",
            "base:mushroom-bolete",
            "base:papyrus-lower",
            "base:papyrus-upper",
            "base:peat",
            "base:planks",
            "base:planks-acacia",
            "base:planks-birch",
            "base:planks-jungle",
            "base:planks-mangrove",
            "base:planks-pine",
            "base:planks-spruce",
            "base:planks-willow",
            "base:podzol",
            "base:pondweed",
            "base:red-algae",
            "base:reed-lower",
            "base:reed-upper",
            "base:reef-pedestal",
            "base:reef-rock-gray",
            "base:reef-rock-olive",
            "base:reef-rock-rose",
            "base:sagebrush",
            "base:sand",
            "base:sand-coral",
            "base:sand-red",
            "base:sandstone",
            "base:sargassum",
            "base:sea-whip",
            "base:seashell-cockle",
            "base:seashell-conch",
            "base:seashell-scallop",
            "base:shrub-dwarf",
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
            "base:soil-tundra",
            "base:sponge-barrel",
            "base:sponge-tube-purple",
            "base:sponge-tube-yellow",
            "base:starfish",
            "base:stonewort",
            "base:sugar-kelp",
            "base:tape-grass",
            "base:terracotta",
            "base:torch",
            "base:torch-out",
            "base:turtle-grass",
            "base:vine",
            "base:water-crowfoot",
            "base:water-fresh",
            "base:water-salt",
            "base:willow-strand",
        ])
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
    // Each of the eight woods has its own map beside grass, water and its haze.
    assert_eq!(reg.colormaps().len(), 11);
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

/// Keep the original ground vegetation decorative and pair both halves.
#[test]
fn base_pack_vegetation_is_decorative() {
    let reg = Fixtures::base();
    // Flowers keep their painted colors, and upper halves show nothing.
    for code in Fixtures::VEGETATION {
        let painted =
            code.starts_with("base:flower-") || code.ends_with("-upper");
        let tint = Fixtures::GRASS.filter(|_| !painted);
        Fixtures::check_plant(&reg, code, tint);
    }
}

/// Verify the biome woods, shovel drops and plant rules in the shipped registry.
#[test]
fn base_pack_biome_blocks() {
    let content = Fixtures::bundled();
    let reg = &content.blocks;
    let id =
        |code: &str| reg.id(code).unwrap_or_else(|| panic!("missing {code}"));
    let block = |code: &str| reg.def(id(code)).unwrap();
    let grass = block("base:grass-short").tint.unwrap();
    let mut maps = std::collections::HashSet::from([
        grass.colormap,
        block("base:water-fresh").tint.unwrap().colormap,
    ]);
    // All woods share the oak mining properties, but each canopy has its own map.
    for wood in [
        "oak", "birch", "pine", "spruce", "acacia", "jungle", "willow",
        "mangrove",
    ] {
        let log = block(&format!("base:log-{wood}"));
        let leaves = block(&format!("base:leaves-{wood}"));
        let planks = if wood == "oak" {
            block("base:planks")
        } else {
            block(&format!("base:planks-{wood}"))
        };
        for (def, tool, hardness) in [
            (log, ToolKind::Axe, 3.0),
            (leaves, ToolKind::Knife, 0.3),
            (planks, ToolKind::Axe, 2.0),
        ] {
            assert!(def.solid && def.shape.is_full(), "{}", def.code);
            assert_eq!(
                (def.tool, def.hardness, def.tier),
                (Some(tool), hardness, 0),
                "{}",
                def.code
            );
        }
        // Leaves show cards instead of faces, and some light passes through them.
        assert_eq!(leaves.render, RenderLayer::Foliage);
        assert_eq!(leaves.light_opacity, 1);
        assert_eq!(leaves.models.len(), 4);
        let branch = block(&format!("base:branch-{wood}"));
        assert!(branch.no_item && branch.solid && branch.shape.is_full());
        assert_eq!(
            (branch.tool, branch.hardness, &branch.drops),
            (log.tool, log.hardness, &log.drops)
        );
        let bark = log.textures[Face::North as usize].path();
        assert!(branch.textures.iter().all(|face| face.path() == bark));
        assert_eq!(leaves.drops, block("base:leaves-oak").drops);
        let tint = leaves.tint.unwrap();
        assert_eq!(tint.faces, [true; 6]);
        assert!(maps.insert(tint.colormap), "shared leaf map for {wood}");
    }
    for code in [
        "base:soil-tundra",
        "base:podzol",
        "base:sand-red",
        "base:mud",
        "base:peat",
    ] {
        let ground = block(code);
        assert!(ground.solid && ground.shape.is_full(), "{code}");
        assert_eq!(ground.tool, Some(ToolKind::Shovel), "{code}");
        assert_eq!(
            ground.drops,
            [DropEntry::builder()
                .item(content.items.id(code).unwrap())
                .count(1..=1)
                .chance(1.)
                .build()],
            "{code}"
        );
    }
    for (code, tinted) in Fixtures::BIOME_PLANTS {
        Fixtures::check_plant(reg, code, tinted);
    }
}

/// Verify the creative building palette through the shipped block and item registries.
#[test]
fn coloured_blocks_are_complete() {
    use std::collections::HashSet;
    use voxelith_core::Translations;

    let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
    let content = Content::load(root).unwrap();
    let lang = Translations::load(root).unwrap();
    let pick = Some(ToolKind::Pickaxe);
    let mut textures = HashSet::new();
    let mut names = [HashSet::new(), HashSet::new()];
    for (series, en, zh, hardness, tool) in [
        ("terracotta", "Terracotta", "陶瓦", 1.5, pick),
        ("plaster", "Plaster", "灰泥", 1.5, pick),
        ("cloth", "Cloth", "织物", 0.6, None),
        ("glass", "Glass", "玻璃", 0.3, None),
    ] {
        // Only terracotta and glass also ship without a colour suffix.
        let plain =
            matches!(series, "terracotta" | "glass").then_some(("", "", ""));
        for (colour, english, chinese) in
            Fixtures::COLOURS.into_iter().chain(plain)
        {
            let (code, suffix, name) = if colour.is_empty() {
                (format!("base:{series}"), String::new(), en.to_owned())
            } else {
                (
                    format!("base:{series}-{colour}"),
                    format!("_{colour}"),
                    format!("{english} {en}"),
                )
            };
            let id = content.blocks.id(&code).expect(&code);
            let block = content.blocks.def(id).unwrap();
            let item_id = content.items.id(&code).expect(&code);
            let item = content.items.def(item_id).unwrap();
            assert_eq!(item.block, Some(id), "{code}");
            // Glass now uses its block model just like the other building materials.
            assert_eq!(item.icon_block(&content.blocks), Some(id), "{code}");
            assert!(
                block.solid && block.shape.is_full() && !block.fluid,
                "{code}"
            );
            assert_eq!(
                (block.hardness, block.tool, block.tier),
                (hardness, tool, 0),
                "{code}"
            );
            assert_eq!(item.fuel_hours, None, "{code}");
            assert!(
                !content.recipes.all().iter().any(|r| r.output.0 == item_id),
                "{code}"
            );

            let path = block.textures[0].path();
            assert!(
                path.ends_with(format!("block/{series}{suffix}.png")),
                "{code}"
            );
            assert!(
                block.textures.iter().all(|face| face.path() == path),
                "{code}"
            );
            assert!(textures.insert(path), "{code}");
            if series == "glass" {
                assert!(block.drops.is_empty(), "{code}");
                assert_eq!(block.render, RenderLayer::Translucent, "{code}");
                assert_eq!(block.light_opacity, 0, "{code}");
                let frame = block.overlay.as_ref().expect(&code);
                assert!(
                    frame
                        .texture
                        .ends_with(format!("block/glass_frame{suffix}.png")),
                    "{code}"
                );
                assert!(textures.insert(frame.texture.as_path()), "{code}");
            } else {
                assert_eq!(block.render, RenderLayer::Opaque, "{code}");
                assert_eq!(
                    block.drops,
                    [DropEntry::builder()
                        .item(item_id)
                        .count(1..=1)
                        .chance(1.)
                        .build()],
                    "{code}"
                );
            }
            for (seen, (locale, expected)) in names
                .iter_mut()
                .zip([("en_us", name), ("zh_cn", format!("{chinese}{zh}"))])
            {
                let actual = lang.item_name(locale, item);
                assert_eq!(actual, expected, "{locale} {code}");
                assert!(
                    seen.insert(actual),
                    "duplicate {locale} name {actual}"
                );
            }
        }
    }
    assert_eq!(names.map(|seen| seen.len()), [66, 66]);
    // Every block has one base texture, and the seventeen panes also have frames.
    assert_eq!(textures.len(), 83);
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

/// Expand nested strings before resolving block items, tags and explicit drops.
#[test]
fn variants_expand_every_string() {
    let dir = Fixtures::pack();
    let pack = dir.path().join("test");
    std::fs::create_dir(pack.join("blocks")).unwrap();
    std::fs::create_dir(pack.join("textures")).unwrap();
    for name in ["wool_red", "wool_sky"] {
        std::fs::write(pack.join(format!("textures/{name}.png")), []).unwrap();
    }
    // Two drops distinguish the explicit table from the default self drop.
    std::fs::write(
        pack.join("blocks/wool.json"),
        r#"{"variants":["red","sky"],"code":"wool-{variant}","solid":true,
            "textures":{"all":"wool_{variant}"},"tags":["{variant}-{variant}"],
            "drops":[{"item":"wool-{variant}","count":[2,2],"chance":1}]}"#,
    )
    .unwrap();

    let content = Content::load(dir.path()).unwrap();
    assert_eq!(
        content.blocks.codes(),
        ["core:air", "test:wool-red", "test:wool-sky"]
    );
    assert_eq!(content.items.codes(), ["test:wool-red", "test:wool-sky"]);
    for (code, texture, tag) in [
        ("test:wool-red", "wool_red.png", "red-red"),
        ("test:wool-sky", "wool_sky.png", "sky-sky"),
    ] {
        let id = content.blocks.id(code).unwrap();
        let block = content.blocks.def(id).unwrap();
        let item = content.items.id(code).unwrap();
        let def = content.items.def(item).unwrap();
        assert_eq!(def.block, Some(id));
        assert_eq!(&*def.tags, &[content.items.tag(tag).unwrap()]);
        assert_eq!(block.drops.len(), 1);
        assert_eq!(block.drops[0].item, item);
        assert_eq!(block.drops[0].count, 2..=2);
        assert!(
            block
                .textures
                .iter()
                .all(|face| face.path().ends_with(texture))
        );
    }
}

/// Reject invalid templates at the original file and the exact offending field.
#[test]
fn variant_errors_name_their_field() {
    use serde_json::json;

    let dir = Fixtures::crafting();
    let file = dir.path().join("test/blocks/wool.json");
    let template = "wool-{variant}";
    // Wrong types are rejected by Serde, names and placeholders by the loader.
    for (variants, code, expected) in [
        (json!([]), template, "variants"),
        (json!(null), template, "variants"),
        (json!(["red", "red"]), template, "variants[1]"),
        (json!(["Red"]), template, "variants[0]"),
        (json!([""]), template, "variants[0]"),
        (json!(["red", 1]), template, "variants[1]"),
        (json!(["red"]), "wool", "code"),
    ] {
        let block = json!({
            "variants": variants, "code": code, "solid": true,
            "textures": {"all": "rock"}
        });
        std::fs::write(&file, block.to_string()).unwrap();
        let error = Fixtures::error(dir.path());
        assert!(
            matches!(&error, ContentError::Invalid { file, path, .. }
                | ContentError::Json { file, path, .. }
                if file.ends_with("blocks/wool.json") && path == expected),
            "{block}: {error}"
        );
    }
}

/// Never register a literal placeholder as an ordinary block ID.
#[test]
fn variant_placeholder_requires_names() {
    let dir = Fixtures::crafting();
    let file = dir.path().join("test/blocks/wool.json");
    std::fs::write(
        &file,
        r#"{"code":"wool-{variant}","solid":true,"textures":{"all":"rock"}}"#,
    )
    .unwrap();
    let error = Fixtures::error(dir.path());
    assert!(
        matches!(&error, ContentError::Invalid { file, path, .. }
        if file.ends_with("blocks/wool.json") && path == "code"),
        "{error}"
    );
}

/// Duplicate keys must fail before a map can silently discard the first value.
#[test]
fn variant_templates_reject_duplicate_fields() {
    let dir = Fixtures::crafting();
    let file = dir.path().join("test/blocks/wool.json");
    for (key, fields) in [
        ("solid", r#""solid":false,"textures":{"all":"rock"}"#),
        (
            "variants",
            r#""variants":["blue"],"textures":{"all":"rock"}"#,
        ),
        ("all", r#""textures":{"all":"missing","all":"rock"}"#),
    ] {
        // Raw text keeps duplicate keys intact until the public loader reads them.
        let block = format!(
            r#"{{"variants":["red"],"code":"wool-{{variant}}","solid":true,
            {fields}}}"#
        );
        std::fs::write(&file, block).unwrap();
        let error = Fixtures::error(dir.path());
        assert!(
            matches!(&error, ContentError::Json { file, source, .. }
            if file.ends_with("blocks/wool.json") && source.line() == 2
                && source.to_string().contains(&format!("duplicate field `{key}`"))),
            "{key}: {error}"
        );
    }
}

/// A broken template must point to the malformed value or trailing input.
#[test]
fn variant_json_errors_keep_source_positions() {
    let dir = Fixtures::crafting();
    let file = dir.path().join("test/blocks/wool.json");
    for (tail, expected) in [
        (r#""textures":{"all":"rock"}} !"#, "."),
        (r#""textures":{"all":}}"#, "textures.all"),
    ] {
        let block = format!(
            r#"{{"variants":["red"],"code":"wool-{{variant}}","solid":true,
{tail}"#
        );
        std::fs::write(&file, block).unwrap();
        let error = Fixtures::error(dir.path());
        assert!(
            matches!(&error, ContentError::Json { file, path, source }
            if file.ends_with("blocks/wool.json") && path == expected
                && source.is_syntax() && source.line() == 2 && source.column() > 0),
            "{tail}: {error}"
        );
    }
}

/// Identify the second expansion when only its texture is missing.
#[test]
fn variant_error_names_the_variant() {
    let dir = Fixtures::crafting();
    let pack = dir.path().join("test");
    std::fs::write(pack.join("textures/wool_red.png"), []).unwrap();
    std::fs::write(
        pack.join("blocks/wool.json"),
        r#"{"variants":["red","sky"],"code":"wool-{variant}","solid":true,
            "textures":{"all":"wool_{variant}"}}"#,
    )
    .unwrap();
    let error = Fixtures::error(dir.path());
    assert!(
        matches!(&error, ContentError::MissingTexture { .. })
            && error.to_string().contains("wool.json#sky"),
        "{error}"
    );
}

/// Let the shared item registry reject a collision with a plain block.
#[test]
fn variant_code_collision_is_rejected() {
    let dir = Fixtures::crafting();
    let blocks = dir.path().join("test/blocks");
    std::fs::write(
        blocks.join("plain.json"),
        r#"{"code":"wool-red","solid":true,"textures":{"all":"rock"}}"#,
    )
    .unwrap();
    std::fs::write(
        blocks.join("wool.json"),
        r#"{"variants":["red"],"code":"wool-{variant}","solid":true,
            "textures":{"all":"rock"}}"#,
    )
    .unwrap();
    let error = Fixtures::error(dir.path());
    assert!(
        matches!(&error, ContentError::Invalid { path, reason, .. }
            if path == "code" && reason.contains("test:wool-red")),
        "{error}"
    );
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
        std::sync::Arc::make_mut(&mut chunk.env_offsets).insert(
            LocalIndex(42),
            voxelith_core::EnvOffset {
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
            // Include every table and the timestamp to reach palette validation.
            0u8,
            0u8,
            0u8,
            0f64,
            0u8,
            // The inner blocks have a list of codes and a list of cells.
            0u8,
            0u8,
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
        // Keep the offset as the only malformed field in a complete chunk.
        0u8,
        0u8,
        0u8,
        0f64,
        0u8,
        0u8,
        0u8,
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

/// Keep a plant selectable without occluding neighbours or making a solid floor.
#[test]
fn plant_shape_parses_and_is_not_full() {
    let dir = Fixtures::plants();
    let reg = Fixtures::load(dir.path()).unwrap();
    let id = reg.id("test:plant").unwrap();
    let def = reg.def(id).unwrap();
    let bounds = ShapeBox {
        min: [2, 0, 2],
        max: [14, 10, 14],
    };
    let shape = BlockShape::Plant {
        bounds,
        floating: false,
    };
    assert_eq!(def.shape, shape);
    // Its cards need the foliage layer, whatever the block file says.
    assert_eq!(def.render, RenderLayer::Foliage);
    assert!(!def.shape.is_full());
    assert_eq!(def.shape.covered_faces(), 0);
    assert_eq!(def.shape.boxes(), &[bounds]);
    assert!(def.shape.collision_boxes().eq([&bounds]));
    assert_eq!(def.part_textures.as_ref(), &[None]);
    assert!(!def.supports());
    assert!(def.buriable());
    // Snow buries neither unattached decoration nor plants that a player gathers.
    let mut decoration = def.clone();
    decoration.support = None;
    assert!(!decoration.buriable());
    let mut bush = def.clone();
    bush.replaceable = false;
    assert!(!bush.buriable());
    let mut hits = Vec::new();
    reg.collision_boxes(id, BlockPos(ivec3(0, 64, 0)), &mut hits);
    assert!(hits.is_empty());
}

/// Both plant halves need the same bounded horizontal shift, even at negative coordinates.
#[test]
fn plant_offset_is_bounded_and_positional() {
    let plant = Fixtures::plant_shape(ShapeBox::FULL);
    let offset = |x, y, z| plant.offset(BlockPos(ivec3(x, y, z)));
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

/// Clip both extremes of the plant offset without moving the visible model.
#[test]
fn plant_selection_stays_inside_the_owning_cell() {
    let plant = Fixtures::plant_shape(ShapeBox {
        min: [2, 0, 2],
        max: [14, 10, 14],
    });
    // These coordinates select the two extreme shifts on both horizontal axes.
    for (cell, shift, start, end) in [
        (ivec3(7, 64, -8), -0.25, 0., 0.625),
        (ivec3(6, 64, -6), 0.25, 0.375, 1.),
    ] {
        let pos = BlockPos(cell);
        assert_eq!(plant.offset(pos), DVec3::new(shift, 0., shift));
        let origin = cell.as_dvec3();
        assert!(plant.selection_aabbs(pos).eq([Aabb {
            min: origin + DVec3::new(start, 0., start),
            max: origin + DVec3::new(end, 0.625, end),
        }]));
    }
}

/// A ray starting inside the overhang must still hit the owner's entry face.
#[test]
fn plant_selection_hits_at_the_cell_boundary() {
    use voxelith_core::{Ray, RayHit};

    let pos = BlockPos(ivec3(6, 64, -6));
    let plant = Fixtures::plant_shape(ShapeBox::FULL);
    let ray = Ray {
        origin: pos.0.as_dvec3() + DVec3::new(1.125, 0.5, 0.5),
        dir: DVec3::NEG_X,
        max_dist: 0.125,
    };
    let hit = ray.cast(|cell, out| {
        if cell == pos {
            out.extend(plant.selection_aabbs(cell));
        }
        cell
    });
    assert_eq!(
        hit,
        Some(RayHit {
            pos,
            face: Face::East
        })
    );
}

/// A narrow plant may only touch the cell boundary or fall entirely outside it.
#[test]
fn plant_selection_drops_empty_intersections() {
    let pos = BlockPos(ivec3(7, 64, -8));
    for width in [3, 4] {
        let plant = Fixtures::plant_shape(ShapeBox {
            min: [0; 3],
            max: [width, 16, 16],
        });
        assert_eq!(plant.selection_aabbs(pos).next(), None);
    }
}

/// Follow both IDs through negotiation, including a full-size selection box.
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
        assert_eq!(partial.is_attached(kept_id, stone.into(), None), is_lower);
    }
}

/// Resolve all three declarations, including references to later files.
#[test]
fn support_kinds_parse() {
    let reg = Fixtures::attachments();
    let id = |code| reg.id(code).unwrap();
    let support = |code| &reg.def(id(code)).unwrap().support;
    assert_eq!(support("test:andesite"), &None);
    assert_eq!(support("test:plant"), &Some(BlockSupport::Below));
    assert_eq!(support("test:vine"), &Some(BlockSupport::Above));
    assert_eq!(
        support("test:bush"),
        &Some(BlockSupport::BelowAny(Box::new([
            id("test:sand"),
            id("test:vine")
        ])))
    );
}

/// Negotiated lists must follow new IDs without admitting missing or unrelated blocks.
#[test]
fn support_lists_follow_registry_order() {
    let local = Fixtures::attachments();
    for include_sand in [true, false] {
        let mut codes =
            vec!["core:air".into(), "test:bush".into(), "test:soil".into()];
        if include_sand {
            codes.push("test:sand".into());
        }
        let reg = local.reordered(&codes).unwrap();
        let bush = reg.id("test:bush").unwrap();
        // Losing every allowed ID must leave a restricted, unsatisfied attachment.
        assert!(!reg.is_attached(
            bush,
            reg.id("test:soil").unwrap().into(),
            None
        ));
        if let Some(sand) = reg.id("test:sand") {
            assert!(reg.is_attached(bush, sand.into(), None));
        }
    }
}

/// Only fully qualified, registered blocks can appear in a nonempty support list.
#[test]
fn support_list_rejects_unknown_block() {
    let dir = Fixtures::crafting();
    let file = dir.path().join("test/blocks/bush.json");
    for (codes, key) in [
        (vec!["test:andesite", "test:missing"], "support.below[1]"),
        (vec!["andesite"], "support.below[0]"),
        (vec![], "support.below"),
    ] {
        let block = serde_json::json!({
            "code": "bush", "solid": false, "textures": {"all": "rock"},
            "support": {"below": codes}
        });
        std::fs::write(&file, block.to_string()).unwrap();
        let error = Fixtures::error(dir.path());
        assert!(
            matches!(&error, ContentError::Invalid { file: source, path, .. }
                if source.ends_with("blocks/bush.json") && path == key),
            "{error}"
        );
    }
}

/// Distinguish solid faces, exact block lists, hanging chains and paired plants.
#[test]
fn is_attached_by_kind() {
    let reg = Fixtures::attachments();
    let id = |code| reg.id(code).unwrap();
    let lower = id("test:plant-lower");
    let upper = id("test:plant-upper");
    let stone = id("test:andesite");
    let snow = id("test:snow");
    let plant = id("test:plant");
    let vine = id("test:vine");
    let bush = id("test:bush");
    let air = CellState::from(BlockId::AIR);
    assert!(reg.is_attached(stone, air, None));
    assert!(reg.is_attached(plant, stone.into(), None));
    assert!(!reg.is_attached(plant, air, Some(stone)));
    assert!(reg.is_attached(bush, id("test:sand").into(), None));
    assert!(reg.is_attached(bush, vine.into(), None));
    assert!(!reg.is_attached(bush, id("test:soil").into(), None));
    // A thin bottom slab can anchor a vine, but a top slab cannot.
    for anchor in [id("test:leaves"), snow, vine] {
        assert!(reg.is_attached(vine, air, Some(anchor)));
    }
    for anchor in [Some(id("test:shelf")), Some(BlockId::AIR), None] {
        assert!(!reg.is_attached(vine, stone.into(), anchor));
    }
    // Ordinary replacements must not preserve a formerly buried plant.
    assert_eq!(CellState::from(snow).inner, None);
    assert!(reg.is_attached(upper, lower.into(), None));
    assert!(!reg.is_attached(upper, stone.into(), None));
    assert!(!reg.is_attached(upper, snow.into(), None));
    let buried = CellState {
        block: snow,
        inner: Some(lower),
    };
    assert!(reg.is_attached(upper, buried, None));
    assert!(!reg.is_attached(
        upper,
        CellState {
            inner: Some(plant),
            ..buried
        },
        None
    ));
    assert!(!reg.is_attached(plant, buried, None));
}

/// Snow may only cover ground-attached plants that are not upper halves.
#[test]
fn buriable_follows_support() {
    let reg = Fixtures::attachments();
    for (code, expected) in [
        ("test:plant", true),
        ("test:bush", true),
        ("test:vine", false),
        ("test:plant-lower", true),
        ("test:plant-upper", false),
    ] {
        let def = reg.def(reg.id(code).unwrap()).unwrap();
        assert_eq!(def.buriable(), expected, "{code}");
    }
    // A cube can require ground without being a plant.
    let mut cube = reg.def(reg.id("test:andesite").unwrap()).unwrap().clone();
    cube.support = Some(BlockSupport::Below);
    assert!(!cube.buriable());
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
            "shape": {"plant": [2, 0, 2, 14, 16, 14]}, "models": ["leaf"]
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
fn upper_without_support_rejected() {
    let dir = Fixtures::plants();
    let file = dir.path().join("test/blocks/plant-upper.json");
    let mut block: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    // An absent attachment must be diagnosed at the declaring lower half.
    block.as_object_mut().unwrap().remove("support");
    std::fs::write(&file, block.to_string()).unwrap();
    let error = Fixtures::error(dir.path());
    assert!(
        matches!(&error, ContentError::Invalid { file, path, reason }
            if file.ends_with("blocks/plant-lower.json") && path == "upper"
                && reason.contains("test:plant-upper") && reason.contains("support")),
        "{error}"
    );
}

/// A plant has a selection box only and cannot declare a solid collision shape.
#[test]
fn solid_plant_rejected() {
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

/// Roll about Z first, then pitch about X, then turn about Y, all around the pivot.
#[test]
fn card_corners_follow_roll_pitch_yaw() {
    let dir = Fixtures::plants();
    let corners = |change: &dyn Fn(&mut serde_json::Value)| {
        let mut model = Fixtures::card();
        change(&mut model["cards"][0]);
        let file = dir.path().join("test/models/leaf.json");
        std::fs::write(file, model.to_string()).unwrap();
        let blocks = Fixtures::load(dir.path()).unwrap();
        let plant = blocks.def(blocks.id("test:plant").unwrap()).unwrap();
        let [model] = &plant.models[..] else {
            panic!("one model expected");
        };
        let [card] = &model.0[..] else {
            panic!("one card expected");
        };
        assert!(card.texture.ends_with("textures/leaf.png"));
        (card.corners.map(|corner| corner.to_array()), card.uv)
    };
    let near = |actual: [[f32; 3]; 4], expected: [[f32; 3]; 4]| {
        for (a, b) in actual.as_flattened().iter().zip(expected.as_flattened())
        {
            assert!((a - b).abs() < 1e-5, "{actual:?} != {expected:?}");
        }
    };
    // The upright card shows its front to the south.
    let (upright, uv) = corners(&|card| card["uv"] = [1, 2, 3, 8].into());
    let (left, right) = (0.25, 0.75);
    near(
        upright,
        [
            [left, 0., 0.5],
            [right, 0., 0.5],
            [right, 1., 0.5],
            [left, 1., 0.5],
        ],
    );
    assert_eq!(uv, [0.25, 0.25, 0.75, 1.]);
    // A pitch leans the upper edge towards the viewer. The yaw then turns that
    // lean to the east.
    near(
        corners(&|card| card["rotate"] = [90, 90, 0].into()).0,
        [
            [0.5, 0., right],
            [0.5, 0., left],
            [1.5, 0., left],
            [1.5, 0., right],
        ],
    );
    // A roll keeps the card in its plane and lays its upper edge to the west.
    near(
        corners(&|card| card["rotate"] = [0, 0, 90].into()).0,
        [
            [0.5, -0.25, 0.5],
            [0.5, 0.25, 0.5],
            [-0.5, 0.25, 0.5],
            [-0.5, -0.25, 0.5],
        ],
    );
    // Level cards face up, and cards along Z face east.
    near(
        corners(&|card| {
            card["from"] = [0, 4, 0].into();
            card["to"] = [16, 4, 16].into();
        })
        .0,
        [
            [0., 0.25, 1.],
            [1., 0.25, 1.],
            [1., 0.25, 0.],
            [0., 0.25, 0.],
        ],
    );
    near(
        corners(&|card| {
            card["from"] = [8, 0, 0].into();
            card["to"] = [8, 16, 16].into();
        })
        .0,
        [[0.5, 0., 1.], [0.5, 0., 0.], [0.5, 1., 0.], [0.5, 1., 1.]],
    );
}

/// A broken model must name its file and field instead of showing nothing.
#[test]
fn model_errors_name_their_field() {
    use serde_json::json;
    let dir = Fixtures::plants();
    let file = dir.path().join("test/models/leaf.json");
    for (field, value, expected) in [
        ("texture", json!("blue"), "cards[0].texture"),
        ("from", json!([-17, 0, 8]), "cards[0].from"),
        ("to", json!([12, 49, 8]), "cards[0].to"),
        // A box, a line and a reversed card are no cards.
        ("to", json!([12, 16, 9]), "cards[0].to"),
        ("to", json!([4, 16, 8]), "cards[0].to"),
        ("to", json!([2, 16, 8]), "cards[0].to"),
        ("uv", json!([0, 0, 5, 8]), "cards[0].uv"),
        ("uv", json!([2, 0, 2, 8]), "cards[0].uv"),
        ("shade", json!([0.5, 1.5]), "cards[0].shade"),
        ("spin", json!(1), "cards[0]"),
    ] {
        let mut model = Fixtures::card();
        model["cards"][0][field] = value;
        std::fs::write(&file, model.to_string()).unwrap();
        let error = Fixtures::error(dir.path()).to_string();
        assert!(
            error.contains("models/leaf.json") && error.contains(expected),
            "{error}"
        );
    }
    let card = Fixtures::card()["cards"][0].clone();
    // A distant pivot throws the turned card out of sight.
    let mut thrown = card.clone();
    thrown["pivot"] = json!([400, 0, 8]);
    thrown["rotate"] = json!([0, 90, 0]);
    for (field, value, expected) in [
        ("cards", json!([thrown]), "cards[0].rotate"),
        ("textures", json!({"green": "missing"}), "textures.green"),
        ("textures", json!({"green": "rock"}), "textures.green"),
        ("cards", json!([]), "cards"),
        ("cards", json!(vec![card; 33]), "cards"),
    ] {
        let mut model = Fixtures::card();
        model[field] = value;
        std::fs::write(&file, model.to_string()).unwrap();
        let error = Fixtures::error(dir.path()).to_string();
        assert!(
            error.contains("models/leaf.json") && error.contains(expected),
            "{error}"
        );
    }
}

/// Only the upper half of a tall plant shows nothing, because its lower half shows both.
#[test]
fn plant_needs_models_unless_upper() {
    let dir = Fixtures::plants();
    let blocks = dir.path().join("test/blocks");
    for (name, models, key) in [
        ("plant", serde_json::json!([]), "models"),
        ("plant", serde_json::json!(["leaf", "missing"]), "models[1]"),
        ("plant", serde_json::json!(["../leaf"]), "models[0]"),
        // The lower half reports the pair.
        ("plant-upper", serde_json::json!(["leaf"]), "upper"),
    ] {
        let file = blocks.join(format!("{name}.json"));
        let original = std::fs::read_to_string(&file).unwrap();
        let mut block: serde_json::Value =
            serde_json::from_str(&original).unwrap();
        block["models"] = models;
        std::fs::write(&file, block.to_string()).unwrap();
        let error = Fixtures::error(dir.path());
        std::fs::write(&file, original).unwrap();
        assert!(
            matches!(&error, ContentError::Invalid { path, .. } if path == key),
            "{error}"
        );
    }
    // Faces of its own would stay invisible.
    let file = blocks.join("plant.json");
    let mut block: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    block["textures"] = serde_json::json!({"all": "rock"});
    std::fs::write(&file, block.to_string()).unwrap();
    let error = Fixtures::error(dir.path());
    assert!(
        matches!(&error, ContentError::Invalid { path, .. } if path == "textures"),
        "{error}"
    );
}

/// Every shipped model and flora texture must appear in the game.
#[test]
fn bundled_models_and_flora_textures_are_all_used() {
    let root = Path::new(BlockRegistry::BUNDLED_CONTENT)
        .canonicalize()
        .unwrap()
        .join("base");
    let files = |directory: &str| -> std::collections::BTreeSet<_> {
        std::fs::read_dir(root.join(directory))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect()
    };
    let blocks = Fixtures::base();
    let models: Vec<_> = blocks
        .iter()
        .flat_map(|(_, def)| def.models.iter().chain(def.tips.iter()))
        .collect();
    let mut textures: std::collections::BTreeSet<_> = models
        .iter()
        .flat_map(|model| &model.0)
        .map(|card| card.texture.clone())
        .collect();
    // Each file belongs to exactly one block.
    assert_eq!(models.len(), files("models").len());
    textures.extend(
        blocks
            .iter()
            .filter(|(_, def)| def.code.starts_with("base:leaves-"))
            .map(|(_, def)| def.textures[0].path().to_owned()),
    );
    let shipped: std::collections::BTreeSet<_> =
        ["textures/leaves", "textures/plant"]
            .into_iter()
            .flat_map(files)
            .collect();
    assert_eq!(textures, shipped);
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
            // An upper half has no models, so only the pairing can fail.
            let half = blocks.join(format!("{target}.json"));
            let original = std::fs::read_to_string(&half).unwrap();
            let bare = original.replace(r#"["leaf"]"#, "[]");
            std::fs::write(&half, bare).unwrap();
            let error = Fixtures::error(dir.path());
            std::fs::write(&half, original).unwrap();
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
        // Biome grounds rotate like sand and soil without a tinted grass fringe.
        let rotates = grass
            || matches!(
                def.code.as_str(),
                "base:soil-medium"
                    | "base:soil-high"
                    | "base:sand"
                    | "base:soil-tundra"
                    | "base:podzol"
                    | "base:sand-red"
                    | "base:mud"
                    | "base:peat"
                    | "base:sand-coral"
            )
            || def.code.starts_with("base:reef-rock-");
        assert_eq!(def.random_rotation, rotates, "{}", def.code);
        // Unlike grass fringes, glass frames wrap every face and keep their own colour.
        let glass =
            def.code == "base:glass" || def.code.starts_with("base:glass-");
        assert_eq!(def.overlay.is_some(), grass || glass, "{}", def.code);
        if let Some(overlay) = &def.overlay {
            assert!(overlay.texture.is_file());
            assert_eq!(overlay.tint, grass, "{}", def.code);
            if glass {
                assert_eq!(overlay.faces, [true; 6], "{}", def.code);
            } else {
                assert_eq!(
                    overlay.faces,
                    [false, false, true, true, true, true]
                );
                assert!(
                    overlay.texture.ends_with("block/grass_side_overlay.png")
                );
            }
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

/// Decorative boxes remain visible without filling gaps or supporting plants.
#[test]
fn decorative_boxes_do_not_contribute_to_coverage() {
    let dir = Fixtures::crafting();
    let file = dir.path().join("test/blocks/rock.json");
    let down = 1 << Face::Down as u8;
    for (height, decoration_y, covered, full) in [
        (8, 15, down, false),
        (8, 8, down, false),
        (16, 15, 0b11_1111, true),
    ] {
        let block = serde_json::json!({
            "code": "rock", "solid": true, "textures": {"all": "rock"},
            "shape": {"boxes": [
                [0, 0, 0, 16, height, 16],
                {"box": [0, decoration_y, 0, 16, 16, 16], "no_collision": true}
            ]}
        });
        std::fs::write(&file, block.to_string()).unwrap();
        let blocks = Fixtures::load(dir.path()).unwrap();
        let rock = blocks.def(blocks.id("test:rock").unwrap()).unwrap();
        assert!(matches!(rock.shape, BlockShape::Boxes(_)));
        assert_eq!(rock.shape.boxes().len(), 2);
        assert_eq!(rock.shape.covered_faces(), covered);
        assert_eq!(rock.shape.is_full(), full);
        assert_eq!(rock.supports(), full);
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
        (-10., linear([0x3f, 0x62, 0x6a])),
        (40., linear([0x4f, 0xae, 0x9a])),
        (
            17.,
            (linear([0x3c, 0x7a, 0x74]) + linear([0x42, 0x92, 0x84])) * 0.5,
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
    // Out at sea the second list takes over, and half way both have their share.
    let [lake, coast, ocean] = [0., 0.5, 1.].map(|sea| {
        let sample = TintSample::builder()
            .mean_temperature(-10.)
            .rainfall(0.)
            .sea(sea)
            .build();
        glam::Vec3::from(map.sample_with(sample))
    });
    assert!(lake.abs_diff_eq(linear([0x3f, 0x62, 0x6a]), 1e-6));
    assert!(ocean.abs_diff_eq(linear([0x35, 0x56, 0x6e]), 1e-6));
    assert!(coast.abs_diff_eq((lake + ocean) * 0.5, 1e-6));
}

/// Reject incomplete or unordered interpolation intervals at the source file.
#[test]
fn temperature_stops_validation() {
    let dir = Fixtures::pack();
    let maps = dir.path().join("test/colormaps");
    std::fs::create_dir(&maps).unwrap();
    let load = |json: serde_json::Value| {
        std::fs::write(maps.join("bad.json"), json.to_string()).unwrap();
        Content::load(dir.path()).map_err(|error| error.to_string())
    };
    let good = [(5, "#112233"), (12, "#112233")];
    for temps in [vec![12, 5], vec![12, 12], vec![12], vec![]] {
        let stops: Vec<_> = temps.iter().map(|t| (t, "#112233")).collect();
        for (field, json) in [
            (
                "temperature_stops",
                serde_json::json!({"temperature_stops": stops}),
            ),
            (
                "sea_stops",
                serde_json::json!({
                    "temperature_stops": good, "sea_stops": stops
                }),
            ),
        ] {
            let error = load(json).unwrap_err();
            assert!(
                error.contains("bad.json") && error.contains(field),
                "{error}"
            );
        }
    }
    let error = load(serde_json::json!({"sea_stops": good})).unwrap_err();
    assert!(error.contains("sea_stops"), "{error}");
    let both = serde_json::json!({
        "temperature_stops": good, "sea_stops": good
    });
    load(both).unwrap();
}

/// Only a fluid names a haze, and only one that exists.
#[test]
fn fog_belongs_to_fluids() {
    let base = Fixtures::base();
    let [fresh, salt, sand] =
        ["base:water-fresh", "base:water-salt", "base:sand"]
            .map(|code| base.def(base.id(code).unwrap()).unwrap().fog);
    assert!(fresh.is_some() && fresh == salt && sand.is_none());
    let dir = Fixtures::crafting();
    let file = dir.path().join("test/blocks/rock.json");
    for (fluid, name, reason) in [
        (false, "base:water-fog", "only a fluid"),
        (true, "missing", "unknown colormap test:missing"),
    ] {
        let block = serde_json::json!({
            "code": "rock", "solid": false, "fluid": fluid, "fog": name,
            "textures": {"all": "rock"}
        });
        std::fs::write(&file, block.to_string()).unwrap();
        let error = Content::load(dir.path()).unwrap_err().to_string();
        assert!(
            error.contains("rock.json")
                && error.contains("fog")
                && error.contains(reason),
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
    for (name, height) in [("a", 32), ("b", 64)] {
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
    let content = Fixtures::bundled();
    let items = &content.items;
    assert_eq!(items.def(ItemId(3)).unwrap().block, Some(BlockId(3)));
    assert!(items.def(ItemId(0)).is_none());
    assert!(items.id("core:air").is_none());
    // Cactus and the pedestal also lack an item despite being solid.
    let no_item =
        3 + 8 + Fixtures::VEGETATION.len() + Fixtures::BIOME_PLANTS.len();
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

/// The same grounded, disjoint parts must fit in a cell for picking, icons and drops.
#[test]
fn small_ground_models_fit_without_overlap() {
    let blocks = Fixtures::bundled().blocks;
    for (code, count) in [
        ("base:loose-sticks", 7),
        ("base:loose-stones", 8),
        ("base:mushroom-bolete", 8),
    ] {
        let block = blocks.def(blocks.id(code).unwrap()).unwrap();
        assert!(!block.no_item && block.item_texture.is_none(), "{code}");
        let parts = block.shape.boxes();
        assert_eq!(parts.len(), count, "{code}");
        assert!(parts.iter().any(|part| part.flush(Face::Down)), "{code}");
        for (i, part) in parts.iter().enumerate() {
            // Inspect the original bounds before selection clips them to the cell.
            assert!(
                (0..3).all(|axis| part.min[axis] < part.max[axis]
                    && part.max[axis] <= 16),
                "{code}: {part:?}"
            );
            for other in &parts[..i] {
                // Touching faces are intentional at twig crossings and cap steps.
                assert!(
                    (0..3).any(|axis| part.max[axis] <= other.min[axis]
                        || other.max[axis] <= part.min[axis]),
                    "{code}: {part:?} overlaps {other:?}"
                );
            }
        }
    }
}

/// Distinguish omitted drops from explicit empty tables and named yields.
#[test]
fn block_mining_fields_and_defaults() {
    let content = Fixtures::bundled();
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
    let items = Fixtures::bundled().items;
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

/// Block items and standalone items share tags even when their runtime IDs change.
#[test]
fn tag_ingredient_matches_any_tagged_item() {
    use voxelith_core::{GameMode, Inventory, ItemContext, ItemStack};

    let dir = Fixtures::crafting();
    let pack = dir.path().join("test");
    for (file, body) in [
        (
            "blocks/rock.json",
            r#"{"code":"andesite","solid":true,"textures":{"all":"rock"},"tags":["stone","hard"]}"#,
        ),
        (
            "blocks/sand.json",
            r#"{"code":"sand","solid":true,"textures":{"all":"rock"},"tags":["loose"]}"#,
        ),
        (
            "items/pebble.json",
            r#"{"code":"pebble","texture":"rock","tags":["stone"]}"#,
        ),
        (
            "recipes/single.json",
            r#"{"ingredients":[{"tag":"stone"}],"output":{"item":"axe","count":1}}"#,
        ),
        (
            "recipes/loose.json",
            r#"{"ingredients":[{"tag":"loose"}],"output":{"item":"pebble","count":1}}"#,
        ),
        (
            "recipes/pair.json",
            r#"{"ingredients":[{"tag":"stone"},{"tag":"hard"}],"output":{"item":"andesite","count":1}}"#,
        ),
    ] {
        std::fs::write(pack.join(file), body).unwrap();
    }
    let local = Content::load(dir.path()).unwrap();
    // Move both the shared block prefix and the standalone item suffix.
    let blocks = ["core:air", "test:sand", "test:andesite"].map(String::from);
    let items = ["test:sand", "test:andesite", "test:pebble", "test:axe"]
        .map(String::from);
    let remote = local.reordered(&blocks, &items).unwrap();
    let stone = local.items.tag("stone").expect("shared tag");
    for content in [&local, &remote] {
        assert_eq!(content.items.tag("stone"), Some(stone));
        assert_eq!(content.items.tag("missing"), None);
        let ctx = ItemContext {
            content,
            mode: GameMode::Survival,
        };
        let stack = |code| {
            ItemStack::fresh(content.items.id(code).unwrap(), 1, content)
        };
        let rock = stack("test:andesite");
        let sand = stack("test:sand");
        let pebble = stack("test:pebble");
        let axe = stack("test:axe");
        let mut inv = Inventory::default();
        for (input, expected) in
            [(rock, axe), (pebble, axe), (sand, pebble), (axe, None)]
        {
            inv.craft[0] = input;
            assert_eq!(inv.craft_output(&ctx), expected);
        }
        // The first stack matches both tags. Only the pebble can be spared for "stone".
        inv.craft[0] = rock;
        inv.craft[8] = pebble;
        assert_eq!(inv.craft_output(&ctx), rock);
        inv.craft[0] = pebble;
        assert_eq!(inv.craft_output(&ctx), None);
    }
}

/// Preserve the first material slot when a second axe can pay the tool cost.
#[test]
fn shapeless_material_and_tool_costs_are_stable() {
    use voxelith_core::{
        ClickButton, ContainerMenu, GameMode, Inventory, InventoryAction,
        ItemContext, ItemStack, SlotRef,
    };

    let dir = Fixtures::crafting();
    let pack = dir.path().join("test");
    std::fs::write(
        pack.join("items/axe.json"),
        r#"{"code":"axe","texture":"rock","tags":["sharp"],
            "tool":{"kind":"axe","tier":2,"speed":3,"durability":5}}"#,
    )
    .unwrap();
    for inputs in [
        r#"["axe",{"tool":"axe"}]"#,
        r#"[{"tag":"sharp"},{"tool":"axe"}]"#,
        r#"[{"tool":"axe"},{"tag":"sharp"}]"#,
    ] {
        std::fs::write(
            pack.join("recipes/cut.json"),
            format!(r#"{{"ingredients":{inputs},"output":{{"item":"andesite","count":1}}}}"#),
        ).unwrap();
        let content = Content::load(dir.path()).unwrap();
        let ctx = ItemContext {
            content: &content,
            mode: GameMode::Survival,
        };
        let axe = content.items.id("test:axe").unwrap();
        let mut inv = Inventory::default();
        inv.craft[0] = ItemStack::fresh(axe, 1, &content);
        inv.craft[8] = ItemStack::fresh(axe, 1, &content);
        // The crafting grid is available only on the player's own screen.
        ContainerMenu {
            inventory: &mut inv,
            chest: None,
            ctx: &ctx,
        }
        .apply(&InventoryAction::Click {
            slot: SlotRef::CraftOutput,
            button: ClickButton::Left,
            shift: false,
        })
        .unwrap();
        assert_eq!(inv.craft[0], None, "{inputs}");
        assert_eq!(inv.craft[8].unwrap().durability, Some(4), "{inputs}");
    }
}

/// Pin the source and nested tag field for both recipe syntaxes.
#[test]
fn unknown_tag_rejected() {
    let dir = Fixtures::crafting();
    // The loader canonicalizes the pack root, including any temporary directory aliases.
    let root = dir.path().canonicalize().unwrap();
    let recipe = root.join("test/recipes/missing.json");
    for (body, key) in [
        (
            r#""ingredients":["andesite",{"tag":"missing"}]"#,
            "ingredients[1].tag",
        ),
        (
            r#""shape":["P"],"keys":{"P":{"tag":"missing"}}"#,
            "keys.P.tag",
        ),
    ] {
        std::fs::write(
            &recipe,
            format!(r#"{{{body},"output":{{"item":"andesite","count":1}}}}"#),
        )
        .unwrap();
        let error = Content::load(dir.path()).unwrap_err();
        assert!(
            matches!(&error, ContentError::Invalid {file, path, reason}
                if file == &recipe && path == key && reason.contains("missing")),
            "{error}"
        );
    }
}

/// Reject intersecting tag, item and tool inputs, including non-greedy pairings.
#[test]
fn overlapping_tag_recipes_rejected() {
    let dir = Fixtures::crafting();
    let pack = dir.path().join("test");
    std::fs::write(
        pack.join("items/axe.json"),
        r#"{"code":"axe","texture":"rock","tags":["hard","sharp"],
            "tool":{"kind":"axe","tier":2,"speed":3,"durability":5}}"#,
    )
    .unwrap();
    std::fs::write(
        pack.join("items/pebble.json"),
        r#"{"code":"pebble","texture":"rock","tags":["hard","stone"]}"#,
    )
    .unwrap();
    for (first, second) in [
        (r#""axe""#, r#"{"tag":"sharp"}"#),
        (r#"{"tag":"sharp"}"#, r#"{"tool":"axe"}"#),
        (r#"{"tag":"hard"}"#, r#"{"tag":"stone"}"#),
        (r#""axe","pebble""#, r#"{"tag":"hard"},{"tag":"sharp"}"#),
    ] {
        for (name, inputs) in [("first", first), ("second", second)] {
            std::fs::write(
                pack.join(format!("recipes/{name}.json")),
                format!(r#"{{"ingredients":[{inputs}],"output":{{"item":"andesite","count":1}}}}"#),
            ).unwrap();
        }
        let error = Content::load(dir.path()).unwrap_err();
        assert!(
            matches!(&error, ContentError::Invalid {file, reason, ..}
                if file.ends_with("second.json") && reason.contains("first.json")),
            "{error}"
        );
    }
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
        // Tag objects must be as strict as the original tool objects.
        (r#""ingredients":[{"tag":23}]"#, "ingredients[0].tag"),
        (
            r#""ingredients":[{"tool":"axe","tag":"stone"}]"#,
            "ingredients[0]",
        ),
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
    let content = Fixtures::bundled();
    let id = |name: &str| content.items.id(&format!("base:{name}")).unwrap();
    let recipes = content.recipes.all();
    // The same tag must be used in every cell that accepts mixed planks.
    let planks = content.items.tag("planks").expect("plank tag");
    // The eleven shaped recipes are joined by one recipe per wood species.
    assert_eq!(recipes.len(), 19);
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
                'P' => Some(Ingredient::Tag(planks)),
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
}

/// Every log and an axe must yield four tagged planks of the same species.
#[test]
fn every_log_has_planks_recipe() {
    let content = Fixtures::bundled();
    let recipes = content.recipes.all();
    let planks = content.items.tag("planks").unwrap();
    // Discover every log in the pack, including species added after this test.
    for (log, item) in content.items.iter() {
        let Some(wood) = item.code.strip_prefix("base:log-") else {
            continue;
        };
        // Oak keeps its original output code for saved stacks.
        let code = if wood == "oak" {
            "base:planks".to_owned()
        } else {
            format!("base:planks-{wood}")
        };
        let output = content
            .items
            .id(&code)
            .unwrap_or_else(|| panic!("missing {code}"));
        assert!(
            content.items.def(output).unwrap().tags.contains(&planks),
            "{code}"
        );
        let shape = RecipeShape::Shapeless(vec![
            Ingredient::Item(log),
            Ingredient::Tool(ToolKind::Axe),
        ]);
        assert!(
            recipes.iter().any(|r| r.output == (output, 4)
                && !r.temporary
                && r.shape == shape),
            "missing axe recipe for {wood}"
        );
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

/// Accept the same box, per-part strip and face syntax in both kinds of file.
#[test]
fn item_model_uses_block_shape_and_texture_rules() {
    let dir = Fixtures::crafting();
    let pack = dir.path().join("test");
    image::RgbaImage::new(16, 32)
        .save(pack.join("textures/strip.png"))
        .unwrap();
    std::fs::write(
        pack.join("items/axe.json"),
        r#"{"code":"axe","texture":"rock","grip":"handle",
            "model":{"boxes":[[7,0,7,8,9,9],
                {"box":[6,9,7,9,12,9],"texture":{"strip":"strip"}}]},
            "textures":{"all":"rock","up":{"strip":"strip"}}}"#,
    )
    .unwrap();
    std::fs::write(
        pack.join("blocks/rock.json"),
        r#"{"code":"rock","solid":true,"grip":"palm",
            "shape":{"boxes":[[7,0,7,8,9,9],
                {"box":[6,9,7,9,12,9],"texture":{"strip":"strip"}}]},
            "textures":{"all":"rock","up":{"strip":"strip"}}}"#,
    )
    .unwrap();
    let content = Content::load(dir.path()).expect("shared model schema");
    let block = content
        .blocks
        .def(content.blocks.id("test:rock").unwrap())
        .unwrap();
    let axe = content
        .items
        .def(content.items.id("test:axe").unwrap())
        .unwrap();
    let model = axe.model.as_ref().unwrap();
    assert_eq!(model.shape, block.shape);
    assert_eq!(model.textures, block.textures);
    assert_eq!(model.part_textures, block.part_textures);
    assert_eq!(model.textures[Face::Up as usize].frames(), 2);
    assert_eq!(model.part_textures[1].as_ref().unwrap().frames(), 2);
    assert_eq!(axe.grip, ItemGrip::Handle);
    assert_eq!(block.grip, ItemGrip::Palm);
}

/// The shipped art covers every standalone item, including food and the bow drill.
#[test]
fn bundled_item_models_and_grips() {
    let content = Fixtures::bundled();
    let mut standalone = 0;
    for (_, item) in content.items.iter() {
        if item.block.is_none() {
            standalone += 1;
            let model = item.model.as_ref().expect(&item.code);
            assert!(!model.shape.boxes().is_empty(), "{}", item.code);
            assert_eq!(model.shape.boxes().len(), model.part_textures.len());
        }
        let expected = match item.code.as_str() {
            "base:stone-axe" | "base:stone-knife" | "base:stone-shovel"
            | "base:stone-pickaxe" | "base:stick" | "base:torch"
            | "base:torch-out" => ItemGrip::Handle,
            _ => ItemGrip::Palm,
        };
        assert_eq!(item.grip, expected, "{}", item.code);
    }
    assert_eq!(standalone, 11);
}

/// Empty shapes remain valid for blocks but cannot hide a declared item model.
#[test]
fn empty_boxes_are_only_valid_for_block_shapes() {
    let dir = Fixtures::crafting();
    let pack = dir.path().join("test");
    std::fs::write(
        pack.join("blocks/rock.json"),
        r#"{"code":"rock","solid":false,"shape":{"boxes":[]},"textures":{"all":"rock"}}"#,
    ).unwrap();
    let content = Content::load(dir.path()).expect("empty block shape");
    let rock = content.blocks.id("test:rock").unwrap();
    assert!(content.blocks.def(rock).unwrap().shape.boxes().is_empty());
    std::fs::write(
        pack.join("items/axe.json"),
        r#"{"code":"axe","texture":"rock","model":{"boxes":[]},"textures":{"all":"rock"}}"#,
    ).unwrap();
    let error = Fixtures::error(dir.path()).to_string();
    assert!(
        error.contains("items/axe.json") && error.contains("model.boxes"),
        "{error}"
    );
}

/// Report the definition and actual field for malformed geometry, artwork and grips.
#[test]
fn item_model_errors_name_the_file_and_field() {
    use serde_json::json;
    let dir = Fixtures::crafting();
    let pack = dir.path().join("test");
    for (fields, key) in [
        (json!({"model":"cube"}), "textures"),
        (json!({"textures":{"all":"rock"}}), "model"),
        (
            json!({"model":{"boxes":[[7,0,7,8,17,9]]},"textures":{"all":"rock"}}),
            "model.boxes[0]",
        ),
        (
            json!({"model":{"plant":[0,0,0,1,8,1]},"textures":{"all":"rock"}}),
            "model.plant",
        ),
        (
            json!({"model":{"boxes":vec![[0,0,0,1,1,1]; 9]},"textures":{"all":"rock"}}),
            "model.boxes",
        ),
        (
            json!({"model":"cube","textures":{"all":"missing"}}),
            "textures.all",
        ),
        (json!({"model":"cube","textures":{"up":"rock"}}), "textures"),
        (
            json!({"model":{"boxes":[{"box":[7,0,7,8,9,9],"texture":"bad"}]},
            "textures":{"all":"rock"}}),
            "model.boxes[0].texture",
        ),
        (json!({"grip":"sideways"}), "grip"),
    ] {
        let mut item = json!({"code":"axe","texture":"rock"});
        item.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        std::fs::write(pack.join("items/axe.json"), item.to_string()).unwrap();
        let error = Fixtures::error(dir.path()).to_string();
        assert!(
            error.contains("items/axe.json") && error.contains(key),
            "{error}"
        );
    }
    std::fs::write(
        pack.join("blocks/rock.json"),
        r#"{"code":"rock","solid":true,"grip":"tool","textures":{"all":"rock"}}"#,
    )
    .unwrap();
    let error = Fixtures::error(dir.path()).to_string();
    assert!(
        error.contains("blocks/rock.json") && error.contains("grip"),
        "{error}"
    );
}

/// An icon override must preserve the placed block ID and its inventory sprite.
#[test]
fn fire_item_textures_override_block_faces() {
    let content = Fixtures::bundled();
    for (code, path, uses_model) in [
        ("base:torch", "item/torch.png", false),
        ("base:torch-out", "item/torch_out.png", false),
        ("base:fire-pit", "item/fire_pit.png", false),
        ("base:planks", "block/planks.png", true),
    ] {
        let item = content.items.def(content.items.id(code).unwrap()).unwrap();
        assert_eq!(item.block, content.blocks.id(code));
        assert_eq!(
            item.icon_block(&content.blocks).is_some(),
            uses_model,
            "{code}"
        );
        assert!(item.texture.ends_with(path), "{code}");
    }
}

/// Pin the full set of supported blocks, fuels, light sources and fire products.
#[test]
fn fire_content_loads() {
    let content = Fixtures::bundled();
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
        // Biome plants and the life of the reefs have tests for their own supports.
        if block.water != WaterUse::Needs
            && !Fixtures::BIOME_PLANTS
                .iter()
                .any(|&(plant, _)| plant == code)
        {
            let rooted = Fixtures::VEGETATION.contains(&code)
                || code.starts_with("base:seashell-")
                || matches!(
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
                );
            assert_eq!(
                block.support,
                rooted.then_some(BlockSupport::Below),
                "{code}"
            );
        }
        assert_eq!(
            block.light_emission,
            match code {
                "base:torch" => 14,
                "base:fire-pit-lit" => 15,
                _ => 0,
            }
        );
        let fuel = match code {
            // Each plank species retains the oak burn time.
            "base:planks" => Some(1.),
            code if code.starts_with("base:planks-") => Some(1.),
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
    for (width, height) in [(3, 6), (1, 256), (1, 96), (1, 128)] {
        image::RgbaImage::new(width, height)
            .save(pack.join("textures/rock.png"))
            .unwrap();
        let result = Content::load(dir.path());
        if height == 128 {
            let blocks = result.unwrap().blocks;
            assert_eq!(
                blocks
                    .def(blocks.id("test:rock").unwrap())
                    .unwrap()
                    .textures[0]
                    .frames(),
                128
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
