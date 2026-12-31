//! Fuel, flames and cooking.
use glam::IVec3;
use serde_json::{Value, json};
use voxelith_core::{
    Ash, BlockPos, BloomeryDef, Brine, Coals, Content, DropEntry, Embers,
    FireContent, FireState, FoodCategory, ForgeDef, Hearth, HearthDef,
    Inventory, ItemStack, PitTop, Quality, Rack, RenderLayer, SavedInventory,
    Step, Temper, TextureRef, ToolKind, Ways,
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
    let drill = item("base:bow-drill").tool.as_ref().unwrap();
    assert_eq!(
        (drill.kind(), drill.durability),
        (ToolKind::Firestarter, 10)
    );
    assert_eq!(
        item("base:bolete").heat.cooks_into,
        items.id("base:roasted-bolete")
    );
    let food = item("base:roasted-bolete").food.unwrap();
    let plain = food.plain().unwrap();
    assert_eq!(
        (plain.satiety, plain.category),
        (Some(200.), FoodCategory::Vegetable)
    );
    assert_eq!((food.fresh_hours, food.rot_hours), (96., 48.));
    assert_eq!(item("base:stick").fuel_hours, None);
    assert_eq!(items.id("base:fire-pit-lit"), None);
    for (_, block) in content.blocks.iter() {
        let code = block.code.as_str();
        assert_eq!(
            block.light_emission,
            match code {
                "base:torch" => 14,
                // Nobody has to look after these.
                "base:lantern" | "base:lantern-hanging" => 13,
                "base:oil-lamp" => 15,
                "base:oven-lit" => 13,
                "base:fire-pit-lit" | "base:kiln-lit" => 15,
                "base:forge-lit" => 14,
                "base:bloomery-lit" => 12,
                "base:fire-grate-lit" | "base:kiln-hearth-lit" => 13,
                "base:firewood-pile-lit" => 6,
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
    for code in ["pit", "pit-lit", "torch", "torch-out"] {
        let block = json!({"solid": false, "no_item": code == "pit-lit",
                           "textures": {"all": "rock"}});
        Fixtures::write_block(&dir, code, block);
    }
    let fires = json!({
        "pit": {"cold": "pit", "lit": "pit-lit", "batch": 1, "cook_hours": 0.25,
                "degrees": 900},
        "fuel_hours": 12,
        "ash": {"hours": 4, "most": 8},
        "torch": {"lit": "torch", "spent": "torch-out", "stick": "axe", "hours": 48}
    });
    Fixtures::write(&dir, "hearths/fire", fires);
    let content = Content::load(dir.path()).unwrap();
    let stack = |code| {
        ItemStack::fresh(content.items.id(code).unwrap(), 1, &content).unwrap()
    };
    let fresh = FireState::Pit(Coals {
        ash: 0.,
        fuel_hours: 1.,
        top: Some(PitTop::Rack(Rack {
            stack: stack("test:raw"),
            cooked_hours: 0.,
        })),
    });
    let mut pit = fresh;
    assert!(pit.burn(0.25, &content).cooked);
    assert!(!pit.burn(0.125, &content).cooked);
    assert!(
        matches!(pit, FireState::Pit(Coals { top: Some(PitTop::Rack(rack)), .. }) if rack.stack == stack("test:warm"))
    );
    assert!(pit.burn(0.125, &content).cooked);
    assert!(
        matches!(pit, FireState::Pit(Coals { top: Some(PitTop::Rack(rack)), .. }) if rack.stack == stack("test:hot") && rack.cooked_hours == 0.)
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

/// Pin what the shipped fires do, because players plan their fuel by these numbers.
#[test]
fn shipped_fires_keep_their_numbers() {
    let content = Fixtures::bundled();
    let item = |code: &str| content.items.id(code).expect(code);
    let block = |code: &str| content.blocks.id(code).expect(code);
    let fires = content.fire.expect("fires");
    let hearth = |code: &str| {
        HearthDef::builder()
            .cold(block(code))
            .lit(block(&format!("{code}-lit")))
    };
    let pit = hearth("base:fire-pit").batch(4).cook_hours(0.25);
    let pit = pit.preheat_hours(0.).fuel_rate(1.).degrees(900).build();
    let oven = hearth("base:oven").batch(12).cook_hours(0.5);
    let oven = oven.preheat_hours(0.5).fuel_rate(0.5);
    let oven = oven.degrees(900).build();
    assert_eq!((fires.pit, fires.oven), (pit, Some(oven)));
    let forge = ForgeDef::builder()
        .cold(block("base:forge"))
        .lit(block("base:forge-lit"))
        .batch(4);
    let forge = forge.fuel_hours(8.).build();
    assert_eq!(fires.forge, Some(forge));
    let furnace = BloomeryDef::builder()
        .cold(block("base:bloomery"))
        .lit(block("base:bloomery-lit"))
        .chimney(block("base:bloomery-chimney"))
        .batch(6);
    let furnace = furnace.hours(10.).needs(1200).degrees(900).build();
    assert_eq!(fires.bloomery, Some(furnace));
    let coal = |code: &str| {
        let coal = content.items.def(item(code)).unwrap().coal.expect(code);
        let Embers {
            burns,
            rests,
            blown,
        } = coal.embers;
        (coal.hours, [burns, rests, blown])
    };
    assert_eq!(coal("base:lignite"), (0.75, [1100, 600, 1000]));
    assert_eq!(coal("base:coal"), (1., [1200, 700, 1150]));
    assert_eq!(coal("base:anthracite"), (2.3, [1200, 720, 1200]));
    assert_eq!(coal("base:charcoal"), (0.5, [1300, 750, 1232]));
    // It heats metal, and nobody finds a rack in there.
    assert_eq!(fires.def(Hearth::Forge), None);
    assert_eq!(fires.looks(Hearth::Forge), Some([forge.cold, forge.lit]));
    assert_eq!((fires.fuel_hours, fires.torch.hours), (12., 48.));
    let lamp = fires.lamp.expect("a lamp");
    assert_eq!((lamp.lit, lamp.item), {
        (block("base:oil-lamp"), item("base:oil-lamp"))
    });
    // Four torches would last as long, but none of them in the rain.
    assert_eq!((lamp.hours, lamp.rainproof), (192., true));
    assert!(!fires.torch.rainproof);
    let ash = Ash {
        item: Some(item("base:ash")),
        hours: 4.,
        most: 8,
    };
    assert_eq!(fires.ash, ash);
    let pot = fires.pot.expect("a pot");
    assert_eq!((pot.hours, pot.portion_hours), (1., 0.1));
    let brine = Brine::builder()
        .pot(item("base:cooking-pot-brine"))
        .salt(item("base:salt"));
    let brine = brine.count(2).hours(1.).build();
    assert_eq!(pot.brine, Some(brine));
    assert_eq!(Some(fires.kiln.expect("a kiln").hours), {
        content.kiln.as_ref().map(|kiln| kiln.hours)
    });
}

/// Each mistake in the file of the fires names its field, and most parts can be missing.
#[test]
fn fire_files_are_checked() {
    let file = "hearths/fire";
    let with = |field: &str, value: Value| {
        Fixtures::shipped_with(&[(file, field, value)])
    };
    for (field, value) in [
        ("pit.cold", json!("nothing")),
        ("pit.lit", json!("fire-pit")),
        ("pit.batch", json!(0)),
        // Anybody could put these down, and they would burn without fuel.
        ("pit.lit", json!("planks")),
        ("pit.lit", json!("kiln-lit")),
        ("pit.lit", json!("sign-east")),
        ("pit.lit", json!("sign")),
        ("oven.lit", json!("door-upper")),
        ("oven.lit", json!("fence-gate-open")),
        // It is the unit in which fuel counts.
        ("pit.fuel_rate", json!(2)),
        ("oven.fuel_rate", json!(0)),
        ("oven.fuel_rate", json!(1e100)),
        ("pit.cook_hours", json!(0)),
        ("pit.preheat_hours", json!(1)),
        ("oven.cold", json!("fire-pit-lit")),
        ("oven.preheat_hours", json!(-1)),
        ("fuel_hours", json!(0)),
        // No fire is colder or hotter than any metal can be.
        ("pit.degrees", json!(0)),
        ("oven.degrees", json!(3001)),
        ("forge.batch", json!(0)),
        // A chimney points nowhere.
        ("bloomery.chimney", json!("sawmill")),
        ("bloomery.lit", json!("bloomery")),
        ("bloomery.lit", json!("planks")),
        ("bloomery.batch", json!(0)),
        ("bloomery.batch", json!(101)),
        ("bloomery.needs", json!(0)),
        ("bloomery.degrees", json!(3001)),
        ("bloomery.hours", json!(0)),
        ("ash.item", json!("nothing")),
        ("ash.hours", json!(0)),
        ("ash.most", json!(256)),
        ("torch.spent", json!("oven")),
        // Nobody can hold this one.
        ("torch.lit", json!("kiln-lit")),
        ("torch.stick", json!("nothing")),
        ("torch.hours", json!(1e100)),
        ("torch.stick", Value::Null),
        ("lamp.lit", json!("torch")),
        ("lamp.spent", json!("oven")),
        // Oil is all that it needs.
        ("lamp.stick", json!("stick")),
        ("lamp.hours", json!(0)),
        ("pot.empty", json!("nothing")),
        // The pot takes its water from the world.
        ("pot.water", json!("cooking-pot-water")),
        ("pot.hours", json!(0)),
        ("pot.portion_hours", json!(0)),
        ("pot.brine.salt", json!("stew")),
        ("pot.brine.count", json!(0)),
        // More would not fit into the pot when somebody reads it from the disk.
        ("pot.brine.count", json!(25)),
        ("pot.brine.smoke", json!(true)),
    ] {
        let message = with(field, value).expect_err(field).to_string();
        assert!(
            message.contains(&format!("{file}.json at {field}: ")),
            "{field}: {message}"
        );
    }
    let second = json!({
        "pit": {"cold": "oven", "lit": "oven-lit", "batch": 1, "cook_hours": 1,
                "degrees": 900},
        "fuel_hours": 1,
        "ash": {"hours": 1, "most": 1},
        "torch": {"lit": "torch", "spent": "torch-out", "stick": "stick", "hours": 1}
    });
    let twice = Fixtures::shipped_with(&[("hearths/second", "", second)]);
    let message = twice.expect_err("a second file").to_string();
    assert!(message.contains("hearths/second.json at .: "), "{message}");
    with("pot.brine.count", json!(24)).unwrap();
    // Food that turns into itself would keep a fire busy forever.
    let around = [
        ("items/raw-meat", "cooks_into", json!("bolete")),
        ("items/bolete", "cooks_into", json!("raw-meat")),
    ];
    let around = Fixtures::shipped_with(&around).expect_err("a circle");
    let around = around.to_string();
    assert!(around.contains("never gets done"), "{around}");
    // Without an oven its blocks are only blocks.
    let content = with("oven", Value::Null).unwrap();
    let fires = FireContent::try_from(&content).unwrap();
    let id = |code| content.blocks.id(code).unwrap();
    assert_eq!(fires.def(Hearth::Oven), None);
    assert_eq!(fires.hearth(id("base:oven")), None);
    assert!(fires.hearth(id("base:fire-pit")).is_some());
    assert_eq!(with("pot", Value::Null).unwrap().fire.unwrap().pot, None);
    let pot = with("pot.brine", Value::Null).unwrap().fire.unwrap().pot;
    assert_eq!(pot.expect("a pot").brine, None);
}

/// A longer time in the file changes the fire, with nothing to change in the code.
#[test]
fn fires_follow_their_file() {
    let content =
        Fixtures::shipped_with(&[("hearths/fire", "pit.cook_hours", json!(2))])
            .unwrap();
    let item = |code| content.items.id(code).expect(code);
    let stack = ItemStack::fresh(item("base:bolete"), 1, &content).unwrap();
    let mut pit = FireState::Pit(Coals {
        ash: 0.,
        fuel_hours: 4.,
        top: Some(PitTop::Rack(Rack {
            stack,
            cooked_hours: 0.,
        })),
    });
    assert!(!pit.burn(1.5, &content).cooked);
    assert!(pit.burn(0.5, &content).cooked);
}

/// Without an item for the ash, nothing is left that a click could take.
#[test]
fn fires_can_leave_no_ash() {
    let gone = [("hearths/fire", "ash.item", Value::Null)];
    let content = Fixtures::shipped_with(&gone).unwrap();
    let mut pit = FireState::Pit(Coals {
        ash: 0.,
        fuel_hours: 12.,
        top: None,
    });
    pit.burn(12., &content);
    assert_eq!(pit.ash(), 0);
}

/// An oven takes the first heat for itself, however short its food needs.
#[test]
fn cold_ovens_bake_nothing() {
    let quick = [("hearths/fire", "oven.cook_hours", json!(0.000_001))];
    let content = Fixtures::shipped_with(&quick).unwrap();
    let raw = content.items.id("base:bolete").unwrap();
    let mut oven = FireState::Oven {
        coals: Coals {
            ash: 0.,
            fuel_hours: 4.,
            top: Some(PitTop::Rack(Rack {
                stack: ItemStack::fresh(raw, 1, &content).unwrap(),
                cooked_hours: 0.,
            })),
        },
        heat: 0.,
    };
    assert!(!oven.burn(0.25, &content).cooked);
    assert!(oven.burn(0.5, &content).cooked);
}

/// Fires follow the server's order. Without its blocks nothing burns at all.
#[test]
fn fires_survive_reordering() {
    let content = Fixtures::bundled();
    let fires = content.fire.expect("fires");
    let mut blocks = content.blocks.codes();
    let mut items = content.items.codes();
    blocks[1..].reverse();
    // The items of blocks come before all others.
    let placed = content.items.iter();
    let placed = placed.take_while(|(_, def)| def.block.is_some()).count();
    items[..placed].reverse();
    items[placed..].reverse();
    let other = content.reordered(&blocks, &items).unwrap();
    let moved = other.fire.expect("fires");
    assert_ne!(moved.pit, fires.pit);
    let block = |id| content.blocks.def(id).unwrap().code.clone();
    let moved_block = |id| other.blocks.def(id).unwrap().code.clone();
    let item = |id| content.items.def(id).unwrap().code.clone();
    let moved_item = |id| other.items.def(id).unwrap().code.clone();
    let (oven, moved_oven) = (fires.oven.unwrap(), moved.oven.unwrap());
    let (pot, moved_pot) = (fires.pot.unwrap(), moved.pot.unwrap());
    let (brine, moved_brine) = (pot.brine.unwrap(), moved_pot.brine.unwrap());
    let kilns = (fires.kiln.unwrap(), moved.kiln.unwrap());
    let lamps = (fires.lamp.unwrap(), moved.lamp.unwrap());
    for (old, new) in [
        (fires.pit.cold, moved.pit.cold),
        (fires.pit.lit, moved.pit.lit),
        (oven.cold, moved_oven.cold),
        (oven.lit, moved_oven.lit),
        (fires.torch.lit, moved.torch.lit),
        (fires.torch.spent, moved.torch.spent),
        (lamps.0.lit, lamps.1.lit),
        (lamps.0.spent, lamps.1.spent),
        (kilns.0.lit, kilns.1.lit),
    ] {
        assert_eq!(block(old), moved_block(new));
    }
    for (old, new) in [
        (fires.ash.item.unwrap(), moved.ash.item.unwrap()),
        (fires.torch.item, moved.torch.item),
        (fires.torch.spent_item, moved.torch.spent_item),
        (fires.torch.stick.unwrap(), moved.torch.stick.unwrap()),
        (lamps.0.item, lamps.1.item),
        (lamps.0.spent_item, lamps.1.spent_item),
        (pot.filled, moved_pot.filled),
        (pot.empty, moved_pot.empty),
        (brine.pot, moved_brine.pot),
        (brine.salt, moved_brine.salt),
    ] {
        assert_eq!(item(old), moved_item(new));
    }
    let partial = content.reordered(&blocks[..1], &[]).unwrap();
    assert!(partial.fire.is_none());
    FireContent::try_from(&partial).unwrap_err();
}

/// A furnace for steel refuses doors of the wrong half, more goods than one stack holds, and
/// goods that keep their heat after one charge but not after another.
#[test]
fn retort_rules_fit_together() {
    let shipped = |changes: &[(&str, &str, Value)]| {
        Fixtures::shipped_with(changes)
            .map(|_| ())
            .map_err(|error| error.to_string())
    };
    shipped(&[]).unwrap();
    let batch = ("hearths/fire", "retort.batch", json!(1000));
    for (changes, expected) in [
        (
            vec![("hearths/fire", "retort.door", json!("furnace-door-upper"))],
            "the lower half of a shut door",
        ),
        (
            vec![("hearths/fire", "retort.door", json!("furnace-door-open"))],
            "the lower half of a shut door",
        ),
        (vec![batch], "no more than one stack"),
        (
            vec![("hearths/fire", "retort.charges.1.glows", json!(true))],
            "another charge makes the same",
        ),
        (
            vec![("recipes/clay-coat", "ingredients.0", {
                json!("copper-pickaxe-head")
            })],
            "only pieces of metal that water hardens",
        ),
        (
            vec![("recipes/salvage", "coats", json!(true))],
            "expected nothing but one tool beside it",
        ),
        (
            vec![("items/steel-pickaxe-head", "contains", Value::Null)],
            "only pieces of metal that water hardens",
        ),
    ] {
        let error = shipped(&changes).expect_err(expected);
        assert!(error.contains(expected), "{error}");
    }
}

/// The handbook lists a coat of clay for just those pieces that its recipe takes.
#[test]
fn coats_follow_their_recipe() {
    let only = (
        "recipes/clay-coat",
        "ingredients.0.tag",
        json!("steel-heads"),
    );
    for (changes, iron) in [(vec![], true), (vec![only], false)] {
        let content = Fixtures::shipped_with(&changes).unwrap();
        let ways = Ways::from(&content);
        for (code, expected) in [("iron", iron), ("steel", true)] {
            let head = format!("base:{code}-pickaxe-head");
            let head = content.items.id(&head).unwrap();
            let mut uses = ways.uses(head);
            assert_eq!(uses.any(|it| it.step == Step::Coat), expected);
        }
        let clay = content.items.id("base:fire-clay").unwrap();
        let coats = ways.uses(clay).filter(|it| it.step == Step::Coat);
        assert_eq!(coats.count(), 1);
    }
}

/// The coat in the handbook stays with its only piece when a server has its own order.
#[test]
fn coats_follow_negotiated_ids() {
    let only = json!("steel-pickaxe-head");
    let changes = [("recipes/clay-coat", "ingredients.0", only)];
    let local = Fixtures::shipped_with(&changes).unwrap();
    let [blocks, items] = Fixtures::turned(&local);
    let remote = local.reordered(&blocks, &items).unwrap();
    for content in [&local, &remote] {
        let ways = Ways::from(content);
        let coated = content
            .items
            .iter()
            .filter(|(id, _)| ways.uses(*id).any(|it| it.step == Step::Coat));
        let mut coated: Vec<_> = coated.map(|(_, it)| &*it.code).collect();
        coated.sort_unstable();
        assert_eq!(coated, ["base:fire-clay", "base:steel-pickaxe-head"]);
    }
}

/// A tool stays as fine as its head after a save, also when the recipe names the head by a tag
/// or gives the tool back beside something else. What nobody can wield never is.
#[test]
fn fine_tools_outlast_a_save() {
    let edge = json!(["steel-heads", "hardens", "scythe-edge"]);
    let tagged = [
        ("items/steel-scythe-blade", "tags", edge),
        (
            "recipes/steel-scythe",
            "keys.H",
            json!({"tag": "scythe-edge"}),
        ),
    ];
    let scythe = json!({"item": "steel-scythe", "count": 1});
    let beside = [
        ("recipes/steel-scythe", "output.item", json!("stick")),
        ("recipes/steel-scythe", "byproduct", scythe),
    ];
    // A finished tool can be a part of the next one.
    let again = [("recipes/steel-scythe", "keys.H", json!("steel-sickle"))];
    let twice = Temper::builder().tough(2).stress(2).build();
    let quality = Quality::Fine(twice);
    // A head on its way to a handle can live on in something that is no tool.
    let blade = json!({"code": "bound-blade", "texture": "item/rope"});
    let binding = json!({
        "ingredients": ["steel-scythe-blade", "rope"],
        "output": {"item": "bound-blade", "count": 1},
        "carries": "steel-scythe-blade",
    });
    let bound = [
        ("items/bound-blade", "", blade),
        ("recipes/bound-blade", "", binding),
        ("recipes/steel-scythe", "keys.H", json!("bound-blade")),
    ];
    // Even the same tool can come out of a recipe in two ways.
    let copied = json!({
        "ingredients": ["steel-scythe-blade", "steel-scythe"],
        "output": {"item": "steel-scythe", "count": 1},
        "byproduct": {"item": "steel-scythe", "count": 1},
        "carries": "steel-scythe",
    });
    let copied = [("recipes/steel-scythe", "", copied)];
    for changes in [&[][..], &tagged, &beside, &again, &bound, &copied] {
        let content = Fixtures::shipped_with(changes).unwrap();
        for (code, left) in [
            ("steel-scythe", quality),
            ("steel-bits", Quality::Forged),
            ("steel-shears", Quality::Forged),
            ("bound-blade", quality),
        ] {
            let Some(item) = content.items.id(&format!("base:{code}")) else {
                assert_eq!(code, "bound-blade");
                continue;
            };
            let fresh = ItemStack::fresh(item, 1, &content).unwrap();
            let mut bags = Inventory::default();
            bags.hotbar[0] = Some(fresh.of_quality(quality, &content));
            let saved = SavedInventory::from((&bags, &content));
            let back = saved.resolve(&content).hotbar[0].unwrap();
            assert_eq!(back.quality, left, "{code} of {changes:?}");
        }
    }
}
