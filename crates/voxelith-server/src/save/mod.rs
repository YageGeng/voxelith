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

use bevy::{
    math::{DVec3, IVec2},
    platform::collections::HashMap,
    prelude::Resource,
};
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;
use voxelith_climate::GameTime;
use voxelith_core::{
    BlockPos, BlockRegistry, Chunk, ChunkPos, CodecError, ColumnPos, Content,
    Deeds, Fauna, GameMode, Herd, MapSheet, Plight, Readings, SavedDealings,
    SavedInventory, SavedItem, SheetPos, Vitals, Waypoints, WorldBorder,
};
use voxelith_protocol::PlayerPose;
use voxelith_worldgen::{Generator, WorldGenConfig};

use crate::{ServerConfig, ServerError, WorldRules, wildlife::Carried};

/// Preserve the optional override separately from the effective session mode.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TypedBuilder)]
pub struct PlayerSave {
    pub pose: PlayerPose,
    #[builder(default)]
    pub game_mode: Option<GameMode>,
    // Only new admissions get fresh meters. Existing files must contain survival state.
    #[builder(default = Vitals::fresh())]
    pub vitals: Vitals,
    /// The bed to return to after death, which may be gone by then.
    #[builder(default)]
    pub bed: Option<BlockPos>,
    /// What the handbook ticks off, for good.
    #[builder(default)]
    pub deeds: Deeds,
    /// The marks on the map. The picture below them has files of its own.
    #[builder(default)]
    pub waypoints: Waypoints,
    /// What a prospecting pick has told about the land.
    #[builder(default)]
    pub readings: Readings,
    /// The hour in which the present life began, for whoever wants to live through a winter.
    pub born: f64,
    /// The hour in which the last winter began that this player has seen.
    #[builder(default)]
    pub winter: Option<f64>,
    /// The animal in the arms, which gets out when the player comes back.
    #[builder(default)]
    pub carried: Option<Carried>,
    // Runtime IDs can change between sessions when packs are edited.
    pub inventory: SavedInventory,
    /// Count offline decay from the same instant as the inventory snapshot.
    // A world-start default would charge new players for time before admission.
    pub last_spoil_hour: i64,
}

/// Files and terrain shared with background readers and writers.
#[derive(Resource, Clone, TypedBuilder)]
pub struct WorldSave {
    dir: PathBuf,
    // The generator caches the spawn and derives weather from the saved seed.
    pub(crate) generator: Arc<Generator>,
    /// Everybody has to be inside of it.
    border: WorldBorder,
    // Background writers share the lock, so the last one releases it.
    #[builder(default)]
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
    /// What has changed hands with traders in the week of each of them.
    #[serde(default)]
    stalls: Vec<(BlockPos, SavedDealings)>,
}

// Read the version independently because other formats have different fields.
#[derive(Deserialize)]
struct Header {
    format_version: i64,
}

impl PlayerSave {
    /// Find out whether anybody can go on from here, before the player gets into the world.
    /// Out there no land ever loads, and some numbers would keep the server busy for good.
    fn validate(&self, border: WorldBorder) -> Result<(), &'static str> {
        let Self { pose, vitals, .. } = self;
        let body = pose.bounds();
        if !pose.is_finite() || !border.contains_body(&body) {
            return Err("the position is outside of the world");
        }
        if !vitals.is_valid() {
            return Err("impossible vitals");
        }
        if !self.inventory.is_valid() {
            return Err("invalid stack in the inventory");
        }
        let place =
            |bed: BlockPos| bed.in_world() && border.contains_block(bed);
        if !self.bed.is_none_or(place) {
            return Err("the bed is outside of the world");
        }
        if !self.waypoints.is_valid(border) {
            return Err("impossible waypoints");
        }
        if !self.readings.is_valid(border) {
            return Err("impossible readings");
        }
        let hours = [self.born, self.last_spoil_hour as f64];
        let mut hours = hours.into_iter().chain(self.winter);
        if !hours.all(|hour| Chunk::HOURS.contains(&hour)) {
            return Err("impossible world time");
        }
        let sound = |Carried { own, .. }: &Carried| {
            own.is_valid()
                && own.health > 0.
                && matches!(own.plight, Plight::Free)
        };
        if !self.carried.as_ref().is_none_or(sound) {
            return Err("invalid animal in the arms");
        }
        Ok(())
    }
}

impl ServerError {
    /// Retain the failing save path for both codec and filesystem errors.
    fn at(path: &Path, error: impl std::fmt::Display) -> Self {
        Self::World(format!("{}: {error}", path.display()))
    }
}

impl Metadata {
    /// Record the same header for initial creation and every journaled snapshot.
    fn new(
        rules: WorldRules,
        time: GameTime,
        stalls: Vec<(BlockPos, SavedDealings)>,
    ) -> Self {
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
            .stalls(stalls)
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
        meta.rules
            .validate()
            .map_err(|e| ServerError::at(path, e))?;
        if !Chunk::HOURS.contains(&meta.total_hours) {
            return Err(ServerError::at(path, "impossible world time"));
        }
        Ok(meta)
    }
}

/// A validated world whose directory has not been changed yet.
///
/// Startup can still fail on the content pack, which must not leave a new
/// world behind.
#[derive(TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub struct OpenWorld {
    // Existing worlds are locked before their first byte is read.
    pub(crate) save: WorldSave,
    pub(crate) rules: WorldRules,
    pub(crate) time: GameTime,
    pub(crate) stalls: Vec<(BlockPos, SavedDealings)>,
}

impl OpenWorld {
    /// Read an existing world, or describe the requested one without writing it.
    pub fn load(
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
        let (rules, time, stalls) = if let Some(bytes) = WorldSave::read(&path)?
        {
            let meta = Metadata::decode(&path, &bytes)?;
            (
                meta.rules,
                GameTime {
                    total_hours: meta.total_hours,
                },
                meta.stalls,
            )
        } else {
            // A catalog entry can disappear between selection and admission.
            // Fail before creating any files or mixing a new seed into old chunks.
            let creation = config.creation.as_ref().ok_or_else(|| {
                ServerError::at(&path, "missing world metadata")
            })?;
            creation.validate().map_err(|e| ServerError::at(&path, e))?;
            (
                creation.clone(),
                creation.calendar.new_world_in(creation.start_season),
                Vec::new(),
            )
        };
        let generator = Generator::new(rules.seed, rules.border, terrain)
            .starting_in(rules.start_season)
            .with_ores(rules.ore);
        let save = WorldSave::builder()
            .dir(dir.to_owned())
            .generator(Arc::new(generator))
            .border(WorldBorder(rules.border))
            .lock(lock.map(Arc::new))
            .build();
        let world = Self::builder().save(save).rules(rules);
        Ok(world.time(time).stalls(stalls).build())
    }

    /// Write a new world, or adopt the existing one, and keep it locked.
    pub fn commit(
        self,
    ) -> Result<(WorldSave, WorldRules, GameTime), ServerError> {
        let Self {
            mut save,
            rules,
            time,
            stalls: _,
        } = self;
        let dir = &save.dir;
        let action = if save.lock.is_some() {
            "opened"
        } else {
            fs::create_dir_all(dir).map_err(|e| ServerError::at(dir, e))?;
            let lock = WorldLock::acquire(dir)?;
            WorldSave::check_links(dir)?;
            let path = dir.join("world.json");
            // Another process may have created the same world in the meantime.
            if path.exists() {
                return Err(ServerError::at(&path, "world already exists"));
            }
            let header = Metadata::new(rules.clone(), time, Vec::new());
            WorldSave::write_json(&path, &header)?;
            save.lock = Some(Arc::new(lock));
            "created"
        };
        for subdir in Journal::DIRS.map(|name| dir.join(name)) {
            fs::create_dir_all(&subdir)
                .map_err(|e| ServerError::at(&subdir, e))?;
        }
        // Whatever is in the place of the maps, the next save tries again.
        let maps = dir.join(WorldSave::MAPS);
        if let Err(e) = fs::create_dir_all(&maps) {
            tracing::warn!("no map can be saved in {}: {e}", maps.display());
        }
        // Report the persisted identity only after the world is usable.
        tracing::info!(
            "{action} world {} (seed={}, border={}, calendar={:?}, start_season={:?}, total_hours={})",
            dir.display(),
            rules.seed,
            rules.border,
            rules.calendar,
            rules.start_season,
            time.total_hours
        );
        Ok((save, rules, time))
    }
}

impl WorldSave {
    /// The drops that lie where no land is in memory.
    pub(super) const STRAYS: &str = "drops.bin";
    /// The sheets of all maps. The game goes on without them.
    const MAPS: &str = "maps";
    /// The longest name of a player. Every file system takes one of this length.
    const NAME: usize = 32;

    /// Refuse a world with a link in the place of one of its own directories. Whatever goes
    /// in there would end up somewhere else. The notes on the players look after their own
    /// place, because the game goes on without them. The caller reports the error.
    fn check_dirs(dir: &Path, names: &[&str]) -> Result<(), ServerError> {
        for name in names {
            let path = dir.join(name);
            match path.symlink_metadata() {
                Ok(meta) if meta.is_dir() => {},
                // The next write creates it.
                Err(e) if e.kind() == io::ErrorKind::NotFound => {},
                Ok(_) => {
                    let reason = "expected a real directory inside the world";
                    return Err(ServerError::at(&path, reason));
                },
                Err(e) => return Err(ServerError::at(&path, e)),
            }
        }
        Ok(())
    }

    /// Do the same before a world opens. Only a link in the place of the maps is a reason to
    /// refuse it, because the game goes on without them if there is something else.
    fn check_links(dir: &Path) -> Result<(), ServerError> {
        Self::check_dirs(dir, &Journal::DIRS)?;
        if dir.join(Self::MAPS).is_symlink() {
            Self::check_dirs(dir, &[Self::MAPS])?;
        }
        Ok(())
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

    /// Only a missing file permits fresh generation or a default spawn.
    fn read(path: &Path) -> Result<Option<Vec<u8>>, ServerError> {
        match fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(ServerError::at(path, e)),
        }
    }

    /// Make renames in a directory survive a power failure.
    fn sync(dir: &Path) -> Result<(), ServerError> {
        // Only Unix can open a directory as a file.
        if cfg!(unix) {
            fs::File::open(dir)
                .and_then(|dir| dir.sync_all())
                .map_err(|e| ServerError::at(dir, e))?;
        }
        Ok(())
    }

    /// Replace one file atomically, preserving the previous save on failure.
    fn write(path: &Path, data: &[u8]) -> Result<(), ServerError> {
        Self::replace(path, data)
            .inspect_err(|e| tracing::error!("save failed: {e}"))
    }

    /// Replace one file like [`WorldSave::write`], and leave it to the caller to report
    /// failures.
    fn replace(path: &Path, data: &[u8]) -> Result<(), ServerError> {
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

    /// Name the file with all animals of one column.
    fn fauna_path(&self, column: ColumnPos) -> PathBuf {
        let [x, z] = column.to_array();
        self.dir.join("wildlife").join(format!("{x}_{z}.bin"))
    }

    /// Restore the animals of a column, or settle those that its seed has always had.
    ///
    /// Returns nothing if the file is damaged, and an error if nobody can read it right now.
    /// Workers can outlive the session, so they leave it to the owner of the world to
    /// [put the file aside](Self::put_fauna_aside).
    pub(crate) fn fauna(
        &self,
        column: ColumnPos,
        content: &Content,
        now: GameTime,
    ) -> Result<Option<Fauna>, ServerError> {
        let path = self.fauna_path(column);
        if let Some(bytes) = Self::read(&path)? {
            let fauna = Fauna::from_saved_bytes(&bytes, column, content);
            return Ok(fauna
                .inspect_err(|err| {
                    tracing::error!("damaged {}: {err}", path.display());
                })
                .ok());
        }
        let dens = self.generator.dens(&content.animals, column);
        let herds = dens.map(|den| {
            Herd::builder()
                .species(den.species)
                .home(den.ground)
                .room(den.size)
                .stock(den.size.into())
                .hour(now.total_hours)
                .build()
        });
        Ok(Some(Fauna {
            herds: herds.collect(),
            ..Fauna::default()
        }))
    }

    /// Keep the damaged file of a column out of the way of the next save.
    pub(crate) fn put_fauna_aside(
        &self,
        column: ColumnPos,
    ) -> Result<(), ServerError> {
        // Somebody can have replaced a directory since the world was opened.
        Self::check_dirs(&self.dir, &Journal::DIRS)?;
        Self::put_aside(&self.fauna_path(column))
    }

    /// Give a damaged file another name, where neither the next save nor the next damage
    /// replaces it.
    fn put_aside(path: &Path) -> Result<(), ServerError> {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        let seconds = since.unwrap_or_default().as_secs();
        let kept = (seconds..)
            .map(|name| path.with_added_extension(format!("damaged-{name}")))
            .find(|kept| !kept.exists())
            .expect("a name that is free");
        fs::rename(path, &kept).map_err(|e| ServerError::at(path, e))?;
        tracing::warn!("moved {} to {}", path.display(), kept.display());
        Ok(())
    }

    /// Read the drops that lay outside of all layers in memory at the last save.
    ///
    /// The world goes on without those that nobody can read, and keeps their file.
    pub(crate) fn load_strays(
        &self,
        content: &Content,
    ) -> Result<Vec<SavedItem>, ServerError> {
        let path = self.dir.join(Self::STRAYS);
        let Some(bytes) = Self::read(&path)? else {
            return Ok(Vec::new());
        };
        SavedItem::from_saved_bytes(&bytes, content).or_else(|err| {
            tracing::error!("damaged {}: {err}", path.display());
            Self::put_aside(&path).map(|()| Vec::new())
        })
    }

    /// Name the files of a player. Only names that can be the name of a file are any good,
    /// because two of them that differ in anything else would share one. Small and large
    /// letters are the same, as they are on some drives.
    pub(crate) fn file_name(name: &str) -> Result<String, ServerError> {
        let plain = |c: char| c.is_ascii_alphanumeric() || "_-".contains(c);
        if name.is_empty()
            || name.len() > Self::NAME
            || !name.chars().all(plain)
        {
            return Err(ServerError::World(format!(
                "a player name has 1 to {} letters from a to z, digits, _ or -",
                Self::NAME
            )));
        }
        Ok(name.to_ascii_lowercase())
    }

    /// Describe an error to a client, which has no business with the folders around the
    /// world.
    pub(crate) fn report(&self, err: &ServerError) -> String {
        let folder = self.dir.file_name().unwrap_or_default();
        let folder = folder.to_string_lossy();
        err.to_string()
            .replace(&self.dir.display().to_string(), &folder)
    }

    /// Locate the snapshot of a player.
    fn player_path(&self, name: &str) -> Result<PathBuf, ServerError> {
        let name = Self::file_name(name)?;
        Ok(self.dir.join("players").join(format!("{name}.json")))
    }

    /// Locate one sheet of the map of a player. No name has a dot in it.
    fn sheet_path(
        &self,
        name: &str,
        SheetPos(IVec2 { x, y: z }): SheetPos,
    ) -> Result<PathBuf, ServerError> {
        let name = Self::file_name(name)?;
        Ok(self
            .dir
            .join(Self::MAPS)
            .join(format!("{name}.{x}.{z}.bin")))
    }

    /// Read one sheet of a map, which is empty where the player has never been.
    ///
    /// Returns the damage if there is any, and an error if nobody can read the file right now.
    fn load_sheet(
        path: &Path,
    ) -> Result<Result<MapSheet, CodecError>, ServerError> {
        let bytes = Self::read(path)?;
        Ok(bytes.map_or_else(
            || Ok(MapSheet::default()),
            |bytes| MapSheet::from_saved_bytes(&bytes),
        ))
    }

    /// Add what a player has seen to the file of a sheet. A damaged file makes room, and the
    /// player draws that sheet anew.
    fn merge_sheet(path: &Path, newer: &MapSheet) -> Result<(), ServerError> {
        let mut sheet = match Self::load_sheet(path)? {
            Ok(sheet) => sheet,
            Err(err) => {
                Self::put_aside(path)?;
                tracing::error!("damaged {}: {err}", path.display());
                MapSheet::default()
            },
        };
        sheet.overlay(newer);
        Self::replace(path, &sheet.to_saved_bytes())
    }

    /// Bring the sheets of some maps to the disk, each on its own. Nobody loses a world over a
    /// map, so whatever cannot get there only leaves the list.
    ///
    /// Returns the first thing that has gone wrong, and leaves the report to the caller.
    fn write_maps(
        &self,
        maps: &mut HashMap<PathBuf, Arc<MapSheet>>,
    ) -> Result<(), ServerError> {
        if maps.is_empty() {
            return Ok(());
        }
        let dir = self.dir.join(Self::MAPS);
        // Somebody can have replaced the directory since the world was opened.
        let ready = Self::check_dirs(&self.dir, &[Self::MAPS]).and_then(|()| {
            fs::create_dir_all(&dir).map_err(|e| ServerError::at(&dir, e))
        });
        let mut trouble = ready.err();
        if trouble.is_none() {
            maps.retain(|path, newer| {
                let result = Self::merge_sheet(path, newer);
                let saved = result.is_ok();
                trouble = trouble.take().or(result.err());
                saved
            });
            if let Err(err) = Self::sync(&dir) {
                // Any of them could be gone after a power failure.
                maps.clear();
                trouble = trouble.or(Some(err));
            }
        } else {
            maps.clear();
        }
        trouble.map_or(Ok(()), Err)
    }

    /// Locate the notes on a player, which are no part of the save format.
    pub(crate) fn playlog_path(
        &self,
        name: &str,
    ) -> Result<PathBuf, ServerError> {
        let name = Self::file_name(name)?;
        Ok(self.dir.join("playlog").join(format!("{name}.csv")))
    }

    /// Restore the full player snapshot, distinguishing new players from unreadable saves.
    pub fn load_player(
        &self,
        name: &str,
    ) -> Result<Option<PlayerSave>, ServerError> {
        let path = self.player_path(name)?;
        Self::read(&path)?
            .map(|bytes| {
                let player: PlayerSave = serde_json::from_slice(&bytes)
                    .map_err(|e| ServerError::at(&path, e))?;
                player
                    .validate(self.border)
                    .map_err(|e| ServerError::at(&path, e))?;
                Ok(player)
            })
            .transpose()
    }
}
