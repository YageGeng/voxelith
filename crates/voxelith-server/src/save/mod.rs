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
    border: i32,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    format_version: u32,
    seed: i64,
    border: i32,
}

// Read the version independently because other formats have different fields.
#[derive(Deserialize)]
struct Header {
    format_version: i64,
}

impl ServerError {
    /// Retain the failing save path for both codec and filesystem errors.
    fn at(path: &Path, error: impl std::fmt::Display) -> Self {
        Self::World(format!("{}: {error}", path.display()))
    }
}

impl WorldSave {
    const FORMAT_VERSION: u32 = 2;

    /// Reject incompatible saves before starting gameplay or modifying their data.
    pub fn open_or_create(
        dir: &Path,
        seed: i64,
        border: i32,
    ) -> Result<Self, ServerError> {
        Self::open(dir, seed, border).inspect_err(|err| {
            tracing::error!("failed to open world {}: {err}", dir.display());
        })
    }

    /// Adopt the saved seed and border together so terrain cannot change on reopen.
    fn open(dir: &Path, seed: i64, border: i32) -> Result<Self, ServerError> {
        let path = dir.join("world.json");
        let bytes = Self::read(&path)?;
        let meta = if let Some(bytes) = &bytes {
            let Header { format_version } = serde_json::from_slice(bytes)
                .map_err(|e| ServerError::at(&path, e))?;
            if format_version != i64::from(Self::FORMAT_VERSION) {
                return Err(ServerError::at(
                    &path,
                    format!("unsupported format_version {format_version}"),
                ));
            }
            serde_json::from_slice(bytes)
                .map_err(|e| ServerError::at(&path, e))?
        } else {
            Metadata {
                format_version: Self::FORMAT_VERSION,
                seed,
                border,
            }
        };
        // A negative half-extent would invert the limits and could overflow on negation.
        if meta.border < 0 {
            return Err(ServerError::at(&path, "negative world border"));
        }
        if bytes.is_none() {
            fs::create_dir_all(dir).map_err(|e| ServerError::at(dir, e))?;
            Self::write_json(&path, &meta)?;
        }
        for subdir in [dir.join("chunks"), dir.join("players")] {
            fs::create_dir_all(&subdir)
                .map_err(|e| ServerError::at(&subdir, e))?;
        }
        // Report the persisted identity only after the world is usable.
        let action = if bytes.is_some() { "opened" } else { "created" };
        tracing::info!(
            "{action} world {} (seed={}, border={})",
            dir.display(),
            meta.seed,
            meta.border
        );
        Ok(Self {
            dir: dir.to_owned(),
            seed: meta.seed,
            border: meta.border,
        })
    }

    /// Return the seed recorded when this world was created.
    pub fn seed(&self) -> i64 {
        self.seed
    }

    /// Return the inclusive horizontal block limit recorded at creation.
    pub fn border(&self) -> i32 {
        self.border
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
