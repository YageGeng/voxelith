//! Shared burn rules for live fires and elapsed game time on load.
use std::time::Duration;

use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    BlockId, BlockRegistry, CellState, Chunk, Content, ContentError, ItemId,
    ItemRegistry, ItemStack, LocalIndex, ToolKind,
};

/// Runtime IDs are valid only for the registry order that resolved them.
#[derive(Clone, Copy, Debug, TypedBuilder)]
pub struct FireContent {
    pub pit: BlockId,
    pub lit: BlockId,
    pub torch: BlockId,
    pub spent: BlockId,
    pub stick: ItemId,
    pub torch_item: ItemId,
    pub spent_item: ItemId,
    #[builder(default)]
    pub kiln: Option<KilnFire>,
}

/// The two stages of a kiln that carry a clock, and the time from one end to the other.
#[derive(Clone, Copy, Debug)]
pub struct KilnFire {
    /// Waits for a fire, the first one or the next one after rain.
    pub ready: BlockId,
    pub lit: BlockId,
    pub hours: f32,
}

impl TryFrom<&Content> for FireContent {
    type Error = ContentError;

    /// Require both inputs and outputs before accepting any fire interactions.
    fn try_from(content: &Content) -> Result<Self, Self::Error> {
        let block = |code: &str| {
            content
                .blocks
                .id(code)
                .ok_or_else(|| ContentError::MissingBlocks(vec![code.into()]))
        };
        let item = |code: &str| {
            content
                .items
                .id(code)
                .ok_or_else(|| ContentError::MissingItems(vec![code.into()]))
        };
        Ok(Self::builder()
            .pit(block(Self::PIT)?)
            .lit(block(Self::LIT)?)
            .torch(block(Self::TORCH)?)
            .spent(block(Self::SPENT)?)
            .stick(item(Self::STICK)?)
            .torch_item(item(Self::TORCH)?)
            .spent_item(item(Self::SPENT)?)
            .kiln(content.kiln.as_ref().map(KilnFire::from))
            .build())
    }
}

/// What a hand can light a pit or a kiln with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lighter {
    /// A burning torch works at once and stays in the hand.
    Torch,
    /// Rubbing takes time and wears the drill.
    Drill(ItemStack),
}

/// A click selects exactly one action. Only the server performs transfers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PitAction {
    Light(Lighter),
    AddFuel(f32),
    LightTorch,
    PutRack(ItemStack),
    TakeRack,
}

impl FireContent {
    const PIT: &str = "base:fire-pit";
    const LIT: &str = "base:fire-pit-lit";
    const TORCH: &str = "base:torch";
    const SPENT: &str = "base:torch-out";
    const STICK: &str = "base:stick";

    /// Distinguish both pit variants from unrelated targets without looking up codes.
    pub fn pit_lit(&self, block: BlockId) -> Option<bool> {
        (block == self.pit || block == self.lit).then_some(block == self.lit)
    }

    /// Tell a burning kiln from one that waits for fire. Earlier stages have no clock.
    pub fn kiln_lit(&self, block: BlockId) -> Option<bool> {
        let kiln = self.kiln?;
        (block == kiln.ready || block == kiln.lit).then_some(block == kiln.lit)
    }

    /// Tell whether a pit or a kiln burns. No other block shows its time to the players.
    pub fn is_lit(&self, block: BlockId) -> Option<bool> {
        self.pit_lit(block).or_else(|| self.kiln_lit(block))
    }

    /// Find out how a stack would light a fire.
    pub fn lighter(
        &self,
        stack: &ItemStack,
        items: &ItemRegistry,
    ) -> Option<Lighter> {
        if stack.item == self.torch_item {
            Some(Lighter::Torch)
        } else {
            (stack.usable_tool(items) == Some(ToolKind::Firestarter))
                .then_some(Lighter::Drill(*stack))
        }
    }

    /// Return the burning form of a pit or a kiln that waits for its fire.
    pub fn kindled(&self, cell: CellState) -> Option<CellState> {
        let block = match cell.block {
            block if block == self.pit => self.lit,
            block => self.kiln.filter(|kiln| block == kiln.ready)?.lit,
        };
        Some(CellState { block, ..cell })
    }

    /// Return what rain leaves of a burning cell, and nothing for any other.
    pub fn extinguished(&self, cell: CellState) -> Option<CellState> {
        let block = match cell.block {
            block if block == self.lit => self.pit,
            block if block == self.torch => self.spent,
            block => self.kiln.filter(|kiln| block == kiln.lit)?.ready,
        };
        Some(CellState { block, ..cell })
    }

    /// Return what a burning cell becomes at the end of its time.
    ///
    /// Only then does a kiln leave the finished piece behind.
    pub fn burnt_down(
        &self,
        cell: CellState,
        blocks: &BlockRegistry,
    ) -> Option<CellState> {
        let out = self.extinguished(cell)?;
        if self.kiln_lit(cell.block).is_none() {
            return Some(out);
        }
        let fired = cell
            .inner
            .and_then(|raw| blocks.def(raw)?.craft.as_ref()?.fires_into);
        Some(fired.unwrap_or(BlockId::AIR).into())
    }

    /// Preserve a pit through variant changes and return the rack only on actual removal.
    pub fn replace(
        &self,
        chunk: &mut Chunk,
        index: LocalIndex,
        cell: impl Into<CellState>,
    ) -> Option<ItemStack> {
        // Nothing that gives light stands in water, so the outer block tells fires apart.
        let cell = cell.into();
        let block = cell.block;
        let old = chunk.fires.remove(&index);
        chunk.set_edited(index, cell);
        if self.pit_lit(block).is_some() {
            let pit = match old {
                Some(pit @ FireState::Pit { .. }) => pit,
                _ => FireState::Pit {
                    fuel_hours: 0.,
                    rack: None,
                },
            };
            chunk.fires.insert(index, pit);
            return None;
        }
        if block == self.torch {
            chunk.fires.insert(
                index,
                FireState::Torch {
                    hours_left: FireState::TORCH_HOURS,
                },
            );
        }
        if let Some(kiln) = self.kiln
            && let Some(lit) = self.kiln_lit(block)
        {
            let (hours_left, logs) = match old {
                Some(FireState::Kiln { hours_left, logs }) => {
                    (hours_left, logs)
                },
                _ => (kiln.hours, None),
            };
            // Fire takes the material, even if rain puts it out a moment later.
            let logs = logs.filter(|_| !lit);
            chunk
                .fires
                .insert(index, FireState::Kiln { hours_left, logs });
        }
        match old {
            Some(FireState::Pit {
                rack: Some(rack), ..
            }) => Some(rack.stack),
            _ => None,
        }
    }

    /// Replay the snapshot interval before aging the resulting rack contents.
    pub fn on_load(&self, chunk: &mut Chunk, now: f64, content: &Content) {
        let elapsed = (now - chunk.saved_time).max(0.) as f32;
        let mut swaps = Vec::new();
        for (&index, fire) in &mut chunk.fires {
            let cell = chunk.cells.cell(index);
            if let Some(out) = self.burnt_down(cell, &content.blocks) {
                let events = fire.burn(elapsed, content);
                chunk.dirty |= events.cooked;
                if events.went_out {
                    swaps.push((index, out));
                }
            }
        }
        // Publication indexes the final variants after all siblings are resident.
        for (index, out) in swaps {
            self.replace(chunk, index, out);
        }
    }

    /// Apply pit priority before placement or eating, reserving even over-cap refuels.
    pub fn choose(
        &self,
        lit: bool,
        fuel: f32,
        rack: Option<&ItemStack>,
        held: Option<&ItemStack>,
        items: &ItemRegistry,
    ) -> Option<PitAction> {
        let Some(stack) = held else {
            return rack.map(|_| PitAction::TakeRack);
        };
        let def = items.def(stack.item)?;
        if stack.count == 0 {
            return None;
        }
        if !lit
            && fuel > 0.
            && let Some(lighter) = self.lighter(stack, items)
        {
            return Some(PitAction::Light(lighter));
        }
        if let Some(hours) = def.fuel_hours {
            return Some(PitAction::AddFuel(hours));
        }
        if lit && (stack.item == self.stick || stack.item == self.spent_item) {
            return Some(PitAction::LightTorch);
        }
        (def.cooks_into.is_some()
            && rack.is_none_or(|raw| {
                raw.item == stack.item && raw.count < FireState::RACK_MAX
            }))
        .then_some(PitAction::PutRack(*stack))
    }
}

/// The block ID determines whether a pit or a kiln burns. Only lit torches carry state.
///
/// Saves refer to the variants by their position, so new ones go to the end.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum FireState<S = ItemStack> {
    Pit {
        fuel_hours: f32,
        rack: Option<Rack<S>>,
    },
    Torch {
        hours_left: f32,
    },
    Kiln {
        hours_left: f32,
        /// The last material, which comes back until the first fire takes it.
        logs: Option<S>,
    },
}

/// Use code-based stacks on disk while keeping runtime stacks in memory.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rack<S = ItemStack> {
    pub stack: S,
    pub cooked_hours: f32,
}

/// A single elapsed interval can both finish a batch and exhaust the fire.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FireEvents {
    pub went_out: bool,
    pub cooked: bool,
}

impl<S> FireState<S> {
    /// Read the same remaining duration for all clock corrections.
    pub fn hours_left(&self) -> f32 {
        match self {
            Self::Torch { hours_left } | Self::Kiln { hours_left, .. } => {
                *hours_left
            },
            Self::Pit { fuel_hours, .. } => *fuel_hours,
        }
    }

    /// Convert the food or the logs, which may be unknown, and keep the exact timers.
    pub(crate) fn map_stack<T>(
        self,
        convert: impl FnOnce(S) -> Option<T>,
    ) -> FireState<T> {
        match self {
            Self::Torch { hours_left } => FireState::Torch { hours_left },
            Self::Pit { fuel_hours, rack } => FireState::Pit {
                fuel_hours,
                rack: rack.and_then(|rack| {
                    Some(Rack {
                        stack: convert(rack.stack)?,
                        cooked_hours: rack.cooked_hours,
                    })
                }),
            },
            Self::Kiln { hours_left, logs } => FireState::Kiln {
                hours_left,
                logs: logs.and_then(convert),
            },
        }
    }
}

impl FireState {
    pub const MAX_FUEL_HOURS: f32 = 12.;
    pub const COOK_HOURS: f32 = 0.25;
    pub const TORCH_HOURS: f32 = 48.;
    pub const RACK_MAX: u16 = 4;
    pub const IGNITE_DURATION: Duration = Duration::from_secs(3);

    /// Borrow the food on the rack of a pit.
    pub fn rack_mut(&mut self) -> Option<&mut ItemStack> {
        match self {
            Self::Pit { rack, .. } => Some(&mut rack.as_mut()?.stack),
            Self::Torch { .. } | Self::Kiln { .. } => None,
        }
    }

    /// Advance a burning fire, limiting heat exposure to the fuel actually spent.
    pub fn burn(&mut self, hours: f32, content: &Content) -> FireEvents {
        let (remaining, rack) = match self {
            Self::Pit { fuel_hours, rack } => (fuel_hours, rack.as_mut()),
            Self::Torch { hours_left } | Self::Kiln { hours_left, .. } => {
                (hours_left, None)
            },
        };
        let spent = hours.max(0.).min(*remaining);
        if spent <= 0. {
            return FireEvents::default();
        }
        *remaining -= spent;
        let mut events = FireEvents {
            went_out: *remaining <= 0.,
            cooked: false,
        };
        // Finished food has no cooking target and retains its existing spoilage.
        if let Some(rack) = rack {
            let product =
                |rack: &Rack| content.items.def(rack.stack.item)?.cooks_into;
            let mut heat = spent;
            while let Some(next) = product(rack) {
                rack.cooked_hours += std::mem::take(&mut heat);
                if rack.cooked_hours < Self::COOK_HOURS {
                    break;
                }
                rack.stack = ItemStack::fresh(next, rack.stack.count, content)
                    .expect("resolved cooking product");
                // Later stages keep the surplus, so one long burn equals many short ones.
                rack.cooked_hours -= Self::COOK_HOURS;
                events.cooked = true;
            }
            if events.cooked && product(rack).is_none() {
                rack.cooked_hours = 0.;
            }
        }
        events
    }
}
