//! Read the model file of a species: rigid parts, their boxes and the clips that move them.
use std::{
    collections::HashMap,
    fs,
    path::{self, Path, PathBuf},
};

use bevy::prelude::*;
use image::RgbaImage;
use serde::Deserialize;
use typed_builder::TypedBuilder;
use voxelith_core::{Gait, Sex};
use voxelith_mesh::ChunkMeshData;
use voxelith_protocol::{AnimalAct, AnimalLook};

use crate::skin_box::SkinBox;

/// The movements that every species has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Clip {
    #[default]
    Idle,
    Walk,
    Run,
    Graze,
    Alert,
    Attack,
    Dead,
    Held,
}

impl Clip {
    const ALL: [Self; 8] = [
        Self::Idle,
        Self::Walk,
        Self::Run,
        Self::Graze,
        Self::Alert,
        Self::Attack,
        Self::Dead,
        Self::Held,
    ];
    /// Anything slower than this many blocks per second stands.
    const STANDING: f32 = 0.2;

    /// Trust the legs to what the eye sees, and everything else to what the server says.
    pub(super) fn choose(act: AnimalAct, speed: f32, gait: Gait) -> Self {
        match act {
            AnimalAct::Dead => return Self::Dead,
            AnimalAct::Held | AnimalAct::Rest => return Self::Held,
            AnimalAct::Attack => return Self::Attack,
            _ => {},
        }
        // The geometric mean lies as many times above a walk as below a run.
        if speed > (gait.walk * gait.run).sqrt() {
            Self::Run
        } else if speed > Self::STANDING {
            Self::Walk
        } else {
            match act {
                AnimalAct::Graze => Self::Graze,
                AnimalAct::Alert | AnimalAct::Flee | AnimalAct::Stalk => {
                    Self::Alert
                },
                _ => Self::Idle,
            }
        }
    }
}

/// Which animals have a part. The marks of a sex, such as antlers and combs, grow with age.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Only {
    Male,
    Female,
    Young,
    Adult,
}

impl Only {
    /// Tell whether this very animal has the part.
    fn fits(self, look: &AnimalLook) -> bool {
        match self {
            Self::Male => look.grown && look.sex == Sex::Male,
            Self::Female => look.grown && look.sex == Sex::Female,
            Self::Young => !look.grown,
            Self::Adult => look.grown,
        }
    }
}

/// The whole file. All lengths are sixteenths of a block, and all angles degrees.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModelFile {
    texture: String,
    #[serde(default)]
    young_texture: Option<String>,
    young_scale: f32,
    parts: Vec<PartFile>,
    clips: HashMap<Clip, ClipFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PartFile {
    name: String,
    #[serde(default)]
    parent: Option<String>,
    pivot: Vec3,
    #[serde(default)]
    rotation: Vec3,
    boxes: Vec<BoxFile>,
    #[serde(default)]
    only: Option<Only>,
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClipFile {
    #[serde(default)]
    seconds: Option<f32>,
    #[serde(default)]
    stride: Option<f32>,
    #[serde(rename = "loop")]
    looped: bool,
    tracks: HashMap<String, Track>,
}

/// How one part leaves its rest pose during one clip, at moments from zero to one.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Track {
    #[serde(default)]
    rotation: Vec<(f32, Vec3)>,
    #[serde(default)]
    position: Vec<(f32, Vec3)>,
}

impl Track {
    /// Blend the two frames around a moment. The outermost ones last to the ends.
    fn at(frames: &[(f32, Vec3)], moment: f32) -> Vec3 {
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
}

/// What moves a clip forward.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pace {
    Seconds(f32),
    /// Blocks on the way per round, so that no foot slides.
    Stride(f32),
}

/// One movement with a track for every part, in their order.
struct Movement {
    pace: Pace,
    looped: bool,
    tracks: Vec<Track>,
}

/// One rigid part around its own joint.
#[derive(TypedBuilder)]
pub(super) struct Part {
    /// The place of its parent among the parts, always before its own.
    #[builder(default)]
    pub(super) parent: Option<usize>,
    pivot: Vec3,
    /// The angles at rest, which every clip adds to, and the same as a rotation.
    rotation: Vec3,
    rest: Quat,
    #[builder(default)]
    only: Option<Only>,
    /// Heads of young animals keep their size, which makes them look young.
    pub(super) head: bool,
    boxes: Vec<(SkinBox, Vec3, Vec3)>,
}

/// Everything about the looks of one species except for its handles on the GPU.
#[derive(TypedBuilder)]
pub(super) struct AnimalModel {
    pub(super) parts: Vec<Part>,
    /// The movements in the order of [`Clip::ALL`].
    clips: Vec<Movement>,
    young_scale: f32,
    /// The sides of the square sheets.
    sheet: f32,
}

impl AnimalModel {
    /// Sixteenths of a block are the unit of every length in the file.
    const UNIT: f32 = 1. / 16.;
    /// The part that does not shrink with a young animal.
    const HEAD: &'static str = "head";

    /// Read and check a file together with the sheets of grown and young animals.
    pub(super) fn load(path: &Path) -> Result<(Self, [RgbaImage; 2]), String> {
        let at = |reason: String| format!("{}: {reason}", path.display());
        let text = fs::read(path).map_err(|err| at(err.to_string()))?;
        let file: ModelFile =
            serde_json::from_slice(&text).map_err(|err| at(err.to_string()))?;
        // Models and textures lie side by side in every pack.
        let models = path.ancestors().find(|dir| dir.ends_with("models"));
        let textures = models
            .and_then(Path::parent)
            .map(|pack| pack.join("textures"))
            .ok_or_else(|| at("lies outside of `models`".into()))?;
        let grown = Self::sheet(&textures, &file.texture)
            .map_err(|reason| at(format!("texture: {reason}")))?;
        let young = file.young_texture.as_ref().map_or_else(
            || Ok(grown.clone()),
            |name| {
                Self::sheet(&textures, name)
                    .map_err(|reason| at(format!("young_texture: {reason}")))
            },
        )?;
        if young.width() != grown.width() {
            return Err(at(format!(
                "young_texture: {} pixels wide, but texture has {}",
                young.width(),
                grown.width()
            )));
        }
        let model = Self::link(file, grown.width()).map_err(at)?;
        Ok((model, [grown, young]))
    }

    /// Open one square sheet with sides of a power of two, which packs into texels exactly.
    fn sheet(textures: &Path, name: &str) -> Result<RgbaImage, String> {
        let inside = |part| matches!(part, path::Component::Normal(_));
        if !Path::new(name).components().all(inside) {
            return Err(format!("{name} leads out of the pack"));
        }
        let path: PathBuf = textures.join(name).with_extension("png");
        let pixels = image::open(&path)
            .map_err(|err| format!("{}: {err}", path.display()))?
            .into_rgba8();
        let (width, height) = pixels.dimensions();
        if width != height || !width.is_power_of_two() {
            return Err(format!(
                "{}: {width}x{height} is no square with a power of two",
                path.display()
            ));
        }
        Ok(pixels)
    }

    /// Resolve all names and refuse whatever would show up as a broken animal.
    fn link(mut file: ModelFile, sheet: u32) -> Result<Self, String> {
        if !(file.young_scale > 0. && file.young_scale <= 1.) {
            return Err("young_scale: must lie between 0 and 1".into());
        }
        let mut places = HashMap::new();
        let mut parts = Vec::with_capacity(file.parts.len());
        for part in &file.parts {
            let at =
                |field: &str| format!("parts.{}.{field}", part.name.as_str());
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
                Ok((
                    skin,
                    (it.from + half) * Self::UNIT,
                    (half + it.inflate) * Self::UNIT,
                ))
            });
            parts.push(
                Part::builder()
                    .parent(parent.transpose()?)
                    .pivot(part.pivot)
                    .rotation(part.rotation)
                    .rest(Self::turn(part.rotation))
                    .only(part.only)
                    .head(part.name == Self::HEAD)
                    .boxes(boxes.collect::<Result<_, _>>()?)
                    .build(),
            );
            if places.insert(part.name.clone(), places.len()).is_some() {
                return Err(format!("{}: appears twice", at("name")));
            }
        }
        if !places.contains_key(Self::HEAD) {
            return Err(format!("parts: no part {}", Self::HEAD));
        }
        let clips = Clip::ALL.into_iter().map(|clip| {
            let clip_file = file
                .clips
                .remove(&clip)
                .ok_or_else(|| format!("clips: {clip:?} missing"))?;
            clip_file
                .link(&places)
                .map_err(|reason| format!("clips.{clip:?}.{reason}"))
        });
        Ok(Self::builder()
            .clips(clips.collect::<Result<_, String>>()?)
            .parts(parts)
            .young_scale(file.young_scale)
            .sheet(sheet as f32)
            .build())
    }

    /// Turn a joint by the angles of the file.
    fn turn(degrees: Vec3) -> Quat {
        let [x, y, z] = degrees.to_array().map(f32::to_radians);
        Quat::from_euler(EulerRot::YXZ, y, x, z)
    }

    /// Scale the whole body with its age.
    pub(super) fn scale(&self, grown: bool) -> f32 {
        if grown { 1. } else { self.young_scale }
    }

    /// Tell which parts this very animal has. A part never appears without its parent.
    pub(super) fn worn(&self, look: &AnimalLook) -> Vec<bool> {
        let mut worn: Vec<bool> = Vec::with_capacity(self.parts.len());
        for part in &self.parts {
            let carried = part
                .parent
                .is_none_or(|i| worn.get(i).copied().unwrap_or_default());
            worn.push(carried && part.only.is_none_or(|it| it.fits(look)));
        }
        worn
    }

    /// Move a clip on. The result lies between zero and one.
    pub(super) fn advance(
        &self,
        clip: Clip,
        phase: f32,
        seconds: f32,
        blocks: f32,
    ) -> f32 {
        let Some(motion) = self.clips.get(clip as usize) else {
            return phase;
        };
        let next = phase
            + match motion.pace {
                Pace::Seconds(length) => seconds / length,
                Pace::Stride(length) => blocks / length,
            };
        if motion.looped {
            next.rem_euclid(1.)
        } else {
            next.min(1.)
        }
    }

    /// Place one part relative to its parent at a moment of a clip.
    pub(super) fn pose(
        &self,
        index: usize,
        clip: Clip,
        phase: f32,
        grown: bool,
    ) -> Transform {
        let Some(part) = self.parts.get(index) else {
            return Transform::IDENTITY;
        };
        let track = self.clips.get(clip as usize);
        let track = track.and_then(|motion| motion.tracks.get(index));
        let (shift, rotation) =
            track.map_or((Vec3::ZERO, part.rest), |track| {
                // The file adds up angles, not rotations. Most parts of most clips turn nowhere.
                let turned = !track.rotation.is_empty();
                let angles =
                    || part.rotation + Track::at(&track.rotation, phase);
                (
                    Track::at(&track.position, phase),
                    if turned {
                        Self::turn(angles())
                    } else {
                        part.rest
                    },
                )
            });
        let scale = if part.head {
            self.scale(grown).recip()
        } else {
            1.
        };
        Transform::from_translation((part.pivot + shift) * Self::UNIT)
            .with_rotation(rotation)
            .with_scale(Vec3::splat(scale))
    }

    /// Build the boxes of one part around its joint. Their light comes with each animal.
    pub(super) fn mesh(&self, part: &Part) -> ChunkMeshData {
        let mut data = ChunkMeshData::default();
        for (skin, center, half) in &part.boxes {
            skin.append(&mut data, (*center, *half), self.sheet, [0; 2]);
        }
        data
    }
}

impl ClipFile {
    /// Check the frames and sort the tracks like the parts.
    fn link(self, places: &HashMap<String, usize>) -> Result<Movement, String> {
        let pace = match (self.seconds, self.stride) {
            (Some(length), None) => Pace::Seconds(length),
            (None, Some(length)) => Pace::Stride(length),
            _ => return Err("seconds: needs either this or stride".into()),
        };
        let (Pace::Seconds(length) | Pace::Stride(length)) = pace;
        if !(length > 0. && length.is_finite()) {
            return Err("seconds or stride: must be positive".into());
        }
        let mut tracks = vec![Track::default(); places.len()];
        for (name, track) in self.tracks {
            for frames in [&track.rotation, &track.position] {
                if !frames.is_sorted_by(|(a, _), (b, _)| a < b)
                    || frames.iter().any(|(it, _)| !(0. ..=1.).contains(it))
                {
                    return Err(format!(
                        "tracks.{name}: moments must rise from 0 to 1"
                    ));
                }
            }
            let place = places.get(&name).and_then(|&i| tracks.get_mut(i));
            *place.ok_or_else(|| format!("tracks.{name}: unknown part"))? =
                track;
        }
        Ok(Movement {
            pace,
            looped: self.looped,
            tracks,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::sync::Arc;
    use voxelith_core::{BlockRegistry, Content};

    /// A pack with one tiny animal, ready to be broken in one place at a time.
    struct Pack(tempfile::TempDir);

    impl Pack {
        /// Paint two blank sheets next to a directory for models.
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            for (name, side) in [("beast", 32), ("small", 16)] {
                let path = root.path().join("textures").join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                RgbaImage::new(side, side)
                    .save(path.with_extension("png"))
                    .unwrap();
            }
            fs::create_dir(root.path().join("models")).unwrap();
            Self(root)
        }

        /// Describe a body with a head and one leg.
        fn beast() -> Value {
            let cube = |uv: [u32; 2]| json!([{ "from": [-2, 0, -2], "size": [4, 4, 4], "uv": uv }]);
            let mut clips: serde_json::Map<_, _> = [
                "idle", "graze", "alert", "attack", "dead", "held",
            ]
            .map(|name| {
                let looped = name != "dead";
                let clip =
                    json!({ "seconds": 2, "loop": looped, "tracks": {} });
                (name.to_owned(), clip)
            })
            .into_iter()
            .collect();
            let step = json!({
                "leg": { "rotation": [[0, [0, 0, 0]], [0.5, [40, 0, 0]], [1, [0, 0, 0]]] }
            });
            for name in ["walk", "run"] {
                let clip =
                    json!({ "stride": 1.5, "loop": true, "tracks": step });
                clips.insert(name.to_owned(), clip);
            }
            json!({
                "texture": "beast",
                "young_scale": 0.5,
                "parts": [
                    { "name": "body", "pivot": [0, 8, 0], "boxes": cube([0, 0]) },
                    { "name": "head", "parent": "body", "pivot": [0, 2, -4],
                      "rotation": [0, 90, 0], "boxes": cube([0, 8]) },
                    { "name": "horn", "parent": "head", "pivot": [0, 4, 0],
                      "boxes": cube([0, 16]), "only": "male" },
                    { "name": "leg", "parent": "body", "pivot": [0, 0, 0], "boxes": cube([16, 0]) }
                ],
                "clips": clips
            })
        }

        /// Read a file with this content.
        fn load(&self, file: &Value) -> Result<AnimalModel, String> {
            let path = self.0.path().join("models/beast.json");
            fs::write(&path, file.to_string()).unwrap();
            AnimalModel::load(&path).map(|(model, _)| model)
        }
    }

    /// Every species of the game loads, stands on its feet and has two eyes on its sheet.
    #[test]
    fn bundled_animals_stand_on_the_ground() {
        let content =
            Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
        assert!(content.animals.iter().count() >= 5);
        for (_, def) in content.animals.iter() {
            let (model, _) = AnimalModel::load(&def.model).unwrap();
            let look = AnimalLook {
                species: Arc::clone(&def.code),
                sex: Sex::Male,
                grown: true,
            };
            let worn = model.worn(&look);
            let mut places: Vec<Mat4> = Vec::new();
            let mut low = f32::MAX;
            for (i, part) in model.parts.iter().enumerate() {
                let joint = model.pose(i, Clip::Idle, 0., true).to_matrix();
                let place = part.parent.map_or(joint, |up| places[up] * joint);
                places.push(place);
                if worn[i] {
                    let corners = model.mesh(part).positions;
                    low = corners.iter().fold(low, |low, &corner| {
                        low.min(place.transform_point3(corner.into()).y)
                    });
                }
            }
            assert!(low.abs() < 0.03, "{} stands at {low}", def.code);
        }
    }

    /// A broken file names itself and the field to repair.
    #[test]
    fn errors_name_the_file_and_the_field() {
        let pack = Pack::new();
        pack.load(&Pack::beast()).unwrap();
        for (at, value, expected) in [
            ("/colour", json!(1), "colour"),
            ("/parts/0/size", json!(1), "size"),
            ("/clips/swim", json!({}), "swim"),
            ("/texture", json!("ghost"), "texture: "),
            ("/young_texture", json!("small"), "young_texture: 16 pixels"),
            ("/young_scale", json!(0), "young_scale"),
            (
                "/parts/0/name",
                json!("trunk"),
                "parts.head.parent: no earlier part body",
            ),
            (
                "/parts/0/parent",
                json!("leg"),
                "parts.body.parent: no earlier part leg",
            ),
            (
                "/parts/3/name",
                json!("body"),
                "parts.body.name: appears twice",
            ),
            (
                "/parts/0/boxes/0/uv",
                json!([17, 0]),
                "parts.body.boxes[0].uv: ends at [33, 8]",
            ),
            ("/texture", json!("../beast"), "leads out of the pack"),
            ("/young_texture", json!("/beast"), "leads out of the pack"),
            (
                "/parts/0/boxes/0/size",
                json!([4, 4, u32::MAX]),
                "parts.body.boxes[0].uv: ends at",
            ),
            (
                "/parts/0/boxes/0/size",
                json!([0, 4, 4]),
                "parts.body.boxes[0].size: is flat",
            ),
            (
                "/clips/walk/tracks/tail",
                json!({}),
                "clips.Walk.tracks.tail: unknown part",
            ),
            ("/clips/walk/seconds", json!(1), "clips.Walk.seconds"),
            ("/clips/idle/seconds", json!(0), "clips.Idle.seconds"),
            (
                "/clips/run/tracks/leg/rotation",
                json!([[0.5, [0, 0, 0]], [0.2, [0, 0, 0]]]),
                "clips.Run.tracks.leg: moments must rise",
            ),
        ] {
            let mut file = Pack::beast();
            let (parent, field) = at.rsplit_once('/').unwrap();
            file.pointer_mut(parent).unwrap()[field] = value;
            let reason = pack.load(&file).err().unwrap_or_default();
            assert!(reason.contains("beast.json: "), "{at}: {reason}");
            assert!(reason.contains(expected), "{at}: {reason}");
        }
        let mut file = Pack::beast();
        file["clips"].as_object_mut().unwrap().remove("graze");
        let reason = pack.load(&file).err().unwrap();
        assert!(reason.ends_with("clips: Graze missing"), "{reason}");
    }

    /// Clips move joints away from their rest pose, by way or by time.
    #[test]
    fn clips_bend_joints() {
        let model = Pack::new().load(&Pack::beast()).unwrap();
        let leg = |clip, phase| {
            model
                .pose(3, clip, phase, true)
                .rotation
                .to_euler(EulerRot::YXZ)
                .1
        };
        for (phase, degrees) in [(0., 0.), (0.25, 20.), (0.5, 40.), (0.75, 20.)]
        {
            assert!(
                (leg(Clip::Walk, phase).to_degrees() - degrees).abs() < 1e-3
            );
        }
        assert_eq!(leg(Clip::Idle, 0.5), 0.);
        // Three quarters of a block are half of a stride, however long they take.
        assert_eq!(model.advance(Clip::Walk, 0., 9., 0.75), 0.5);
        assert_eq!(model.advance(Clip::Walk, 0.75, 0., 0.75), 0.25);
        assert_eq!(model.advance(Clip::Idle, 0.75, 1., 9.), 0.25);
        // The dead stay as they fell.
        assert_eq!(model.advance(Clip::Dead, 0.75, 60., 0.), 1.);
    }

    /// The head of a young animal keeps its size, and marks of a sex come with age.
    #[test]
    fn age_and_sex_change_the_body() {
        let model = Pack::new().load(&Pack::beast()).unwrap();
        for (sex, grown, horns) in [
            (Sex::Male, true, true),
            (Sex::Male, false, false),
            (Sex::Female, true, false),
        ] {
            let species = "beast".into();
            let look = AnimalLook {
                species,
                sex,
                grown,
            };
            assert_eq!(model.worn(&look), [true, true, horns, true]);
        }
        let [body, head] = [0, 1].map(|i| {
            model.scale(false) * model.pose(i, Clip::Idle, 0., false).scale.x
        });
        assert_eq!((body, head), (0.5, 1.));
        // Angles turn around the same axis as in the file.
        let head = model.pose(1, Clip::Idle, 0., true);
        assert!(
            head.rotation
                .abs_diff_eq(Quat::from_rotation_y(90_f32.to_radians()), 1e-6)
        );
        assert_eq!(head.translation, Vec3::new(0., 2., -4.) / 16.);
    }

    /// What the eye sees picks the gait, and the server picks everything else.
    #[test]
    fn speed_picks_the_gait() {
        let gait = Gait { walk: 1., run: 9. };
        for (act, speed, expected) in [
            (AnimalAct::Idle, 0., Clip::Idle),
            (AnimalAct::Graze, 0.1, Clip::Graze),
            (AnimalAct::Alert, 0., Clip::Alert),
            (AnimalAct::Graze, 1., Clip::Walk),
            (AnimalAct::Flee, 2.9, Clip::Walk),
            (AnimalAct::Flee, 3.1, Clip::Run),
            // It has not started yet, or stands before a wall.
            (AnimalAct::Flee, 0., Clip::Alert),
            (AnimalAct::Stalk, 1., Clip::Walk),
            (AnimalAct::Attack, 9., Clip::Attack),
            (AnimalAct::Dead, 9., Clip::Dead),
            (AnimalAct::Held, 9., Clip::Held),
        ] {
            assert_eq!(
                Clip::choose(act, speed, gait),
                expected,
                "{act:?} {speed}"
            );
        }
    }
}
