use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::{ContentError, PackLoader};
use crate::{
    BlockShape, Face,
    shape::{ModelKind, ShapeFile},
};

/// Only the pack schema accepts unresolved names.
#[derive(Deserialize)]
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
#[derive(Debug, Clone)]
pub struct ItemModel {
    pub shape: BlockShape,
    pub textures: [TextureRef; 6],
    pub part_textures: Box<[Option<TextureRef>]>,
}

/// Resolve both block shapes and item models against their declaring pack.
pub(super) struct ModelFile<'a> {
    pub(super) pack: &'a PackLoader,
    pub(super) file: &'a Path,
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
        let part_textures = geometry
            .textures
            .iter()
            .enumerate()
            .map(|(index, part)| {
                part.as_ref()
                    .map(|texture| {
                        self.texture(
                            texture,
                            &format!(
                                "{}.boxes[{index}].texture",
                                self.kind.field()
                            ),
                            None,
                        )
                    })
                    .transpose()
            })
            .collect::<Result<_, _>>()?;
        Ok(ItemModel {
            shape: geometry.shape,
            textures,
            part_textures,
        })
    }

    /// Resolve each strip independently, including overrides on individual boxes.
    fn texture(
        &self,
        texture: &TextureName,
        key: &str,
        face: Option<Face>,
    ) -> Result<TextureRef, ContentError> {
        let name = match texture {
            TextureName::Static(name) | TextureName::Strip { strip: name } => {
                name
            },
        };
        let path =
            self.pack
                .texture(name)
                .ok_or_else(|| match (self.kind, face) {
                    // Only missing block faces use the legacy error. Overrides need an indexed path.
                    (ModelKind::Block, Some(face)) => {
                        ContentError::MissingTexture {
                            file: self.file.to_owned(),
                            face,
                            texture: Some(name.to_string()),
                        }
                    },
                    _ => ContentError::invalid(
                        self.file,
                        key,
                        format!("missing texture {name}"),
                    ),
                })?;
        if matches!(texture, TextureName::Static(_)) {
            return Ok(TextureRef::Static(path));
        }
        // Read the PNG header without decoding the frames on headless servers.
        let (width, height) =
            image::image_dimensions(&path).map_err(|error| {
                ContentError::invalid(
                    self.file,
                    key,
                    format!("{name}: {error}"),
                )
            })?;
        if !width.is_power_of_two()
            || height == 0
            || !height.is_multiple_of(width)
        {
            return Err(ContentError::invalid(
                self.file,
                key,
                format!(
                    "expected square power-of-two frames in {name}, got {width}x{height}"
                ),
            ));
        }
        // Vertices store the binary logarithm of the frame count in three bits.
        let frames = u8::try_from(height / width)
            .ok()
            .filter(|frames| frames.is_power_of_two())
            .ok_or_else(|| {
                ContentError::invalid(
                    self.file,
                    key,
                    format!(
                        "expected a power of two up to 128 frames in {name}"
                    ),
                )
            })?;
        Ok(TextureRef::Strip { path, frames })
    }

    /// Resolve explicit faces first, reading each selected fallback strip only once.
    fn textures(
        &self,
        names: &Textures,
    ) -> Result<[TextureRef; 6], ContentError> {
        let mut textures: [TextureRef; 6] = Default::default();
        let mut all = None;
        let mut sides = None;
        for (face, slot) in Face::ALL.into_iter().zip(&mut textures) {
            let (key, explicit) = match face {
                Face::Up => ("textures.up", &names.up),
                Face::Down => ("textures.down", &names.down),
                Face::North => ("textures.north", &names.north),
                Face::South => ("textures.south", &names.south),
                Face::East => ("textures.east", &names.east),
                Face::West => ("textures.west", &names.west),
            };
            if let Some(name) = explicit {
                *slot = self.texture(name, key, Some(face))?;
                continue;
            }
            // Keep unused defaults lazy so a fully overridden name needs no PNG.
            let (key, name, cached) = match (&names.sides, face) {
                (
                    Some(name),
                    Face::North | Face::South | Face::East | Face::West,
                ) => ("textures.sides", name, &mut sides),
                _ => {
                    let name =
                        names.all.as_ref().ok_or_else(|| match self.kind {
                            ModelKind::Item => ContentError::invalid(
                                self.file,
                                key,
                                format!("missing texture for {face:?}"),
                            ),
                            ModelKind::Block => ContentError::MissingTexture {
                                file: self.file.to_owned(),
                                face,
                                texture: None,
                            },
                        })?;
                    ("textures.all", name, &mut all)
                },
            };
            *slot = match cached {
                Some(existing) => TextureRef::clone(existing),
                None => {
                    cached.insert(self.texture(name, key, Some(face))?).clone()
                },
            };
        }
        Ok(textures)
    }
}
