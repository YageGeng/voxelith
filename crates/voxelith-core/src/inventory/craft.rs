//! Match once per action and retain the exact cost of each occupied cell.
use super::{Inventory, ItemStack, Slot};
use crate::{Content, Ingredient, content::RecipeGrid};

/// One batch of the recipe that fits the grid.
struct Craft {
    output: ItemStack,
    costs: [Option<Ingredient>; 9],
}

impl Craft {
    /// Map each recipe ingredient to one distinct slot, including tool costs.
    fn find(grid: &[Slot; 9], content: &Content) -> Option<Self> {
        let grid = RecipeGrid::new(grid)?;
        content.recipes.all().iter().find_map(|recipe| {
            let costs = recipe.shape.costs(&content.items, &grid)?;
            let (item, count) = recipe.output;
            Some(Self {
                output: ItemStack::fresh(item, count, content)?,
                costs,
            })
        })
    }

    /// Stage exactly the destination groups so a partial batch cannot leak items.
    fn store<const A: usize, const B: usize>(
        &self,
        first: &mut [Slot; A],
        second: &mut [Slot; B],
        content: &Content,
    ) -> bool {
        let (mut a, mut b) = (*first, *second);
        if self.output.store([&mut a, &mut b], content).is_some() {
            return false;
        }
        (*first, *second) = (a, b);
        true
    }
}

impl Inventory {
    /// Preview the next complete batch without changing ingredients.
    pub fn craft_output(&self, content: &Content) -> Slot {
        Some(Craft::find(&self.craft, content)?.output)
    }

    /// Commit only whole batches and stop when any original input is exhausted.
    pub(super) fn craft_batches(&mut self, content: &Content, shift: bool) {
        let Some(craft) = Craft::find(&self.craft, content) else {
            return;
        };
        loop {
            // A normal click stages a single cursor slot and no storage slots.
            let stored = if shift {
                craft.store(&mut self.hotbar, &mut self.backpack, content)
            } else {
                let cursor = std::array::from_mut(&mut self.cursor);
                craft.store(cursor, &mut [], content)
            };
            if !stored {
                break;
            }
            let mut exhausted = false;
            for (slot, cost) in self.craft.iter_mut().zip(craft.costs) {
                match cost {
                    Some(Ingredient::Tool(_)) => {
                        slot.take_if(ItemStack::damage);
                    },
                    // A tag still consumes one item per occupied cell.
                    Some(Ingredient::Item(_) | Ingredient::Tag(_)) => {
                        ItemStack::take(slot, 1);
                    },
                    None => continue,
                }
                // Finish charging this batch even if an earlier tool broke.
                exhausted |= slot.is_none();
            }
            if !shift || exhausted {
                break;
            }
        }
    }
}
