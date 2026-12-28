//! The one wind of this world, for plants, smoke, rain and clouds.
use bevy::{math::DVec2, prelude::*};
use voxelith_climate::Wind;
use voxelith_mesh::Sway;

use crate::{
    ClientClock, ClientSet, LocalWeather, climate::ClientClimate,
    render::RenderOrigin, session::SessionResources,
};

pub(crate) struct WindPlugin;

impl Plugin for WindPlugin {
    /// Read the wind once per frame, right after the weather that drives it.
    fn build(&self, app: &mut App) {
        app.session_resource::<LocalWind>().add_systems(
            Update,
            LocalWind::update
                .after(LocalWeather::update)
                .in_set(ClientSet::Climate),
        );
    }
}

/// The wind under the weather around the player, which every client works out by itself.
#[derive(Resource, Default)]
pub(crate) struct LocalWind(pub Wind);

impl LocalWind {
    /// The seconds after which every quiver of a plant starts again.
    const HOUR: f64 = 3600.;

    /// Follow the clock of the world, so that nothing moves during a pause.
    fn update(
        mut wind: ResMut<'_, Self>,
        clock: Res<'_, ClientClock>,
        climate: Res<'_, ClientClimate>,
        weather: Res<'_, LocalWeather>,
    ) {
        let rain = weather.0.map_or(0., |weather| weather.precipitation);
        wind.0 = climate.fields.wind(&clock.now(), rain);
    }

    /// The blocks after which the trembling of leaves repeats along a trunk.
    const STOREY: i32 = 100;

    /// The rows of `wind.wesl`.
    pub(crate) const ROWS: usize = 10;

    /// Prepare the rows of `wind.wesl`, with places small enough for its precision.
    ///
    /// The numbers of the wind and of the plants go along, so that they stand nowhere else.
    pub(crate) fn rows(&self, origin: &RenderOrigin) -> [Vec4; Self::ROWS] {
        let Self(wind) = self;
        let repeat = DVec2::splat(Wind::REPEAT);
        let ground = origin.0.as_dvec3().xz();
        let [ground, drifted] = [ground, ground - wind.travelled]
            .map(|place| place.rem_euclid(repeat).as_vec2());
        let seconds = wind.seconds.rem_euclid(Self::HOUR) as f32;
        let storey = origin.0.y.rem_euclid(Self::STOREY) as f32;
        // The lowest bits of a motion count its steps.
        let mode = |flag: u8| f32::from(flag >> Sway::STEPS.count_ones());
        let [a, b, c, d] = Wind::WAVES;
        let [e, f] = Wind::EDDIES;
        let (even, gust) = Wind::PUSH;
        let (dark, open) = Wind::SHELTER;
        let (step, fine, growth) = Sway::REACH;
        [
            wind.heading.extend(wind.strength).extend(seconds),
            Vec4::new(ground.x, ground.y, drifted.x, drifted.y),
            Vec4::new(storey, mode(Sway::LEAVES), mode(Sway::CURRENT), 0.),
            Vec4::new(a.0, b.0, c.0, d.0),
            Vec4::new(a.1, b.1, c.1, d.1),
            Vec4::new(a.2, b.2, c.2, d.2),
            Vec4::new(e.0, f.0, e.1, f.1),
            Vec4::new(e.2, f.2, even, gust),
            Vec4::new(
                Wind::REPEAT as f32,
                Wind::CONTRAST,
                dark.into(),
                open.into(),
            ),
            Vec4::new(step, fine.into(), growth, 0.),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{Harness, ShaderCode};

    /// Moving the render origin must not move a single gust.
    #[test]
    fn rows_agree_across_origins() {
        let Harness(mut app, _peer) = Harness::bundled(None);
        app.update();
        let wind = app.world().resource::<LocalWind>();
        assert!(wind.0.strength > 0.);
        let place = IVec3::new(29_000_123, 80, -29_000_456);
        let seen = |origin: IVec3| {
            let [flow, at, height, ..] = wind.rows(&RenderOrigin(origin));
            let near = (place - origin).as_vec3();
            let storey = (height.x + near.y).rem_euclid(100.);
            let near = near.xz();
            let wrap = |at: Vec2| at.rem_euclid(Vec2::splat(768.));
            ((flow, storey), wrap(at.xy() + near), wrap(at.zw() + near))
        };
        let near = seen(place);
        let far = seen(place - IVec3::new(500, 7, -300));
        assert_eq!(near.0, far.0);
        assert!(near.1.abs_diff_eq(far.1, 1e-3));
        assert!(near.2.abs_diff_eq(far.2, 1e-3));
    }

    /// The functions of `wind.wesl` with the rows of one moment.
    struct WindShader {
        code: ShaderCode,
        rows: [Vec4; LocalWind::ROWS],
        origin: IVec3,
    }

    impl WindShader {
        /// Places on all sides of the world, as far out as one can walk.
        const PLACES: [IVec3; 5] = [
            IVec3::ZERO,
            IVec3::new(100, 70, -33),
            IVec3::new(-417, 12, 288),
            IVec3::new(5_001, 130, 7_777),
            IVec3::new(29_000_123, 80, -29_000_456),
        ];

        /// Some winds from a dry day to the worst storm.
        fn winds() -> [Wind; 3] {
            [
                (0.8, 0.3, 1234.5, DVec2::new(10., -20.)),
                (1.3, 2.4, 987.25, DVec2::new(-8_000.5, 3_000.)),
                (Wind::STRONGEST, -1.1, 3599.75, DVec2::new(1e7, -2e6)),
            ]
            .map(|(strength, angle, seconds, travelled)| Wind {
                heading: Vec2::from_angle(angle),
                strength,
                travelled,
                seconds,
            })
        }

        /// Prepare the rows as the renderer counts them from an origin.
        fn new(wind: Wind, origin: IVec3) -> Self {
            Self {
                code: ShaderCode::new(include_str!("render/wind.wesl")),
                rows: LocalWind(wind).rows(&RenderOrigin(origin)),
                origin,
            }
        }

        /// Move a corner at a place in the world. Returns its way and its sheen.
        fn sway(
            &self,
            flags: u8,
            steps: u8,
            place: IVec3,
            sky: u8,
        ) -> (Vec3, f32) {
            let [x, y, z] = (place - self.origin).as_vec3().to_array();
            let mode = flags >> Sway::STEPS.count_ones();
            let call = format!(
                "sway({mode}u, {steps}u, vec3f({x:?}, {y:?}, {z:?}), {sky}.0)"
            );
            let rows = bytemuck::cast_slice(&self.rows);
            let moved = self.code.call(&call, Some((104, "Wind", rows)));
            let [x, y, z, sheen] = moved[..] else {
                panic!("a sway has four numbers: {moved:?}");
            };
            (Vec3::new(x, y, z), sheen)
        }
    }

    /// Plants lean where the shared wind blows, as far as its gusts push them.
    #[test]
    fn plants_follow_the_shared_wind() {
        let (even, share) = Wind::PUSH;
        let (step, fine, growth) = Sway::REACH;
        for wind in WindShader::winds() {
            for place in WindShader::PLACES {
                let ground = place.as_dvec3().xz();
                let gust = wind.gust(ground);
                let heading = wind.heading_at(ground);
                let shader = WindShader::new(wind, place - IVec3::new(9, 4, 7));
                for (steps, sky) in [(1_u8, 15), (5, 12), (6, 15), (7, 15)] {
                    let open = Wind::exposure(sky);
                    let force = wind.strength * (even + share * gust);
                    let force = force.min(1.) * open;
                    let long = step * f32::from(steps)
                        + growth * f32::from(steps.saturating_sub(fine));
                    let (way, sheen) = shader.sway(0, steps, place, sky);
                    let lean = way.xz() / (long * force);
                    // Every plant quivers by itself around the way of the wind.
                    let (along, across) =
                        (lean.dot(heading), lean.dot(heading.perp()));
                    assert!((along - 0.82).abs() < 0.142, "{place} {along}");
                    assert!(across.abs() < 0.182, "{place} {across}");
                    assert_eq!(way.y, 0.);
                    let shine = 1. + 0.06 * gust * (long / 0.1).min(1.) * open;
                    assert!((sheen - shine).abs() < 1e-3, "{place} {sheen}");
                }
            }
        }
    }

    /// Nothing moves in a room, and nothing farther than the culling of the meshes allows.
    #[test]
    fn plants_stay_within_their_bounds() {
        let (dark, _) = Wind::SHELTER;
        for wind in WindShader::winds() {
            for place in WindShader::PLACES {
                let shader = WindShader::new(wind, place);
                for flags in [0, Sway::LEAVES] {
                    for sky in [0, dark] {
                        let still = shader.sway(flags, 7, place, sky);
                        assert_eq!(still, (Vec3::ZERO, 1.));
                    }
                }
                let (bent, _) = shader.sway(0, Sway::STEPS, place, 15);
                assert!(bent.length() <= Sway::MOST, "{bent}");
                let (leaf, _) =
                    shader.sway(Sway::LEAVES, Sway::STEPS, place, 15);
                assert!(leaf.length() > 0. && leaf.length() <= 0.03, "{leaf}");
                // The current of the water knows neither wind nor light.
                let (stem, _) =
                    shader.sway(Sway::CURRENT, Sway::STEPS, place, 0);
                assert!(stem.length() > 0. && stem.length() <= 0.14, "{stem}");
            }
        }
        // The best gust of the worst storm takes the whole way, and no more.
        let (even, gust) = Wind::PUSH;
        let most = Wind::STRONGEST * (even + gust);
        assert!((0.99..=1.).contains(&most), "{most}");
    }

    /// Every kind of plant moves alike, wherever the renderer counts from.
    #[test]
    fn plants_ignore_the_render_origin() {
        for wind in WindShader::winds() {
            for place in WindShader::PLACES {
                for flags in [0, Sway::LEAVES, Sway::CURRENT] {
                    let [near, far] = [IVec3::ZERO, IVec3::new(200, 7, -300)]
                        .map(|gap| {
                            let shader = WindShader::new(wind, place - gap);
                            shader.sway(flags, 7, place, 15).0
                        });
                    assert!(near.abs_diff_eq(far, 1e-4), "{near} {far}");
                }
            }
        }
    }
}
