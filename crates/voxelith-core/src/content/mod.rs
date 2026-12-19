//! Strict content pack schemas, local textures and cross-pack colormaps.
mod colormap;
mod registry;

use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

pub use colormap::{BlockTint, Colormap, ColormapId, SeasonTint, TintSample};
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
    // Semantic errors need the same field context as serde failures.
    #[error("{} at {path}: {reason}", file.display())]
    Invalid {
        file: PathBuf,
        path: String,
        reason: String,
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
    // Older packs have no color override.
    #[builder(default)]
    tint: Option<Tint>,
    #[serde(default)]
    behaviors: Vec<String>,
}

#[derive(Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
struct Tint {
    colormap: String,
    #[builder(default)]
    faces: Option<Vec<Face>>,
}

impl Tint {
    /// Resolve pack-relative references and translate names into mesh face order.
    fn resolve(
        self,
        pack: &str,
        file: &Path,
        ids: &HashMap<String, ColormapId>,
    ) -> Result<BlockTint, ContentError> {
        let code = if self.colormap.contains(':') {
            self.colormap
        } else {
            format!("{pack}:{}", self.colormap)
        };
        let colormap =
            *ids.get(&code).ok_or_else(|| ContentError::Invalid {
                file: file.to_owned(),
                path: "tint.colormap".into(),
                reason: format!("unknown colormap {code}"),
            })?;
        // Derive the mask from the canonical face order, including an empty list.
        let faces = self.faces.map_or([true; 6], |selected| {
            Face::ALL.map(|face| selected.contains(&face))
        });
        Ok(BlockTint { colormap, faces })
    }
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

/// Retain pack identity across colormap discovery and block resolution.
struct PackLoader {
    root: PathBuf,
    id: String,
}

impl PackLoader {
    /// Assign dense IDs in deterministic directory order before reading blocks.
    fn load_colormaps(
        &self,
        ids: &mut HashMap<String, ColormapId>,
        maps: &mut Vec<Colormap>,
    ) -> Result<(), ContentError> {
        for file in self.json_files("colormaps", true)? {
            // Map identity comes from the file itself, outside its JSON fields.
            let invalid = |reason| ContentError::Invalid {
                file: file.clone(),
                path: ".".into(),
                reason,
            };
            let stem = file
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or_else(|| invalid("invalid colormap filename".into()))?;
            let code = format!("{}:{stem}", self.id);
            let id = u16::try_from(maps.len()).map_err(|source| {
                invalid(format!(
                    "colormap ID for {code} exceeds u16 capacity: {source}"
                ))
            })?;
            if ids.insert(code.clone(), ColormapId(id)).is_some() {
                return Err(invalid(format!("duplicate colormap {code}")));
            }
            maps.push(Colormap::load(&file)?);
        }
        Ok(())
    }

    /// Collect definitions before the registry assigns IDs across all packs.
    fn load_into(
        &self,
        blocks: &mut Vec<BlockDef>,
        ids: &HashMap<String, ColormapId>,
    ) -> Result<(), ContentError> {
        let textures = self.root.join("textures");
        // A map-only pack may omit blocks, but a pack missing both is invalid.
        let optional = self.root.join("colormaps").is_dir();
        for file in self.json_files("blocks", optional)? {
            let block: Block = Self::read_json(&file)?;
            blocks.push(block.resolve(&self.id, &textures, &file, ids)?);
        }
        Ok(())
    }

    /// Allow block-only and colormap-only packs while preserving read errors.
    fn json_files(
        &self,
        directory: &str,
        optional: bool,
    ) -> Result<Vec<PathBuf>, ContentError> {
        let mut files = match Self::entries(&self.root.join(directory)) {
            Err(ContentError::Io { source, .. })
                if source.kind() == std::io::ErrorKind::NotFound
                    && optional =>
            {
                return Ok(Vec::new());
            },
            other => other?,
        };
        files.retain(|file| file.extension().is_some_and(|ext| ext == "json"));
        Ok(files)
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
        // Filesystem iteration order must not affect colormap IDs.
        let mut entries = fs::read_dir(dir)
            .map_err(io_error)?
            .map(|entry| entry.map(|e| e.path()).map_err(io_error))
            .collect::<Result<Vec<_>, _>>()?;
        entries.sort_unstable();
        Ok(entries)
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
        let mut packs = Vec::new();
        let mut ids = HashMap::new();
        let mut maps = Vec::new();
        // A block may refer to a map in a later pack, so load all maps first.
        for dir in PackLoader::entries(&root)?
            .into_iter()
            .filter(|p| p.is_dir())
        {
            let pack: Pack = PackLoader::read_json(&dir.join("pack.json"))?;
            let loader = PackLoader {
                root: dir,
                id: pack.id,
            };
            loader.load_colormaps(&mut ids, &mut maps)?;
            packs.push(loader);
        }
        let mut blocks = Vec::new();
        for pack in packs {
            pack.load_into(&mut blocks, &ids)?;
        }
        blocks.sort_unstable_by(|a, b| a.code.cmp(&b.code));
        Self::from_ordered(blocks, maps)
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
        file: &Path,
        ids: &HashMap<String, ColormapId>,
    ) -> Result<BlockDef, ContentError> {
        let code = format!("{pack}:{}", self.code);
        // Resolve once at load time so meshing only needs an ID and a face mask.
        let tint = self
            .tint
            .map(|tint| tint.resolve(pack, file, ids))
            .transpose()?;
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
            .tint(tint)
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A repeated map code must identify the second file at the JSON root.
    #[test]
    fn duplicate_colormap_reports_its_source() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/content/fixtures/layers");
        let mut ids = HashMap::new();
        let mut maps = Vec::new();
        // Give two existing packs the same namespace to force a name collision.
        let pack = |name: &str| PackLoader {
            root: root.join(name),
            id: "test".into(),
        };
        pack("test")
            .load_colormaps(&mut ids, &mut maps)
            .expect("first map");
        let error = pack("zextra")
            .load_colormaps(&mut ids, &mut maps)
            .expect_err("duplicate map");
        assert!(matches!(error, ContentError::Invalid { file, path, reason }
            if file == root.join("zextra/colormaps/grass.json")
                && path == "." && reason.contains("test:grass")));
    }
}
