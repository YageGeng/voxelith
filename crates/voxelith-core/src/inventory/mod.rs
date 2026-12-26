//! Shared inventory transitions for client prediction and server validation.
mod craft;
mod menu;
mod mining;
mod spoil;

use std::time::Duration;

use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    BlockPos, Container, Content, FireState, FoodDef, ItemId, ItemRegistry,
    ToolKind, WeaponDef,
};

pub use menu::ContainerMenu;
pub use mining::MiningTool;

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

/// Capture the exact hand at the time of an action, even if selection changes in transit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HeldSlot {
    Hotbar(u8),
    Offhand,
    /// The basket on the back can only be put down, together with its contents.
    Basket,
}

/// A bite follows an item type, while the others bind one specific tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UseAction {
    Eat(ItemId),
    Ignite {
        pos: BlockPos,
        drill: ItemStack,
    },
    /// Aim with this weapon, which then leaves the hand.
    Throw(ItemStack),
}

impl UseAction {
    /// Time every hold identically for prediction and completion.
    pub fn duration(self) -> Duration {
        match self {
            Self::Eat(_) => FoodDef::BITE_DURATION,
            Self::Ignite { .. } => FireState::IGNITE_DURATION,
            Self::Throw(_) => WeaponDef::AIM_DURATION,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlotRef {
    Hotbar(u8),
    Backpack(u8),
    Craft(u8),
    CraftOutput,
    /// A cell of the chest this player has open.
    Chest(u8),
    /// Always accessible, including when a chest covers the crafting grid.
    Offhand,
    /// The only cell that holds a basket.
    Basket,
    /// A cell inside the basket on the back.
    BasketCell(u8),
}

impl From<HeldSlot> for SlotRef {
    /// Route hand swaps through the same checked cells as other menu actions.
    fn from(hand: HeldSlot) -> Self {
        match hand {
            HeldSlot::Hotbar(index) => Self::Hotbar(index),
            HeldSlot::Offhand => Self::Offhand,
            HeldSlot::Basket => Self::Basket,
        }
    }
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
    /// Number keys and off-hand swaps use the same exchange rules.
    Swap {
        slot: SlotRef,
        with: HeldSlot,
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

    /// Tell whether the action makes something, which leaves its tools in the grid.
    pub fn crafts(&self) -> bool {
        matches!(
            self,
            Self::Click { slot, .. }
            | Self::QuickMoveAll { slot, .. }
            | Self::Swap { slot, .. }
            | Self::Throw { slot, .. }
                if *slot == SlotRef::CraftOutput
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

/// What its owner should know about a tool after some work with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Wear {
    /// This very work left the tool with few uses.
    Low(ItemId),
    Broken(ItemId),
}

impl Wear {
    /// Compare a cell before and after the work that was done with the tool in it.
    pub fn between(
        before: Slot,
        after: Slot,
        items: &ItemRegistry,
    ) -> Option<Self> {
        let before = before?;
        let tool = items.def(before.item)?.tool?;
        let Some(after) = after else {
            return Some(Self::Broken(before.item));
        };
        let low = !tool.is_low(before.durability?);
        (low && tool.is_low(after.durability?))
            .then_some(Self::Low(before.item))
    }
}

/// The contents of one chest.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct ChestSlots(pub [Option<ItemStack>; ChestSlots::LEN]);

impl ChestSlots {
    pub const LEN: usize = 27;

    /// Lend only the slots that a container offers. Without one there are none.
    pub fn offered(
        &mut self,
        container: Option<Container>,
    ) -> &mut [Option<ItemStack>] {
        Container::lend(container, &mut self.0)
    }

    /// Count everything that can spoil.
    pub fn food(&self) -> u32 {
        let stacks = self.0.iter().flatten();
        let food = stacks.filter(|stack| stack.spoil.is_some());
        food.map(|stack| u32::from(stack.count)).sum()
    }
}

impl Container {
    /// Cut a list of slots down to those that a container offers.
    fn lend(container: Option<Self>, slots: &mut [Slot]) -> &mut [Slot] {
        let count = container.map_or(0, |container| container.slots);
        slots.split_at_mut(usize::from(count).min(slots.len())).0
    }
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
        // Pack edits can change food or tool status and lower maximum durability.
        let def = content
            .items
            .def(item)
            .expect("saved code resolved to a registered item");
        Some(
            ItemStack::builder()
                .item(item)
                .count(self.count)
                .durability(def.tool.map(|tool| {
                    let max = tool.durability;
                    self.durability.unwrap_or(max).min(max)
                }))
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
    #[builder(default)]
    pub offhand: Option<S>,
    /// The basket on the back, and the slots that it adds.
    #[builder(default)]
    pub basket: Option<S>,
    #[builder(default)]
    pub bag: [Option<S>; Container::CARRIED_SLOTS],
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
            // Save and resolve the off-hand by code just like the selected stack.
            .offhand(map(self.offhand))
            .basket(map(self.basket))
            .bag(self.bag.map(map))
            .selected(self.selected)
            .build()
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
    /// Resolve the saved codes against the current session's content.
    pub fn resolve(self, content: &Content) -> Inventory {
        self.map_stacks(|stack| stack.resolve(content))
    }
}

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

    /// Name the kind of tool in this stack unless it is worn out.
    pub fn usable_tool(&self, items: &ItemRegistry) -> Option<ToolKind> {
        self.durability.filter(|&uses| uses > 0)?;
        Some(items.def(self.item)?.tool?.kind)
    }

    /// Find the weapon in this stack unless it is worn out.
    pub fn usable_weapon(&self, items: &ItemRegistry) -> Option<WeaponDef> {
        self.usable_tool(items)?;
        items.def(self.item)?.weapon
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

    /// Spend one use and tell whether the tool broke.
    pub fn damage(&mut self) -> bool {
        let Some(uses) = &mut self.durability else {
            return false;
        };
        *uses = uses.saturating_sub(1);
        *uses == 0
    }
}

impl ItemStack {
    /// Merge across all destinations before opening any new stacks.
    fn store<const N: usize>(
        mut self,
        mut groups: [&mut [Slot]; N],
        content: &Content,
    ) -> Slot {
        if self.count == 0 {
            return None;
        }
        // Baskets never go into storage, only onto the back.
        let Some(def) = content
            .items
            .def(self.item)
            .filter(|_| content.carrier(self.item).is_none())
        else {
            return Some(self);
        };
        // Producers initialize food age, so storage only transfers or merges it.
        for empty in [false, true] {
            for slot in groups.iter_mut().flat_map(|group| group.iter_mut()) {
                if slot.is_none() != empty {
                    continue;
                }
                self.count -= self.put(slot, def.max_stack);
                if self.count == 0 {
                    return None;
                }
            }
        }
        Some(self)
    }
}

impl Inventory {
    /// Age and drop every stack, including the off-hand and transient slots.
    pub fn slots_mut(&mut self) -> impl Iterator<Item = &mut Slot> {
        self.hotbar
            .iter_mut()
            .chain(&mut self.backpack)
            .chain(&mut self.craft)
            .chain([&mut self.cursor, &mut self.offhand, &mut self.basket])
            .chain(&mut self.bag)
    }

    /// Look at every stack a player carries, in the same order.
    pub fn stacks(&self) -> impl Iterator<Item = &ItemStack> {
        self.hotbar
            .iter()
            .chain(&self.backpack)
            .chain(&self.craft)
            .chain([&self.cursor, &self.offhand, &self.basket])
            .chain(&self.bag)
            .flatten()
    }

    /// Pickups may fill or merge into storage, never the explicitly equipped off-hand.
    ///
    /// A basket goes onto the back instead, and its slots are the last to fill.
    pub fn insert(&mut self, stack: ItemStack, content: &Content) -> Slot {
        if content.carrier(stack.item).is_some() {
            return self.wear(stack, content);
        }
        let bag = Container::lend(self.bag_layout(content), &mut self.bag);
        stack.store([&mut self.hotbar, &mut self.backpack, bag], content)
    }

    /// Tell how many slots the basket on the back adds, if there is one.
    pub fn bag_layout(&self, content: &Content) -> Option<Container> {
        content.carrier(self.basket?.item)
    }

    /// Report whether an item is one basket too many.
    ///
    /// A player carries one at the most, either on the back or in the hand.
    fn overloads(&self, item: ItemId, content: &Content) -> bool {
        let basket = |item| content.carrier(item).is_some();
        let carried = [self.basket, self.cursor].into_iter().flatten();
        basket(item) && carried.into_iter().any(|stack| basket(stack.item))
    }

    /// Check for an empty back and for no other basket in the hand.
    fn can_wear(&self, item: ItemId, content: &Content) -> bool {
        self.basket.is_none() && !self.overloads(item, content)
    }

    /// Put one basket onto the back, and return all that are too many.
    fn wear(&mut self, baskets: ItemStack, content: &Content) -> Slot {
        let mut rest = Some(baskets);
        if self.can_wear(baskets.item, content) {
            self.basket = ItemStack::take(&mut rest, 1);
        }
        rest
    }

    /// Take a basket onto the back with everything in it, or leave all as it is.
    ///
    /// There may be a basket already, or more in this one than it has slots for, or
    /// another basket among it.
    pub fn load(
        &mut self,
        basket: ItemStack,
        contents: &ChestSlots,
        content: &Content,
    ) -> bool {
        let slots = content.carrier(basket.item).map_or(0, |bag| bag.slots);
        let beyond = contents.0.iter().skip(slots.into());
        let nested = |stack: &ItemStack| content.carrier(stack.item).is_some();
        // A changed pack can leave contents behind without their basket, or turn some of
        // them into baskets.
        if self.bag.iter().chain(beyond).any(Option::is_some)
            || contents.0.iter().flatten().any(nested)
            || !self.can_wear(basket.item, content)
        {
            return false;
        }
        self.basket = Some(basket);
        for (slot, stack) in self.bag.iter_mut().zip(contents.0) {
            *slot = stack;
        }
        true
    }

    /// Take the basket off the back with everything in it, to put both down as a block.
    pub fn unload(&mut self) -> Option<ChestSlots> {
        self.basket.take()?;
        let mut contents = ChestSlots::default();
        for (slot, stack) in contents.0.iter_mut().zip(&mut self.bag) {
            *slot = stack.take();
        }
        Some(contents)
    }

    /// Capture the selected cell without changing the identity of earlier requests.
    pub fn main_hand(&self) -> HeldSlot {
        HeldSlot::Hotbar(self.selected)
    }

    /// Only the current hotbar selection and the off-hand may interact or start a hold.
    pub fn wields(&self, slot: HeldSlot) -> bool {
        match slot {
            HeldSlot::Hotbar(i) => {
                i == self.selected && usize::from(i) < self.hotbar.len()
            },
            HeldSlot::Offhand => true,
            HeldSlot::Basket => false,
        }
    }

    /// Keep prediction and server timing bound to the same wielded item after each edit.
    pub fn still_holds(&self, slot: HeldSlot, action: UseAction) -> bool {
        self.wields(slot)
            && self.held(slot).is_some_and(|stack| match action {
                // Pickups and spoilage can change the count and age between bites.
                UseAction::Eat(item) => stack.item == item && stack.count > 0,
                UseAction::Ignite { drill: tool, .. }
                | UseAction::Throw(tool) => *stack == tool,
            })
    }

    /// Read a named hand without redirecting delayed placements to the new selection.
    pub fn held(&self, slot: HeldSlot) -> Option<&ItemStack> {
        match slot {
            HeldSlot::Hotbar(i) => self.hotbar.get(usize::from(i))?.as_ref(),
            HeldSlot::Offhand => self.offhand.as_ref(),
            HeldSlot::Basket => self.basket.as_ref(),
        }
    }

    /// Distinguish invalid hotbar indices from valid empty cells for all hand mutations.
    ///
    /// The basket leaves the back only as a whole, through `unload`.
    fn held_cell_mut(&mut self, slot: HeldSlot) -> Option<&mut Slot> {
        match slot {
            HeldSlot::Hotbar(i) => self.hotbar.get_mut(usize::from(i)),
            HeldSlot::Offhand => Some(&mut self.offhand),
            HeldSlot::Basket => None,
        }
    }

    /// Remove one item from the requested hand while preserving its freshness.
    pub fn take_held(&mut self, slot: HeldSlot) -> Slot {
        self.take_held_count(slot, 1)
    }

    /// Charge a whole rack transfer to one hand using the usual stack split rules.
    pub fn take_held_count(&mut self, slot: HeldSlot, count: u16) -> Slot {
        ItemStack::take(self.held_cell_mut(slot)?, count)
    }

    /// Apply wear to the tool that performed the action and remove it when broken.
    pub fn damage_held(&mut self, slot: HeldSlot) {
        if let Some(slot) = self.held_cell_mut(slot) {
            slot.take_if(ItemStack::damage);
        }
    }
}
