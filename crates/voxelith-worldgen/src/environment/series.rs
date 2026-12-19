use std::sync::{Arc, Mutex};

use glam::{IVec2, Vec2};
use typed_builder::TypedBuilder;
use voxelith_climate::{ClimateClock, GameTime, Latitude};
use voxelith_core::{SEA_LEVEL, WORLD_HEIGHT};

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
    const ICE_BALANCE_TEMP: f32 = -4.;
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
}

impl EnvironmentModel {
    /// Cache by world position so neighbours replay their shared edge only once.
    fn corner(
        &self,
        region: RegionPos,
        point: IVec2,
    ) -> Arc<Mutex<CornerSeries>> {
        self.corners.get_or_build(point, || {
            let climate =
                self.generator.region(region).climate(point.x, point.y);
            let means = [SEA_LEVEL, WORLD_HEIGHT - 1]
                .map(|y| ClimateClock::mean_at(climate.temperature, y));
            Mutex::new(
                CornerSeries::builder()
                    // Compute latitude once per weather corner instead of once per block.
                    .latitude(self.clock.latitude(point.y))
                    .rainfall(climate.rainfall)
                    .means(means)
                    .build(),
            )
        })
    }

    /// Replay missing hours together so all four corners share one weather instant.
    pub(super) fn sample(
        &self,
        region: RegionPos,
        hour: i64,
    ) -> [CornerProfile; 4] {
        let points = [IVec2::ZERO, IVec2::X, IVec2::Y, IVec2::ONE]
            .map(|delta| (region.0 + delta) * RegionPos::SIZE);
        let corners = points.map(|p| self.corner(region, p));
        // Acquire locks strictly in global (z, x) order, even across negative seams.
        let mut series = corners
            .each_ref()
            .map(|c| c.lock().expect("corner series poisoned"));
        let year_hours = self.calendar.hours_per_year() as i64;
        let anchor = (hour / year_hours - 1).max(0) * year_hours;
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
                let rain = s.rainfall;
                let precipitation =
                    instant.precipitation(point.x, point.y, rain);
                let temperatures =
                    instant.temperatures(s.means, rain, &s.latitude);
                for (state, t) in s.state.iter_mut().zip(temperatures) {
                    state.advance(t, precipitation);
                }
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
    use crate::{Generator, WorldGenConfig};
    use std::{path::Path, sync::Arc};
    use voxelith_core::{BlockRegistry, Content, WorldBorder};

    /// Late reads across New Year must use the old anchor without rewinding the cache.
    #[test]
    fn previous_hour_survives_anchor_change() {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        // Resolve environment blocks after validating pack references.
        let registry = Content::load(root).unwrap().blocks;
        let config = WorldGenConfig::load(root, &registry).unwrap();
        let generator =
            Arc::new(Generator::new(42, WorldBorder::DEFAULT_RADIUS, config));
        let model =
            EnvironmentModel::new(generator, &registry, Default::default())
                .unwrap();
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
}
