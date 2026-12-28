//! Temperature scales elapsed game minutes before they enter a food stack.
use std::ops::Range;

use super::{ItemStack, Meal};
use crate::{
    Content, FoodCategory, FoodDef, FoodKind, ItemId, Nourishment, PlainFood,
};

impl FoodDef {
    // Each knot pairs a temperature in Celsius with its aging multiplier.
    const COLD: (f32, f32) = (0., 0.1);
    /// A mild day, from which all other rates count.
    pub const MILD: (f32, f32) = (20., 1.);
    const HOT: (f32, f32) = (40., 2.5);
    /// Nothing keeps food longer than this, however many ways add up.
    pub(crate) const SLOWEST: f32 = 0.05;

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

    /// Combine everything that decides how fast food spoils.
    ///
    /// The factor belongs to the container and to the food itself. A cellar only helps
    /// where it is warmer outside than it can get in there, see [`crate::Room::cellar`].
    pub fn decay(temperature_c: f32, cellar: Option<f32>, factor: f32) -> f32 {
        let outside = Self::rate(temperature_c);
        let environment = cellar.map_or(outside, |cap| outside.min(cap));
        (environment * factor).clamp(Self::SLOWEST, f32::MAX)
    }

    /// Count the fresh-equivalent minutes between two world hours at one rate of decay.
    ///
    /// Each end rounds on its own, so the parts of a longer interval add up to it
    /// exactly, whether they were settled online by the hour or at once after a pause.
    #[expect(
        clippy::cast_sign_loss,
        reason = "float-to-u32 casts saturate negative time at zero"
    )]
    pub fn minutes(hours: Range<i64>, rate: f32) -> u32 {
        let rate = f64::from(rate);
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
        // No rounding may make food of the same kind any fresher.
        if (self.fresh_hours, self.rot_hours)
            == (other.fresh_hours, other.rot_hours)
        {
            return spoil_minutes;
        }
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
    /// Make something new, which is no fresher than the worst food that went into it.
    pub fn made_of<'a>(
        item: ItemId,
        count: u16,
        sources: impl Iterator<Item = &'a Self>,
        content: &Content,
    ) -> Option<Self> {
        let mut made = Self::fresh(item, count, content)?;
        if let Some(food) = content.items.def(item)?.food {
            let ages = sources.filter_map(|it| it.age_as(&food, content));
            made.spoil = Some(ages.max().unwrap_or_default());
        }
        Some(made)
    }

    /// Tell how old another food is that has come as far as this one. Whatever is no food
    /// has no age.
    pub(super) fn age_as(
        &self,
        food: &FoodDef,
        content: &Content,
    ) -> Option<u32> {
        let own = content.items.def(self.item)?.food?;
        Some(food.as_stale_as(&own, self.spoil.unwrap_or_default()))
    }

    /// Work out what one piece gives at its age, or nothing if nobody can eat it.
    pub fn nourishment(&self, content: &Content) -> Option<Nourishment> {
        let food = content.items.def(self.item)?.edible()?;
        let freshness = food.freshness(self.spoil.unwrap_or_default());
        let mut satiety = [0.; FoodCategory::ALL.len()];
        let mut plain = 0.;
        let mut add = |category, amount: f32| {
            *satiety
                .get_mut(category as usize)
                .expect("one level per group") += amount * freshness;
        };
        if let Some(food) = food.plain() {
            add(food.category, food.satiety.unwrap_or_default());
        }
        for item in self.meal.iter().flat_map(|meal| meal.items).flatten() {
            let def = content.items.def(item)?;
            plain += def.seasoning.unwrap_or_default() * freshness;
            // A changed pack can take the use for a pot away.
            if let Some(food) = def.food.and_then(|food| food.plain()) {
                add(food.category, food.stew.unwrap_or_default());
            }
        }
        Some(Nourishment {
            satiety,
            plain,
            meal: food.is_meal(),
        })
    }

    /// Name what the first portion leaves in the hand: the rest of the meal, no longer
    /// sealed, or its empty vessel. Any other food leaves nothing.
    pub fn leftover(&self, content: &Content) -> Option<Self> {
        let food = content.items.def(self.item)?.food?;
        let opens_into = match food.kind {
            FoodKind::Plain(PlainFood { leaves, .. }) => {
                return Self::fresh(leaves?, 1, content);
            },
            FoodKind::Meal { opens_into } => opens_into,
        };
        let Some(meal) = self.meal.filter(|meal| meal.portions > 1) else {
            return Self::fresh(food.rots_into, 1, content);
        };
        let item = opens_into.unwrap_or(self.item);
        let open = content.items.def(item)?.food?;
        let mut rest = *self;
        rest.item = item;
        rest.count = 1;
        rest.spoil = self.age_as(&open, content);
        rest.meal = Some(Meal {
            portions: meal.portions - 1,
            ..meal
        });
        Some(rest)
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
