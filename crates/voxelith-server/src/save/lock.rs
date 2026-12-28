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
pub struct WorldLock {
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
        Self::check(dir, file.try_lock())?;
        Ok(Self { _file: file })
    }

    /// Let nobody change a world without its lock, whatever the reason.
    fn check(
        dir: &Path,
        locked: Result<(), TryLockError>,
    ) -> Result<(), ServerError> {
        match locked {
            Ok(()) => {
                tracing::debug!("locked {}", dir.display());
                Ok(())
            },
            Err(TryLockError::WouldBlock) => {
                tracing::warn!("{} is already in use", dir.display());
                Err(ServerError::at(dir, "world is in use by another session"))
            },
            Err(TryLockError::Error(e)) => {
                tracing::error!("cannot lock {}: {e}", dir.display());
                // Two sessions could write to the same world on some network drives.
                Err(if e.kind() == io::ErrorKind::Unsupported {
                    ServerError::at(
                        dir,
                        "this drive cannot lock files, so no world on it is safe. Move \
                         the world to another drive",
                    )
                } else {
                    ServerError::at(&dir.join(Self::FILE), e)
                })
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only a real lock lets anybody in, and each refusal tells its own reason.
    #[test]
    fn nobody_gets_in_without_a_lock() {
        let dir = Path::new("saves/home");
        WorldLock::check(dir, Ok(())).expect("a lock");
        for (error, words) in [
            (TryLockError::WouldBlock, "in use by another session"),
            (
                TryLockError::Error(io::ErrorKind::Unsupported.into()),
                "cannot lock files",
            ),
            (
                TryLockError::Error(io::ErrorKind::PermissionDenied.into()),
                "permission denied",
            ),
        ] {
            let reason = WorldLock::check(dir, Err(error)).unwrap_err();
            let reason = reason.to_string();
            assert!(reason.contains(words), "{reason}");
            assert!(reason.contains("home"), "{reason}");
        }
    }
}
