//! Shared burn rules for live fires and elapsed game time on load.
use std::{ops::Range, time::Duration};

use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    BlockId, BlockRegistry, CellState, Chunk, Content, ContentError, ItemDef,
    ItemId, ItemRegistry, ItemStack, LocalIndex, ToolKind,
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
    pub oven: Option<Oven>,
    /// What burnt fuel leaves behind.
    #[builder(default)]
    pub ash: Option<ItemId>,
    #[builder(default)]
    pub kiln: Option<KilnFire>,
    #[builder(default)]
    pub pot: Option<CookingPot>,
}

/// The two forms of an oven in the world.
#[derive(Clone, Copy, Debug)]
pub struct Oven {
    pub cold: BlockId,
    pub lit: BlockId,
}

/// The two kinds of fire that take fuel and food.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hearth {
    Pit,
    /// Has to get hot first. Then it takes more at once, for less fuel.
    Oven,
}

impl Hearth {
    /// The most pieces that lie in there at the same time.
    pub const fn batch(self) -> u16 {
        match self {
            Self::Pit => 4,
            Self::Oven => 12,
        }
    }

    /// The hours of heat that a batch of any size needs.
    pub const fn cook_hours(self) -> f32 {
        match self {
            Self::Pit => 0.25,
            Self::Oven => 0.5,
        }
    }

    /// The hours that it burns before the food gets any heat.
    pub const fn preheat_hours(self) -> f32 {
        match self {
            Self::Pit => 0.,
            Self::Oven => 0.5,
        }
    }

    /// The fuel that one hour of fire takes, in hours of a fire pit.
    pub const fn fuel_rate(self) -> f32 {
        match self {
            Self::Pit => 1.,
            Self::Oven => 0.5,
        }
    }

    /// Tell what this fire makes of a piece of food.
    pub fn product(self, item: &ItemDef) -> Option<ItemId> {
        let baked = item.bakes_into.filter(|_| self == Self::Oven);
        baked.or(item.cooks_into)
    }
}

/// What a click on a fire pit or an oven depends on, for the server and for the clients.
#[derive(Clone, Copy, Debug, TypedBuilder)]
pub struct HearthView<'a> {
    pub kind: Hearth,
    pub lit: bool,
    /// The hours that the fuel still lasts.
    pub fuel: f32,
    #[builder(default)]
    pub top: Option<&'a PitTop>,
    /// Whole portions of ash.
    #[builder(default)]
    pub ash: u8,
}

/// The pot as an item. Only one with water in it goes on a fire pit.
#[derive(Clone, Copy, Debug, TypedBuilder)]
pub struct CookingPot {
    pub filled: ItemId,
    pub empty: ItemId,
    /// The only water that people cook with.
    pub water: BlockId,
    #[builder(default)]
    pub brine: Option<Brine>,
}

/// The pot with salt water, and what is left when that has boiled away.
#[derive(Clone, Copy, Debug)]
pub struct Brine {
    pub pot: ItemId,
    pub salt: ItemId,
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
            .oven(Oven::find(content))
            .ash(content.items.id(Self::ASH))
            .kiln(content.kiln.as_ref().map(KilnFire::from))
            .pot(CookingPot::find(content))
            .build())
    }
}

impl Oven {
    const COLD: &str = "base:oven";
    const LIT: &str = "base:oven-lit";

    /// Look for the oven, which a set of packs can do without.
    fn find(content: &Content) -> Option<Self> {
        Some(Self {
            cold: content.blocks.id(Self::COLD)?,
            lit: content.blocks.id(Self::LIT)?,
        })
    }
}

impl Brine {
    const POT: &str = "base:cooking-pot-brine";
    const SALT: &str = "base:salt";
    /// How much salt one pot of sea water gives.
    pub const YIELD: u16 = 2;
    /// How long it boils.
    pub const HOURS: f32 = 1.;

    /// Look for the salt, which a set of packs can do without.
    fn find(content: &Content) -> Option<Self> {
        Some(Self {
            pot: content.items.id(Self::POT)?,
            salt: content.items.id(Self::SALT)?,
        })
    }
}

impl CookingPot {
    const FILLED: &str = "base:cooking-pot-water";
    const EMPTY: &str = "base:cooking-pot";
    const WATER: &str = "base:water-fresh";

    /// Look for the pot, which a set of packs can do without.
    fn find(content: &Content) -> Option<Self> {
        let pot = Self::builder()
            .filled(content.items.id(Self::FILLED)?)
            .empty(content.items.id(Self::EMPTY)?)
            .water(content.blocks.id(Self::WATER)?)
            .brine(Brine::find(content))
            .build();
        Some(pot)
    }

    /// Name what stays in the hand when this pot comes off the fire.
    pub fn vessel(&self, pot: &Pot) -> ItemId {
        match pot {
            Pot::Raw { .. } => self.filled,
            Pot::Brine { .. } => {
                self.brine.map_or(self.empty, |brine| brine.pot)
            },
            Pot::Meal(_) | Pot::Dry(_) | Pot::Empty => self.empty,
        }
    }

    /// Tell what a pot in the hand holds when it goes over the fire.
    fn contents(&self, item: ItemId) -> Option<Pot> {
        if item == self.filled {
            Some(Pot::WATER)
        } else {
            let brine = self.brine.filter(|brine| brine.pot == item);
            brine.map(|_| Pot::Brine { cooked_hours: 0. })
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
    PutPot(Pot),
    /// Take the pot off with everything that comes out of it by itself, such as salt.
    TakePot,
    TakeAsh,
    /// Fill the bowl or the crock in the hand.
    Serve,
}

impl FireContent {
    const PIT: &str = "base:fire-pit";
    const LIT: &str = "base:fire-pit-lit";
    const TORCH: &str = "base:torch";
    const SPENT: &str = "base:torch-out";
    const STICK: &str = "base:stick";
    const ASH: &str = "base:ash";

    /// Distinguish fire pits and ovens from unrelated targets without looking up codes,
    /// and tell whether they burn.
    pub fn hearth(&self, block: BlockId) -> Option<(Hearth, bool)> {
        let oven = self.oven.map(|it| (Hearth::Oven, it.cold, it.lit));
        [(Hearth::Pit, self.pit, self.lit)]
            .into_iter()
            .chain(oven)
            .find(|(_, cold, lit)| [*cold, *lit].contains(&block))
            .map(|(kind, _, lit)| (kind, block == lit))
    }

    /// Tell whether a saved fire can belong to this block. A pit or an oven burns only with
    /// fuel, and an oven is hot only while it burns.
    pub(crate) fn fits(&self, block: BlockId, fire: &FireState) -> bool {
        match (self.hearth(block), fire) {
            (Some((kind, true)), _) => {
                fire.hearth() == Some(kind) && fire.hours_left() > 0.
            },
            (Some((Hearth::Oven, false)), FireState::Oven { heat, .. }) => {
                *heat == 0.
            },
            (Some((kind, false)), _) => fire.hearth() == Some(kind),
            (None, FireState::Torch { .. }) => block == self.torch,
            (None, FireState::Kiln { .. }) => self.kiln_lit(block).is_some(),
            (None, _) => false,
        }
    }

    /// Tell a burning kiln from one that waits for fire. Earlier stages have no clock.
    pub fn kiln_lit(&self, block: BlockId) -> Option<bool> {
        let kiln = self.kiln?;
        (block == kiln.ready || block == kiln.lit).then_some(block == kiln.lit)
    }

    /// Tell whether a pit, an oven or a kiln burns. No other block shows its time to the
    /// players.
    pub fn is_lit(&self, block: BlockId) -> Option<bool> {
        let hearth = self.hearth(block).map(|(_, lit)| lit);
        hearth.or_else(|| self.kiln_lit(block))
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

    /// Return the burning form of a pit, an oven or a kiln that waits for its fire.
    pub fn kindled(&self, cell: CellState) -> Option<CellState> {
        let oven = self.oven.filter(|oven| cell.block == oven.cold);
        let block = match cell.block {
            block if block == self.pit => self.lit,
            block => oven.map(|oven| oven.lit).or_else(|| {
                Some(self.kiln.filter(|kiln| block == kiln.ready)?.lit)
            })?,
        };
        Some(CellState { block, ..cell })
    }

    /// Return what is left of a burning cell without its fire, and nothing for any other.
    pub fn extinguished(&self, cell: CellState) -> Option<CellState> {
        let oven = self.oven.filter(|oven| cell.block == oven.lit);
        let block = match cell.block {
            block if block == self.lit => self.pit,
            block if block == self.torch => self.spent,
            block => oven.map(|oven| oven.cold).or_else(|| {
                Some(self.kiln.filter(|kiln| block == kiln.lit)?.ready)
            })?,
        };
        Some(CellState { block, ..cell })
    }

    /// Return what rain leaves of a burning cell. The dome of an oven keeps it off.
    pub fn doused(&self, cell: CellState) -> Option<CellState> {
        let oven = self.oven.is_some_and(|oven| cell.block == oven.lit);
        self.extinguished(cell).filter(|_| !oven)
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
        if let Some((kind, _)) = self.hearth(block) {
            let kept = old.filter(|old| old.hearth() == Some(kind));
            let fire = kept.unwrap_or(FireState::cold(kind));
            chunk.fires.insert(index, fire);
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
        let Some(old) = old else {
            return Vec::new();
        };
        let ash = self.ash.zip(Some(old.ash()).filter(|&ash| ash > 0));
        let ash = ash.map(|(item, count)| {
            ItemStack::builder().item(item).count(count.into()).build()
        });
        let mut left: Vec<_> = ash.into_iter().collect();
        match old.top() {
            Some(PitTop::Rack(rack)) => left.push(rack.stack),
            Some(PitTop::Pot(pot)) => {
                left.extend(pot.loose());
                left.extend(self.pot.map(|own| {
                    let item = own.vessel(pot);
                    ItemStack::builder().item(item).count(1).build()
                }));
            },
            None => {},
        }
        left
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
        fire: HearthView<'_>,
        held: Option<&ItemStack>,
        items: &ItemRegistry,
    ) -> Option<PitAction> {
        let HearthView {
            kind,
            lit,
            fuel,
            top,
            ash,
        } = fire;
        let Some(stack) = held else {
            // Nobody reaches the ash below a fire or below a pot.
            let ash = (!lit && ash > 0).then_some(PitAction::TakeAsh);
            return top.map_or(ash, |top| {
                Some(match top {
                    PitTop::Rack(_) => PitAction::TakeRack,
                    PitTop::Pot(_) => PitAction::TakePot,
                })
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
            // A pot does not fit into an oven.
            None => {
                let pot = self.pot.filter(|_| kind == Hearth::Pit);
                if let Some(pot) = pot.and_then(|it| it.contents(stack.item)) {
                    return Some(PitAction::PutPot(pot));
                }
                None
            },
        };
        (kind.product(def).is_some()
            && raw.is_none_or(|raw| {
                raw.item == stack.item && raw.count < kind.batch()
            }))
        .then_some(PitAction::PutRack(*stack))
    }
}

/// The block ID determines whether a pit, an oven or a kiln burns. Only lit torches carry state.
///
/// Saves refer to the variants by their position, so new ones go to the end.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum FireState<S = ItemStack> {
    Pit {
        fuel_hours: f32,
        top: Option<PitTop<S>>,
        /// Portions of ash, of which players can take only whole ones. Fine enough to add
        /// up the short steps of the fire without a loss.
        ash: f64,
    },
    Torch {
        hours_left: f32,
    },
    Kiln {
        hours_left: f32,
        /// The last material, which comes back until the first fire takes it.
        logs: Option<S>,
    },
    Oven {
        fuel_hours: f32,
        /// Never a pot.
        top: Option<PitTop<S>>,
        ash: f64,
        /// How long it has been getting hot, at most [`Hearth::preheat_hours`].
        heat: f32,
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
    /// Salt water, which takes nothing else.
    Brine { cooked_hours: f64 },
    /// What has boiled down to a dry rest. It comes out without a vessel.
    Dry(S),
}

impl Rack {
    /// Tell how far the food is done. A finished piece stays at 100, although its time
    /// starts anew.
    #[expect(
        clippy::cast_sign_loss,
        reason = "validated cooking progress is nonnegative"
    )]
    pub fn percent(&self, kind: Hearth, items: &ItemRegistry) -> u8 {
        let raw = |item| kind.product(items.def(item)?);
        if raw(self.stack.item).is_none() {
            return 100;
        }
        let percent = self.cooked_hours / f64::from(kind.cook_hours()) * 100.;
        percent.round().min(100.) as u8
    }

    /// Give the food some hours of heat, and tell whether it has become something else.
    ///
    /// Finished food has no product and retains its existing spoilage.
    fn cook(&mut self, kind: Hearth, hours: f64, content: &Content) -> bool {
        let product =
            |rack: &Self| kind.product(content.items.def(rack.stack.item)?);
        let mut heat = hours;
        let mut cooked = false;
        while let Some(next) = product(self) {
            self.cooked_hours += std::mem::take(&mut heat);
            let over = self.cooked_hours - f64::from(kind.cook_hours());
            if over < -FireState::SLACK_HOURS {
                break;
            }
            self.stack = ItemStack::fresh(next, self.stack.count, content)
                .expect("resolved cooking product");
            // Later stages keep the surplus, so one long burn equals many short ones.
            self.cooked_hours = over.max(0.);
            cooked = true;
        }
        if cooked && product(self).is_none() {
            self.cooked_hours = 0.;
        }
        cooked
    }
}

impl Pot {
    pub const SLOTS: usize = 4;
    /// The first slots, which decide what kind of meal it is.
    pub const BASE: usize = 2;
    /// How many pieces of its ingredient one slot takes, and how many bowls a pot fills.
    pub const PORTIONS: u16 = 6;
    /// The most that is left when full slots boil dry.
    pub(crate) const DRY_MAX: u16 = Self::PORTIONS * Self::SLOTS as u16;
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
            Self::Meal(_) | Self::Empty | Self::Brine { .. } | Self::Dry(_) => {
                0
            },
        }
    }

    /// List what comes out of the pot by itself. A meal needs a vessel.
    pub fn loose(&self) -> impl Iterator<Item = ItemStack> + use<> {
        let slots = match *self {
            Self::Raw { slots, .. } => slots,
            Self::Dry(stack) => [Some(stack), None, None, None],
            Self::Meal(_) | Self::Empty | Self::Brine { .. } => {
                [None; Self::SLOTS]
            },
        };
        slots.into_iter().flatten()
    }

    /// Tell how long this many portions take.
    pub fn hours(portions: u16) -> f32 {
        Self::BASE_HOURS
            + Self::PORTION_HOURS * f32::from(portions.saturating_sub(1))
    }

    /// Tell how long these ingredients take. One slot shows the number of portions, even
    /// where everything boils down to a single stack.
    pub fn time(slots: &[Option<ItemStack>; Self::SLOTS]) -> f32 {
        let first = slots.iter().flatten().next();
        Self::hours(first.map_or(0, |stack| stack.count))
    }

    /// Cook the ingredients for some hours over the fire, and tell whether they are done.
    ///
    /// The recipe matters only at the start and in the end. In between the time just goes
    /// on, because every change to the ingredients sets it back.
    fn boil(&mut self, hours: f64, content: &Content) -> bool {
        let (slots, cooked_hours) = match self {
            Self::Raw {
                slots,
                cooked_hours,
            } => (slots, cooked_hours),
            Self::Brine { cooked_hours } => {
                *cooked_hours += hours;
                let left = f64::from(Brine::HOURS) - *cooked_hours;
                let done = left <= FireState::SLACK_HOURS;
                if done {
                    let salt = Brine::find(content).and_then(|brine| {
                        ItemStack::fresh(brine.salt, Brine::YIELD, content)
                    });
                    *self = salt.map_or(Self::Empty, Self::Dry);
                }
                return done;
            },
            _ => return false,
        };
        if slots.iter().all(Option::is_none) {
            return false;
        }
        let needed = f64::from(Self::time(slots));
        let done = *cooked_hours + hours + FireState::SLACK_HOURS >= needed;
        if *cooked_hours > 0. && !done {
            *cooked_hours += hours;
            return false;
        }
        let Ok(meal) = content.meals.mix(slots, content) else {
            *cooked_hours = 0.;
            return false;
        };
        if !done {
            *cooked_hours += hours;
        } else if meal.meal.is_some() {
            *self = Self::Meal(meal);
        } else {
            *self = Self::Dry(meal);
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
            // Some meals keep longer in there than others.
            let recipe = served
                .meal
                .and_then(|meal| content.meals.kind(&meal, &content.items));
            let item = recipe
                .and_then(|recipe| recipe.preserve)
                .unwrap_or(vessel.meal);
            let into = food(item)?;
            taken = meal.count.min(vessel.portions.into());
            served.spoil = Some(into.as_stale_as(&food(meal.item)?, spoil));
            served.item = item;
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
    pub fn rounded(mut self, kind: Hearth) -> Self {
        match &mut self {
            Self::Rack(rack) => {
                let step = f64::from(kind.cook_hours()) / 100.;
                rack.cooked_hours = (rack.cooked_hours / step).round() * step;
            },
            Self::Pot(
                Pot::Raw { cooked_hours, .. } | Pot::Brine { cooked_hours },
            ) => {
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

impl<S> PitTop<S> {
    /// Convert the food, which may be unknown. A pot survives the loss of its contents.
    fn map_stack<T>(
        self,
        mut convert: impl FnMut(S) -> Option<T>,
    ) -> Option<PitTop<T>> {
        Some(match self {
            Self::Rack(rack) => PitTop::Rack(Rack {
                stack: convert(rack.stack)?,
                cooked_hours: rack.cooked_hours,
            }),
            Self::Pot(pot) => PitTop::Pot(match pot {
                Pot::Raw {
                    slots,
                    mut cooked_hours,
                } => {
                    let slots = slots.map(|slot| {
                        let stack = convert(slot?);
                        if stack.is_none() {
                            // What is left is something else.
                            cooked_hours = 0.;
                        }
                        stack
                    });
                    Pot::Raw {
                        slots,
                        cooked_hours,
                    }
                },
                Pot::Meal(meal) => convert(meal).map_or(Pot::Empty, Pot::Meal),
                Pot::Dry(rest) => convert(rest).map_or(Pot::Empty, Pot::Dry),
                Pot::Brine { cooked_hours } => Pot::Brine { cooked_hours },
                Pot::Empty => Pot::Empty,
            }),
        })
    }
}

impl<S> FireState<S> {
    /// Read the same remaining duration for all clock corrections.
    pub fn hours_left(&self) -> f32 {
        match self {
            Self::Torch { hours_left } | Self::Kiln { hours_left, .. } => {
                *hours_left
            },
            Self::Pit { fuel_hours, .. } => *fuel_hours,
            Self::Oven { fuel_hours, .. } => {
                *fuel_hours / Hearth::Oven.fuel_rate()
            },
        }
    }

    /// Tell the kind of a fire that takes fuel and food.
    pub fn hearth(&self) -> Option<Hearth> {
        match self {
            Self::Pit { .. } => Some(Hearth::Pit),
            Self::Oven { .. } => Some(Hearth::Oven),
            Self::Torch { .. } | Self::Kiln { .. } => None,
        }
    }

    /// Convert the food or the logs, which may be unknown, and keep the exact timers.
    pub(crate) fn map_stack<T>(
        self,
        convert: impl FnMut(S) -> Option<T>,
    ) -> FireState<T> {
        match self {
            Self::Torch { hours_left } => FireState::Torch { hours_left },
            Self::Pit {
                fuel_hours,
                top,
                ash,
            } => FireState::Pit {
                fuel_hours,
                top: top.and_then(|top| top.map_stack(convert)),
                ash,
            },
            Self::Oven {
                fuel_hours,
                top,
                ash,
                heat,
            } => FireState::Oven {
                fuel_hours,
                top: top.and_then(|top| top.map_stack(convert)),
                ash,
                heat,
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
    /// The fuel that leaves one portion of ash, in hours of a fire pit.
    pub const ASH_HOURS: f32 = 4.;
    /// The ash that finds room below the fire. Any more of it is lost.
    pub const ASH_MAX: f64 = 8.;
    /// Fuel that was added in several parts may fall short of their sum by its rounding.
    const SLACK_HOURS: f64 = 1e-5;
    pub const TORCH_HOURS: f32 = 48.;
    pub const IGNITE_DURATION: Duration = Duration::from_secs(3);

    /// Build a new fire pit or oven without anything in it.
    pub const fn cold(kind: Hearth) -> Self {
        let (fuel_hours, top, ash) = (0., None, 0.);
        match kind {
            Hearth::Pit => Self::Pit {
                fuel_hours,
                top,
                ash,
            },
            Hearth::Oven => Self::Oven {
                fuel_hours,
                top,
                ash,
                heat: 0.,
            },
        }
    }

    /// Tell what stands over the fire of a pit or lies in an oven.
    pub fn top(&self) -> Option<&PitTop> {
        match self {
            Self::Pit { top, .. } | Self::Oven { top, .. } => top.as_ref(),
            Self::Torch { .. } | Self::Kiln { .. } => None,
        }
    }

    /// Count the whole portions of ash.
    #[expect(
        clippy::cast_sign_loss,
        reason = "ash is nonnegative, and rounding down is intended"
    )]
    pub fn ash(&self) -> u8 {
        match self {
            Self::Pit { ash, .. } | Self::Oven { ash, .. } => {
                (ash + Self::SLACK_HOURS) as u8
            },
            Self::Torch { .. } | Self::Kiln { .. } => 0,
        }
    }

    /// Tell how far an oven is from its full heat, from 0 to 100.
    #[expect(clippy::cast_sign_loss, reason = "heat is nonnegative")]
    pub fn heat_percent(&self) -> Option<u8> {
        let Self::Oven { heat, .. } = self else {
            return None;
        };
        let full = Hearth::Oven.preheat_hours();
        Some((heat / full * 100.).round().min(100.) as u8)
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
            Self::Pit { top: Some(top), .. }
            | Self::Oven { top: Some(top), .. } => match top {
                PitTop::Rack(Rack { stack, .. })
                | PitTop::Pot(Pot::Meal(stack) | Pot::Dry(stack)) => {
                    (Some(stack), None)
                },
                PitTop::Pot(Pot::Raw { slots, .. }) => (None, Some(slots)),
                PitTop::Pot(Pot::Empty | Pot::Brine { .. }) => (None, None),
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
        let Some((kind, top)) = self.hearth().zip(self.top()) else {
            return false;
        };
        self.hours_left() > 0.
            && match top {
                PitTop::Rack(rack) => {
                    let def = content.items.def(rack.stack.item);
                    def.is_some_and(|def| kind.product(def).is_some())
                },
                PitTop::Pot(Pot::Brine { .. }) => true,
                PitTop::Pot(Pot::Raw { slots, .. }) => {
                    content.meals.mix(slots, content).is_ok()
                },
                PitTop::Pot(_) => false,
            }
    }

    /// Advance a burning fire, limiting heat exposure to the fuel actually spent.
    pub fn burn(&mut self, hours: f32, content: &Content) -> FireEvents {
        let kind = self.hearth().unwrap_or(Hearth::Pit);
        let (remaining, ash, heat, top) = match self {
            Self::Pit {
                fuel_hours,
                top,
                ash,
            } => (fuel_hours, Some(ash), None, top.as_mut()),
            Self::Oven {
                fuel_hours,
                top,
                ash,
                heat,
            } => (fuel_hours, Some(ash), Some(heat), top.as_mut()),
            Self::Torch { hours_left } | Self::Kiln { hours_left, .. } => {
                (hours_left, None, None, None)
            },
        };
        let spent = (hours.max(0.) * kind.fuel_rate()).min(*remaining);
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
        if let Some(ash) = ash {
            *ash =
                (*ash + spent / f64::from(Self::ASH_HOURS)).min(Self::ASH_MAX);
        }
        let mut hours = spent / f64::from(kind.fuel_rate());
        if let Some(heat) = heat {
            // The dome takes the first heat, and loses it all with the fire.
            let missing = f64::from(kind.preheat_hours() - *heat);
            let taken = missing.clamp(0., hours);
            hours -= taken;
            *heat = if events.went_out {
                0.
            } else {
                *heat + taken as f32
            };
        }
        events.cooked = match top {
            Some(PitTop::Pot(pot)) => pot.boil(hours, content),
            Some(PitTop::Rack(rack)) => rack.cook(kind, hours, content),
            None => false,
        };
        events
    }
}
