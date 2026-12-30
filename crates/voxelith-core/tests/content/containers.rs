//! Blocks that hold something: items in rows of slots, or a plant in soil.
use serde_json::{Value, json};
use voxelith_core::{
    BlockId, BlockRegistry, CellState, Chunk, Container, Content, Face,
    Inventory, ItemStack, LocalIndex, ShapeBox,
};

use super::Fixtures;

impl Fixtures {
    /// Add a pot and a small plant for it to the pack of plants.
    fn garden() -> tempfile::TempDir {
        let dir = Self::plants();
        Self::write_block(&dir, "pot", Self::planter());
        Self::write_block(&dir, "flower", Self::flower());
        dir
    }

    /// The fields of a pot with soil at half its height.
    fn planter() -> Value {
        json!({"solid": true, "support": "below", "craft": {"soil": 6},
               "shape": {"boxes": [[4, 0, 4, 12, 6, 12]]},
               "textures": {"all": "rock"}})
    }

    /// The fields of a plant that can stand in the pot.
    fn flower() -> Value {
        json!({"solid": false, "support": "below", "replaceable": true,
               "shape": {"plant": [4, 0, 4, 12, 12, 12]},
               "models": ["leaf"], "tags": ["potted"]})
    }
}

/// A container offers whole rows and never spoils food by a senseless amount.
#[test]
fn container_files_are_checked() {
    let dir = Fixtures::crafting();
    let jar = |container: Value| {
        let block = json!({"solid": true, "textures": {"all": "rock"},
                           "shape": {"boxes": [[1, 0, 1, 15, 14, 15]]},
                           "container": container});
        Fixtures::write_block(&dir, "jar", block);
    };
    for (container, field) in [
        (json!({"slots": 0}), "container.slots"),
        (json!({"slots": 1}), "container.slots"),
        (json!({"slots": 7}), "container.slots"),
        (json!({"slots": 20}), "container.slots"),
        (json!({"slots": 22}), "container.slots"),
        (json!({"slots": 26}), "container.slots"),
        (json!({"slots": 28}), "container.slots"),
        (json!({"slots": 30}), "container.slots"),
        (json!({"slots": 256}), "container.slots"),
        (json!({"slots": -3}), "container.slots"),
        (json!({"slots": 3, "spoilage": -0.5}), "container.spoilage"),
        (json!({"slots": 3, "spoilage": 1e39}), "container.spoilage"),
        (
            json!({"slots": 3, "spoilage": "slow"}),
            "container.spoilage",
        ),
        (json!({"slots": 3, "cold": true}), "container.cold"),
        (
            json!({"slots": 16, "sections": ["nothing", "nobody"]}),
            "container.sections[0]",
        ),
        // Nobody watches over the slots on the back.
        (
            json!({"slots": 8, "carried": true, "sections": ["one", "two"]}),
            "container.sections",
        ),
        // Three rows do not split into two halves.
        (
            json!({"slots": 12, "sections": ["one", "two"]}),
            "container.sections",
        ),
        (
            json!({"slots": 16, "sections": ["one"]}),
            "container.sections",
        ),
        (json!({"spoilage": 1}), "container"),
        (json!(true), "container"),
    ] {
        jar(container);
        Fixtures::rejected(&dir, "blocks/jar", field, &[]);
    }
    for (container, slots, spoilage, rows) in [
        (json!({"slots": 27}), 27, 1., 3),
        (json!({"slots": 3, "spoilage": 0}), 3, 0., 3),
        (json!({"slots": 12, "spoilage": 2.5}), 12, 2.5, 3),
        (json!({"slots": 8}), 8, 1., 2),
        (json!({"slots": 16}), 16, 1., 2),
        (json!({"slots": 18}), 18, 1., 3),
    ] {
        jar(container);
        let blocks = Fixtures::load(dir.path()).unwrap();
        let expected =
            Container::builder().slots(slots).spoilage(spoilage).build();
        assert_eq!(expected.rows(), rows);
        assert_eq!(
            Fixtures::block(&blocks, "test:jar").container,
            Some(expected)
        );
    }
}

/// Lake ice thaws and snow melts, and neither may take stored items with it.
#[test]
fn snow_and_ice_cannot_store_items() {
    let dir = Fixtures::crafting();
    let ice =
        json!({"solid": true, "buries": true, "textures": {"all": "rock"}});
    let mut snow = ice.clone();
    snow["replaceable"] = json!(true);
    snow["shape"] = json!({"boxes": [[0, 0, 0, 16, 2, 16]]});
    for block in [ice, snow] {
        Fixtures::write_block(&dir, "cover", block);
        Fixtures::load(dir.path()).expect("valid cover");
        Fixtures::change(
            &dir,
            "blocks/cover",
            "container",
            json!({"slots": 3}),
        );
        let reason = ["cannot store items"];
        Fixtures::rejected(&dir, "blocks/cover", "container", &reason);
    }
}

/// Only small plants of the land fit into soil, and only a plain block has any.
#[test]
fn pot_files_are_checked() {
    let dir = Fixtures::garden();
    for (file, field, value, place) in [
        ("pot", "craft.soil", json!(0), "craft.soil"),
        ("pot", "craft.soil", json!(16), "craft.soil"),
        ("pot", "craft.soil", json!(-1), "craft.soil"),
        ("pot", "water", json!("holds"), "craft.soil"),
        ("pot", "fluid", json!(true), "craft.soil"),
        ("pot", "container", json!({"slots": 3}), "craft.soil"),
        ("pot", "craft.fires_into", json!("flower"), "craft.soil"),
        ("pot", "buries", json!(true), "craft.soil"),
        ("flower", "craft.soil", json!(6), "craft.soil"),
        ("flower", "no_item", json!(true), "tags"),
        (
            "flower",
            "state.partner",
            json!({"block": "plant-upper", "at": "up"}),
            "tags",
        ),
        ("flower", "support", json!("above"), "tags"),
        ("flower", "water", json!("needs"), "tags"),
        ("flower", "light_emission", json!(4), "tags"),
        ("flower", "models", json!([]), "tags"),
        ("pot", "tags", json!(["potted"]), "tags"),
    ] {
        Fixtures::write_block(&dir, "pot", Fixtures::planter());
        Fixtures::write_block(&dir, "flower", Fixtures::flower());
        Fixtures::load(dir.path()).expect("valid garden");
        let file = format!("blocks/{file}");
        Fixtures::change(&dir, &file, field, value);
        Fixtures::rejected(&dir, &file, place, &[]);
    }
    // Clay in work has boxes as well, but nothing grows in it yet.
    let mut lump = Fixtures::planter();
    lump["no_item"] = json!(true);
    lump["craft"]["work"] = json!("clay");
    Fixtures::write_block(&dir, "flower", Fixtures::flower());
    Fixtures::write_block(&dir, "pot", lump);
    Fixtures::rejected(&dir, "blocks/pot", "craft.soil", &[]);
}

/// Seven plants of the shipped pack fit into its pot, and nothing else does.
#[test]
fn shipped_pot_holds_seven_plants() {
    let blocks = Fixtures::base();
    let pot = CellState::from(blocks.id("base:flowerpot").unwrap());
    let fits: Vec<_> = blocks
        .iter()
        .filter(|&(id, _)| blocks.planted(pot, id).is_some())
        .map(|(_, def)| def.code.as_str())
        .collect();
    assert_eq!(
        fits,
        [
            "base:fern",
            "base:flower-cornflower",
            "base:flower-daisy",
            "base:flower-dandelion",
            "base:flower-heather",
            "base:flower-orchid",
            "base:flower-poppy",
        ]
    );
    let flower = blocks.id("base:flower-poppy").unwrap();
    let fern = blocks.id("base:fern").unwrap();
    let planted = blocks.planted(pot, flower).unwrap();
    assert_eq!((planted.block, planted.inner), (pot.block, Some(flower)));
    // The first plant stays, and the whole pot stands on what is below it.
    assert_eq!(blocks.planted(planted, fern), None);
    assert_eq!(blocks.standing(planted), pot.block);
    assert_eq!(blocks.target(planted), pot.block);
    for other in ["base:granite", "base:flowerpot-raw", "base:chest"] {
        let other = blocks.id(other).unwrap();
        assert_eq!(blocks.planted(other.into(), flower), None);
    }
    // Snow still buries the wild plants and lets go of them at its bottom.
    let snow = blocks.id("base:snow-layer-1").unwrap();
    let buried = CellState {
        block: snow,
        inner: Some(flower),
    };
    assert!(blocks.encloses(buried));
    assert_eq!(blocks.standing(buried), flower);
}

/// Every other block would swallow a flower for good, so a save cannot hide one there.
#[test]
fn only_snow_ice_and_pots_hold_a_flower() {
    let blocks = Fixtures::base();
    let flower = blocks.id("base:flower-poppy");
    let mut outers: Vec<_> = blocks
        .iter()
        .filter(|&(block, _)| {
            blocks.encloses(CellState {
                block,
                inner: flower,
            })
        })
        .map(|(_, def)| def.code.clone())
        .collect();
    outers.sort_unstable();
    let snow = (1..=8).map(|depth| format!("base:snow-layer-{depth}"));
    let mut expected: Vec<_> = ["base:flowerpot", "base:ice", "base:lake-ice"]
        .map(String::from)
        .into_iter()
        .chain(snow)
        .collect();
    expected.sort_unstable();
    assert_eq!(outers, expected);
}

/// Plants in the shipped pot start exactly where its soil ends.
#[test]
fn shipped_soil_matches_its_shape() {
    let blocks = Fixtures::base();
    let pot = Fixtures::block(&blocks, "base:flowerpot");
    // Look straight down at the middle of the pot.
    let middle = |bounds: &ShapeBox| {
        [0, 2]
            .iter()
            .all(|&axis| (bounds.min[axis]..bounds.max[axis]).contains(&8))
    };
    let boxes = pot.shape.boxes().iter();
    let faces = pot.shape.faces().iter();
    let top = faces
        .filter(|face| face.face == Face::Up)
        .map(|face| &face.bounds)
        .chain(boxes)
        .filter(|bounds| middle(bounds))
        .map(|bounds| bounds.max[1])
        .max();
    assert_eq!(pot.soil(), top);
    assert_eq!(top, Some(6));
}

/// Soil and the plants for it survive the negotiation of new IDs.
#[test]
fn pots_follow_negotiated_ids() {
    let dir = Fixtures::garden();
    let content = Fixtures::content(dir.path()).unwrap();
    let mut codes = content.blocks.codes();
    codes[1..].reverse();
    let other = Fixtures::negotiated(&content, &codes).unwrap();
    let local = content.blocks;
    let pair = |blocks: &BlockRegistry| -> [BlockId; 2] {
        ["test:pot", "test:flower"].map(|code| blocks.id(code).unwrap())
    };
    assert_ne!(pair(&local), pair(&other));
    for blocks in [&local, &other] {
        let [pot, flower] = pair(blocks);
        assert!(blocks.planted(pot.into(), flower).is_some());
        assert_eq!(blocks.def(pot).unwrap().soil(), Some(6));
    }
}

/// A save keeps the plant in its pot. If it no longer fits, only the plant is lost.
#[test]
fn planted_pots_round_trip() {
    let dir = Fixtures::garden();
    let content = Content::load(dir.path()).unwrap();
    let [pot, flower] = ["test:pot", "test:flower"]
        .map(|code| content.blocks.id(code).unwrap());
    let at = LocalIndex(77);
    let planted = content.blocks.planted(pot.into(), flower).unwrap();
    let mut chunk = Chunk::uniform(BlockId::AIR);
    chunk.set_environment(at, planted);
    let bytes = chunk.to_saved_bytes(&content);
    let restored = Chunk::from_saved_bytes(&bytes, &content).unwrap();
    assert_eq!(restored.cell(at), planted);
    // Without its soil the pot is a block like any other.
    for (file, field, value) in [
        ("blocks/flower", "tags", json!([])),
        ("blocks/pot", "craft.soil", Value::Null),
    ] {
        let dir = Fixtures::garden();
        Fixtures::change(&dir, file, field, value);
        let changed = Content::load(dir.path()).unwrap();
        let restored = Chunk::from_saved_bytes(&bytes, &changed).unwrap();
        assert_eq!(restored.cell(at), pot.into(), "{file}");
    }
}

/// Only an item with at most eighteen slots goes on the back, one at a time.
#[test]
fn carried_blocks_are_checked() {
    let dir = Fixtures::crafting();
    let pannier = json!({"solid": true, "textures": {"all": "rock"},
                         "container": {"slots": 12, "carried": true}});
    let load = || Content::load(dir.path());
    for (field, value, place) in [
        ("container.slots", json!(21), "container.carried"),
        ("no_item", json!(true), "no_item"),
        ("container.carried", json!("yes"), "container.carried"),
    ] {
        Fixtures::write_block(&dir, "pannier", pannier.clone());
        load().expect("valid pannier");
        Fixtures::change(&dir, "blocks/pannier", field, value);
        Fixtures::rejected(&dir, "blocks/pannier", place, &[]);
    }
    Fixtures::write_block(&dir, "pannier", pannier);
    let content = load().unwrap();
    let id = |code| content.items.id(code).unwrap();
    let slots = content.carrier(id("test:pannier")).map(|bag| bag.slots);
    assert_eq!(slots, Some(12));
    assert_eq!(content.carrier(id("test:andesite")), None);
    let item = Fixtures::item(&content.items, "test:pannier");
    assert_eq!(item.max_stack, 1);
    // The shipped pack has exactly two of them, and chests stay on the ground.
    let content = Fixtures::bundled();
    let carried = content.items.iter().filter_map(|(id, item)| {
        content
            .carrier(id)
            .map(|bag| (item.code.as_str(), bag.slots))
    });
    let expected = [("base:basket", 12), ("base:leather-backpack", 18)];
    assert!(carried.eq(expected));
}

/// A drop table can hand out two baskets at once, and one of them stays behind.
#[test]
fn stacked_baskets_go_on_the_back_one_by_one() {
    let dir = Fixtures::crafting();
    let pannier = json!({"solid": true, "textures": {"all": "rock"},
                         "container": {"slots": 12, "carried": true}});
    Fixtures::write_block(&dir, "pannier", pannier);
    let content = Content::load(dir.path()).unwrap();
    let item = content.items.id("test:pannier").unwrap();
    let one = ItemStack::fresh(item, 1, &content);
    let two = ItemStack::fresh(item, 2, &content);
    let mut inventory = Inventory::default();
    assert_eq!(inventory.insert(two.unwrap(), &content), one);
    assert_eq!(inventory.basket, one);
    assert_eq!(inventory.insert(two.unwrap(), &content), two);
}
