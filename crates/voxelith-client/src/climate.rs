//! Mirror the session clock and reconstruct local weather from streamed annual means.

use crate::session::SessionResources;
use bevy::{
    ecs::system::SystemParam, platform::collections::HashMap, prelude::*,
};
use std::sync::Arc;
use typed_builder::TypedBuilder;
pub use voxelith_climate::WeatherSample;
use voxelith_climate::{ClimateClock, GameTime, Hemisphere, Latitude};
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, CHUNK_SIZE, COLUMN_CELLS, ChunkPos,
    Colormap, ColormapId, ColumnPos, SeasonTint, TintSample,
};
use voxelith_mesh::{ColumnTints, PackedTint};
use voxelith_protocol::{ColumnClimate, TimeSync, Welcome};

use crate::{ClientSet, player::Motion};

pub struct ClimatePlugin;

impl Plugin for ClimatePlugin {
    /// Update the clock and evict grids before presentation samples the climate.
    fn build(&self, app: &mut App) {
        // The session creates a fresh weather sample alongside the clock.
        app.session_resource::<LocalWeather>()
            .session_cleanup::<ClientClock>()
            .session_cleanup::<ClientClimate>()
            .add_systems(
                Update,
                (
                    ClientClock::update.in_set(ClientSet::Mirror),
                    LocalWeather::update.in_set(ClientSet::Climate),
                ),
            );
    }
}

/// Track the extrapolated server timestamp separately from the displayed time.
#[derive(Resource)]
pub struct ClientClock {
    time: GameTime,
    target: GameTime,
    // Freeze the global fire flicker with the synchronized world clock.
    pub(crate) paused: bool,
}

impl From<&Welcome> for ClientClock {
    /// Start at the saved world time while awaiting the first pause notification.
    fn from(welcome: &Welcome) -> Self {
        Self {
            time: welcome.time,
            target: welcome.time,
            paused: false,
        }
    }
}

impl ClientClock {
    /// Return the same timestamp to all systems sampling this frame.
    pub fn now(&self) -> GameTime {
        self.time
    }

    /// Hours by which only a night in bed can put the server ahead.
    const SKIPPED: f64 = 1.;

    /// Smooth sync errors while using the same stall cap as the fixed simulation.
    fn update(
        mut clock: ResMut<'_, Self>,
        time: Res<'_, Time<Virtual>>,
        climate: Res<'_, ClientClimate>,
        mut syncs: MessageReader<'_, '_, TimeSync>,
    ) {
        let dt = time.delta_secs_f64();
        let calendar = climate.fields.calendar();
        let previous = clock.time.total_hours;
        let predicted = if clock.paused {
            clock.time
        } else {
            clock.time.advanced(dt, calendar)
        };
        if let Some(sync) = syncs.read().last() {
            // The newest timestamp already includes the sync frame.
            clock.target = sync.time;
            clock.paused = sync.paused;
        } else if !clock.paused {
            clock.target = clock.target.advanced(dt, calendar);
        }
        // Ease active corrections over roughly two seconds. A pause freezes immediately.
        // If far ahead, wait for the server to catch up instead of reversing the sun.
        let gap = clock.target.total_hours - predicted.total_hours;
        // The sun must not race over the sky when somebody has slept through the night.
        let weight = if clock.paused || gap > Self::SKIPPED {
            1.
        } else {
            (dt / 0.5).min(1.)
        };
        let next = predicted.total_hours + gap * weight;
        clock.time.total_hours = previous.max(next);
    }
}

/// Replacing or evicting a grid also discards its last sampled season.
pub(crate) struct ClimateColumn {
    grid: ColumnClimate,
    tints: Option<(u8, Arc<ColumnTints>)>,
}

impl ClimateColumn {
    /// Sample one map using shared row offsets and hemisphere targets.
    fn sample(
        &self,
        map: &Colormap,
        [south, north]: [SeasonTint; 2],
        rows: &[(Hemisphere, f32); CHUNK_SIZE as usize],
    ) -> Box<[PackedTint; COLUMN_CELLS]> {
        let mut colors = Box::new([PackedTint::default(); COLUMN_CELLS]);
        let (lines, _) = colors.as_chunks_mut::<{ CHUNK_SIZE as usize }>();
        for (z, (line, &(hemisphere, offset))) in
            lines.iter_mut().zip(rows).enumerate()
        {
            let season = match hemisphere {
                Hemisphere::North => north,
                Hemisphere::South => south,
            };
            for (x, cell) in line.iter_mut().enumerate() {
                let mean = self.grid.temperature_at(x as u8, z as u8);
                let rain = self.grid.rainfall_at(x as u8, z as u8);
                let sample = TintSample::builder()
                    .season(season)
                    .mean_temperature(mean)
                    .rainfall(rain)
                    .seasonal_temperature(mean + offset)
                    .sea(self.grid.sea_at(x as u8, z as u8))
                    .build();
                *cell = PackedTint::sampled(map, sample);
            }
        }
        colors
    }
}

/// One noise field set per world and one quantized climate grid per subscription.
#[derive(Resource, TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub(crate) struct ClientClimate {
    #[builder(default)]
    columns: HashMap<ColumnPos, ClimateColumn>,
    // Cloud workers must retain the same seeded fields beyond this frame.
    pub fields: Arc<ClimateClock>,
    // Only layers with potentially tinted blocks need a map list.
    #[builder(default)]
    layers: HashMap<ChunkPos, Vec<ColormapId>>,
    #[builder(default)]
    neutral: Arc<ColumnTints>,
    #[builder(default)]
    seasons: Option<(u8, Vec<[SeasonTint; 2]>)>,
}

impl From<&Welcome> for ClientClimate {
    /// Bind the clock to the negotiated calendar and build noise tables only once.
    fn from(welcome: &Welcome) -> Self {
        Self::builder()
            .fields(Arc::new(ClimateClock::new(
                welcome.climate_seed,
                welcome.calendar,
            )))
            .build()
    }
}

impl ClientClimate {
    /// Bind a new or corrected grid and discard the colors of the old one.
    pub fn insert(&mut self, grid: ColumnClimate) {
        self.columns.insert(
            grid.column,
            ClimateColumn {
                grid,
                tints: default(),
            },
        );
    }

    /// Evict the grid of a column that leaves the view.
    pub fn remove(&mut self, column: ColumnPos) {
        self.columns.remove(&column);
    }

    /// Track the colormaps used by these block IDs and invalidate stale column tints.
    pub fn track_layer<'a>(
        &mut self,
        pos: ChunkPos,
        ids: impl IntoIterator<Item = &'a BlockId>,
        registry: &BlockRegistry,
    ) {
        // Hundreds of inner plants usually share one map. Insert each map
        // once in registry order so input order cannot invalidate the cache.
        let mut used = Vec::new();
        for map in ids
            .into_iter()
            .filter_map(|&id| registry.def(id)?.art.tint.map(|t| t.colormap))
        {
            if let Err(index) =
                used.binary_search_by_key(&map.0, |id: &ColormapId| id.0)
            {
                used.insert(index, map);
            }
        }
        if self.layers.get(&pos).map_or(&[][..], Vec::as_slice) == used {
            return;
        }
        if used.is_empty() {
            self.layers.remove(&pos);
        } else {
            // Keep only the distinct IDs for the lifetime of this layer.
            used.shrink_to_fit();
            self.layers.insert(pos, used);
        }
        // The colors of the column lack the new maps.
        if let Some(entry) = self.columns.get_mut(&pos.column()) {
            entry.tints = None;
        }
    }

    /// Share one immutable packed grid per used map across all layers of a column.
    pub fn column_tints(
        &mut self,
        column: ColumnPos,
        bucket_time: GameTime,
        registry: &BlockRegistry,
    ) -> Arc<ColumnTints> {
        let Some(entry) = self.columns.get_mut(&column) else {
            return Arc::clone(&self.neutral);
        };
        let cfg = self.fields.calendar();
        let bucket = bucket_time.season_bucket(cfg);
        if let Some((cached, colors)) = &entry.tints
            && *cached == bucket
        {
            return Arc::clone(colors);
        }
        let mut used: Vec<_> = ChunkPos::column_layers(column)
            .filter_map(|pos| self.layers.get(&pos))
            .flatten()
            .copied()
            .collect();
        used.sort_unstable_by_key(|id| id.0);
        used.dedup();
        if used.is_empty() {
            entry.tints = Some((bucket, Arc::clone(&self.neutral)));
            return Arc::clone(&self.neutral);
        }

        // These targets depend on the bucket and hemisphere only, even across columns.
        let maps = registry.colormaps();
        if self
            .seasons
            .as_ref()
            .is_none_or(|(cached, _)| *cached != bucket)
        {
            let phases = [Hemisphere::South, Hemisphere::North]
                .map(|side| bucket_time.season_rel(cfg, side) as f32);
            self.seasons = Some((
                bucket,
                maps.iter()
                    .map(|map| phases.map(|phase| map.season_at(phase)))
                    .collect(),
            ));
        }
        let (_, seasons) =
            self.seasons.as_ref().expect("bucket targets installed");
        // All maps share the sea-level climate and the same latitude row offsets.
        let instant = self.fields.instant(&bucket_time);
        let rows: [_; CHUNK_SIZE as usize] = std::array::from_fn(|z| {
            let lat = Latitude::at(column.y * CHUNK_SIZE + z as i32);
            (lat.hemisphere, instant.seasonal_offset(&lat))
        });
        let colors = used
            .into_iter()
            .map(|id| {
                let index = usize::from(id.0);
                let map = maps.get(index).expect("registered colormap");
                let targets =
                    seasons.get(index).expect("registered season targets");
                (id, entry.sample(map, *targets, &rows))
            })
            .collect();
        let tints = Arc::new(ColumnTints { colors });
        entry.tints = Some((bucket, Arc::clone(&tints)));
        tints
    }

    /// Capture annual rain for cloud workers without cloning whole climate columns.
    pub fn annual_rainfall(&self, point: IVec2) -> Option<f32> {
        let pos = BlockPos::level(point);
        let grid = &self.columns.get(&pos.column())?.grid;
        let (x, _, z) = pos.local().xyz();
        Some(grid.rainfall_at(x, z))
    }

    /// Tell whether the climate of a column has arrived.
    pub fn knows(&self, column: ColumnPos) -> bool {
        self.columns.contains_key(&column)
    }

    /// Read the annual means that decide where a plant can live.
    pub fn annual_at(&self, pos: BlockPos) -> Option<(f32, f32)> {
        let column = self.columns.get(&pos.column())?;
        Some(column.grid.annual_at(pos))
    }

    /// Read the weather at one cell by the same decoder as the server.
    pub(crate) fn weather_at(
        &self,
        pos: BlockPos,
        now: &GameTime,
    ) -> Option<WeatherSample> {
        let column = self.columns.get(&pos.column())?;
        Some(column.grid.weather_at(pos, &self.fields.instant(now)))
    }

    /// Describe a place for maps without a season, like those of water and its haze.
    pub fn annual(&self, pos: BlockPos) -> TintSample {
        let (x, _, z) = pos.local().xyz();
        let grid = self.columns.get(&pos.column()).map(|c| &c.grid);
        // Until the grid arrives, assume a mild lake.
        let mean = grid.map_or(20., |grid| grid.temperature_at(x, z));
        TintSample::builder()
            .mean_temperature(mean)
            .rainfall(grid.map_or(0.5, |grid| grid.rainfall_at(x, z)))
            .sea(grid.map_or(0., |grid| grid.sea_at(x, z)))
            .build()
    }
}

/// Share the synchronized time, calendar and cached reading with presentation.
#[derive(SystemParam)]
pub struct ClimateView<'w> {
    pub clock: Res<'w, ClientClock>,
    pub climate: Res<'w, ClientClimate>,
    pub local: Res<'w, LocalWeather>,
}

/// Publish one feet-level reading for the sky, particles and HUD each frame.
#[derive(Resource, Default)]
pub struct LocalWeather(pub Option<WeatherSample>);

impl LocalWeather {
    /// Reset the reading when the player crosses into an unloaded column.
    pub(crate) fn update(
        mut local: ResMut<'_, Self>,
        clock: Res<'_, ClientClock>,
        climate: Res<'_, ClientClimate>,
        motion: Res<'_, Motion>,
    ) {
        let pos = BlockPos::from(motion.pose.position);
        local.0 = climate.weather_at(pos, &clock.now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientContent, tests::Harness};

    use voxelith_climate::CalendarConfig;

    use voxelith_core::{ChunkStorage, LocalIndex};
    use voxelith_protocol::TerrainEvent;

    /// A meadow beneath snow needs one grass grid regardless of plant count.
    #[test]
    fn buried_meadow_keeps_only_distinct_maps() {
        let registry = &crate::tests::Harness::pack().blocks;
        let grass = registry.id("base:grass-medium").unwrap();
        let snow = registry.id("base:snow-layer-1").unwrap();
        let mut climate = ClientClimate::builder()
            .fields(Arc::new(ClimateClock::new(17, default())))
            .build();
        let pos = ChunkPos(IVec3::ZERO);
        let ids = std::iter::once(&snow)
            .chain(std::iter::repeat_n(&grass, COLUMN_CELLS));
        climate.track_layer(pos, ids, registry);
        let maps = &climate.layers[&pos];
        assert_eq!(
            maps,
            &[registry.def(grass).unwrap().art.tint.unwrap().colormap]
        );
        assert_eq!(maps.capacity(), maps.len());
    }

    /// Compare every cell around a pole with the unoptimized public sampler.
    #[test]
    fn column_tints_cached_per_bucket() {
        // Sampling the private cache requires no ECS schedule or presentation assets.
        // Sample tint from the same resolved block faces as the client.
        let registry = &crate::tests::Harness::pack().blocks;
        let oak = registry.id("base:leaves-oak").unwrap();
        let birch = registry.id("base:leaves-birch").unwrap();
        // Exercise annual water colors alongside both seasonal targets.
        let water = registry.id("base:water-fresh").unwrap();
        let cfg = CalendarConfig {
            minutes_per_day: 24.,
            ..default()
        };
        let mut climate = ClientClimate::builder()
            .fields(Arc::new(ClimateClock::new(17, cfg)))
            .build();
        // The hemispheres, and with them the seasons, meet in the middle of this column.
        let column = ColumnPos::new(0, -938);
        let pos = ChunkPos(IVec3::new(0, 0, -938));
        let grid = ColumnClimate::builder()
            .column(column)
            .temperature(Box::new(std::array::from_fn(|i| {
                (i % 100) as i8 - 30
            })))
            .rainfall(Box::new(std::array::from_fn(|i| i as u8)))
            .sea(Box::new(std::array::from_fn(|i| (i / 4) as u8)))
            .build();
        climate.columns.insert(
            column,
            ClimateColumn {
                grid: grid.clone(),
                tints: None,
            },
        );
        let mut storage = ChunkStorage::Uniform(BlockId::AIR);
        storage.set(LocalIndex(0), oak);
        storage.set(LocalIndex(1), birch);
        storage.set(LocalIndex(2), water);
        // This fixture has no snow, so the palette contains all color dependencies.
        climate.track_layer(pos, storage.palette(), registry);
        let year = cfg.hours_per_year();
        let bucket = year / f64::from(CalendarConfig::BUCKETS_PER_YEAR);
        let mut previous = None;
        for i in 0..CalendarConfig::BUCKETS_PER_YEAR {
            let time = GameTime {
                total_hours: f64::from(i) * bucket,
            }
            .bucket_midpoint(&cfg);
            let colors = climate.column_tints(column, time, registry);
            assert_eq!(colors.colors.len(), 3);
            assert!(
                previous
                    .as_ref()
                    .is_none_or(|old| !Arc::ptr_eq(old, &colors))
            );
            previous = Some(Arc::clone(&colors));
            let repeat = GameTime {
                total_hours: time.total_hours + year,
            };
            assert!(Arc::ptr_eq(
                &colors,
                &climate.column_tints(column, repeat, registry)
            ));
            let instant = climate.fields.instant(&time);
            for block in [oak, birch, water] {
                let id =
                    registry.def(block).unwrap().art.tint.unwrap().colormap;
                let map = &registry.colormaps()[usize::from(id.0)];
                let mut grids = colors.colors.iter();
                let (_, tints) = grids.find(|(used, _)| *used == id).unwrap();
                for cell in 0..COLUMN_CELLS {
                    let (x, _, z) = LocalIndex(cell as u16).xyz();
                    let lat =
                        Latitude::at(column.y * CHUNK_SIZE + i32::from(z));
                    let mean = grid.temperature_at(x, z);
                    let sample = TintSample::builder()
                        .mean_temperature(mean)
                        .rainfall(grid.rainfall_at(x, z))
                        .sea(grid.sea_at(x, z))
                        .season(map.season_at(
                            time.season_rel(&cfg, lat.hemisphere) as f32,
                        ))
                        .seasonal_temperature(
                            instant.seasonal_temperature(mean, &lat),
                        )
                        .build();
                    let expected = PackedTint::sampled(map, sample);
                    assert_eq!(tints[cell], expected);
                }
            }
        }
    }

    /// An unused palette entry can keep a spare grid only until its layer leaves.
    #[test]
    fn tint_usage_follows_edits_and_partial_unloads() {
        let Harness(mut app, _peer) = Harness::bundled(None);
        app.update();
        let pos = ChunkPos(IVec3::ZERO);
        let upper = ChunkPos(IVec3::Y);
        let world = app.world_mut();
        let registry = &world.resource::<ClientContent>().0.blocks;
        let oak = registry.id("base:leaves-oak").unwrap();
        let climate = Harness::climate_of(ColumnPos::default(), 10, 0, 0);
        world.write_message(TerrainEvent::Climate(climate));
        for pos in [pos, upper] {
            world.write_message(Harness::layer(
                pos,
                ChunkStorage::Uniform(BlockId::AIR),
            ));
        }
        let count = |app: &mut App| {
            app.update();
            app.world_mut().resource_scope(
                |world, mut climate: Mut<'_, ClientClimate>| {
                    let clock = world.resource::<ClientClock>();
                    let midpoint =
                        clock.now().bucket_midpoint(climate.fields.calendar());
                    let tints = climate.column_tints(
                        ColumnPos::default(),
                        midpoint,
                        &world.resource::<ClientContent>().0.blocks,
                    );
                    tints.colors.len()
                },
            )
        };
        assert_eq!(count(&mut app), 0);
        for (layer, block) in [(pos, oak), (upper, oak), (pos, BlockId::AIR)] {
            app.world_mut()
                .write_message(Harness::edit(layer.origin(), block));
            assert_eq!(count(&mut app), 1);
        }
        app.world_mut().write_message(TerrainEvent::Unload(
            voxelith_protocol::ColumnUnload(ColumnPos::default()),
        ));
        assert_eq!(count(&mut app), 0);
        assert!(app.world().resource::<ClientClimate>().layers.is_empty());
    }
}
