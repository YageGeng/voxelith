//! What a hand goes on doing for as long as its button stays down.
use std::time::Duration;

use super::ItemStack;
use crate::{
    BlockId, BlockPos, BlockRole, Content, FireState, FoodDef, Gear, ItemId,
    Lighter, ProcessId, ToolKind, WeaponDef, content::Quotable,
};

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
            | BlockRole::Casket
            | BlockRole::Container
            | BlockRole::Pot
            | BlockRole::Blank
            | BlockRole::Field
            | BlockRole::Ground
            | BlockRole::Hive
            | BlockRole::Cutting
            | BlockRole::Column
            | BlockRole::Rope
            | BlockRole::Bellows
            | BlockRole::Barrel
            | BlockRole::Lever
            | BlockRole::Pulley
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

    /// Tell whether a blow ends it. Nobody keeps a pan or a crucible level through one, nor a
    /// tool on an anvil. What is in there stays there.
    pub fn ends_with_a_blow(self) -> bool {
        match self {
            Self::Pan { .. } | Self::Pour { .. } | Self::Mend { .. } => true,
            Self::Eat(_)
            | Self::Ignite { .. }
            | Self::Throw(_)
            | Self::Draw(_)
            | Self::Butcher(_)
            | Self::Tether(_)
            | Self::Milk(_)
            | Self::Shear(_)
            | Self::Hang(_)
            | Self::Process { .. } => false,
        }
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
