//! Boxes of a block: collision, coverage and decoration.
use glam::{DVec3, IVec3, dvec3, ivec3};
use serde_json::json;
use voxelith_core::{
    Aabb, BlockPos, BlockShape, ContentError, Face, ShapeBox, Work,
};

use super::Fixtures;

impl Fixtures {
    /// Exercise union tests through the same validated decoder as content packs.
    pub(super) fn shape(parts: &[ShapeBox]) -> BlockShape {
        let boxes: Vec<_> = parts
            .iter()
            .map(|part| [part.min, part.max].concat())
            .collect();
        let dir = Self::crafting();
        let block = json!({"code":"rock","solid":true,"textures":{"all":"rock"},"shape":{"boxes":boxes}});
        Self::write(&dir, "blocks/rock", block);
        let blocks = Self::load(dir.path()).expect("load shape fixture");
        Self::block(&blocks, "test:rock").shape.clone()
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
    let pos = BlockPos(ivec3(-29_000_000, 5, 4));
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
            max: min + dvec3(1., 0.5, 1.)
        }]
    );
}

/// Reject degenerate, out-of-cell and excessive boxes with pack context.
#[test]
fn box_bounds_validated() {
    for name in ["flat", "oversize", "too_many"] {
        let file = format!("blocks/{name}");
        Fixtures::rejected(name, &file, "shape", &["shape.boxes"]);
    }
}

/// Overlapping boxes can fill a cell, but duplicate volume cannot fill a gap.
#[test]
fn full_boxes_equivalent_to_cube() {
    let reg = Fixtures::load("layers").unwrap();
    let full = &Fixtures::block(&reg, "test:full").shape;
    assert_eq!(full, &BlockShape::Cube);
    assert!(Fixtures::shape(&[ShapeBox::FULL]).is_full());
    let slab = ShapeBox {
        min: [0; 3],
        max: [16, 8, 16],
    };
    assert!(!Fixtures::shape(&[slab, slab]).is_full());
}

/// Only a completely covered boundary blocks light, even for a union of boxes.
#[test]
fn covered_faces_of_slab_and_snow_layer() {
    let reg = Fixtures::base();
    let down = 1 << Face::Down as u8;
    for code in ["base:slab-planks", "base:snow-layer-3"] {
        let shape = &Fixtures::block(&reg, code).shape;
        assert_eq!(shape.covered_faces(), down, "{code}");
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
    let down = 1 << Face::Down as u8;
    for (height, decoration_y, covered, full) in [
        (8, 15, down, false),
        (8, 8, down, false),
        (16, 15, 0b11_1111, true),
    ] {
        let block = json!({
            "code": "rock", "solid": true, "textures": {"all": "rock"},
            "shape": {"boxes": [
                [0, 0, 0, 16, height, 16],
                {"box": [0, decoration_y, 0, 16, 16, 16], "no_collision": true}
            ]}
        });
        Fixtures::write(&dir, "blocks/rock", &block);
        let blocks = Fixtures::load(dir.path()).unwrap();
        let rock = Fixtures::block(&blocks, "test:rock");
        assert!(matches!(rock.shape, BlockShape::Boxes(_)));
        assert_eq!(rock.shape.boxes().len(), 2);
        assert_eq!(rock.shape.covered_faces(), covered);
        assert_eq!(rock.shape.is_full(), full);
        assert_eq!(rock.supports(), full);
    }
}

/// Everything that a player can aim at has boxes, whether or not a body could pass.
#[test]
fn aims_stop_at_plants_and_blanks() {
    let content = Fixtures::bundled();
    let id = |code: &str| content.blocks.id(code).expect(code);
    let pos = BlockPos(ivec3(3, 40, -5));
    let below = BlockPos(pos.0 - IVec3::Y);
    let boxes = |blank, cells: &[(BlockPos, &str)]| {
        let cell = |at| {
            let found = cells.iter().find(|(there, _)| *there == at);
            found.map(|(_, code)| id(code).into())
        };
        let mut out = Vec::new();
        let owner = content.selection_boxes(pos, blank, cell, &mut out);
        (owner, out)
    };
    // Bodies pass through high grass, but neither the crosshair nor a stab does.
    let grass = id("base:grass-tall");
    assert!(!content.blocks.def(grass).unwrap().solid);
    let (owner, parts) = boxes(None, &[(pos, "base:grass-tall")]);
    assert_eq!((owner, parts.is_empty()), (pos, false));
    for empty in ["core:air", "base:water-fresh"] {
        assert_eq!(boxes(None, &[(pos, empty)]), (pos, vec![]), "{empty}");
    }
    assert_eq!(boxes(None, &[]), (pos, vec![]));
    // The water below a pad shows the pad, exactly where its own cell does.
    let above = BlockPos(pos.0 + IVec3::Y);
    let (owner, seen) =
        boxes(None, &[(pos, "base:water-fresh"), (above, "base:lily-pad")]);
    assert_eq!(owner, above);
    let (_, stored) =
        boxes(None, &[(below, "base:water-fresh"), (pos, "base:lily-pad")]);
    let raised: Vec<_> =
        seen.iter().map(|part| part.translated(-DVec3::Y)).collect();
    assert_eq!(raised, stored);
    // A blank with a chosen piece shows the work so far instead of the raw block.
    let (block, pattern) = content
        .blocks
        .iter()
        .find_map(|(id, def)| {
            let pattern = content.patterns.of(id).next()?;
            (def.work() == Some(Work::Clay)).then_some((def, pattern))
        })
        .expect("clay with a pattern");
    let cells = [(pos, block.code.as_str())];
    let blank = pattern.start();
    let worked = pattern.bounds(&blank).to_aabb(pos);
    assert_eq!(boxes(Some(blank), &cells), (pos, vec![worked]));
    assert_ne!(boxes(None, &cells).1, [worked]);
}

/// Leaving the shape out means a cube for every rule that asks about it. Only a stone blank
/// has another shape of its own, and must not name any.
#[test]
fn an_omitted_shape_is_a_cube() {
    let rejected = |fields: &serde_json::Value, shape: Option<&str>| {
        let dir = Fixtures::crafting();
        let mut block = json!({"solid": true, "textures": {"all": "rock"}});
        let own = block.as_object_mut().unwrap();
        own.extend(fields.as_object().unwrap().clone());
        own.extend(shape.map(|it| ("shape".to_owned(), it.into())));
        Fixtures::write_block(&dir, "block", block);
        let error = Fixtures::load(dir.path()).err()?;
        let ContentError::Invalid { path, reason, .. } = error else {
            panic!("{fields}: {error}");
        };
        Some((path, reason))
    };
    for (fields, field) in [
        (json!({}), None),
        (json!({"craft": {"fertility": "medium"}}), None),
        (json!({"craft": {"soil": 4}}), None),
        (json!({"state": {"facing": true}}), None),
        (json!({"container": {"slots": 9}}), None),
        (json!({"becomes": {"into": "block", "days": [1, 2]}}), None),
        (json!({"water": "holds"}), Some("water")),
        (json!({"tags": ["potted"]}), Some("tags")),
        (json!({"craft": {"work": "clay"}}), Some("shape")),
        (
            json!({"state": {"connects": "a", "arms": {"boxes": [[7, 0, 0, 9, 16, 7]]}}}),
            Some("state.arms"),
        ),
        // The craft is checked before the looks, and both of them before the cell.
        (
            json!({
                "water": "holds", "tags": ["potted"], "random_rotation": true,
                "craft": {"fertility": "medium", "soil": 4},
                "state": {"facing": true}
            }),
            Some("craft.fertility"),
        ),
        (
            json!({
                "water": "holds", "tags": ["potted"], "random_rotation": true,
                "state": {"facing": true}
            }),
            Some("state.facing"),
        ),
    ] {
        let omitted = rejected(&fields, None);
        assert_eq!(
            omitted.as_ref().map(|(path, _)| &**path),
            field,
            "{fields}"
        );
        assert_eq!(rejected(&fields, Some("cube")), omitted, "{fields}");
    }
    let blank = json!({"craft": {"work": "knapping"}, "no_item": true});
    let named = rejected(&blank, Some("cube")).unwrap();
    assert_eq!(named.0, "shape");
}
