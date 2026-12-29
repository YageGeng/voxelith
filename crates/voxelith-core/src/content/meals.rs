//! Read what a pot makes of its ingredients, which count only by their groups.
use std::path::PathBuf;

use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{
    Content, ContentError, FoodCategory, FoodDef, Ingredient, ItemDef,
    ItemRegistry,
    def::Remap,
    pack::{Known, PackBook, PackFile},
    recipes::{InputFile, RecipeLoader},
};
use crate::{ItemId, ItemStack, Meal, Pot, RecipeInput};

/// The groups for the slots of a pot, and the meal that they make.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MealFile {
    base: [FoodCategory; 2],
    extras: Vec<FoodCategory>,
    /// Items or groups, written like the ingredients of a recipe.
    #[serde(default)]
    seasonings: Vec<InputFile>,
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
    pub seasonings: Vec<Ingredient>,
    /// The seasoning that tells this meal from another one with the same base.
    #[builder(default)]
    pub requires: Option<ItemId>,
    pub output: ItemId,
    /// What it is in the vessel that holds several portions, if it keeps longer there.
    #[builder(default)]
    pub preserve: Option<ItemId>,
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

    /// Translate the meal and its seasonings. Without the one that makes it, it would be
    /// another meal.
    fn remapped(&self, ids: &Remap<'_>) -> Option<Self> {
        let mut meal = self.clone();
        let Self {
            seasonings,
            requires,
            output,
            preserve,
            // Groups of food are the same everywhere.
            base: _,
            extras: _,
        } = &mut meal;
        seasonings
            .retain_mut(|it| it.remapped(ids).map(|new| *it = new).is_some());
        for item in requires.iter_mut().chain([output]) {
            *item = (ids.item)(*item)?;
        }
        *preserve = preserve.and_then(ids.item);
        Some(meal)
    }

    /// Tell whether the last two slots take this without a group of its own.
    pub fn takes(&self, id: ItemId, def: &ItemDef) -> bool {
        self.seasonings.iter().any(|it| it.matches(id, def))
    }

    /// Name what this meal is in a vessel that gets it back in the end. Another vessel
    /// holds it like any other meal.
    pub fn preserved_in(
        &self,
        vessel: ItemId,
        items: &ItemRegistry,
    ) -> Option<ItemId> {
        let food = |item| items.def(item)?.food;
        self.preserve
            .filter(|&it| food(it).is_some_and(|it| it.rots_into == vessel))
    }

    /// Tell whether all of these may go into the last two slots. The seasoning that makes
    /// the meal goes in once.
    fn accepts(&self, extras: &[Option<ItemId>], items: &ItemRegistry) -> bool {
        let mut needed = self.requires;
        extras.iter().flatten().all(|extra| {
            items.food_group(*extra).map_or_else(
                || {
                    let known = items.def(*extra);
                    known.is_some_and(|def| self.takes(*extra, def))
                        || needed.take_if(|it| it == extra).is_some()
                },
                |group| self.extras.contains(&group),
            )
        })
    }
}

impl PackBook for MealBook {
    const DIRECTORY: &'static str = "meals";

    /// Add one meal, before all that go without a seasoning if it requires one.
    fn read(
        &mut self,
        file: &PackFile<'_>,
        known: Known<'_>,
    ) -> Result<(), ContentError> {
        let items = known.items;
        let raw: MealFile = file.read()?;
        let meal = |key: &str, name: &String| {
            let item = file.item(key, name, items)?;
            let food = items.def(item).and_then(|def| def.food);
            let meal = food.as_ref().is_some_and(FoodDef::is_meal);
            file.check([(meal, key, "expected food without a category")])?;
            Ok::<_, ContentError>(item)
        };
        // Whatever has a group of its own belongs to the extras.
        let flavors = |key: &str, taken: Ingredient| {
            let mut all =
                items.iter().filter(|&(id, it)| taken.matches(id, it));
            let pure = all.all(|(_, it)| it.seasoning.is_some());
            file.check([(pure, key, "expected nothing but seasonings")])
        };
        let output = meal("output", &raw.output)?;
        let requires = raw.requires.as_ref();
        let requires = requires.map(|name| {
            let item = file.item("requires", name, items)?;
            flavors("requires", Ingredient::Item(item))?;
            Ok::<_, ContentError>(item)
        });
        let requires = requires.transpose()?;
        if self.0.iter().any(|other| {
            other.begins_with(raw.base) && other.requires == requires
        }) {
            return Err(file.invalid("base", "another meal has the same base"));
        }
        let preserve = raw.preserve.as_ref();
        let preserve = preserve.map(|it| meal("preserve", it)).transpose()?;
        // Whoever ladles it out has to get the same vessel back.
        let food = preserve.and_then(|it| items.def(it)?.food);
        let vessel = food.and_then(|food| items.def(food.rots_into));
        file.check([(
            vessel.is_none_or(|vessel| vessel.holds.is_some()),
            "preserve",
            "expected a meal that rots into a vessel for several portions",
        )])?;
        let recipes = RecipeLoader { file, items };
        let mut seasonings = Vec::with_capacity(raw.seasonings.len());
        for (index, input) in raw.seasonings.into_iter().enumerate() {
            let key = format!("seasonings[{index}]");
            let RecipeInput { item, count } = recipes.input(input, &key)?;
            let one = count == 1 && !matches!(item, Ingredient::Tool(..));
            file.check([(one, &*key, "expected an item or a tag alone")])?;
            flavors(&key, item)?;
            seasonings.push(item);
        }
        let recipe = MealRecipe::builder()
            .base(raw.base)
            .extras(raw.extras)
            .seasonings(seasonings)
            .requires(requires)
            .output(output)
            .preserve(preserve)
            .build();
        let first = self.0.partition_point(|it| it.requires.is_some());
        let place = if requires.is_some() {
            first
        } else {
            self.0.len()
        };
        self.0.insert(place, recipe);
        Ok(())
    }

    /// Leave out the meals that the server does not know.
    fn remapped(&self, ids: &Remap<'_>) -> Self {
        Self(self.0.iter().filter_map(|it| it.remapped(ids)).collect())
    }
}

impl MealBook {
    /// Refuse a seasoning that no meal takes. A pot with it in there would never get done.
    pub(super) fn check_seasonings(
        &self,
        items: &ItemRegistry,
    ) -> Result<(), ContentError> {
        let useless = |&(id, def): &(ItemId, &ItemDef)| {
            let mut meals = self.0.iter();
            def.seasoning.is_some()
                && !meals.any(|it| it.requires == Some(id) || it.takes(id, def))
        };
        let Some((_, def)) = items.iter().find(useless) else {
            return Ok(());
        };
        let (pack, name) = def.code.split_once(':').unwrap_or_default();
        let reason = "no meal takes this seasoning";
        tracing::error!("{}: {reason}", def.code);
        Err(ContentError::Invalid {
            file: PathBuf::from(format!("{pack}/items/{name}.json")),
            path: "seasoning".into(),
            reason: reason.into(),
        })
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
        let group = |item: Option<ItemId>| items.food_group(item?);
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
        let product = content.items.def(first.item)?.heat.boils_into?;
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
            let food = def.and_then(|def| def.food?.plain());
            let food = food.filter(|food| food.stew.is_some());
            *group = food.map(|food| food.category);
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
        let sources = slots.iter().flatten();
        let made =
            ItemStack::made_of(recipe.output, portions, sources, content);
        let mut made = made.ok_or(MixError::Unknown)?;
        made.meal = Some(meal);
        Ok(made)
    }
}
