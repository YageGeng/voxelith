//! Shared inventory transitions for client prediction and server validation.
mod craft;
mod mining;

use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{Content, ItemId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemStack {
    pub item: ItemId,
    pub count: u16,
    pub durability: Option<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlotRef {
    Hotbar(u8),
    Backpack(u8),
    Craft(u8),
    CraftOutput,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClickButton {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InventoryAction {
    Click {
        slot: SlotRef,
        button: ClickButton,
        shift: bool,
    },
    CreativePick(ItemId),
    Select(u8),
    /// Q throws one item or the entire selected hotbar stack.
    Drop {
        all: bool,
    },
    /// Throw only the dragged stack, even when the hotbar is occupied.
    DropCursor,
    Close,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum GameMode {
    #[default]
    Survival,
    Creative,
}

type Slot = Option<ItemStack>;

/// Save the qualified code because pack edits can reassign every runtime ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedStack {
    pub item: String,
    pub count: u16,
    pub durability: Option<u16>,
}

impl From<(ItemStack, &Content)> for SavedStack {
    /// Freeze the stack against the registry that issued its ID.
    fn from((stack, content): (ItemStack, &Content)) -> Self {
        let def = content
            .items
            .def(stack.item)
            .expect("registered runtime item");
        Self {
            item: def.code.clone(),
            count: stack.count,
            durability: stack.durability,
        }
    }
}

impl SavedStack {
    /// Discard only the missing item so removed packs cannot invalidate an entire save.
    pub fn resolve(self, content: &Content) -> Option<ItemStack> {
        let Some(item) = content.items.id(&self.item) else {
            tracing::warn!("dropping unknown saved item {}", self.item);
            return None;
        };
        Some(ItemStack {
            item,
            count: self.count,
            durability: self.durability,
        })
    }
}

/// Keep one slot layout for runtime snapshots and code-based player saves.
pub type Inventory = InventoryData<ItemStack>;
pub type SavedInventory = InventoryData<SavedStack>;

/// Output is derived from the grid and never stored in a snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TypedBuilder)]
pub struct InventoryData<S> {
    #[builder(default)]
    pub hotbar: [Option<S>; 10],
    #[builder(default)]
    pub backpack: [Option<S>; 30],
    #[builder(default)]
    pub craft: [Option<S>; 9],
    #[builder(default)]
    pub cursor: Option<S>,
    #[builder(default)]
    pub selected: u8,
}

impl<S> Default for InventoryData<S> {
    /// Empty slots require no default value for the stack itself.
    fn default() -> Self {
        Self::builder().build()
    }
}

impl<S> InventoryData<S> {
    /// Preserve empty slots and selection while converting each occupied slot.
    fn map_stacks<T>(
        self,
        convert: impl Fn(S) -> Option<T>,
    ) -> InventoryData<T> {
        let map = |slot: Option<S>| slot.and_then(&convert);
        InventoryData::builder()
            .hotbar(self.hotbar.map(map))
            .backpack(self.backpack.map(map))
            .craft(self.craft.map(map))
            .cursor(map(self.cursor))
            .selected(self.selected)
            .build()
    }
}

impl From<(&Inventory, &Content)> for SavedInventory {
    /// Translate all four storage areas before the player snapshot leaves the session.
    fn from((inventory, content): (&Inventory, &Content)) -> Self {
        inventory
            .clone()
            .map_stacks(|stack| Some(SavedStack::from((stack, content))))
    }
}

impl SavedInventory {
    /// Resolve the saved codes against the current session's content.
    pub fn resolve(self, content: &Content) -> Inventory {
        self.map_stacks(|stack| stack.resolve(content))
    }
}

pub struct ItemContext<'a> {
    pub content: &'a Content,
    pub mode: GameMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Changed,
    Thrown(Vec<ItemStack>),
    Unchanged,
}

impl From<bool> for Outcome {
    /// Distinguish a legal no-op from a mutation requiring a new revision.
    fn from(changed: bool) -> Self {
        if changed {
            Self::Changed
        } else {
            Self::Unchanged
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Reject(pub &'static str);

impl ItemStack {
    /// Only stacks with identical remaining wear can share a slot.
    fn compatible(&self, other: &Self) -> bool {
        self.item == other.item && self.durability == other.durability
    }

    /// Fill one empty or compatible slot and report how many items moved.
    fn put(self, slot: &mut Slot, limit: u16) -> u16 {
        if slot.is_some_and(|other| !self.compatible(&other)) {
            return 0;
        }
        let count = slot.map_or(0, |other| other.count);
        let moved = self.count.min(limit.saturating_sub(count));
        if moved > 0 {
            *slot = Some(Self {
                count: count + moved,
                ..self
            });
        }
        moved
    }

    /// Remove up to the requested amount and clear the exhausted slot.
    fn take(slot: &mut Slot, amount: u16) -> Slot {
        let stack = slot.as_mut()?;
        let count = amount.min(stack.count);
        if count == 0 {
            return None;
        }
        stack.count -= count;
        let taken = Self { count, ..*stack };
        if stack.count == 0 {
            *slot = None;
        }
        Some(taken)
    }

    /// Spend one use and tell the slot whether the tool broke.
    fn damage(&mut self) -> bool {
        let Some(uses) = &mut self.durability else {
            return false;
        };
        *uses = uses.saturating_sub(1);
        *uses == 0
    }
}

impl ItemContext<'_> {
    /// Give crafted and creative tools their full initial durability.
    fn fresh(&self, item: ItemId, count: u16) -> Slot {
        let def = self.content.items.def(item)?;
        Some(ItemStack {
            item,
            count,
            durability: def.tool.map(|tool| tool.durability),
        })
    }

    /// Merge across all destinations before opening any new stacks.
    fn store<const N: usize>(
        &self,
        mut stack: ItemStack,
        mut groups: [&mut [Slot]; N],
    ) -> Slot {
        if stack.count == 0 {
            return None;
        }
        let Some(def) = self.content.items.def(stack.item) else {
            return Some(stack);
        };
        // Rolls and crafted tools already carry wear, so preserve it on every transfer.
        for empty in [false, true] {
            for slot in groups.iter_mut().flat_map(|group| group.iter_mut()) {
                if slot.is_none() != empty {
                    continue;
                }
                stack.count -= stack.put(slot, def.max_stack);
                if stack.count == 0 {
                    return None;
                }
            }
        }
        Some(stack)
    }
}

impl Inventory {
    /// Apply one validated request and return any stacks that must enter the world.
    pub fn apply(
        &mut self,
        action: &InventoryAction,
        ctx: &ItemContext<'_>,
    ) -> Result<Outcome, Reject> {
        match *action {
            InventoryAction::Click {
                slot,
                button,
                shift,
            } => self.click(slot, button, shift, ctx),
            InventoryAction::Select(index) => {
                if usize::from(index) >= self.hotbar.len() {
                    return Err(Reject("invalid hotbar selection"));
                }
                Ok((std::mem::replace(&mut self.selected, index) != index)
                    .into())
            },
            InventoryAction::CreativePick(item) => {
                if ctx.mode != GameMode::Creative {
                    return Err(Reject("creative mode required"));
                }
                let def = ctx
                    .content
                    .items
                    .def(item)
                    .ok_or(Reject("unknown item"))?;
                let stack = ctx.fresh(item, def.max_stack);
                Ok((std::mem::replace(&mut self.cursor, stack) != stack).into())
            },
            InventoryAction::Drop { all } => {
                // Q always targets the selected slot, independently of drag state.
                let source = self
                    .hotbar
                    .get_mut(usize::from(self.selected))
                    .ok_or(Reject("invalid hotbar selection"))?;
                let amount = if all { u16::MAX } else { 1 };
                Ok(match ItemStack::take(source, amount) {
                    Some(stack) => Outcome::Thrown(vec![stack]),
                    None => Outcome::Unchanged,
                })
            },
            InventoryAction::DropCursor => Ok(match self.cursor.take() {
                Some(stack) => Outcome::Thrown(vec![stack]),
                None => Outcome::Unchanged,
            }),
            InventoryAction::Close => {
                let mut overflow = Vec::new();
                let mut changed = false;
                for slot in
                    std::iter::once(&mut self.cursor).chain(&mut self.craft)
                {
                    if let Some(stack) = slot.take() {
                        changed = true;
                        overflow.extend(ctx.store(stack, [&mut self.backpack]));
                    }
                }
                Ok(if overflow.is_empty() {
                    changed.into()
                } else {
                    Outcome::Thrown(overflow)
                })
            },
        }
    }

    /// Resolve network indices before moving items, keeping the output take-only.
    fn click(
        &mut self,
        slot: SlotRef,
        button: ClickButton,
        shift: bool,
        ctx: &ItemContext<'_>,
    ) -> Result<Outcome, Reject> {
        let (source, destination): (_, &mut [Slot]) = match slot {
            SlotRef::Hotbar(i) => {
                (self.hotbar.get_mut(usize::from(i)), &mut self.backpack)
            },
            SlotRef::Backpack(i) => {
                (self.backpack.get_mut(usize::from(i)), &mut self.hotbar)
            },
            SlotRef::Craft(i) => {
                (self.craft.get_mut(usize::from(i)), &mut self.backpack)
            },
            SlotRef::CraftOutput => {
                return Ok(if button == ClickButton::Left {
                    self.craft_batches(ctx, shift)
                } else {
                    Outcome::Unchanged
                });
            },
        };
        let source = source.ok_or(Reject("invalid inventory slot"))?;
        let before = *source;
        if shift && button == ClickButton::Left {
            *source = source.and_then(|stack| ctx.store(stack, [destination]));
        } else if let Some(mut held) = self.cursor {
            if button == ClickButton::Left
                && source.is_some_and(|s| !held.compatible(&s))
            {
                std::mem::swap(source, &mut self.cursor);
            } else {
                let def = ctx
                    .content
                    .items
                    .def(held.item)
                    .ok_or(Reject("unknown item"))?;
                if button == ClickButton::Right {
                    held.count = held.count.min(1);
                }
                ItemStack::take(
                    &mut self.cursor,
                    held.put(source, def.max_stack),
                );
            }
        } else if let Some(stack) = source {
            let amount = match button {
                ClickButton::Left => stack.count,
                ClickButton::Right => stack.count.div_ceil(2),
            };
            self.cursor = ItemStack::take(source, amount);
        }
        Ok((before != *source).into())
    }

    /// Insert a pickup into player storage, returning only the unplaced portion.
    pub fn insert(&mut self, stack: ItemStack, ctx: &ItemContext<'_>) -> Slot {
        ctx.store(stack, [&mut self.hotbar, &mut self.backpack])
    }

    /// Read the held stack even when a loaded selection is out of range.
    pub fn selected_stack(&self) -> Option<&ItemStack> {
        self.hotbar.get(usize::from(self.selected))?.as_ref()
    }

    /// Pay for one placement after the server validates the block item.
    pub fn consume_selected(&mut self, ctx: &ItemContext<'_>) -> bool {
        if ctx.mode == GameMode::Creative {
            return true;
        }
        self.hotbar
            .get_mut(usize::from(self.selected))
            .and_then(|slot| ItemStack::take(slot, 1))
            .is_some()
    }

    /// Spend one use on the selected stack; the caller checks BlockDef::wears first.
    pub fn damage_selected(&mut self) {
        if let Some(slot) = self.hotbar.get_mut(usize::from(self.selected)) {
            slot.take_if(ItemStack::damage);
        }
    }
}
