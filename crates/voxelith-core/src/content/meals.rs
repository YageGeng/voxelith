//! Read what a pot makes of its ingredients, which count only by their groups.
use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{
    Content, ContentError, FoodCategory, FoodDef, ItemRegistry,
    pack::PackLoader,
};
use crate::{ItemId, ItemStack, Meal, Pot};

/// The groups for the slots of a pot, and the meal that they make.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MealFile {
    base: [FoodCategory; 2],
    extras: Vec<FoodCategory>,
    output: String,
}

/// One kind of meal.
#[derive(Debug, Clone, TypedBuilder)]
pub struct MealRecipe {
    /// What the first two slots hold, in either order.
    pub base: [FoodCategory; 2],
    /// What may go into the last two slots, which can also stay empty.
    pub extras: Vec<FoodCategory>,
    pub output: ItemId,
    /// The output without its ingredients, which tells the bowl and how long it keeps.
    food: FoodDef,
}

/// Every meal in pack and file order. No two of them share a base.
#[derive(Debug, Clone, Default)]
pub struct MealBook(Vec<MealRecipe>);

/// Why the ingredients in a pot do not cook.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MixError {
    Empty,
    /// Something in there is no ingredient, or not any more.
    Spoilt,
    /// One of the first two slots is empty.
    NoBase,
    /// The slots hold different amounts.
    Uneven,
    /// No meal begins with these two groups.
    Unknown,
    /// The meal does not go with one of the extras.
    Extra,
}

impl MealRecipe {
    /// Check the groups of the first two slots without regard to their order.
    fn begins_with(&self, [a, b]: [FoodCategory; 2]) -> bool {
        self.base == [a, b] || self.base == [b, a]
    }
}

impl MealBook {
    /// Read the meals of all packs after their items have IDs.
    pub(super) fn load(
        packs: &[PackLoader],
        items: &ItemRegistry,
    ) -> Result<Self, ContentError> {
        let mut book = Self::default();
        for pack in packs {
            for file in pack.json_files("meals")? {
                let raw: MealFile = file.read()?;
                let output = file.item("output", &raw.output, items)?;
                let food = items.def(output).and_then(|def| def.food);
                let Some(food) = food.filter(FoodDef::is_meal) else {
                    return Err(file.invalid(
                        "output",
                        "expected food without a category",
                    ));
                };
                if book.0.iter().any(|other| other.begins_with(raw.base)) {
                    return Err(
                        file.invalid("base", "another meal has the same base")
                    );
                }
                book.0.push(
                    MealRecipe::builder()
                        .base(raw.base)
                        .extras(raw.extras)
                        .output(output)
                        .food(food)
                        .build(),
                );
            }
        }
        Ok(book)
    }

    /// Leave out local meals that the server does not know, or whose bowl it lacks.
    pub(super) fn remapped(
        &self,
        item: impl Fn(ItemId) -> Option<ItemId>,
    ) -> Self {
        let meals = self.0.iter().filter_map(|meal| {
            Some(MealRecipe {
                output: item(meal.output)?,
                food: FoodDef {
                    rots_into: item(meal.food.rots_into)?,
                    ..meal.food
                },
                ..meal.clone()
            })
        });
        Self(meals.collect())
    }

    /// List every meal.
    pub fn all(&self) -> &[MealRecipe] {
        &self.0
    }

    /// Find the kind of a meal by its ingredients, whichever vessel holds it.
    pub fn kind(
        &self,
        meal: &Meal,
        items: &ItemRegistry,
    ) -> Option<&MealRecipe> {
        let [first, second, ..] = meal.items;
        let group = |item: Option<ItemId>| items.def(item?)?.food?.category;
        let base = [group(first)?, group(second)?];
        self.0.iter().find(|meal| meal.begins_with(base))
    }

    /// Work out what the slots of a pot make, one portion for each piece in a slot.
    ///
    /// The meal is as fresh as the worst of its ingredients.
    pub fn mix(
        &self,
        slots: &[Option<ItemStack>; Pot::SLOTS],
        content: &Content,
    ) -> Result<ItemStack, MixError> {
        let portions = slots.iter().flatten().next().ok_or(MixError::Empty)?;
        let portions = portions.count;
        let mut groups = [None; Pot::SLOTS];
        for (stack, group) in slots.iter().zip(&mut groups) {
            let Some(stack) = stack else { continue };
            let food = content.items.def(stack.item).and_then(|def| def.food);
            let food = food.filter(|food| food.stew.is_some());
            *group = food.and_then(|food| food.category);
            if group.is_none() {
                return Err(MixError::Spoilt);
            }
        }
        let [Some(first), Some(second), extras @ ..] = groups else {
            return Err(MixError::NoBase);
        };
        if slots.iter().flatten().any(|stack| stack.count != portions) {
            return Err(MixError::Uneven);
        }
        let recipe = self.0.iter();
        let recipe = recipe
            .clone()
            .find(|meal| meal.begins_with([first, second]))
            .ok_or(MixError::Unknown)?;
        let mut extras = extras.iter().flatten();
        if !extras.all(|group| recipe.extras.contains(group)) {
            return Err(MixError::Extra);
        }
        let spoil = slots.iter().flatten().filter_map(|stack| {
            let food = content.items.def(stack.item)?.food?;
            Some(recipe.food.as_stale_as(&food, stack.spoil?))
        });
        Ok(ItemStack::builder()
            .item(recipe.output)
            .count(portions)
            .spoil(Some(spoil.max().unwrap_or_default()))
            .meal(Some(Meal::from(slots)))
            .build())
    }
}
