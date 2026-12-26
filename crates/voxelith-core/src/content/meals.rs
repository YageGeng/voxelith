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
    #[serde(default)]
    seasonings: Vec<String>,
    requires: Option<String>,
    output: String,
    preserve: Option<String>,
}

/// One kind of meal.
#[derive(Debug, Clone, TypedBuilder)]
pub struct MealRecipe {
    /// What the first two slots hold, in either order.
    pub base: [FoodCategory; 2],
    /// What may go into the last two slots, which can also stay empty.
    pub extras: Vec<FoodCategory>,
    /// What else may go there, without a group of its own.
    pub seasonings: Vec<ItemId>,
    /// The seasoning that tells this meal from another one with the same base.
    #[builder(default)]
    pub requires: Option<ItemId>,
    pub output: ItemId,
    /// What it is in the vessel that holds several portions, if it keeps longer there.
    #[builder(default)]
    pub preserve: Option<ItemId>,
    /// The output without its ingredients, which tells the bowl and how long it keeps.
    food: FoodDef,
}

/// Every meal in pack and file order, first those that require a seasoning. No two of
/// them share both the base and that seasoning. If a pot suits several, the first one wins.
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

    /// Tell whether all of these may go into the last two slots. The seasoning that makes
    /// the meal goes in once.
    fn accepts(&self, extras: &[Option<ItemId>], items: &ItemRegistry) -> bool {
        let mut needed = self.requires;
        extras.iter().flatten().all(|extra| {
            let food = items.def(*extra).and_then(|def| def.food);
            food.and_then(|food| food.category).map_or_else(
                || {
                    self.seasonings.contains(extra)
                        || needed.take_if(|it| it == extra).is_some()
                },
                |group| self.extras.contains(&group),
            )
        })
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
                let seasoning = |key: String, name: &String| {
                    let item = file.item(key.as_str(), name, items)?;
                    let known = items.def(item).and_then(|it| it.seasoning);
                    known.map(|_| item).ok_or_else(|| {
                        file.invalid(key, "expected a seasoning")
                    })
                };
                let requires = raw.requires.as_ref();
                let requires = requires
                    .map(|name| seasoning("requires".into(), name))
                    .transpose()?;
                if book.0.iter().any(|other| {
                    other.begins_with(raw.base) && other.requires == requires
                }) {
                    return Err(
                        file.invalid("base", "another meal has the same base")
                    );
                }
                let preserve = raw.preserve.as_ref().map(|name| {
                    let item = file.item("preserve", name, items)?;
                    let food = items.def(item).and_then(|it| it.food);
                    food.filter(FoodDef::is_meal).map(|_| item).ok_or_else(
                        || file.invalid("preserve", "expected a meal"),
                    )
                });
                let seasonings = raw.seasonings.iter().enumerate();
                let seasonings = seasonings
                    .map(|(i, name)| {
                        seasoning(format!("seasonings[{i}]"), name)
                    })
                    .collect::<Result<_, _>>()?;
                book.0.push(
                    MealRecipe::builder()
                        .base(raw.base)
                        .extras(raw.extras)
                        .seasonings(seasonings)
                        .requires(requires)
                        .output(output)
                        .preserve(preserve.transpose()?)
                        .food(food)
                        .build(),
                );
            }
        }
        book.0.sort_by_key(|meal| meal.requires.is_none());
        Ok(book)
    }

    /// Leave out local meals that the server does not know, or whose bowl it lacks.
    pub(super) fn remapped(
        &self,
        item: impl Fn(ItemId) -> Option<ItemId>,
    ) -> Self {
        let meals = self.0.iter().filter_map(|meal| {
            let requires = match meal.requires {
                Some(seasoning) => Some(item(seasoning)?),
                None => None,
            };
            let seasonings = meal.seasonings.iter();
            let mut food = meal.food;
            food.rots_into = item(food.rots_into)?;
            let recipe = MealRecipe::builder()
                .base(meal.base)
                .extras(meal.extras.clone())
                .seasonings(seasonings.filter_map(|&it| item(it)).collect())
                .requires(requires)
                .output(item(meal.output)?)
                .preserve(meal.preserve.and_then(&item))
                .food(food);
            Some(recipe.build())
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
        let [first, second, extras @ ..] = meal.items;
        let group = |item: Option<ItemId>| items.def(item?)?.food?.category;
        self.find([group(first)?, group(second)?], &extras, items)
            .ok()
    }

    /// Find the meal with this base that takes all extras, first by a seasoning that it
    /// requires.
    fn find(
        &self,
        base: [FoodCategory; 2],
        extras: &[Option<ItemId>],
        items: &ItemRegistry,
    ) -> Result<&MealRecipe, MixError> {
        let mut meals = self
            .0
            .iter()
            .filter(|meal| {
                meal.begins_with(base)
                    && meal.requires.is_none_or(|it| extras.contains(&Some(it)))
            })
            .peekable();
        meals.peek().ok_or(MixError::Unknown)?;
        meals
            .find(|meal| meal.accepts(extras, items))
            .ok_or(MixError::Extra)
    }

    /// Work out what is left when the only kind of food in a pot boils down, which is no
    /// meal: one piece for each one in there.
    fn boiled(
        slots: &[Option<ItemStack>; Pot::SLOTS],
        content: &Content,
    ) -> Option<ItemStack> {
        let mut stacks = slots.iter().flatten();
        let first = stacks.next()?;
        let product = content.items.def(first.item)?.boils_into?;
        let pure = stacks
            .clone()
            .all(|it| (it.item, it.count) == (first.item, first.count));
        let count = first.count * (1 + stacks.count() as u16);
        let sources = slots.iter().flatten();
        pure.then(|| ItemStack::made_of(product, count, sources, content))?
    }

    /// Work out what the slots of a pot make, one portion for each piece in a slot.
    ///
    /// The meal is as fresh as the worst of its ingredients. A pot with nothing but sugar
    /// beets makes sugar, which is a plain stack without portions.
    pub fn mix(
        &self,
        slots: &[Option<ItemStack>; Pot::SLOTS],
        content: &Content,
    ) -> Result<ItemStack, MixError> {
        let portions = slots.iter().flatten().next().ok_or(MixError::Empty)?;
        let portions = portions.count;
        if let Some(product) = Self::boiled(slots, content) {
            return Ok(product);
        }
        let mut groups = [None; Pot::SLOTS];
        for (index, (stack, group)) in slots.iter().zip(&mut groups).enumerate()
        {
            let Some(stack) = stack else { continue };
            let def = content.items.def(stack.item);
            if def.is_some_and(|def| def.seasoning.is_some()) {
                // It does not make a meal on its own.
                if index < Pot::BASE {
                    return Err(MixError::NoBase);
                }
                continue;
            }
            let food = def.and_then(|def| def.food);
            let food = food.filter(|food| food.stew.is_some());
            *group = food.and_then(|food| food.category);
            if group.is_none() {
                return Err(MixError::Spoilt);
            }
        }
        let [Some(first), Some(second), ..] = groups else {
            return Err(MixError::NoBase);
        };
        if slots.iter().flatten().any(|stack| stack.count != portions) {
            return Err(MixError::Uneven);
        }
        let meal = Meal::from(slots);
        let extras = &meal.items[Pot::BASE..];
        let recipe = self.find([first, second], extras, &content.items)?;
        let spoil = slots.iter().flatten().filter_map(|stack| {
            let food = content.items.def(stack.item)?.food?;
            Some(recipe.food.as_stale_as(&food, stack.spoil?))
        });
        Ok(ItemStack::builder()
            .item(recipe.output)
            .count(portions)
            .spoil(Some(spoil.max().unwrap_or_default()))
            .meal(Some(meal))
            .build())
    }
}
