//! Strict content pack schemas and pack-relative texture resolution.
mod registry;

use std::fs;
use std::path::{Component, Path, PathBuf};

pub use registry::{BlockDef, BlockRegistry};
use serde::{Deserialize, de::DeserializeOwned};
use thiserror::Error;
use typed_builder::TypedBuilder;

use crate::Face;

#[derive(Debug, Error)]
pub enum ContentError {
    #[error("{}: {source}", file.display())]
    Io {
        file: PathBuf,
        source: std::io::Error,
    },
    #[error("{} at {path}: {source}", file.display())]
    Json {
        file: PathBuf,
        path: String,
        source: serde_json::Error,
    },
    #[error("duplicate block code: {0}")]
    DuplicateCode(String),
    #[error("missing texture {texture} for {block}")]
    MissingTexture { block: String, texture: String },
    #[error("unknown behavior {name} for {block}")]
    UnknownBehavior { block: String, name: String },
    #[error("missing blocks: {0:?}")]
    MissingBlocks(Vec<String>),
    #[error("invalid block registry: {0}")]
    InvalidRegistry(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pack {
    id: String,
    // Require version metadata even though M0 has no pack version negotiation.
    #[serde(rename = "version")]
    _version: String,
}

/// Separate face visibility from collision and fluid behavior.
#[derive(Deserialize, Copy, Clone, Debug, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "lowercase")]
pub enum RenderLayer {
    #[default]
    Opaque,
    Cutout,
    Translucent,
}

impl RenderLayer {
    /// Visit every possible mesh slot when retiring a chunk.
    pub const ALL: [Self; 3] = [Self::Opaque, Self::Cutout, Self::Translucent];
}

#[derive(Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
struct Block {
    code: String,
    solid: bool,
    // Keep packs without render or fluid metadata compatible.
    #[serde(default)]
    render: RenderLayer,
    #[serde(default)]
    fluid: bool,
    textures: Textures,
    #[serde(default)]
    behaviors: Vec<String>,
}

#[derive(Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
struct Textures {
    #[builder(default)]
    all: Option<String>,
    #[builder(default)]
    sides: Option<String>,
    #[builder(default)]
    up: Option<String>,
    #[builder(default)]
    down: Option<String>,
    #[builder(default)]
    north: Option<String>,
    #[builder(default)]
    south: Option<String>,
    #[builder(default)]
    east: Option<String>,
    #[builder(default)]
    west: Option<String>,
}

/// Resolve a pack's metadata, blocks and textures against the same directory.
struct PackLoader<'a> {
    root: &'a Path,
}

impl PackLoader<'_> {
    /// Collect definitions before the registry assigns IDs across all packs.
    fn load_into(
        &self,
        blocks: &mut Vec<BlockDef>,
    ) -> Result<(), ContentError> {
        let pack: Pack = Self::read_json(&self.root.join("pack.json"))?;
        let textures = self.root.join("textures");
        for file in Self::entries(&self.root.join("blocks"))? {
            if file.extension().is_some_and(|ext| ext == "json") {
                let block: Block = Self::read_json(&file)?;
                blocks.push(block.resolve(&pack.id, &textures)?);
            }
        }
        Ok(())
    }

    /// Attach the source file and nested key path to schema errors.
    fn read_json<T: DeserializeOwned>(file: &Path) -> Result<T, ContentError> {
        let bytes = fs::read(file).map_err(|source| ContentError::Io {
            file: file.to_owned(),
            source,
        })?;
        let mut json = serde_json::Deserializer::from_slice(&bytes);
        let data =
            serde_path_to_error::deserialize(&mut json).map_err(|error| {
                ContentError::Json {
                    file: file.to_owned(),
                    path: error.path().to_string(),
                    source: error.into_inner(),
                }
            })?;
        // A streaming deserializer alone would silently accept trailing data.
        json.end().map_err(|source| ContentError::Json {
            file: file.to_owned(),
            path: ".".into(),
            source,
        })?;
        Ok(data)
    }

    /// Propagate directory iteration failures so incomplete packs cannot load.
    fn entries(dir: &Path) -> Result<Vec<PathBuf>, ContentError> {
        let io_error = |source| ContentError::Io {
            file: dir.to_owned(),
            source,
        };
        fs::read_dir(dir)
            .map_err(io_error)?
            .map(|entry| entry.map(|e| e.path()).map_err(io_error))
            .collect()
    }
}

impl BlockRegistry {
    /// Load every pack, assigning IDs only after all definitions are resolved.
    pub fn load(content_root: &Path) -> Result<Self, ContentError> {
        let root =
            content_root
                .canonicalize()
                .map_err(|source| ContentError::Io {
                    file: content_root.to_owned(),
                    source,
                })?;
        let mut blocks = Vec::new();
        // Only direct child directories of the content root represent packs.
        for dir in PackLoader::entries(&root)?
            .into_iter()
            .filter(|p| p.is_dir())
        {
            PackLoader { root: &dir }.load_into(&mut blocks)?;
        }
        blocks.sort_unstable_by(|a, b| a.code.cmp(&b.code));
        Self::from_ordered(blocks)
    }
}

impl Block {
    // Behavior names are validated when a block definition is resolved.
    const KNOWN_BEHAVIORS: &[&str] = &[];

    /// Qualify a block and validate every behavior and visible face.
    fn resolve(
        self,
        pack: &str,
        root: &Path,
    ) -> Result<BlockDef, ContentError> {
        let code = format!("{pack}:{}", self.code);
        for name in self.behaviors {
            if !Self::KNOWN_BEHAVIORS.contains(&name.as_str()) {
                return Err(ContentError::UnknownBehavior {
                    block: code,
                    name,
                });
            }
        }
        let mut textures: [PathBuf; 6] = Default::default();
        for (face, path) in Face::ALL.into_iter().zip(&mut textures) {
            let name = self.textures.for_face(face).ok_or_else(|| {
                ContentError::MissingTexture {
                    block: code.clone(),
                    texture: format!("{face:?}"),
                }
            })?;
            // Pack names are relative to textures/ and omit the PNG suffix.
            let file = root.join(format!("{name}.png"));
            if !Path::new(name)
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
                || !file.is_file()
            {
                return Err(ContentError::MissingTexture {
                    block: code,
                    texture: name.into(),
                });
            }
            *path = file;
        }
        // Preserve the pack's independent collision, rendering and fluid flags.
        Ok(BlockDef::builder()
            .code(code)
            .solid(self.solid)
            .render(self.render)
            .fluid(self.fluid)
            .textures(textures)
            .build())
    }
}

impl Textures {
    /// Explicit faces override horizontal sides, then the universal fallback.
    fn for_face(&self, face: Face) -> Option<&str> {
        match face {
            Face::Up => self.up.as_ref(),
            Face::Down => self.down.as_ref(),
            Face::North => self.north.as_ref().or(self.sides.as_ref()),
            Face::South => self.south.as_ref().or(self.sides.as_ref()),
            Face::East => self.east.as_ref().or(self.sides.as_ref()),
            Face::West => self.west.as_ref().or(self.sides.as_ref()),
        }
        .or(self.all.as_ref())
        .map(String::as_str)
    }
}
