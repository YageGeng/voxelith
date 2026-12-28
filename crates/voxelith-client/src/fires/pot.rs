//! Read a pot the way that both the label and the open pot describe it.
use voxelith_core::{Content, ItemStack, MixError, Pot};

use crate::i18n::Locale;

/// What a pot has to tell, whichever words and pictures show it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PotNews {
    /// Not even water is left.
    Empty,
    /// A meal or a rest that waits for a bowl or a hand.
    Ready {
        stack: ItemStack,
        /// Every hand can take it out, without a bowl.
        dry: bool,
    },
    Cooking {
        meal: ItemStack,
        /// The hours that it has cooked and that it takes.
        cooked: f64,
        hours: f64,
    },
    /// Nothing cooks from what is in there.
    Wrong(MixError),
    /// Water boils away. This share of the time has passed.
    Reducing(f64),
}

impl From<(&Pot, &Content)> for PotNews {
    /// Foretell the meal by the rules of the server.
    fn from((pot, content): (&Pot, &Content)) -> Self {
        let Some(rules) = content.fire.and_then(|fires| fires.pot) else {
            // Nothing cooks without them.
            return Self::Empty;
        };
        match *pot {
            Pot::Empty => Self::Empty,
            Pot::Meal(stack) => Self::Ready { stack, dry: false },
            Pot::Dry(stack) => Self::Ready { stack, dry: true },
            Pot::Brine { cooked_hours } => {
                let hours = rules.brine.map(|brine| f64::from(brine.hours));
                Self::Reducing(hours.map_or(1., |hours| cooked_hours / hours))
            },
            Pot::Raw {
                slots,
                cooked_hours,
            } => match content.meals.mix(&slots, content) {
                Ok(meal) => Self::Cooking {
                    meal,
                    cooked: cooked_hours.unwrap_or_default(),
                    hours: f64::from(rules.time(&slots)),
                },
                Err(error) => Self::Wrong(error),
            },
        }
    }
}

impl PotNews {
    /// Tell what to do next, or why nothing happens over a fire that is out.
    pub(crate) fn hint<'a>(
        &self,
        lit: bool,
        locale: &'a Locale<'_>,
    ) -> Option<&'a str> {
        Some(locale.text(match self {
            Self::Ready { dry: false, .. } => "pot.serve",
            Self::Ready { dry: true, .. } => "pot.take",
            Self::Cooking { .. } | Self::Reducing(_) if !lit => "pot.cold",
            Self::Empty => "pot.refill",
            Self::Wrong(error) => return Some(locale.mix_error(*error)),
            Self::Cooking { .. } | Self::Reducing(_) => return None,
        }))
    }
}
