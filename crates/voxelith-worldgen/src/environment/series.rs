use std::{
    ops::Range,
    sync::{Arc, Mutex},
};

use glam::{IVec2, Vec2};
use typed_builder::TypedBuilder;
use voxelith_climate::{ClimateClock, GameTime, Latitude, WeatherInstant};
use voxelith_core::{SEA_LEVEL, Spell, WORLD_HEIGHT};

use super::EnvironmentModel;
use crate::RegionPos;

/// Snow and ice potential at one elevation of a world-space corner.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct CornerState {
    snow: f32,
    ice: f32,
}

impl CornerState {
    const MELT_TEMP: f32 = 1.5;
    const TRACE_RAIN: f32 = 0.05;
    const MELT_DIVISOR: f32 = 15.;
    const SNOW_DIVISOR: f32 = 3.;
    const ICE_BALANCE_TEMP: f32 = Spell::LAKE_FREEZES;
    const ICE_TEMP_RANGE: f32 = 10.;

    /// Apply one completed hour of accumulation and thaw before either cap is exceeded.
    fn advance(&mut self, t: f32, precipitation: f32) {
        let delta = if t > Self::MELT_TEMP
            || (precipitation < Self::TRACE_RAIN && t > 0.)
        {
            -t / Self::MELT_DIVISOR
        } else {
            precipitation / Self::SNOW_DIVISOR
        };
        self.snow = (self.snow + delta).clamp(0., EnvironmentModel::SNOW_CAP);
        let freeze = ((Self::ICE_BALANCE_TEMP - t) / Self::ICE_TEMP_RANGE)
            .clamp(-1., 1.);
        self.ice = (self.ice + freeze).clamp(0., EnvironmentModel::ICE_CAP);
    }
}

/// Both altitude endpoints travel together through cache hits and late reads.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct CornerProfile {
    pub sea: Vec2,
    pub top: Vec2,
}

impl CornerProfile {
    /// Read snow and ice at the height of a block. Lakes and shores need no vertical blend.
    pub(super) fn at(self, y: i32) -> Vec2 {
        if y <= SEA_LEVEL {
            return self.sea;
        }
        let height = (y.min(WORLD_HEIGHT - 1) - SEA_LEVEL) as f32;
        let span = (WORLD_HEIGHT - 1 - SEA_LEVEL) as f32;
        self.sea.lerp(self.top, height / span)
    }

    /// Blend the same two endpoints along either axis of the regional grid.
    pub(super) fn blend(self, other: Self, [near, far]: [f32; 2]) -> Self {
        Self {
            sea: self.sea * near + other.sea * far,
            top: self.top * near + other.top * far,
        }
    }
}

impl From<[CornerState; 2]> for CornerProfile {
    /// Pair the two potentials for each elevation before horizontal interpolation.
    fn from(states: [CornerState; 2]) -> Self {
        let [sea, top] = states.map(|s| Vec2::new(s.snow, s.ice));
        Self { sea, top }
    }
}

/// A boundary point can be reached by any of its four incident regions.
#[derive(TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub(super) struct CornerSeries {
    rainfall: f32,
    latitude: Latitude,
    means: [f32; 2],
    #[builder(default)]
    anchor_hour: i64,
    #[builder(default)]
    last_hour: i64,
    #[builder(default)]
    state: [CornerState; 2],
    #[builder(default)]
    previous: Option<(i64, [CornerState; 2])>,
}

impl CornerSeries {
    /// Keep late reads from rewinding the latest published hour across New Year.
    fn prepare(&mut self, hour: i64, anchor: i64) -> Option<CornerProfile> {
        if hour == self.last_hour {
            return Some(self.state.into());
        }
        if let Some((previous, state)) = self.previous
            && previous == hour
        {
            return Some(state.into());
        }
        self.previous = Some((self.last_hour, self.state));
        if self.anchor_hour != anchor || hour < self.last_hour {
            self.anchor_hour = anchor;
            self.last_hour = anchor;
            self.state = Default::default();
        }
        None
    }

    /// Let the weather of one whole hour work on both elevations.
    fn pass(&mut self, point: IVec2, instant: &WeatherInstant<'_>) {
        let rain = self.rainfall;
        let precipitation = instant.precipitation(point.x, point.y, rain);
        let temperatures =
            instant.temperatures(self.means, rain, &self.latitude);
        for (state, t) in self.state.iter_mut().zip(temperatures) {
            state.advance(t, precipitation);
        }
    }
}

impl EnvironmentModel {
    /// Name the corners of a region in the order northwest, northeast, southwest, southeast.
    fn corner_points(region: RegionPos) -> [IVec2; 4] {
        [IVec2::ZERO, IVec2::X, IVec2::Y, IVec2::ONE]
            .map(|delta| (region.0 + delta) * RegionPos::SIZE)
    }

    /// Find the hour from which the snow of this one is replayed: the start of last year.
    fn anchor(&self, hour: i64) -> i64 {
        let year_hours = self.calendar.hours_per_year() as i64;
        (hour / year_hours - 1).max(0) * year_hours
    }

    /// Start the history of one corner from its climate.
    fn series(&self, region: RegionPos, point: IVec2) -> CornerSeries {
        let climate = self.generator.region(region).climate(point.x, point.y);
        let means = [SEA_LEVEL, WORLD_HEIGHT - 1]
            .map(|y| ClimateClock::mean_at(climate.temperature, y));
        CornerSeries::builder()
            // Compute latitude once per weather corner instead of once per block.
            .latitude(Latitude::at(point.y))
            .rainfall(climate.rainfall)
            .means(means)
            .build()
    }

    /// Repeat a stretch of the past hour by hour, with the same results as [`Self::sample`].
    ///
    /// The shared series only move forward. A rewind would cost every other column a replay,
    /// so this one works on its own copies.
    pub(super) fn replay(
        &self,
        region: RegionPos,
        hours: Range<i64>,
    ) -> Vec<[CornerProfile; 4]> {
        let points = Self::corner_points(region);
        let mut series = points.map(|point| self.series(region, point));
        let mut next = hours.start;
        let mut anchor = None;
        hours
            .map(|hour| {
                let start = self.anchor(hour);
                if anchor.replace(start) != Some(start) {
                    next = start;
                    for series in &mut series {
                        series.state = Default::default();
                    }
                }
                for past in next..hour {
                    let instant = self.clock.instant(&GameTime {
                        total_hours: past as f64,
                    });
                    for (series, point) in series.iter_mut().zip(points) {
                        series.pass(point, &instant);
                    }
                }
                next = hour;
                series.each_ref().map(|series| series.state.into())
            })
            .collect()
    }
    /// Cache by world position so neighbours replay their shared edge only once.
    fn corner(
        &self,
        region: RegionPos,
        point: IVec2,
    ) -> Arc<Mutex<CornerSeries>> {
        self.corners
            .get_or_build(point, || Mutex::new(self.series(region, point)))
    }

    /// Replay missing hours together so all four corners share one weather instant.
    pub(super) fn sample(
        &self,
        region: RegionPos,
        hour: i64,
    ) -> [CornerProfile; 4] {
        let points = Self::corner_points(region);
        let corners = points.map(|p| self.corner(region, p));
        // Acquire locks strictly in global (z, x) order, even across negative seams.
        let mut series = corners
            .each_ref()
            .map(|c| c.lock().expect("corner series poisoned"));
        let year_hours = self.calendar.hours_per_year() as i64;
        let anchor = self.anchor(hour);
        let hits = series.each_mut().map(|s| s.prepare(hour, anchor));
        let start = series
            .iter()
            .zip(hits)
            .filter_map(|(s, hit)| hit.is_none().then_some(s.last_hour))
            .min()
            .unwrap_or(hour);
        for h in start..hour {
            let instant = self.clock.instant(&GameTime {
                total_hours: h as f64,
            });
            for ((s, point), hit) in series.iter_mut().zip(points).zip(hits) {
                if hit.is_some() || h < s.last_hour {
                    continue;
                }
                // A racing worker can request the penultimate hour on a cold cache.
                // At New Year only the old anchor can supply that snapshot.
                if h == hour - 1 && hour % year_hours != 0 {
                    s.previous = Some((h, s.state));
                }
                s.pass(point, &instant);
            }
        }
        let mut samples = hits.into_iter();
        series.map(|mut s| {
            samples
                .next()
                .expect("one hit per corner")
                .unwrap_or_else(|| {
                    s.last_hour = hour;
                    s.state.into()
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Bundled;
    use std::sync::Arc;

    /// Late reads across New Year must use the old anchor without rewinding the cache.
    #[test]
    fn previous_hour_survives_anchor_change() {
        let pack = Bundled::load();
        let generator = Arc::new(pack.world(42));
        let calendar = Default::default();
        let model =
            EnvironmentModel::new(generator, &pack.registry, calendar).unwrap();
        let region = RegionPos::from((0, 0));
        let shared = model.corner(region, IVec2::ZERO);
        assert!(Arc::ptr_eq(
            &shared,
            &model.corner(RegionPos(IVec2::NEG_ONE), IVec2::ZERO)
        ));
        let boundary = 2 * model.calendar.hours_per_year() as i64;
        let previous = model.sample(region, boundary - 1);
        let current = model.sample(region, boundary);
        // Only the shared edge is already cached when the neighbour first replays.
        let east = model.sample(RegionPos(IVec2::X), boundary);
        assert_eq!([current[1], current[3]], [east[0], east[2]]);
        assert_eq!(model.sample(region, boundary - 1), previous);
        assert_eq!(shared.lock().unwrap().last_hour, boundary);
    }

    /// A replay of the past ends in the very same bits as the hours that passed one by one.
    #[test]
    fn replay_matches_live_hours() {
        let pack = Bundled::load();
        let generator = Arc::new(pack.world(42));
        let calendar = Default::default();
        let model =
            EnvironmentModel::new(generator, &pack.registry, calendar).unwrap();
        // The cold south keeps its snow over New Year, where the anchor moves on.
        let region = RegionPos::from((0, -9000));
        let year = model.calendar.hours_per_year() as i64;
        let hours = 2 * year - 300..2 * year + 200;
        let live: Vec<_> = hours
            .clone()
            .map(|hour| model.sample(region, hour))
            .collect();
        assert!(live.iter().any(|corners| corners[0].sea.x > 0.));
        assert_eq!(model.replay(region, hours), live);
    }
}
