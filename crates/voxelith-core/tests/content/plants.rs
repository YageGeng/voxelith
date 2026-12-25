//! Plants: where they stand, what holds them and how two halves belong together.
use glam::{DVec3, ivec3};
use serde_json::{Value, json};
use voxelith_core::{
    Aabb, BlockId, BlockPos, BlockRegistry, BlockShape, BlockSupport,
    CellState, Face, Ray, RayHit, RenderLayer, ShapeBox,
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
        Self::change(&dir, "blocks/plant-lower", "upper", "plant-upper");
        let snow = json!({
            "solid": true, "buries": true, "textures": {"all": "rock"},
            "shape": {"boxes": [[0, 0, 0, 16, 2, 16]]}
        });
        Self::write_block(&dir, "snow", snow);
        dir
    }

    /// Exercise hanging and selective plants against different supporting faces.
    fn attachments() -> BlockRegistry {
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
        Self::load(dir.path()).expect("load attachments")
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
            "code": "another-lower", "upper": upper, "solid": false,
            "shape": {"plant": [2, 0, 2, 14, 16, 14]}, "models": ["leaf"]
        });
        Fixtures::write(&dir, "blocks/another-lower", &block);
        let file = format!("blocks/{blamed}");
        let target = format!("test:{upper}");
        Fixtures::rejected(&dir, &file, "upper", &[&target]);
    }
}

/// Unsupported upper halves would float after their lower half disappears.
#[test]
fn upper_without_support_rejected() {
    let dir = Fixtures::plants();
    // An absent attachment must be diagnosed at the declaring lower half.
    Fixtures::change(&dir, "blocks/plant-upper", "support", Value::Null);
    let words = ["test:plant-upper", "support"];
    Fixtures::rejected(&dir, "blocks/plant-lower", "upper", &words);
}

/// A block with both roles would start a chain of halves or a cycle.
#[test]
fn upper_pairs_reject_chains_and_cycles() {
    for target in ["plant", "plant-lower"] {
        let dir = Fixtures::plants();
        Fixtures::change(&dir, "blocks/plant-upper", "upper", target);
        // An upper half has no models, so only the pairing can fail.
        let half = format!("blocks/{target}");
        Fixtures::change(&dir, &half, "models", json!([]));
        let words = ["test:plant-upper", "both"];
        Fixtures::rejected(&dir, "blocks/plant-upper", "upper", &words);
    }
}

/// A plant has a selection box only and cannot declare a solid collision shape.
#[test]
fn solid_plant_rejected() {
    let dir = Fixtures::plants();
    Fixtures::change(&dir, "blocks/plant", "solid", true);
    Fixtures::rejected(&dir, "blocks/plant", "solid", &["plant"]);
}
