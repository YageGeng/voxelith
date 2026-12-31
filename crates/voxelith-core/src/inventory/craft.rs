//! Match a recipe for each batch and retain the exact cost of each occupied cell.
use super::{Inventory, InventoryData, ItemStack, Slot, area::Area};
use crate::{Bar, Content, Ingredient, Load, RecipeInput, content::RecipeGrid};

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
        self.tint = source.tint.filter(|_| def.dyeable);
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
        content.recipes.suited(cells).find_map(|recipe| {
            let costs = recipe.shape.costs(&content.items, &grid)?;
            let (item, count) = recipe.output;
            // A recipe gives back what one ingot has. Whoever has joined more of them loses
            // less by finishing the piece.
            let spent = cells.iter().zip(&costs).filter(|(_, it)| it.is_some());
            let mut loads = spent.filter_map(|(cell, _)| cell.as_ref()?.load);
            if loads.any(|load| match load {
                Load::Billet(it) => it.voxels() / Bar::INGOT > 1,
                Load::Melt(_) => false,
            }) {
                return None;
            }
            let used = cells.iter().zip(&costs);
            let used = used.filter_map(|(cell, cost)| {
                cost.is_some().then_some(cell.as_ref()).flatten()
            });
            // The best head decides about a tool. Whatever tool helped to make it does not.
            let heads = cells.iter().zip(&costs).filter_map(|(cell, cost)| {
                let spent = !matches!((*cost)?.item, Ingredient::Tool(..));
                Some(cell.filter(|_| spent)?.quality)
            });
            let best = heads.max().unwrap_or_default().handled();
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
            if recipe.coats.is_some() || recipe.dyes {
                let piece = Ingredient::Item(item).into();
                let at = costs.iter().position(|it| *it == Some(piece))?;
                let bare = cells.get(at)?.as_ref()?;
                output = ItemStack { count, ..*bare };
                if recipe.dyes {
                    let mut dyes = used
                        .clone()
                        .filter_map(|it| content.items.def(it.item)?.dye);
                    // The same color again would only waste the dye.
                    let dye = dyes.next().filter(|it| bare.tint != Some(*it));
                    output.tint = Some(dye?);
                } else {
                    output.quality = bare.quality.coated()?;
                }
            }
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
        // A partial batch must not leak items, so every cell that it touches can come back.
        let mut journal = Journal::default();
        let stored = if shift {
            let rest = inventory.stow(self.output, content, Some(&mut journal));
            rest.is_none()
        } else {
            let item = self.output.item;
            let limit = content.items.def(item).map_or(0, |def| def.max_stack);
            let loaded = inventory.overloads(item, content);
            journal.note((Area::Cursor, 0), inventory.cursor);
            !loaded
                && self.output.put(&mut inventory.cursor, limit)
                    == self.output.count
        };
        let stored = stored
            && self.byproduct.is_none_or(|it| {
                inventory.stow(it, content, Some(&mut journal)).is_none()
            });
        if !stored {
            journal.undo(inventory);
        }
        stored
    }
}

/// What the cells of an inventory held before a batch went into them. There are only a few,
/// while a copy of all of them would move thousands of bytes for each batch.
#[derive(Default)]
pub(super) struct Journal(Vec<((Area, usize), Slot)>);

impl Journal {
    /// Remember a cell that is about to change.
    pub(super) fn note(&mut self, cell: (Area, usize), before: Slot) {
        self.0.push((cell, before));
    }

    /// Put everything back, the last change first.
    fn undo(self, inventory: &mut Inventory) {
        for ((area, index), before) in self.0.into_iter().rev() {
            let cells = InventoryData::areas_mut(inventory, &mut []);
            let mut cells = cells.into_iter().filter(|(it, _)| *it == area);
            let cell = cells.next().and_then(|(_, it)| it.get_mut(index));
            *cell.expect("a noted cell") = before;
        }
    }
}

impl Inventory {
    /// Preview the next complete batch without changing ingredients.
    pub fn craft_output(&self, content: &Content) -> Slot {
        Some(Craft::find(&self.craft, content)?.output)
    }

    /// Commit only whole batches and stop when the grid makes something else. Returns which
    /// cells hold a tool that the first batch only wears down.
    pub(super) fn craft_batches(
        &mut self,
        content: &Content,
        shift: bool,
    ) -> [bool; 9] {
        let Some(mut craft) = Craft::find(&self.craft, content) else {
            return [false; 9];
        };
        let tools = craft.costs.map(|cost| {
            cost.is_some_and(|it| matches!(it.item, Ingredient::Tool(..)))
        });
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
        tools
    }
}
