//! Camera-centered sky and fog driven by the same clock as terrain lighting.

mod celestial;
mod clouds;
mod dome;
mod environment;
mod fog;

use std::time::Duration;
use voxelith_light::PackedLight;

use crate::session::SessionResources;
use bevy::{
    asset::embedded_asset, ecs::system::SystemParam, prelude::*,
    shader::load_shader_library,
};

use crate::{
    ClientSet, ClientState, Settings, WorldCamera,
    climate::{ClientClimate, ClimateView, LocalWeather},
    player::Motion,
};
use celestial::{Body, Celestial, CelestialMaterial};
pub(crate) use dome::Atmosphere;
use dome::SkyMaterial;
pub(crate) use environment::Environment;
// Expose immersion for systems that run after the fog boundary update.
pub(crate) use fog::SkyEye;
use typed_builder::TypedBuilder;
use voxelith_climate::{Latitude, SunPosition};

/// Read a consistent local climate and absolute pose for both fog and celestial motion.
#[derive(SystemParam)]
struct SkyView<'w> {
    climate: Res<'w, ClientClimate>,
    sky: Res<'w, SkyState>,
    // Read the same eye crossing in both atmosphere and body updates.
    eye: Res<'w, SkyEye>,
}

/// Unfogged geometry must follow the same water crossing, even during a paused frame.
#[derive(Component)]
pub(crate) struct SkyLayer;

pub struct SkyPlugin;

impl Plugin for SkyPlugin {
    /// Install the background once per session and follow the rebased camera.
    fn build(&self, app: &mut App) {
        #[expect(
            clippy::mem_forget,
            reason = "Bevy intentionally retains the shader handle for the lifetime of both pipelines"
        )]
        {
            load_shader_library!(app, "atmosphere.wesl");
        }
        embedded_asset!(app, "dome.wesl");
        embedded_asset!(app, "celestial.wesl");
        embedded_asset!(app, "clouds.wesl");
        app.add_plugins((
            MaterialPlugin::<SkyMaterial>::default(),
            MaterialPlugin::<CelestialMaterial>::default(),
            MaterialPlugin::<clouds::CloudMaterial>::default(),
            SkyCyclePlugin,
            SkyViewPlugin,
            clouds::CloudPlugin,
        ));
    }
}

/// Sample the synchronized sky even in sessions without a camera.
pub struct SkyCyclePlugin;

impl Plugin for SkyCyclePlugin {
    /// Evaluate weather after this frame's grid updates and before presentation.
    fn build(&self, app: &mut App) {
        app.session_resource::<SkyState>()
            // The bar of the lungs asks for the eye even where nothing draws the sky.
            .session_resource::<SkyEye>()
            .session_resource::<Flicker>()
            // Keep the GPU table across worlds, but reset the sky sample and flicker.
            .init_resource::<Lightmap>()
            .add_systems(
                Update,
                SkyState::update
                    .after(LocalWeather::update)
                    .in_set(ClientSet::Climate),
            );
    }
}

/// Present a sampled sky using CPU assets, independently of GPU registration.
pub struct SkyViewPlugin;

impl Plugin for SkyViewPlugin {
    /// Share the eye, body and dome ordering with camera-only sessions.
    fn build(&self, app: &mut App) {
        app.session_cleanup::<Celestial>()
            // CPU-only views also need the two material stores without GPU registration.
            .init_resource::<Assets<SkyMaterial>>()
            .init_resource::<Assets<CelestialMaterial>>()
            .init_resource::<ClearColor>()
            // Terrain installation may also initialize this handle in headless sessions.
            .init_resource::<Atmosphere>()
            // Eye adaptation starts fresh on each session entry.
            .add_systems(
                OnEnter(ClientState::Playing),
                (SkyMaterial::spawn, Celestial::spawn),
            )
            .add_systems(
                Update,
                // Publish the eye state before any unfogged sky layer reads it.
                (
                    SkyEye::update,
                    Celestial::update,
                    // Pass this frame's fog directly to the dome after orienting the sun.
                    SkyEye::apply.pipe(SkyMaterial::update),
                )
                    .chain()
                    // Resolve immersion after the camera has cleared nearby terrain.
                    .after(WorldCamera::follow)
                    .in_set(ClientSet::Present),
            );
    }
}

/// One random walk drives all world lighting, including replicated items.
#[derive(Resource, Default)]
struct Flicker {
    value: f32,
    elapsed: Duration,
}

impl Flicker {
    const TICK: Duration = Duration::from_millis(50);
    const IMPULSE: f32 = 0.1;
    const DAMPING: f32 = 0.9;

    /// Preserve fractional ticks and publish just the final value after a slow frame.
    fn advance(&mut self, dt: Duration) -> bool {
        self.elapsed += dt;
        let previous = self.value;
        while self.elapsed >= Self::TICK {
            self.elapsed -= Self::TICK;
            self.step(std::array::from_fn(|_| fastrand::f32()));
        }
        self.value.to_bits() != previous.to_bits()
    }

    /// Advance exactly one 50 ms tick, damping after the random impulse.
    fn step(&mut self, [a, b, c, d]: [f32; 4]) {
        self.value += (a - b) * c * d * Self::IMPULSE;
        self.value *= Self::DAMPING;
    }
}

/// Keep the 4 KiB table independent of continuous solar motion and material assets.
#[derive(Resource)]
pub(crate) struct Lightmap(pub [Vec4; 256]);

impl FromWorld for Lightmap {
    /// Seed the shared table once before terrain installation.
    fn from_world(world: &mut World) -> Self {
        // The shared material is installed before any session exists.
        let sky = SkyState::default();
        Self(Self::generate(
            sky.daylight,
            sky.rain,
            Flicker::default().value,
            world.resource::<Settings>().brightness,
        ))
    }
}

impl Lightmap {
    /// Fog and precipitation use the row with full sky and no block light.
    pub(crate) fn open_sky(&self) -> Vec3 {
        self.0[Self::OPEN_SKY].truncate()
    }

    /// Look up the light of one packed sample.
    fn at(&self, sample: PackedLight) -> Vec3 {
        // Samples keep the sky level in their lower half, but the table in its rows.
        let index = usize::from(sample.0.rotate_left(4));
        let color = self.0.get(index).expect("one color for every byte");
        color.truncate()
    }

    /// Look up the light of one packed sample, decoded for blending.
    pub(crate) fn shine(&self, sample: PackedLight) -> Vec3 {
        let color = Color::srgb_from_array(self.at(sample).to_array());
        color.to_linear().to_vec3()
    }

    /// Index the open sky without adding any block light to weather or fog.
    const OPEN_SKY: usize = 15 * 16;

    /// Combine both display-space contributions before the shared brightness lift.
    fn unlifted(sky: Vec3, block: usize, flicker: f32) -> Vec3 {
        const AMBIENT: Vec3 = Vec3::splat(10. / 255.);
        const WARM: Vec3 = Vec3::new(1., 216. / 255., 140. / 255.);
        let b = block as f32 / 15.;
        let tint = WARM.lerp(Vec3::ONE, 0.9 * (2. * b - 1.).powi(2));
        let light = tint * (b / (4. - 3. * b)) * (1.4 + flicker);
        (AMBIENT + sky + light).clamp(Vec3::ZERO, Vec3::ONE)
    }

    /// Lay out one contiguous row of block levels for each sky level.
    fn generate(
        daylight: f32,
        rain: f32,
        flicker: f32,
        brightness: f32,
    ) -> [Vec4; 256] {
        const NIGHT: Vec3 = Vec3::new(122. / 255., 122. / 255., 1.);
        let sky_color = NIGHT.lerp(Vec3::ONE, daylight);
        let sky_factor = (0.24 + 0.76 * daylight) * (1. - 0.3125 * rain);
        std::array::from_fn(|index| {
            let s = (index / 16) as f32 / 15.;
            let curve = s / (4. - 3. * s);
            let color = Self::unlifted(
                sky_color * curve * sky_factor,
                index % 16,
                flicker,
            );
            let peak = color.max_element();
            // An entirely black input has no hue to normalize.
            let lifted = if peak > 0. {
                color * (1. - (1. - peak).powi(4)) / peak
            } else {
                Vec3::ZERO
            };
            color.lerp(lifted, brightness).extend(1.)
        })
    }
}

/// Sample the display lift and the flame animation together, even with a paused clock.
#[derive(SystemParam)]
struct SkyLighting<'w> {
    settings: Res<'w, Settings>,
    flicker: ResMut<'w, Flicker>,
    lightmap: ResMut<'w, Lightmap>,
}

/// Cache one display-space lighting sample across all presentation systems.
#[derive(Resource, Debug, Clone, Copy, PartialEq, TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub struct SkyState {
    sun: SunPosition,
    pub daylight: f32,
    pub rain: f32,
    colors: SkyColors,
}

impl Default for SkyState {
    /// Start on the horizon until the first synchronized clock sample.
    fn default() -> Self {
        Self::sample(SunPosition { elevation: 0. }, 0., 0.5)
    }
}

impl SkyState {
    /// Quantize display inputs once, leaving celestial transforms continuous.
    fn quantize(value: f32) -> f32 {
        (value.clamp(0., 1.) * 256.).round() / 256.
    }

    /// Build atmospheric colors only, leaving lightmap generation to the final sample.
    fn sample(sun: SunPosition, rain: f32, daylight: f32) -> Self {
        Self::builder()
            .sun(sun)
            .rain(rain)
            .daylight(daylight)
            .colors(SkyColors::at(daylight, rain))
            .build()
    }

    /// Preserve solar elevation outside the daylight transition for the twilight glow.
    fn refresh(&mut self, sun: SunPosition, rain: f32) -> bool {
        let daylight = Self::quantize(sun.daylight());
        let rain = Self::quantize(rain);
        if (daylight, rain) == (self.daylight, self.rain) {
            self.sun = sun;
            return false;
        }
        *self = Self::sample(sun, rain, daylight);
        true
    }

    /// Sample the atmosphere without acquiring any terrain or material resources.
    fn update(
        mut sky: ResMut<'_, Self>,
        lighting: SkyLighting<'_>,
        time: Res<'_, Time>,
        view: ClimateView<'_>,
        motion: Res<'_, Motion>,
    ) {
        let SkyLighting {
            settings,
            mut flicker,
            mut lightmap,
        } = lighting;
        let ClimateView {
            climate,
            clock,
            local,
        } = view;
        // Solar latitude remains available even before the first weather grid.
        let (latitude, rain) = local.0.map_or_else(
            || (Latitude::at(motion.pose.position.z.floor() as i32), 0.),
            |sample| (sample.latitude, sample.precipitation),
        );
        let sun =
            SunPosition::at(&latitude, &clock.now(), climate.fields.calendar());
        // Preserve change detection for paused skies without copying the whole sample.
        let moved = sky.sun != sun;
        let changed = sky.bypass_change_detection().refresh(sun, rain);
        if moved || changed {
            sky.set_changed();
        }
        // Advance even when the weather changed, then build at most one table.
        let flickered = !clock.paused && flicker.advance(time.delta());
        // A persistent lightmap needs a fresh sample on entry and on paused edits.
        if changed || flickered || settings.is_changed() || sky.is_added() {
            lightmap.0 = Lightmap::generate(
                sky.daylight,
                sky.rain,
                flicker.value,
                settings.brightness,
            );
        }
    }
}

/// All reference colors and weather multipliers are specified in display space.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SkyColors {
    sky: Vec3,
    fog: Vec3,
    clouds: Vec3,
}

impl SkyColors {
    /// Share the reference grey mix and night multipliers across atmospheric layers.
    fn at(daylight: f32, rain: f32) -> Self {
        let desaturate = |color: Vec3, strength: f32| {
            let grey = color.dot(Vec3::new(0.3, 0.59, 0.11)) * 0.6;
            color.lerp(Vec3::splat(grey), strength * rain)
        };
        let multiplier = |night: Vec3| (night / 255.).lerp(Vec3::ONE, daylight);
        Self {
            sky: desaturate(
                Vec3::new(120., 167., 255.) / 255. * daylight,
                0.75,
            ),
            fog: Vec3::new(192., 216., 255.) / 255.
                * multiplier(Vec3::new(15., 15., 22.))
                * (1. - 0.5 * rain),
            clouds: desaturate(multiplier(Vec3::new(25., 25., 38.)), 0.95),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        render::{MeshQueue, Terrain},
        tests::Harness,
    };
    use voxelith_climate::{ClimateClock, GameTime};
    use voxelith_core::ColumnPos;
    use voxelith_core::{BlockId, ChunkPos};
    use voxelith_protocol::{TerrainEvent, TimeSync};

    impl Lightmap {
        /// Keep existing sky, fog and weather fixtures pinned to the original lift.
        pub(crate) fn sample(
            daylight: f32,
            rain: f32,
            flicker: f32,
        ) -> [Vec4; 256] {
            Self::generate(daylight, rain, flicker, 0.5)
        }
    }

    /// Check all entries at the original lift and change brightness with a frozen clock.
    #[test]
    fn brightness_changes_lightmap() {
        let Harness(mut app, _peer) = Harness::new();
        app.world_mut().write_message(TimeSync {
            time: GameTime { total_hours: 12. },
            paused: true,
        });
        app.update();
        let world = app.world();
        let sky = world.resource::<SkyState>();
        let baseline = Terrain::table(world);
        assert_eq!(
            baseline,
            Lightmap::sample(
                sky.daylight,
                sky.rain,
                world.resource::<Flicker>().value
            )
        );
        app.world_mut().resource_mut::<Settings>().brightness = 0.;
        app.update();
        let dark = Terrain::table(app.world());
        app.world_mut().resource_mut::<Settings>().brightness = 1.;
        app.update();
        let bright = Terrain::table(app.world());
        assert_ne!(dark, bright);
        assert_ne!(baseline, dark);
        assert_ne!(baseline, bright);
        app.world_mut().resource_mut::<Settings>().brightness = 0.5;
        app.update();
        assert_eq!(Terrain::table(app.world()), baseline);
    }

    /// Keep small weather changes out of all material stores until a bucket changes.
    #[test]
    fn sky_quantizes_light_and_weather_once() {
        let mut sky = SkyState::default();
        let initial = sky;
        assert!(!sky.refresh(SunPosition { elevation: 0.00001 }, 0.001));
        assert_eq!(sky.colors, initial.colors);
        assert!(sky.refresh(initial.sun, 0.003));
        assert_ne!(sky.colors, initial.colors);
        assert!(!sky.refresh(initial.sun, 0.004));
        assert!(sky.refresh(initial.sun, 2.));
        assert!(!sky.refresh(initial.sun, 1.));
    }

    /// Check both endpoints and the reference's independent rain responses.
    #[test]
    fn sky_and_fog_colors_follow_daylight_and_rain() {
        let day = SkyColors::at(1., 0.);
        let night = SkyColors::at(0., 0.);
        let wet = SkyColors::at(1., 1.);
        assert_eq!(day.sky, Vec3::new(120., 167., 255.) / 255.);
        assert_eq!(day.fog, Vec3::new(192., 216., 255.) / 255.);
        assert_eq!(night.sky, Vec3::ZERO);
        assert!(
            night
                .fog
                .abs_diff_eq(day.fog * Vec3::new(15., 15., 22.) / 255., 1e-6)
        );
        let grey = (120. * 0.3 + 167. * 0.59 + 255. * 0.11) * 0.6 / 255.;
        assert!(
            wet.sky.abs_diff_eq(
                day.sky * 0.25 + Vec3::splat(grey * 0.75),
                1. / 255.
            )
        );
        assert_eq!(wet.fog, day.fog * 0.5);
    }

    /// A rainy midnight changes the shared buffer without requeuing tinted geometry.
    #[test]
    fn time_change_does_not_remesh() {
        let mut mirror = Harness::new();
        let pos = ChunkPos(IVec3::ZERO);
        mirror.block(pos, BlockId(2));
        let world = mirror.0.world_mut();
        let climate = Harness::climate_of(ColumnPos::default(), 70, 255, 0);
        world.write_message(TerrainEvent::Climate(climate));
        world.write_message(TimeSync {
            time: GameTime { total_hours: 12. },
            paused: true,
        });
        mirror.settle();
        let world = mirror.0.world_mut();
        assert!(world.resource::<MeshQueue>().tinted(pos));
        let noon = Terrain::table(world);
        // Keep both samples in the same seasonal tint bucket.
        let clock = ClimateClock::new(0, default());
        let nights = (1..4).map(|day| f64::from(day) * 24.);
        let mut nights = nights.map(|total_hours| {
            let time = GameTime { total_hours };
            (time, clock.instant(&time).precipitation(0, 0, 1.))
        });
        let (time, rain) = nights.find(|it| it.1 > 0.).expect("a wet night");
        world.write_message(TimeSync { time, paused: true });
        mirror.0.update();
        let world = mirror.0.world();
        assert!(world.resource::<MeshQueue>().idle());
        let midnight = Terrain::table(world);
        assert_ne!(noon, midnight);
        assert_eq!(
            midnight,
            Lightmap::sample(
                0.,
                (rain * 256.).round() / 256.,
                world.resource::<Flicker>().value
            )
        );
    }

    /// Compare pre-lift warmth and every lifted sky row against the R1 formula.
    #[test]
    fn lightmap_block_reference_values() {
        for (level, expected) in [
            (15, Vec3::ONE),
            (12, Vec3::new(0.74, 0.67, 0.53)),
            (8, Vec3::new(0.35, 0.30, 0.21)),
            (0, Vec3::splat(0.04)),
        ] {
            assert!(
                Lightmap::unlifted(Vec3::ZERO, level, 0.)
                    .abs_diff_eq(expected, 0.01)
            );
        }
        let table = Lightmap::sample(0.5, 0.4, 0.2);
        for sky in 0..16 {
            let s = sky as f32 / 15.;
            let tint =
                Vec3::new(122. / 255., 122. / 255., 1.).lerp(Vec3::ONE, 0.5);
            let color = Vec3::splat(10. / 255.)
                + tint * (s / (4. - 3. * s)) * 0.62 * 0.875;
            let peak = color.max_element();
            let lifted = color * (1. - (1. - peak).powi(4)) / peak;
            assert!(
                table[sky * 16]
                    .truncate()
                    .abs_diff_eq(color.lerp(lifted, 0.5), 1e-6)
            );
        }
    }

    /// A single flicker tick must update the buffer without invalidating any material.
    #[test]
    fn flicker_only_modifies_shared_buffer() {
        use crate::TerrainMaterial;
        use bevy::render::storage::ShaderBuffer;

        let mut mirror = Harness::new();
        let world = mirror.0.world_mut();
        // Start far enough from zero that even the maximum impulse cannot cancel decay.
        world.resource_mut::<Flicker>().value = 0.95;
        // The fixture starts at clear noon with no elapsed time or fire sources.
        mirror.0.update();
        let world = mirror.0.world_mut();
        let before = Terrain::table(world);
        let sky = world.resource::<SkyState>();
        let bucket = (sky.daylight, sky.rain);
        world
            .resource_mut::<Messages<AssetEvent<TerrainMaterial>>>()
            .clear();
        world
            .resource_mut::<Messages<AssetEvent<ShaderBuffer>>>()
            .clear();
        world.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            Flicker::TICK,
        ));
        mirror.0.update();
        let world = mirror.0.world();
        let sky = world.resource::<SkyState>();
        assert_eq!(bucket, (sky.daylight, sky.rain));
        assert_ne!(before, Terrain::table(world));
        assert!(
            world
                .resource::<Messages<AssetEvent<TerrainMaterial>>>()
                .is_empty()
        );
        let events = world.resource::<Messages<AssetEvent<ShaderBuffer>>>();
        let mut cursor = events.get_cursor();
        // The other one is the wind, which blows on for as long as the clock runs.
        let changed: Vec<_> = cursor.read(events).collect();
        assert_eq!(changed.len(), 2, "{changed:?}");
        let modified = |it: &&_| matches!(it, AssetEvent::Modified { .. });
        assert!(changed.iter().all(modified), "{changed:?}");
    }

    /// A slow frame consumes all complete ticks and carries the remainder forward.
    #[test]
    fn flicker_preserves_fractional_ticks() {
        let mut flicker = Flicker {
            value: 0.95,
            elapsed: Duration::ZERO,
        };
        assert!(!flicker.advance(Duration::from_millis(49)));
        assert!(flicker.advance(Duration::from_millis(102)));
        assert_eq!(flicker.elapsed, Duration::from_millis(1));
        assert!(!flicker.advance(Duration::from_millis(48)));
    }

    /// Bound a repeatable walk and verify decay without further random impulses.
    #[test]
    fn flicker_bounded_and_decays() {
        let mut rng = fastrand::Rng::with_seed(19);
        let mut flicker = Flicker::default();
        for _ in 0..10_000 {
            flicker.step(std::array::from_fn(|_| rng.f32()));
            assert!(flicker.value.abs() <= 0.9);
        }
        let initial = flicker.value;
        assert!(initial.abs() > 1e-6);
        for i in 1..=20 {
            flicker.step([0.; 4]);
            assert!((flicker.value - initial * 0.9_f32.powi(i)).abs() < 1e-6);
        }
    }

    /// Pin the overworld endpoints and rule out inverted light gradients.
    #[test]
    fn lightmap_matches_reference_values() {
        let day = Lightmap::sample(1., 0., 0.);
        let night = Lightmap::sample(0., 0., 0.);
        assert!(day[Lightmap::OPEN_SKY].abs_diff_eq(Vec4::ONE, 0.01));
        assert!(day[0].truncate().abs_diff_eq(Vec3::splat(0.093), 0.01));
        assert!(
            night[Lightmap::OPEN_SKY]
                .truncate()
                .abs_diff_eq(Vec3::new(0.278, 0.278, 0.505), 0.01)
        );
        for table in [day, night, Lightmap::sample(0.5, 1., 0.)] {
            for pair in table.windows(17).step_by(16) {
                assert!(pair[0].cmple(pair[16]).all());
            }
        }
    }
    /// Daylight stays monotone and reaches both endpoints around the horizon.
    #[test]
    fn brightness_monotonic_in_sun_elevation() {
        let mut previous = Vec4::ZERO;
        for degree in -90..=90 {
            let sun = SunPosition {
                elevation: (degree as f32).to_radians(),
            };
            // The open-sky lightmap entry must brighten in every channel.
            let open =
                Lightmap::sample(sun.daylight(), 0., 0.)[Lightmap::OPEN_SKY];
            assert!(open.cmpge(previous).all());
            previous = open;
            // Daylight saturates six degrees either side of the horizon.
            if degree <= -6 {
                assert_eq!(
                    open,
                    Lightmap::sample(0., 0., 0.)[Lightmap::OPEN_SKY]
                );
            } else if degree >= 6 {
                assert_eq!(open, Vec4::ONE);
            }
        }
    }

    /// Rain dims open sky while leaving ambient light unchanged.
    #[test]
    fn rain_dims_sky_and_brightness() {
        let sun = SunPosition {
            elevation: -3_f32.to_radians(),
        };
        let dry = Lightmap::sample(sun.daylight(), 0., 0.);
        for rain in [0.5, 1.] {
            let rainy = Lightmap::sample(sun.daylight(), rain, 0.);
            assert_eq!(rainy[0], dry[0]);
            assert!(
                rainy[Lightmap::OPEN_SKY]
                    .truncate()
                    .cmplt(dry[Lightmap::OPEN_SKY].truncate())
                    .all()
            );
        }
    }
}
