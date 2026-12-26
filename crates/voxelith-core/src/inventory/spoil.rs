//! Temperature scales elapsed game minutes before they enter a food stack.
use std::ops::Range;

use super::ItemStack;
use crate::{Content, FoodDef, Nourishment};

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

    /// Start as far into the fresh time or into the decay as another food already is.
    #[expect(
        clippy::cast_sign_loss,
        reason = "validated durations and elapsed minutes are nonnegative"
    )]
    pub(crate) fn as_stale_as(&self, other: &Self, spoil_minutes: u32) -> u32 {
        let mut left = f64::from(spoil_minutes);
        let mut spoil = 0.;
        for (from, to) in [
            (other.fresh_hours, self.fresh_hours),
            (other.rot_hours, self.rot_hours),
        ] {
            let [from, to] = [from, to].map(|hours| f64::from(hours) * 60.);
            if from > 0. {
                spoil += (left / from).min(1.) * to;
            }
            left = (left - from).max(0.);
        }
        // Rounding down keeps food of the last minute from arriving as rot.
        spoil as u32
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
    /// Work out what one piece gives at its age, or nothing if nobody can eat it.
    pub fn nourishment(&self, content: &Content) -> Option<Nourishment> {
        let food = content.items.def(self.item)?.edible()?;
        let freshness = food.freshness(self.spoil.unwrap_or_default());
        let mut satiety = [0.; 5];
        let mut add = |category, amount: f32| {
            *satiety
                .get_mut(category as usize)
                .expect("one level per group") += amount * freshness;
        };
        if let Some(category) = food.category {
            add(category, food.satiety);
        }
        for item in self.meal.iter().flat_map(|meal| meal.0).flatten() {
            // A changed pack can take the use for a pot away.
            if let Some(food) = content.items.def(item)?.food
                && let Some((category, stew)) = food.category.zip(food.stew)
            {
                add(category, stew);
            }
        }
        Some(Nourishment {
            satiety,
            meal: food.is_meal(),
        })
    }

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
