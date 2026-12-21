use super::harness::Harness;
use bevy::prelude::*;
use std::time::Duration;
use voxelith_client::{ClientClock, LocalWeather, Motion, SkyState};
use voxelith_climate::{CalendarConfig, ClimateClock, GameTime, Latitude};
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, COLUMN_CELLS, ChunkPos, ChunkStorage,
};
use voxelith_protocol::{
    ChunkData, ChunkUnload, ColumnClimate, TerrainEvent, TimeSync,
};

impl Harness {
    /// Open the debug panel on the first gameplay frame for clock and weather checks.
    fn climate() -> Self {
        let mut session = Self::bundled(None);
        session
            .0
            .world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::F3);
        session.0.update();
        session
            .0
            .world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();
        session
    }

    /// Read the rendered weather line without depending on frame-rate diagnostics.
    fn weather(&mut self) -> String {
        let world = self.0.world_mut();
        world
            .query::<&Text>()
            .iter(world)
            .flat_map(|text| text.0.lines())
            .find(|line| line.starts_with('第'))
            .expect("visible weather line")
            .to_owned()
    }

    /// Permit long synthetic frames for the calendar and pause tests.
    fn advance(&mut self, seconds: u64) -> f64 {
        self.0
            .world_mut()
            .resource_mut::<Time<Virtual>>()
            .set_max_delta(Duration::from_secs(360));
        self.0
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                Duration::from_secs(seconds),
            ));
        self.0.update();
        self.0.world().resource::<ClientClock>().now().total_hours
    }
}

/// A correction replaces the current estimate without adding the sync frame twice.
#[test]
fn extrapolates_between_syncs() {
    let mut session = Harness::climate();
    assert!((session.advance(30) - 12.5).abs() < 0.01);
    session.0.world_mut().write_message(TimeSync {
        time: GameTime::NEW_WORLD,
        paused: false,
    });
    assert!(
        (session.advance(10) - GameTime::NEW_WORLD.total_hours).abs() < 0.01
    );
    assert!(
        (session.advance(45) - GameTime::NEW_WORLD.total_hours - 0.75).abs()
            < 0.01
    );
}

/// A stall and late sync may slow the displayed clock but must never reverse it.
#[test]
fn clock_sync_never_jumps_backward() {
    let Harness(mut app, _peer) = Harness::climate();
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::from_secs(60),
    ));
    app.update();
    let now =
        |app: &App| app.world().resource::<ClientClock>().now().total_hours;
    let mut last = now(&app);
    assert!(last > 12. && last < 12.01);
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::from_millis(100),
    ));
    app.world_mut().write_message(TimeSync {
        time: GameTime { total_hours: 11.99 },
        paused: false,
    });
    for _ in 0..40 {
        app.update();
        let current = now(&app);
        assert!(current >= last);
        last = current;
    }
    assert!((last - (11.99 + 3.9 / 60.)).abs() < 0.001);
    // Forward corrections also spread across frames.
    app.world_mut().write_message(TimeSync {
        time: GameTime { total_hours: 12.1 },
        paused: false,
    });
    app.update();
    assert!(now(&app) > last && now(&app) < 12.1);
}

/// A paused sync must freeze both sky and HUD until resume.
#[test]
fn paused_clock_does_not_advance() {
    let mut session = Harness::climate();
    session.0.world_mut().write_message(TimeSync {
        time: GameTime::NEW_WORLD,
        paused: true,
    });
    assert!(
        (session.advance(30) - GameTime::NEW_WORLD.total_hours).abs()
            < f64::EPSILON
    );
    let sky = *session.0.world().resource::<SkyState>();
    let last_change =
        session.0.world().resource_ref::<SkyState>().last_changed();
    let weather = session.weather();
    assert_eq!(weather, "第1年 05-01 06:00  —  —  —");
    assert!(
        (session.advance(360) - GameTime::NEW_WORLD.total_hours).abs()
            < f64::EPSILON
    );
    assert_eq!(*session.0.world().resource::<SkyState>(), sky);
    assert_eq!(session.weather(), weather);
    assert_eq!(
        session.0.world().resource_ref::<SkyState>().last_changed(),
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
    let Harness(mut app, _peer) = Harness::climate();
    app.update();
    let world = app.world_mut();
    assert!(world.resource::<LocalWeather>().0.is_none());
    // The sky still has a valid solar sample before the first grid arrives.
    let sky = world.resource::<SkyState>();
    assert!((sky.daylight - 1.).abs() < f32::EPSILON);
    assert!(sky.rain.abs() < f32::EPSILON);
}

/// A negative X cell keeps its readings until the last subscribed layer leaves.
#[test]
fn climate_survives_partial_unload() {
    let Harness(mut app, _peer) = Harness::climate();
    let pos = BlockPos(Harness::POSE.position.floor().as_ivec3());
    let lower = ChunkPos(pos.chunk().0 - IVec3::Y);
    let mut data = ColumnClimate {
        column: IVec2::new(-1, 1),
        temperature: Box::new([0; COLUMN_CELLS]),
        rainfall: Box::new([0; COLUMN_CELLS]),
    };
    data.temperature[3 * CHUNK_SIZE as usize - 1] = 40;
    data.rainfall[3 * CHUNK_SIZE as usize - 1] = 204;
    app.world_mut().write_message(TerrainEvent::Climate(data));
    for layer in [lower, pos.chunk()] {
        app.world_mut().write_message(TerrainEvent::Data(ChunkData {
            pos: layer,
            storage: ChunkStorage::Uniform(BlockId::AIR).into(),
        }));
    }
    app.update();
    app.world_mut()
        .write_message(TerrainEvent::Unload(ChunkUnload { pos: lower }));
    app.update();
    let world = app.world_mut();
    let lat = Latitude::at(34, 80.);
    let local = world.resource::<LocalWeather>().0.unwrap();
    assert_eq!(local.latitude, lat);
    let clock = ClimateClock::new(
        17,
        CalendarConfig {
            minutes_per_day: 24.,
            ..default()
        },
        80.,
    );
    let time = GameTime { total_hours: 12. };
    let expected = clock.instant(&time).temperature(
        ClimateClock::mean_at(20., pos.0.y),
        0.8,
        &lat,
    );
    assert!((local.temperature - expected).abs() < f32::EPSILON);
    assert!(
        (local.precipitation - clock.instant(&time).precipitation(-1, 34, 0.8))
            .abs()
            < f32::EPSILON
    );
    world.resource_mut::<Motion>().pose.position.y =
        f64::from(voxelith_core::SEA_LEVEL - 10);
    // The new altitude becomes visible in the next climate phase.
    app.update();
    let world = app.world_mut();
    let local = world.resource::<LocalWeather>().0.unwrap();
    assert!(
        (local.temperature - clock.instant(&time).temperature(20., 0.8, &lat))
            .abs()
            < f32::EPSILON
    );
    world.write_message(TerrainEvent::Unload(ChunkUnload { pos: pos.chunk() }));
    app.update();
    assert!(app.world().resource::<LocalWeather>().0.is_none());
}
