// Keep menu operations independent of the running server and its writer.
mod catalog;
pub use catalog::{Catalog, WorldEntry, WorldSummary};

mod journal;
use journal::Journal;

mod lock;
use lock::WorldLock;

mod queue;
pub(crate) use queue::{ModeOverride, SaveQueue, SavedPlayer};

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use bevy::{math::DVec3, prelude::Resource};
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;
use voxelith_climate::GameTime;
use voxelith_core::{
    BlockRegistry, Chunk, ChunkPos, Content, GameMode, SavedInventory, Vitals,
};
use voxelith_protocol::PlayerPose;
use voxelith_worldgen::{Generator, WorldGenConfig};

use crate::{ServerConfig, ServerError, WorldRules};

/// Preserve the optional override separately from the effective session mode.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TypedBuilder)]
pub struct PlayerSave {
    pub pose: PlayerPose,
    #[builder(default)]
    pub game_mode: Option<GameMode>,
    // Only new admissions get fresh meters. Existing files must contain survival state.
    #[builder(default = Vitals::fresh())]
    pub vitals: Vitals,
    // Runtime IDs can change between sessions when packs are edited.
    pub inventory: SavedInventory,
    /// Count offline decay from the same instant as the inventory snapshot.
    // A world-start default would charge new players for time before admission.
    pub last_spoil_hour: i64,
}

/// Files and terrain shared with background readers and writers.
#[derive(Resource, Clone)]
pub struct WorldSave {
    dir: PathBuf,
    // The generator caches the spawn and derives weather from the saved seed.
    pub(crate) generator: Arc<Generator>,
    // Background writers share the lock, so the last one releases it.
    lock: Option<Arc<WorldLock>>,
}

#[derive(Clone, Debug, Serialize, Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
struct Metadata {
    format_version: u32,
    last_played: u64,
    total_hours: f64,
    // Keep the session rules together across creation, saves and offline renames.
    rules: WorldRules,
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

impl Metadata {
    /// Record the same header for initial creation and every journaled snapshot.
    fn new(rules: WorldRules, time: GameTime) -> Self {
        // Wall time orders saves even when the simulated clock is paused.
        let last_played = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        Self::builder()
            .format_version(Chunk::SAVE_FORMAT)
            .last_played(last_played)
            .total_hours(time.total_hours)
            .rules(rules)
            .build()
    }

    /// Share version and world validation between actual admission and the menu.
    fn decode(path: &Path, bytes: &[u8]) -> Result<Self, ServerError> {
        // Report an unsupported version before validating layout-specific fields.
        let Header { format_version } = serde_json::from_slice(bytes)
            .map_err(|e| ServerError::at(path, e))?;
        if format_version != i64::from(Chunk::SAVE_FORMAT) {
            return Err(ServerError::at(
                path,
                format!("unsupported format_version {format_version}"),
            ));
        }
        let meta: Self = serde_json::from_slice(bytes)
            .map_err(|e| ServerError::at(path, e))?;
        if meta.rules.border < 0 {
            return Err(ServerError::at(path, "negative world border"));
        }
        if meta.total_hours < 0. {
            return Err(ServerError::at(path, "negative world time"));
        }
        Ok(meta)
    }
}

/// A validated world whose directory has not been changed yet.
///
/// Startup can still fail on the content pack, which must not leave a new
/// world behind.
#[derive(TypedBuilder)]
pub(crate) struct OpenWorld {
    pub(crate) save: WorldSave,
    pub(crate) rules: WorldRules,
    pub(crate) time: GameTime,
    // Existing worlds are locked before their first byte is read.
    #[builder(default)]
    lock: Option<WorldLock>,
}

impl OpenWorld {
    /// Read an existing world, or describe the requested one without writing it.
    pub(crate) fn load(
        config: &ServerConfig,
        registry: &BlockRegistry,
    ) -> Result<Self, ServerError> {
        let terrain = WorldGenConfig::load(&config.content_root, registry)?;
        Self::read(config, terrain).inspect_err(|err| {
            tracing::error!(
                "failed to open world {}: {err}",
                config.world_dir.display()
            );
        })
    }

    /// Adopt the saved seed and border together so terrain cannot change on reopen.
    fn read(
        config: &ServerConfig,
        terrain: WorldGenConfig,
    ) -> Result<Self, ServerError> {
        let dir = &config.world_dir;
        let path = dir.join("world.json");
        // Leave directories without a world untouched, including by a lock file.
        let lock =
            path.exists().then(|| WorldLock::acquire(dir)).transpose()?;
        if lock.is_some() {
            Journal::recover(dir)?;
        }
        // Existing worlds use the saved calendar bounds, independent of menu limits.
        let (rules, time) = if let Some(bytes) = WorldSave::read(&path)? {
            let meta = Metadata::decode(&path, &bytes)?;
            (
                meta.rules,
                GameTime {
                    total_hours: meta.total_hours,
                },
            )
        } else {
            // A catalog entry can disappear between selection and admission.
            // Fail before creating any files or mixing a new seed into old chunks.
            let creation = config.creation.as_ref().ok_or_else(|| {
                ServerError::at(&path, "missing world metadata")
            })?;
            creation.validate().map_err(|e| ServerError::at(&path, e))?;
            (creation.clone(), creation.calendar.new_world())
        };
        let generator = Generator::new(rules.seed, rules.border, terrain);
        let save = WorldSave {
            dir: dir.to_owned(),
            generator: Arc::new(generator),
            lock: None,
        };
        Ok(Self::builder()
            .save(save)
            .rules(rules)
            .time(time)
            .lock(lock)
            .build())
    }

    /// Write a new world, or adopt the existing one, and keep it locked.
    pub(crate) fn commit(
        self,
    ) -> Result<(WorldSave, WorldRules, GameTime), ServerError> {
        let Self {
            mut save,
            rules,
            time,
            lock,
        } = self;
        let dir = &save.dir;
        let action = if lock.is_some() { "opened" } else { "created" };
        let lock = match lock {
            Some(lock) => lock,
            None => {
                fs::create_dir_all(dir).map_err(|e| ServerError::at(dir, e))?;
                let lock = WorldLock::acquire(dir)?;
                let path = dir.join("world.json");
                // Another process may have created the same world in the meantime.
                if path.exists() {
                    return Err(ServerError::at(&path, "world already exists"));
                }
                let header = Metadata::new(rules.clone(), time);
                WorldSave::write_json(&path, &header)?;
                lock
            },
        };
        for subdir in [dir.join("chunks"), dir.join("players")] {
            fs::create_dir_all(&subdir)
                .map_err(|e| ServerError::at(&subdir, e))?;
        }
        // Report the persisted identity only after the world is usable.
        tracing::info!(
            "{action} world {} (seed={}, border={}, calendar={:?}, total_hours={})",
            dir.display(),
            rules.seed,
            rules.border,
            rules.calendar,
            time.total_hours
        );
        save.lock = Some(Arc::new(lock));
        Ok((save, rules, time))
    }
}

impl WorldSave {
    /// Reject incompatible saves before starting gameplay or modifying their data.
    pub fn open_or_create(
        config: &ServerConfig,
        registry: &BlockRegistry,
    ) -> Result<(Self, GameTime), ServerError> {
        // Direct file users only need the locked save and its persisted instant.
        let (save, _, time) = OpenWorld::load(config, registry)?.commit()?;
        Ok((save, time))
    }

    /// Copy the paths and generator for a job that only reads.
    ///
    /// Cancelled loads can outlive the server and must not keep the world locked.
    pub(crate) fn reader(&self) -> Self {
        Self {
            lock: None,
            ..self.clone()
        }
    }

    /// Return the cached spawn selected from this world's terrain.
    pub fn spawn(&self) -> DVec3 {
        self.generator.spawn_point()
    }

    /// Share the derived weather seed without exposing the terrain seed to clients.
    pub(crate) fn climate_seed(&self) -> u64 {
        self.generator.climate_seed()
    }

    /// Keep client weather on the terrain generator's latitude scale.
    pub(crate) fn polar_equator_distance(&self) -> f64 {
        voxelith_climate::Latitude::POLAR_EQUATOR_DISTANCE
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
        // Never follow a stale temporary link outside the world during a catalog rename.
        // Discard an interrupted write before atomically claiming its temporary name.
        fs::File::create_new(&temp)
            .or_else(|e| {
                if e.kind() != io::ErrorKind::AlreadyExists {
                    return Err(e);
                }
                fs::remove_file(&temp)?;
                fs::File::create_new(&temp)
            })
            .and_then(|mut file| {
                // Keep the previous version in place if the device rejects the flush.
                file.write_all(data)?;
                file.sync_all()
            })
            .and_then(|()| fs::rename(&temp, path))
            .map_err(|e| ServerError::at(path, e))
            // Report bulk writes once per flush, keeping file paths for debugging.
            .inspect(|()| tracing::debug!("saved {}", path.display()))
            .inspect_err(|e| tracing::error!("save failed: {e}"))
    }

    /// Serialize metadata and player snapshots before touching the temporary file.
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
        content: &Content,
    ) -> Result<Option<Chunk>, ServerError> {
        let path = self.chunk_path(pos);
        Self::read(&path)?
            .map(|bytes| {
                Chunk::from_saved_bytes(&bytes, content)
                    .map_err(|e| ServerError::at(&path, e))
            })
            .transpose()
    }

    /// Persist a snapshot using stable block and item codes.
    pub fn save_chunk(
        &self,
        pos: ChunkPos,
        chunk: &Chunk,
        content: &Content,
    ) -> Result<(), ServerError> {
        Self::write(&self.chunk_path(pos), &chunk.to_saved_bytes(content))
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

    /// Restore the full player snapshot, distinguishing new players from unreadable saves.
    pub fn load_player(
        &self,
        name: &str,
    ) -> Result<Option<PlayerSave>, ServerError> {
        let path = self.player_path(name)?;
        Self::read(&path)?
            .map(|bytes| {
                serde_json::from_slice(&bytes)
                    .map_err(|e| ServerError::at(&path, e))
            })
            .transpose()
    }
}
