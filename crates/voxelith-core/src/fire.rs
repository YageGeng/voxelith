//! Shared burn rules for live fires and elapsed game time on load.
use std::{ops::Range, time::Duration};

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
    #[builder(default)]
    pub pot: Option<CookingPot>,
}

/// The pot as an item. Only one with water in it goes on a fire pit.
#[derive(Clone, Copy, Debug)]
pub struct CookingPot {
    pub filled: ItemId,
    pub empty: ItemId,
    /// The only water that goes into it.
    pub water: BlockId,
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
            .pot(CookingPot::find(content))
            .build())
    }
}

impl CookingPot {
    const FILLED: &str = "base:cooking-pot-water";
    const EMPTY: &str = "base:cooking-pot";
    const WATER: &str = "base:water-fresh";

    /// Look for the pot, which a set of packs can do without.
    fn find(content: &Content) -> Option<Self> {
        Some(Self {
            filled: content.items.id(Self::FILLED)?,
            empty: content.items.id(Self::EMPTY)?,
            water: content.blocks.id(Self::WATER)?,
        })
    }

    /// Name what stays in the hand when this pot comes off the fire.
    pub fn vessel(&self, pot: &Pot) -> ItemId {
        match pot {
            Pot::Raw { .. } => self.filled,
            Pot::Meal(_) | Pot::Empty => self.empty,
        }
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
    PutPot,
    TakePot,
    /// Fill the bowl or the crock in the hand.
    Serve,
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

    /// Preserve a pit through variant changes and return what was on it only on actual
    /// removal. A finished meal is lost, because it needs a bowl.
    pub fn replace(
        &self,
        chunk: &mut Chunk,
        index: LocalIndex,
        cell: impl Into<CellState>,
    ) -> Vec<ItemStack> {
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
                    top: None,
                },
            };
            chunk.fires.insert(index, pit);
            return Vec::new();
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
                top: Some(PitTop::Rack(rack)),
                ..
            }) => vec![rack.stack],
            Some(FireState::Pit {
                top: Some(PitTop::Pot(pot)),
                ..
            }) => {
                let raw = match pot {
                    Pot::Raw { slots, .. } => slots,
                    Pot::Meal(_) | Pot::Empty => [None; Pot::SLOTS],
                };
                let vessel = self.pot.map(|own| {
                    let item = own.vessel(&pot);
                    ItemStack::builder().item(item).count(1).build()
                });
                raw.into_iter().flatten().chain(vessel).collect()
            },
            _ => Vec::new(),
        }
    }

    /// Replay the time since the snapshot for the fires and the food over them.
    ///
    /// `age` spoils the food for the full hours between two moments, and tells whether that
    /// changed anything. While something cooks, it gets every full hour on its own, after
    /// the heat of that hour, just like online. So the raw food ages up to the end of the
    /// cooking, and only from there on what has become of it.
    pub fn on_load(
        &self,
        chunk: &mut Chunk,
        now: f64,
        content: &Content,
        mut age: impl FnMut(LocalIndex, &mut FireState, Range<f64>) -> bool,
    ) {
        let mut swaps = Vec::new();
        for (&index, fire) in &mut chunk.fires {
            let cell = chunk.cells.cell(index);
            let out = self.burnt_down(cell, &content.blocks);
            let mut from = chunk.saved_time.min(now);
            loop {
                let mark = from.floor() + 1.;
                let cooks = out.is_some() && fire.cooks(content);
                let to = if cooks && mark < now { mark } else { now };
                if let Some(out) = out {
                    let events = fire.burn((to - from) as f32, content);
                    chunk.dirty |= events.cooked;
                    if events.went_out {
                        swaps.push((index, out));
                    }
                }
                chunk.dirty |= age(index, fire, from..to);
                if to >= now {
                    break;
                }
                from = to;
            }
        }
        // Publication indexes the final variants after all siblings are resident.
        for (index, out) in swaps {
            self.replace(chunk, index, out);
        }
    }

    /// Apply pit priority before placement or eating, reserving even over-cap refuels.
    ///
    /// Without an action, a click on a pot opens it.
    pub fn choose(
        &self,
        lit: bool,
        fuel: f32,
        top: Option<&PitTop>,
        held: Option<&ItemStack>,
        items: &ItemRegistry,
    ) -> Option<PitAction> {
        let Some(stack) = held else {
            return top.map(|top| match top {
                PitTop::Rack(_) => PitAction::TakeRack,
                PitTop::Pot(_) => PitAction::TakePot,
            });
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
        let raw = match top {
            Some(PitTop::Pot(Pot::Meal(meal))) => {
                let food = items.def(meal.item)?.food?;
                return (food.rots_into == stack.item || def.holds.is_some())
                    .then_some(PitAction::Serve);
            },
            Some(PitTop::Pot(_)) => return None,
            Some(PitTop::Rack(rack)) => Some(&rack.stack),
            None if self.pot.is_some_and(|pot| pot.filled == stack.item) => {
                return Some(PitAction::PutPot);
            },
            None => None,
        };
        (def.cooks_into.is_some()
            && raw.is_none_or(|raw| {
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
        top: Option<PitTop<S>>,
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

/// What stands over the fire, of which there is only one thing at a time.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum PitTop<S = ItemStack> {
    Rack(Rack<S>),
    Pot(Pot<S>),
}

/// Use code-based stacks on disk while keeping runtime stacks in memory.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rack<S = ItemStack> {
    pub stack: S,
    /// Fine enough to add up the short steps of the fire without a loss.
    pub cooked_hours: f64,
}

/// A pot over the fire. The contents alone decide whether anything cooks in it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Pot<S = ItemStack> {
    /// Water and ingredients. The time starts again with every change to them.
    Raw {
        slots: [Option<S>; Pot::SLOTS],
        cooked_hours: f64,
    },
    /// One piece for each portion that is left.
    Meal(S),
    /// No water is left either, so it has to come off the fire.
    Empty,
}

impl Rack {
    /// Tell how far the food is done. A finished piece stays at 100, although its time
    /// starts anew.
    #[expect(
        clippy::cast_sign_loss,
        reason = "validated cooking progress is nonnegative"
    )]
    pub fn percent(&self, items: &ItemRegistry) -> u8 {
        let raw = |item| Some(items.def(item)?.cooks_into.is_some());
        if raw(self.stack.item) != Some(true) {
            return 100;
        }
        let percent =
            self.cooked_hours / f64::from(FireState::COOK_HOURS) * 100.;
        percent.round().min(100.) as u8
    }
}

impl Pot {
    pub const SLOTS: usize = 4;
    /// How many pieces of its ingredient one slot takes, and how many bowls a pot fills.
    pub const PORTIONS: u16 = 6;
    /// The time for a single portion, and for each one more.
    pub const BASE_HOURS: f32 = 1.;
    pub const PORTION_HOURS: f32 = 0.1;

    /// A pot of water without anything in it.
    pub const WATER: Self = Self::Raw {
        slots: [None; Self::SLOTS],
        cooked_hours: 0.,
    };

    /// Count the slots that players can reach. A finished meal needs bowls instead.
    pub fn open_slots(&self) -> u8 {
        match self {
            Self::Raw { .. } => Self::SLOTS as u8,
            Self::Meal(_) | Self::Empty => 0,
        }
    }

    /// Tell how long this many portions take.
    pub fn hours(portions: u16) -> f32 {
        Self::BASE_HOURS
            + Self::PORTION_HOURS * f32::from(portions.saturating_sub(1))
    }

    /// Cook the ingredients for some hours over the fire, and tell whether they are done.
    ///
    /// The recipe matters only at the start and in the end. In between the time just goes
    /// on, because every change to the ingredients sets it back.
    fn boil(&mut self, hours: f64, content: &Content) -> bool {
        let Self::Raw {
            slots,
            cooked_hours,
        } = self
        else {
            return false;
        };
        let Some(portions) = slots.iter().flatten().next() else {
            return false;
        };
        let needed = f64::from(Self::hours(portions.count));
        let done = *cooked_hours + hours + FireState::SLACK_HOURS >= needed;
        if *cooked_hours > 0. && !done {
            *cooked_hours += hours;
            return false;
        }
        let Ok(meal) = content.meals.mix(slots, content) else {
            *cooked_hours = 0.;
            return false;
        };
        if done {
            *self = Self::Meal(meal);
        } else {
            *cooked_hours += hours;
        }
        done
    }

    /// Take one portion of the finished meal, or as many as a vessel holds.
    ///
    /// The meal is as fresh in there as it was in the pot, whatever keeps longer.
    pub fn serve(
        &mut self,
        vessel: ItemId,
        content: &Content,
    ) -> Option<ItemStack> {
        let Self::Meal(meal) = self else { return None };
        let mut served = *meal;
        served.count = 1;
        let mut taken = 1;
        if let Some(vessel) = content.items.def(vessel)?.holds {
            let food = |item| content.items.def(item)?.food;
            let spoil = served.spoil.unwrap_or_default();
            let into = food(vessel.meal)?;
            taken = meal.count.min(vessel.portions.into());
            served.spoil = Some(into.as_stale_as(&food(meal.item)?, spoil));
            served.item = vessel.meal;
            served.meal.as_mut()?.portions = taken as u8;
        }
        meal.count = meal.count.saturating_sub(taken);
        if meal.count == 0 {
            *self = Self::Empty;
        }
        Some(served)
    }
}

impl PitTop {
    /// Drop the digits that no player sees, so that a replica changes only now and then.
    pub fn rounded(mut self) -> Self {
        match &mut self {
            Self::Rack(rack) => {
                let step = f64::from(FireState::COOK_HOURS) / 100.;
                rack.cooked_hours = (rack.cooked_hours / step).round() * step;
            },
            Self::Pot(Pot::Raw { cooked_hours, .. }) => {
                *cooked_hours = (*cooked_hours * 60.).floor() / 60.;
            },
            Self::Pot(_) => {},
        }
        self
    }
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
    ///
    /// A pot survives the loss of its contents.
    pub(crate) fn map_stack<T>(
        self,
        mut convert: impl FnMut(S) -> Option<T>,
    ) -> FireState<T> {
        match self {
            Self::Torch { hours_left } => FireState::Torch { hours_left },
            Self::Pit { fuel_hours, top } => FireState::Pit {
                fuel_hours,
                top: top.and_then(|top| {
                    Some(match top {
                        PitTop::Rack(rack) => PitTop::Rack(Rack {
                            stack: convert(rack.stack)?,
                            cooked_hours: rack.cooked_hours,
                        }),
                        PitTop::Pot(Pot::Raw {
                            slots,
                            mut cooked_hours,
                        }) => {
                            let slots = slots.map(|slot| {
                                let stack = convert(slot?);
                                if stack.is_none() {
                                    // What is left is something else.
                                    cooked_hours = 0.;
                                }
                                stack
                            });
                            PitTop::Pot(Pot::Raw {
                                slots,
                                cooked_hours,
                            })
                        },
                        PitTop::Pot(Pot::Meal(meal)) => PitTop::Pot(
                            convert(meal).map_or(Pot::Empty, Pot::Meal),
                        ),
                        PitTop::Pot(Pot::Empty) => PitTop::Pot(Pot::Empty),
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
    /// Fuel that was added in several parts may fall short of their sum by its rounding.
    const SLACK_HOURS: f64 = 1e-5;
    pub const TORCH_HOURS: f32 = 48.;
    pub const RACK_MAX: u16 = 4;
    pub const IGNITE_DURATION: Duration = Duration::from_secs(3);

    /// Tell what stands over the fire of a pit.
    pub fn top(&self) -> Option<&PitTop> {
        match self {
            Self::Pit { top, .. } => top.as_ref(),
            Self::Torch { .. } | Self::Kiln { .. } => None,
        }
    }

    /// Look into the pot over the fire of a pit.
    pub fn pot(&self) -> Option<&Pot> {
        match self.top()? {
            PitTop::Pot(pot) => Some(pot),
            PitTop::Rack(_) => None,
        }
    }

    /// Borrow the pot over the fire of a pit.
    pub fn pot_mut(&mut self) -> Option<&mut Pot> {
        match self {
            Self::Pit {
                top: Some(PitTop::Pot(pot)),
                ..
            } => Some(pot),
            _ => None,
        }
    }

    /// Borrow all the food on a pit, on its rack or in its pot.
    pub fn food_mut(&mut self) -> impl Iterator<Item = &mut ItemStack> {
        let (one, slots) = match self {
            Self::Pit { top: Some(top), .. } => match top {
                PitTop::Rack(Rack { stack, .. })
                | PitTop::Pot(Pot::Meal(stack)) => (Some(stack), None),
                PitTop::Pot(Pot::Raw { slots, .. }) => (None, Some(slots)),
                PitTop::Pot(Pot::Empty) => (None, None),
            },
            _ => (None, None),
        };
        one.into_iter().chain(slots.into_iter().flatten().flatten())
    }

    /// Look at a pot again after its contents have aged. A meal that is none any more
    /// leaves it empty, and ingredients that rotted away stop the cooking.
    pub fn settle_pot(&mut self, content: &Content) {
        match self.pot_mut() {
            Some(pot @ Pot::Meal(ItemStack { meal: None, .. })) => {
                *pot = Pot::Empty;
            },
            Some(Pot::Raw {
                slots,
                cooked_hours,
            }) if *cooked_hours > 0.
                && content.meals.mix(slots, content).is_err() =>
            {
                *cooked_hours = 0.;
            },
            _ => {},
        }
    }

    /// Tell whether more heat would change the food on a pit that has fuel.
    fn cooks(&self, content: &Content) -> bool {
        let Self::Pit {
            fuel_hours,
            top: Some(top),
        } = self
        else {
            return false;
        };
        *fuel_hours > 0.
            && match top {
                PitTop::Rack(rack) => {
                    let def = content.items.def(rack.stack.item);
                    def.is_some_and(|def| def.cooks_into.is_some())
                },
                PitTop::Pot(Pot::Raw { slots, .. }) => {
                    content.meals.mix(slots, content).is_ok()
                },
                PitTop::Pot(_) => false,
            }
    }

    /// Advance a burning fire, limiting heat exposure to the fuel actually spent.
    pub fn burn(&mut self, hours: f32, content: &Content) -> FireEvents {
        let (remaining, top) = match self {
            Self::Pit { fuel_hours, top } => (fuel_hours, top.as_mut()),
            Self::Torch { hours_left } | Self::Kiln { hours_left, .. } => {
                (hours_left, None)
            },
        };
        let spent = hours.max(0.).min(*remaining);
        if spent <= 0. {
            return FireEvents::default();
        }
        let before = f64::from(*remaining);
        *remaining -= spent;
        // The heat is what the fuel really lost, so both run out together.
        let spent = before - f64::from(*remaining);
        let mut events = FireEvents {
            went_out: *remaining <= 0.,
            cooked: false,
        };
        if let Some(PitTop::Pot(pot)) = top {
            events.cooked = pot.boil(spent, content);
        }
        // Finished food has no cooking target and retains its existing spoilage.
        else if let Some(PitTop::Rack(rack)) = top {
            let product =
                |rack: &Rack| content.items.def(rack.stack.item)?.cooks_into;
            let mut heat = spent;
            while let Some(next) = product(rack) {
                rack.cooked_hours += std::mem::take(&mut heat);
                let over = rack.cooked_hours - f64::from(Self::COOK_HOURS);
                if over < -Self::SLACK_HOURS {
                    break;
                }
                rack.stack = ItemStack::fresh(next, rack.stack.count, content)
                    .expect("resolved cooking product");
                // Later stages keep the surplus, so one long burn equals many short ones.
                rack.cooked_hours = over.max(0.);
                events.cooked = true;
            }
            if events.cooked && product(rack).is_none() {
                rack.cooked_hours = 0.;
            }
        }
        events
    }
}
