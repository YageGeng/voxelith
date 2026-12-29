//! Rigid parts on joints and the keyframes that turn them, for travellers and animals alike.
use std::collections::HashMap;

use bevy::prelude::*;
use serde::Deserialize;
use typed_builder::TypedBuilder;
use voxelith_mesh::ChunkMeshData;

use crate::skin_box::SkinBox;

/// One part as a file describes it. `X` tells which figures have the part.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, bound = "X: Deserialize<'de>")]
pub(crate) struct PartFile<X> {
    pub(crate) name: String,
    #[serde(default)]
    parent: Option<String>,
    pivot: Vec3,
    #[serde(default)]
    rotation: Vec3,
    boxes: Vec<BoxFile>,
    #[serde(default = "Option::default")]
    pub(crate) only: Option<X>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BoxFile {
    from: Vec3,
    size: UVec3,
    uv: UVec2,
    #[serde(default)]
    inflate: f32,
}

/// One box around the joint of its part, in blocks.
pub(crate) struct Slab {
    pub(crate) skin: SkinBox,
    pub(crate) center: Vec3,
    pub(crate) half: Vec3,
}

/// One rigid part around its own joint.
#[derive(TypedBuilder)]
pub(crate) struct Part {
    pub(crate) name: String,
    /// The place of its parent among the parts, always before its own.
    #[builder(default)]
    pub(crate) parent: Option<usize>,
    /// In the units of the file, like every shift of a track.
    pivot: Vec3,
    /// The angles at rest, which every track adds to, and the same as a rotation.
    rotation: Vec3,
    pub(crate) rest: Quat,
    pub(crate) boxes: Vec<Slab>,
}

impl Part {
    /// Turn it by some angles away from its rest. Files add up angles, not rotations.
    pub(crate) fn turned(&self, degrees: Vec3) -> Quat {
        Skeleton::turn(self.rotation + degrees)
    }
}

/// How a figure is put together. A longer chain of joints takes no more than another entry in
/// the file.
pub(crate) struct Skeleton {
    pub(crate) parts: Vec<Part>,
    /// Blocks for each unit of the file.
    unit: f32,
    /// The side of the square sheet, in the units of the boxes.
    pub(crate) sheet: u32,
}

impl Skeleton {
    /// Resolve all names and refuse whatever would show up as a broken figure.
    pub(crate) fn link<X>(
        files: &[PartFile<X>],
        unit: f32,
        sheet: u32,
    ) -> Result<Self, String> {
        let mut places = HashMap::new();
        let mut parts = Vec::with_capacity(files.len());
        for part in files {
            let at =
                |field: &str| format!("parts.{}.{field}", part.name.as_str());
            for (field, it) in
                [("pivot", part.pivot), ("rotation", part.rotation)]
            {
                if !it.is_finite() {
                    return Err(format!("{}: is too large", at(field)));
                }
            }
            // A parent has to come first, which also rules out circles.
            let parent = part.parent.as_ref().map(|name| {
                places.get(name).copied().ok_or_else(|| {
                    format!("{}: no earlier part {name}", at("parent"))
                })
            });
            let boxes = part.boxes.iter().enumerate().map(|(i, it)| {
                if it.size.min_element() == 0 {
                    return Err(format!(
                        "{}: is flat",
                        at(&format!("boxes[{i}].size"))
                    ));
                }
                // The numbers of a broken file can be too large to add up.
                let skin = SkinBox {
                    origin: it.uv,
                    size: it.size,
                };
                let end = skin.end();
                if end.max_element() > sheet.into() {
                    return Err(format!(
                        "{}: ends at {end} on a sheet of {sheet}",
                        at(&format!("boxes[{i}].uv"))
                    ));
                }
                let half = it.size.as_vec3() / 2.;
                let grown = half + it.inflate;
                if !(it.from.is_finite()
                    && grown.is_finite()
                    && grown.min_element() > 0.)
                {
                    let field = at(&format!("boxes[{i}]"));
                    return Err(format!("{field}: needs a place and a size"));
                }
                Ok(Slab {
                    skin,
                    center: (it.from + half) * unit,
                    half: grown * unit,
                })
            });
            parts.push(
                Part::builder()
                    .name(part.name.clone())
                    .parent(parent.transpose()?)
                    .pivot(part.pivot)
                    .rotation(part.rotation)
                    .rest(Self::turn(part.rotation))
                    .boxes(boxes.collect::<Result<_, _>>()?)
                    .build(),
            );
            if places.insert(part.name.clone(), places.len()).is_some() {
                return Err(format!("{}: appears twice", at("name")));
            }
        }
        Ok(Self { parts, unit, sheet })
    }

    /// Find a part by its name.
    pub(crate) fn place(&self, name: &str) -> Option<usize> {
        self.parts.iter().position(|part| part.name == name)
    }

    /// Turn a joint by the angles of a file.
    pub(crate) fn turn(degrees: Vec3) -> Quat {
        let [x, y, z] = degrees.to_array().map(f32::to_radians);
        Quat::from_euler(EulerRot::YXZ, y, x, z)
    }

    /// Place a part relative to its parent, shifted by some units of the file.
    pub(crate) fn joint(
        &self,
        part: &Part,
        shift: Vec3,
        rotation: Quat,
    ) -> Transform {
        Transform::from_translation((part.pivot + shift) * self.unit)
            .with_rotation(rotation)
    }

    /// Build the boxes of one part around its joint. Their light comes with each figure.
    pub(crate) fn mesh(&self, part: &Part) -> ChunkMeshData {
        let mut data = ChunkMeshData::default();
        for slab in &part.boxes {
            self.wrap(slab, (slab.center, slab.half), &mut data);
        }
        data
    }

    /// Measure a box from its middle to its sides as if it neither shrank nor grew.
    pub(crate) fn plain(&self, slab: &Slab) -> Vec3 {
        slab.skin.size.as_vec3() * 0.5 * self.unit
    }

    /// Wrap the pictures of a box around a center, however large it is there.
    pub(crate) fn wrap(
        &self,
        slab: &Slab,
        place: (Vec3, Vec3),
        data: &mut ChunkMeshData,
    ) {
        slab.skin.append(data, place, self.sheet as f32, [0; 2]);
    }
}

/// How one part leaves its rest pose during one clip, at moments from zero to one.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Track {
    #[serde(default)]
    pub(crate) rotation: Vec<(f32, Vec3)>,
    #[serde(default)]
    pub(crate) position: Vec<(f32, Vec3)>,
}

impl Track {
    /// Blend the two frames around a moment. The outermost ones last to the ends.
    pub(crate) fn at(frames: &[(f32, Vec3)], moment: f32) -> Vec3 {
        let next = frames.partition_point(|(time, _)| *time <= moment);
        let before = next.checked_sub(1).and_then(|i| frames.get(i));
        match (before, frames.get(next)) {
            (Some((start, a)), Some((end, b))) => {
                a.lerp(*b, (moment - start) / (end - start))
            },
            (Some((_, only)), None) | (None, Some((_, only))) => *only,
            (None, None) => Vec3::ZERO,
        }
    }

    /// Refuse moments out of order, which would never show, and places beyond all numbers.
    pub(crate) fn check(&self, name: &str) -> Result<(), String> {
        for frames in [&self.rotation, &self.position] {
            if !frames.is_sorted_by(|(a, _), (b, _)| a < b)
                || frames.iter().any(|(it, _)| !(0. ..=1.).contains(it))
            {
                return Err(format!(
                    "tracks.{name}: moments must rise from 0 to 1"
                ));
            }
            if !frames.iter().all(|(_, it)| it.is_finite()) {
                return Err(format!("tracks.{name}: a number is too large"));
            }
        }
        Ok(())
    }
}
