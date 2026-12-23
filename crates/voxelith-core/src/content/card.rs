//! Textured cards that give plants and leaves their form.
use std::{
    cmp::Ordering::{Equal, Less},
    collections::HashMap,
    ops::RangeInclusive,
    path::{Path, PathBuf},
};

use glam::{EulerRot, Quat, Vec3};
use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{ContentError, PackLoader};

/// One card in block units, already turned about its pivot and visible from both sides.
#[derive(Clone, Debug, PartialEq, TypedBuilder)]
pub struct ModelCard {
    /// Bottom left, bottom right, top right and top left, seen from the front.
    pub corners: [Vec3; 4],
    /// Left, top, right and bottom as fractions of the texture.
    pub uv: [f32; 4],
    pub texture: PathBuf,
    pub tint: bool,
    /// Brightness of the lower and the upper edge.
    pub shade: [f32; 2],
}

/// One of the interchangeable forms of a block.
///
/// Distant chunks show only every other card, so neighbours in the list should
/// look alike.
#[derive(Clone, Debug, PartialEq)]
pub struct BlockModel(pub Box<[ModelCard]>);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BlockModelFile {
    /// Short names used by the cards of this file.
    textures: HashMap<String, String>,
    cards: Vec<CardFile>,
}

/// Lengths are sixteenths of a block, angles degrees about X, Y and Z.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CardFile {
    texture: String,
    from: [f32; 3],
    to: [f32; 3],
    uv: [u32; 4],
    pivot: [f32; 3],
    rotate: [f32; 3],
    #[serde(default)]
    tint: bool,
    shade: [f32; 2],
}

/// A texture path with the size that turns pixels into fractions.
struct Sheet {
    path: PathBuf,
    size: [u32; 2],
}

impl CardFile {
    /// Plants may lean out of their block and grow two blocks high.
    const EXTENT: RangeInclusive<f32> = -16.0..=48.0;
    /// Where the corners may end up in blocks, which keeps vertices near their chunk.
    const REACH: RangeInclusive<f32> = -2.0..=3.0;

    /// Turn one card, or name the field that makes it impossible.
    fn compile(
        self,
        sheets: &HashMap<String, Sheet>,
    ) -> Result<ModelCard, (&'static str, String)> {
        let Some(sheet) = sheets.get(&self.texture) else {
            return Err(("texture", format!("unknown name {}", self.texture)));
        };
        for (field, point) in [("from", self.from), ("to", self.to)] {
            if !point.iter().all(|axis| Self::EXTENT.contains(axis)) {
                return Err((field, "expected -16 to 48 on every axis".into()));
            }
        }
        let [[x0, y0, z0], [x1, y1, z1]] = [self.from, self.to];
        // The flat axis decides which way the untouched texture faces.
        let extents = [(x0, x1), (y0, y1), (z0, z1)]
            .map(|(low, high)| low.partial_cmp(&high));
        let corners = match extents {
            [Some(Less), Some(Less), Some(Equal)] => {
                [[x0, y0, z0], [x1, y0, z0], [x1, y1, z0], [x0, y1, z0]]
            },
            [Some(Less), Some(Equal), Some(Less)] => {
                [[x0, y0, z1], [x1, y0, z1], [x1, y0, z0], [x0, y0, z0]]
            },
            [Some(Equal), Some(Less), Some(Less)] => {
                [[x0, y0, z1], [x0, y0, z0], [x0, y1, z0], [x0, y1, z1]]
            },
            _ => {
                return Err((
                    "to",
                    "a card is flat on exactly one axis and grows on the others"
                        .into(),
                ));
            },
        };
        let [left, top, right, bottom] = self.uv;
        let [width, height] = sheet.size;
        if left >= right || top >= bottom || right > width || bottom > height {
            return Err((
                "uv",
                format!(
                    "expected left, top, right, bottom inside {width}x{height}"
                ),
            ));
        }
        if !self.shade.iter().all(|shade| (0.0..=1.0).contains(shade)) {
            return Err(("shade", "expected 0 to 1".into()));
        }
        let [pitch, yaw, roll] = self.rotate.map(f32::to_radians);
        let turn = Quat::from_euler(EulerRot::YXZ, yaw, pitch, roll);
        let pivot = Vec3::from_array(self.pivot);
        let corners = corners.map(|corner| {
            (turn * (Vec3::from_array(corner) - pivot) + pivot) / 16.
        });
        // A distant pivot can throw a card anywhere, and NaN lies nowhere.
        let mut axes = corners.iter().flat_map(Vec3::as_ref);
        if !axes.all(|axis| Self::REACH.contains(axis)) {
            return Err((
                "rotate",
                "turns the card more than two blocks away".into(),
            ));
        }
        let [width, height] = [width, height].map(|size| size as f32);
        Ok(ModelCard::builder()
            .corners(corners)
            .uv([
                left as f32 / width,
                top as f32 / height,
                right as f32 / width,
                bottom as f32 / height,
            ])
            .texture(sheet.path.clone())
            .tint(self.tint)
            .shade(self.shade)
            .build())
    }
}

impl BlockModel {
    /// Each card is stored again for every plant in view.
    const MAX_CARDS: usize = 32;

    /// Compile one file against the textures of its pack.
    pub(super) fn load(
        pack: &PackLoader,
        file: &Path,
    ) -> Result<Self, ContentError> {
        let model: BlockModelFile = PackLoader::read_json(file)?;
        if !(1..=Self::MAX_CARDS).contains(&model.cards.len()) {
            return Err(ContentError::invalid(
                file,
                "cards",
                format!("expected 1 to {} cards", Self::MAX_CARDS),
            ));
        }
        let mut sheets = HashMap::with_capacity(model.textures.len());
        for (name, texture) in model.textures {
            let invalid = |reason: String| {
                ContentError::invalid(file, format!("textures.{name}"), reason)
            };
            let path = pack
                .texture(&texture)
                .ok_or_else(|| invalid(format!("missing texture {texture}")))?;
            // The header is enough, so headless servers decode no pixels.
            let size = image::image_dimensions(&path)
                .map_err(|error| invalid(format!("{texture}: {error}")))?;
            sheets.insert(
                name,
                Sheet {
                    path,
                    size: size.into(),
                },
            );
        }
        model
            .cards
            .into_iter()
            .enumerate()
            .map(|(index, card)| {
                card.compile(&sheets).map_err(|(field, reason)| {
                    ContentError::invalid(
                        file,
                        format!("cards[{index}].{field}"),
                        reason,
                    )
                })
            })
            .collect::<Result<_, _>>()
            .map(Self)
    }
}
