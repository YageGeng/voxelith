//! Stacks and bags on the disk, where codes stand for all items.
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use super::{Inventory, ItemStack, Meal, SavedInventory};
use crate::{Content, FoodDef, Hot, Load, Pot, Quality};

/// Save the qualified code because pack edits can reassign every runtime ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TypedBuilder)]
pub struct SavedStack {
    pub item: String,
    pub count: u16,
    #[builder(default)]
    pub durability: Option<u16>,
    /// Fresh-equivalent minutes are present only on food.
    #[builder(default)]
    pub spoil: Option<u32>,
    /// The codes of the ingredients of a meal.
    #[builder(default)]
    pub meal: Option<Meal<String>>,
    #[builder(default)]
    pub quality: Quality,
    #[builder(default)]
    pub hot: Option<Hot>,
    /// With codes in place of all items.
    #[builder(default)]
    pub load: Option<Load<String>>,
    #[builder(default)]
    pub mends: u8,
}

impl From<(ItemStack, &Content)> for SavedStack {
    /// Freeze the stack against the registry that issued its ID.
    fn from((stack, content): (ItemStack, &Content)) -> Self {
        let code = |item| {
            let def = content.items.def(item).expect("registered runtime item");
            def.code.clone()
        };
        // Keep age with the saved code across registry changes.
        Self::builder()
            .item(code(stack.item))
            .count(stack.count)
            .durability(stack.durability)
            .spoil(stack.spoil)
            .meal(stack.meal.map(|meal| meal.map(|item| Some(code(item)))))
            .quality(stack.quality)
            .hot(stack.hot)
            .load(stack.load.and_then(|it| it.map(|item| Some(code(item)))))
            .mends(stack.mends)
            .build()
    }
}

impl SavedStack {
    /// Refuse a stack without anything in it, and a meal that no vessel holds. A pack can
    /// change the size of a stack, so any other count is only too many for one slot.
    pub(crate) fn is_valid(&self) -> bool {
        let portions = |meal: &Meal<String>| {
            (1..=Pot::PORTIONS).contains(&meal.portions.into())
        };
        self.count > 0 && self.meal.as_ref().is_none_or(portions)
    }

    /// Discard only the missing item so removed packs cannot invalidate an entire save.
    pub fn resolve(self, content: &Content) -> Option<ItemStack> {
        if self.count == 0 {
            tracing::warn!("dropping an empty saved stack of {}", self.item);
            return None;
        }
        let Some(item) = content.items.id(&self.item) else {
            tracing::warn!("dropping unknown saved item {}", self.item);
            return None;
        };
        // Pack edits can change food or tool status and lower maximum durability.
        let def = content
            .items
            .def(item)
            .expect("saved code resolved to a registered item");
        // Nothing is left in a pan that has been washed out.
        let washed = def.panful.as_ref().filter(|_| self.durability == Some(0));
        if let Some(pan) = washed {
            return Some(
                ItemStack::builder().item(pan.leaves).count(1).build(),
            );
        }
        let is_meal = def.food.as_ref().is_some_and(FoodDef::is_meal);
        if is_meal && self.meal.is_none() {
            tracing::warn!(
                "dropping a saved {} without any ingredients",
                self.item
            );
            return None;
        }
        let meal = self.meal.filter(|_| is_meal).map(|meal| {
            meal.map(|code| {
                let item = content.items.id(&code);
                if item.is_none() {
                    tracing::warn!(
                        "a saved {} lost its unknown ingredient {code}",
                        self.item
                    );
                }
                item
            })
        });
        let load = self.load.and_then(|load| {
            Some(load)
                .filter(Load::is_valid)
                .and_then(|load| load.map(|code| content.items.id(&code)))
                .filter(|load| load.fits(item, self.count, content))
                .or_else(|| {
                    tracing::warn!(
                        "a saved {} lost metal that it cannot have",
                        self.item
                    );
                    None
                })
        });
        // Only wear and repairs together tell how much is left.
        let mends = def.patch().map_or(0, |_| self.mends);
        let most = def.lasts(self.quality);
        let most = most.map(|new| ItemStack::worn_down(new, mends));
        if most == Some(0) {
            tracing::warn!(
                "dropping a saved {} after too many repairs",
                self.item
            );
            return None;
        }
        Some(
            ItemStack::builder()
                .item(item)
                .count(self.count)
                .durability(
                    most.map(|max| self.durability.unwrap_or(max).min(max)),
                )
                .mends(mends)
                .spoil(def.food.map(|_| self.spoil.unwrap_or_default()))
                .meal(meal)
                .quality(self.quality)
                .hot(self.hot)
                .load(load)
                .build(),
        )
    }
}

impl From<(&Inventory, &Content)> for SavedInventory {
    /// Translate all storage areas before the player snapshot leaves the session.
    fn from((inventory, content): (&Inventory, &Content)) -> Self {
        inventory
            .clone()
            .map_stacks(|stack| Some(SavedStack::from((stack, content))))
    }
}

impl SavedInventory {
    /// Refuse a damaged file before any slot of it counts.
    pub fn is_valid(&self) -> bool {
        usize::from(self.selected) < self.hotbar.len()
            && self.stacks().all(SavedStack::is_valid)
    }

    /// Resolve the saved codes against the current session's content.
    pub fn resolve(self, content: &Content) -> Inventory {
        self.map_stacks(|stack| stack.resolve(content))
    }
}
