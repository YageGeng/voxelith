//! Boxes of a block: collision, coverage and decoration.
use glam::{dvec3, ivec3};
use serde_json::json;
use voxelith_core::{Aabb, BlockPos, BlockShape, Face, ShapeBox};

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
