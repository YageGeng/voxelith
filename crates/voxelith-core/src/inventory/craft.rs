//! Match once per action and retain the exact cost of each occupied cell.
use super::{Inventory, ItemContext, ItemStack, Slot};
use crate::{Ingredient, content::RecipeGrid};

struct Craft {
    output: ItemStack,
    costs: [Option<Ingredient>; 9],
}

impl ItemContext<'_> {
    /// Stage exactly the destination groups so a partial batch cannot leak items.
    fn store_batch<const A: usize, const B: usize>(
        &self,
        output: ItemStack,
        first: &mut [Slot; A],
        second: &mut [Slot; B],
    ) -> bool {
        let (mut a, mut b) = (*first, *second);
        if self.store(output, [&mut a, &mut b]).is_some() {
            return false;
        }
        (*first, *second) = (a, b);
        true
    }

    /// Map each recipe ingredient to one distinct slot, including tool costs.
    fn match_grid(&self, grid: &[Slot; 9]) -> Option<Craft> {
        let grid = RecipeGrid::new(grid)?;
        self.content.recipes.all().iter().find_map(|recipe| {
            let costs = recipe.shape.costs(&self.content.items, &grid)?;
            let (item, count) = recipe.output;
            Some(Craft {
                output: ItemStack::fresh(item, count, self.content)?,
                costs,
            })
        })
    }
}

impl Inventory {
    /// Preview the next complete batch without changing ingredients.
    pub fn craft_output(&self, ctx: &ItemContext<'_>) -> Slot {
        Some(ctx.match_grid(&self.craft)?.output)
    }

    /// Commit only whole batches and stop when any original input is exhausted.
    pub(super) fn craft_batches(
        &mut self,
        ctx: &ItemContext<'_>,
        shift: bool,
    ) -> bool {
        let Some(Craft { output, costs }) = ctx.match_grid(&self.craft) else {
            return false;
        };
        let mut changed = false;
        loop {
            // A normal click stages a single cursor slot and no storage slots.
            let stored = if shift {
                ctx.store_batch(output, &mut self.hotbar, &mut self.backpack)
            } else {
                ctx.store_batch(
                    output,
                    std::array::from_mut(&mut self.cursor),
                    &mut [],
                )
            };
            if !stored {
                break;
            }
            changed = true;
            let mut exhausted = false;
            for (slot, cost) in self.craft.iter_mut().zip(costs) {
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
        changed
    }
}
