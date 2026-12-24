use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, de::DeserializeOwned};

use super::ContentError;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pack {
    id: String,
}

/// Retain pack identity across colormap discovery and block resolution.
pub(super) struct PackLoader {
    pub(super) root: PathBuf,
    pub(super) id: String,
}

impl PackLoader {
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
                let pack: Pack = Self::read_json(&root.join("pack.json"))?;
                Ok(Self { root, id: pack.id })
            })
            .collect()
    }

    /// Complete a name that leaves out the pack it lives in.
    pub(super) fn qualified(pack: &str, name: &str) -> String {
        if name.contains(':') {
            name.to_owned()
        } else {
            format!("{pack}:{name}")
        }
    }

    /// Apply the same relative path restrictions to item, overlay and base artwork.
    pub(super) fn texture(&self, name: &str) -> Option<PathBuf> {
        self.asset("textures", name, "png")
    }

    /// Find a file by its pack-relative name without leaving its directory.
    pub(super) fn asset(
        &self,
        directory: &str,
        name: &str,
        extension: &str,
    ) -> Option<PathBuf> {
        let path = self
            .root
            .join(directory)
            .join(format!("{name}.{extension}"));
        (Path::new(name)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
            && path.is_file())
        .then_some(path)
    }

    /// Allow block-only and colormap-only packs while preserving read errors.
    pub(super) fn json_files(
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
    pub(super) fn read_json<T: DeserializeOwned>(
        file: &Path,
    ) -> Result<T, ContentError> {
        let bytes = fs::read(file).map_err(|source| ContentError::Io {
            file: file.to_owned(),
            source,
        })?;
        Self::parse_json(file, &bytes)
    }

    /// Parse original and expanded sources with identical field and position checks.
    pub(super) fn parse_json<T: DeserializeOwned>(
        file: &Path,
        bytes: &[u8],
    ) -> Result<T, ContentError> {
        let mut json = serde_json::Deserializer::from_slice(bytes);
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
