use std::{
    fs::{File, TryLockError},
    io,
    path::Path,
};

use crate::ServerError;

/// Exclusive ownership of a world directory across processes.
///
/// The operating system releases it with the file handle, even after a crash,
/// so the empty lock file stays behind and never needs cleaning up.
pub(crate) struct WorldLock {
    _file: File,
}

impl WorldLock {
    const FILE: &str = "session.lock";

    /// Fail immediately if any server or menu operation owns the directory.
    pub(crate) fn acquire(dir: &Path) -> Result<Self, ServerError> {
        let path = dir.join(Self::FILE);
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|e| ServerError::at(&path, e))?;
        match file.try_lock() {
            Ok(()) => tracing::debug!("locked {}", dir.display()),
            Err(TryLockError::WouldBlock) => {
                tracing::warn!("{} is already in use", dir.display());
                return Err(ServerError::at(
                    dir,
                    "world is in use by another session",
                ));
            },
            // Some network filesystems cannot lock, but can still hold a world.
            Err(TryLockError::Error(e))
                if e.kind() == io::ErrorKind::Unsupported =>
            {
                tracing::warn!("cannot lock {}: {e}", dir.display());
            },
            Err(TryLockError::Error(e)) => {
                tracing::error!("cannot lock {}: {e}", dir.display());
                return Err(ServerError::at(&path, e));
            },
        }
        Ok(Self { _file: file })
    }
}
