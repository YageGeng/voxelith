mod queue;
pub(crate) use queue::{ModeOverride, SaveQueue, SavedPlayer};

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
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
pub(crate) enum DeathPenalty {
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
    // The generator caches the spawn and derives weather from the saved seed.
    pub(crate) generator: Arc<Generator>,
    // Only immutable fields belong in copies held by background readers.
    seed: i64,
    border: i32,
    calendar: CalendarConfig,
    pub(crate) game_mode: GameMode,
    pub(crate) death_penalty: DeathPenalty,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
struct Metadata {
    format_version: u32,
    seed: i64,
    border: i32,
    calendar: CalendarConfig,
    total_hours: f64,
    // The default mode remains optional after the format 7 header check.
    #[serde(default)]
    game_mode: GameMode,
    // An omitted penalty on a format 7 world uses the normal drop rule.
    #[serde(default)]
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

impl WorldSave {
    /// Reject incompatible saves before starting gameplay or modifying their data.
    pub fn open_or_create(
        config: &ServerConfig,
        registry: &BlockRegistry,
    ) -> Result<(Self, GameTime), ServerError> {
        // Validate content before creating any files for a new world.
        let terrain = WorldGenConfig::load(&config.content_root, registry)?;
        Self::open(config, terrain).inspect_err(|err| {
            tracing::error!(
                "failed to open world {}: {err}",
                config.world_dir.display()
            );
        })
    }

    /// Adopt the saved seed and border together so terrain cannot change on reopen.
    fn open(
        config: &ServerConfig,
        terrain: WorldGenConfig,
    ) -> Result<(Self, GameTime), ServerError> {
        let dir = &config.world_dir;
        let path = dir.join("world.json");
        let bytes = Self::read(&path)?;
        let (seed, border, calendar, game_mode, death_penalty, time) =
            if let Some(bytes) = &bytes {
                let Header { format_version } =
                    serde_json::from_slice(bytes)
                        .map_err(|e| ServerError::at(&path, e))?;
                if format_version != i64::from(Chunk::SAVE_FORMAT) {
                    return Err(ServerError::at(
                        &path,
                        format!("unsupported format_version {format_version}"),
                    ));
                }
                // Return the initial instant separately so only the live clock advances.
                let meta: Metadata = serde_json::from_slice(bytes)
                    .map_err(|e| ServerError::at(&path, e))?;
                (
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
                (
                    config.seed,
                    config.border,
                    CalendarConfig::default(),
                    GameMode::default(),
                    DeathPenalty::default(),
                    GameTime::NEW_WORLD,
                )
            };
        // A negative half-extent would invert the limits and could overflow on negation.
        if border < 0 {
            return Err(ServerError::at(&path, "negative world border"));
        }
        // Calendar fields were validated during metadata deserialization.
        if time.total_hours < 0. {
            return Err(ServerError::at(&path, "negative world time"));
        }
        let save = Self::builder()
            .dir(dir.to_owned())
            .generator(Arc::new(Generator::new(seed, border, terrain)))
            .seed(seed)
            .border(border)
            .calendar(calendar)
            .game_mode(game_mode)
            .death_penalty(death_penalty)
            .build();
        if bytes.is_none() {
            fs::create_dir_all(dir).map_err(|e| ServerError::at(dir, e))?;
            save.save_time(time)?;
        }
        for subdir in [dir.join("chunks"), dir.join("players")] {
            fs::create_dir_all(&subdir)
                .map_err(|e| ServerError::at(&subdir, e))?;
        }
        // Report the persisted identity only after the world is usable.
        let action = if bytes.is_some() { "opened" } else { "created" };
        tracing::info!(
            "{action} world {} (seed={}, border={}, calendar={:?}, total_hours={})",
            dir.display(),
            save.seed,
            save.border,
            save.calendar,
            time.total_hours
        );
        Ok((save, time))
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
    fn save_time(&self, time: GameTime) -> Result<(), ServerError> {
        let metadata = Metadata::builder()
            .format_version(Chunk::SAVE_FORMAT)
            .seed(self.seed)
            .border(self.border)
            .calendar(self.calendar)
            .game_mode(self.game_mode)
            .death_penalty(self.death_penalty)
            .total_hours(time.total_hours)
            .build();
        Self::write_json(&self.dir.join("world.json"), &metadata)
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
