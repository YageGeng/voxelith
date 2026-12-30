use glam::DVec3;
use noise::{Fbm, MultiFractal, NoiseFn, OpenSimplex};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockPos, SplitMix64, smootherstep, smoothstep};

use crate::{
    CalendarConfig, GameTime, Hemisphere, Latitude,
    wind::{Wind, WindField},
};

/// Seed-specific weather fields shared by all locations and times.
#[derive(TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub struct ClimateClock {
    // Bind the seasonal period to the world alongside the noise tables.
    calendar: CalendarConfig,
    yearly: Fbm<OpenSimplex>,
    daily: Fbm<OpenSimplex>,
    clouds: Fbm<OpenSimplex>,
    suppression: Fbm<OpenSimplex>,
    wind: WindField,
    /// Decides how late each break of the weather is.
    breaks: u64,
}

impl ClimateClock {
    /// Cooling in Celsius per block above sea level.
    pub const LAPSE_PER_BLOCK: f32 = 0.15;

    const DRY_DAILY_RANGE: f64 = 18.0;
    const RAIN_DAMPING: f64 = 13.0;
    const COLDEST_HOUR: f64 = 4.0;
    const YEARLY_ANOMALY: f64 = 3.0;
    const POLAR_SEASONAL_RANGE: f64 = 65.0;
    const NORTH_COLDEST_MONTH: f64 = 0.5;
    const SOUTH_COLDEST_MONTH: f64 =
        Self::NORTH_COLDEST_MONTH + CalendarConfig::MONTHS as f64 / 2.0;

    // Spatial divisors and per-game-day drift are independent of calendar length.
    const CLOUD_SCALE: f64 = 18.0;
    const CLOUD_DRIFT: DVec3 = DVec3::new(18.0, 0.0, 4.0);
    const SUPPRESSION_SCALE: f64 = 8.0;
    const SUPPRESSION_DRIFT: DVec3 = DVec3::new(24.0, 0.0, 6.0);

    // Tuned together against annual dry, temperate and wet coverage.
    pub const NEUTRAL_RAINFALL: f64 = 0.6;
    const RAIN_OFFSET_GAIN: f64 = 2.;
    const CLOUD_GAIN: f64 = 1.6;
    const CLEARING_GAIN: f64 = 5.;
    const CLEARING_THRESHOLD: f64 = 1.;
    const RAIN_THRESHOLD: f64 = 0.45;
    const CLOUD_BIAS: f64 = 0.52;
    const SUPPRESSION_GAIN: f64 = 4.0;
    const SUPPRESSION_BIAS: f64 = 0.38;

    /// So many hours pass from one break of the weather to the next on average.
    const BREAK_EVERY: f64 = 60.;
    /// How long no rain falls at all in every break, which is enough to fire a pit in the
    /// open.
    const BREAK: f64 = 12.;
    /// Rain fades out and comes back within so many hours.
    const FADE: f64 = 2.;
    /// A break can come so much later than planned, so nobody can set a clock by it. No spell
    /// of rain or snow lasts longer than 60 + 24 - 12 = 72 hours in between.
    const LATENESS: f64 = 24.;
    /// The breaks cross the land the same way as the fields above, by so many blocks a day.
    /// That is fast enough that nobody sees the edge of one.
    const BREAK_SPEED: f64 = 8000.;

    /// Precipitation falls as snow strictly below this temperature in Celsius.
    pub const SNOW_BELOW: f32 = 0.;

    /// Build immutable octave tables once from independent SplitMix64 draws.
    pub fn new(seed: u64, calendar: CalendarConfig) -> Self {
        let mut draws = SplitMix64(seed);
        let mut field = |octaves, frequency| {
            // Fbm::new seeds its default octaves consecutively before resizing.
            let reserve = Fbm::<OpenSimplex>::DEFAULT_OCTAVE_COUNT as u32 - 1;
            let base = draws.draw() as u32 % (u32::MAX - reserve);
            Fbm::new(base).set_octaves(octaves).set_frequency(frequency)
        };
        let [yearly, daily, clouds, suppression] = [
            field(3, 0.001),
            field(3, 1.0),
            field(4, 0.02 / 3.0),
            field(3, 0.004 / 3.0),
        ];
        Self::builder()
            .calendar(calendar)
            .yearly(yearly)
            .daily(daily)
            .clouds(clouds)
            .suppression(suppression)
            // New fields come last, so that they leave the others of a seed alone.
            .wind(WindField::from(&mut draws))
            .breaks(draws.draw())
            .build()
    }

    /// Tell how hard it may rain at a place on its own clock in days, from not at all in the
    /// middle of a break up to as hard as it likes.
    ///
    /// Nobody has to remember for how long it has been raining, so both ends and every replay
    /// of the past agree.
    fn shower(&self, days: f64) -> f64 {
        let hours = days * CalendarConfig::HOURS_PER_DAY;
        let round = hours.div_euclid(Self::BREAK_EVERY);
        let mut draws =
            SplitMix64(self.breaks ^ (round as i64).cast_unsigned());
        let late = SplitMix64::unit(draws.draw());
        // Every break lies within its own round together with both edges.
        let start = Self::FADE + late * Self::LATENESS;
        let into = hours.rem_euclid(Self::BREAK_EVERY) - start;
        let away = (-into).max(into - Self::BREAK);
        smoothstep((away / Self::FADE).clamp(0., 1.))
    }

    /// Share the calendar that drives these fields with presentation and timekeeping.
    pub fn calendar(&self) -> &CalendarConfig {
        &self.calendar
    }

    /// Read the wind at a time and at a place with this much rain.
    pub fn wind(&self, time: &GameTime, precipitation: f32) -> Wind {
        let seconds =
            time.total_hours / self.calendar.game_hours_per_real_second();
        self.wind.at(seconds, precipitation)
    }

    /// Cool only above sea level, clamping before subtraction to accept any Y.
    pub fn mean_at(sea_level_mean: f32, y: i32) -> f32 {
        sea_level_mean
            - Self::LAPSE_PER_BLOCK
                * (y.max(voxelith_core::SEA_LEVEL) - voxelith_core::SEA_LEVEL)
                    as f32
    }

    /// Evaluate the shared fields just once for all sites sampled at this time.
    pub fn instant(&self, time: &GameTime) -> WeatherInstant<'_> {
        let days = time.total_days();
        let point = [days, 0.];
        let day = CalendarConfig::HOURS_PER_DAY;
        let phase =
            cyc(Self::COLDEST_HOUR, time.hour(), day).abs() / (day / 2.);
        WeatherInstant::builder()
            .clock(self)
            .days(days)
            .month(
                time.year_rel(&self.calendar)
                    * f64::from(CalendarConfig::MONTHS),
            )
            .swing(smoothstep(phase) - 0.5)
            .anomaly([
                self.yearly.get(point).clamp(-1., 1.) * Self::YEARLY_ANOMALY,
                self.daily.get(point).clamp(-1., 1.),
            ])
            .build()
    }
}

/// A shared time slice borrows the spatial noise tables without copying them.
#[derive(TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub struct WeatherInstant<'a> {
    clock: &'a ClimateClock,
    days: f64,
    month: f64,
    swing: f64,
    anomaly: [f64; 2],
}

/// Local conditions at one block, including the latitude used for seasonal display.
#[derive(Clone, Copy)]
pub struct WeatherSample {
    pub latitude: Latitude,
    pub temperature: f32,
    pub precipitation: f32,
}

impl WeatherSample {
    /// Check for water from the sky, which puts out open fires.
    pub fn is_rain(&self) -> bool {
        self.precipitation > 0. && !self.is_snow()
    }

    /// Exactly the threshold temperature still produces rain.
    pub fn is_snow(&self) -> bool {
        self.temperature < ClimateClock::SNOW_BELOW
    }
}

impl WeatherInstant<'_> {
    /// Apply altitude and latitude to the annual means shared by both peers.
    pub fn sample(
        &self,
        pos: BlockPos,
        sea_level_mean: f32,
        rainfall: f32,
    ) -> WeatherSample {
        let latitude = Latitude::at(pos.0.z);
        let mean = ClimateClock::mean_at(sea_level_mean, pos.0.y);
        WeatherSample {
            latitude,
            temperature: self.temperature(mean, rainfall, &latitude),
            precipitation: self.precipitation(pos.0.x, pos.0.z, rainfall),
        }
    }

    /// Sample a single elevation using the same arithmetic as replay.
    pub fn temperature(
        &self,
        mean: f32,
        rain_mean: f32,
        lat: &Latitude,
    ) -> f32 {
        let [temperature] = self.temperatures([mean], rain_mean, lat);
        temperature
    }

    /// Share one seasonal offset and rainfall adjustment across site elevations.
    pub fn temperatures<const N: usize>(
        &self,
        means: [f32; N],
        rain_mean: f32,
        lat: &Latitude,
    ) -> [f32; N] {
        let offset = self.seasonal_offset(lat);
        let swing = self.swing
            * (ClimateClock::DRY_DAILY_RANGE
                - f64::from(rain_mean) * ClimateClock::RAIN_DAMPING);
        // Keep yearly and daily terms separate to preserve exact replay rounding.
        let [yearly, daily] = self.anomaly;
        means.map(|mean| {
            (f64::from(mean + offset) + swing + yearly + daily) as f32
        })
    }

    /// Compute the frost baseline without daily swings or weather noise.
    pub fn seasonal_temperature(&self, mean: f32, lat: &Latitude) -> f32 {
        mean + self.seasonal_offset(lat)
    }

    /// Reuse the seasonal anomaly across every cell on one latitude row.
    pub fn seasonal_offset(&self, lat: &Latitude) -> f32 {
        let amp =
            f64::from(lat.signed().abs()) * ClimateClock::POLAR_SEASONAL_RANGE;
        let coldest = match lat.hemisphere {
            Hemisphere::North => ClimateClock::NORTH_COLDEST_MONTH,
            Hemisphere::South => ClimateClock::SOUTH_COLDEST_MONTH,
        };
        let months = f64::from(CalendarConfig::MONTHS);
        let dist = cyc(coldest, self.month, months).abs() / (months / 2.0);
        (amp * (smootherstep(dist) - 0.5)) as f32
    }

    /// Advect two cloud fields in game days, retaining block precision at the border.
    pub fn precipitation(&self, x: i32, z: i32, rain_mean: f32) -> f32 {
        let offset = ((f64::from(rain_mean) - ClimateClock::NEUTRAL_RAINFALL)
            * ClimateClock::RAIN_OFFSET_GAIN)
            .clamp(-1.0, 1.0);
        let d = self.days;
        let pos = DVec3::new(f64::from(x), f64::from(z), 0.0);
        let fast =
            pos / ClimateClock::CLOUD_SCALE + d * ClimateClock::CLOUD_DRIFT;
        let slow = pos / ClimateClock::SUPPRESSION_SCALE
            + d * ClimateClock::SUPPRESSION_DRIFT;
        // Keep the fast field near the rain threshold. A wider slow field
        // lets suppression clear even wet sites when the offset is positive.
        let n4 = (self.clock.clouds.get(fast.to_array())
            + ClimateClock::CLOUD_BIAS)
            .clamp(0.0, 1.0);
        let n3 = (self.clock.suppression.get(slow.to_array())
            * ClimateClock::SUPPRESSION_GAIN
            + ClimateClock::SUPPRESSION_BIAS)
            .clamp(0.0, 1.0);
        let cloudness = (n4 * ClimateClock::CLOUD_GAIN
            - (n3 * ClimateClock::CLEARING_GAIN
                - ClimateClock::CLEARING_THRESHOLD
                - offset)
                .clamp(0.0, 1.0)
            + offset)
            .max(0.0);
        let rain = (cloudness - ClimateClock::RAIN_THRESHOLD).clamp(0.0, 1.0);
        if rain <= 0. {
            return 0.;
        }
        let lag = pos.x / ClimateClock::BREAK_SPEED;
        // The lower one counts, because both together would fall off too steeply.
        rain.min(self.clock.shower(d + lag)) as f32
    }
}

/// Shortest signed cyclic distance is pure math independent of any clock or unit.
fn cyc(a: f64, b: f64, period: f64) -> f64 {
    ((b - a) % period + 1.5 * period) % period - period / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    impl ClimateClock {
        // Exercise the same sites for annual coverage and 32-block continuity.
        const SITES: [(i32, i32); 3] =
            [(0, 0), (12_345, -6_789), (-29_000_000, 29_000_000)];
    }

    /// A custom month length moves the January minimum and July maximum together.
    #[test]
    fn offsets_follow_the_world_calendar() {
        let cfg = CalendarConfig {
            days_per_month: 2,
            ..Default::default()
        };
        let clock = ClimateClock::new(1, cfg);
        let lat = Latitude {
            t: 0.0,
            hemisphere: Hemisphere::North,
        };
        for (day, expected) in [(1.0, -32.5), (13.0, 32.5)] {
            let time = GameTime {
                total_hours: day * CalendarConfig::HOURS_PER_DAY,
            };
            let instant = clock.instant(&time);
            let offset = instant.seasonal_offset(&lat);
            assert!((offset - expected).abs() < f32::EPSILON);
            assert!(
                (instant.seasonal_temperature(5.0, &lat) - (5.0 + offset))
                    .abs()
                    < f32::EPSILON
            );
        }
    }

    /// Sample the whole seasonal curve so both extrema and their phases are pinned.
    #[test]
    fn coldest_mid_january_north_mid_july_south() {
        let clock = ClimateClock::new(1, CalendarConfig::default());
        for hemisphere in [Hemisphere::North, Hemisphere::South] {
            let lat = Latitude { t: 0.5, hemisphere };
            let sample = |hour| {
                clock
                    .instant(&GameTime {
                        total_hours: f64::from(hour),
                    })
                    .seasonal_temperature(10.0, &lat)
            };
            let (cold, warm) = match hemisphere {
                Hemisphere::North => (108, 1404),
                Hemisphere::South => (1404, 108),
            };
            assert!(sample(cold) < sample(warm));
            let range = sample(cold)..=sample(warm);
            assert!((0..2592).all(|h| range.contains(&sample(h))));
        }
    }

    /// The equator has no seasonal swing and the poles have the full range.
    #[test]
    fn seasonal_amplitude_is_lat_times_65() {
        let clock = ClimateClock::new(1, CalendarConfig::default());
        for t in [0.0, 0.25, 0.5, 1.0] {
            let lat = Latitude {
                t,
                hemisphere: Hemisphere::North,
            };
            let [jan, jul] = [108.0, 1404.0].map(|total_hours| {
                clock
                    .instant(&GameTime { total_hours })
                    .seasonal_temperature(12.0, &lat)
            });
            assert!((jul - jan - (1.0 - t) * 65.0).abs() < 1e-5);
            assert!((jan + jul - 24.0).abs() < 1e-5);
        }
    }

    /// Subtract simultaneous wet readings to cancel the shared weather noise.
    #[test]
    fn coldest_4am_warmest_4pm() {
        let clock = ClimateClock::new(1, CalendarConfig::default());
        let lat = Latitude::at(0);
        let swing = |hour| {
            let [dry, wet] = [0.0, 1.0].map(|rain| {
                clock
                    .instant(&GameTime {
                        total_hours: f64::from(hour),
                    })
                    .temperature(10.0, rain, &lat)
            });
            dry - wet
        };
        assert!((swing(4) + 6.5).abs() < 1e-5);
        assert!((swing(16) - 6.5).abs() < 1e-5);
        assert!(
            (0..CalendarConfig::HOURS_PER_DAY as i32)
                .all(|h| (swing(4)..=swing(16)).contains(&swing(h)))
        );
    }

    /// Confirm the damped swing in the complete temperature including noise.
    #[test]
    fn rain_damps_daily_swing() {
        let clock = ClimateClock::new(1, CalendarConfig::default());
        let lat = Latitude::at(20_000);
        let [dry, wet] = [0.0, 1.0].map(|rain| {
            let [low, high] = [4.0, 16.0].map(|total_hours| {
                clock
                    .instant(&GameTime { total_hours })
                    .temperature(10.0, rain, &lat)
            });
            high - low
        });
        assert!(wet > 0.0 && (dry - wet - 13.0).abs() < 1e-5);
    }

    /// Independent threads must reproduce both fields bit for bit.
    #[test]
    fn deterministic_across_instances() {
        let sample = |seed| {
            let clock = ClimateClock::new(seed, CalendarConfig::default());
            let time =
                CalendarConfig::default().new_world_in(Default::default());
            let temp =
                clock
                    .instant(&time)
                    .temperature(10.0, 0.5, &Latitude::at(0));
            let rain = clock.instant(&time).precipitation(120, 0, 0.9);
            (temp.to_bits(), rain.to_bits())
        };
        let other = std::thread::spawn(move || sample(1))
            .join()
            .expect("weather thread");
        assert_eq!(sample(1), other);
        assert_ne!(sample(1 + (1_u64 << 32)), other);
    }

    /// Check climate averages without allowing a permanently wet individual site.
    #[test]
    fn rain_fraction_matches_climate() {
        let mut total = DVec3::ZERO;
        let mut samples = 0;
        for seed in 1..=4 {
            let clock = ClimateClock::new(seed, CalendarConfig::default());
            for (x, z) in ClimateClock::SITES {
                let [dry, temperate, wet] = [0.1, 0.5, 0.9].map(|rain| {
                    let hours = (0..2592)
                        .filter(|&h| {
                            let time = GameTime {
                                total_hours: f64::from(h),
                            };
                            clock.instant(&time).precipitation(x, z, rain) > 0.0
                        })
                        .count();
                    hours as f64 / 2592.0
                });
                // Allow 15 points of variation but require dry hours at wet sites. The
                // breaks take about a fifth of the rain from each of them.
                assert!(
                    dry < 0.25
                        && (0.05..=0.55).contains(&temperate)
                        && (0.35..=0.90).contains(&wet),
                    "seed {seed} ({x},{z}): {dry:.5} {temperate:.5} {wet:.5}"
                );
                total += DVec3::new(dry, temperate, wet);
                samples += 1;
            }
        }
        let [dry, temperate, wet] = (total / f64::from(samples)).to_array();
        assert!(
            dry < 0.10
                && (0.20..=0.40).contains(&temperate)
                && (0.50..=0.85).contains(&wet),
            "mean: {dry:.5} {temperate:.5} {wet:.5}"
        );
    }

    /// Even at the wettest places no spell lasts longer than three days, and at least every
    /// three and a half days there is half a day without any rain. The numbers are what the
    /// game promises, so they do not come from the constants.
    #[test]
    fn every_spell_of_rain_ends() {
        const STEPS: u32 = 4;
        let mut longest = 0;
        for seed in 1..=4 {
            let clock = ClimateClock::new(seed, CalendarConfig::default());
            for (x, z) in ClimateClock::SITES {
                for rain in [0.7, 1.] {
                    let [mut wet, mut dry, mut rest] = [0; 3];
                    for step in 0..2592 * STEPS {
                        let time = GameTime {
                            total_hours: f64::from(step) / f64::from(STEPS),
                        };
                        let instant = clock.instant(&time);
                        if instant.precipitation(x, z, rain) > 0. {
                            (wet, dry) = (wet + 1, 0);
                            longest = longest.max(wet);
                        } else {
                            (wet, dry) = (0, dry + 1);
                            if dry >= 12 * STEPS {
                                rest = step;
                            }
                        }
                        let place = format!("seed {seed} ({x},{z}) at {step}");
                        assert!(step - rest <= 84 * STEPS, "{place}");
                    }
                }
            }
        }
        assert!((48 * STEPS..=72 * STEPS).contains(&longest), "{longest}");
    }

    /// The breaks alone keep that promise, whatever the clouds do. Every round of the weather
    /// has a single break, also long before the first day and in the farthest future, so the
    /// longest spell follows from the ends of the breaks around it.
    #[test]
    fn breaks_come_in_every_round() {
        const HOUR: f64 = 1. / CalendarConfig::HOURS_PER_DAY;
        let clock = ClimateClock::new(7, CalendarConfig::default());
        let dry = |hours: f64| clock.shower(hours * HOUR) <= 0.;
        let [mut shortest, mut longest] = [f64::MAX, 0_f64];
        // The last ones lie farther away than any world gets old, with room for its width.
        for first in [-1_000_000, -4_000, 1_000_000] {
            let mut last_end = None;
            for round in first..first + 8_000 {
                let start = f64::from(round) * 60.;
                // Nobody notices where one round ends and the next one begins.
                assert_eq!(
                    clock.shower(start * HOUR).to_bits(),
                    1_f64.to_bits()
                );
                assert_eq!(
                    clock.shower((start - 1e-6) * HOUR).to_bits(),
                    1_f64.to_bits()
                );
                let hours = (0..60).map(|hour| start + f64::from(hour));
                let mut inside = hours.filter(|&it| dry(it));
                let first = inside.next().expect("a break");
                let last = inside.next_back().expect("a long break");
                assert!((11. ..=12.).contains(&(last - first)), "{round}");
                // Find both ends to the second.
                let end = |mut inner: f64, mut outer: f64| {
                    while (inner - outer).abs() > 1e-4 {
                        let middle = f64::midpoint(inner, outer);
                        if dry(middle) {
                            inner = middle;
                        } else {
                            outer = middle;
                        }
                    }
                    inner
                };
                let [begin, stop] =
                    [end(first, first - 1.), end(last, last + 1.)];
                assert!((stop - begin - 12.).abs() < 1e-3, "{round}");
                if let Some(old) = last_end.replace(stop) {
                    let spell: f64 = begin - old;
                    shortest = shortest.min(spell);
                    longest = longest.max(spell);
                }
            }
        }
        assert!((24. - 1e-3..25.).contains(&shortest), "{shortest}");
        assert!((71. ..72. + 1e-3).contains(&longest), "{longest}");
    }

    /// Every place has its breaks, up to both ends of the widest world and before the first
    /// day as well. They only come later or earlier there.
    #[test]
    fn breaks_reach_the_ends_of_the_world() {
        let edge = voxelith_core::WorldBorder::DEFAULT_RADIUS;
        let clock = ClimateClock::new(3, CalendarConfig::default());
        for x in [-edge, -1, 0, edge - 1] {
            for start in [-2_000_000, -30, 2_000_000] {
                let [mut wet, mut rains] = [0; 2];
                for hour in 0..4_000 {
                    let time = GameTime {
                        total_hours: f64::from(start + hour),
                    };
                    let rain = clock.instant(&time).precipitation(x, -x, 1.);
                    assert!((0. ..=1.).contains(&rain), "{x} at {hour}");
                    wet = if rain > 0. { wet + 1 } else { 0 };
                    rains += u32::from(rain > 0.);
                    assert!(wet <= 72, "{x} at {hour}");
                }
                assert!(rains > 1_000, "{x} from {start}: {rains}");
            }
        }
    }

    /// Moving one chunk along either axis must not cross a sharp rain seam.
    #[test]
    fn precipitation_spatially_continuous() {
        for seed in [1, 2, 3, 4, 42] {
            let clock = ClimateClock::new(seed, CalendarConfig::default());
            let mut peak = 0.0_f32;
            for (x, z) in ClimateClock::SITES {
                for h in 0..2592 {
                    let time = GameTime {
                        total_hours: f64::from(h),
                    };
                    let instant = clock.instant(&time);
                    for rain in [0.5, 0.9] {
                        let center = instant.precipitation(x, z, rain);
                        assert!((0.0..=1.0).contains(&center));
                        for (dx, dz) in [(32, 0), (0, -32)] {
                            let neighbor =
                                instant.precipitation(x + dx, z + dz, rain);
                            peak = peak.max((neighbor - center).abs());
                        }
                    }
                }
            }
            assert!(peak < 0.15, "seed {seed}: maximum change {peak}");
        }
    }

    /// The edge of a break does not make the edge of a cloud any steeper. Here both fall off
    /// towards the same side.
    #[test]
    fn breaks_have_no_sharp_edge() {
        let clock = ClimateClock::new(
            13_240_222_984_075_671_213,
            CalendarConfig::default(),
        );
        let time = GameTime {
            total_hours: 1997. + 8. / 60.,
        };
        let instant = clock.instant(&time);
        let [a, b] = [22_848, 22_880]
            .map(|x| instant.precipitation(x, 20_001, 198. / 255.));
        assert!(a > 0. && (a - b).abs() < 0.15, "{a} and {b}");
    }

    /// Exercise signed coordinates beyond the block precision of f32.
    #[test]
    fn climate_finite_and_continuous_far_from_origin() {
        let clock = ClimateClock::new(42, CalendarConfig::default());
        for z in [-29_000_000, 29_000_000] {
            for h in 0..2592 {
                let time = GameTime {
                    total_hours: f64::from(h),
                };
                let instant = clock.instant(&time);
                let [a, b] = [z, z + 32].map(|row| {
                    let lat = Latitude::at(row);
                    let t = instant.temperature(10.0, 0.5, &lat);
                    let p = instant.precipitation(-z, row, 0.5);
                    assert!(t.is_finite() && (0.0..=1.0).contains(&p));
                    (t, p)
                });
                assert!((a.0 - b.0).abs() < 0.03 && (a.1 - b.1).abs() < 0.15);
            }
        }
    }

    /// The snow threshold is exclusive, including rain at exactly zero degrees.
    #[test]
    fn snow_below_zero_degrees() {
        assert_eq!(
            [-0.01, 0., 0.01].map(|t| t < ClimateClock::SNOW_BELOW),
            [true, false, false]
        );
    }
}
