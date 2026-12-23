//! Slot rules of the inventory and chest screens, shared by prediction and validation.
use super::{
    ChestSlots, ClickButton, HeldSlot, Inventory, InventoryAction, ItemContext,
    ItemStack, Outcome, Reject, Slot, SlotRef,
};
use crate::{GameMode, ItemId};

/// The containers behind one open screen. A chest stays `None` in the plain inventory.
pub struct ContainerMenu<'a> {
    pub inventory: &'a mut Inventory,
    pub chest: Option<&'a mut ChestSlots>,
    pub ctx: &'a ItemContext<'a>,
}

impl SlotRef {
    /// The off-hand and crafting output each form their own quick-move area.
    fn area(self) -> impl Iterator<Item = Self> {
        let (at, count): (fn(u8) -> Self, u8) = match self {
            Self::Hotbar(_) => (Self::Hotbar, 10),
            Self::Backpack(_) => (Self::Backpack, 30),
            Self::Craft(_) => (Self::Craft, 9),
            Self::Chest(_) => (Self::Chest, ChestSlots::LEN as u8),
            Self::Offhand => (|_| Self::Offhand, 1),
            Self::CraftOutput => (|_| Self::CraftOutput, 1),
        };
        (0..count).map(at)
    }
}

impl ContainerMenu<'_> {
    /// Apply one validated request and return any stacks that must enter the world.
    pub fn apply(
        &mut self,
        action: &InventoryAction,
    ) -> Result<Outcome, Reject> {
        let amount = |all| if all { u16::MAX } else { 1 };
        let changed = match *action {
            InventoryAction::Click {
                slot,
                button,
                shift,
            } => self.click(slot, button, shift)?,
            InventoryAction::Select(index) => {
                if usize::from(index) >= self.inventory.hotbar.len() {
                    return Err(Reject("invalid hotbar selection"));
                }
                std::mem::replace(&mut self.inventory.selected, index) != index
            },
            InventoryAction::CreativePick(item) => {
                if self.ctx.mode != GameMode::Creative {
                    return Err(Reject("creative mode required"));
                }
                let stack =
                    ItemStack::fresh(item, self.limit(item)?, self.ctx.content);
                std::mem::replace(&mut self.inventory.cursor, stack) != stack
            },
            InventoryAction::Spread(ref slots) => self.spread(slots)?,
            InventoryAction::Collect => self.collect()?,
            InventoryAction::QuickMoveAll { slot, item } => {
                // The first click may have emptied the cell, but it has to exist.
                self.cell(slot)?;
                let mut changed = false;
                for slot in slot.area() {
                    if self.cell(slot)?.is_some_and(|s| s.item == item) {
                        changed |= self.quick_move(slot)?;
                    }
                }
                changed
            },
            InventoryAction::Gather(slot) => self.gather(slot)?,
            InventoryAction::Drip(slot) => self.drip(slot)?,
            InventoryAction::Scroll { slot, steps } => {
                let count = u16::from(steps.unsigned_abs());
                if slot == SlotRef::CraftOutput {
                    false
                } else if steps > 0 {
                    self.push(slot, count)?
                } else {
                    self.pull(slot, count)?
                }
            },
            InventoryAction::Swap { slot, with } => self.swap(slot, with)?,
            InventoryAction::Throw { slot, all } => {
                let stack = if slot == SlotRef::CraftOutput {
                    self.craft_one()?
                } else {
                    ItemStack::take(self.cell(slot)?, amount(all))
                };
                return Ok(stack.into());
            },
            InventoryAction::Drop { all } => {
                // Q always targets the selected slot, independently of drag state.
                let source = SlotRef::Hotbar(self.inventory.selected);
                return Ok(
                    ItemStack::take(self.cell(source)?, amount(all)).into()
                );
            },
            InventoryAction::DropCursor { all } => {
                return Ok(ItemStack::take(
                    &mut self.inventory.cursor,
                    amount(all),
                )
                .into());
            },
            InventoryAction::Close => return Ok(self.close()),
            // Only the server can resolve a position, and its snapshot opens the screen.
            InventoryAction::OpenChest(_) => false,
        };
        Ok(changed.into())
    }

    /// Read the stack size limit of a registered item.
    fn limit(&self, item: ItemId) -> Result<u16, Reject> {
        let def = self.ctx.content.items.def(item);
        Ok(def.ok_or(Reject("unknown item"))?.max_stack)
    }

    /// Resolve a network index within the open screen, where a chest hides the crafting grid.
    ///
    /// The output is computed and has no cell of its own.
    fn cell(&mut self, slot: SlotRef) -> Result<&mut Slot, Reject> {
        let inventory = &mut *self.inventory;
        match slot {
            SlotRef::Hotbar(i) => inventory.hotbar.get_mut(usize::from(i)),
            // Opening a chest hides only the crafting cells.
            SlotRef::Offhand => Some(&mut inventory.offhand),
            SlotRef::Backpack(i) => inventory.backpack.get_mut(usize::from(i)),
            SlotRef::Craft(i) if self.chest.is_none() => {
                inventory.craft.get_mut(usize::from(i))
            },
            SlotRef::Chest(i) => self
                .chest
                .as_deref_mut()
                .and_then(|chest| chest.0.get_mut(usize::from(i))),
            SlotRef::Craft(_) | SlotRef::CraftOutput => None,
        }
        .ok_or(Reject("invalid inventory slot"))
    }

    /// Order the areas that receive stacks sent away from this slot.
    fn destinations(&mut self, slot: SlotRef) -> [&mut [Slot]; 2] {
        let inventory = &mut *self.inventory;
        match (slot, self.chest.as_deref_mut()) {
            // The off-hand can send items away but never receives automatic transfers.
            (
                SlotRef::Hotbar(_) | SlotRef::Backpack(_) | SlotRef::Offhand,
                Some(chest),
            ) => [&mut chest.0, &mut []],
            (SlotRef::Hotbar(_), None) => [&mut inventory.backpack, &mut []],
            (SlotRef::Backpack(_), None) => [&mut inventory.hotbar, &mut []],
            (SlotRef::Craft(_), _) | (SlotRef::Offhand, None) => {
                [&mut inventory.backpack, &mut inventory.hotbar]
            },
            (SlotRef::Chest(_) | SlotRef::CraftOutput, _) => {
                [&mut inventory.hotbar, &mut inventory.backpack]
            },
        }
    }

    /// Pick up, put down or exchange stacks. The output is only ever taken from.
    fn click(
        &mut self,
        slot: SlotRef,
        button: ClickButton,
        shift: bool,
    ) -> Result<bool, Reject> {
        if shift && button == ClickButton::Left {
            return self.quick_move(slot);
        }
        if slot == SlotRef::CraftOutput {
            return self.craft(false);
        }
        let held = self.inventory.cursor;
        let limit = held.map_or(Ok(0), |held| self.limit(held.item))?;
        let source = self.cell(slot)?;
        let before = *source;
        let cursor = match (held, before) {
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
        let changed = before != *source;
        self.inventory.cursor = cursor;
        Ok(changed)
    }

    /// Send a whole stack away, or craft complete batches while they fit.
    fn quick_move(&mut self, slot: SlotRef) -> Result<bool, Reject> {
        if slot == SlotRef::CraftOutput {
            return self.craft(true);
        }
        let Some(stack) = self.cell(slot)?.take() else {
            return Ok(false);
        };
        let rest = self.ctx.store(stack, self.destinations(slot));
        *self.cell(slot)? = rest;
        Ok(rest != Some(stack))
    }

    /// Split the carried stack evenly over distinct cells that can take it.
    fn spread(&mut self, slots: &[SlotRef]) -> Result<bool, Reject> {
        let inventory = &*self.inventory;
        let upper = self
            .chest
            .as_ref()
            .map_or(inventory.craft.len(), |chest| chest.0.len());
        // Both screens expose one additional writable off-hand cell.
        if slots.len()
            > upper + inventory.backpack.len() + inventory.hotbar.len() + 1
        {
            return Err(Reject("oversized spread"));
        }
        let Some(mut part) = self.inventory.cursor else {
            return Ok(false);
        };
        let limit = self.limit(part.item)?;
        let mut targets = Vec::with_capacity(slots.len());
        for &slot in slots {
            if self.cell(slot)?.is_none_or(|stack| stack.compatible(&part))
                && !targets.contains(&slot)
            {
                targets.push(slot);
            }
        }
        // No more targets remain than the screen has cells, so the count fits a stack size.
        part.count /= (targets.len() as u16).max(1);
        if part.count == 0 {
            return Ok(false);
        }
        let mut changed = false;
        for slot in targets {
            let moved = part.put(self.cell(slot)?, limit);
            changed |= moved > 0;
            ItemStack::take(&mut self.inventory.cursor, moved);
        }
        Ok(changed)
    }

    /// Fill the carried stack from partial stacks first, so full ones stay whole.
    ///
    /// Ingredients left in the grid stay there while a chest covers them.
    fn collect(&mut self) -> Result<bool, Reject> {
        let Some(mut held) = self.inventory.cursor else {
            return Ok(false);
        };
        let limit = self.limit(held.item)?;
        let before = held.count;
        let inventory = &mut *self.inventory;
        let upper: &mut [Slot] = match self.chest.as_deref_mut() {
            Some(chest) => &mut chest.0,
            None => &mut inventory.craft,
        };
        for full in [false, true] {
            for slot in upper
                .iter_mut()
                .chain(&mut inventory.backpack)
                .chain(&mut inventory.hotbar)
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
        Ok(held.count != before)
    }

    /// Pull one whole matching stack onto the carried one, or nothing.
    fn gather(&mut self, slot: SlotRef) -> Result<bool, Reject> {
        let Some(mut held) = self.inventory.cursor else {
            return Ok(false);
        };
        if slot == SlotRef::CraftOutput {
            return self.craft(false);
        }
        let limit = self.limit(held.item)?;
        let cell = self.cell(slot)?;
        let Some(stack) = *cell else {
            return Ok(false);
        };
        if held.merge_from(stack, limit) != stack.count {
            return Ok(false);
        }
        *cell = None;
        self.inventory.cursor = Some(held);
        Ok(true)
    }

    /// Put one carried item down, or nothing where a click would exchange stacks.
    fn drip(&mut self, slot: SlotRef) -> Result<bool, Reject> {
        let held = self.inventory.cursor;
        let source = *self.cell(slot)?;
        let fits = held.is_some_and(|held| {
            source.is_none_or(|stack| stack.compatible(&held))
        });
        if fits {
            self.click(slot, ClickButton::Right, false)
        } else {
            Ok(false)
        }
    }

    /// Send some of a stack away and return whatever finds no room.
    fn push(&mut self, slot: SlotRef, count: u16) -> Result<bool, Reject> {
        let Some(part) = ItemStack::take(self.cell(slot)?, count) else {
            return Ok(false);
        };
        let Some(rest) = self.ctx.store(part, self.destinations(slot)) else {
            return Ok(true);
        };
        // The rest has the source's own age, so merging it back changes nothing.
        rest.put(self.cell(slot)?, u16::MAX);
        Ok(rest.count < part.count)
    }

    /// Bring matching items back, starting from the last cell that would receive them.
    fn pull(&mut self, slot: SlotRef, count: u16) -> Result<bool, Reject> {
        let Some(mut stack) = *self.cell(slot)? else {
            return Ok(false);
        };
        let limit = self.limit(stack.item)?;
        let mut wanted = count;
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
        Ok(wanted < count)
    }

    /// Exchange either hand with a cell. A crafted batch needs the hand empty.
    fn swap(&mut self, slot: SlotRef, with: HeldSlot) -> Result<bool, Reject> {
        let target = SlotRef::from(with);
        let current = *self.cell(target)?;
        // Only a visible output gets the empty-hand exception. Hidden crafting
        // cells must fail the usual cell check even when the hand is occupied.
        let replacement =
            if slot == SlotRef::CraftOutput && self.chest.is_none() {
                if current.is_some() {
                    return Ok(false);
                }
                self.craft_one()?
            } else {
                std::mem::replace(self.cell(slot)?, current)
            };
        *self.cell(target)? = replacement;
        Ok(replacement != current)
    }

    /// Craft a single batch without disturbing the carried stack.
    fn craft_one(&mut self) -> Result<Slot, Reject> {
        let held = self.inventory.cursor.take();
        let crafted = self.craft(false);
        let batch = std::mem::replace(&mut self.inventory.cursor, held);
        crafted.map(|_| batch)
    }

    /// Craft one batch, or as many as fit, while the grid is on the screen.
    fn craft(&mut self, all: bool) -> Result<bool, Reject> {
        if self.chest.is_some() {
            return Err(Reject("no crafting grid"));
        }
        Ok(self.inventory.craft_batches(self.ctx, all))
    }

    /// Return the carried stack and the ingredients, throwing only what has no room.
    fn close(&mut self) -> Outcome {
        let mut overflow = Vec::new();
        let mut changed = false;
        let inventory = &mut *self.inventory;
        for slot in
            std::iter::once(&mut inventory.cursor).chain(&mut inventory.craft)
        {
            if let Some(stack) = slot.take() {
                changed = true;
                overflow.extend(self.ctx.store(
                    stack,
                    [&mut inventory.backpack, &mut inventory.hotbar],
                ));
            }
        }
        if overflow.is_empty() {
            changed.into()
        } else {
            Outcome::Thrown(overflow)
        }
    }
}
