//! Cell-local geometry shared by content, collision and picking.
use glam::DVec3;
use serde::Deserialize;

use crate::{Aabb, BlockPos, Face, content::TextureName};

/// Integer sixteenths keep shared faces exact even near the world border.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShapeBox {
    pub min: [u8; 3],
    pub max: [u8; 3],
}

impl ShapeBox {
    pub const FULL: Self = Self {
        min: [0; 3],
        max: [16; 3],
    };

    /// Share exact cell-boundary tests between light coverage and face culling.
    pub fn flush(&self, face: Face) -> bool {
        match face {
            Face::Up => self.max[1] == 16,
            Face::Down => self.min[1] == 0,
            Face::North => self.min[2] == 0,
            Face::South => self.max[2] == 16,
            Face::East => self.max[0] == 16,
            Face::West => self.min[0] == 0,
        }
    }

    /// Bound every dimension before turning coordinates into bit offsets.
    fn is_valid(&self) -> bool {
        self.min
            .into_iter()
            .zip(self.max)
            .all(|(lo, hi)| lo < hi && hi <= 16)
    }

    /// Translate a local box directly into double-precision world coordinates.
    pub fn to_aabb(&self, pos: BlockPos) -> Aabb {
        let origin = pos.0.as_dvec3();
        Aabb {
            min: origin + DVec3::from_array(self.min.map(f64::from)) / 16.,
            max: origin + DVec3::from_array(self.max.map(f64::from)) / 16.,
        }
    }
}

/// Keep the pack syntax separate so only a string can name a built-in shape.
#[derive(Deserialize)]
#[serde(
    untagged,
    deny_unknown_fields,
    expecting = "cube or an object with shape.boxes containing six integers per box"
)]
enum ShapeData {
    Name(String),
    Boxes { boxes: Vec<PartFile> },
}

/// Decorative planes render without raising the floor or intercepting clicks.
#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum PartFile {
    Plain([u8; 6]),
    Detailed {
        #[serde(rename = "box")]
        bounds: [u8; 6],
        texture: Option<TextureName>,
        #[serde(default)]
        no_collision: bool,
    },
}

/// Separate pack-relative overrides from geometry before resolving PNG paths.
#[derive(Deserialize)]
#[serde(try_from = "ShapeData")]
pub(crate) struct ShapeFile {
    pub shape: BlockShape,
    pub textures: Box<[Option<TextureName>]>,
}

impl Default for ShapeFile {
    /// An implicit cube inherits all six block textures.
    fn default() -> Self {
        Self {
            shape: BlockShape::Cube,
            textures: Box::new([None]),
        }
    }
}

/// A union of boxes, canonicalized when no overrides need the original parts.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum BlockShape {
    #[default]
    Cube,
    Boxes(ValidatedBoxes),
}

/// Only the pack decoder can create partial geometry with a matching face mask.
#[derive(Clone, Debug, PartialEq, Eq, typed_builder::TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub struct ValidatedBoxes {
    parts: Vec<ShapeBox>,
    covered: u8,
    no_collision: u8,
    full: bool,
}

impl TryFrom<ShapeData> for ShapeFile {
    type Error = String;

    /// Validate every box before checking coverage, even after a full box.
    fn try_from(data: ShapeData) -> Result<Self, Self::Error> {
        let boxes = match data {
            ShapeData::Name(name) if name == "cube" => {
                return Ok(Self::default());
            },
            ShapeData::Name(name) => {
                return Err(format!("unknown shape {name}"));
            },
            ShapeData::Boxes { boxes } => boxes,
        };
        if boxes.len() > BlockShape::MAX_BOXES {
            return Err(format!(
                "shape.boxes allows at most {} boxes",
                BlockShape::MAX_BOXES
            ));
        }
        let mut parts = Vec::with_capacity(boxes.len());
        let mut textures = Vec::with_capacity(boxes.len());
        // Each part owns one bit in the collision mask.
        const { assert!(BlockShape::MAX_BOXES <= u8::BITS as usize) };
        let mut no_collision = 0;
        for (i, data) in boxes.into_iter().enumerate() {
            let (bounds, texture) = match data {
                PartFile::Plain(bounds) => (bounds, None),
                PartFile::Detailed {
                    bounds,
                    texture,
                    no_collision: decorative,
                } => {
                    if decorative {
                        no_collision |= 1 << i;
                    }
                    (bounds, texture)
                },
            };
            textures.push(texture);
            let [x0, y0, z0, x1, y1, z1] = bounds;
            let part = ShapeBox {
                min: [x0, y0, z0],
                max: [x1, y1, z1],
            };
            if !part.is_valid() {
                return Err(format!(
                    "shape.boxes[{i}] requires 0 <= min < max <= 16 on every axis"
                ));
            }
            parts.push(part);
        }
        // One occupancy grid resolves both complete unions and all six boundary masks.
        let mut rows = [[0_u16; 16]; 16];
        for part in &parts {
            let [x, y, z] = part.min.map(usize::from);
            let [end_x, end_y, end_z] = part.max.map(usize::from);
            let mask = (u16::MAX << x) & (u16::MAX >> (16 - end_x));
            for layer in rows.iter_mut().take(end_y).skip(y) {
                for row in layer.iter_mut().take(end_z).skip(z) {
                    *row |= mask;
                }
            }
        }
        // Canonicalizing a textured union would lose its box-to-texture mapping.
        let full = rows == [[u16::MAX; 16]; 16];
        if full && no_collision == 0 && textures.iter().all(Option::is_none) {
            return Ok(Self::default());
        }
        let mut covered = 0;
        for face in Face::ALL {
            let full = match face {
                Face::Up => rows[15] == [u16::MAX; 16],
                Face::Down => rows[0] == [u16::MAX; 16],
                Face::North => rows.iter().all(|row| row[0] == u16::MAX),
                Face::South => rows.iter().all(|row| row[15] == u16::MAX),
                Face::East => {
                    rows.iter().flatten().all(|row| row & 0x8000 != 0)
                },
                Face::West => rows.iter().flatten().all(|row| row & 1 != 0),
            };
            if full {
                covered |= 1 << face as u8;
            }
        }
        Ok(Self {
            shape: BlockShape::Boxes(
                ValidatedBoxes::builder()
                    .parts(parts)
                    .covered(covered)
                    .no_collision(no_collision)
                    .full(full)
                    .build(),
            ),
            textures: textures.into_boxed_slice(),
        })
    }
}

impl BlockShape {
    pub const MAX_BOXES: usize = 8;
    /// Exposed fluid geometry and eye immersion share this height.
    pub const FLUID_SURFACE: f32 = 14.0 / 16.0;

    /// Material boundaries can preserve the geometry of a full union.
    pub fn is_full(&self) -> bool {
        match self {
            Self::Cube => true,
            Self::Boxes(parts) => parts.full,
        }
    }

    /// Exclude decorative parts from both physics and picking, regardless of block solidity.
    pub fn collision_boxes(&self) -> impl Iterator<Item = &ShapeBox> {
        let skip = match self {
            Self::Cube => 0,
            Self::Boxes(parts) => parts.no_collision,
        };
        self.boxes()
            .iter()
            .enumerate()
            .filter_map(move |(i, part)| (skip & (1 << i) == 0).then_some(part))
    }

    /// Return the precomputed boundary mask in Face::ALL order.
    pub fn covered_faces(&self) -> u8 {
        match self {
            Self::Cube => 0b11_1111,
            Self::Boxes(parts) => parts.covered,
        }
    }

    /// Borrow local geometry without allocating a box list for cubes.
    pub fn boxes(&self) -> &[ShapeBox] {
        match self {
            Self::Cube => &[ShapeBox::FULL],
            Self::Boxes(parts) => &parts.parts,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only the literal cube name and an object of integer tuples are valid.
    #[test]
    fn strict_shape_schema() {
        assert_eq!(
            serde_json::from_str::<ShapeFile>(r#""cube""#)
                .expect("cube")
                .shape,
            BlockShape::Cube
        );
        for json in [
            r#""slab""#,
            r#"{"cube":null}"#,
            r#"{"boxes":[[0,0,0,16,8,16]],"extra":true}"#,
            r#"{"boxes":[[-1,0,0,16,8,16]]}"#,
            r#"{"boxes":[[0,0,0,16,8.5,16]]}"#,
            r#"{"boxes":[[0,0,0,16,8]]}"#,
            r#"{"boxes":[[0,0,0,16,16,16],[8,0,0,7,16,16]]}"#,
            r#"[[[0,0,0,16,8,16]]]"#,
        ] {
            assert!(serde_json::from_str::<ShapeFile>(json).is_err(), "{json}");
        }
    }
}
