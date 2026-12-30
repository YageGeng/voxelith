//! Slot rules of the inventory and chest screens, shared by prediction and validation.
use typed_builder::TypedBuilder;

use super::{
    ClickButton, HeldSlot, Inventory, InventoryAction, ItemStack, Slot,
    SlotRef,
    area::{Area, Cells},
    craft::Journal,
};
use crate::{Container, Content, GameMode, GarmentSlot, ItemId, Pot};

/// The containers behind one open screen. A chest stays `None` in the plain inventory.
///
/// The chest lends only the slots that its block offers. A pot on a fire pit lends the
/// same area, and none of it once the meal is ready.
#[derive(TypedBuilder)]
pub struct ContainerMenu<'a> {
    pub inventory: &'a mut Inventory,
    #[builder(default)]
    pub chest: Option<&'a mut [Slot]>,
    /// The open container is a pot, which only takes a few pieces of an ingredient.
    #[builder(default)]
    pub pot: bool,
    /// What the open container is, which can keep some items out of some slots.
    #[builder(default)]
    pub container: Option<Container>,
    pub content: &'a Content,
    /// The cells of the crafting grid whose tools the last action has worn down, while
    /// everything else in there went into the product.
    #[builder(default, setter(skip))]
    pub tools: [bool; 9],
}

/// What may go into the cells of a screen, whatever lies in them already.
#[derive(Clone, Copy)]
struct CellRules<'a> {
    container: Option<Container>,
    pot: bool,
    content: &'a Content,
}

impl CellRules<'_> {
    /// Tell how many of an item one cell holds, which is none where it may not go at all.
    ///
    /// Baskets stay out of every cell but their own, and everything else out of that one.
    /// A cell for clothes only takes those for its part of the body.
    fn room(
        &self,
        area: Area,
        index: usize,
        item: ItemId,
    ) -> Result<u16, &'static str> {
        let def = self.content.items.def(item).ok_or("unknown item")?;
        let limit = def.max_stack;
        let basket = self.content.carrier(item).is_some();
        let fits = match area {
            Area::Basket => basket,
            Area::Garment => def.garment.as_ref().is_some_and(|garment| {
                GarmentSlot::ALL.get(index) == Some(&garment.slot)
            }),
            Area::Chest if self.pot => {
                let stews =
                    def.food.and_then(|food| food.plain()?.stew).is_some()
                        || def.heat.boils_into.is_some();
                // Oil and sugar make no meal on their own.
                let flavors = def.seasoning.is_some() && index >= Pot::BASE;
                return Ok(if (stews || flavors) && !basket {
                    limit.min(Pot::PORTIONS)
                } else {
                    0
                });
            },
            Area::Chest => {
                let open = self.container;
                !basket && open.is_none_or(|it| it.takes(index, def))
            },
            _ => !basket,
        };
        Ok(if fits { limit } else { 0 })
    }
}

impl<'c> ContainerMenu<'c> {
    /// Apply one validated request and return any stacks that must enter the world.
    pub fn apply(
        &mut self,
        action: &InventoryAction,
        mode: GameMode,
    ) -> Result<Vec<ItemStack>, &'static str> {
        let amount = |all| if all { u16::MAX } else { 1 };
        match *action {
            InventoryAction::Click {
                slot,
                button,
                shift,
            } => self.click(slot, button, shift)?,
            InventoryAction::Select(index) => {
                if usize::from(index) >= self.inventory.hotbar.len() {
                    return Err("invalid hotbar selection");
                }
                self.inventory.selected = index;
            },
            InventoryAction::CreativePick(item) => {
                if mode != GameMode::Creative {
                    return Err("creative mode required");
                }
                if self.inventory.overloads(item, self.content) {
                    return Err("one basket too many");
                }
                let def = self.content.items.def(item);
                if def.is_some_and(|it| it.food.is_some_and(|it| it.is_meal()))
                {
                    return Err("a meal needs a pot");
                }
                if self.content.items.is_liquid(item) {
                    return Err("only vessels hold a liquid");
                }
                self.inventory.cursor =
                    ItemStack::fresh(item, self.limit(item)?, self.content);
            },
            InventoryAction::Spread(ref slots) => self.spread(slots)?,
            InventoryAction::Collect => self.collect()?,
            InventoryAction::QuickMoveAll { slot, item } => {
                // The first click may have emptied the cell, but it has to exist.
                self.cell(slot)?;
                let (area, _) = slot.place();
                let count = self.area(area).len() as u8;
                let name = area.rule().slot;
                for slot in (0..count).filter_map(|i| Some(name?(i))) {
                    if self.cell(slot)?.is_some_and(|s| s.item == item) {
                        self.quick_move(slot)?;
                    }
                }
            },
            InventoryAction::Gather(slot) => self.gather(slot)?,
            InventoryAction::Drip(slot) => self.drip(slot)?,
            InventoryAction::Scroll { slot, steps } => {
                let count = u16::from(steps.unsigned_abs());
                if slot == SlotRef::CraftOutput {
                    // The wheel never crafts.
                } else if steps > 0 {
                    self.push(slot, count)?;
                } else {
                    self.pull(slot, count)?;
                }
            },
            InventoryAction::Swap { slot, with } => self.swap(slot, with)?,
            InventoryAction::Throw { slot, all } => {
                let stack = if slot == SlotRef::CraftOutput {
                    self.craft_one()?
                } else {
                    ItemStack::take(self.cell(slot)?, amount(all))
                };
                return Ok(stack.into_iter().collect());
            },
            InventoryAction::Drop { all } => {
                // Q always targets the selected slot, independently of drag state.
                let source = SlotRef::Hotbar(self.inventory.selected);
                let stack = ItemStack::take(self.cell(source)?, amount(all));
                return Ok(stack.into_iter().collect());
            },
            InventoryAction::DropCursor { all } => {
                let cursor = &mut self.inventory.cursor;
                let stack = ItemStack::take(cursor, amount(all));
                return Ok(stack.into_iter().collect());
            },
            InventoryAction::Close => return Ok(self.close()),
            // Only the server can resolve a position, and its snapshot opens the screen.
            InventoryAction::OpenChest(_) => {},
        }
        Ok(Vec::new())
    }

    /// Read the stack size limit of a registered item.
    fn limit(&self, item: ItemId) -> Result<u16, &'static str> {
        let def = self.content.items.def(item);
        Ok(def.ok_or("unknown item")?.max_stack)
    }

    /// Lend the cells that the open screen offers.
    pub(super) fn cells(&mut self) -> Cells<'_, ItemStack> {
        let covered = self.chest.is_some();
        let layout = self.inventory.bag_layout(self.content);
        let chest = self.chest.as_deref_mut().unwrap_or_default();
        let mut cells = self.inventory.areas_mut(chest);
        for (area, slots) in &mut cells {
            if covered && area.rule().covered {
                *slots = &mut [];
            }
            if *area == Area::BasketCell {
                *slots = Container::lend(layout, std::mem::take(slots));
            }
        }
        cells
    }

    /// Lend the cells of one area. Those that are out of reach do not exist.
    pub(super) fn area(&mut self, wanted: Area) -> &mut [Slot] {
        let mut cells = self.cells().into_iter();
        let found = cells.find(|(area, _)| *area == wanted);
        found.map(|(_, slots)| slots).unwrap_or_default()
    }

    /// Copy the rules of the screen, which outlive any borrow of its cells.
    fn rules(&self) -> CellRules<'c> {
        CellRules {
            container: self.container,
            pot: self.pot,
            content: self.content,
        }
    }

    /// Tell how many of an item a cell holds, by the rules of its area.
    fn room(&self, slot: SlotRef, item: ItemId) -> Result<u16, &'static str> {
        let (area, index) = slot.place();
        self.rules().room(area, index.into(), item)
    }

    /// Tell whether a cell takes this stack as a whole.
    fn fits(&self, slot: SlotRef, stack: Slot) -> Result<bool, &'static str> {
        let Some(stack) = stack else { return Ok(true) };
        Ok(stack.count <= self.room(slot, stack.item)?)
    }

    /// Send a stack away from an area and return whatever finds no room.
    ///
    /// The journal takes down every cell that changes, for whoever may want to take it back.
    pub(super) fn store(
        &mut self,
        from: Area,
        stack: ItemStack,
        mut journal: Option<&mut Journal>,
    ) -> Slot {
        let (rules, targets) = (self.rules(), self.targets(from));
        let room = |group, index| {
            let room = targets
                .get(group)
                .map_or(Ok(0), |to| rules.room(*to, index, stack.item));
            room.unwrap_or_default()
        };
        stack.store(
            &mut self.destinations(from),
            room,
            |group, index, before| {
                if let Some(journal) = &mut journal
                    && let Some(&area) = targets.get(group)
                {
                    journal.note((area, index), before);
                }
            },
        )
    }

    /// Name the areas that receive stacks sent away from this one.
    fn targets(&self, from: Area) -> &'static [Area] {
        let rule = from.rule();
        if self.chest.is_some() {
            rule.open
        } else {
            rule.closed
        }
    }

    /// Resolve a network index within the open screen, where a chest hides the crafting grid.
    ///
    /// The output is computed and has no cell of its own. A basket with something in it
    /// stays on the back.
    pub(super) fn cell(
        &mut self,
        slot: SlotRef,
    ) -> Result<&mut Slot, &'static str> {
        let Inventory { basket, bag, .. } = &*self.inventory;
        let packed = basket.is_some() && bag.iter().any(Option::is_some);
        if slot == SlotRef::Basket && packed {
            return Err("the basket is not empty");
        }
        let (area, index) = slot.place();
        let cell = self.area(area).get_mut(usize::from(index));
        cell.ok_or("invalid inventory slot")
    }

    /// Lend the cells of those areas in their order, padded with empty ones.
    fn destinations(&mut self, from: Area) -> [&mut [Slot]; Area::STORED] {
        let to = self.targets(from);
        let mut cells = self.cells();
        std::array::from_fn(|i| {
            let wanted = to.get(i);
            let next = wanted
                .and_then(|to| cells.iter_mut().find(|(area, _)| area == to));
            next.map(|(_, slots)| std::mem::take(slots))
                .unwrap_or_default()
        })
    }

    /// Pick up, put down or exchange stacks. The output is only ever taken from.
    fn click(
        &mut self,
        slot: SlotRef,
        button: ClickButton,
        shift: bool,
    ) -> Result<(), &'static str> {
        if shift && button == ClickButton::Left {
            return self.quick_move(slot);
        }
        if slot == SlotRef::CraftOutput {
            return self.craft(false);
        }
        let held = self.inventory.cursor;
        let limit = held.map_or(Ok(0), |held| self.room(slot, held.item))?;
        let source = self.cell(slot)?;
        if held.is_some() && limit == 0 {
            return Ok(());
        }
        self.inventory.cursor = match (held, *source) {
            (None, None) => None,
            (None, Some(stack)) => {
                let amount = match button {
                    ClickButton::Left => stack.count,
                    ClickButton::Right => stack.count.div_ceil(2),
                };
                ItemStack::take(source, amount)
            },
            (Some(held), Some(stack)) if !held.compatible(&stack) => {
                // A small cell cannot take a big stack in exchange.
                if held.count > limit {
                    return Ok(());
                }
                source.replace(held)
            },
            (Some(mut part), _) => {
                if button == ClickButton::Right {
                    part.count = part.count.min(1);
                }
                let mut rest = held;
                ItemStack::take(&mut rest, part.put(source, limit));
                rest
            },
        };
        Ok(())
    }

    /// Send a whole stack away, or craft complete batches while they fit.
    fn quick_move(&mut self, slot: SlotRef) -> Result<(), &'static str> {
        if slot == SlotRef::CraftOutput {
            return self.craft(true);
        }
        if let Some(stack) = self.cell(slot)?.take() {
            let rest = self.store(slot.place().0, stack, None);
            *self.cell(slot)? = rest;
        }
        Ok(())
    }

    /// Split the carried stack evenly over distinct cells that can take it.
    fn spread(&mut self, slots: &[SlotRef]) -> Result<(), &'static str> {
        let cells = self.cells();
        let named = cells.iter().filter(|(area, _)| area.rule().slot.is_some());
        if slots.len() > named.map(|(_, cells)| cells.len()).sum() {
            return Err("oversized spread");
        }
        // One bad number spoils the whole request, even for an empty hand. The basket has
        // none, and a packed one only takes nothing.
        for &slot in slots.iter().filter(|slot| **slot != SlotRef::Basket) {
            self.cell(slot)?;
        }
        let Some(mut part) = self.inventory.cursor else {
            return Ok(());
        };
        let mut targets = Vec::with_capacity(slots.len());
        for &slot in slots {
            if self.room(slot, part.item)? > 0
                && self.cell(slot)?.is_none_or(|stack| stack.compatible(&part))
                && !targets.contains(&slot)
            {
                targets.push(slot);
            }
        }
        // No more targets remain than the screen has cells, so the count fits a stack size.
        part.count /= (targets.len() as u16).max(1);
        if part.count == 0 {
            return Ok(());
        }
        for slot in targets {
            let limit = self.room(slot, part.item)?;
            let moved = part.put(self.cell(slot)?, limit);
            ItemStack::take(&mut self.inventory.cursor, moved);
        }
        Ok(())
    }

    /// Fill the carried stack from partial stacks first, so full ones stay whole.
    ///
    /// Ingredients left in the grid stay there while a chest covers them.
    fn collect(&mut self) -> Result<(), &'static str> {
        let Some(mut held) = self.inventory.cursor else {
            return Ok(());
        };
        let limit = self.limit(held.item)?;
        let mut cells = self.cells();
        cells.sort_unstable_by_key(|(area, _)| *area);
        for full in [false, true] {
            for slot in cells
                .iter_mut()
                .filter(|(area, _)| area.rule().collects)
                .flat_map(|(_, slots)| slots.iter_mut())
            {
                if let Some(stack) = *slot
                    && (stack.count >= limit) == full
                {
                    ItemStack::take(slot, held.merge_from(stack, limit));
                }
            }
        }
        self.inventory.cursor = Some(held);
        Ok(())
    }

    /// Pull one whole matching stack onto the carried one, or nothing.
    fn gather(&mut self, slot: SlotRef) -> Result<(), &'static str> {
        let held = self.inventory.cursor;
        if slot == SlotRef::CraftOutput {
            return held.map_or(Ok(()), |_| self.craft(false));
        }
        // A slot that does not exist is an error for an empty hand as well.
        self.cell(slot)?;
        let Some(mut held) = held else {
            return Ok(());
        };
        let limit = self.limit(held.item)?;
        let cell = self.cell(slot)?;
        if cell
            .is_some_and(|stack| held.merge_from(stack, limit) == stack.count)
        {
            *cell = None;
            self.inventory.cursor = Some(held);
        }
        Ok(())
    }

    /// Put one carried item down, or nothing where a click would exchange stacks.
    fn drip(&mut self, slot: SlotRef) -> Result<(), &'static str> {
        let held = self.inventory.cursor;
        let source = *self.cell(slot)?;
        let fits = held.is_some_and(|held| {
            source.is_none_or(|stack| stack.compatible(&held))
        });
        if fits {
            self.click(slot, ClickButton::Right, false)?;
        }
        Ok(())
    }

    /// Send some of a stack away and return whatever finds no room.
    fn push(&mut self, slot: SlotRef, count: u16) -> Result<(), &'static str> {
        if let Some(part) = ItemStack::take(self.cell(slot)?, count)
            && let Some(rest) = self.store(slot.place().0, part, None)
        {
            // The rest has the source's own age, so merging it back changes nothing.
            rest.put(self.cell(slot)?, u16::MAX);
        }
        Ok(())
    }

    /// Bring matching items back, starting from the last cell that would receive them.
    fn pull(
        &mut self,
        slot: SlotRef,
        mut wanted: u16,
    ) -> Result<(), &'static str> {
        let Some(mut stack) = *self.cell(slot)? else {
            return Ok(());
        };
        let limit = self.room(slot, stack.item)?;
        for from in self
            .destinations(slot.place().0)
            .into_iter()
            .rev()
            .flat_map(|area| area.iter_mut().rev())
        {
            let Some(mut given) = *from else { continue };
            given.count = given.count.min(wanted);
            let moved = stack.merge_from(given, limit);
            ItemStack::take(from, moved);
            wanted -= moved;
        }
        *self.cell(slot)? = Some(stack);
        Ok(())
    }

    /// Exchange either hand with a cell. A crafted batch needs the hand empty.
    fn swap(
        &mut self,
        slot: SlotRef,
        with: HeldSlot,
    ) -> Result<(), &'static str> {
        let target = SlotRef::from(with);
        let current = *self.cell(target)?;
        // Only a visible output gets the empty-hand exception. Hidden crafting
        // cells must fail the usual cell check even when the hand is occupied.
        let crafts = slot == SlotRef::CraftOutput && self.chest.is_none();
        let incoming = if crafts {
            self.inventory.craft_output(self.content)
        } else {
            *self.cell(slot)?
        };
        if crafts && current.is_some()
            || !self.fits(target, incoming)?
            || !self.fits(slot, current)?
        {
            return Ok(());
        }
        if crafts {
            let before = self.inventory.clone();
            let made = self.craft_one()?;
            // A by-product may lie there by now, and looks for another cell.
            let rest = std::mem::replace(self.cell(target)?, made);
            let rest = rest
                .and_then(|stack| self.inventory.insert(stack, self.content));
            if rest.is_some() {
                *self.inventory = before;
            }
        } else {
            *self.cell(target)? = std::mem::replace(self.cell(slot)?, current);
        }
        Ok(())
    }

    /// Craft a single batch without disturbing the carried stack.
    fn craft_one(&mut self) -> Result<Slot, &'static str> {
        let output = self.inventory.craft_output(self.content);
        if output.is_some_and(|stack| {
            self.inventory.overloads(stack.item, self.content)
        }) {
            return Ok(None);
        }
        let held = self.inventory.cursor.take();
        let crafted = self.craft(false);
        let batch = std::mem::replace(&mut self.inventory.cursor, held);
        crafted.map(|()| batch)
    }

    /// Craft one batch, or as many as fit, while the grid is on the screen.
    fn craft(&mut self, all: bool) -> Result<(), &'static str> {
        if self.chest.is_some() {
            return Err("no crafting grid");
        }
        self.tools = self.inventory.craft_batches(self.content, all);
        Ok(())
    }

    /// Return the carried stack and the ingredients, throwing only what has no room.
    fn close(&mut self) -> Vec<ItemStack> {
        let content = self.content;
        // A lifted basket goes onto the back first, because its slots count as room.
        let cursor = &mut self.inventory.cursor;
        let basket =
            cursor.take_if(|stack| content.carrier(stack.item).is_some());
        let basket = basket.and_then(|it| self.inventory.wear(it, content));
        // The grid gives its ingredients back even where a chest covered it.
        let mut menu = ContainerMenu::builder()
            .inventory(&mut *self.inventory)
            .content(content)
            .build();
        let mut left = Vec::new();
        let mut cells = menu.cells();
        cells.sort_unstable_by_key(|(area, _)| *area);
        for (area, slots) in cells {
            if area.rule().returns {
                let stacks = slots.iter_mut().filter_map(Option::take);
                left.extend(stacks.map(|stack| (area, stack)));
            }
        }
        left.into_iter()
            .filter_map(|(area, stack)| menu.store(area, stack, None))
            .chain(basket)
            .collect()
    }
}
