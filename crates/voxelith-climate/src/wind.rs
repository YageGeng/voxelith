//! One wind for a whole world, which moves plants, smoke, rain and clouds alike.
//!
//! It is a pure function of the climate seed, the time and the rain, so every client finds
//! the same gust at the same place, and a server could ask for it at any time.
use std::f64::consts::TAU;

use glam::{DVec2, Vec2};
use typed_builder::TypedBuilder;
use voxelith_core::{SplitMix64, smoothstep};

/// The part of the wind that belongs to a world and never changes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct WindField {
    /// Where the turns of the wind and its lulls start, in radians.
    phases: [f64; 3],
}

impl From<&mut SplitMix64> for WindField {
    /// Draw a start for every slow change, so that no two worlds share their winds.
    fn from(draws: &mut SplitMix64) -> Self {
        let phases = [(); 3].map(|()| f64::from(draws.draw() as u32));
        Self {
            phases: phases.map(|draw| draw / f64::from(u32::MAX) * TAU),
        }
    }
}

impl WindField {
    // The gusts drift on the sum of two turning vectors. Its integral is exact at any time,
    // so the pattern never jumps while the direction changes.
    /// How fast the gusts move on average, in blocks per second.
    const PACE: f64 = 7.5;
    /// The part of each vector, and the seconds that it takes to turn around. The smaller
    /// one turns the other way and never bends the wind by more than 21 degrees.
    const TURNS: [(f64, f64); 2] = [(1., 9000.), (0.35, -2300.)];
    /// The seconds from one lull to the next.
    const LULL: f64 = 410.;
    /// The rain from which on a storm blows as hard as it can.
    const STORM: f32 = 0.7;

    /// Read the wind some real seconds after the start of the world.
    pub(crate) fn at(&self, seconds: f64, precipitation: f32) -> Wind {
        let [first, second, lull] = self.phases;
        let mut pace = DVec2::ZERO;
        let mut travelled = DVec2::ZERO;
        for ((part, period), phase) in
            Self::TURNS.into_iter().zip([first, second])
        {
            let rate = TAU / period;
            let way = DVec2::from_angle(phase + rate * seconds);
            pace += way * part;
            // The integral of a turning vector lags a quarter turn behind it.
            travelled -= way.perp() * (Self::PACE * part / rate);
        }
        let calm = 0.9 + 0.1 * (lull + TAU / Self::LULL * seconds).sin();
        let storm = smoothstep((precipitation / Self::STORM).clamp(0., 1.));
        Wind::builder()
            .heading(pace.normalize().as_vec2())
            .strength(calm as f32 * (1. + (Wind::STRONGEST - 1.) * storm))
            .travelled(travelled)
            .seconds(seconds)
            .build()
    }
}

/// The wind at one moment.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub struct Wind {
    /// The way it blows over the X and the Z axis, one block long.
    pub heading: Vec2,
    /// About one on a dry day and up to [`Self::STRONGEST`] in a storm.
    pub strength: f32,
    /// How far the gusts have drifted since the start of the world, in blocks.
    pub travelled: DVec2,
    /// The real seconds behind all this, which only pass while the world runs.
    pub seconds: f64,
}

impl Default for Wind {
    /// Start with dead air until somebody asks a world for its wind.
    fn default() -> Self {
        Self::builder()
            .heading(Vec2::X)
            .strength(0.)
            .travelled(DVec2::ZERO)
            .seconds(0.)
            .build()
    }
}

impl Wind {
    /// The strength of the worst storm.
    pub const STRONGEST: f32 = 1.8;
    /// All patterns repeat after this many blocks, so that a renderer can count from any
    /// multiple of it.
    pub const REPEAT: f64 = 768.;
    /// The waves that add up to the gusts: how often they fit into one repetition along X
    /// and Z, which makes them 25 to 44 blocks long, and their part of the whole.
    pub const WAVES: [(f32, f32, f32); 4] = [
        (17., 5., 0.35),
        (-9., 20., 0.3),
        (23., -14., 0.2),
        (6., 30., 0.15),
    ];
    /// Makes room for calm and gusty places, because the waves seldom agree.
    pub const CONTRAST: f32 = 1.8;
    /// The part of its whole way that a wind of strength one bends a plant, and how much
    /// more or less a gust makes of it.
    pub const PUSH: (f32, f32) = (0.34, 0.215);
    /// Eddies that stand on the ground and bend the wind: how often they fit into one
    /// repetition along X and Z, and by how much they turn it, in radians.
    pub const EDDIES: [(f32, f32, f32); 2] = [(5., 3., 0.3), (-3., 6., 0.25)];
    /// What a wind of strength one does to things in the air, in blocks per second.
    const SPEED: f32 = 1.5;
    /// The darkest level of skylight that lets no wind in, and the brightest one.
    pub const SHELTER: (u8, u8) = (8, 15);

    /// Tell a gust from a lull at a place, from -1 to 1.
    pub fn gust(&self, place: DVec2) -> f32 {
        let at = (place - self.travelled) / Self::REPEAT;
        let sum: f64 = Self::WAVES
            .into_iter()
            .map(|(x, z, part)| {
                let turns = at.dot(DVec2::new(x.into(), z.into()));
                f64::from(part) * (turns * TAU).sin()
            })
            .sum();
        (sum as f32 * Self::CONTRAST).clamp(-1., 1.)
    }

    /// Tell where the wind blows at a place, bent by the eddies there.
    pub fn heading_at(&self, place: DVec2) -> Vec2 {
        let at = place / Self::REPEAT;
        let turns = Self::EDDIES.into_iter().map(|(x, z, turn)| {
            let phase = at.dot(DVec2::new(x.into(), z.into()));
            f64::from(turn) * (phase * TAU).sin()
        });
        Vec2::from_angle(turns.sum::<f64>() as f32).rotate(self.heading)
    }

    /// Tell how fast the wind carries something light over open land, in blocks per second.
    pub fn velocity(&self, place: DVec2) -> Vec2 {
        let gust = 1. + 0.4 * self.gust(place);
        self.heading_at(place) * (Self::SPEED * self.strength * gust)
    }

    /// Tell how much of the wind reaches a place by the skylight there, from 0 to 1.
    pub fn exposure(sky: u8) -> f32 {
        let (dark, open) = Self::SHELTER;
        let share =
            f32::from(sky.saturating_sub(dark)) / f32::from(open - dark);
        share.min(1.).powi(2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl WindField {
        /// Draw the wind of one world.
        fn seeded(seed: u64) -> Self {
            Self::from(&mut SplitMix64(seed))
        }
    }

    /// The same seed and time give the same wind, and other worlds have another one.
    #[test]
    fn wind_is_a_function_of_seed_time_and_rain() {
        let read = |seed| WindField::seeded(seed).at(12_345., 0.3);
        assert_eq!(read(7), read(7));
        assert!(read(7).heading.distance(read(8).heading) > 1e-3);
    }

    /// The gusts go where the wind blows, at every hour of a long session.
    #[test]
    fn gusts_drift_downwind() {
        let field = WindField::seeded(3);
        for start in (0..40).map(|n| f64::from(n) * 977. + 1e7) {
            let [a, b] = [start, start + 0.01].map(|at| field.at(at, 0.));
            let pace = (b.travelled - a.travelled) / 0.01;
            let way = a.heading.as_dvec2();
            assert!(pace.normalize().dot(way) > 0.999, "{pace} {way}");
            assert!((4.8..=10.2).contains(&pace.length()), "{pace}");
            // Whoever runs along with the gusts always sees the same one.
            let place = DVec2::new(1e6, -2e6);
            let moved = place + b.travelled - a.travelled;
            assert!((a.gust(place) - b.gust(moved)).abs() < 1e-4);
        }
    }

    /// The direction changes, but nobody notices it from one second to the next.
    #[test]
    fn heading_turns_slowly() {
        let field = WindField::seeded(3);
        let heading = |second: u32| field.at(f64::from(second), 0.).heading;
        let steps = (0..9000).map(|s| heading(s).angle_to(heading(s + 1)));
        assert!(steps.map(f32::abs).fold(0., f32::max) < 0.003);
        assert!((0..9000).any(|s| heading(s).dot(heading(0)) < -0.9));
    }

    /// Rain brings more wind, and nothing ever blows harder than a storm.
    #[test]
    fn strength_follows_the_weather() {
        let field = WindField::seeded(3);
        for second in 0..500 {
            let [dry, rain, storm] = [0., 0.35, 1.]
                .map(|rain| field.at(f64::from(second), rain).strength);
            assert!((0.8..=1.).contains(&dry), "{dry}");
            assert!(dry * 1.3 < rain && rain * 1.2 < storm);
            assert!(storm <= Wind::STRONGEST);
        }
    }

    /// The pattern repeats without a seam and has waves of 24 to 48 blocks.
    #[test]
    fn gusts_repeat_without_a_seam() {
        let wind = WindField::seeded(3).at(100., 0.);
        let row =
            |z: f64| (0..768).map(move |x| wind.gust(DVec2::new(x.into(), z)));
        for (a, b) in row(0.).zip(row(Wind::REPEAT)) {
            assert!((a - b).abs() < 1e-4);
        }
        for (x, z, _) in Wind::WAVES {
            let length = Wind::REPEAT as f32 / x.hypot(z);
            assert!((24. ..=48.).contains(&length), "{length}");
        }
        let spread = |it: fn(f32, f32) -> f32| row(5.).reduce(it).unwrap();
        assert!(spread(f32::max) > 0.8 && spread(f32::min) < -0.8);
    }

    /// Smoke and grass follow the same eddies, which never turn the wind around.
    #[test]
    fn eddies_bend_the_wind_a_little() {
        let wind = WindField::seeded(3).at(100., 0.);
        let turns = (0..768).map(|x| {
            let place = DVec2::new(f64::from(x), f64::from(x) * 0.37);
            let way = wind.velocity(place).normalize();
            assert!(way.abs_diff_eq(wind.heading_at(place), 1e-5));
            wind.heading.angle_to(way).abs()
        });
        let most = turns.fold(0., f32::max);
        assert!((0.3..=0.551).contains(&most), "{most}");
    }

    /// Under a roof the air stands still, and only the open sky lets all of it in.
    #[test]
    fn rooms_keep_the_wind_out() {
        let shares: Vec<_> = (0..=15).map(Wind::exposure).collect();
        assert!(shares.is_sorted());
        assert_eq!(shares[..=8], [0.; 9]);
        assert_eq!(shares[15], 1.);
    }
}
