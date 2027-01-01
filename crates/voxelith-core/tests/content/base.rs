//! The blocks of the shipped pack.
use std::{collections::HashSet, path::Path};

use voxelith_core::{
    BlockDef, BlockId, BlockRegistry, BlockShape, BlockSupport, BlockTint,
    Content, DropEntry, Face, ItemId, Partner, RenderLayer, ShapeBox,
    TextureRef, ToolKind, Translations, WaterUse,
};

use super::Fixtures;

impl Fixtures {
    /// Name the lower half that carries this block.
    fn below(def: &BlockDef) -> Option<BlockId> {
        let half = def.partner().filter(|half| half.side == Face::Down)?;
        Some(half.block)
    }

    /// The pack owns each plant's selection bounds, so only list the codes here.
    pub(super) const VEGETATION: [&'static str; 15] = [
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

    /// Few biome plants have items. Green ones share the climate colours of a block.
    pub(super) const BIOME_PLANTS: [(&'static str, Option<&'static str>); 34] = [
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
        ("base:reed-cut", Self::GRASS),
        ("base:cattail-lower", Self::GRASS),
        ("base:cattail-upper", None),
        ("base:cattail-cut", Self::GRASS),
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

    /// Check selection geometry, attachment and color for both plant collections.
    fn check_plant(reg: &BlockRegistry, code: &str, tinted: Option<&str>) {
        let id = |name: &str| reg.id(name).expect(name);
        let plant = reg.def(id(code)).expect("registered plant");
        // Only a tool cuts something useful out of a plant that no pot can hold, and
        // only a stub can have a root to dig for.
        let cut = plant.regrows().is_some()
            || plant.mining.drops.iter().all(|drop| drop.tool.is_some());
        assert_eq!(plant.no_item && cut, !plant.is_potted(), "{code}");
        let tint = tinted.map(|other| BlockTint {
            colormap: reg
                .def(id(other))
                .expect("registered reference")
                .art
                .tint
                .expect("reference tint")
                .colormap,
            faces: [true; 6],
        });
        assert_eq!(plant.art.tint, tint, "{code}");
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
                beds.extend(
                    (plant
                        .plant
                        .as_ref()
                        .is_some_and(|it| !it.tips.is_empty()))
                    .then(|| id(code)),
                );
                BlockSupport::BelowAny(beds.into())
            },
            "base:willow-strand" => BlockSupport::Above,
            "base:vine" => BlockSupport::Above,
            _ => Self::below(plant).map_or(BlockSupport::Below, |lower| {
                BlockSupport::BelowAny(Box::new([lower]))
            }),
        };
        assert_eq!(plant.support, Some(support), "{code}");
        let (water, tips) = match code {
            "base:hornwort" | "base:milfoil" | "base:pondweed"
            | "base:giant-kelp" | "base:sargassum" => (WaterUse::Needs, 3),
            "base:stonewort" | "base:tape-grass" | "base:eelgrass"
            | "base:turtle-grass" => (WaterUse::Needs, 0),
            _ if Self::SEAWEED.contains(&code) => (WaterUse::Needs, 0),
            "base:reed-lower" | "base:cattail-lower" | "base:papyrus-lower"
            | "base:reed-cut" | "base:cattail-cut" => (WaterUse::Holds, 0),
            _ => (WaterUse::Displaces, 0),
        };
        assert_eq!(
            (
                plant.water,
                plant.plant.as_ref().map_or(0, |it| it.tips.len())
            ),
            (water, tips),
            "{code}"
        );

        // The cactus must collide even though a pack can disable individual boxes.
        if code == "base:cactus" {
            assert!(plant.solid && !plant.replaceable);
            assert_eq!(plant.mining.hardness, 0.4);
            let shape = ShapeBox::try_from([1, 0, 1, 15, 16, 15])
                .expect("cactus bounds");
            assert_eq!(plant.shape.boxes(), [shape]);
            assert!(plant.shape.collision_boxes().copied().eq([shape]));
            assert!(!plant.art.models.is_empty());
            return;
        }
        assert!(!plant.solid && plant.replaceable, "{code}");
        // Digging out a root takes a moment.
        let hardness = if code == "base:cattail-cut" { 0.8 } else { 0. };
        assert_eq!(plant.mining.hardness, hardness, "{code}");
        assert_eq!(plant.light_opacity, 0, "{code}");
        assert_eq!(plant.art.render, RenderLayer::Foliage, "{code}");
        assert!(plant.shape.is_plant(), "{code}");
        // The lower half shows a tall plant as a whole.
        assert_eq!(
            plant.art.models.is_empty(),
            code.ends_with("-upper"),
            "{code}"
        );
        let faces = plant.art.textures.iter().map(TextureRef::path);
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
        let partner = upper
            .map(|block| (block, Face::Up))
            .or(lower.map(|block| (block, Face::Down)))
            .map(|(block, side)| Partner { block, side });
        assert_eq!(plant.partner(), partner, "{code}");
    }
}

/// Air comes first and all other codes follow in order, with a texture for every face.
#[test]
fn loads_base_pack() {
    let reg = Fixtures::base();
    let codes = reg.codes();
    assert_eq!(codes[0], "core:air");
    assert!(codes[1..].is_sorted());
    assert!(codes[1..].iter().all(|code| code.starts_with("base:")));
    let air = reg.def(BlockId::AIR).unwrap();
    assert!(!air.solid);
    assert!(
        air.art
            .textures
            .iter()
            .all(|p| p.path().as_os_str().is_empty())
    );
    let grass = Fixtures::block(&reg, "base:soil-medium-grass");
    assert!(grass.solid);
    for (face, file) in [
        (Face::Up, "grass_top.png"),
        (Face::North, "grass_side_medium.png"),
        (Face::Down, "soil_medium.png"),
    ] {
        let path = grass.art.textures[face as usize].path();
        assert!(path.is_absolute() && path.is_file(), "{path:?}");
        assert!(path.ends_with(file), "{path:?}");
    }
    // Grass tint covers only the up face; side faces keep their own texture.
    let tint = grass.art.tint.expect("grass tint");
    assert_eq!(tint.faces, Face::ALL.map(|face| face == Face::Up));
    // Snow layers are replaceable, span the full footprint and grow evenly.
    for n in 1..=8_u8 {
        let code = format!("base:snow-layer-{n}");
        let layer = Fixtures::block(&reg, &code);
        assert!(layer.replaceable, "{code}");
        let bounds = ShapeBox {
            min: [0; 3],
            max: [16, 2 * n, 16],
        };
        assert_eq!(layer.shape.boxes(), [bounds], "{code}");
        assert_eq!(layer.shape.is_full(), n == 8, "{code}");
    }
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

/// Only plants and loose things need support, and a tall plant stands on its lower half.
#[test]
fn only_rooted_blocks_need_support() {
    let blocks = Fixtures::base();
    for (_, block) in blocks.iter() {
        let code = block.code.as_str();
        // Biome plants and the life of the reefs have tests for their own supports.
        let biome =
            Fixtures::BIOME_PLANTS.iter().any(|(name, _)| *name == code);
        // So do the cuttings of berries and the scaffold.
        let cutting = block.regrows().is_some_and(|g| g.withers_into.is_some());
        let apart = biome || cutting || block.stacks();
        if block.water == WaterUse::Needs || apart {
            continue;
        }
        if code.starts_with("base:crop-") {
            // Crops stand on farmland, whichever of the four it is.
            let Some(BlockSupport::BelowAny(ground)) = &block.support else {
                panic!("{code} needs farmland")
            };
            let fertile =
                |id: &BlockId| blocks.def(*id).unwrap().fertility().is_some();
            assert!(ground.len() == 4 && ground.iter().all(fertile), "{code}");
            continue;
        }
        // Dripstone has a test of its own.
        if code.starts_with("base:stala") {
            continue;
        }
        let rooted = Fixtures::VEGETATION.contains(&code)
            || [
                "base:seashell-",
                "base:loose-",
                "base:ore-stones-",
                "base:borax-crust",
                "base:stone-blank",
                "base:clay-lump",
                "base:storage-vessel",
                "base:basket",
                "base:flowerpot",
                "base:cooking-pot",
                "base:bowl",
                "base:crock",
                "base:kiln-",
                "base:basket-trap",
                "base:cage-trap",
                "base:berry-bush-",
                "base:mushroom-",
                "base:torch",
                "base:oil-lamp",
                "base:ladder",
                "base:rope-hanging",
                "base:fire-pit",
                "base:door",
                "base:hay-bed",
                "base:wool-bed",
                "base:wool-carpet",
                "base:spinning-wheel",
                "base:loom",
                "base:sign",
                "base:wild-",
                "base:quern",
                "base:oven",
                "base:compost-bin",
                "base:salt-pan",
                "base:trough",
                "base:water-trough",
                "base:copper-trough",
                "base:copper-water-trough",
                "base:nest-box",
                "base:dung",
                "base:skep",
                "base:straw-dummy",
                "base:cracked-vessel-",
                "base:skeleton",
                "base:broken-chest",
                "base:saltpeter-crust",
                "base:copper-anvil",
                "base:tin-bronze-anvil",
                "base:bismuth-bronze-anvil",
                "base:black-bronze-anvil",
                "base:poor-bronze-anvil",
                "base:firewood-pile-",
                "base:forge",
                "base:bloomery",
                "base:hide-bellows",
                "base:small-bellows",
                "base:scraping-beam",
                "base:clay-pipes",
                "base:leather-backpack",
                "base:fire-bricks",
                "base:helve-hammer",
                "base:iron-anvil",
                "base:steel-anvil",
                "base:refractory-stack-",
                "base:furnace-door",
                "base:fire-grate",
                "base:casket",
                "base:tin-bronze-crusher",
                "base:bismuth-bronze-crusher",
                "base:black-bronze-crusher",
                "base:iron-crusher",
                "base:steel-crusher",
                "base:crushing-stone",
                "base:crucible-",
                "base:mould-",
                "base:trader-",
                "base:lantern",
                "base:banner-pole",
                "base:crate",
                "base:sacks",
                "base:stall-counter",
                "base:cart-wheel",
                "base:millstone",
                "base:sawmill",
                "base:frame-saw",
                "base:shaft-hanger",
                "base:iron-hanger",
                "base:mill-bellows",
                "base:old-table",
                "base:old-chair",
                "base:painted-vessel",
            ]
            .iter()
            .any(|prefix| code.starts_with(prefix))
            || [
                "base:carpet-",
                "base:brick-stack",
                "base:tile-stack",
                "base:limestone-heap",
                "base:quicklime-heap",
                "base:glass-batch",
                "base:glass-cake",
                "base:glass-jar",
                "base:cement-meal",
                "base:clinker-heap",
                "base:kiln-hearth",
                "base:power-loom",
                "base:shop-sign-",
                "base:tool-rack",
            ]
            .iter()
            .any(|prefix| code.starts_with(prefix))
            // Its tap hangs on the side.
            || code == "base:barrel";
        let support = Fixtures::below(block)
            .map_or(BlockSupport::Below, |lower| {
                BlockSupport::BelowAny(Box::new([lower]))
            });
        let furnace = ["base:bloomery", "base:bloomery-lit"];
        let furnace = furnace.map(|code| blocks.id(code).unwrap());
        let grate = ["base:fire-grate", "base:fire-grate-lit"];
        let grate = grate.map(|code| blocks.id(code).unwrap());
        // The only thing from the wild that hangs in a tree.
        let support = match block.family() {
            "base:wild-beehive"
            | "base:lantern-hanging"
            | "base:shaft-hanger"
            | "base:shaft-hanger-dry"
            | "base:iron-hanger"
            | "base:iron-hanger-dry" => BlockSupport::Above,
            "base:ladder" | "base:tool-rack" => BlockSupport::Wall,
            "base:bloomery-chimney" => {
                BlockSupport::BelowAny(Box::new(furnace))
            },
            "base:casket" => BlockSupport::BelowAny(Box::new(grate)),
            "base:rope-hanging" => BlockSupport::Hang,
            _ if code.starts_with("base:shop-sign-") => BlockSupport::Wall,
            _ if ["refractory-stack-", "brick-stack", "tile-stack"]
                .iter()
                .any(|it| code.trim_start_matches("base:").starts_with(it)) =>
            {
                BlockSupport::Stack
            },
            _ => support,
        };
        assert_eq!(block.support, rooted.then_some(support), "{code}");
    }
}

/// Dripstone gets thinner away from the rock, and no thin piece carries a thicker one.
#[test]
fn dripstone_hangs_and_stands_by_its_thick_end() {
    let content = Fixtures::bundled();
    let reg = &content.blocks;
    let id = |code: &str| reg.id(&format!("base:{code}")).unwrap();
    let rock = id("limestone");
    let pieces = ["base", "middle", "tip"];
    for (i, piece) in pieces.iter().enumerate() {
        let hanging = id(&format!("stalactite-{piece}"));
        let standing = id(&format!("stalagmite-{piece}"));
        let def = reg.def(hanging).unwrap();
        assert!(def.hangs() && !def.stands() && def.solid);
        let hangs =
            |above| reg.is_attached(hanging, BlockId::AIR.into(), Some(above));
        let stands = |below: BlockId| {
            reg.is_attached(standing, below.into(), Some(rock))
        };
        assert!(hangs(rock) && stands(rock));
        assert!(!hangs(BlockId::AIR) && !stands(BlockId::AIR));
        for (j, other) in pieces.iter().enumerate() {
            // Only the thick piece also carries its own kind.
            let holds = j < i || j == 0;
            let [above, below] = ["stalactite", "stalagmite"]
                .map(|kind| id(&format!("{kind}-{other}")));
            assert_eq!([hangs(above), stands(below)], [holds; 2], "{j}, {i}");
            assert!(!hangs(below) && !stands(above));
        }
    }
}

/// Verify the biome woods, shovel drops and plant rules in the shipped registry.
#[test]
fn base_pack_biome_blocks() {
    let content = Fixtures::bundled();
    let reg = &content.blocks;
    let block = |code: &str| Fixtures::block(reg, code);
    let grass = block("base:grass-short").art.tint.unwrap();
    let mut maps = HashSet::from([
        grass.colormap,
        block("base:water-fresh").art.tint.unwrap().colormap,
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
                (def.mining.tool, def.mining.hardness, def.mining.tier),
                (Some(tool), hardness, 0),
                "{}",
                def.code
            );
        }
        // Leaves show cards instead of faces, and some light passes through them.
        assert_eq!(leaves.art.render, RenderLayer::Foliage);
        assert_eq!(leaves.light_opacity, 1);
        assert_eq!(leaves.art.models.len(), 4);
        let branch = block(&format!("base:branch-{wood}"));
        assert!(branch.no_item && branch.solid && branch.shape.is_full());
        assert_eq!(
            (
                branch.mining.tool,
                branch.mining.hardness,
                &branch.mining.drops
            ),
            (log.mining.tool, log.mining.hardness, &log.mining.drops)
        );
        let bark = log.art.textures[Face::North as usize].path();
        assert!(branch.art.textures.iter().all(|face| face.path() == bark));
        assert_eq!(leaves.mining.drops, block("base:leaves-oak").mining.drops);
        let tint = leaves.art.tint.unwrap();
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
        assert_eq!(ground.mining.tool, Some(ToolKind::Shovel), "{code}");
        assert_eq!(
            ground.mining.drops,
            [DropEntry::one(content.items.id(code).unwrap())],
            "{code}"
        );
    }
    for (code, tinted) in Fixtures::BIOME_PLANTS {
        Fixtures::check_plant(reg, code, tinted);
    }
}

/// Verify the palette of all building materials through the shipped block and item registries.
#[test]
fn coloured_blocks_are_complete() {
    let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
    let content = Fixtures::bundled();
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
                (block.mining.hardness, block.mining.tool, block.mining.tier),
                (hardness, tool, 0),
                "{code}"
            );
            assert_eq!(item.fuel_hours, None, "{code}");
            // The plain ones come out of a kiln, and dye does the rest.
            let made =
                content.recipes.all().iter().any(|r| r.output.0 == item_id);
            assert_eq!(made, !colour.is_empty(), "{code}");

            let path = block.art.textures[0].path();
            assert!(
                path.ends_with(format!("block/{series}{suffix}.png")),
                "{code}"
            );
            assert!(
                block.art.textures.iter().all(|face| face.path() == path),
                "{code}"
            );
            assert!(textures.insert(path), "{code}");
            if series == "glass" {
                assert!(block.mining.drops.is_empty(), "{code}");
                assert_eq!(
                    block.art.render,
                    RenderLayer::Translucent,
                    "{code}"
                );
                assert_eq!(block.light_opacity, 0, "{code}");
                let frame = block.art.overlay.as_ref().expect(&code);
                assert!(
                    frame
                        .texture
                        .ends_with(format!("block/glass_frame{suffix}.png")),
                    "{code}"
                );
                assert!(textures.insert(frame.texture.as_path()), "{code}");
            } else {
                assert_eq!(block.art.render, RenderLayer::Opaque, "{code}");
                assert_eq!(
                    block.mining.drops,
                    [DropEntry::one(item_id)],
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
        let block = Fixtures::block(&reg, &format!("base:{name}"));
        assert_eq!(block.light_opacity, expected, "{name}");
    }
    // Air has no pack definition, but ID zero retains its built-in entry.
    assert!(reg.id("base:air").is_none());
    assert_eq!(reg.def(BlockId::AIR).unwrap().light_opacity, 0);
    let layers = Fixtures::load("layers").unwrap();
    for code in ["test:leaves", "test:water"] {
        let block = Fixtures::block(&layers, code);
        assert_eq!(block.light_opacity, 0, "{code}");
    }
}

/// Rotate only the selected materials and tint only the grass on them.
#[test]
fn random_rotation_and_overlay_parse() {
    let reg = Fixtures::base();
    for (_, def) in reg.iter() {
        let grass = matches!(
            def.code.as_str(),
            "base:soil-poor-grass"
                | "base:soil-low-grass"
                | "base:soil-medium-grass"
                | "base:soil-high-grass"
        );
        // Its thin turf lies on the clay, which shows its own color in between.
        let turf = def.code == "base:clay-soil-grass";
        // Biome grounds rotate like sand and soil without a tinted grass fringe.
        let rotates = grass
            || turf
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
                    | "base:clay-soil"
                    | "base:fire-clay-bed"
            )
            || def.code.starts_with("base:reef-rock-");
        assert_eq!(def.art.random_rotation, rotates, "{}", def.code);
        // Unlike grass fringes, glass frames and ores wrap every face and keep their own
        // colour.
        let ore = def.code.starts_with("base:ore-")
            && !def.code.starts_with("base:ore-stones-")
            // These fill their blocks, without any other rock around them.
            && !["bauxite", "olivine", "ilmenite"]
                .iter()
                .any(|it| def.code.ends_with(it));
        let wrapped = ore
            || def.code == "base:glass"
            || def.code.starts_with("base:glass-")
                && def.solid
                && def.shape.is_full();
        assert_eq!(
            def.art.overlay.is_some(),
            grass || turf || wrapped,
            "{}",
            def.code
        );
        if let Some(overlay) = &def.art.overlay {
            assert!(overlay.texture.is_file());
            assert_eq!(overlay.tint, grass || turf, "{}", def.code);
            if wrapped {
                assert_eq!(overlay.faces, [true; 6], "{}", def.code);
            } else if turf {
                assert_eq!(overlay.faces, Face::ALL.map(|f| f == Face::Up));
                assert_eq!(def.art.tint.unwrap().faces, [false; 6]);
                assert!(
                    overlay.texture.ends_with("block/clay_turf_overlay.png")
                );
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

/// The same grounded, disjoint parts must fit in a cell for picking, icons and drops.
#[test]
fn small_ground_models_fit_without_overlap() {
    let blocks = Fixtures::bundled().blocks;
    for (code, count) in [
        ("base:loose-sticks", 7),
        ("base:loose-stones", 8),
        ("base:mushroom-bolete", 8),
    ] {
        let block = Fixtures::block(&blocks, code);
        assert!(!block.no_item && block.art.item_texture.is_none(), "{code}");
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
    let block = |code| Fixtures::block(&content.blocks, code);
    let granite = block("base:granite");
    assert_eq!(
        (
            granite.mining.hardness,
            granite.mining.tool,
            granite.mining.tier
        ),
        (6., Some(ToolKind::Pickaxe), 1)
    );
    assert_eq!(
        granite.mining.drops,
        [DropEntry {
            count: 2..=4,
            ..DropEntry::one(content.items.id("base:stone").unwrap())
        }]
    );
    assert!(block("base:water-fresh").mining.hardness < 0.);
    assert!(block("base:lake-ice").mining.drops.is_empty());
    for code in ["base:loose-sticks", "base:loose-stones"] {
        let loose = block(code);
        assert!(!loose.solid && loose.replaceable && !loose.shape.is_full());
        assert_eq!(loose.mining.hardness, 0.);
        assert_eq!(loose.mining.drops[0].count, 1..=2);
    }
    let dir = Fixtures::crafting();
    let content = Content::load(dir.path()).unwrap();
    let rock = content.blocks.def(BlockId(1)).unwrap();
    assert_eq!(
        (rock.mining.hardness, rock.mining.tool, rock.mining.tier),
        (1., None, 0)
    );
    assert_eq!(rock.mining.drops, [DropEntry::one(ItemId(1))]);
    // Drop references are resolved after registration but retain their source.
    Fixtures::write(
        &dir,
        "blocks/rock",
        r#"{"code":"rock","solid":true,"textures":{"all":"rock"},
            "drops":[{"item":"unknown","count":[1,2],"chance":1}]}"#,
    );
    Fixtures::rejected(&dir, "blocks/rock", "drops[0].item", &[]);
}
