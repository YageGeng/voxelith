//! The skeleton of the traveller with the sheet around it, and the sleeves before the eye.
use std::{fs, path::Path};

use bevy::prelude::*;
use image::RgbaImage;
use serde::{Deserialize, de::IgnoredAny};
use typed_builder::TypedBuilder;
use voxelith_core::Content;
use voxelith_mesh::ChunkMeshData;

use super::{Side, motion::Motions};
use crate::{
    atlas::PixelArt,
    render::Terrain,
    skeleton::{PartFile, Skeleton},
};

/// The whole file. The first box of a part is its skin, and all others are clothes.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TravelerFile {
    /// Blocks for each unit of all lengths.
    unit: f32,
    /// The side of the sheet in units.
    sheet: u32,
    parts: Vec<PartFile<IgnoredAny>>,
}

/// How the traveller is built and moves. The files of the packs say both.
#[derive(TypedBuilder)]
pub(crate) struct Traveler {
    pub(super) skeleton: Skeleton,
    pub(super) motions: Motions,
    /// The places of both hands, which hold things.
    pub(super) hands: [usize; 2],
    /// Half of the height of the head with its hair, in blocks.
    pub(super) head: f32,
}

impl Traveler {
    const MODEL: &'static str = "base/models/traveler.json";
    /// Pixels of the sheet for each unit.
    const TEXELS: u32 = 2;
    const LARGEST: u32 = 4096;
    /// The parts that make up one arm before the eye, from the shoulder on.
    const ARM: [&'static str; 3] = ["upper_arm", "forearm", "hand"];
    /// The arm before the eye is thicker than that of the body, and ends in this place below
    /// the shoulder of the right side.
    const SLEEVE: Vec3 = Vec3::new(5. / 3., 5. / 3., 1.25);
    const WRIST: Vec3 = Vec3::new(0.05625, -0.5625, 0.);

    /// Read the skeleton and all motions that the packs have for it.
    pub(super) fn load(root: &Path, content: &Content) -> Result<Self, String> {
        let path = root.join(Self::MODEL);
        let at = |reason: String| format!("{}: {reason}", path.display());
        let text = fs::read(&path).map_err(|err| at(err.to_string()))?;
        let file: TravelerFile =
            serde_json::from_slice(&text).map_err(|err| at(err.to_string()))?;
        if !(file.unit > 0. && file.unit <= 1.) {
            return Err(at("unit: must lie between 0 and 1".into()));
        }
        if let Some(part) = file.parts.iter().find(|it| it.only.is_some()) {
            let name = &part.name;
            return Err(at(format!("parts.{name}.only: all of them have it")));
        }
        // Larger sheets than this fit on no graphics card.
        if !(1..=Self::LARGEST).contains(&file.sheet) {
            let most = Self::LARGEST;
            return Err(at(format!("sheet: must lie between 1 and {most}")));
        }
        let skeleton =
            Skeleton::link(&file.parts, file.unit, file.sheet).map_err(at)?;
        let place = |name: &str| {
            let place = skeleton.place(name);
            place.ok_or_else(|| at(format!("parts: no part {name}")))
        };
        for side in Side::ALL {
            for part in Self::ARM {
                place(&side.part(part))?;
            }
        }
        let hands = [
            place(&Side::Right.part("hand"))?,
            place(&Side::Left.part("hand"))?,
        ];
        let boxes = skeleton.parts.get(place("head")?);
        let boxes = boxes.into_iter().flat_map(|part| &part.boxes);
        let head = boxes.map(|it| it.half.y).fold(0., f32::max);
        let motions = Motions::load(&content.motions, &skeleton)?;
        Ok(Self::builder()
            .skeleton(skeleton)
            .motions(motions)
            .hands(hands)
            .head(head)
            .build())
    }

    /// Upload one mesh for every part, in the order of the skeleton.
    pub(super) fn upload(
        &self,
        meshes: &mut Assets<Mesh>,
    ) -> Vec<Handle<Mesh>> {
        let parts = self.skeleton.parts.iter();
        let parts = parts.map(|part| Terrain::mesh(self.skeleton.mesh(part)));
        parts.map(|mesh| meshes.add(mesh)).collect()
    }

    /// Build one straight arm for the view from its own eyes, ending in the hand.
    pub(super) fn sleeve(&self, side: Side) -> ChunkMeshData {
        let parts = Self::ARM.map(|name| {
            let place = self.skeleton.place(&side.part(name));
            place.and_then(|i| self.skeleton.parts.get(i))
        });
        let mut joint = Vec3::ZERO;
        let mut slabs = Vec::new();
        for (i, part) in parts.into_iter().flatten().enumerate() {
            // The arm starts at the shoulder, wherever that is.
            if i > 0 {
                let own = self.skeleton.joint(part, Vec3::ZERO, part.rest);
                joint += own.translation;
            }
            slabs.extend(part.boxes.iter().enumerate().map(|(layer, it)| {
                // This arm never bends, so its skin needs no steps at the joints.
                let half = if layer == 0 {
                    self.skeleton.plain(it)
                } else {
                    it.half
                };
                (it, it.center + joint, half)
            }));
        }
        // Clothes reach a little farther than the skin of the hand, where the arm ends.
        let hand = self.skeleton.parts.get(side.select(self.hands));
        let palm = hand.and_then(|part| part.boxes.first());
        let end = palm
            .map_or(0., |it| joint.y + it.center.y - self.skeleton.plain(it).y);
        let wrist = Self::WRIST * side.mirror();
        let mut data = ChunkMeshData::default();
        for (slab, center, half) in slabs {
            let center = (center - Vec3::Y * end) * Self::SLEEVE + wrist;
            let place = (center, half * Self::SLEEVE);
            self.skeleton.wrap(slab, place, &mut data);
        }
        data
    }

    /// Reject invalid artwork at boot before a save is opened or a material is published.
    ///
    /// The skin has to be opaque, but a garment leaves out what it does not cover.
    pub(super) fn load_sheet(
        &self,
        path: &Path,
        garment: bool,
    ) -> Result<RgbaImage, String> {
        let pixels = PixelArt::open(path)?.into_rgba8();
        let side = self.skeleton.sheet * Self::TEXELS;
        if pixels.dimensions() != (side, side) {
            return Err(format!(
                "{}: expected a {side}x{side} skin",
                path.display()
            ));
        }
        // Empty regions of the unfolded sheet do not belong to either layer.
        for part in &self.skeleton.parts {
            for (layer, it) in part.boxes.iter().enumerate() {
                for (_, rect) in it.skin.faces() {
                    let [min, max] =
                        [rect.min, rect.max].map(|it| it * Self::TEXELS);
                    for y in min.y..max.y {
                        for x in min.x..max.x {
                            let alpha = pixels.get_pixel(x, y).0[3];
                            let open = (layer > 0 || garment) && alpha == 0;
                            if alpha != 255 && !open {
                                return Err(format!(
                                    "{}: invalid skin alpha at ({x}, {y})",
                                    path.display()
                                ));
                            }
                        }
                    }
                }
            }
        }
        Ok(pixels)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use voxelith_core::BlockRegistry;
    use voxelith_protocol::PlayerPose;

    use super::*;
    use crate::tests::Harness;

    /// The figure stands on its feet, is as tall as the body that the world knows, and its
    /// hands reach the middle of the thighs.
    #[test]
    fn the_figure_is_as_tall_as_the_player() {
        let traveler = Harness::wardrobe().traveler;
        let mut joints: Vec<Vec3> = Vec::new();
        let mut spans = Vec::new();
        for part in &traveler.skeleton.parts {
            let own = traveler.skeleton.joint(part, Vec3::ZERO, part.rest);
            let above = part.parent.map_or(Vec3::ZERO, |i| joints[i]);
            joints.push(above + own.translation);
            let skin = &part.boxes[0];
            let middle = joints[joints.len() - 1] + skin.center;
            spans.push([middle.y - skin.half.y, middle.y + skin.half.y]);
        }
        let low = spans.iter().map(|it| it[0]).fold(f32::MAX, f32::min);
        let high = spans.iter().map(|it| it[1]).fold(f32::MIN, f32::max);
        assert!(low.abs() < 0.005, "{low}");
        assert!((high - PlayerPose::HEIGHT as f32).abs() < 0.005, "{high}");
        let hand = spans[traveler.hands[0]][0];
        let hip = joints[traveler.skeleton.place("thigh_r").unwrap()].y;
        let knee = joints[traveler.skeleton.place("shin_r").unwrap()].y;
        assert!((hand - hip.midpoint(knee)).abs() < 0.05, "{hand}");
    }

    /// Numbers that no figure can have are named with their place.
    #[test]
    fn impossible_skeletons_are_refused() {
        let bundled = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let text = fs::read_to_string(bundled.join(Traveler::MODEL)).unwrap();
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(Traveler::MODEL);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        for (at, value, expected) in [
            ("/parts/0/pivot", json!([0, 1e99, 0]), "parts.hips.pivot"),
            ("/parts/0/boxes/0/from", json!([1e99, 0, 0]), "boxes[0]"),
            ("/parts/0/boxes/0/inflate", json!(-2), "boxes[0]"),
            ("/sheet", json!(2_147_483_776_u32), "sheet"),
            ("/unit", json!(0), "unit"),
            ("/parts/3/name", json!("skull"), "no part head"),
        ] {
            let mut file: serde_json::Value =
                serde_json::from_str(&text).unwrap();
            *file.pointer_mut(at).unwrap() = value;
            fs::write(&path, file.to_string()).unwrap();
            let content = Harness::pack();
            let error = Traveler::load(root.path(), &content).err().unwrap();
            assert!(error.contains("traveler.json: "), "{at}: {error}");
            assert!(error.contains(expected), "{at}: {error}");
        }
    }

    /// Hands have one color without fingers, and the arm before the eye ends in one.
    #[test]
    fn block_hands_have_no_finger_details() {
        let traveler = Harness::wardrobe().traveler;
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let skin = root.join("base/textures/entity/traveler.png");
        let skin = traveler.load_sheet(&skin, false).unwrap();
        for hand in traveler.hands {
            let slab = &traveler.skeleton.parts[hand].boxes[0];
            let texels = slab.skin.faces().into_iter().flat_map(|(_, rect)| {
                let [min, max] =
                    [rect.min, rect.max].map(|it| it * Traveler::TEXELS);
                (min.y..max.y).flat_map(move |y| {
                    (min.x..max.x).map(move |x| UVec2::new(x, y))
                })
            });
            let colors: Vec<_> =
                texels.map(|at| *skin.get_pixel(at.x, at.y)).collect();
            assert!(colors.iter().all(|it| *it == colors[0]));
        }
        for side in Side::ALL {
            let sleeve = traveler.sleeve(side).positions;
            let end = sleeve.iter().map(|it| it[1]).fold(f32::MAX, f32::min);
            assert!((-0.6..-0.55).contains(&end), "{end}");
            let widest = sleeve.iter().map(|it| it[0].abs());
            let widest = widest.fold(0., f32::max);
            assert!((0.16..0.2).contains(&widest), "{widest}");
        }
    }
}
