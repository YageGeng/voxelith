//! Cell-local geometry shared by content, collision and picking.
use std::sync::Arc;

use glam::{DVec3, U8Vec3};
use serde::Deserialize;

use crate::{Aabb, BlockPos, Face, Facing, SplitMix64, content::TextureName};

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

    /// Enclose this box together with another one.
    pub(crate) fn union(self, other: Self) -> Self {
        Self {
            min: U8Vec3::from(self.min).min(other.min.into()).into(),
            max: U8Vec3::from(self.max).max(other.max.into()).into(),
        }
    }

    /// Turn the box about the middle of its cell, from north to `facing`.
    pub fn turned(self, facing: Facing) -> Self {
        (0..facing as u8).fold(self, |Self { min, max }, _| {
            let [x0, y0, z0] = min;
            let [x1, y1, z1] = max;
            Self {
                min: [16 - z1, y0, x0],
                max: [16 - z0, y1, x1],
            }
        })
    }

    /// List all six sides, each with the whole box behind it.
    pub fn faces(&self) -> [VoxelFace; 6] {
        Face::ALL.map(|face| VoxelFace {
            face,
            bounds: *self,
        })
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

impl From<[u8; 3]> for ShapeBox {
    /// Bound the place of a single voxel.
    fn from(min: [u8; 3]) -> Self {
        Self {
            min,
            max: min.map(|at| at + 1),
        }
    }
}

impl TryFrom<[u8; 6]> for ShapeBox {
    type Error = &'static str;

    /// Validate plant selection bounds and ordinary box parts in the same units.
    fn try_from(
        [x0, y0, z0, x1, y1, z1]: [u8; 6],
    ) -> Result<Self, Self::Error> {
        let min = [x0, y0, z0];
        let max = [x1, y1, z1];
        if min.into_iter().zip(max).all(|(lo, hi)| lo < hi && hi <= 16) {
            Ok(Self { min, max })
        } else {
            Err("requires 0 <= min < max <= 16 on every axis")
        }
    }
}

/// A rectangle on the outside of a box or of a shape made of voxels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoxelFace {
    pub face: Face,
    /// The voxels behind the rectangle.
    pub bounds: ShapeBox,
}

/// Geometry syntax is shared, but each source has its own paths and texture errors.
#[derive(Clone, Copy)]
pub(crate) enum ModelKind {
    Block,
    /// The part of a block that reaches out to a neighbour.
    Arms,
    /// The part of a block that closes a side without a neighbour.
    Ends,
    Item,
}

impl ModelKind {
    /// Report the declaring field consistently for bounds, plant and texture failures.
    pub(crate) fn field(self) -> &'static str {
        match self {
            Self::Block => "shape",
            Self::Arms => "state.arms",
            Self::Ends => "state.ends",
            Self::Item => "model",
        }
    }
}

/// Keep the pack syntax separate so only a string can name a built-in shape.
#[derive(Deserialize)]
#[serde(
    untagged,
    deny_unknown_fields,
    expecting = "cube, plant with six integers, boxes with six integers per box, or pattern with the name of a clay pattern and optional boxes"
)]
enum ShapeData {
    Name(String),
    Plant {
        plant: [u8; 6],
    },
    Pattern {
        pattern: String,
        #[serde(default)]
        boxes: Vec<PartFile>,
    },
    Boxes {
        boxes: Vec<PartFile>,
    },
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
    /// The clay pattern that this shape still has to be molded from.
    pub pattern: Option<String>,
}

impl Default for ShapeFile {
    /// An implicit cube inherits all six block textures.
    fn default() -> Self {
        Self {
            shape: BlockShape::Cube,
            textures: Box::new([None]),
            pattern: None,
        }
    }
}

/// Cell-local geometry shared by rendering, collision, picking and face culling.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum BlockShape {
    #[default]
    Cube,
    /// A plant shows only its models, while the bounds control picking.
    /// Even full-cell bounds never turn a plant into a cube.
    Plant {
        bounds: ShapeBox,
        /// Whether the plant follows the waterline of the liquid below it.
        floating: bool,
    },
    Boxes(ValidatedBoxes),
    /// A finished piece of clay, whose walls are too fine for boxes.
    ///
    /// Players collide with its bounds and aim at them, as if it had no hollow.
    Pattern {
        bounds: ShapeBox,
        faces: Arc<[VoxelFace]>,
        /// Whatever else the block shows, such as soil inside a pot.
        extra: ValidatedBoxes,
    },
}

/// Only the pack decoder can create partial geometry with a matching face mask.
#[derive(Clone, Debug, PartialEq, Eq, typed_builder::TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub struct ValidatedBoxes {
    parts: Vec<ShapeBox>,
    covered: u8,
    no_collision: u16,
    full: bool,
}

impl ValidatedBoxes {
    /// Find the faces that checked parts seal together.
    ///
    /// Parts without collision cannot seal a face or fill a gap in the solid union.
    fn new(parts: Vec<ShapeBox>, no_collision: u16) -> Self {
        const FULL: u16 = u16::MAX;
        // One occupancy grid resolves both complete unions and all six boundary masks.
        let mut rows = [[0_u16; 16]; 16];
        for (i, part) in parts.iter().enumerate() {
            if no_collision & (1 << i) != 0 {
                continue;
            }
            let [x, y, z] = part.min.map(usize::from);
            let [end_x, end_y, end_z] = part.max.map(usize::from);
            let mask = (FULL << x) & (FULL >> (16 - end_x));
            for layer in rows.iter_mut().take(end_y).skip(y) {
                for row in layer.iter_mut().take(end_z).skip(z) {
                    *row |= mask;
                }
            }
        }
        let mut covered = 0;
        for face in Face::ALL {
            let sealed = match face {
                Face::Up => rows[15] == [FULL; 16],
                Face::Down => rows[0] == [FULL; 16],
                Face::North => rows.iter().all(|row| row[0] == FULL),
                Face::South => rows.iter().all(|row| row[15] == FULL),
                Face::East => {
                    rows.iter().flatten().all(|row| row & 0x8000 != 0)
                },
                Face::West => rows.iter().flatten().all(|row| row & 1 != 0),
            };
            covered |= u8::from(sealed) << face as u8;
        }
        Self::builder()
            .parts(parts)
            .covered(covered)
            .no_collision(no_collision)
            .full(rows == [[FULL; 16]; 16])
            .build()
    }
}

impl TryFrom<ShapeData> for ShapeFile {
    type Error = String;

    /// Keep the original block field in diagnostics for implicit and explicit shapes.
    fn try_from(data: ShapeData) -> Result<Self, Self::Error> {
        Self::decode(data, ModelKind::Block)
    }
}

impl From<ShapeBox> for ShapeFile {
    /// Fix the geometry of a block whose rules depend on it.
    fn from(ShapeBox { min, max }: ShapeBox) -> Self {
        let [x0, y0, z0] = min;
        let [x1, y1, z1] = max;
        let boxes = vec![PartFile::Plain([x0, y0, z0, x1, y1, z1])];
        Self::decode(ShapeData::Boxes { boxes }, ModelKind::Block)
            .expect("bounds inside one cell")
    }
}

impl ShapeFile {
    /// Decode the same geometry under the item file's actual field name.
    pub(crate) fn deserialize_model<'de, D: serde::Deserializer<'de>>(
        de: D,
    ) -> Result<Option<Self>, D::Error> {
        Option::<ShapeData>::deserialize(de)?
            .map(|data| Self::decode(data, ModelKind::Item))
            .transpose()
            .map_err(serde::de::Error::custom)
    }

    /// Validate every box before checking coverage, even after a full box.
    fn decode(data: ShapeData, kind: ModelKind) -> Result<Self, String> {
        let field = kind.field();
        let (boxes, pattern) = match data {
            ShapeData::Name(name) if name == "cube" => {
                return Ok(Self::default());
            },
            ShapeData::Name(name) => {
                return Err(format!("unknown shape {name}"));
            },
            // Items have no models of their own to show in place of the bounds.
            ShapeData::Plant { .. } if matches!(kind, ModelKind::Item) => {
                return Err(format!("{field}.plant is only valid for blocks"));
            },
            ShapeData::Pattern { .. } if matches!(kind, ModelKind::Item) => {
                return Err(format!(
                    "{field}.pattern is only valid for blocks"
                ));
            },
            ShapeData::Plant { plant } => {
                // Plants never enter the occupancy grid. Their support decides
                // later whether they float.
                let bounds = ShapeBox::try_from(plant)
                    .map_err(|reason| format!("{field}.plant {reason}"))?;
                return Ok(Self {
                    shape: BlockShape::Plant {
                        bounds,
                        floating: false,
                    },
                    ..Self::default()
                });
            },
            ShapeData::Boxes { boxes } => (boxes, None),
            ShapeData::Pattern { pattern, boxes } => (boxes, Some(pattern)),
        };
        if boxes.len() > BlockShape::MAX_BOXES {
            return Err(format!(
                "{field}.boxes allows at most {} boxes",
                BlockShape::MAX_BOXES
            ));
        }
        let mut parts = Vec::with_capacity(boxes.len());
        let mut textures = Vec::with_capacity(boxes.len());
        // Each part owns one bit in the collision mask.
        const { assert!(BlockShape::MAX_BOXES <= u16::BITS as usize) };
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
            // Keep the original part index when shared bounds validation fails.
            let part = ShapeBox::try_from(bounds)
                .map_err(|reason| format!("{field}.boxes[{i}] {reason}"))?;
            parts.push(part);
        }
        let boxes = ValidatedBoxes::new(parts, no_collision);
        let shape = if pattern.is_some() {
            // Only the block loader knows the pattern, so it completes this shape.
            BlockShape::Pattern {
                bounds: ShapeBox::FULL,
                faces: Arc::new([]),
                extra: boxes,
            }
        } else if boxes.full
            && no_collision == 0
            // Canonicalizing a textured union would lose its box-to-texture mapping.
            && textures.iter().all(Option::is_none)
        {
            return Ok(Self::default());
        } else {
            BlockShape::Boxes(boxes)
        };
        Ok(Self {
            shape,
            textures: textures.into_boxed_slice(),
            pattern,
        })
    }
}

impl BlockShape {
    pub const MAX_BOXES: usize = 16;
    /// Exposed fluid geometry and eye immersion share this height.
    pub const FLUID_SURFACE: f32 = 14.0 / 16.0;

    /// Give a shape with a pattern the outside of its layers.
    pub(crate) fn mold(&mut self, outside: Vec<VoxelFace>) {
        if let Self::Pattern { bounds, faces, .. } = self {
            *bounds = outside
                .iter()
                .map(|face| face.bounds)
                .reduce(ShapeBox::union)
                .expect("no layer is empty");
            *faces = outside.into();
        }
    }

    /// Turn each piece and put their boxes into one cell, in the given order.
    ///
    /// The pieces have at most [`Self::MAX_BOXES`] boxes together. Plants and patterns
    /// have none to turn.
    pub(crate) fn assembled(pieces: &[(&Self, Facing)]) -> Self {
        if let [(Self::Cube, _)] = pieces {
            return Self::Cube;
        }
        let mut parts = Vec::new();
        let mut no_collision = 0;
        for &(piece, facing) in pieces {
            if let Self::Boxes(boxes) = piece {
                no_collision |= boxes.no_collision << parts.len();
                parts
                    .extend(boxes.parts.iter().map(|part| part.turned(facing)));
            }
        }
        Self::Boxes(ValidatedBoxes::new(parts, no_collision))
    }

    /// List the rectangles of a pattern. Other shapes consist of boxes alone.
    pub fn faces(&self) -> &[VoxelFace] {
        match self {
            Self::Pattern { faces, .. } => faces,
            _ => &[],
        }
    }

    /// Lower floating geometry only over liquid, keeping its normal height on ice.
    pub fn fluid_offset(&self, liquid_below: impl FnOnce() -> bool) -> f32 {
        // Avoid a neighbour lookup for the overwhelmingly common fixed shapes.
        if matches!(self, Self::Plant { floating: true, .. }) && liquid_below()
        {
            Self::FLUID_SURFACE - 1.
        } else {
            0.
        }
    }

    /// Identify blocks that show only their models.
    pub const fn is_plant(&self) -> bool {
        matches!(self, Self::Plant { .. })
    }

    /// Shift plants by up to a quarter block per axis, keeping both halves aligned.
    pub fn offset(&self, pos: BlockPos) -> DVec3 {
        if !self.is_plant() {
            return DVec3::ZERO;
        }
        // Preserve both signed bit patterns and omit height and world seed.
        let x = u64::from(pos.0.x.cast_unsigned());
        let z = u64::from(pos.0.z.cast_unsigned());
        let bits = SplitMix64((x << 32) | z).draw();
        let shift = |n: u64| ((n & 0xf) as f64 / 15.0 - 0.5) * 0.5;
        DVec3::new(shift(bits), 0., shift(bits >> 4))
    }

    /// Material boundaries can preserve the geometry of a full union.
    pub fn is_full(&self) -> bool {
        match self {
            Self::Cube => true,
            Self::Plant { .. } | Self::Pattern { .. } => false,
            Self::Boxes(parts) => parts.full,
        }
    }

    /// Exclude decorative parts from both physics and picking, regardless of block solidity.
    pub fn collision_boxes(&self) -> impl Iterator<Item = &ShapeBox> {
        let (boxes, skip) = match self {
            // Picking needs the plant's box even though non-solid blocks skip physics.
            Self::Cube | Self::Plant { .. } => (self.boxes(), 0),
            Self::Boxes(parts) => (self.boxes(), parts.no_collision),
            Self::Pattern { bounds, .. } => (std::slice::from_ref(bounds), 0),
        };
        boxes
            .iter()
            .enumerate()
            .filter_map(move |(i, part)| (skip & (1 << i) == 0).then_some(part))
    }

    /// Yield nonempty world-space selection boxes after applying the shape offset
    /// and clipping to the owning cell. Rendering keeps the full offset.
    pub fn selection_aabbs(&self, pos: BlockPos) -> impl Iterator<Item = Aabb> {
        // Ray traversal only visits the owner while inside its half-open cell.
        let origin = pos.0.as_dvec3();
        let offset = self.offset(pos);
        self.collision_boxes().filter_map(move |part| {
            let mut bounds = part.to_aabb(pos).translated(offset);
            bounds.min = bounds.min.max(origin);
            bounds.max = bounds.max.min(origin + DVec3::ONE);
            bounds.min.cmplt(bounds.max).all().then_some(bounds)
        })
    }

    /// Return the precomputed boundary mask in Face::ALL order.
    pub fn covered_faces(&self) -> u8 {
        match self {
            Self::Cube => 0b11_1111,
            // Selection bounds cannot occlude a neighbouring face.
            Self::Plant { .. } | Self::Pattern { .. } => 0,
            Self::Boxes(parts) => parts.covered,
        }
    }

    /// Borrow local geometry without allocating a box list for single-box shapes.
    ///
    /// A pattern shows its faces besides these boxes.
    pub fn boxes(&self) -> &[ShapeBox] {
        match self {
            Self::Cube => &[ShapeBox::FULL],
            Self::Plant { bounds, .. } => std::slice::from_ref(bounds),
            Self::Boxes(parts) | Self::Pattern { extra: parts, .. } => {
                &parts.parts
            },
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
            // A plant has exactly one valid box and no competing shape keys.
            r#"{"plant":[0,0,0,16,0,16]}"#,
            r#"{"plant":[0,0,8,16,16,7]}"#,
            r#"{"plant":[0,0,0,17,16,16]}"#,
            r#"{"plant":[0,0,0,16,16]}"#,
            r#"{"plant":[0,0,0,16,16,16],"boxes":[]}"#,
            r#"[[[0,0,0,16,8,16]]]"#,
        ] {
            assert!(serde_json::from_str::<ShapeFile>(json).is_err(), "{json}");
        }
    }
}
