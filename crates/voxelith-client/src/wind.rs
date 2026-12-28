//! The one wind of this world, for plants, smoke, rain and clouds.
use bevy::{math::DVec2, prelude::*};
use voxelith_climate::Wind;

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

    /// Prepare the rows of `wind.wesl`, with places small enough for its precision.
    pub(crate) fn rows(&self, origin: &RenderOrigin) -> [Vec4; 3] {
        let Self(wind) = self;
        let repeat = DVec2::splat(Wind::REPEAT);
        let ground = origin.0.as_dvec3().xz();
        let [ground, drifted] = [ground, ground - wind.travelled]
            .map(|place| place.rem_euclid(repeat).as_vec2());
        let seconds = wind.seconds.rem_euclid(Self::HOUR) as f32;
        [
            wind.heading.extend(wind.strength).extend(seconds),
            Vec4::new(ground.x, ground.y, drifted.x, drifted.y),
            Vec4::X * origin.0.y.rem_euclid(Self::STOREY) as f32,
        ]
    }
}

#[cfg(test)]
mod tests {
    use voxelith_mesh::Sway;

    use super::*;
    use crate::tests::Harness;

    /// Moving the render origin must not move a single gust.
    #[test]
    fn rows_agree_across_origins() {
        let Harness(mut app, _peer) = Harness::bundled(None);
        app.update();
        let wind = app.world().resource::<LocalWind>();
        assert!(wind.0.strength > 0.);
        let place = IVec3::new(29_000_123, 80, -29_000_456);
        let seen = |origin: IVec3| {
            let [flow, at, height] = wind.rows(&RenderOrigin(origin));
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

    /// The shader repeats the numbers of the shared wind, because it cannot import them.
    #[test]
    fn shader_repeats_the_constants() {
        let source = include_str!("render/wind.wesl");
        let row = |pick: fn(&(f32, f32, f32)) -> f32| {
            let [a, b, c, d] = Wind::WAVES.each_ref().map(pick);
            format!("vec4({a:?}, {b:?}, {c:?}, {d:?})")
        };
        let (dark, open) = Wind::SHELTER;
        let (even, gust) = Wind::PUSH;
        for (name, value) in [
            ("repeat", format!("{:?}", Wind::REPEAT)),
            ("waves_x", row(|wave| wave.0)),
            ("waves_z", row(|wave| wave.1)),
            ("parts", row(|wave| wave.2)),
            ("contrast", format!("{:?}", Wind::CONTRAST)),
            ("push", format!("vec2({even:?}, {gust:?})")),
            ("eddy_x", {
                let [a, b] = Wind::EDDIES.map(|eddy| eddy.0);
                format!("vec2({a:?}, {b:?})")
            }),
            ("eddy_z", {
                let [a, b] = Wind::EDDIES.map(|eddy| eddy.1);
                format!("vec2({a:?}, {b:?})")
            }),
            ("eddy_turns", {
                let [a, b] = Wind::EDDIES.map(|eddy| eddy.2);
                format!("vec2({a:?}, {b:?})")
            }),
            ("shelter", format!("vec2({dark}.0, {open}.0)")),
            ("leaves", format!("{}u", Sway::LEAVES >> 3)),
            ("current", format!("{}u", Sway::CURRENT >> 3)),
        ] {
            let line = format!("const {name} = {value};");
            assert!(source.contains(&line), "{line}");
        }
        let (step, fine, growth) = Sway::REACH;
        let reach = format!(
            "{step:?} * count + {growth:?} * max(count - {fine}.0, 0.0)"
        );
        assert!(source.contains(&reach), "{reach}");
        // The best gust of the worst storm takes the whole way, and no more.
        let most = Wind::STRONGEST * (even + gust);
        assert!((0.99..=1.).contains(&most), "{most}");
    }
}
