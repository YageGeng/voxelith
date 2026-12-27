//! Find the files of content packs and name the place of every error in them.
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, de::DeserializeOwned};

use super::{BlockRegistry, ContentError, ItemId, ItemRegistry, TagId};
use crate::BlockId;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PackInfo {
    id: String,
}

/// The directory of one pack and the namespace of everything in it.
pub(super) struct PackLoader {
    pub(super) root: PathBuf,
    pub(super) id: String,
}

impl PackLoader {
    /// The directories that give a pack a purpose. Textures only serve the others.
    const CONTENT: [&str; 16] = [
        "animals",
        "blocks",
        "clayforming",
        "colormaps",
        "crops",
        "handbook",
        "items",
        "kilns",
        "knapping",
        "lang",
        "meals",
        "models",
        "recipes",
        "stables",
        "traps",
        "worldgen",
    ];

    /// Identify every pack in directory order, shared by definitions and translations.
    pub(super) fn discover(
        content_root: &Path,
    ) -> Result<Vec<Self>, ContentError> {
        let root =
            content_root
                .canonicalize()
                .map_err(|source| ContentError::Io {
                    file: content_root.to_owned(),
                    source,
                })?;
        Self::entries(&root)?
            .into_iter()
            .filter(|path| path.is_dir())
            .map(|root| {
                let mut pack = Self {
                    root,
                    id: String::new(),
                };
                let file = PackFile {
                    path: pack.root.join("pack.json"),
                    pack: &pack,
                };
                let info: PackInfo = file.read()?;
                // A misspelled directory would otherwise vanish without a word.
                let filled = |name: &&str| pack.root.join(name).is_dir();
                if !Self::CONTENT.iter().any(filled) {
                    return Err(file.invalid(".", "the pack has no content"));
                }
                pack.id = info.id;
                Ok(pack)
            })
            .collect()
    }

    /// List the JSON files in one directory, which most packs do without.
    pub(super) fn json_files(
        &self,
        directory: &str,
    ) -> Result<Vec<PackFile<'_>>, ContentError> {
        let files = match Self::entries(&self.root.join(directory)) {
            Err(ContentError::Io { source, .. })
                if source.kind() == ErrorKind::NotFound =>
            {
                return Ok(Vec::new());
            },
            files => files?,
        };
        Ok(files
            .into_iter()
            .filter(|file| file.extension().is_some_and(|ext| ext == "json"))
            .map(|path| PackFile { pack: self, path })
            .collect())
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

/// One JSON file with the pack that resolves its references.
#[derive(Clone)]
pub(super) struct PackFile<'a> {
    pub(super) pack: &'a PackLoader,
    /// Errors show this path, which also names the variant of a template.
    pub(super) path: PathBuf,
}

impl PackFile<'_> {
    /// Read the original text, so that a template can be expanded in it.
    pub(super) fn text(&self) -> Result<String, ContentError> {
        fs::read_to_string(&self.path).map_err(|source| ContentError::Io {
            file: self.path.clone(),
            source,
        })
    }

    /// Read a file without variants.
    pub(super) fn read<T: DeserializeOwned>(&self) -> Result<T, ContentError> {
        self.parse(&self.text()?)
    }

    /// Attach the source file and nested key path to schema errors.
    pub(super) fn parse<T: DeserializeOwned>(
        &self,
        text: &str,
    ) -> Result<T, ContentError> {
        let error = |path: String, source| ContentError::Json {
            file: self.path.clone(),
            path,
            source,
        };
        let mut json = serde_json::Deserializer::from_str(text);
        let data = serde_path_to_error::deserialize(&mut json)
            .map_err(|e| error(e.path().to_string(), e.into_inner()))?;
        // A streaming deserializer alone would silently accept trailing data.
        json.end().map_err(|source| error(".".into(), source))?;
        Ok(data)
    }

    /// Preserve the JSON key when a reference or value fails semantic validation.
    pub(super) fn invalid(
        &self,
        key: impl Into<String>,
        reason: impl Into<String>,
    ) -> ContentError {
        let (path, reason) = (key.into(), reason.into());
        tracing::error!("{}: {path}: {reason}", self.path.display());
        ContentError::Invalid {
            file: self.path.clone(),
            path,
            reason,
        }
    }

    /// Name a definition of this file in the namespace of its pack.
    pub(super) fn code(&self, name: &str) -> String {
        format!("{}:{name}", self.pack.id)
    }

    /// Complete a reference that leaves out the pack it lives in.
    pub(super) fn qualified(&self, name: &str) -> String {
        if name.contains(':') {
            name.to_owned()
        } else {
            self.code(name)
        }
    }

    /// Find the item that a key refers to, in this pack or a named one.
    pub(super) fn item(
        &self,
        key: impl Into<String>,
        name: &str,
        items: &ItemRegistry,
    ) -> Result<ItemId, ContentError> {
        let code = self.qualified(name);
        items
            .id(&code)
            .ok_or_else(|| self.invalid(key, format!("unknown item {code}")))
    }

    /// Find the group of items that a key refers to. All packs share the same groups.
    pub(super) fn tag(
        &self,
        key: impl Into<String>,
        name: &str,
        items: &ItemRegistry,
    ) -> Result<TagId, ContentError> {
        items
            .tag(name)
            .ok_or_else(|| self.invalid(key, format!("unknown tag {name}")))
    }

    /// Find the block that a key refers to, in this pack or a named one.
    pub(super) fn block(
        &self,
        key: impl Into<String>,
        name: &str,
        blocks: &BlockRegistry,
    ) -> Result<BlockId, ContentError> {
        let code = self.qualified(name);
        blocks
            .id(&code)
            // Air is what remains without a block, not something to refer to.
            .filter(|&id| id != BlockId::AIR)
            .ok_or_else(|| self.invalid(key, format!("unknown block {code}")))
    }

    /// Find the picture that a key refers to, always in this pack.
    pub(super) fn texture(
        &self,
        key: impl Into<String>,
        name: &str,
    ) -> Result<PathBuf, ContentError> {
        self.asset("textures", name, "png")
            .ok_or_else(|| self.invalid(key, format!("missing texture {name}")))
    }

    /// Find the model that a key refers to, always in this pack.
    pub(super) fn model(
        &self,
        key: impl Into<String>,
        name: &str,
    ) -> Result<Self, ContentError> {
        let path = self.asset("models", name, "json").ok_or_else(|| {
            self.invalid(key, format!("missing model {name}"))
        })?;
        Ok(Self {
            pack: self.pack,
            path,
        })
    }

    /// Find a file by its pack-relative name without leaving its directory.
    pub(super) fn asset(
        &self,
        directory: &str,
        name: &str,
        extension: &str,
    ) -> Option<PathBuf> {
        let path = self
            .pack
            .root
            .join(directory)
            .join(format!("{name}.{extension}"));
        (Path::new(name)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
            && path.is_file())
        .then_some(path)
    }
}
