//! What each part of the game tells the texts of the handbook about itself.
use std::{fmt::Display, ops::RangeInclusive};

/// A type with numbers that guides quote by a name.
///
/// Whoever adds a rule or a property adds its name right there. The writer of the guides only
/// finds the thing that a text is about.
pub(crate) trait Quotable {
    /// Tell a rule that is the same for everything of this type.
    fn rule(_field: &str) -> Option<f64> {
        None
    }

    /// Tell a property of this very thing.
    fn quote(&self, _field: &str) -> Option<String> {
        None
    }

    /// Turn a part of an hour into whole minutes.
    fn minutes(hours: f64) -> f64 {
        (hours * 60.).round()
    }

    /// Write a share as a percentage without the noise of its binary digits.
    fn percent(share: f32) -> f64 {
        (f64::from(share) * 1000.).round() / 10.
    }

    /// Drop the noise of the binary digits of a small factor.
    fn hundredths(factor: f32) -> f64 {
        Self::percent(factor) / 100.
    }

    /// Write a range as one number if both ends are the same.
    fn range<T: Display + PartialEq>(range: RangeInclusive<T>) -> String {
        let (min, max) = range.into_inner();
        if min == max {
            min.to_string()
        } else {
            format!("{min}–{max}")
        }
    }
}

impl<T: Quotable> Quotable for Option<T> {
    /// Let a part that is missing tell nothing.
    fn quote(&self, field: &str) -> Option<String> {
        self.as_ref()?.quote(field)
    }
}
