use std::f64::consts::{FRAC_PI_2, TAU};

use voxelith_core::smoothstep;

use crate::{CalendarConfig, GameTime, Latitude};

/// Solar elevation in radians above the local horizon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SunPosition {
    pub elevation: f32,
}

impl SunPosition {
    /// Project the seasonally tilted solar path onto the local vertical.
    pub fn at(lat: &Latitude, time: &GameTime, cfg: &CalendarConfig) -> Self {
        let phi = f64::from(lat.signed()) * FRAC_PI_2;
        let delta = -23.44_f64.to_radians()
            * (TAU * (time.year_rel(cfg) + 10.0 / 365.0)).cos();
        let h = TAU * (time.day_rel() - 0.5);
        let sine = phi.sin() * delta.sin() + phi.cos() * delta.cos() * h.cos();
        // Roundoff at the zenith must not take asin outside its domain.
        Self {
            elevation: sine.clamp(-1.0, 1.0).asin() as f32,
        }
    }

    /// Blend from night to day within six degrees of either side of the horizon.
    pub fn daylight(&self) -> f32 {
        smoothstep((f64::from(self.elevation).to_degrees() + 6.0) / 12.0) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Hemisphere;

    /// Near the March equinox the noon sun passes over the equator.
    #[test]
    fn equinox_noon_equator_overhead() {
        let time = GameTime {
            total_hours: 22.5 * CalendarConfig::HOURS_PER_DAY,
        };
        let lat = Latitude::at(20_000);
        let sun = SunPosition::at(&lat, &time, &CalendarConfig::default());
        assert!(sun.elevation.to_degrees() > 85.0);
    }

    /// Compare the two solstices at 45 degrees north.
    #[test]
    fn summer_days_longer_at_mid_latitude() {
        let cfg = CalendarConfig::default();
        let lat = Latitude::at(-5000);
        let hours = CalendarConfig::HOURS_PER_DAY as i32;
        let [summer, winter] = [51, 105].map(|day| {
            (0..hours)
                .filter(|hour| {
                    let time = GameTime {
                        total_hours: f64::from(day * hours + hour),
                    };
                    SunPosition::at(&lat, &time, &cfg).daylight() > 0.5
                })
                .count()
        });
        assert!(summer > winter + 4);
    }

    /// At each solstice one pole stays lit and the other dark all day.
    #[test]
    fn polar_night_and_day() {
        let cfg = CalendarConfig::default();
        let hours = CalendarConfig::HOURS_PER_DAY as i32;
        for hemisphere in [Hemisphere::North, Hemisphere::South] {
            let lat = Latitude { t: 0.0, hemisphere };
            for day in [51, 105] {
                for h in 0..hours {
                    let time = GameTime {
                        total_hours: f64::from(day * hours + h),
                    };
                    let light = SunPosition::at(&lat, &time, &cfg).daylight();
                    if (hemisphere == Hemisphere::North) == (day == 51) {
                        assert!(light > 0.0);
                    } else {
                        assert!(light.abs() < f32::EPSILON);
                    }
                }
            }
        }
    }
}
