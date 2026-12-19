//! Mirror the session clock and reconstruct local weather from streamed annual means.

use bevy::{
    ecs::system::SystemParam, platform::collections::HashMap, prelude::*,
};
use std::sync::Arc;
use typed_builder::TypedBuilder;
use voxelith_climate::{
    CalendarConfig, ClimateClock, GameTime, Latitude, SunPosition,
};
use voxelith_core::{
    BlockPos, BlockRegistry, CELL_COUNT, CHUNK_SIZE, COLUMN_CELLS, ChunkPos,
    ChunkStorage, Colormap, ColormapId, LocalIndex, SeasonTint,
};
use voxelith_mesh::{ColumnTints, PackedTint};
use voxelith_protocol::{ChunkUnload, ColumnClimate, TimeSync, Welcome};

use crate::{
    boot::ClientState,
    chunks::ClientChunks,
    player::Motion,
    render::{MeshQueue, Terrain},
};

/// All presentation reads the final chunk mirror, clock, sky and render origin.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClientSet {
    Mirror,
    Climate,
    Present,
}

pub struct ClimatePlugin;

impl Plugin for ClimatePlugin {
    /// Evict grids against the final layer set and dim materials before drawing weather.
    fn build(&self, app: &mut App) {
        app.init_resource::<ClearColor>()
            .init_resource::<SkyState>()
            .configure_sets(
                Update,
                (ClientSet::Mirror, ClientSet::Climate, ClientSet::Present)
                    .chain(),
            )
            .add_systems(
                Update,
                (
                    ClientClock::update.in_set(ClientSet::Mirror),
                    (ClientClimate::apply_messages, SkyState::update)
                        .chain()
                        .in_set(ClientSet::Climate),
                )
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

/// Advance the last server timestamp using real time, independent of physics ticks.
#[derive(Resource)]
pub struct ClientClock {
    time: GameTime,
    pub config: CalendarConfig,
    paused: bool,
}

impl From<&Welcome> for ClientClock {
    /// Start at the saved world time while awaiting the first pause notification.
    fn from(welcome: &Welcome) -> Self {
        Self {
            time: welcome.time,
            config: welcome.calendar,
            paused: false,
        }
    }
}

impl ClientClock {
    /// Return the same timestamp to all systems sampling this frame.
    pub fn now(&self) -> GameTime {
        self.time
    }

    /// The newest sync already covers this frame's elapsed time, including a resume.
    pub fn update(
        mut clock: ResMut<'_, Self>,
        real: Res<'_, Time<Real>>,
        mut syncs: MessageReader<'_, '_, TimeSync>,
    ) {
        if let Some(sync) = syncs.read().last() {
            clock.time = sync.time;
            clock.paused = sync.paused;
        } else if !clock.paused {
            clock.time =
                clock.time.advanced(real.delta_secs_f64(), &clock.config);
        }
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
        rows: &[(bool, f32); CHUNK_SIZE as usize],
    ) -> Box<[PackedTint; COLUMN_CELLS]> {
        let mut colors = Box::new([PackedTint::default(); COLUMN_CELLS]);
        let (lines, _) = colors.as_chunks_mut::<{ CHUNK_SIZE as usize }>();
        for (z, (line, &(northern, offset))) in
            lines.iter_mut().zip(rows).enumerate()
        {
            let season = if northern { north } else { south };
            for (x, cell) in line.iter_mut().enumerate() {
                let mean = self.grid.temperature_at(x as u8, z as u8);
                let rain = self.grid.rainfall_at(x as u8, z as u8);
                *cell =
                    map.sample_with(season, mean, rain, mean + offset).into();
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
    columns: HashMap<IVec2, ClimateColumn>,
    clock: ClimateClock,
    polar_equator_distance: f64,
    // Only layers with actual tinted blocks need a map list.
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
            .clock(ClimateClock::new(welcome.climate_seed, welcome.calendar))
            .polar_equator_distance(welcome.polar_equator_distance)
            .build()
    }
}

impl ClientClimate {
    /// Retain grids that precede their first layer and evict only on a final unload.
    pub fn apply_messages(
        mut climate: ResMut<'_, Self>,
        mut grids: ResMut<'_, Messages<ColumnClimate>>,
        mut unloads: MessageReader<'_, '_, ChunkUnload>,
        chunks: Res<'_, ClientChunks>,
        mut queue: ResMut<'_, MeshQueue>,
    ) {
        for grid in grids.drain() {
            // Invalidate only this subscription, including late or corrected grids.
            let column = grid.column;
            climate.columns.insert(
                column,
                ClimateColumn {
                    grid,
                    tints: default(),
                },
            );
            queue.refresh_column(column);
        }
        // The chunk mirror has already applied all data and unloads for this frame.
        for unload in unloads.read() {
            let column = unload.pos.0.xz();
            if !ChunkPos::column_layers(column)
                .any(|pos| chunks.0.contains_key(&pos))
            {
                climate.columns.remove(&column);
            }
        }
    }

    /// Keep the sparse map list exact even when edits leave unused palette entries.
    pub fn track_layer(
        &mut self,
        pos: ChunkPos,
        storage: Option<&ChunkStorage>,
        registry: &BlockRegistry,
    ) {
        let map = |id| registry.def(id)?.tint.map(|t| t.colormap);
        let mut used = Vec::new();
        match storage {
            Some(ChunkStorage::Uniform(id)) => used.extend(map(*id)),
            Some(chunk @ ChunkStorage::Paletted { palette, .. }) => {
                // Skip untinted palettes and stop as soon as all candidates are confirmed.
                let mut candidates: Vec<_> =
                    palette.iter().copied().filter_map(map).collect();
                for i in 0..CELL_COUNT {
                    if candidates.is_empty() {
                        break;
                    }
                    if let Some(id) = map(chunk.get(LocalIndex(i as u16)))
                        && candidates.contains(&id)
                    {
                        used.push(id);
                        candidates.retain(|&other| other != id);
                    }
                }
            },
            None => {},
        }
        used.sort_unstable_by_key(|id| id.0);
        if self.layers.get(&pos).map_or(&[][..], Vec::as_slice) == used {
            return;
        }
        if used.is_empty() {
            self.layers.remove(&pos);
        } else {
            self.layers.insert(pos, used);
        }
        // Drop obsolete grids immediately, including on a partial column unload.
        if let Some(entry) = self.columns.get_mut(&pos.0.xz()) {
            entry.tints = None;
        }
    }

    /// Share one immutable packed grid per used map across all layers of a column.
    pub fn column_tints(
        &mut self,
        column: IVec2,
        bucket_time: GameTime,
        cfg: &CalendarConfig,
        registry: &BlockRegistry,
    ) -> Arc<ColumnTints> {
        let Some(entry) = self.columns.get_mut(&column) else {
            return Arc::clone(&self.neutral);
        };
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
            let phases = [false, true]
                .map(|north| bucket_time.season_rel(cfg, north) as f32);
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
        let rows: [_; CHUNK_SIZE as usize] = std::array::from_fn(|z| {
            let lat = Latitude::at(
                column.y * CHUNK_SIZE + z as i32,
                self.polar_equator_distance,
            );
            (lat.northern, self.clock.seasonal_offset(&lat, &bucket_time))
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

    /// Solar geometry depends only on the negotiated world period, even outside loaded terrain.
    fn latitude(&self, z: i32) -> Latitude {
        Latitude::at(z, self.polar_equator_distance)
    }
}

/// Precipitation and HUD labels share a single phase boundary.
#[derive(Default, Debug, PartialEq, Eq, Clone, Copy)]
pub enum Form {
    #[default]
    Rain,
    Snow,
}

/// The player's feet determine both the climate cell and altitude correction.
#[derive(Clone, Copy)]
pub struct LocalWeather {
    pub latitude: Latitude,
    pub temperature: f32,
    pub precipitation: f32,
}

impl LocalWeather {
    /// Exactly the threshold temperature still produces rain.
    pub fn form(&self) -> Form {
        if self.temperature < ClimateClock::SNOW_BELOW {
            Form::Snow
        } else {
            Form::Rain
        }
    }
}

/// Read weather in absolute block coordinates so origin shifts cannot affect it.
#[derive(SystemParam)]
pub struct ClimateQuery<'w> {
    pub clock: Res<'w, ClientClock>,
    climate: Res<'w, ClientClimate>,
    motion: Res<'w, Motion>,
}

impl ClimateQuery<'_> {
    /// Read one cell for all local weather values, preserving unknown columns.
    pub fn at_player(&self) -> Option<LocalWeather> {
        let pos = BlockPos(self.motion.pose.position.floor().as_ivec3());
        let grid = &self.climate.columns.get(&pos.chunk().0.xz())?.grid;
        let (x, _, z) = pos.local().xyz();
        let latitude = self.climate.latitude(pos.0.z);
        let mean = ClimateClock::mean_at(grid.temperature_at(x, z), pos.0.y);
        let rain = grid.rainfall_at(x, z);
        let time = self.clock.now();
        Some(LocalWeather {
            latitude,
            temperature: self
                .climate
                .clock
                .temperature(mean, rain, &latitude, &time),
            precipitation: self
                .climate
                .clock
                .precipitation(pos.0.x, pos.0.z, rain, &time),
        })
    }
}

/// Track the brightness actually written to the shared terrain materials.
#[derive(Resource, Default)]
pub struct SkyState {
    pub brightness: f32,
}

impl SkyState {
    const NIGHT: Vec3 = Vec3::new(0.02, 0.03, 0.08);
    const DUSK: Vec3 = Vec3::new(0.85, 0.55, 0.40);
    const DAY: Vec3 = Vec3::new(0.51, 0.76, 0.97);
    pub const RAIN_DIM: f32 = 0.35;
    pub const MIN_BRIGHTNESS: f32 = 0.15;
    const EPSILON: f32 = 0.01;
    const TWILIGHT: f32 = 12_f32.to_radians();

    /// Interpolate sky stops in sRGB and dim both sky and terrain under rain.
    fn sample(sun: SunPosition, precipitation: f32) -> (Vec3, f32) {
        let end = if sun.elevation < 0. {
            Self::NIGHT
        } else {
            Self::DAY
        };
        let t = (sun.elevation.abs() / Self::TWILIGHT).min(1.);
        let dim = 1. - Self::RAIN_DIM * precipitation;
        (
            Self::DUSK.lerp(end, t) * dim,
            (Self::MIN_BRIGHTNESS
                + (1. - Self::MIN_BRIGHTNESS) * sun.daylight())
                * dim,
        )
    }

    /// Avoid dirtying any material until the cumulative brightness change is visible.
    fn apply(
        &mut self,
        brightness: f32,
        terrain: &Terrain,
        mut materials: Mut<'_, Assets<StandardMaterial>>,
    ) {
        if (brightness - self.brightness).abs() <= Self::EPSILON {
            return;
        }
        self.brightness = brightness;
        for handle in &terrain.materials {
            let mut material = materials
                .get_mut(handle)
                .expect("installed terrain material");
            material.base_color =
                Color::srgb(brightness, brightness, brightness);
        }
    }

    /// Keep solar colour continuous while waiting for the first weather sample.
    pub fn update(
        mut sky: ResMut<'_, Self>,
        climate: ClimateQuery<'_>,
        clear: ResMut<'_, ClearColor>,
        terrain: Res<'_, Terrain>,
        materials: ResMut<'_, Assets<StandardMaterial>>,
    ) {
        // Solar geometry remains known even before the local climate grid arrives.
        let (latitude, rain) = climate.at_player().map_or_else(
            || {
                (
                        climate.climate.latitude(
                            climate.motion.pose.position.z.floor() as i32,
                        ),
                        0.,
                    )
            },
            |local| (local.latitude, local.precipitation),
        );
        let sun = SunPosition::at(
            &latitude,
            &climate.clock.now(),
            &climate.clock.config,
        );
        let (color, brightness) = Self::sample(sun, rain);
        // ClearColor itself lacks PartialEq, so track changes on its inner color.
        clear
            .map_unchanged(|c| &mut c.0)
            .set_if_neq(Color::srgb(color.x, color.y, color.z));
        sky.apply(brightness, &terrain, materials.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        atlas::Atlas,
        boot::Registry,
        chunks::WorldBounds,
        hud::{Hotbar, HudPlugin},
        render::RenderPlugin,
        weather::WeatherPlugin,
    };
    use bevy::{
        ecs::system::SystemState, math::DVec3, state::app::StatesPlugin,
    };
    use std::{path::Path, time::Duration};
    use voxelith_core::{BlockId, TintSample, WorldBorder};
    use voxelith_protocol::{BlockChanged, ChunkData, PlayerPose};

    /// Exercise climate, HUD and terrain with an admitted session and manual time.
    struct Session(App);

    impl Session {
        const POSE: PlayerPose = PlayerPose {
            position: DVec3::new(
                -0.5,
                (ClimateClock::SEA_LEVEL + 10) as f64,
                34.5,
            ),
            yaw: 1.25,
            pitch: -0.45,
        };

        /// Use a short latitude period and a non-default day length to catch stale settings.
        fn new() -> Self {
            let registry =
                BlockRegistry::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
                    .unwrap();
            let welcome = Welcome::builder()
                .block_codes(registry.codes())
                .pose(Self::POSE)
                .calendar(CalendarConfig {
                    minutes_per_day: 24.,
                    ..default()
                })
                .time(GameTime { total_hours: 12. })
                .climate_seed(17)
                .polar_equator_distance(80.)
                .view_radius(1)
                .border(100)
                .build();
            let tables = Atlas::from(&registry).tables(&registry);
            let mut app = App::new();
            app.add_plugins((MinimalPlugins, StatesPlugin))
                .insert_state(ClientState::Playing)
                .insert_resource(
                    bevy::time::TimeUpdateStrategy::ManualDuration(
                        Duration::ZERO,
                    ),
                )
                .init_resource::<Assets<Image>>()
                .init_resource::<Assets<Mesh>>()
                .init_resource::<Assets<StandardMaterial>>()
                .init_resource::<Assets<Font>>()
                .init_resource::<ButtonInput<KeyCode>>()
                .init_resource::<bevy::input::mouse::AccumulatedMouseScroll>()
                .add_message::<TimeSync>()
                .add_message::<ColumnClimate>()
                .add_message::<ChunkData>()
                .add_message::<ChunkUnload>()
                .add_message::<BlockChanged>()
                .insert_resource(ClientClimate::from(&welcome))
                .insert_resource(ClientClock::from(&welcome))
                .insert_resource(Motion::from(welcome.pose))
                .insert_resource(Hotbar::from(&registry))
                .insert_resource(Registry(registry))
                .insert_resource(WorldBounds {
                    border: WorldBorder(welcome.border),
                })
                .insert_resource(
                    MeshQueue::builder().tables(Arc::new(tables)).build(),
                )
                .add_plugins((
                    RenderPlugin,
                    ClimatePlugin,
                    WeatherPlugin,
                    HudPlugin,
                ));
            Terrain::install(&mut app, Image::default());
            app.update();
            Self(app)
        }

        /// Read the rendered weather line without depending on frame-rate diagnostics.
        fn weather(&mut self) -> String {
            let world = self.0.world_mut();
            world
                .query::<&Text>()
                .iter(world)
                .flat_map(|text| text.0.lines())
                .find(|line| line.starts_with('第'))
                .unwrap()
                .to_owned()
        }

        /// Advance wall time independently of Bevy's clamped virtual timestep.
        fn advance(&mut self, seconds: u64) -> f64 {
            self.0.insert_resource(
                bevy::time::TimeUpdateStrategy::ManualDuration(
                    Duration::from_secs(seconds),
                ),
            );
            self.0.update();
            self.0.world().resource::<ClientClock>().now().total_hours
        }
    }

    /// A correction replaces the current estimate without adding the sync frame twice.
    #[test]
    fn extrapolates_between_syncs() {
        let mut session = Session::new();
        assert!((session.advance(30) - 12.5).abs() < 0.01);
        session.0.world_mut().write_message(TimeSync {
            time: GameTime::NEW_WORLD,
            paused: false,
        });
        assert!(
            (session.advance(10) - GameTime::NEW_WORLD.total_hours).abs()
                < 0.01
        );
        assert!(
            (session.advance(45) - GameTime::NEW_WORLD.total_hours - 0.75)
                .abs()
                < 0.01
        );
    }

    /// A paused sync must freeze both sky and HUD until resume.
    #[test]
    fn paused_clock_does_not_advance() {
        let mut session = Session::new();
        session.0.world_mut().write_message(TimeSync {
            time: GameTime::NEW_WORLD,
            paused: true,
        });
        assert!(
            (session.advance(30) - GameTime::NEW_WORLD.total_hours).abs()
                < f64::EPSILON
        );
        let sky = session.0.world().resource::<ClearColor>().0;
        let last_change = session
            .0
            .world()
            .resource_ref::<ClearColor>()
            .last_changed();
        let weather = session.weather();
        assert_eq!(weather, "第1年 05-01 06:00  —  —  —");
        assert!(
            (session.advance(360) - GameTime::NEW_WORLD.total_hours).abs()
                < f64::EPSILON
        );
        assert_eq!(session.0.world().resource::<ClearColor>().0, sky);
        assert_eq!(session.weather(), weather);
        assert_eq!(
            session
                .0
                .world()
                .resource_ref::<ClearColor>()
                .last_changed(),
            last_change
        );
        session.0.world_mut().write_message(TimeSync {
            time: GameTime::NEW_WORLD,
            paused: false,
        });
        session.advance(1);
        assert!(
            (session.advance(30) - GameTime::NEW_WORLD.total_hours - 0.5).abs()
                < 0.01
        );
        assert!(session.weather().contains("06:30"));
    }

    /// Unknown climate never invents a local reading, even when a sky can be drawn.
    #[test]
    fn climate_query_none_without_column() {
        let Session(mut app) = Session::new();
        app.update();
        let world = app.world_mut();
        let mut state = SystemState::<ClimateQuery<'_>>::new(world);
        let query = state.get(world).unwrap();
        assert!(query.at_player().is_none());
        assert_eq!(
            world.resource::<ClearColor>().0,
            Color::srgb_from_array(SkyState::DAY.to_array())
        );
    }

    /// A negative X cell keeps its readings until the last subscribed layer leaves.
    #[test]
    fn climate_survives_partial_unload() {
        let Session(mut app) = Session::new();
        let pos = BlockPos(Session::POSE.position.floor().as_ivec3());
        let lower = ChunkPos(pos.chunk().0 - IVec3::Y);
        let mut data = ColumnClimate {
            column: IVec2::new(-1, 1),
            temperature: Box::new([0; COLUMN_CELLS]),
            rainfall: Box::new([0; COLUMN_CELLS]),
        };
        data.temperature[3 * CHUNK_SIZE as usize - 1] = 40;
        data.rainfall[3 * CHUNK_SIZE as usize - 1] = 204;
        app.world_mut().write_message(data);
        for layer in [lower, pos.chunk()] {
            app.world_mut().write_message(ChunkData {
                pos: layer,
                storage: ChunkStorage::Uniform(BlockId::AIR),
            });
        }
        app.update();
        app.world_mut().write_message(ChunkUnload { pos: lower });
        app.update();
        let world = app.world_mut();
        let mut state = SystemState::<ClimateQuery<'_>>::new(world);
        let query = state.get(world).unwrap();
        let lat = Latitude::at(34, 80.);
        let local = query.at_player().unwrap();
        assert_eq!(local.latitude, lat);
        let clock = ClimateClock::new(17, query.clock.config);
        let time = GameTime { total_hours: 12. };
        let expected = clock.temperature(
            ClimateClock::mean_at(20., pos.0.y),
            0.8,
            &lat,
            &time,
        );
        assert!((local.temperature - expected).abs() < f32::EPSILON);
        assert!(
            (local.precipitation - clock.precipitation(-1, 34, 0.8, &time))
                .abs()
                < f32::EPSILON
        );
        world.resource_mut::<Motion>().pose.position.y =
            f64::from(ClimateClock::SEA_LEVEL - 10);
        let local = state.get(world).unwrap().at_player().unwrap();
        assert!(
            (local.temperature - clock.temperature(20., 0.8, &lat, &time))
                .abs()
                < f32::EPSILON
        );
        world.write_message(ChunkUnload { pos: pos.chunk() });
        app.update();
        assert!(state.get(app.world()).unwrap().at_player().is_none());
    }

    /// Compare every cell across an equator with the unoptimized public sampler.
    #[test]
    fn column_tints_cached_per_bucket() {
        let Session(mut app) = Session::new();
        let world = app.world_mut();
        let registry = &world.resource::<Registry>().0;
        let oak = registry.id("base:leaves-oak").unwrap();
        let birch = registry.id("base:leaves-birch").unwrap();
        let cfg = world.resource::<ClientClock>().config;
        let mut climate = world.remove_resource::<ClientClimate>().unwrap();
        let registry = &world.resource::<Registry>().0;
        // A short period places the equator inside this column, not on its edge.
        climate.polar_equator_distance = 40.;
        let column = IVec2::ZERO;
        let pos = ChunkPos(IVec3::ZERO);
        let grid = ColumnClimate {
            column,
            temperature: Box::new(std::array::from_fn(|i| {
                (i % 100) as i8 - 30
            })),
            rainfall: Box::new(std::array::from_fn(|i| i as u8)),
        };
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
        climate.track_layer(pos, Some(&storage), registry);
        let year =
            f64::from(cfg.days_per_year()) * CalendarConfig::HOURS_PER_DAY;
        let bucket = year / f64::from(CalendarConfig::BUCKETS_PER_YEAR);
        let mut previous = None;
        for i in 0..CalendarConfig::BUCKETS_PER_YEAR {
            let time = GameTime {
                total_hours: f64::from(i) * bucket,
            }
            .bucket_midpoint(&cfg);
            let colors = climate.column_tints(column, time, &cfg, registry);
            assert_eq!(colors.colors.len(), 2);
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
                &climate.column_tints(column, repeat, &cfg, registry)
            ));
            for block in [oak, birch] {
                let id = registry.def(block).unwrap().tint.unwrap().colormap;
                let map = &registry.colormaps()[usize::from(id.0)];
                for cell in 0..COLUMN_CELLS {
                    let (x, _, z) = LocalIndex(cell as u16).xyz();
                    let lat = climate.latitude(i32::from(z));
                    let mean = grid.temperature_at(x, z);
                    let sample = TintSample::builder()
                        .mean_temperature(mean)
                        .rainfall(grid.rainfall_at(x, z))
                        .season_rel(time.season_rel(&cfg, lat.northern) as f32)
                        .seasonal_temperature(
                            climate
                                .clock
                                .seasonal_temperature(mean, &lat, &time),
                        )
                        .build();
                    let expected = map.sample(&sample);
                    let actual = colors.sample(id, cell);
                    assert_eq!(
                        actual,
                        <[f32; 3]>::from(PackedTint::from(expected))
                    );
                    assert!(
                        Vec3::from(actual)
                            .abs_diff_eq(expected.into(), 0.000489)
                    );
                }
            }
        }
    }

    /// A deleted leaf can remain in the palette but must not retain a color grid.
    #[test]
    fn tint_usage_follows_edits_and_partial_unloads() {
        let Session(mut app) = Session::new();
        let pos = ChunkPos(IVec3::ZERO);
        let upper = ChunkPos(IVec3::Y);
        let world = app.world_mut();
        let registry = &world.resource::<Registry>().0;
        let oak = registry.id("base:leaves-oak").unwrap();
        world.write_message(ColumnClimate {
            column: IVec2::ZERO,
            temperature: Box::new([10; COLUMN_CELLS]),
            rainfall: Box::new([0; COLUMN_CELLS]),
        });
        for pos in [pos, upper] {
            world.write_message(ChunkData {
                pos,
                storage: ChunkStorage::Uniform(BlockId::AIR),
            });
        }
        let count = |app: &mut App| {
            app.update();
            app.world_mut().resource_scope(
                |world, mut climate: Mut<'_, ClientClimate>| {
                    let clock = world.resource::<ClientClock>();
                    let tints = climate.column_tints(
                        IVec2::ZERO,
                        clock.now().bucket_midpoint(&clock.config),
                        &clock.config,
                        &world.resource::<Registry>().0,
                    );
                    tints.colors.len()
                },
            )
        };
        assert_eq!(count(&mut app), 0);
        for (layer, block) in [(pos, oak), (upper, oak), (pos, BlockId::AIR)] {
            app.world_mut().write_message(BlockChanged {
                pos: layer.origin(),
                block,
            });
            assert_eq!(count(&mut app), 1);
        }
        app.world_mut().write_message(ChunkUnload { pos: upper });
        assert_eq!(count(&mut app), 0);
        assert!(app.world().resource::<ClientClimate>().layers.is_empty());
    }

    /// Both particle and HUD labels must use the strict climate threshold.
    #[test]
    fn snow_only_below_threshold() {
        let mut local = LocalWeather {
            latitude: Latitude::at(0, Latitude::POLAR_EQUATOR_DISTANCE),
            temperature: ClimateClock::SNOW_BELOW,
            precipitation: 1.,
        };
        assert_eq!(local.form(), Form::Rain);
        local.temperature = ClimateClock::SNOW_BELOW.next_down();
        assert_eq!(local.form(), Form::Snow);
    }

    /// Daylight stays monotone and reaches both endpoints around the horizon.
    #[test]
    fn brightness_monotonic_in_sun_elevation() {
        let mut previous = 0.;
        for degree in -90..=90 {
            let sun = SunPosition {
                elevation: (degree as f32).to_radians(),
            };
            let (sky, brightness) = SkyState::sample(sun, 0.);
            assert!(brightness >= previous);
            previous = brightness;
            match degree {
                _ if sun.elevation <= -SkyState::TWILIGHT => {
                    assert!(sky.abs_diff_eq(SkyState::NIGHT, 1e-6));
                    assert!(
                        (brightness - SkyState::MIN_BRIGHTNESS).abs() < 1e-6
                    );
                },
                0 => {
                    assert!(sky.abs_diff_eq(SkyState::DUSK, 1e-6))
                },
                _ if sun.elevation >= SkyState::TWILIGHT => {
                    assert!(sky.abs_diff_eq(SkyState::DAY, 1e-6));
                    assert!((brightness - 1.).abs() < 1e-6);
                },
                _ => {},
            }
        }
    }

    /// Rain scales sRGB and terrain by the same factor throughout twilight.
    #[test]
    fn rain_dims_sky_and_brightness() {
        let sun = SunPosition {
            elevation: -SkyState::TWILIGHT / 2.,
        };
        let (sky, brightness) = SkyState::sample(sun, 0.);
        assert!(
            sky.abs_diff_eq(SkyState::DUSK.lerp(SkyState::NIGHT, 0.5), 1e-6)
        );
        for rain in [0.5, 1.] {
            let factor = 1. - SkyState::RAIN_DIM * rain;
            let (wet, dimmed) = SkyState::sample(sun, rain);
            assert!(wet.abs_diff_eq(sky * factor, 1e-6));
            assert!((dimmed - brightness * factor).abs() < 1e-6);
        }
    }

    /// Small changes accumulate against the last value written to all three assets.
    #[test]
    fn materials_update_only_on_change() {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .init_resource::<Assets<StandardMaterial>>();
        Terrain::install(&mut app, Image::default());
        let world = app.world_mut();
        let terrain = world.remove_resource::<Terrain>().unwrap();
        let mut sky = SkyState::default();
        let visible = 0.5 + SkyState::EPSILON * 1.2;
        for (sample, expected, changed) in [
            (0.5, 0.5, true),
            (0.5 + SkyState::EPSILON * 0.9, 0.5, false),
            (visible, visible, true),
            (visible, visible, false),
        ] {
            world.clear_trackers();
            let mut materials =
                world.resource_mut::<Assets<StandardMaterial>>();
            sky.apply(sample, &terrain, materials.reborrow());
            assert_eq!(materials.is_changed(), changed);
            for handle in &terrain.materials {
                assert_eq!(
                    materials.get(handle).unwrap().base_color,
                    Color::srgb(expected, expected, expected)
                );
            }
        }
    }
}
