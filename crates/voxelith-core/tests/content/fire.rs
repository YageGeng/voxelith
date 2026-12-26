//! Fuel, flames and cooking.
use glam::IVec3;
use serde_json::json;
use voxelith_core::{
    BlockPos, Content, DropEntry, FireState, FoodCategory, ItemStack, PitTop,
    Rack, RenderLayer, TextureRef, ToolKind,
};

use super::Fixtures;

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
        let item = Fixtures::item(&content.items, code);
        assert_eq!(item.block, content.blocks.id(code));
        assert_eq!(
            item.icon_block(&content.blocks).is_some(),
            uses_model,
            "{code}"
        );
        assert!(item.texture.ends_with(path), "{code}");
    }
}

/// Pin the full set of fuels, light sources and fire products.
#[test]
fn fire_content_loads() {
    let content = Fixtures::bundled();
    let items = &content.items;
    let item = |code| Fixtures::item(items, code);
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
        (200., 96., 48., Some(FoodCategory::Vegetable))
    );
    assert_eq!(item("base:stick").fuel_hours, None);
    assert_eq!(items.id("base:fire-pit-lit"), None);
    for (_, block) in content.blocks.iter() {
        let code = block.code.as_str();
        assert_eq!(
            block.light_emission,
            match code {
                "base:torch" => 14,
                "base:oven-lit" => 13,
                "base:fire-pit-lit" | "base:kiln-lit" => 15,
                _ => 0,
            }
        );
        let fuel = match code {
            // Each plank species retains the oak burn time.
            "base:planks" => Some(1.),
            code if code.starts_with("base:planks-") => Some(1.),
            code if code.starts_with("base:log-") => Some(3.),
            "base:thatch" => Some(0.25),
            "base:straw-bale" => Some(0.75),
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
            assert_eq!(block.art.render, RenderLayer::Cutout);
            assert_eq!(block.solid, !torch);
            assert_eq!(
                (block.mining.hardness, block.mining.tool),
                (if torch { 0. } else { 0.5 }, None)
            );
            let drop = if torch { code } else { "base:fire-pit" };
            assert_eq!(
                block.mining.drops,
                [DropEntry::one(items.id(drop).unwrap())]
            );
        }
    }
}

/// A burning kiln glows in two ways, and only its coal bed overrides the other one.
#[test]
fn box_texture_and_strip_refs_parse() {
    let blocks = Fixtures::base();
    for (_, block) in blocks.iter() {
        assert_eq!(block.shape.boxes().len(), block.art.part_textures.len());
    }
    let kiln = Fixtures::block(&blocks, "base:kiln-lit");
    let [Some(coal), rest @ ..] = &kiln.art.part_textures[..] else {
        panic!("the first box is the coal bed");
    };
    assert_eq!(rest, [const { None }; 4]);
    let faces = kiln.art.textures.iter().map(|face| (face, "kiln_embers"));
    for (texture, name) in faces.chain([(coal, "kiln_coal_bed")]) {
        assert!(matches!(texture, TextureRef::Strip { frames: 16, .. }));
        assert!(texture.path().ends_with(format!("block/{name}.png")));
        assert_eq!(image::image_dimensions(texture).unwrap(), (32, 512));
    }
}

/// A fire changes the look and the light of a pit, but not its four logs.
#[test]
fn lit_pit_keeps_its_shape() {
    let blocks = Fixtures::base();
    let origin = BlockPos(IVec3::ZERO);
    let [out, lit] = ["base:fire-pit", "base:fire-pit-lit"].map(|code| {
        let id = blocks.id(code).unwrap();
        let mut collision = Vec::new();
        blocks.collision_boxes(id, origin, &mut collision);
        let shape = &blocks.def(id).unwrap().shape;
        assert!(shape.selection_aabbs(origin).eq(collision.iter().copied()));
        collision
    });
    assert_eq!(lit, out);
    assert_eq!(lit.len(), 4);
    assert!(lit.iter().all(|part| part.max.y <= 7. / 16.));
}

/// Reject malformed fire values with file-local key diagnostics.
#[test]
fn content_rejects_bad_fire_fields() {
    let dir = Fixtures::crafting();
    let block = json!({"solid": false, "textures": {"all": "rock"}});
    for (field, value) in [
        // A missing sprite must report its own key instead of a face error.
        ("item_texture", json!("item/missing")),
        ("tool", json!("firestarter")),
        ("light_emission", json!(16)),
        ("fuel_hours", json!(0)),
        ("fuel_hours", json!(1e100)),
    ] {
        Fixtures::write_block(&dir, "bad", block.clone());
        Fixtures::change(&dir, "blocks/bad", field, value);
        Fixtures::rejected(&dir, "blocks/bad", field, &[]);
    }
    std::fs::remove_file(dir.path().join("test/blocks/bad.json")).unwrap();
    for (field, value) in [
        ("fuel_hours", json!(-1)),
        ("cooks_into", json!("axe")),
        ("cooks_into", json!("missing")),
    ] {
        let item = json!({"code": "bad", "texture": "rock", field: value});
        Fixtures::write(&dir, "items/bad", item);
        Fixtures::rejected(&dir, "items/bad", field, &[]);
    }
}

/// Reject unsupported layouts even on a headless server without an atlas.
#[test]
fn strip_layout_limits_are_checked_by_core() {
    let dir = Fixtures::crafting();
    let strip = json!({"all": {"strip": "rock"}});
    Fixtures::change(&dir, "blocks/rock", "textures", strip);
    let texture = dir.path().join("test/textures/rock.png");
    for (width, height) in [(3, 6), (16, 40), (1, 256), (1, 96)] {
        image::RgbaImage::new(width, height).save(&texture).unwrap();
        Fixtures::rejected(&dir, "blocks/rock", "textures.all", &["frames"]);
    }
    image::RgbaImage::new(1, 128).save(&texture).unwrap();
    let blocks = Fixtures::load(dir.path()).unwrap();
    let rock = Fixtures::block(&blocks, "test:andesite");
    assert_eq!(rock.art.textures[0].frames(), 128);
}

/// Each stage needs its own quarter hour, however the burn is divided.
#[test]
fn chained_cooking_splits_heat_between_stages() {
    let dir = Fixtures::crafting();
    for (code, next) in
        [("raw", Some("warm")), ("warm", Some("hot")), ("hot", None)]
    {
        let food = json!({
            "code": code, "texture": "rock", "cooks_into": next,
            "food": {"category":"vegetable","satiety":1,"fresh_hours":1,"rot_hours":1,"rots_into":"andesite"}
        });
        Fixtures::write(&dir, &format!("items/{code}"), &food);
    }
    let content = Content::load(dir.path()).unwrap();
    let stack = |code| {
        ItemStack::fresh(content.items.id(code).unwrap(), 1, &content).unwrap()
    };
    let fresh = FireState::Pit {
        ash: 0.,
        fuel_hours: 1.,
        top: Some(PitTop::Rack(Rack {
            stack: stack("test:raw"),
            cooked_hours: 0.,
        })),
    };
    let mut pit = fresh;
    assert!(pit.burn(0.25, &content).cooked);
    assert!(!pit.burn(0.125, &content).cooked);
    assert!(
        matches!(pit, FireState::Pit { top: Some(PitTop::Rack(rack)), .. } if rack.stack == stack("test:warm"))
    );
    assert!(pit.burn(0.125, &content).cooked);
    assert!(
        matches!(pit, FireState::Pit { top: Some(PitTop::Rack(rack)), .. } if rack.stack == stack("test:hot") && rack.cooked_hours == 0.)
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
