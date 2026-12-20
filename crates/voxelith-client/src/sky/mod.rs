//! Camera-centered sky and fog driven by the same clock as terrain lighting.

mod celestial;
mod clouds;
mod dome;
mod fog;

use bevy::{asset::embedded_asset, ecs::system::SystemParam, prelude::*};

use crate::{
    ClientSet,
    boot::ClientState,
    climate::{ClientClimate, ClimateView, LocalWeather},
    player::Motion,
};
use celestial::{Body, Celestial, CelestialMaterial};
use dome::SkyMaterial;
// Expose immersion for systems that run after the fog boundary update.
pub(crate) use fog::SkyEye;
use typed_builder::TypedBuilder;
use voxelith_climate::SunPosition;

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
        // Register the shader before MaterialPlugin can request it asynchronously.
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
        app.init_resource::<SkyState>().add_systems(
            Update,
            SkyState::update
                .after(LocalWeather::update)
                .in_set(ClientSet::Climate)
                .run_if(in_state(ClientState::Playing)),
        );
    }
}

/// Present a sampled sky using CPU assets, independently of GPU registration.
struct SkyViewPlugin;

impl Plugin for SkyViewPlugin {
    /// Share the eye, body and dome ordering with camera-only sessions.
    fn build(&self, app: &mut App) {
        app.init_resource::<ClearColor>()
            .init_resource::<SkyEye>()
            .add_systems(
                OnEnter(ClientState::Playing),
                (SkyMaterial::spawn, Celestial::spawn),
            )
            .add_systems(
                Update,
                // Publish the eye state before any unfogged sky layer reads it.
                (
                    SkyEye::update,
                    (SkyEye::apply, Celestial::update),
                    SkyMaterial::update,
                )
                    .chain()
                    .after(Motion::follow)
                    .in_set(ClientSet::Present)
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

/// Cache one display-space lighting sample across all presentation systems.
#[derive(Resource, Debug, Clone, Copy, PartialEq, TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub struct SkyState {
    sun: SunPosition,
    pub daylight: f32,
    pub rain: f32,
    colors: SkyColors,
    pub(crate) table: [Vec4; 16],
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

    /// Generate display-space levels for terrain, precipitation and underwater fog.
    pub(crate) fn lightmap(daylight: f32, rain: f32) -> [Vec4; 16] {
        const NIGHT: Vec3 = Vec3::new(122. / 255., 122. / 255., 1.);
        const AMBIENT: Vec3 = Vec3::splat(10. / 255.);
        const BRIGHTNESS: f32 = 0.5;
        let sky_color = NIGHT.lerp(Vec3::ONE, daylight);
        let sky_factor = (0.24 + 0.76 * daylight) * (1. - 0.3125 * rain);
        std::array::from_fn(|level| {
            let s = level as f32 / 15.;
            let curve = s / (4. - 3. * s);
            let color = (AMBIENT + sky_color * curve * sky_factor)
                .clamp(Vec3::ZERO, Vec3::ONE);
            let peak = color.max_element();
            // An entirely black input has no hue to normalize.
            let lifted = if peak > 0. {
                color * (1. - (1. - peak).powi(4)) / peak
            } else {
                Vec3::ZERO
            };
            color.lerp(lifted, BRIGHTNESS).extend(1.)
        })
    }

    /// Build the derived colors and light levels together for one weather bucket.
    fn sample(sun: SunPosition, rain: f32, daylight: f32) -> Self {
        Self::builder()
            .sun(sun)
            .rain(rain)
            .daylight(daylight)
            .colors(SkyColors::at(daylight, rain))
            .table(SkyState::lightmap(daylight, rain))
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
        view: ClimateView<'_>,
        motion: Res<'_, Motion>,
    ) {
        let ClimateView {
            climate,
            clock,
            local,
        } = view;
        // Solar latitude remains available even before the first weather grid.
        let (latitude, rain) = local.0.map_or_else(
            || {
                (
                    climate
                        .fields
                        .latitude(motion.pose.position.z.floor() as i32),
                    0.,
                )
            },
            |sample| (sample.latitude, sample.precipitation),
        );
        let sun =
            SunPosition::at(&latitude, &clock.now(), climate.fields.calendar());
        let mut next = *sky;
        next.refresh(sun, rain);
        sky.set_if_neq(next);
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
    use voxelith_climate::{ClimateClock, GameTime, Latitude};
    use voxelith_core::{BlockId, COLUMN_CELLS, ChunkPos};
    use voxelith_protocol::{ColumnClimate, TimeSync};

    /// Keep small weather changes out of all material stores until a bucket changes.
    #[test]
    fn sky_quantizes_light_and_weather_once() {
        let mut sky = SkyState::default();
        let initial = sky;
        assert!(!sky.refresh(SunPosition { elevation: 0.00001 }, 0.001));
        assert_eq!(sky.colors, initial.colors);
        assert_eq!(sky.table, initial.table);
        assert!(sky.refresh(initial.sun, 0.003));
        assert_ne!(sky.colors, initial.colors);
        assert_ne!(sky.table, initial.table);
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

    /// A rainy midnight changes every layer's uniform without requeuing tinted geometry.
    #[test]
    fn time_change_does_not_remesh() {
        let mut mirror = Harness::new();
        let pos = ChunkPos(IVec3::ZERO);
        mirror.block(pos, BlockId(2));
        let world = mirror.0.world_mut();
        world.write_message(ColumnClimate {
            column: IVec2::ZERO,
            temperature: Box::new([70; COLUMN_CELLS]),
            rainfall: Box::new([255; COLUMN_CELLS]),
        });
        world.write_message(TimeSync {
            time: GameTime { total_hours: 12. },
            paused: true,
        });
        mirror.settle();
        let world = mirror.0.world_mut();
        assert!(world.resource::<MeshQueue>().tinted(pos));
        let noon = Terrain::tables(world);
        // Keep both samples in the same seasonal tint bucket.
        let time = GameTime { total_hours: 24. };
        let rain =
            ClimateClock::new(0, default(), Latitude::POLAR_EQUATOR_DISTANCE)
                .instant(&time)
                .precipitation(0, 0, 1.);
        assert!(rain > 0.);
        world.write_message(TimeSync { time, paused: true });
        mirror.0.update();
        let world = mirror.0.world();
        assert!(world.resource::<MeshQueue>().idle());
        let midnight = Terrain::tables(world);
        assert_ne!(noon, midnight);
        assert_eq!(
            midnight,
            [SkyState::lightmap(0., (rain * 256.).round() / 256.); 4]
        );
    }

    /// Pin the overworld endpoints and rule out inverted light gradients.
    #[test]
    fn lightmap_matches_reference_values() {
        let day = SkyState::lightmap(1., 0.);
        let night = SkyState::lightmap(0., 0.);
        assert!(day[15].abs_diff_eq(Vec4::ONE, 0.01));
        assert!(day[0].truncate().abs_diff_eq(Vec3::splat(0.093), 0.01));
        assert!(
            night[15]
                .truncate()
                .abs_diff_eq(Vec3::new(0.278, 0.278, 0.505), 0.01)
        );
        for table in [day, night, SkyState::lightmap(0.5, 1.)] {
            for pair in table.windows(2) {
                assert!(pair[0].cmple(pair[1]).all());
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
            let open = SkyState::lightmap(sun.daylight(), 0.)[15];
            assert!(open.cmpge(previous).all());
            previous = open;
            // Daylight saturates six degrees either side of the horizon.
            if degree <= -6 {
                assert_eq!(open, SkyState::lightmap(0., 0.)[15]);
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
        let dry = SkyState::lightmap(sun.daylight(), 0.);
        for rain in [0.5, 1.] {
            let rainy = SkyState::lightmap(sun.daylight(), rain);
            assert_eq!(rainy[0], dry[0]);
            assert!(rainy[15].truncate().cmplt(dry[15].truncate()).all());
        }
    }
}
