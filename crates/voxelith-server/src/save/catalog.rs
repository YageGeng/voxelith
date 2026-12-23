//! Offline world selection and maintenance for a single saves directory.
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

use typed_builder::TypedBuilder;
use voxelith_climate::CalendarConfig;
use voxelith_core::GameMode;

use super::{Journal, Metadata, WorldLock, WorldSave};
use crate::ServerError;

/// Discover worlds without starting a generator or creating missing files.
pub struct Catalog {
    saves: PathBuf,
}

/// Keep the folder accessible even when its metadata cannot be opened.
#[derive(Debug)]
pub struct WorldEntry {
    pub folder: String,
    pub dir: PathBuf,
    pub summary: Result<WorldSummary, String>,
}

/// Display the saved instant using the calendar of that particular world.
#[derive(Debug, TypedBuilder)]
pub struct WorldSummary {
    pub name: String,
    pub game_mode: GameMode,
    pub total_hours: f64,
    pub calendar: CalendarConfig,
    pub last_played: u64,
}

impl From<Metadata> for WorldSummary {
    /// Keep generation details and private world rules out of the menu.
    fn from(meta: Metadata) -> Self {
        Self::builder()
            .name(meta.rules.name)
            .game_mode(meta.rules.game_mode)
            .total_hours(meta.total_hours)
            .calendar(meta.rules.calendar)
            .last_played(meta.last_played)
            .build()
    }
}

impl Catalog {
    // Reserve bytes for a device-name prefix and numeric suffix even with four-byte characters.
    const MAX_BASE_CHARS: usize = 56;

    /// Bind operations to the saves root, which may not exist until first play.
    pub fn new(saves: PathBuf) -> Self {
        Self { saves }
    }

    /// Accept only real direct children, never the root, traversal or a symlink.
    fn check_dir(&self, dir: &Path) -> Result<(), ServerError> {
        if dir.parent() != Some(&self.saves)
            || dir.file_name().is_none()
            || !dir
                .symlink_metadata()
                .map_err(|e| ServerError::at(dir, e))?
                .is_dir()
        {
            return Err(ServerError::at(
                dir,
                "expected a direct world directory",
            ));
        }
        Ok(())
    }

    /// Read a regular header without following links to another world.
    fn read(path: &Path) -> Result<Vec<u8>, ServerError> {
        if !path
            .symlink_metadata()
            .map_err(|e| ServerError::at(path, e))?
            .is_file()
        {
            return Err(ServerError::at(path, "expected a regular world file"));
        }
        fs::read(path).map_err(|e| ServerError::at(path, e))
    }

    /// List newest worlds first, with unreadable entries last and stable ties.
    pub fn list(&self) -> Vec<WorldEntry> {
        let dirs = match fs::read_dir(&self.saves) {
            Ok(dirs) => dirs,
            Err(e) => {
                if e.kind() != io::ErrorKind::NotFound {
                    tracing::warn!(
                        "cannot list saves in {}: {e}",
                        self.saves.display()
                    );
                }
                return Vec::new();
            },
        };
        let mut entries = Vec::new();
        for result in dirs {
            let entry = match result {
                Ok(entry) => entry,
                Err(e) => {
                    tracing::warn!(
                        "cannot read entry in {}: {e}",
                        self.saves.display()
                    );
                    continue;
                },
            };
            // read_dir supplies direct children. Never traverse a link or an unknown type.
            if !entry.file_type().is_ok_and(|ty| ty.is_dir()) {
                continue;
            }
            let dir = entry.path();
            let path = dir.join("world.json");
            let summary = Self::read(&path)
                .and_then(|bytes| Metadata::decode(&path, &bytes))
                .map(WorldSummary::from)
                .map_err(|e| e.to_string());
            entries.push(WorldEntry {
                folder: entry.file_name().to_string_lossy().into_owned(),
                dir,
                summary,
            });
        }
        let played = |entry: &WorldEntry| {
            entry.summary.as_ref().ok().map(|s| s.last_played)
        };
        entries.sort_by(|a, b| {
            played(b)
                .cmp(&played(a))
                .then_with(|| a.folder.cmp(&b.folder))
        });
        entries
    }

    /// Select the first unused numbered variant, keeping the unnumbered base first.
    fn numbered(base: &str, mut taken: impl FnMut(&str) -> bool) -> String {
        let mut candidate = base.to_owned();
        let mut n = 2;
        while taken(&candidate) {
            candidate = format!("{base} ({n})");
            n += 1;
        }
        candidate
    }

    /// Suggest a portable component with space for numbering even at four bytes per character.
    pub fn new_folder(&self, name: &str) -> PathBuf {
        let mut base: String = name
            .trim()
            .chars()
            .take(Self::MAX_BASE_CHARS)
            .map(|c| {
                if c.is_control()
                    || matches!(
                        c,
                        '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
                    )
                {
                    '_'
                } else {
                    c
                }
            })
            .collect();
        base.truncate(base.trim_end_matches(['.', ' ']).len());
        if base.is_empty() {
            base.push_str("world");
        }
        // Device names are reserved on Windows even when followed by an extension.
        let stem = base
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || stem
                .strip_prefix("COM")
                .or_else(|| stem.strip_prefix("LPT"))
                .is_some_and(|s| {
                    s.len() == 1 && s.starts_with(|c: char| c.is_ascii_digit())
                })
        {
            base.insert(0, '_');
        }
        // Include files and dangling links as collisions even on case-sensitive hosts.
        let occupied = fs::read_dir(&self.saves).and_then(|entries| {
            entries
                .map(|entry| {
                    Ok(entry?.file_name().to_string_lossy().to_lowercase())
                })
                .collect::<io::Result<HashSet<_>>>()
        });
        self.saves
            .join(Self::numbered(&base, |name| match &occupied {
                Ok(names) => names.contains(&name.to_lowercase()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => false,
                // An incomplete listing cannot rule out a collision, including a dangling link.
                Err(_) => self.saves.join(name).symlink_metadata().is_ok(),
            }))
    }

    /// Number display names independently of folders, which survive renames.
    pub fn unique_name(entries: &[WorldEntry], base: &str) -> String {
        // Reuse the caller's snapshot so opening and confirming a form never reread headers.
        let names: HashSet<_> = entries
            .iter()
            .filter_map(|entry| {
                entry.summary.as_ref().ok().map(|s| s.name.as_str())
            })
            .collect();
        Self::numbered(base, |name| names.contains(name))
    }

    /// Rename an offline world without changing its folder or last-played time.
    pub fn rename(&self, dir: &Path, name: &str) -> Result<(), ServerError> {
        self.check_dir(dir)?;
        let _lock = WorldLock::acquire(dir)?;
        // An unfinished save would restore the old name on the next open.
        Journal::recover(dir)?;
        let path = dir.join("world.json");
        let bytes = Self::read(&path)?;
        // Validate the full record before rewriting it with a different name.
        let mut meta = Metadata::decode(&path, &bytes)?;
        name.clone_into(&mut meta.rules.name);
        WorldSave::write_json(&path, &meta)?;
        tracing::info!("renamed world {}", dir.display());
        Ok(())
    }

    /// Delete a direct child even when its header is missing or incompatible.
    pub fn delete(&self, dir: &Path) -> Result<(), ServerError> {
        self.check_dir(dir)?;
        let _lock = WorldLock::acquire(dir)?;
        fs::remove_dir_all(dir).map_err(|e| ServerError::at(dir, e))?;
        tracing::info!("deleted world {}", dir.display());
        Ok(())
    }
}
