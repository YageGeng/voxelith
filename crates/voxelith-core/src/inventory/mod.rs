//! Shared inventory transitions for client prediction and server validation.
mod craft;
mod menu;
mod mining;
mod spoil;

use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{BlockPos, Content, ItemId};

pub use menu::ContainerMenu;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TypedBuilder,
)]
pub struct ItemStack {
    pub item: ItemId,
    pub count: u16,
    #[builder(default)]
    pub durability: Option<u16>,
    /// Fresh-equivalent minutes are present only on food.
    #[builder(default)]
    pub spoil: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlotRef {
    Hotbar(u8),
    Backpack(u8),
    Craft(u8),
    CraftOutput,
    /// A cell of the chest this player has open.
    Chest(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClickButton {
    Left,
    Right,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    /// Throw one or all of the carried stack, even when the hotbar is occupied.
    DropCursor {
        all: bool,
    },
    Close,
    /// Split the carried stack evenly over the painted cells.
    Spread(Vec<SlotRef>),
    /// Fill the carried stack with matching items from every cell.
    Collect,
    /// Move every stack of an item out of one area. The first click of the
    /// double click may have emptied the cell, so the item travels separately.
    QuickMoveAll {
        slot: SlotRef,
        item: ItemId,
    },
    /// Take a whole matching stack onto the carried one.
    Gather(SlotRef),
    /// Put one carried item down without ever exchanging stacks.
    Drip(SlotRef),
    /// Send single items away when positive, or bring them back when negative.
    Scroll {
        slot: SlotRef,
        steps: i8,
    },
    /// Exchange a cell with a hotbar slot.
    Swap {
        slot: SlotRef,
        hotbar: u8,
    },
    /// Throw one item or the whole stack straight from a cell.
    Throw {
        slot: SlotRef,
        all: bool,
    },
    /// Share the ordered channel with clicks, so they stay in order.
    OpenChest(BlockPos),
}

impl InventoryAction {
    /// Report whether the result depends on which container is open.
    pub fn uses_container(&self) -> bool {
        !matches!(
            self,
            Self::Select(_)
                | Self::Drop { .. }
                | Self::Close
                | Self::OpenChest(_)
        )
    }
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

/// The contents of one chest.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct ChestSlots(pub [Option<ItemStack>; ChestSlots::LEN]);

impl ChestSlots {
    pub const LEN: usize = 27;
}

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
}

impl From<(ItemStack, &Content)> for SavedStack {
    /// Freeze the stack against the registry that issued its ID.
    fn from((stack, content): (ItemStack, &Content)) -> Self {
        let def = content
            .items
            .def(stack.item)
            .expect("registered runtime item");
        // Keep age with the saved code across registry changes.
        Self::builder()
            .item(def.code.clone())
            .count(stack.count)
            .durability(stack.durability)
            .spoil(stack.spoil)
            .build()
    }
}

impl SavedStack {
    /// Discard only the missing item so removed packs cannot invalidate an entire save.
    pub fn resolve(self, content: &Content) -> Option<ItemStack> {
        let Some(item) = content.items.id(&self.item) else {
            tracing::warn!("dropping unknown saved item {}", self.item);
            return None;
        };
        // Reconcile age with the current pack if the item changed food status.
        let def = content
            .items
            .def(item)
            .expect("saved code resolved to a registered item");
        Some(
            ItemStack::builder()
                .item(item)
                .count(self.count)
                .durability(self.durability)
                .spoil(def.food.map(|_| self.spoil.unwrap_or_default()))
                .build(),
        )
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

impl From<Slot> for Outcome {
    /// A stack taken out of the inventory always enters the world.
    fn from(stack: Slot) -> Self {
        stack.map_or(Self::Unchanged, |stack| Self::Thrown(vec![stack]))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Reject(pub &'static str);

impl ItemStack {
    /// Initialize harvests, crafted items and creative picks with full wear and zero food age.
    pub fn fresh(item: ItemId, count: u16, content: &Content) -> Slot {
        let def = content.items.def(item)?;
        Some(
            ItemStack::builder()
                .item(item)
                .count(count)
                .durability(def.tool.map(|tool| tool.durability))
                .spoil(def.food.map(|_| 0))
                .build(),
        )
    }

    /// Only stacks with identical remaining wear can share a slot.
    pub fn compatible(&self, other: &Self) -> bool {
        self.item == other.item && self.durability == other.durability
    }

    /// Merge up to the limit, returning the amount the caller must remove from the donor.
    pub fn merge_from(&mut self, donor: Self, limit: u16) -> u16 {
        if !self.compatible(&donor) {
            return 0;
        }
        let moved = donor.count.min(limit.saturating_sub(self.count));
        if moved == 0 {
            return 0;
        }
        // Weight only transferred units. Widen before multiplying and floor just once.
        if self.spoil.is_some() || donor.spoil.is_some() {
            let total = u64::from(self.spoil.unwrap_or_default())
                * u64::from(self.count)
                + u64::from(donor.spoil.unwrap_or_default()) * u64::from(moved);
            self.spoil = Some((total / u64::from(self.count + moved)) as u32);
        }
        self.count += moved;
        moved
    }

    /// Fill an empty slot or use the same weighted merge as ground drops.
    fn put(mut self, slot: &mut Slot, limit: u16) -> u16 {
        if let Some(other) = slot {
            return other.merge_from(self, limit);
        }
        self.count = self.count.min(limit);
        if self.count > 0 {
            *slot = Some(self);
        }
        self.count
    }

    /// Remove up to the requested amount and clear the exhausted slot.
    fn take(slot: &mut Slot, amount: u16) -> Slot {
        let stack = slot.as_mut()?;
        let count = amount.min(stack.count);
        if count == 0 {
            return None;
        }
        stack.count -= count;
        // Splitting preserves wear and age on both portions.
        let mut taken = *stack;
        taken.count = count;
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
        // Producers initialize food age, so storage only transfers or merges it.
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
    /// Visit every stored slot, including transient crafting and cursor stacks.
    pub fn slots_mut(&mut self) -> impl Iterator<Item = &mut Slot> {
        self.hotbar
            .iter_mut()
            .chain(&mut self.backpack)
            .chain(&mut self.craft)
            .chain([&mut self.cursor])
    }

    /// Apply a request while no chest is open.
    pub fn apply(
        &mut self,
        action: &InventoryAction,
        ctx: &ItemContext<'_>,
    ) -> Result<Outcome, Reject> {
        ContainerMenu {
            inventory: self,
            chest: None,
            ctx,
        }
        .apply(action)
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
        // Placement alone is free in creative mode.
        ctx.mode == GameMode::Creative || self.take_selected().is_some()
    }

    /// Remove one held item even in creative mode and preserve its current freshness.
    pub fn take_selected(&mut self) -> Slot {
        self.hotbar
            .get_mut(usize::from(self.selected))
            .and_then(|slot| ItemStack::take(slot, 1))
    }

    /// Spend one use on the selected stack; the caller checks BlockDef::wears first.
    pub fn damage_selected(&mut self) {
        if let Some(slot) = self.hotbar.get_mut(usize::from(self.selected)) {
            slot.take_if(ItemStack::damage);
        }
    }
}
