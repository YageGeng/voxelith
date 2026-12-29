//! Match a recipe for each batch and retain the exact cost of each occupied cell.
use super::{Inventory, ItemStack, Slot};
use crate::{Content, Ingredient, RecipeInput, content::RecipeGrid};

/// One batch of the recipe that fits the grid.
struct Craft {
    output: ItemStack,
    /// Goes straight into the bags, together with the output or not at all.
    byproduct: Slot,
    costs: [Option<RecipeInput>; 9],
}

impl ItemStack {
    /// Go on as another item with the contents, the age and the wear of this one.
    ///
    /// The same garment comes out mended. One without any damage needs no mending.
    fn inherited(mut self, source: &Self, content: &Content) -> Slot {
        let def = content.items.def(self.item)?;
        self.durability = match (source.durability, &def.garment) {
            (Some(left), Some(garment)) if self.item == source.item => {
                Some(garment.mended(left)?)
            },
            (left, _) => left,
        };
        self.spoil = def
            .food
            .map(|food| source.age_as(&food, content).unwrap_or_default());
        self.meal = source.meal;
        self.quality = source.quality;
        // No other way to mend something gives back what repairs on an anvil have cost it.
        self.mends = source.mends;
        let most = self.lasts(def);
        self.durability =
            self.durability.zip(most).map(|(it, most)| it.min(most));
        // Repairs can leave it with nothing to mend, and then the material would be lost.
        let helps = self.item != source.item
            || def.garment.is_none()
            || self.durability > source.durability;
        helps.then_some(self)
    }
}

impl Craft {
    /// Map each recipe ingredient to one distinct slot, including tool costs.
    fn find(cells: &[Slot; 9], content: &Content) -> Option<Self> {
        let grid = RecipeGrid::new(cells)?;
        content.recipes.all().iter().find_map(|recipe| {
            let costs = recipe.shape.costs(&content.items, &grid)?;
            let (item, count) = recipe.output;
            let used = cells.iter().zip(&costs);
            let used = used.filter_map(|(cell, cost)| {
                cost.is_some().then_some(cell.as_ref()).flatten()
            });
            // The best head decides about a tool. Whatever tool helped to make it does not.
            let heads = cells.iter().zip(&costs).filter_map(|(cell, cost)| {
                let spent = !matches!((*cost)?.item, Ingredient::Tool(..));
                Some(cell.filter(|_| spent)?.quality)
            });
            let best = heads.max().unwrap_or_default();
            let made = |item, count| {
                let made =
                    ItemStack::made_of(item, count, used.clone(), content)?;
                let def = content.items.def(item)?;
                Some(if def.tool.is_some() {
                    made.of_quality(best, content)
                } else {
                    made
                })
            };
            let mut output = made(item, count)?;
            let byproduct = match recipe.byproduct {
                Some((item, count)) => Some(made(item, count)?),
                None => None,
            };
            if let Some(carried) = recipe.carries {
                let source = Ingredient::Item(carried).into();
                let at = costs.iter().position(|it| *it == Some(source))?;
                output = output.inherited(cells.get(at)?.as_ref()?, content)?;
            }
            Some(Self {
                output,
                byproduct,
                costs,
            })
        })
    }

    /// Store one batch on the cursor or in the inventory, or leave everything as it is.
    fn store(
        &self,
        inventory: &mut Inventory,
        shift: bool,
        content: &Content,
    ) -> bool {
        // A partial batch must not leak items.
        let mut staged = inventory.clone();
        let stored = if shift {
            staged.insert(self.output, content).is_none()
        } else {
            let item = self.output.item;
            let limit = content.items.def(item).map_or(0, |def| def.max_stack);
            !staged.overloads(item, content)
                && self.output.put(&mut staged.cursor, limit)
                    == self.output.count
        };
        let stored = stored
            && self
                .byproduct
                .is_none_or(|it| staged.insert(it, content).is_none());
        if stored {
            *inventory = staged;
        }
        stored
    }
}

impl Inventory {
    /// Preview the next complete batch without changing ingredients.
    pub fn craft_output(&self, content: &Content) -> Slot {
        Some(Craft::find(&self.craft, content)?.output)
    }

    /// Tell which cells of the grid hold a tool that the next batch only wears down.
    pub fn craft_tools(&self, content: &Content) -> [bool; 9] {
        let costs = Craft::find(&self.craft, content).map(|it| it.costs);
        let tool =
            |cost: RecipeInput| matches!(cost.item, Ingredient::Tool(..));
        costs.map_or([false; 9], |it| it.map(|cost| cost.is_some_and(tool)))
    }

    /// Commit only whole batches and stop when the grid makes something else.
    pub(super) fn craft_batches(&mut self, content: &Content, shift: bool) {
        let Some(mut craft) = Craft::find(&self.craft, content) else {
            return;
        };
        while craft.store(self, shift, content) {
            let mut exhausted = false;
            for (slot, cost) in self.craft.iter_mut().zip(craft.costs) {
                let Some(cost) = cost else { continue };
                if matches!(cost.item, Ingredient::Tool(..)) {
                    slot.take_if(ItemStack::damage);
                } else {
                    ItemStack::take(slot, cost.count);
                }
                // Finish charging this batch even if an earlier tool broke.
                exhausted |= slot
                    .is_none_or(|stack| !cost.accepts(stack, &content.items));
            }
            if !shift {
                break;
            }
            if exhausted {
                // Loose inputs may still pair up in another way.
                match Craft::find(&self.craft, content) {
                    // Another stack of the same food may be of another age.
                    Some(next) if next.output.item == craft.output.item => {
                        craft = next;
                    },
                    _ => break,
                }
            }
        }
    }
}
