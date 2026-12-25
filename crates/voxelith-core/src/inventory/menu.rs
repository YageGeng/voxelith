//! Slot rules of the inventory and chest screens, shared by prediction and validation.
use super::{
    ClickButton, HeldSlot, Inventory, InventoryAction, ItemStack, Slot, SlotRef,
};
use crate::{Container, Content, GameMode, ItemId};

/// The containers behind one open screen. A chest stays `None` in the plain inventory.
///
/// The chest lends only the slots that its block offers.
pub struct ContainerMenu<'a> {
    pub inventory: &'a mut Inventory,
    pub chest: Option<&'a mut [Slot]>,
    pub content: &'a Content,
}

impl ContainerMenu<'_> {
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
                self.inventory.cursor =
                    ItemStack::fresh(item, self.limit(item)?, self.content);
            },
            InventoryAction::Spread(ref slots) => self.spread(slots)?,
            InventoryAction::Collect => self.collect()?,
            InventoryAction::QuickMoveAll { slot, item } => {
                // The first click may have emptied the cell, but it has to exist.
                self.cell(slot)?;
                for slot in self.area(slot) {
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

    /// List the cells that a double click empties together with this one.
    ///
    /// The off-hand, the basket and the crafting output each stand for themselves.
    fn area(&self, slot: SlotRef) -> impl Iterator<Item = SlotRef> + use<> {
        let Inventory {
            hotbar,
            backpack,
            craft,
            ..
        } = &*self.inventory;
        let bag = self.inventory.bag_layout(self.content);
        let (at, count): (fn(u8) -> SlotRef, _) = match slot {
            SlotRef::Hotbar(_) => (SlotRef::Hotbar, hotbar.len()),
            SlotRef::Backpack(_) => (SlotRef::Backpack, backpack.len()),
            SlotRef::Craft(_) => (SlotRef::Craft, craft.len()),
            SlotRef::Chest(_) => {
                (SlotRef::Chest, self.chest.as_deref().map_or(0, <[_]>::len))
            },
            SlotRef::Offhand => (|_| SlotRef::Offhand, 1),
            SlotRef::Basket => (|_| SlotRef::Basket, 1),
            SlotRef::BasketCell(_) => {
                (SlotRef::BasketCell, bag.map_or(0, |bag| bag.slots.into()))
            },
            SlotRef::CraftOutput => (|_| SlotRef::CraftOutput, 1),
        };
        (0..count as u8).map(at)
    }

    /// Keep baskets out of every cell but their own, and everything else out of that one.
    fn fits(&self, slot: SlotRef, stack: Slot) -> bool {
        stack.is_none_or(|stack| {
            let basket = self.content.carrier(stack.item).is_some();
            basket == (slot == SlotRef::Basket)
        })
    }

    /// Resolve a network index within the open screen, where a chest hides the crafting grid.
    ///
    /// The output is computed and has no cell of its own. A basket with something in it
    /// stays on the back.
    fn cell(&mut self, slot: SlotRef) -> Result<&mut Slot, &'static str> {
        let inventory = &mut *self.inventory;
        match slot {
            SlotRef::Hotbar(i) => inventory.hotbar.get_mut(usize::from(i)),
            // Opening a chest hides only the crafting cells.
            SlotRef::Offhand => Some(&mut inventory.offhand),
            SlotRef::Basket => {
                let packed = inventory.bag.iter().any(Option::is_some);
                if inventory.basket.is_some() && packed {
                    return Err("the basket is not empty");
                }
                Some(&mut inventory.basket)
            },
            SlotRef::BasketCell(i) => {
                let layout = inventory.bag_layout(self.content);
                Container::lend(layout, &mut inventory.bag)
                    .get_mut(usize::from(i))
            },
            SlotRef::Backpack(i) => inventory.backpack.get_mut(usize::from(i)),
            SlotRef::Craft(i) if self.chest.is_none() => {
                inventory.craft.get_mut(usize::from(i))
            },
            SlotRef::Chest(i) => self
                .chest
                .as_deref_mut()
                .and_then(|chest| chest.get_mut(usize::from(i))),
            SlotRef::Craft(_) | SlotRef::CraftOutput => None,
        }
        .ok_or("invalid inventory slot")
    }

    /// Order the areas that receive stacks sent away from this slot.
    fn destinations(&mut self, slot: SlotRef) -> [&mut [Slot]; 3] {
        let layout = self.inventory.bag_layout(self.content);
        let Inventory {
            hotbar,
            backpack,
            bag,
            ..
        } = &mut *self.inventory;
        let bag = Container::lend(layout, bag);
        match (slot, self.chest.as_deref_mut()) {
            // The off-hand can send items away but never receives automatic transfers.
            (
                SlotRef::Hotbar(_)
                | SlotRef::Backpack(_)
                | SlotRef::Offhand
                | SlotRef::BasketCell(_),
                Some(chest),
            ) => [chest, &mut [], &mut []],
            (SlotRef::Hotbar(_), None) => [backpack, bag, &mut []],
            (SlotRef::Backpack(_), None) => [hotbar, &mut [], &mut []],
            (SlotRef::BasketCell(_), None) => [backpack, hotbar, &mut []],
            (SlotRef::Craft(_), _) | (SlotRef::Offhand, None) => {
                [backpack, hotbar, bag]
            },
            (SlotRef::Chest(_) | SlotRef::CraftOutput, _) => {
                [hotbar, backpack, bag]
            },
            // Nothing else can hold a basket.
            (SlotRef::Basket, _) => [&mut [], &mut [], &mut []],
        }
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
        let limit = held.map_or(Ok(0), |held| self.limit(held.item))?;
        let fits = self.fits(slot, held);
        let source = self.cell(slot)?;
        if !fits {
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
            let content = self.content;
            let rest = stack.store(self.destinations(slot), content);
            *self.cell(slot)? = rest;
        }
        Ok(())
    }

    /// Split the carried stack evenly over distinct cells that can take it.
    fn spread(&mut self, slots: &[SlotRef]) -> Result<(), &'static str> {
        let inventory = &*self.inventory;
        let upper = self
            .chest
            .as_deref()
            .map_or(inventory.craft.len(), <[_]>::len);
        let bag = inventory.bag_layout(self.content);
        // Both screens also show the off-hand and the basket.
        if slots.len()
            > upper
                + inventory.backpack.len()
                + inventory.hotbar.len()
                + bag.map_or(0, |bag| usize::from(bag.slots))
                + 2
        {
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
        let limit = self.limit(part.item)?;
        let mut targets = Vec::with_capacity(slots.len());
        for &slot in slots {
            if self.fits(slot, self.inventory.cursor)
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
        let layout = self.inventory.bag_layout(self.content);
        let inventory = &mut *self.inventory;
        let upper: &mut [Slot] = match self.chest.as_deref_mut() {
            Some(chest) => chest,
            None => &mut inventory.craft,
        };
        for full in [false, true] {
            for slot in upper
                .iter_mut()
                .chain(&mut inventory.backpack)
                .chain(&mut inventory.hotbar)
                .chain(Container::lend(layout, &mut inventory.bag))
                // Explicit collection may draw from the off-hand on either screen.
                .chain([&mut inventory.offhand])
            {
                if let Some(stack) = *slot
                    && (stack.count >= limit) == full
                {
                    ItemStack::take(slot, held.merge_from(stack, limit));
                }
            }
        }
        inventory.cursor = Some(held);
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
        let content = self.content;
        if let Some(part) = ItemStack::take(self.cell(slot)?, count)
            && let Some(rest) = part.store(self.destinations(slot), content)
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
        let limit = self.limit(stack.item)?;
        for from in self
            .destinations(slot)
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
            || !self.fits(target, incoming)
            || !self.fits(slot, current)
        {
            return Ok(());
        }
        *self.cell(target)? = if crafts {
            self.craft_one()?
        } else {
            std::mem::replace(self.cell(slot)?, current)
        };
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
        self.inventory.craft_batches(self.content, all);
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
        let layout = self.inventory.bag_layout(content);
        let Inventory {
            cursor,
            craft,
            backpack,
            hotbar,
            bag,
            ..
        } = &mut *self.inventory;
        let bag = Container::lend(layout, bag);
        std::iter::once(cursor)
            .chain(craft)
            .filter_map(Option::take)
            .filter_map(|stack| stack.store([backpack, hotbar, bag], content))
            .chain(basket)
            .collect()
    }
}
