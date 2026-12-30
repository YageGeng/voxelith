//! Shared inventory transitions for client prediction and server validation.
mod area;
mod craft;
mod menu;
mod mining;
mod spoil;

use std::time::Duration;

use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    Armor, BlockId, BlockPos, BlockRole, BowDef, Container, Content, FireState,
    FoodDef, Force, GarmentSlot, Gear, Hot, ItemId, ItemRegistry, Lighter,
    Load, Pot, ProcessId, Quality, ToolKind, WeaponDef, content::Quotable,
};

use area::Area;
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
    /// What went into a meal, from which its name and its value follow.
    #[builder(default)]
    pub meal: Option<Meal>,
    #[builder(default)]
    pub quality: Quality,
    /// Fresh out of a fire. It can have become cold since then.
    #[builder(default)]
    pub hot: Option<Hot>,
    /// The metal in a crucible, or the shape of a piece on its way to something else.
    #[builder(default)]
    pub load: Option<Load<ItemId>>,
    /// How often somebody has repaired it, which leaves a little less each time.
    #[builder(default)]
    pub mends: u8,
}

/// What is in a bowl or a crock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meal<I = ItemId> {
    /// The ingredients, first the two of the base and then the extras.
    pub items: [Option<I>; Pot::SLOTS],
    /// How many times it feeds somebody. A bowl always holds one portion.
    pub portions: u8,
}

impl<I> Meal<I> {
    /// Translate every ingredient. One that nobody knows any more leaves a gap.
    fn map<T>(self, mut convert: impl FnMut(I) -> Option<T>) -> Meal<T> {
        Meal {
            items: self.items.map(|item| convert(item?)),
            portions: self.portions,
        }
    }
}

impl From<&[Slot; Pot::SLOTS]> for Meal {
    /// Forget the order of the slots, so that the same ingredients make the same meal.
    fn from(slots: &[Slot; Pot::SLOTS]) -> Self {
        let mut items = slots.map(|slot| Some(slot?.item));
        let (base, extras) = items.split_at_mut(2);
        for part in [base, extras] {
            part.sort_unstable_by_key(|item| {
                (item.is_none(), item.map(|item| item.0))
            });
        }
        Self { items, portions: 1 }
    }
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
    /// Draw this bow, and shoot on the release instead of after some time.
    Draw(ItemStack),
    /// Cut up the carcass in sight with this knife.
    Butcher(ItemStack),
    /// Tie the animal in sight to this rope.
    Tether(ItemStack),
    /// Milk the animal in sight into this kind of vessel.
    Milk(ItemId),
    /// Take the wool off the animal in sight with these shears.
    Shear(ItemStack),
    /// Hang this kind of bell on the animal in sight.
    Hang(ItemId),
    /// Work on this kind of item at a station.
    Process {
        pos: BlockPos,
        item: ItemId,
        /// Goes on while a chain turns into its next block, but with nothing else.
        process: ProcessId,
        duration: Duration,
    },
    /// Pour the metal in this crucible into a mould.
    Pour {
        pos: BlockPos,
        crucible: ItemStack,
    },
    /// Repair this tool or armor on an anvil.
    Mend {
        pos: BlockPos,
        worn: ItemStack,
        /// What the other hand works with.
        hammer: ItemId,
    },
    /// Wash what is in this pan, and fill it again and again from the bags.
    Pan {
        pan: ItemStack,
        stretch: Duration,
    },
}

impl Quotable for UseAction {
    /// Tell how long the work on an animal takes.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "butchers" => Self::BUTCHERING.as_secs_f64(),
            "milks" => Self::MILKING.as_secs_f64(),
            "shears" => Self::SHEARING.as_secs_f64(),
            "pours" => Self::POURING.as_secs_f64(),
            "mends" => Self::MENDING.as_secs_f64(),
            _ => return None,
        })
    }
}

impl UseAction {
    /// How long a knife takes to get through a carcass.
    pub const BUTCHERING: Duration = Duration::from_millis(2500);
    pub const TETHERING: Duration = Duration::from_millis(1000);
    pub const MILKING: Duration = Duration::from_millis(2000);
    pub const SHEARING: Duration = Duration::from_millis(3000);
    pub const HANGING: Duration = Duration::from_millis(500);
    pub const POURING: Duration = Duration::from_millis(1000);
    pub const MENDING: Duration = Duration::from_millis(2000);

    /// Tell what a hand with this stack does to an animal in sight.
    pub fn handling(stack: &ItemStack, content: &Content) -> Option<Self> {
        match stack.usable_tool(&content.items) {
            Some(ToolKind::Knife) => Some(Self::Butcher(*stack)),
            Some(ToolKind::Rope) => Some(Self::Tether(*stack)),
            Some(ToolKind::Shears) => Some(Self::Shear(*stack)),
            _ if content.animals.is_bell(stack.item) => {
                Some(Self::Hang(stack.item))
            },
            _ => content
                .animals
                .is_milked_into(stack.item)
                .then_some(Self::Milk(stack.item)),
        }
    }

    /// Choose what a hand goes on doing with this stack while the button stays down, when
    /// it is not about a block.
    ///
    /// Both ends of a session take the order from here. Whether an animal or an arrow is
    /// there for it is another question.
    pub fn bare(
        stack: &ItemStack,
        hungry: bool,
        content: &Content,
    ) -> Option<Self> {
        if let Some(work) = Self::handling(stack, content) {
            return Some(work);
        }
        // Grain needs a pot, so it is nothing to bite into.
        let def = content.items.def(stack.item)?;
        if hungry && def.edible().is_some() {
            return Some(Self::Eat(stack.item));
        }
        if let Some((_, pan)) = content.items.pan(stack.item) {
            let stretch = pan.stretch;
            return Some(Self::Pan {
                pan: *stack,
                stretch,
            });
        }
        match stack.usable_gear(&content.items)? {
            Gear::Spear(_) => Some(Self::Throw(*stack)),
            Gear::Bow { .. } => Some(Self::Draw(*stack)),
            _ => None,
        }
    }

    /// Choose what a hand goes on doing with this stack at a block, whatever state a fire
    /// or a kiln there is in. The other hand can have to help.
    pub fn at(
        pos: BlockPos,
        block: BlockId,
        (stack, other): (&ItemStack, Option<&ItemStack>),
        content: &Content,
    ) -> Option<Self> {
        match content.role(block) {
            BlockRole::Hearth(..) | BlockRole::Kiln | BlockRole::Pile => {
                match content.fire?.lighter(stack, &content.items)? {
                    Lighter::Drill(drill) => Some(Self::Ignite { pos, drill }),
                    // A torch needs no time.
                    Lighter::Torch => None,
                }
            },
            BlockRole::Station => {
                let processing = &content.processing;
                let process =
                    processing.find(block, Some(stack), &content.items)?;
                Some(process.hold(pos, stack.item))
            },
            BlockRole::Mould => {
                let crucible = *stack;
                crucible.blend().map(|_| Self::Pour { pos, crucible })
            },
            BlockRole::Anvil => {
                let (worn, hammer) = (*stack, other?.item);
                worn.mended(content)
                    .map(|_| Self::Mend { pos, worn, hammer })
            },
            BlockRole::Berries
            | BlockRole::Harvest
            | BlockRole::Trap(_)
            | BlockRole::Bed
            | BlockRole::Sign
            | BlockRole::Trader
            | BlockRole::Door
            | BlockRole::Container
            | BlockRole::Pot
            | BlockRole::Blank
            | BlockRole::Field
            | BlockRole::Ground
            | BlockRole::Hive
            | BlockRole::Cutting
            | BlockRole::Column
            | BlockRole::Rope
            | BlockRole::Plain => None,
        }
    }

    /// Name the block that it is about, if there is one.
    pub fn target(self) -> Option<BlockPos> {
        match self {
            Self::Ignite { pos, .. }
            | Self::Process { pos, .. }
            | Self::Mend { pos, .. }
            | Self::Pour { pos, .. } => Some(pos),
            Self::Eat(_)
            | Self::Throw(_)
            | Self::Draw(_)
            | Self::Butcher(_)
            | Self::Tether(_)
            | Self::Milk(_)
            | Self::Shear(_)
            | Self::Hang(_)
            | Self::Pan { .. } => None,
        }
    }

    /// Tell whether it needs an animal in sight, dead or alive.
    pub fn needs_animal(self) -> bool {
        matches!(
            self,
            Self::Butcher(_)
                | Self::Tether(_)
                | Self::Milk(_)
                | Self::Shear(_)
                | Self::Hang(_)
        )
    }

    /// Time every hold identically for prediction and completion.
    pub fn duration(self) -> Duration {
        match self {
            Self::Eat(_) => FoodDef::BITE_DURATION,
            Self::Ignite { .. } => FireState::IGNITE_DURATION,
            Self::Throw(_) => WeaponDef::AIM_DURATION,
            // The release ends it, not the time.
            Self::Draw(_) => Duration::MAX,
            Self::Butcher(_) => Self::BUTCHERING,
            Self::Tether(_) => Self::TETHERING,
            Self::Milk(_) => Self::MILKING,
            Self::Shear(_) => Self::SHEARING,
            Self::Hang(_) => Self::HANGING,
            Self::Process { duration, .. } => duration,
            Self::Pour { .. } => Self::POURING,
            Self::Mend { .. } => Self::MENDING,
            Self::Pan { stretch, .. } => stretch,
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
    /// Something to wear, by the order of [`crate::GarmentSlot`].
    Garment(u8),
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

    /// Report whether arms that already carry an animal have to refuse the action.
    pub fn needs_hands(&self) -> bool {
        !matches!(self, Self::Select(_) | Self::Close)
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

/// A blow with a weapon, teeth or hooves, before anything softens it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blow {
    pub force: Force,
    /// It comes from where a shield can be.
    pub front: bool,
    /// The player crouches behind the shield.
    pub raised: bool,
}

/// What its owner should know about a tool after some work with it, or about a garment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Wear {
    /// This very work or hour left it with little of its life.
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
        let def = items.def(before.item)?;
        def.durability()?;
        let Some(after) = after else {
            return Some(Self::Broken(before.item));
        };
        let news = !def.is_low(&before) && def.is_low(&after);
        news.then_some(Self::Low(before.item))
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

    /// Tell whether somebody has put food into any slot, even in exchange for other food.
    pub fn gained_food(&self, before: &Self) -> bool {
        // Pots with the same meal differ only in their portions.
        let kind = |it: &ItemStack| (it.item, it.meal.map(|meal| meal.items));
        let amount = |it: &ItemStack| {
            let portions = it.meal.map_or(1, |meal| meal.portions);
            u32::from(it.count) * u32::from(portions)
        };
        self.0.iter().zip(before.0).any(|(now, before)| {
            now.is_some_and(|now| {
                now.spoil.is_some()
                    && before.is_none_or(|it| {
                        kind(&it) != kind(&now) || amount(&it) < amount(&now)
                    })
            })
        })
    }
}

impl From<[Slot; Pot::SLOTS]> for ChestSlots {
    /// Show a pot on the screen of a chest.
    fn from(pot: [Slot; Pot::SLOTS]) -> Self {
        let mut slots = Self::default();
        slots.0[..Pot::SLOTS].copy_from_slice(&pot);
        slots
    }
}

impl Container {
    /// Describe a pot on a fire pit, which is no block of its own.
    pub fn pot(slots: u8) -> Self {
        Self::builder().slots(slots).build()
    }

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
    /// The codes of the ingredients of a meal.
    #[builder(default)]
    pub meal: Option<Meal<String>>,
    #[builder(default)]
    pub quality: Quality,
    #[builder(default)]
    pub hot: Option<Hot>,
    /// With codes in place of all items.
    #[builder(default)]
    pub load: Option<Load<String>>,
    #[builder(default)]
    pub mends: u8,
}

impl From<(ItemStack, &Content)> for SavedStack {
    /// Freeze the stack against the registry that issued its ID.
    fn from((stack, content): (ItemStack, &Content)) -> Self {
        let code = |item| {
            let def = content.items.def(item).expect("registered runtime item");
            def.code.clone()
        };
        // Keep age with the saved code across registry changes.
        Self::builder()
            .item(code(stack.item))
            .count(stack.count)
            .durability(stack.durability)
            .spoil(stack.spoil)
            .meal(stack.meal.map(|meal| meal.map(|item| Some(code(item)))))
            .quality(stack.quality)
            .hot(stack.hot)
            .load(stack.load.and_then(|it| it.map(|item| Some(code(item)))))
            .mends(stack.mends)
            .build()
    }
}

impl SavedStack {
    /// Refuse a stack without anything in it, and a meal that no vessel holds. A pack can
    /// change the size of a stack, so any other count is only too many for one slot.
    pub(crate) fn is_valid(&self) -> bool {
        let portions = |meal: &Meal<String>| {
            (1..=Pot::PORTIONS).contains(&meal.portions.into())
        };
        self.count > 0 && self.meal.as_ref().is_none_or(portions)
    }

    /// Discard only the missing item so removed packs cannot invalidate an entire save.
    pub fn resolve(self, content: &Content) -> Option<ItemStack> {
        if self.count == 0 {
            tracing::warn!("dropping an empty saved stack of {}", self.item);
            return None;
        }
        let Some(item) = content.items.id(&self.item) else {
            tracing::warn!("dropping unknown saved item {}", self.item);
            return None;
        };
        // Pack edits can change food or tool status and lower maximum durability.
        let def = content
            .items
            .def(item)
            .expect("saved code resolved to a registered item");
        // Nothing is left in a pan that has been washed out.
        let washed = def.panful.as_ref().filter(|_| self.durability == Some(0));
        if let Some(pan) = washed {
            return Some(
                ItemStack::builder().item(pan.leaves).count(1).build(),
            );
        }
        let is_meal = def.food.as_ref().is_some_and(FoodDef::is_meal);
        if is_meal && self.meal.is_none() {
            tracing::warn!(
                "dropping a saved {} without any ingredients",
                self.item
            );
            return None;
        }
        let meal = self.meal.filter(|_| is_meal).map(|meal| {
            meal.map(|code| {
                let item = content.items.id(&code);
                if item.is_none() {
                    tracing::warn!(
                        "a saved {} lost its unknown ingredient {code}",
                        self.item
                    );
                }
                item
            })
        });
        let load = self.load.and_then(|load| {
            Some(load)
                .filter(Load::is_valid)
                .and_then(|load| load.map(|code| content.items.id(&code)))
                .filter(|load| load.fits(item, self.count, content))
                .or_else(|| {
                    tracing::warn!(
                        "a saved {} lost metal that it cannot have",
                        self.item
                    );
                    None
                })
        });
        // Only wear and repairs together tell how much is left.
        let mends = def.patch().map_or(0, |_| self.mends);
        let most = def.lasts(self.quality);
        let most = most.map(|new| ItemStack::worn_down(new, mends));
        if most == Some(0) {
            tracing::warn!(
                "dropping a saved {} after too many repairs",
                self.item
            );
            return None;
        }
        Some(
            ItemStack::builder()
                .item(item)
                .count(self.count)
                .durability(
                    most.map(|max| self.durability.unwrap_or(max).min(max)),
                )
                .mends(mends)
                .spoil(def.food.map(|_| self.spoil.unwrap_or_default()))
                .meal(meal)
                .quality(self.quality)
                .hot(self.hot)
                .load(load)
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
    /// What the player wears, by the order of [`GarmentSlot`].
    #[builder(default)]
    pub garments: [Option<S>; GarmentSlot::ALL.len()],
}

impl Inventory {
    /// Forget the heat of everything that has lost it, so that it stacks again. Tells whether
    /// there was any.
    pub fn cool(&mut self, hours: f64) -> bool {
        let mut cooled = false;
        for stack in self.slots_mut().flatten() {
            cooled |= stack.cool(hours);
        }
        cooled
    }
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
        mut self,
        convert: impl Fn(S) -> Option<T>,
    ) -> InventoryData<T> {
        let mut mapped =
            InventoryData::builder().selected(self.selected).build();
        for (from, to) in self.slots_mut().zip(mapped.slots_mut()) {
            *to = from.take().and_then(&convert);
        }
        mapped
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
    /// Refuse a damaged file before any slot of it counts.
    pub fn is_valid(&self) -> bool {
        usize::from(self.selected) < self.hotbar.len()
            && self.stacks().all(SavedStack::is_valid)
    }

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
                .durability(def.durability())
                .spoil(def.food.map(|_| 0))
                .build(),
        )
    }

    /// Turn a new thing into one of this quality, which gives a tool a longer life.
    pub fn of_quality(mut self, quality: Quality, content: &Content) -> Self {
        let def = content.items.def(self.item);
        self.durability = def.and_then(|def| def.lasts(quality));
        self.quality = quality;
        self
    }

    /// Find out what this does as armor.
    fn armor(&self, content: &Content) -> Option<Armor> {
        content.items.def(self.item)?.garment.as_ref()?.armor
    }

    /// Lend what this tool is good for, unless it is worn out.
    pub fn usable_gear<'a>(&self, items: &'a ItemRegistry) -> Option<&'a Gear> {
        self.durability.filter(|&uses| uses > 0)?;
        items.def(self.item)?.gear()
    }

    /// Name the kind of tool in this stack unless it is worn out.
    pub fn usable_tool(&self, items: &ItemRegistry) -> Option<ToolKind> {
        self.usable_gear(items).map(Gear::kind)
    }

    /// Only stacks with identical remaining wear can share a slot. Meals also need the
    /// same ingredients and the same age, so that no fresh one saves an old one, and hot
    /// metal the same heat.
    pub fn compatible(&self, other: &Self) -> bool {
        self.item == other.item
            && self.durability == other.durability
            && self.meal == other.meal
            && self.quality == other.quality
            && self.hot == other.hot
            && self.load == other.load
            && self.mends == other.mends
            && (self.meal.is_none() || self.spoil == other.spoil)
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
    /// Merge across all destinations before opening any new stacks. No cell gets more than
    /// the room there, which goes by the numbers of the group and the cell.
    fn store(
        mut self,
        groups: &mut [&mut [Slot]],
        room: impl Fn(usize, usize) -> u16,
    ) -> Slot {
        if self.count == 0 {
            return None;
        }
        // Producers initialize food age, so storage only transfers or merges it.
        for empty in [false, true] {
            for (i, group) in groups.iter_mut().enumerate() {
                for (j, slot) in group.iter_mut().enumerate() {
                    if slot.is_none() != empty {
                        continue;
                    }
                    self.count -= self.put(slot, room(i, j));
                    if self.count == 0 {
                        return None;
                    }
                }
            }
        }
        Some(self)
    }
}

impl Inventory {
    /// Pickups may fill or merge into storage, never the explicitly equipped off-hand.
    ///
    /// A basket goes onto the back instead, and its slots are the last to fill.
    pub fn insert(&mut self, stack: ItemStack, content: &Content) -> Slot {
        if content.carrier(stack.item).is_some() {
            return self.wear(stack, content);
        }
        let mut menu = ContainerMenu::builder()
            .inventory(self)
            .content(content)
            .build();
        menu.store(Area::CraftOutput, stack)
    }

    /// Add up the degrees by which the clothes warm the player.
    pub fn warmth(&self, content: &Content) -> f32 {
        let worn = self.garments.iter().flatten().filter_map(|stack| {
            let garment = content.items.def(stack.item)?.garment.as_ref()?;
            Some(garment.warmth(stack.durability?))
        });
        // An empty sum would be a negative zero.
        worn.fold(0., |sum, warmth| sum + warmth)
    }

    /// Find out what the armor on the body does.
    pub fn armor(&self, content: &Content) -> Option<Armor> {
        let worn = self.garments.get(GarmentSlot::Armor.index())?;
        worn.as_ref()?.armor(content)
    }

    /// Tell which part of the usual speed is left under the weight of the armor.
    pub fn pace(&self, content: &Content) -> f64 {
        1. - self.armor(content).map_or(0., |it| it.slows.into())
    }

    /// Weaken a blow first by the shield in the off-hand and then by the armour, which both
    /// wear down. Returns the rest, and whether the shield has met it.
    pub fn parry(&mut self, blow: Blow, content: &Content) -> (f32, bool) {
        let Blow {
            force: Force { mut damage, level },
            front,
            raised,
        } = blow;
        let shield =
            self.offhand.filter(|_| front).and_then(|stack| {
                match stack.usable_gear(&content.items) {
                    Some(Gear::Shield(shield)) => Some(*shield),
                    _ => None,
                }
            });
        if let Some(shield) = shield {
            let stops = if raised {
                shield.raised
            } else {
                shield.lowered
            };
            damage = (damage - stops).max(0.);
            self.damage_held(HeldSlot::Offhand);
        }
        if damage > 0.
            && let Some(cell) =
                self.garments.get_mut(GarmentSlot::Armor.index())
            && let Some(armor) = cell.and_then(|it| it.armor(content))
        {
            damage = armor.soften(Force { damage, level });
            cell.take_if(ItemStack::damage);
        }
        (damage, shield.is_some())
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

    /// Tell whether the hands can take something at this world hour. Without tongs, only what
    /// is not too hot.
    pub fn can_touch(
        &self,
        stack: &ItemStack,
        hours: f64,
        items: &ItemRegistry,
    ) -> bool {
        stack.degrees(hours) <= Hot::TOUCH || self.has_tongs(items)
    }

    /// Capture the selected cell without changing the identity of earlier requests.
    pub fn main_hand(&self) -> HeldSlot {
        HeldSlot::Hotbar(self.selected)
    }

    /// Find what goes on the hook of the next cast, which only the other hand gives.
    pub fn bait(&self, items: &ItemRegistry) -> Option<ItemId> {
        let item = self.offhand.filter(|stack| stack.count > 0)?.item;
        items.def(item)?.bait.map(|_| item)
    }

    /// Find the fishing rod in the main hand. The other one is for the bait.
    pub fn rod(&self, items: &ItemRegistry) -> Option<&ItemStack> {
        let rod = self.held(self.main_hand())?;
        (rod.usable_tool(items) == Some(ToolKind::Rod)).then_some(rod)
    }

    /// Name both hands in the order in which a click tries them.
    pub fn hands(&self) -> [HeldSlot; 2] {
        [self.main_hand(), HeldSlot::Offhand]
    }

    /// Tell whether both hands are free, as it takes to stroke or lift an animal.
    pub fn is_empty_handed(&self) -> bool {
        self.hands()
            .into_iter()
            .all(|hand| self.held(hand).is_none())
    }

    /// Tell whether a rope is in either hand, without which no animal follows.
    pub fn holds_rope(&self, items: &ItemRegistry) -> bool {
        let held = self.hands().into_iter().filter_map(|it| self.held(it));
        let mut tools = held.map(|stack| stack.usable_tool(items));
        tools.any(|tool| tool == Some(ToolKind::Rope))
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
                UseAction::Eat(item)
                | UseAction::Milk(item)
                | UseAction::Hang(item)
                | UseAction::Process { item, .. } => {
                    stack.item == item && stack.count > 0
                },
                UseAction::Ignite { drill: tool, .. }
                | UseAction::Pour { crucible: tool, .. }
                | UseAction::Throw(tool)
                | UseAction::Draw(tool)
                | UseAction::Butcher(tool)
                | UseAction::Shear(tool)
                | UseAction::Tether(tool) => *stack == tool,
                UseAction::Mend { worn, hammer, .. } => {
                    let other = self.held(self.other_hand(slot));
                    *stack == worn && other.is_some_and(|it| it.item == hammer)
                },
                // The other hand holds on to the rim.
                UseAction::Pan { pan, .. } => {
                    slot == self.main_hand() && *stack == pan
                },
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

    /// Name the hand that is free to help this one.
    pub fn other_hand(&self, slot: HeldSlot) -> HeldSlot {
        match slot {
            HeldSlot::Offhand => self.main_hand(),
            HeldSlot::Hotbar(_) | HeldSlot::Basket => HeldSlot::Offhand,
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

    /// Tell whether the hands and the bags have what an action uses up. That is an arrow for
    /// a bow, and something to wash for an empty pan.
    pub fn feeds(&self, action: UseAction, items: &ItemRegistry) -> bool {
        let mut carried = self
            .hotbar
            .iter()
            .chain([&self.offhand])
            .chain(&self.backpack)
            .chain(&self.bag)
            .flatten();
        match action {
            UseAction::Draw(bow) => match bow.usable_gear(items) {
                Some(Gear::Bow { bow, .. }) => {
                    carried.any(|stack| bow.fits(stack, items))
                },
                _ => false,
            },
            UseAction::Pan { pan, .. } => {
                let empty = items.def(pan.item).and_then(|it| it.pan.as_ref());
                empty.is_none_or(|pan| {
                    carried.any(|stack| pan.filled(stack.item).is_some())
                })
            },
            _ => true,
        }
    }

    /// Fill the empty pan in this hand and return it. The other hand gives first, and then
    /// the bags. Whoever does not pay keeps what went in.
    pub fn fill_pan(
        &mut self,
        slot: HeldSlot,
        pays: bool,
        content: &Content,
    ) -> Slot {
        let empty = self.held(slot)?.item;
        let pan = content.items.def(empty)?.pan.as_ref()?;
        let (full, cell) = [&mut self.offhand]
            .into_iter()
            .chain(&mut self.hotbar)
            .chain(&mut self.backpack)
            .chain(&mut self.bag)
            .find_map(|cell| Some((pan.filled(cell.as_ref()?.item)?, cell)))?;
        let full = ItemStack::fresh(full, 1, content)?;
        if pays {
            ItemStack::take(cell, 1);
        }
        *self.held_cell_mut(slot)? = Some(full);
        Some(full)
    }

    /// Wash away one stretch of what is in the pan in this hand, and return what it holds
    /// from now on. The last one leaves the empty pan.
    pub fn rinse_pan(&mut self, slot: HeldSlot, content: &Content) -> Slot {
        let cell = self.held_cell_mut(slot)?;
        let stack = cell.as_mut()?;
        let load = content.items.def(stack.item)?.panful.as_ref()?;
        if stack.damage() {
            *cell = ItemStack::fresh(load.leaves, 1, content);
        }
        *cell
    }

    /// Take one arrow, first out of the hands and then out of the bags.
    pub fn take_arrow(&mut self, bow: &BowDef, items: &ItemRegistry) -> Slot {
        let cell = self
            .hotbar
            .iter_mut()
            .chain([&mut self.offhand])
            .chain(&mut self.backpack)
            .chain(&mut self.bag)
            .find(|cell| cell.is_some_and(|it| bow.fits(&it, items)))?;
        ItemStack::take(cell, 1)
    }

    /// Remove one item from the requested hand while preserving its freshness.
    pub fn take_held(&mut self, slot: HeldSlot) -> Slot {
        self.take_held_count(slot, 1)
    }

    /// Charge a whole rack transfer to one hand using the usual stack split rules.
    pub fn take_held_count(&mut self, slot: HeldSlot, count: u16) -> Slot {
        ItemStack::take(self.held_cell_mut(slot)?, count)
    }

    /// Change what a hand holds into the same thing in another state.
    pub fn swap_held(&mut self, slot: HeldSlot, stack: ItemStack) {
        if let Some(Some(held)) = self.held_cell_mut(slot) {
            *held = stack;
        }
    }

    /// Turn one item of a hand into another one, and return that if there is no room.
    ///
    /// It stays in the hand unless more of the old items are there. An empty hand gets
    /// nothing, because nothing pays for the new item.
    pub fn exchange(
        &mut self,
        slot: HeldSlot,
        stack: ItemStack,
        content: &Content,
    ) -> Result<Slot, &'static str> {
        self.take_held(slot).ok_or("nothing in the hand")?;
        Ok(match self.held_cell_mut(slot) {
            Some(cell @ None) => {
                *cell = Some(stack);
                None
            },
            _ => self.insert(stack, content),
        })
    }

    /// Return something that has only been lent to this hand, as far as it still fits there.
    /// The rest goes into the bags, and comes back without room.
    pub fn put_back(
        &mut self,
        slot: HeldSlot,
        mut stack: ItemStack,
        content: &Content,
    ) -> Slot {
        let limit = content.items.def(stack.item)?.max_stack;
        if let Some(cell) = self.held_cell_mut(slot) {
            stack.count -= stack.put(cell, limit);
        }
        if stack.count == 0 {
            return None;
        }
        self.insert(stack, content)
    }

    /// Apply wear to the tool that performed the action and remove it when broken.
    pub fn damage_held(&mut self, slot: HeldSlot) {
        if let Some(slot) = self.held_cell_mut(slot) {
            slot.take_if(ItemStack::damage);
        }
    }
}
