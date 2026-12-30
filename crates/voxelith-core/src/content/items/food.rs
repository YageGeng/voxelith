//! What players eat, and what becomes of it with time.
use std::time::Duration;

use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{ItemId, ItemRegistry};
use crate::content::{ContentError, Quotable, pack::PackFile};

/// What raw food can do to whoever eats it.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sickness {
    pub chance: f32,
    /// How many game hours one piece adds.
    pub hours: f64,
}

/// The groups of food, each of which nourishes a player on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FoodCategory {
    Protein,
    Vegetable,
    Grain,
    Fruit,
    Dairy,
}

impl FoodCategory {
    /// In the order of the discriminants, which is also the order on the screen.
    pub const ALL: [Self; 5] = [
        Self::Protein,
        Self::Vegetable,
        Self::Grain,
        Self::Fruit,
        Self::Dairy,
    ];

    /// Borrow the level of this group out of an array in the order of [`Self::ALL`]. A match
    /// rather than an index, so that it cannot miss.
    pub fn of<T>(self, levels: &mut [T; 5]) -> &mut T {
        let [protein, vegetable, grain, fruit, dairy] = levels;
        match self {
            Self::Protein => protein,
            Self::Vegetable => vegetable,
            Self::Grain => grain,
            Self::Fruit => fruit,
            Self::Dairy => dairy,
        }
    }

    /// Point to the text that names the group.
    pub fn key(self) -> &'static str {
        match self {
            Self::Protein => "food.protein",
            Self::Vegetable => "food.vegetable",
            Self::Grain => "food.grain",
            Self::Fruit => "food.fruit",
            Self::Dairy => "food.dairy",
        }
    }
}

/// How food keeps, and what it does to whoever eats it. All products have their IDs
/// before any stacks enter simulation.
#[derive(Debug, Clone, Copy, TypedBuilder)]
pub struct FoodDef {
    pub fresh_hours: f32,
    pub rot_hours: f32,
    pub rots_into: ItemId,
    /// Multiplies the speed at which it spoils, wherever it is.
    #[builder(default = 1.)]
    pub keeps: f32,
    pub kind: FoodKind,
}

/// Where the value of food comes from.
#[derive(Debug, Clone, Copy)]
pub enum FoodKind {
    Plain(PlainFood),
    /// Only a pot makes it. Its stack names what went into it, and it rots into its
    /// empty vessel.
    Meal {
        /// What is left after the first bite of something sealed.
        opens_into: Option<ItemId>,
    },
}

/// Food with a value of its own.
#[derive(Debug, Clone, Copy, TypedBuilder)]
pub struct PlainFood {
    pub category: FoodCategory,
    /// How much a bite feeds. Without it, nobody can eat it before it has been in a pot or
    /// over a fire.
    #[builder(default)]
    pub satiety: Option<f32>,
    /// How much one piece feeds as part of a meal. Nothing else goes into a pot.
    #[builder(default)]
    pub stew: Option<f32>,
    #[builder(default)]
    pub sickness: Option<Sickness>,
    /// The empty vessel, such as that of milk.
    #[builder(default)]
    pub leaves: Option<ItemId>,
}

impl Quotable for FoodDef {
    /// Tell how long one bite takes, and at which temperature food keeps as its files say.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "bite" => Self::BITE_DURATION.as_secs_f64(),
            "mild" => Self::MILD.0.into(),
            _ => return None,
        })
    }

    /// Tell what the food is worth and how long it keeps.
    fn quote(&self, field: &str) -> Option<String> {
        let plain = self.plain();
        Some(match field {
            "satiety" => plain?.satiety?.to_string(),
            "stew" => plain?.stew?.to_string(),
            "sick" => plain?.sickness?.hours.to_string(),
            "chance" => Self::percent(plain?.sickness?.chance).to_string(),
            "fresh" => self.fresh_hours.to_string(),
            "rot" => self.rot_hours.to_string(),
            "keeps" => Self::hundredths(self.keeps).to_string(),
            _ => return None,
        })
    }
}

impl FoodDef {
    // Omitted products always use the base pack, even for third-party foods.
    const DEFAULT_PRODUCT: &str = "base:rot";
    /// Shared duration of one uninterrupted bite on the server and HUD.
    pub const BITE_DURATION: Duration = Duration::from_millis(1500);

    /// Tell a meal, whose stack names what went into it, from any other food.
    pub fn is_meal(&self) -> bool {
        matches!(self.kind, FoodKind::Meal { .. })
    }

    /// Translate everything that it turns into.
    pub(super) fn remap(
        &mut self,
        product: impl Fn(ItemId) -> Result<ItemId, ContentError>,
    ) -> Result<(), ContentError> {
        let Self {
            rots_into,
            kind,
            fresh_hours: _,
            rot_hours: _,
            keeps: _,
        } = self;
        *rots_into = product(*rots_into)?;
        let other = match kind {
            FoodKind::Plain(PlainFood {
                leaves,
                category: _,
                satiety: _,
                stew: _,
                sickness: _,
            }) => leaves,
            FoodKind::Meal { opens_into } => opens_into,
        };
        *other = other.map(product).transpose()?;
        Ok(())
    }

    /// Tell what the food itself is worth, which a meal cannot say.
    pub fn plain(&self) -> Option<PlainFood> {
        match self.kind {
            FoodKind::Plain(food) => Some(food),
            FoodKind::Meal { .. } => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FoodFile {
    category: Option<FoodCategory>,
    satiety: Option<f32>,
    stew: Option<f32>,
    #[serde(default)]
    cook_only: bool,
    sickness: Option<Sickness>,
    fresh_hours: f32,
    rot_hours: f32,
    rots_into: Option<String>,
    keeps: Option<f32>,
    opens_into: Option<String>,
    leaves: Option<String>,
}

impl FoodFile {
    /// Check the decay curve and what each kind of food may have.
    fn check(&self, file: &PackFile<'_>) -> Result<(), ContentError> {
        let meal = self.category.is_none();
        let value = |key, value: Option<f32>| {
            (
                value.is_none_or(|it| it.is_finite() && it >= 0.),
                key,
                "expected a finite nonnegative value",
            )
        };
        file.check([
            value("food.satiety", self.satiety),
            value("food.fresh_hours", Some(self.fresh_hours)),
            value("food.rot_hours", Some(self.rot_hours)),
            value("food.stew", self.stew),
            (
                !meal
                    || self.satiety.is_none()
                        && self.stew.is_none()
                        && self.sickness.is_none()
                        && !self.cook_only,
                "food.category",
                "only a meal, which gets its value from its ingredients, has none",
            ),
            (
                meal || self.cook_only == self.satiety.is_none(),
                "food.satiety",
                "expected what a bite feeds, or else food that is cook_only",
            ),
            (
                self.sickness.is_none_or(|it| {
                    (0. ..=1.).contains(&it.chance)
                        && it.hours.is_finite()
                        && it.hours > 0.
                }),
                "food.sickness",
                "expected a share and positive hours",
            ),
            (
                self.keeps.is_none_or(|it| it > 0. && it <= 1.),
                "food.keeps",
                "expected more than 0 and up to 1",
            ),
            (
                meal || self.opens_into.is_none(),
                "food.opens_into",
                "only a meal can be sealed",
            ),
            (
                self.leaves.is_none() || !meal && self.stew.is_none(),
                "food.leaves",
                "a meal has its vessel already, and a pot would keep it",
            ),
        ])
    }

    /// Link the products, which may come later in the same or in another pack.
    pub(super) fn resolve(
        &self,
        file: &PackFile<'_>,
        items: &ItemRegistry,
    ) -> Result<FoodDef, ContentError> {
        self.check(file)?;
        let link = |key: &str, name: &Option<String>| {
            let name = name.as_deref();
            name.map(|name| file.item(format!("food.{key}"), name, items))
                .transpose()
        };
        let kind = match self.category {
            Some(category) => FoodKind::Plain(
                PlainFood::builder()
                    .category(category)
                    .satiety(self.satiety)
                    .stew(self.stew)
                    .sickness(self.sickness)
                    .leaves(link("leaves", &self.leaves)?)
                    .build(),
            ),
            None => FoodKind::Meal {
                opens_into: link("opens_into", &self.opens_into)?,
            },
        };
        let product = self
            .rots_into
            .as_deref()
            .unwrap_or(FoodDef::DEFAULT_PRODUCT);
        Ok(FoodDef::builder()
            .fresh_hours(self.fresh_hours)
            .rot_hours(self.rot_hours)
            .rots_into(file.item("food.rots_into", product, items)?)
            .keeps(self.keeps.unwrap_or(1.))
            .kind(kind)
            .build())
    }
}

/// What an empty vessel becomes when it is filled from a pot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MealVessel {
    pub meal: ItemId,
    /// The most portions that fit in.
    pub portions: u8,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct VesselFile {
    pub(super) meal: String,
    pub(super) portions: u8,
}
