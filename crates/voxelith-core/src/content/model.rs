use std::path::{Path, PathBuf};

use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{BlockModel, ContentError, pack::PackFile};
use crate::{
    BlockShape, Face,
    shape::{ModelKind, ShapeFile},
};

/// Only the pack schema accepts unresolved names.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(crate) enum TextureName {
    Static(String),
    Strip { strip: String },
}

/// A resolved PNG and its validated animation layout.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TextureRef {
    Static(PathBuf),
    Strip { path: PathBuf, frames: u8 },
}

impl Default for TextureRef {
    /// Built-in air reserves six empty face references.
    fn default() -> Self {
        Self::Static(PathBuf::new())
    }
}

impl AsRef<Path> for TextureRef {
    /// Pass either kind of reference to image readers.
    fn as_ref(&self) -> &Path {
        self.path()
    }
}

impl TextureRef {
    pub const FRAME_SECONDS: f32 = 0.1;

    /// Return the underlying path independently of frame layout.
    pub fn path(&self) -> &Path {
        match self {
            Self::Static(path) | Self::Strip { path, .. } => path,
        }
    }

    /// Count the frames of a strip. Zero marks a tile without animation.
    pub fn frames(&self) -> u8 {
        match self {
            Self::Static(_) => 0,
            Self::Strip { frames, .. } => *frames,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Textures {
    all: Option<TextureName>,
    sides: Option<TextureName>,
    up: Option<TextureName>,
    down: Option<TextureName>,
    north: Option<TextureName>,
    south: Option<TextureName>,
    east: Option<TextureName>,
    west: Option<TextureName>,
}

/// Resolved standalone geometry, using the same face and box order as a block.
#[derive(Debug, Clone, TypedBuilder)]
pub struct ItemModel {
    pub shape: BlockShape,
    pub textures: [TextureRef; 6],
    pub part_textures: Box<[Option<TextureRef>]>,
    /// Turned cards beside the boxes, which only the model of an item has.
    #[builder(default)]
    pub cards: Option<BlockModel>,
}

/// Resolve both block shapes and item models against their declaring pack.
pub(super) struct ModelFile<'a> {
    pub(super) file: &'a PackFile<'a>,
    pub(super) kind: ModelKind,
}

impl ModelFile<'_> {
    /// Keep per-box artwork in the canonical order chosen by the shared shape decoder.
    pub(super) fn resolve(
        &self,
        geometry: ShapeFile,
        names: &Textures,
    ) -> Result<ItemModel, ContentError> {
        let textures = self.textures(names)?;
        let field = self.kind.field();
        let part_textures = geometry
            .textures
            .iter()
            .enumerate()
            .map(|(index, part)| {
                let key = format!("{field}.boxes[{index}].texture");
                part.as_ref()
                    .map(|name| self.texture(&key, name))
                    .transpose()
            })
            .collect::<Result<_, _>>()?;
        Ok(ItemModel::builder()
            .shape(geometry.shape)
            .textures(textures)
            .part_textures(part_textures)
            .build())
    }

    /// Find one texture and check the frames of a strip.
    pub(super) fn texture(
        &self,
        key: &str,
        texture: &TextureName,
    ) -> Result<TextureRef, ContentError> {
        let (TextureName::Static(name) | TextureName::Strip { strip: name }) =
            texture;
        let path = self.file.texture(key, name)?;
        if matches!(texture, TextureName::Static(_)) {
            return Ok(TextureRef::Static(path));
        }
        let invalid = |reason: String| self.file.invalid(key, reason);
        // Read the PNG header without decoding the frames on headless servers.
        let (width, height) = image::image_dimensions(&path)
            .map_err(|error| invalid(format!("{name}: {error}")))?;
        if !width.is_power_of_two()
            || height == 0
            || !height.is_multiple_of(width)
        {
            return Err(invalid(format!(
                "expected square power-of-two frames in {name}, got {width}x{height}"
            )));
        }
        // Vertices store the binary logarithm of the frame count in three bits.
        let frames = u8::try_from(height / width)
            .ok()
            .filter(|frames| frames.is_power_of_two())
            .ok_or_else(|| {
                invalid(format!(
                    "expected a power of two up to 128 frames in {name}"
                ))
            })?;
        Ok(TextureRef::Strip { path, frames })
    }

    /// Give every face its own texture, or else that of its group.
    fn textures(
        &self,
        names: &Textures,
    ) -> Result<[TextureRef; 6], ContentError> {
        let mut textures: [TextureRef; 6] = Default::default();
        for (face, slot) in Face::ALL.into_iter().zip(&mut textures) {
            let (key, own, sides) = match face {
                Face::Up => ("textures.up", &names.up, &None),
                Face::Down => ("textures.down", &names.down, &None),
                Face::North => ("textures.north", &names.north, &names.sides),
                Face::South => ("textures.south", &names.south, &names.sides),
                Face::East => ("textures.east", &names.east, &names.sides),
                Face::West => ("textures.west", &names.west, &names.sides),
            };
            let (key, name) = [
                (key, own),
                ("textures.sides", sides),
                ("textures.all", &names.all),
            ]
            .into_iter()
            .find_map(|(key, name)| Some((key, name.as_ref()?)))
            .ok_or_else(|| self.file.invalid(key, "missing texture"))?;
            *slot = self.texture(key, name)?;
        }
        Ok(textures)
    }
}
