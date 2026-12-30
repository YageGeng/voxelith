use std::str::FromStr;

use serde::{
    Deserialize, Serialize,
    de::{IntoDeserializer, value},
};
use thiserror::Error;
use typed_builder::TypedBuilder;

use crate::Hemisphere;

/// Calendar settings shared by the world save and connected clients.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "CalendarFields")]
pub struct CalendarConfig {
    pub minutes_per_day: f64,
    pub days_per_month: u32,
}

/// Keep the named JSON fields and postcard field order identical.
#[derive(Deserialize)]
struct CalendarFields {
    minutes_per_day: f64,
    days_per_month: u32,
}

impl TryFrom<CalendarFields> for CalendarConfig {
    type Error = CalendarError;

    /// Reject invalid rates at both the save and network boundaries.
    fn try_from(fields: CalendarFields) -> Result<Self, Self::Error> {
        let config = Self {
            minutes_per_day: fields.minutes_per_day,
            days_per_month: fields.days_per_month,
        };
        config.validate()?;
        Ok(config)
    }
}

impl Default for CalendarConfig {
    /// Use the standard 48 real minutes per day and 108 days per year.
    fn default() -> Self {
        Self {
            minutes_per_day: 48.0,
            days_per_month: 9,
        }
    }
}

/// Report the invalid calendar field at both save and session boundaries.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum CalendarError {
    #[error("days_per_month must be in 1..=255")]
    DaysPerMonth,
    #[error("minutes_per_day must be finite and positive")]
    MinutesPerDay,
    #[error("game hours per real second must be finite")]
    NonFiniteRate,
}

impl CalendarConfig {
    pub const MONTHS: u32 = 12;
    pub const HOURS_PER_DAY: f64 = voxelith_core::HOURS_PER_DAY;
    /// All tint caches use the same number of intervals per calendar year.
    pub const BUCKETS_PER_YEAR: u8 = 24;

    /// Ensure every day fits CalendarDate and advancing the clock has a finite rate.
    fn validate(&self) -> Result<(), CalendarError> {
        if !(1..=u32::from(u8::MAX)).contains(&self.days_per_month) {
            return Err(CalendarError::DaysPerMonth);
        }
        if !self.minutes_per_day.is_finite() || self.minutes_per_day <= 0.0 {
            return Err(CalendarError::MinutesPerDay);
        }
        if !self.game_hours_per_real_second().is_finite() {
            return Err(CalendarError::NonFiniteRate);
        }
        Ok(())
    }

    /// Count days in a year of equal-length months.
    pub fn days_per_year(&self) -> u32 {
        Self::MONTHS * self.days_per_month
    }

    /// Share the configured year length between replay, tinting and simulation.
    pub fn hours_per_year(&self) -> f64 {
        f64::from(self.days_per_year()) * Self::HOURS_PER_DAY
    }

    /// Convert an elapsed real second to the clock's game-hour units.
    pub fn game_hours_per_real_second(&self) -> f64 {
        Self::HOURS_PER_DAY / (self.minutes_per_day * 60.0)
    }

    /// Start new worlds at 06:00 on the first of the month, whatever its length.
    pub fn new_world_in(&self, start: StartSeason) -> GameTime {
        let days = (start.month() - 1) * self.days_per_month;
        GameTime {
            total_hours: f64::from(days) * Self::HOURS_PER_DAY + 6.,
        }
    }

    /// Divide the configured year into equal half-month tint intervals.
    fn bucket_hours(&self) -> f64 {
        self.hours_per_year() / f64::from(Self::BUCKETS_PER_YEAR)
    }
}

/// A one-based calendar date and a 24-hour time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, TypedBuilder)]
pub struct CalendarDate {
    pub year: u32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
}

impl CalendarDate {
    /// Count the local year, which starts in July south of the equator.
    ///
    /// Every season therefore lies within one local year, even around New Year.
    pub fn local_year(&self, hemisphere: Hemisphere) -> u32 {
        let shift = hemisphere.month_shift();
        let begun =
            shift > 0 && u32::from(self.month) > CalendarConfig::MONTHS - shift;
        self.year + u32::from(begun)
    }

    /// Shift southern months by half a year.
    pub fn local_month(&self, hemisphere: Hemisphere) -> u32 {
        let shift = hemisphere.month_shift();
        (u32::from(self.month) - 1 + shift) % CalendarConfig::MONTHS + 1
    }
}

/// Local season for the current hemisphere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Season {
    Spring,
    Summer,
    Autumn,
    Winter,
}

impl Season {
    /// Divide the local months, which start with the January of a northern year.
    fn of(local_month: u32) -> Self {
        match local_month {
            3..=5 => Self::Spring,
            6..=8 => Self::Summer,
            9..=11 => Self::Autumn,
            _ => Self::Winter,
        }
    }
}

/// When a new world begins, in the seasons of the northern half where all worlds begin.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum StartSeason {
    #[default]
    LateSummer,
    Spring,
}

impl StartSeason {
    /// The month whose first morning is the first of the world.
    pub fn month(self) -> u32 {
        match self {
            Self::LateSummer => 8,
            Self::Spring => 5,
        }
    }

    /// Count the months that are left until the first winter.
    pub fn months_to_winter(self) -> u32 {
        (self.month()..)
            .take_while(|&month| Season::of(month) != Season::Winter)
            .count() as u32
    }
}

impl FromStr for StartSeason {
    type Err = value::Error;

    /// Accept the names that saves use, for the command line and the handbook.
    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::deserialize(name.into_deserializer())
    }
}

/// Elapsed game hours since midnight on January 1 of year one.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GameTime {
    pub total_hours: f64,
}

impl From<u32> for GameTime {
    /// Begin a whole hour, as saves count them.
    fn from(hour: u32) -> Self {
        Self {
            total_hours: hour.into(),
        }
    }
}

impl GameTime {
    /// Count completed minutes, for jobs that run once per game minute.
    pub fn whole_minutes(&self) -> i64 {
        (self.total_hours * 60.).floor() as i64
    }

    /// Count completed hours for nonnegative simulation and replay timestamps.
    pub fn whole_hours(&self) -> i64 {
        self.total_hours.max(0.) as i64
    }

    /// Return elapsed days including the current fractional day.
    pub fn total_days(&self) -> f64 {
        self.total_hours / CalendarConfig::HOURS_PER_DAY
    }

    /// Return annual phase starting at zero on January 1.
    pub fn year_rel(&self, cfg: &CalendarConfig) -> f64 {
        let days = f64::from(cfg.days_per_year());
        self.total_days().rem_euclid(days) / days
    }

    /// Return the fraction of the day elapsed since midnight.
    pub fn day_rel(&self) -> f64 {
        self.hour() / CalendarConfig::HOURS_PER_DAY
    }

    /// Return the local hour including minutes and seconds.
    pub fn hour(&self) -> f64 {
        self.total_hours.rem_euclid(CalendarConfig::HOURS_PER_DAY)
    }

    /// Split elapsed whole minutes into a date without rounding up partial minutes.
    #[expect(
        clippy::cast_sign_loss,
        reason = "elapsed game time starts at zero"
    )]
    pub fn date(&self, cfg: &CalendarConfig) -> CalendarDate {
        let minutes = (self.total_hours * 60.0) as u64;
        let hours_per_day = CalendarConfig::HOURS_PER_DAY as u64;
        let days = minutes / (hours_per_day * 60);
        let months = days / u64::from(cfg.days_per_month);
        let per_year = u64::from(CalendarConfig::MONTHS);
        CalendarDate::builder()
            .year((months / per_year + 1) as u32)
            .month((months % per_year + 1) as u8)
            .day((days % u64::from(cfg.days_per_month) + 1) as u8)
            .hour((minutes / 60 % hours_per_day) as u8)
            .minute((minutes % 60) as u8)
            .build()
    }

    /// Shift the northern month bands by six months south of the equator.
    pub fn season(
        &self,
        cfg: &CalendarConfig,
        hemisphere: Hemisphere,
    ) -> Season {
        // Keep season bands and fruiting months on the same hemisphere boundary.
        Season::of(self.date(cfg).local_month(hemisphere))
    }

    /// Lead the calendar by one month when sampling seasonal colours.
    pub fn season_rel(
        &self,
        cfg: &CalendarConfig,
        hemisphere: Hemisphere,
    ) -> f64 {
        let north = (self.year_rel(cfg)
            + 1.0 / f64::from(CalendarConfig::MONTHS))
            % 1.0;
        (north + hemisphere.year_shift()) % 1.0
    }

    /// Return the half-month tint index, wrapping to zero each January.
    #[expect(
        clippy::cast_sign_loss,
        reason = "Euclidean remainder is nonnegative"
    )]
    pub fn season_bucket(&self, cfg: &CalendarConfig) -> u8 {
        (self.total_hours / cfg.bucket_hours())
            .rem_euclid(f64::from(CalendarConfig::BUCKETS_PER_YEAR))
            as u8
    }

    /// Freeze tint sampling at the midpoint of this year's current bucket.
    pub fn bucket_midpoint(&self, cfg: &CalendarConfig) -> Self {
        let width = cfg.bucket_hours();
        Self {
            total_hours: ((self.total_hours / width).floor() + 0.5) * width,
        }
    }

    /// Advance a copy of the clock by an interval measured in real seconds.
    pub fn advanced(&self, real_seconds: f64, cfg: &CalendarConfig) -> Self {
        Self {
            total_hours: self.total_hours
                + real_seconds * cfg.game_hours_per_real_second(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Invalid saves and handshakes must fail before date or rate arithmetic.
    #[test]
    fn calendar_validation_checks_date_and_rate_bounds() {
        let mut cfg = CalendarConfig::default();
        for days in [0, 256, u32::MAX] {
            cfg.days_per_month = days;
            assert_eq!(cfg.validate(), Err(CalendarError::DaysPerMonth));
        }
        for days in [1, 255] {
            cfg.days_per_month = days;
            assert_eq!(cfg.validate(), Ok(()));
        }
        for minutes in [0.0, -1.0, f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
            cfg.minutes_per_day = minutes;
            assert_eq!(cfg.validate(), Err(CalendarError::MinutesPerDay));
        }
        cfg.minutes_per_day = f64::from_bits(1);
        assert_eq!(cfg.validate(), Err(CalendarError::NonFiniteRate));
    }

    /// Pin the first morning of both presets and the default real-time conversion.
    #[test]
    fn new_worlds_begin_on_the_first_at_six() {
        assert_eq!(StartSeason::default(), StartSeason::LateSummer);
        for (start, month, season, winter) in [
            (StartSeason::LateSummer, 8, Season::Summer, 4),
            (StartSeason::Spring, 5, Season::Spring, 7),
        ] {
            assert_eq!(start.months_to_winter(), winter);
            for days_per_month in [1, 3, 9, 30, 255] {
                let cfg = CalendarConfig {
                    days_per_month,
                    ..Default::default()
                };
                let t = cfg.new_world_in(start);
                let d = t.date(&cfg);
                assert_eq!(
                    (d.year, d.month, d.day, d.hour, d.minute),
                    (1, month, 1, 6, 0)
                );
                assert_eq!(t.season(&cfg, Hemisphere::North), season);
                assert_eq!(t.advanced(120., &cfg).date(&cfg).hour, 7);
            }
        }
        assert_eq!(CalendarConfig::default().days_per_year(), 108);
    }

    /// The command line and the save share the names of the presets.
    #[test]
    fn start_seasons_have_names() {
        for (name, start) in [
            ("late-summer", StartSeason::LateSummer),
            ("spring", StartSeason::Spring),
        ] {
            assert_eq!(name.parse(), Ok(start));
        }
        let error = "winter".parse::<StartSeason>().unwrap_err().to_string();
        assert!(error.contains("late-summer"), "{error}");
    }

    /// A minute before midnight and midnight must fall in different months.
    #[test]
    fn month_and_year_roll_over() {
        for days in [9, 30] {
            let cfg = CalendarConfig {
                days_per_month: days,
                ..Default::default()
            };
            for (month, next) in [(1, (1, 2)), (CalendarConfig::MONTHS, (2, 1))]
            {
                let end =
                    f64::from(month * days) * CalendarConfig::HOURS_PER_DAY;
                let before = GameTime {
                    total_hours: end - 1.0 / 60.0,
                }
                .date(&cfg);
                assert_eq!(
                    (before.day, before.hour, before.minute),
                    (days as u8, 23, 59)
                );
                let after = GameTime { total_hours: end }.date(&cfg);
                assert_eq!((after.year, after.month), next);
                assert_eq!((after.day, after.hour, after.minute), (1, 0, 0));
            }
        }
    }

    /// Whole years leave no residual phase.
    #[test]
    fn year_rel_zero_on_jan_first() {
        let cfg = CalendarConfig::default();
        for total_hours in [0.0, 2592.0, 5184.0] {
            assert!(
                GameTime { total_hours }.year_rel(&cfg).abs() < f64::EPSILON
            );
        }
    }

    /// Midpoints belong to the current year even after the last bucket wraps.
    #[test]
    fn season_buckets_wrap() {
        let cfg = CalendarConfig::default();
        for i in 0..2 * CalendarConfig::BUCKETS_PER_YEAR {
            let start = f64::from(i) * 108.0;
            for total_hours in [start, start + 107.99] {
                let time = GameTime { total_hours };
                assert_eq!(
                    time.season_bucket(&cfg),
                    i % CalendarConfig::BUCKETS_PER_YEAR
                );
                assert_eq!(
                    time.bucket_midpoint(&cfg),
                    GameTime {
                        total_hours: start + 54.0
                    }
                );
            }
        }
    }

    /// Check both hemispheres at every month boundary.
    #[test]
    fn southern_seasons_opposite() {
        use Season::*;
        let cfg = CalendarConfig::default();
        for month in 1..=CalendarConfig::MONTHS {
            let time = GameTime {
                total_hours: f64::from(month - 1) * 216.0,
            };
            let expected = match month {
                3..=5 => (Spring, Autumn),
                6..=8 => (Summer, Winter),
                9..=11 => (Autumn, Spring),
                _ => (Winter, Summer),
            };
            assert_eq!(
                (
                    time.season(&cfg, Hemisphere::North),
                    time.season(&cfg, Hemisphere::South)
                ),
                expected
            );
        }
    }

    /// Colours lead the calendar by one month and flip across the equator.
    #[test]
    fn southern_season_rel_shifted_half_year() {
        let cfg = CalendarConfig::default();
        for h in 0..2592 {
            let time = GameTime {
                total_hours: f64::from(h),
            };
            let north = time.season_rel(&cfg, Hemisphere::North);
            assert!(
                (north
                    - (time.year_rel(&cfg)
                        + 1.0 / f64::from(CalendarConfig::MONTHS))
                        % 1.0)
                    .abs()
                    < 1e-12
            );
            assert!(
                (time.season_rel(&cfg, Hemisphere::South)
                    - (north + 0.5) % 1.0)
                    .abs()
                    < 1e-12
            );
        }
    }
}
