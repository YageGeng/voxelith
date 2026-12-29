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
pub(super) struct Journal(Vec<Entry>);

/// One file by its path in the world directory.
#[derive(Serialize, Deserialize)]
struct Entry {
    path: PathBuf,
    data: Vec<u8>,
    /// Covers both of them, so that damage neither replaces a sound file nor goes to
    /// another one.
    checksum: u32,
}

impl Entry {
    /// Work out the checksum of what is there now.
    fn sum(path: &Path, data: &[u8]) -> u32 {
        let mut hasher = crc32fast::Hasher::new();
        hasher.update(path.as_os_str().as_encoded_bytes());
        hasher.update(data);
        hasher.finalize()
    }
}

impl Journal {
    const FILE: &str = "journal.bin";
    pub(super) const DIRS: [&str; 4] =
        ["chunks", "maps", "players", "wildlife"];
    /// The files beside them.
    const FILES: [&str; 2] = ["world.json", WorldSave::STRAYS];

    /// Add one file by its path relative to the world directory.
    pub(super) fn push(&mut self, path: &Path, data: Vec<u8>) {
        self.0.push(Entry {
            path: path.to_owned(),
            checksum: Entry::sum(path, &data),
            data,
        });
    }

    /// Commit the group, replace its files, then retire the journal.
    pub(super) fn write(&self, dir: &Path) -> Result<(), ServerError> {
        let path = dir.join(Self::FILE);
        // Somebody can have replaced a directory since the world was opened.
        WorldSave::check_dirs(dir)?;
        let bytes =
            postcard::to_stdvec(self).map_err(|e| ServerError::at(&path, e))?;
        WorldSave::write(&path, &bytes)?;
        // The journal has to be findable before the first file changes.
        Self::sync(dir)?;
        self.apply(dir)
    }

    /// Finish an interrupted save before anything reads the world.
    ///
    /// The caller must hold the world lock. Nobody may write to the world after an error.
    pub(super) fn recover(dir: &Path) -> Result<(), ServerError> {
        let path = dir.join(Self::FILE);
        WorldSave::check_dirs(dir)?;
        let Some(bytes) = WorldSave::read(&path)? else {
            return Ok(());
        };
        let damaged = |what: String| {
            tracing::error!("cannot use {}: {what}", path.display());
            ServerError::at(&path, format!("damaged save journal: {what}"))
        };
        let (journal, rest) = postcard::take_from_bytes::<Self>(&bytes)
            .map_err(|e| damaged(e.to_string()))?;
        if !rest.is_empty() {
            return Err(damaged("trailing bytes".into()));
        }
        for it in &journal.0 {
            if Entry::sum(&it.path, &it.data) != it.checksum {
                let name = it.path.display();
                return Err(damaged(format!("the checksum of {name}")));
            }
        }
        // A shared world must not be able to write anywhere else.
        if let Some(outside) =
            journal.0.iter().find(|it| !Self::allows(&it.path))
        {
            tracing::error!("journal names {}", outside.path.display());
            return Err(ServerError::at(&path, "invalid path in save journal"));
        }
        // Recovery precedes the disk header check. Validate the committed header
        // before replacing any chunks or retiring an incompatible world's journal.
        for it in &journal.0 {
            if it.path == Path::new("world.json") {
                Metadata::decode(&dir.join(&it.path), &it.data)?;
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
            [Component::Normal(name)] => {
                Self::FILES.iter().any(|file| name == file)
            },
            [Component::Normal(parent), Component::Normal(_)] => {
                Self::DIRS.iter().any(|dir| parent == dir)
            },
            _ => false,
        }
    }

    /// Replace every file, which gives the same result however often it runs.
    fn apply(&self, dir: &Path) -> Result<(), ServerError> {
        for subdir in Self::DIRS.map(|name| dir.join(name)) {
            fs::create_dir_all(&subdir)
                .map_err(|e| ServerError::at(&subdir, e))?;
        }
        for Entry { path, data, .. } in &self.0 {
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
