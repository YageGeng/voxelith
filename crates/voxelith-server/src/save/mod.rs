mod queue;
pub(crate) use queue::SaveQueue;

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use bevy::prelude::Resource;
use serde::{Deserialize, Serialize};
use voxelith_core::{BlockRegistry, ChunkPos, ChunkStorage};
use voxelith_protocol::PlayerPose;

use crate::ServerError;

/// Immutable paths and identity shared with background chunk readers.
#[derive(Resource, Clone, Debug)]
pub struct WorldSave {
    dir: PathBuf,
    seed: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    format_version: u32,
    generator: Generator,
    seed: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Generator {
    kind: String,
    version: u32,
}

impl ServerError {
    /// Retain the failing save path for both codec and filesystem errors.
    fn at(path: &Path, error: impl std::fmt::Display) -> Self {
        Self::World(format!("{}: {error}", path.display()))
    }
}

impl WorldSave {
    const FORMAT_VERSION: u32 = 1;
    const GENERATOR_VERSION: u32 = 1;

    /// Reject incompatible saves before starting gameplay or modifying their data.
    pub fn open_or_create(dir: &Path, seed: i64) -> Result<Self, ServerError> {
        Self::open(dir, seed).inspect_err(|err| {
            tracing::error!("failed to open world {}: {err}", dir.display());
        })
    }

    /// Adopt the existing seed, writing metadata only for a new world.
    fn open(dir: &Path, seed: i64) -> Result<Self, ServerError> {
        let path = dir.join("world.json");
        let seed = if let Some(bytes) = Self::read(&path)? {
            let meta: Metadata = serde_json::from_slice(&bytes)
                .map_err(|e| ServerError::at(&path, e))?;
            if meta.format_version != Self::FORMAT_VERSION {
                return Err(ServerError::at(
                    &path,
                    format!(
                        "unsupported format_version {}",
                        meta.format_version
                    ),
                ));
            }
            if meta.generator.kind != "flat"
                || meta.generator.version != Self::GENERATOR_VERSION
            {
                return Err(ServerError::at(
                    &path,
                    format!(
                        "unsupported generator {} version {}",
                        meta.generator.kind, meta.generator.version
                    ),
                ));
            }
            meta.seed
        } else {
            fs::create_dir_all(dir).map_err(|e| ServerError::at(dir, e))?;
            let meta = Metadata {
                format_version: Self::FORMAT_VERSION,
                generator: Generator {
                    kind: "flat".into(),
                    version: Self::GENERATOR_VERSION,
                },
                seed,
            };
            Self::write_json(&path, &meta)?;
            seed
        };
        for subdir in [dir.join("chunks"), dir.join("players")] {
            fs::create_dir_all(&subdir)
                .map_err(|e| ServerError::at(&subdir, e))?;
        }
        Ok(Self {
            dir: dir.to_owned(),
            seed,
        })
    }

    /// Return the seed recorded when this world was created.
    pub fn seed(&self) -> i64 {
        self.seed
    }

    /// Only a missing file permits fresh generation or a default spawn.
    fn read(path: &Path) -> Result<Option<Vec<u8>>, ServerError> {
        match fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(ServerError::at(path, e)),
        }
    }

    /// Replace one file atomically, preserving the previous save on failure.
    fn write(path: &Path, data: &[u8]) -> Result<(), ServerError> {
        let temp = path.with_added_extension("tmp");
        fs::write(&temp, data)
            .and_then(|()| fs::rename(&temp, path))
            .map_err(|e| ServerError::at(path, e))
            // Report bulk writes once per flush, keeping file paths for debugging.
            .inspect(|()| tracing::debug!("saved {}", path.display()))
            .inspect_err(|e| tracing::error!("save failed: {e}"))
    }

    /// Serialize metadata and poses before touching the temporary file.
    fn write_json(
        path: &Path,
        value: &impl Serialize,
    ) -> Result<(), ServerError> {
        let bytes =
            serde_json::to_vec(value).map_err(|e| ServerError::at(path, e))?;
        Self::write(path, &bytes)
    }

    /// Map signed chunk coordinates to a stable file name.
    fn chunk_path(&self, pos: ChunkPos) -> PathBuf {
        // ponytail: Use one file per edited chunk until file counts warrant regions.
        let [x, y, z] = pos.0.to_array();
        self.dir.join("chunks").join(format!("{x}_{y}_{z}.bin"))
    }

    /// Resolve saved codes against this session's registry without substituting air.
    pub fn load_chunk(
        &self,
        pos: ChunkPos,
        reg: &BlockRegistry,
    ) -> Result<Option<ChunkStorage>, ServerError> {
        let path = self.chunk_path(pos);
        Self::read(&path)?
            .map(|bytes| {
                ChunkStorage::from_saved_bytes(&bytes, reg)
                    .map_err(|e| ServerError::at(&path, e))
            })
            .transpose()
    }

    /// Persist a snapshot using stable block codes instead of runtime IDs.
    pub fn save_chunk(
        &self,
        pos: ChunkPos,
        storage: &ChunkStorage,
        reg: &BlockRegistry,
    ) -> Result<(), ServerError> {
        Self::write(&self.chunk_path(pos), &storage.to_saved_bytes(reg))
    }

    /// Apply the same single-component whitelist on reads and writes.
    fn player_path(&self, name: &str) -> Result<PathBuf, ServerError> {
        let safe: String = name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
            .collect();
        if safe.is_empty() {
            return Err(ServerError::World(
                "empty sanitized player name".into(),
            ));
        }
        Ok(self.dir.join("players").join(format!("{safe}.json")))
    }

    /// Restore the full pose, distinguishing new players from unreadable saves.
    pub fn load_player(
        &self,
        name: &str,
    ) -> Result<Option<PlayerPose>, ServerError> {
        let path = self.player_path(name)?;
        Self::read(&path)?
            .map(|bytes| {
                serde_json::from_slice(&bytes)
                    .map_err(|e| ServerError::at(&path, e))
            })
            .transpose()
    }

    /// Store the last authoritative feet position and viewing angles together.
    pub fn save_player(
        &self,
        name: &str,
        pose: &PlayerPose,
    ) -> Result<(), ServerError> {
        Self::write_json(&self.player_path(name)?, pose)
    }
}
