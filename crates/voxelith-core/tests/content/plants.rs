//! Plants: where they stand, what holds them and how two halves belong together.
use std::collections::HashSet;

use glam::{DVec3, ivec3};
use serde_json::{Value, json};
use voxelith_core::{
    Aabb, BlockId, BlockPos, BlockShape, BlockSupport, CellState, Content,
    Face, Partner, Ray, RayHit, Regrowth, RenderLayer, ShapeBox,
};

use super::Fixtures;

impl Fixtures {
    /// Add a single plant, a forward-referenced pair and thin snow to the stone pack.
    pub(super) fn plants() -> tempfile::TempDir {
        let dir = Self::crafting();
        image::RgbaImage::new(4, 8)
            .save(dir.path().join("test/textures/leaf.png"))
            .expect("write plant texture");
        Self::write(&dir, "models/leaf", Self::card());
        // Give the upper a conflicting list to prove the pair takes priority.
        let stone = json!({"below": ["test:andesite"]});
        for (code, bounds, support, models) in [
            ("plant", [2, 0, 2, 14, 10, 14], json!("below"), vec!["leaf"]),
            (
                "plant-lower",
                [0, 0, 0, 16, 16, 16],
                json!("below"),
                vec!["leaf"],
            ),
            ("plant-upper", [2, 0, 2, 14, 12, 14], stone, vec![]),
        ] {
            let block = json!({
                "shape": {"plant": bounds}, "solid": false,
                "replaceable": true, "support": support, "no_item": true,
                "models": models
            });
            Self::write_block(&dir, code, block);
        }
        let upper = json!({"block": "plant-upper", "at": "up"});
        Self::change(&dir, "blocks/plant-lower", "state.partner", upper);
        let snow = json!({
            "solid": true, "buries": true, "textures": {"all": "rock"},
            "shape": {"boxes": [[0, 0, 0, 16, 2, 16]]}
        });
        Self::write_block(&dir, "snow", snow);
        dir
    }

    /// Exercise hanging and selective plants against different supporting faces.
    fn attachments() -> Content {
        let dir = Self::plants();
        for (code, mut block) in [
            ("sand", json!({"solid": true})),
            ("soil", json!({"solid": true})),
            ("leaves", json!({"solid": true, "render": "cutout"})),
            (
                "shelf",
                json!({
                    "solid": true, "shape": {"boxes": [[0, 8, 0, 16, 16, 16]]}
                }),
            ),
            (
                "vine",
                json!({
                    "solid": false, "shape": {"plant": [2, 0, 2, 14, 16, 14]},
                    "replaceable": true, "models": ["leaf"],
                    "support": "above"
                }),
            ),
            // Both codes sort after the referencing file, including a non-solid.
            (
                "bush",
                json!({
                    "solid": false, "shape": {"plant": [2, 0, 2, 14, 10, 14]},
                    "replaceable": true, "models": ["leaf"],
                    "support": {"below": ["test:sand", "test:vine"]}
                }),
            ),
        ] {
            // All blocks look alike to isolate the attachment rule.
            let fields = block.as_object_mut().expect("block object");
            if !fields.contains_key("models") {
                let textures = json!({"all": "rock"});
                fields.insert("textures".into(), textures);
            }
            Self::write_block(&dir, code, block);
        }
        Self::content(dir.path()).expect("load attachments")
    }

    /// Build the shape of an ordinary plant on the ground.
    fn plant_shape(bounds: ShapeBox) -> BlockShape {
        BlockShape::Plant {
            bounds,
            floating: false,
        }
    }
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
    assert_eq!(def.shape, Fixtures::plant_shape(bounds));
    // Its cards need the foliage layer, whatever the block file says.
    assert_eq!(def.art.render, RenderLayer::Foliage);
    assert!(!def.shape.is_full());
    assert_eq!(def.shape.covered_faces(), 0);
    assert_eq!(def.shape.boxes(), &[bounds]);
    assert!(def.shape.collision_boxes().eq([&bounds]));
    assert_eq!(def.art.part_textures.as_ref(), &[None]);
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
    let content = Fixtures::content(dir.path()).unwrap();
    let local = &content.blocks;
    let mut codes = local.codes();
    codes.swap(
        usize::from(local.id("test:plant-lower").unwrap().0),
        usize::from(local.id("test:plant-upper").unwrap().0),
    );
    let reordered = Fixtures::negotiated(&content, &codes).unwrap();
    assert_eq!(reordered.codes(), codes);
    for reg in [local, &reordered] {
        let lower_id = reg.id("test:plant-lower").unwrap();
        let upper_id = reg.id("test:plant-upper").unwrap();
        let lower = reg.def(lower_id).unwrap();
        let upper = reg.def(upper_id).unwrap();
        let partner = |block, side| Some(Partner { block, side });
        assert_eq!(lower.partner(), partner(upper_id, Face::Up));
        assert_eq!(upper.partner(), partner(lower_id, Face::Down));
        assert!(lower.buriable());
        assert!(!upper.buriable());
        assert!(!lower.shape.is_full());
        assert_eq!(lower.shape.covered_faces(), 0);
    }
    // A partial table must drop links to an absent partner to avoid stale IDs.
    for kept in ["test:plant-lower", "test:plant-upper"] {
        let codes = ["core:air", kept, "test:andesite"].map(String::from);
        let partial = Fixtures::negotiated(&content, &codes).unwrap();
        let kept_id = partial.id(kept).unwrap();
        let def = partial.def(kept_id).unwrap();
        assert_eq!(def.partner(), None);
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
    let reg = Fixtures::attachments().blocks;
    let id = |code| reg.id(code).unwrap();
    let support = |code| &Fixtures::block(&reg, code).support;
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
        let reg = Fixtures::negotiated(&local, &codes).unwrap();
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
    for (codes, key) in [
        (vec!["test:andesite", "test:missing"], "support.below[1]"),
        (vec!["andesite"], "support.below[0]"),
        (vec![], "support.below"),
    ] {
        let block = json!({
            "code": "bush", "solid": false, "textures": {"all": "rock"},
            "support": {"below": codes}
        });
        Fixtures::write(&dir, "blocks/bush", &block);
        Fixtures::rejected(&dir, "blocks/bush", key, &[]);
    }
}

/// Distinguish solid faces, exact block lists, hanging chains and paired plants.
#[test]
fn is_attached_by_kind() {
    let reg = Fixtures::attachments().blocks;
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
    let reg = Fixtures::attachments().blocks;
    for (code, expected) in [
        ("test:plant", true),
        ("test:bush", true),
        ("test:vine", false),
        ("test:plant-lower", true),
        ("test:plant-upper", false),
    ] {
        let plant = Fixtures::block(&reg, code);
        assert_eq!(plant.buriable(), expected, "{code}");
    }
    // A cube can require ground without being a plant.
    let mut cube = Fixtures::block(&reg, "test:andesite").clone();
    cube.support = Some(BlockSupport::Below);
    assert!(!cube.buriable());
}

/// Report the offending target and source field for all invalid upper references.
#[test]
fn upper_errors_rejected() {
    let dir = Fixtures::plants();
    // Blocks link in the order of their codes, so the shipped pair comes second.
    for (upper, blamed) in [
        ("missing", "another-lower"),
        ("andesite", "another-lower"),
        ("another-lower", "another-lower"),
        ("plant-upper", "plant-lower"),
    ] {
        let block = json!({
            "code": "another-lower", "solid": false,
            "state": {"partner": {"block": upper, "at": "up"}},
            "shape": {"plant": [2, 0, 2, 14, 16, 14]}, "models": ["leaf"]
        });
        Fixtures::write(&dir, "blocks/another-lower", &block);
        let file = format!("blocks/{blamed}");
        let target = format!("test:{upper}");
        Fixtures::rejected(&dir, &file, "state.partner", &[&target]);
    }
}

/// A player could put down an upper half with an item of its own without the lower one.
#[test]
fn upper_with_item_rejected() {
    let dir = Fixtures::plants();
    Fixtures::change(&dir, "blocks/plant-upper", "no_item", false);
    let words = ["test:plant-upper", "item"];
    Fixtures::rejected(&dir, "blocks/plant-lower", "state.partner", &words);
}

/// A block with both roles would start a chain of halves or a cycle.
#[test]
fn upper_pairs_reject_chains_and_cycles() {
    for target in ["plant", "plant-lower"] {
        let dir = Fixtures::plants();
        let half = json!({"block": target, "at": "up"});
        Fixtures::change(&dir, "blocks/plant-upper", "state.partner", half);
        // An upper half has no models, so only the pairing can fail.
        let half = format!("blocks/{target}");
        Fixtures::change(&dir, &half, "models", json!([]));
        let words = ["test:plant-upper", "both"];
        Fixtures::rejected(&dir, "blocks/plant-upper", "state.partner", &words);
    }
}

/// A plant has a selection box only and cannot declare a solid collision shape.
#[test]
fn solid_plant_rejected() {
    let dir = Fixtures::plants();
    Fixtures::change(&dir, "blocks/plant", "solid", true);
    Fixtures::rejected(&dir, "blocks/plant", "solid", &["plant"]);
}

impl Fixtures {
    /// Let the tall plant of the test pack leave a stub.
    fn stubs() -> tempfile::TempDir {
        let dir = Self::plants();
        let stub = json!({
            "shape": {"plant": [2, 0, 2, 14, 4, 14]}, "solid": false,
            "replaceable": true, "support": "below", "no_item": true,
            "models": ["leaf"],
            "plant": {"regrows": {"into": "plant-lower", "days": [2, 3]}}
        });
        Self::write_block(&dir, "plant-cut", stub);
        Self::change(&dir, "blocks/plant-lower", "plant.cut_into", "plant-cut");
        dir
    }
}

/// A plant and its stub name each other and suit the same places.
#[test]
fn stubs_and_plants_name_each_other() {
    let blocks = Fixtures::load(Fixtures::stubs().path()).expect("stubs");
    let id = |code| blocks.id(code).expect(code);
    let growth = Regrowth {
        into: id("test:plant-lower"),
        days: [2., 3.],
        withers_into: None,
    };
    let stub = Fixtures::block(&blocks, "test:plant-cut");
    assert_eq!(stub.regrows(), Some(growth));
    let plant = Fixtures::block(&blocks, "test:plant-lower");
    assert_eq!(
        plant.plant.as_ref().unwrap().cut_into,
        Some(id("test:plant-cut"))
    );

    let days = |days: Value| json!({"into": "plant-lower", "days": days});
    let (stub, plant) = ("blocks/plant-cut", "blocks/plant-lower");
    for (file, field, value, place) in [
        (
            stub,
            "plant.regrows",
            days(json!([3, 2])),
            "plant.regrows.days",
        ),
        (
            stub,
            "plant.regrows",
            days(json!([0, 2])),
            "plant.regrows.days",
        ),
        (
            stub,
            "plant.regrows",
            days(json!([-1, 2])),
            "plant.regrows.days",
        ),
        (stub, "plant.regrows", Value::Null, "plant.cut_into"),
        (stub, "support", "above".into(), "plant.cut_into"),
        (stub, "water", "holds".into(), "plant.cut_into"),
        (
            stub,
            "plant.regrows",
            json!({"into": "plant", "days": [2, 3]}),
            "plant.regrows.into",
        ),
        (plant, "plant.cut_into", Value::Null, "plant.regrows.into"),
        (
            plant,
            "plant.cut_into",
            "plant".into(),
            "plant.regrows.into",
        ),
        (plant, "plant.cut_into", "missing".into(), "plant.cut_into"),
    ] {
        let dir = Fixtures::stubs();
        Fixtures::change(&dir, file, field, value.clone());
        let error = Fixtures::load(dir.path()).expect_err("invalid stub");
        let error = error.to_string();
        assert!(
            error.contains(&format!("at {place}: ")),
            "{file} {field} {value}: {error}"
        );
    }
}

/// Every stub takes between the shortest and the longest time, and rarely the same.
#[test]
fn stubs_come_back_one_after_another() {
    let growth = Regrowth {
        into: BlockId(1),
        days: [2., 3.],
        withers_into: None,
    };
    let cut = 870_u32;
    let mut hours = HashSet::new();
    let mut quarters = [0; 4];
    for x in -16..16 {
        for z in -16..16 {
            let pos = BlockPos(ivec3(x, 95, z));
            let due = growth.due(pos, cut);
            assert_eq!(due, growth.due(pos, cut));
            let days = (due - f64::from(cut)) / 24.;
            assert!((2. ..=3.).contains(&days), "{days}");
            let past = [2.25, 2.5, 2.75].iter().filter(|&&at| days >= at);
            quarters[past.count()] += 1;
            hours.insert(due.to_bits());
        }
    }
    assert!(hours.len() > 1000, "{} different times", hours.len());
    assert!(quarters.iter().all(|&count| count > 200), "{quarters:?}");
    // The same place takes another time after the next cut.
    let pos = BlockPos(ivec3(1, 95, 1));
    let wait = |cut| growth.due(pos, cut) - f64::from(cut);
    assert_ne!(wait(cut), wait(cut + 72));
}
