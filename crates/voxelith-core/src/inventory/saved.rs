//! Stacks and bags on the disk, where codes stand for all items.

use super::{Inventory, ItemStack, Meal, SavedInventory};
use crate::{Content, FoodDef, Load, Pot, Quality};

/// Save the qualified code because pack edits can reassign every runtime ID.
pub type SavedStack = ItemStack<String>;

impl From<(ItemStack, &Content)> for SavedStack {
    /// Freeze the stack against the registry that issued its ID.
    fn from((stack, content): (ItemStack, &Content)) -> Self {
        // Keep age with the saved code across registry changes.
        stack
            .map(|item| {
                let def = content.items.def(item);
                Some(def.expect("registered runtime item").code.clone())
            })
            .expect("every runtime item has a code")
    }
}

impl SavedStack {
    /// Refuse a stack without anything in it, a meal that no vessel holds and steel that no
    /// water can have made. A pack can change the size of a stack, so any other count is only
    /// too many for one slot.
    pub(crate) fn is_valid(&self) -> bool {
        let portions = |meal: &Meal<String>| {
            (1..=Pot::PORTIONS).contains(&meal.portions.into())
        };
        let tempered = match self.quality {
            Quality::Fine(temper) => temper.is_valid(),
            Quality::Plain | Quality::Forged => true,
        };
        self.count > 0 && tempered && self.meal.as_ref().is_none_or(portions)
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
        let quality = content.bearable(item, self.quality);
        // Only wear and repairs together tell how much is left.
        let mends = def.patch().map_or(0, |_| self.mends);
        let most = def.lasts(quality);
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
                .quality(quality)
                .hot(self.hot)
                .load(load)
                .tint(self.tint.filter(|_| def.dyeable))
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
