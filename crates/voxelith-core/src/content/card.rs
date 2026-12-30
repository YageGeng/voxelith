//! Textured cards that give plants and leaves their form.
use std::{
    cmp::Ordering::{Equal, Less},
    collections::HashMap,
    path::PathBuf,
};

use glam::{EulerRot, Quat, Vec3};
use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{ContentError, pack::PackFile};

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

/// How large a model may get. Plants are everywhere, while moving parts are few.
#[derive(Clone, Copy)]
pub(super) struct ModelLimits {
    /// Where the corners may be before they are turned, in sixteenths of a block.
    extent: (f32, f32),
    /// Where they may end up, in blocks, which keeps vertices near their chunk.
    reach: (f32, f32),
    cards: usize,
}

impl ModelLimits {
    /// Plants may lean out of their block and grow two blocks high. Each card is stored
    /// again for every plant in view.
    pub(super) const PLANT: Self = Self {
        extent: (-16., 48.),
        reach: (-2., 3.),
        cards: 32,
    };
    /// The sails of a windmill sweep over nine blocks.
    pub(super) const MOVING: Self = Self {
        extent: (-64., 80.),
        reach: (-4., 5.),
        cards: 400,
    };

    /// Tell whether all of these lie between two ends, which not even NaN does.
    fn holds((low, high): (f32, f32), axes: &[f32; 3]) -> bool {
        axes.iter().all(|axis| (low..=high).contains(axis))
    }
}

/// A texture path with the size that turns pixels into fractions.
struct Sheet {
    path: PathBuf,
    size: [u32; 2],
}

impl CardFile {
    /// Turn one card, or name the field that makes it impossible.
    fn compile(
        self,
        sheets: &HashMap<String, Sheet>,
        limits: ModelLimits,
    ) -> Result<ModelCard, (&'static str, String)> {
        let Some(sheet) = sheets.get(&self.texture) else {
            return Err(("texture", format!("unknown name {}", self.texture)));
        };
        for (field, point) in [("from", self.from), ("to", self.to)] {
            if !ModelLimits::holds(limits.extent, &point) {
                let (low, high) = limits.extent;
                let reason = format!("expected {low} to {high} on every axis");
                return Err((field, reason));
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
        let near = |at: &Vec3| ModelLimits::holds(limits.reach, at.as_ref());
        if !corners.iter().all(near) {
            let blocks = -limits.reach.0;
            let reason =
                format!("turns the card more than {blocks} blocks away");
            return Err(("rotate", reason));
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
    /// Compile one file against the textures of its pack.
    pub(super) fn load(
        file: &PackFile<'_>,
        limits: ModelLimits,
    ) -> Result<Self, ContentError> {
        let model: BlockModelFile = file.read()?;
        if !(1..=limits.cards).contains(&model.cards.len()) {
            let reason = format!("expected 1 to {} cards", limits.cards);
            return Err(file.invalid("cards", reason));
        }
        let mut sheets = HashMap::with_capacity(model.textures.len());
        for (name, texture) in model.textures {
            let key = format!("textures.{name}");
            let path = file.texture(&key, &texture)?;
            // The header is enough, so headless servers decode no pixels.
            let size = image::image_dimensions(&path).map_err(|error| {
                file.invalid(&key, format!("{texture}: {error}"))
            })?;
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
                card.compile(&sheets, limits).map_err(|(field, reason)| {
                    file.invalid(format!("cards[{index}].{field}"), reason)
                })
            })
            .collect::<Result<_, _>>()
            .map(Self)
    }
}
