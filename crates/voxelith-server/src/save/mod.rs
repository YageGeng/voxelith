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
use voxelith_climate::{CalendarConfig, GameTime};
use voxelith_core::{
    BlockRegistry, Chunk, ChunkPos, Content, GameMode, SavedInventory, Vitals,
};
use voxelith_protocol::PlayerPose;
use voxelith_worldgen::{Generator, WorldGenConfig};

use crate::{ServerConfig, ServerError};

/// Choose whether a death releases the entire inventory into the world.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum DeathPenalty {
    #[default]
    Drop,
    Keep,
}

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

/// Immutable paths and identity shared with background chunk readers.
#[derive(Resource, Clone, TypedBuilder)]
#[builder(builder_method(vis = "pub(self)"), builder_type(vis = "pub(self)"))]
pub struct WorldSave {
    dir: PathBuf,
    // Renaming is an offline operation, so the name is stable for the session.
    name: String,
    // The generator caches the spawn and derives weather from the saved seed.
    pub(crate) generator: Arc<Generator>,
    // Only immutable fields belong in copies held by background readers.
    seed: i64,
    border: i32,
    calendar: CalendarConfig,
    pub(crate) game_mode: GameMode,
    pub(crate) death_penalty: DeathPenalty,
    // Background writers share the lock, so the last one releases it.
    #[builder(default, setter(skip))]
    lock: Option<Arc<WorldLock>>,
}

#[derive(Clone, Debug, Serialize, Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
struct Metadata {
    format_version: u32,
    name: String,
    last_played: u64,
    seed: i64,
    border: i32,
    calendar: CalendarConfig,
    total_hours: f64,
    // Format eight must preserve both rules explicitly, even when they match the defaults.
    game_mode: GameMode,
    death_penalty: DeathPenalty,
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
    /// Share version and world validation between actual admission and the menu.
    fn decode(path: &Path, bytes: &[u8]) -> Result<Self, ServerError> {
        // Parse valid saves once. Older layouts may only share the version field.
        let decoded = serde_json::from_slice::<Self>(bytes);
        let format_version = match &decoded {
            Ok(meta) => i64::from(meta.format_version),
            Err(err) => {
                serde_json::from_slice::<Header>(bytes)
                    .map_err(|_header_error| ServerError::at(path, err))?
                    .format_version
            },
        };
        if !(i64::from(Chunk::OLDEST_FORMAT)..=i64::from(Chunk::SAVE_FORMAT))
            .contains(&format_version)
        {
            return Err(ServerError::at(
                path,
                format!("unsupported format_version {format_version}"),
            ));
        }
        let meta = decoded.map_err(|e| ServerError::at(path, e))?;
        if meta.border < 0 {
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
pub(crate) struct OpenWorld {
    pub(crate) save: WorldSave,
    pub(crate) time: GameTime,
    // Existing worlds are locked before their first byte is read.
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
        let bytes = WorldSave::read(&path)?;
        // Read the saved identity as a unit. Creation choices never override it.
        let (name, seed, border, calendar, game_mode, death_penalty, time) =
            if let Some(bytes) = &bytes {
                let meta = Metadata::decode(&path, bytes)?;
                (
                    meta.name,
                    meta.seed,
                    meta.border,
                    meta.calendar,
                    meta.game_mode,
                    meta.death_penalty,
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
                (
                    creation.name.clone(),
                    creation.seed,
                    creation.border,
                    creation.calendar,
                    creation.game_mode,
                    creation.death_penalty,
                    creation.calendar.new_world(),
                )
            };
        let save = WorldSave::builder()
            .dir(dir.to_owned())
            .name(name)
            .generator(Arc::new(Generator::new(seed, border, terrain)))
            .seed(seed)
            .border(border)
            .calendar(calendar)
            .game_mode(game_mode)
            .death_penalty(death_penalty)
            .build();
        Ok(Self { save, time, lock })
    }

    /// Write a new world, or adopt the existing one, and keep it locked.
    pub(crate) fn commit(self) -> Result<(WorldSave, GameTime), ServerError> {
        let Self {
            mut save,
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
                WorldSave::write_json(&path, &save.metadata(time))?;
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
            save.seed,
            save.border,
            save.calendar,
            time.total_hours
        );
        save.lock = Some(Arc::new(lock));
        Ok((save, time))
    }
}

impl WorldSave {
    /// Reject incompatible saves before starting gameplay or modifying their data.
    pub fn open_or_create(
        config: &ServerConfig,
        registry: &BlockRegistry,
    ) -> Result<(Self, GameTime), ServerError> {
        OpenWorld::load(config, registry)?.commit()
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

    /// Return the seed recorded when this world was created.
    pub fn seed(&self) -> i64 {
        self.seed
    }

    /// Return the inclusive horizontal block limit recorded at creation.
    pub fn border(&self) -> i32 {
        self.border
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

    /// Expose the validated calendar for clock initialization.
    pub(crate) fn calendar(&self) -> CalendarConfig {
        self.calendar
    }

    /// Combine the immutable world identity with the captured instant for disk.
    fn metadata(&self, time: GameTime) -> Metadata {
        Metadata::builder()
            .format_version(Chunk::SAVE_FORMAT)
            .name(self.name.clone())
            // Wall time orders saves even when the simulated clock is paused.
            .last_played(SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs())
            .seed(self.seed)
            .border(self.border)
            .calendar(self.calendar)
            .game_mode(self.game_mode)
            .death_penalty(self.death_penalty)
            .total_hours(time.total_hours)
            .build()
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
