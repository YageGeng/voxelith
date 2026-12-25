//! Temperature scales elapsed game minutes before they enter a food stack.
use std::ops::Range;

use super::ItemStack;
use crate::{Content, FoodDef};

impl FoodDef {
    // Each knot pairs a temperature in Celsius with its aging multiplier.
    const COLD: (f32, f32) = (0., 0.1);
    const MILD: (f32, f32) = (20., 1.);
    const HOT: (f32, f32) = (40., 2.5);

    /// Interpolate between adjacent knots and hold the endpoint rates outside the curve.
    pub fn rate(temperature_c: f32) -> f32 {
        let ((low, start), (high, end)) = if temperature_c < Self::MILD.0 {
            (Self::COLD, Self::MILD)
        } else {
            (Self::MILD, Self::HOT)
        };
        let fraction = (temperature_c.clamp(low, high) - low) / (high - low);
        start + (end - start) * fraction
    }

    /// Count the fresh-equivalent minutes between two world hours at one temperature.
    ///
    /// Each end rounds on its own, so the parts of a longer interval add up to it
    /// exactly, whether they were settled online by the hour or at once after a pause.
    #[expect(
        clippy::cast_sign_loss,
        reason = "float-to-u32 casts saturate negative time at zero"
    )]
    pub fn minutes(hours: Range<i64>, temperature_c: f32, factor: f32) -> u32 {
        let rate = f64::from(Self::rate(temperature_c)) * f64::from(factor);
        let [start, end] = [hours.start, hours.end]
            .map(|hour| (hour as f64 * 60. * rate).round());
        // The difference stays in floating point until the cast saturates.
        (end - start) as u32
    }

    /// Return the fraction of satiety left after the initial fresh period.
    pub fn freshness(&self, spoil_minutes: u32) -> f32 {
        // Check expiry first so an instantaneous decay never divides by zero.
        if self.expired(spoil_minutes) {
            return 0.;
        }
        let elapsed = spoil_minutes as f32 - self.fresh_hours * 60.;
        if elapsed <= 0. {
            return 1.;
        }
        1. - elapsed / (self.rot_hours * 60.)
    }

    /// Measure time to conversion in minutes before rounding to display hours.
    pub fn remaining_hours(&self, spoil_minutes: u32) -> f32 {
        let total = (self.fresh_hours + self.rot_hours) * 60.;
        (total - spoil_minutes as f32).max(0.) / 60.
    }

    /// Include the last minute of the decay interval in the conversion threshold.
    pub fn expired(&self, spoil_minutes: u32) -> bool {
        self.remaining_hours(spoil_minutes) <= 0.
    }
}

impl ItemStack {
    /// Add temperature-adjusted minutes and replace expired food without changing the count.
    ///
    /// Returns false for anything that no longer changes.
    pub fn age(&mut self, minutes: u32, content: &Content) -> bool {
        let Some(food) = content.items.def(self.item).and_then(|def| def.food)
        else {
            return false;
        };
        let before = *self;
        // The addition saturates on long offline gaps.
        let elapsed = self.spoil.unwrap_or_default().saturating_add(minutes);
        if food.expired(elapsed) {
            *self = Self::builder()
                .item(food.rots_into)
                .count(self.count)
                .build();
        } else {
            self.spoil = Some(elapsed);
        }
        *self != before
    }
}
