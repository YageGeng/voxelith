use std::{
    fs,
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use super::{Metadata, WorldSave};
use crate::ServerError;

/// Files that describe one instant and must reach the disk together.
///
/// The whole group is committed as a single file first. If replacing the
/// individual files is interrupted, the next open repeats it.
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Journal(Vec<(PathBuf, Vec<u8>)>);

impl Journal {
    const FILE: &str = "journal.bin";
    pub(super) const DIRS: [&str; 3] = ["chunks", "players", "wildlife"];

    /// Add one file by its path relative to the world directory.
    pub(super) fn push(&mut self, path: &Path, data: Vec<u8>) {
        self.0.push((path.to_owned(), data));
    }

    /// Commit the group, replace its files, then retire the journal.
    pub(super) fn write(&self, dir: &Path) -> Result<(), ServerError> {
        let path = dir.join(Self::FILE);
        let bytes =
            postcard::to_stdvec(self).map_err(|e| ServerError::at(&path, e))?;
        WorldSave::write(&path, &bytes)?;
        // The journal has to be findable before the first file changes.
        Self::sync(dir)?;
        self.apply(dir)
    }

    /// Finish an interrupted save before anything reads the world.
    ///
    /// The caller must hold the world lock.
    pub(super) fn recover(dir: &Path) -> Result<(), ServerError> {
        let path = dir.join(Self::FILE);
        let Some(bytes) = WorldSave::read(&path)? else {
            return Ok(());
        };
        let journal: Self = postcard::from_bytes(&bytes).map_err(|e| {
            tracing::error!("cannot decode {}: {e}", path.display());
            ServerError::at(&path, format!("damaged save journal: {e}"))
        })?;
        // A shared world must not be able to write anywhere else.
        if let Some((outside, _)) =
            journal.0.iter().find(|(path, _)| !Self::allows(path))
        {
            tracing::error!("journal names {}", outside.display());
            return Err(ServerError::at(&path, "invalid path in save journal"));
        }
        // Recovery precedes the disk header check. Validate the committed header
        // before replacing any chunks or retiring an incompatible world's journal.
        for (relative, data) in &journal.0 {
            if relative == Path::new("world.json") {
                Metadata::decode(&dir.join(relative), data)?;
            }
        }
        journal.apply(dir)?;
        tracing::info!(
            "finished an interrupted save of {} files in {}",
            journal.0.len(),
            dir.display()
        );
        Ok(())
    }

    /// Accept only the files that a save batch can contain.
    fn allows(path: &Path) -> bool {
        let parts: Vec<_> = path.components().collect();
        match parts.as_slice() {
            [Component::Normal(name)] => *name == "world.json",
            [Component::Normal(parent), Component::Normal(_)] => {
                Self::DIRS.iter().any(|dir| parent == dir)
            },
            _ => false,
        }
    }

    /// Replace every file, which gives the same result however often it runs.
    fn apply(&self, dir: &Path) -> Result<(), ServerError> {
        for (path, data) in &self.0 {
            WorldSave::write(&dir.join(path), data)?;
        }
        for subdir in Self::DIRS {
            Self::sync(&dir.join(subdir))?;
        }
        Self::sync(dir)?;
        let path = dir.join(Self::FILE);
        fs::remove_file(&path).map_err(|e| {
            tracing::error!("cannot remove {}: {e}", path.display());
            ServerError::at(&path, e)
        })?;
        // A journal that came back after a crash would undo later changes.
        Self::sync(dir)
    }

    /// Make renames and removals in a directory survive a power failure.
    fn sync(dir: &Path) -> Result<(), ServerError> {
        // Only Unix can open a directory as a file.
        if cfg!(unix) {
            fs::File::open(dir).and_then(|dir| dir.sync_all()).map_err(
                |e| {
                    tracing::error!("cannot sync {}: {e}", dir.display());
                    ServerError::at(dir, e)
                },
            )?;
        }
        Ok(())
    }
}
