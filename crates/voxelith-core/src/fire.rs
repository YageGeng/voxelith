//! Shared burn rules for live fires and elapsed game time on load.
use std::{ops::Range, time::Duration};

use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    BlockId, BlockRegistry, Bloomery, BloomeryDef, CellState, Charring, Chunk,
    Content, ContentError, Dome, DomeDef, Forge, ItemDef, ItemId, ItemRegistry,
    ItemStack, Kiln, LocalIndex, Retort, RetortDef, Smoulder, ToolKind,
    content::Quotable,
};

/// Everything that burns and cooks, as the packs describe it. The IDs are valid only for the
/// registry order that resolved them.
#[derive(Clone, Copy, Debug, TypedBuilder)]
pub struct FireContent {
    pub pit: HearthDef,
    /// Packs can do without one.
    #[builder(default)]
    pub oven: Option<HearthDef>,
    /// Packs can do without one, and then nobody melts any metal.
    #[builder(default)]
    pub forge: Option<ForgeDef>,
    /// Packs can do without charcoal.
    #[builder(default)]
    pub charring: Option<Charring>,
    /// Packs can do without one, and then nobody smelts ore that no crucible melts.
    #[builder(default)]
    pub bloomery: Option<BloomeryDef>,
    /// Packs can do without one, and then nobody makes steel.
    #[builder(default)]
    pub retort: Option<RetortDef>,
    /// Packs can do without one, and then nobody fires more than a pit holds.
    #[builder(default)]
    pub dome: Option<DomeDef>,
    /// The most fuel that a pit or an oven takes, in hours of a fire pit.
    pub fuel_hours: f32,
    pub ash: Ash,
    pub torch: Lamp,
    /// Burns oil. Packs can do without one.
    #[builder(default)]
    pub lamp: Option<Lamp>,
    /// Packs can do without one, and then nobody cooks a meal.
    #[builder(default)]
    pub pot: Option<CookingPot>,
    /// Comes from the file of the kiln.
    #[builder(default)]
    pub kiln: Option<KilnFire>,
}

/// A fire pit or an oven: its two forms in the world, and what its fire can do.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub struct HearthDef {
    pub cold: BlockId,
    pub lit: BlockId,
    /// The most pieces that lie in there at the same time.
    pub batch: u16,
    /// The hours of heat that a batch of any size needs.
    pub cook_hours: f32,
    /// The hours that it burns before the food gets any heat.
    pub preheat_hours: f32,
    /// The fuel that one hour of fire takes, in hours of a fire pit. That makes it one for
    /// the pit itself.
    pub fuel_rate: f32,
    /// How hot the fire gets, in degrees Celsius.
    pub degrees: u16,
}

/// A forge, which burns only coal and has no time of its own for what lies in there.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub struct ForgeDef {
    pub cold: BlockId,
    pub lit: BlockId,
    /// The most ingots that lie in there at the same time.
    pub batch: u16,
    /// The most coal that it takes, in hours of its own.
    pub fuel_hours: f32,
}

/// What burnt fuel leaves behind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ash {
    pub item: Option<ItemId>,
    /// The fuel that leaves one portion, in hours of a fire pit.
    pub hours: f32,
    /// How much finds room below the fire. Any more of it is lost.
    pub most: u8,
}

/// A light that burns out, in the world and in the hand, burning and burnt out.
#[derive(Clone, Copy, Debug, TypedBuilder)]
pub struct Lamp {
    pub lit: BlockId,
    pub spent: BlockId,
    pub item: ItemId,
    pub spent_item: ItemId,
    /// Becomes this light in a fire, like one that has burnt out. Without it no fire helps.
    #[builder(default)]
    pub stick: Option<ItemId>,
    pub hours: f32,
    /// Whether it goes on burning in the rain.
    #[builder(default)]
    pub rainproof: bool,
}

/// The kinds of fire that take fuel and something to heat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hearth {
    Pit,
    /// Has to get hot first. Then it takes more at once, for less fuel.
    Oven,
    /// Burns only coal, and heats metal instead of food.
    Forge,
    /// Smelts one load of ore from its lighting to its end.
    Bloomery,
    /// Bakes what lies in the closed casket above it for days.
    Retort,
    /// Fires everything that stands in the chamber of bricks around it.
    Dome,
}

impl Quotable for HearthDef {
    /// Tell how much fits on this kind of rack, and how long it takes.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match field {
            "rack" => self.batch.to_string(),
            "cook" => self.cook_hours.to_string(),
            "preheat" => self.preheat_hours.to_string(),
            "burns" => self.fuel_rate.recip().to_string(),
            "degrees" => self.degrees.to_string(),
            _ => return None,
        })
    }
}

impl Quotable for ForgeDef {
    /// Tell how much fits between the coals. How hot they get is up to the coal.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match field {
            "rack" => self.batch.to_string(),
            "fuel" => self.fuel_hours.to_string(),
            _ => return None,
        })
    }
}

impl Hearth {
    pub const ALL: [Self; 6] = [
        Self::Pit,
        Self::Oven,
        Self::Forge,
        Self::Bloomery,
        Self::Retort,
        Self::Dome,
    ];

    /// Tell what this fire makes of a piece of food.
    pub fn product(self, item: &ItemDef) -> Option<ItemId> {
        match self {
            Self::Pit => item.heat.cooks_into,
            Self::Oven => item.heat.bakes_into.or(item.heat.cooks_into),
            Self::Forge | Self::Bloomery | Self::Retort | Self::Dome => None,
        }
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
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub struct CookingPot {
    pub filled: ItemId,
    pub empty: ItemId,
    /// The time for a single portion, and for each one more.
    pub hours: f32,
    pub portion_hours: f32,
    /// Packs can do without salt.
    #[builder(default)]
    pub brine: Option<Brine>,
}

/// The pot with salt water, and what is left when that has boiled away.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub struct Brine {
    pub pot: ItemId,
    pub salt: ItemId,
    /// How much salt one pot of sea water gives.
    pub count: u16,
    /// How long it boils.
    pub hours: f32,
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

    /// Require a description of fire, without which nobody can play.
    fn try_from(content: &Content) -> Result<Self, Self::Error> {
        content.fire.ok_or_else(|| {
            tracing::error!("no pack on both sides tells how fires burn");
            ContentError::MissingFire
        })
    }
}

impl Quotable for Brine {
    /// Tell what is left of a pot of sea water, and when.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match field {
            "hours" => self.hours.to_string(),
            "salt" => self.count.to_string(),
            _ => return None,
        })
    }
}

impl Quotable for CookingPot {
    /// Tell what goes into a pot, and how long it cooks.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match field {
            "slots" => Pot::SLOTS.to_string(),
            "portions" => Pot::PORTIONS.to_string(),
            "hours" => self.hours.to_string(),
            "more" => Self::minutes(self.portion_hours.into()).to_string(),
            _ => return None,
        })
    }
}

impl CookingPot {
    /// Tell how long these ingredients take. One slot shows the number of portions, even
    /// where everything boils down to a single stack.
    pub fn time(&self, slots: &[Option<ItemStack>; Pot::SLOTS]) -> f32 {
        let first = slots.iter().flatten().next();
        let more = first.map_or(0, |stack| stack.count.saturating_sub(1));
        self.hours + self.portion_hours * f32::from(more)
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
    /// A burning torch or lamp works at once and stays in the hand.
    Torch,
    /// Rubbing takes time and wears the drill.
    Drill(ItemStack),
}

/// A click selects exactly one action. Only the server performs transfers.
#[expect(
    clippy::large_enum_variant,
    reason = "one click makes a single action, which lives as long as the click"
)]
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

impl Quotable for FireContent {
    /// Tell what a fire pit does, and how fires start, burn and leave ash.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match field {
            "fuel" => self.fuel_hours.to_string(),
            "torch" => self.torch.hours.to_string(),
            "lamp" => self.lamp?.hours.to_string(),
            "drill" => FireState::IGNITE_DURATION.as_secs_f64().to_string(),
            "ash" => self.ash.hours.to_string(),
            "ashes" => self.ash.most.to_string(),
            _ => return self.pit.quote(field),
        })
    }
}

impl FireContent {
    /// Add the kiln, whose own file says when it burns.
    pub(crate) fn with_kiln(self, kiln: Option<&Kiln>) -> Self {
        let kiln = kiln.map(KilnFire::from);
        Self { kiln, ..self }
    }

    /// List the lights that burn out.
    pub fn lamps(&self) -> impl Iterator<Item = &Lamp> {
        std::iter::once(&self.torch).chain(&self.lamp)
    }

    /// Find the light that burns in this block.
    fn burning(&self, block: BlockId) -> Option<&Lamp> {
        self.lamps().find(|lamp| lamp.lit == block)
    }

    /// Tell what a block becomes in water, which puts out any light.
    pub fn drenched(&self, block: BlockId) -> BlockId {
        self.burning(block).map_or(block, |lamp| lamp.spent)
    }

    /// Look up a kind of fire that food cooks over, which those for metal are not. Only the
    /// pit is always there.
    pub fn def(&self, kind: Hearth) -> Option<&HearthDef> {
        match kind {
            Hearth::Pit => Some(&self.pit),
            Hearth::Oven => self.oven.as_ref(),
            Hearth::Forge
            | Hearth::Bloomery
            | Hearth::Retort
            | Hearth::Dome => None,
        }
    }

    /// Name the cold and the burning block of a kind of fire that takes fuel.
    pub fn looks(&self, kind: Hearth) -> Option<[BlockId; 2]> {
        match kind {
            Hearth::Pit | Hearth::Oven => {
                self.def(kind).map(|def| [def.cold, def.lit])
            },
            Hearth::Forge => self.forge.map(|def| [def.cold, def.lit]),
            Hearth::Bloomery => self.bloomery.map(|def| [def.cold, def.lit]),
            Hearth::Retort => self.retort.map(|def| [def.cold, def.lit]),
            Hearth::Dome => self.dome.map(|def| [def.cold, def.lit]),
        }
    }

    /// Distinguish fire pits, ovens, forges and furnaces from unrelated targets without looking up
    /// codes, and tell whether they burn.
    pub fn hearth(&self, block: BlockId) -> Option<(Hearth, bool)> {
        Hearth::ALL.into_iter().find_map(|kind| {
            let looks = self.looks(kind)?;
            let form = looks.iter().position(|&look| look == block)?;
            Some((kind, form == 1))
        })
    }

    /// Tell whether a saved fire can belong to this block. A pit or an oven burns only with
    /// fuel, and an oven is hot only while it burns.
    pub(crate) fn fits(&self, block: BlockId, fire: &FireState) -> bool {
        match (self.hearth(block), fire) {
            (Some((kind, true)), _) => {
                fire.hearth() == Some(kind) && fire.hours_left(self) > 0.
            },
            (Some((Hearth::Oven, false)), FireState::Oven { heat, .. }) => {
                *heat == 0.
            },
            (Some((kind, false)), _) => fire.hearth() == Some(kind),
            (None, FireState::Torch { .. }) => self.burning(block).is_some(),
            (None, FireState::Kiln { .. }) => self.kiln_lit(block).is_some(),
            (None, FireState::Pile(_)) => self.smoulders(block),
            (None, _) => false,
        }
    }

    /// Tell a burning kiln from one that waits for fire. Earlier stages have no clock.
    pub fn kiln_lit(&self, block: BlockId) -> Option<bool> {
        let kiln = self.kiln?;
        (block == kiln.ready || block == kiln.lit).then_some(block == kiln.lit)
    }

    /// Recognize a burning pile of firewood.
    pub fn smoulders(&self, block: BlockId) -> bool {
        self.charring.is_some_and(|it| it.lit == block)
    }

    /// Tell whether a hearth, a kiln or a pile of firewood burns. No other block shows its
    /// time to the players.
    pub fn is_lit(&self, block: BlockId) -> Option<bool> {
        let hearth = self.hearth(block).map(|(_, lit)| lit);
        let pile = || self.smoulders(block).then_some(true);
        hearth.or_else(|| self.kiln_lit(block)).or_else(pile)
    }

    /// Find out how a stack would light a fire.
    pub fn lighter(
        &self,
        stack: &ItemStack,
        items: &ItemRegistry,
    ) -> Option<Lighter> {
        if self.lamps().any(|lamp| lamp.item == stack.item) {
            Some(Lighter::Torch)
        } else {
            (stack.usable_tool(items) == Some(ToolKind::Firestarter))
                .then_some(Lighter::Drill(*stack))
        }
    }

    /// Return the burning form of a hearth, a kiln or a pile that waits for its fire.
    pub fn kindled(&self, cell: CellState) -> Option<CellState> {
        let block = cell.block;
        let hearth = self.hearth(block).filter(|(_, lit)| !lit);
        let hearth = hearth.and_then(|(kind, _)| self.looks(kind));
        let kiln = || self.kiln.filter(|kiln| block == kiln.ready);
        let pile = || self.charring.filter(|it| it.logs(block).is_some());
        let block = hearth
            .map(|[_, lit]| lit)
            .or_else(|| Some(kiln()?.lit))
            .or_else(|| Some(pile()?.lit))?;
        Some(CellState { block, ..cell })
    }

    /// Return what is left of a burning cell without its fire, and nothing for any other.
    /// Neither time nor rain puts out a pile of firewood.
    pub fn extinguished(&self, cell: CellState) -> Option<CellState> {
        let block = cell.block;
        let hearth = self.hearth(block).filter(|(_, lit)| *lit);
        let hearth = hearth.and_then(|(kind, _)| self.looks(kind));
        let kiln = || self.kiln.filter(|kiln| block == kiln.lit);
        let block = hearth
            .map(|[cold, _]| cold)
            .or_else(|| Some(self.burning(block)?.spent))
            .or_else(|| Some(kiln()?.ready))?;
        Some(CellState { block, ..cell })
    }

    /// Return what rain leaves of a burning cell. The dome of an oven, the chimney of a
    /// furnace and the walls of the others keep it off, and some lights do not mind.
    pub fn doused(&self, cell: CellState) -> Option<CellState> {
        let roofs = [
            self.oven.map(|oven| oven.lit),
            self.bloomery.map(|bloomery| bloomery.lit),
            self.retort.map(|retort| retort.lit),
            self.dome.map(|dome| dome.lit),
        ];
        let covered = roofs.contains(&Some(cell.block));
        let lamp = self.burning(cell.block).is_some_and(|it| it.rainproof);
        self.extinguished(cell).filter(|_| !covered && !lamp)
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
        let fired = cell.inner.and_then(|raw| blocks.def(raw)?.fires_in_pit());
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
        let before = chunk.get(index);
        let old = chunk.fires.remove(&index);
        chunk.set_edited(index, cell);
        if let Some((kind, _)) = self.hearth(block) {
            let kept = old.filter(|old| old.hearth() == Some(kind));
            let fire = kept.unwrap_or(FireState::cold(kind));
            chunk.fires.insert(index, fire);
            return Vec::new();
        }
        if let Some(lamp) = self.burning(block) {
            let hours_left = lamp.hours;
            chunk.fires.insert(index, FireState::Torch { hours_left });
        }
        if self.smoulders(block) {
            // Whoever watches the piles starts the clock of a new one.
            let logs = self.charring.and_then(|it| it.logs(before));
            let new = Smoulder::builder().logs(logs.unwrap_or(Charring::FULL));
            let kept = old.filter(|old| matches!(old, FireState::Pile(_)));
            let pile = kept.unwrap_or(FireState::Pile(new.build()));
            chunk.fires.insert(index, pile);
            return Vec::new();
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
        let ash = self.ash.item.zip(Some(old.ash()).filter(|&ash| ash > 0));
        let ash = ash.map(|(item, count)| {
            ItemStack::builder().item(item).count(count.into()).build()
        });
        let mut left: Vec<_> = ash.into_iter().collect();
        match old {
            FireState::Pile(pile) => {
                left.extend(
                    self.charring.iter().flat_map(|it| pile.remains(it)),
                );
            },
            FireState::Forge(mut forge) => left.extend(forge.take()),
            FireState::Bloomery(mut bloomery) => {
                let def = self.bloomery.as_ref();
                left.extend(def.and_then(|def| bloomery.take(def)));
                left.extend(bloomery.unload());
            },
            FireState::Retort(mut retort) => {
                let def = self.retort.as_ref();
                left.extend(def.into_iter().flat_map(|it| retort.spill(it)));
            },
            _ => {},
        }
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
        if lit
            && [self.torch.stick, Some(self.torch.spent_item)]
                .contains(&Some(stack.item))
        {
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
        let batch = self.def(kind)?.batch;
        (kind.product(def).is_some()
            && raw
                .is_none_or(|raw| raw.item == stack.item && raw.count < batch))
        .then_some(PitAction::PutRack(*stack))
    }
}

/// The block ID determines whether a pit, an oven or a kiln burns. Only lit torches and
/// lamps carry state.
///
/// Saves refer to the variants by their position, so new ones go to the end.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum FireState<S = ItemStack> {
    Pit(Coals<S>),
    /// Any light that burns out. The block tells which one.
    Torch {
        hours_left: f32,
    },
    Kiln {
        hours_left: f32,
        /// The last material, which comes back until the first fire takes it.
        logs: Option<S>,
    },
    Oven {
        /// Never with a pot on top.
        coals: Coals<S>,
        /// How long it has been getting hot, at most [`HearthDef::preheat_hours`].
        heat: f32,
    },
    /// A burning pile of firewood, which needs no fuel but itself.
    Pile(Smoulder),
    Forge(Forge<S>),
    Bloomery(Bloomery<S>),
    Retort(Retort<S>),
    Dome(Dome),
}

/// The fuel, the food and the ash of a pit or an oven.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Coals<S = ItemStack> {
    pub fuel_hours: f32,
    pub top: Option<PitTop<S>>,
    /// Portions of ash, of which players can take only whole ones. Fine enough to add up the
    /// short steps of the fire without a loss.
    pub ash: f64,
}

impl<S> Default for Coals<S> {
    /// A cold hearth with nothing in it.
    fn default() -> Self {
        Self {
            fuel_hours: 0.,
            top: None,
            ash: 0.,
        }
    }
}

impl<S> Coals<S> {
    /// Convert the food, which may be unknown, and keep the exact timers.
    fn map_stack<T>(self, convert: impl FnMut(S) -> Option<T>) -> Coals<T> {
        Coals {
            fuel_hours: self.fuel_hours,
            top: self.top.and_then(|top| top.map_stack(convert)),
            ash: self.ash,
        }
    }

    /// Whether the fuel and the ash are amounts that can be.
    pub(crate) fn is_valid(&self) -> bool {
        let time = |hours: f64| hours.is_finite() && hours >= 0.;
        time(self.fuel_hours.into()) && time(self.ash)
    }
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
        /// Nothing if no meal comes of them, which [`FireState::settle_pot`] finds out.
        cooked_hours: Option<f64>,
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
    pub fn percent(&self, kind: Hearth, content: &Content) -> u8 {
        let raw = |item| kind.product(content.items.def(item)?);
        let fires = content.fire.filter(|_| raw(self.stack.item).is_some());
        let Some(def) = fires.as_ref().and_then(|fires| fires.def(kind)) else {
            return 100;
        };
        let percent = self.cooked_hours / f64::from(def.cook_hours) * 100.;
        percent.round().min(100.) as u8
    }

    /// Lay more of the same food on, and tell how many pieces found room.
    ///
    /// All pieces share one progress, and the new ones have none. The heat so far therefore
    /// spreads over all of them, or raw food would be done as soon as the first piece.
    pub fn add(&mut self, food: ItemStack, batch: u16) -> u16 {
        let before = f64::from(self.stack.count);
        let moved = self.stack.merge_from(food, batch);
        self.cooked_hours *= before / f64::from(self.stack.count.max(1));
        moved
    }

    /// Give the food some hours of heat, and tell whether it has become something else.
    ///
    /// Finished food has no product and retains its existing spoilage.
    fn cook(&mut self, kind: Hearth, hours: f64, content: &Content) -> bool {
        // An oven can take all of the heat for itself.
        if hours <= 0. {
            return false;
        }
        let product =
            |rack: &Self| kind.product(content.items.def(rack.stack.item)?);
        let fires = content.fire.as_ref();
        let Some(def) = fires.and_then(|fires| fires.def(kind)) else {
            return false;
        };
        let needed = f64::from(def.cook_hours);
        let mut heat = hours;
        let mut cooked = false;
        while let Some(next) = product(self) {
            self.cooked_hours += std::mem::take(&mut heat);
            let over = self.cooked_hours - needed;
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
    // These shape the screen, the messages and the vessels of the packs. Everything that only
    // takes time is up to `CookingPot`.
    pub const SLOTS: usize = 4;
    /// The first slots, which decide what kind of meal it is.
    pub const BASE: usize = 2;
    /// How many pieces of its ingredient one slot takes, and how many bowls a pot fills.
    pub const PORTIONS: u16 = 6;
    /// The most that is left when full slots boil dry.
    pub(crate) const DRY_MAX: u16 = Self::PORTIONS * Self::SLOTS as u16;

    /// A pot of water without anything in it.
    pub const WATER: Self = Self::Raw {
        slots: [None; Self::SLOTS],
        cooked_hours: None,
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

    /// Cook the ingredients for some hours over the fire, and tell whether they are done.
    ///
    /// The recipe matters only in the end. Until then the time just goes on, because every
    /// change to the ingredients sets it back.
    fn boil(&mut self, hours: f64, content: &Content) -> bool {
        let Some(rules) = content.fire.as_ref().and_then(|fires| fires.pot)
        else {
            return false;
        };
        let (cooked_hours, needed) = match self {
            Self::Raw {
                slots,
                cooked_hours: Some(cooked_hours),
            } => (cooked_hours, rules.time(slots)),
            Self::Brine { cooked_hours } => {
                (cooked_hours, rules.brine.map_or(0., |brine| brine.hours))
            },
            _ => return false,
        };
        *cooked_hours += hours;
        if *cooked_hours + FireState::SLACK_HOURS < f64::from(needed) {
            return false;
        }
        let made = match self {
            Self::Raw { slots, .. } => {
                let mixed = content.meals.mix(slots, content).ok();
                mixed.map(|made| match made.meal {
                    Some(_) => Self::Meal(made),
                    None => Self::Dry(made),
                })
            },
            _ => {
                let salt = rules.brine.and_then(|brine| {
                    ItemStack::fresh(brine.salt, brine.count, content)
                });
                Some(salt.map_or(Self::Empty, Self::Dry))
            },
        };
        // Nothing comes of it only if somebody has changed the slots behind our back.
        if let Self::Raw { cooked_hours, .. } = self {
            *cooked_hours = None;
        }
        made.map(|made| *self = made).is_some()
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
        if let Some(holds) = content.items.def(vessel)?.holds {
            let food = |item| content.items.def(item)?.food;
            let spoil = served.spoil.unwrap_or_default();
            // Some meals keep longer in there than others.
            let recipe = served
                .meal
                .and_then(|meal| content.meals.kind(&meal, &content.items));
            let item = recipe
                .and_then(|recipe| recipe.preserved_in(vessel, &content.items))
                .unwrap_or(holds.meal);
            let into = food(item)?;
            taken = meal.count.min(holds.portions.into());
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
    pub fn rounded(mut self, def: &HearthDef) -> Self {
        match &mut self {
            Self::Rack(rack) => {
                let step = f64::from(def.cook_hours) / 100.;
                rack.cooked_hours = (rack.cooked_hours / step).round() * step;
            },
            Self::Pot(
                Pot::Raw {
                    cooked_hours: Some(cooked_hours),
                    ..
                }
                | Pot::Brine { cooked_hours },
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

impl FireEvents {
    /// Burn up to `wanted` hours of `fuel`, and tell how much it really lost: the difference
    /// in `f64`, so that heat and ash run out exactly together with the fuel.
    pub(crate) fn spend(fuel: &mut f32, wanted: f32) -> f64 {
        let spent = wanted.max(0.).min(*fuel);
        if spent <= 0. {
            return 0.;
        }
        let before = f64::from(*fuel);
        *fuel -= spent;
        before - f64::from(*fuel)
    }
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
                            cooked_hours = None;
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
    pub fn hours_left(&self, fires: &FireContent) -> f32 {
        match self {
            Self::Torch { hours_left } | Self::Kiln { hours_left, .. } => {
                *hours_left
            },
            Self::Pit(coals) => coals.fuel_hours,
            Self::Oven { coals, .. } => {
                coals.fuel_hours / fires.oven.map_or(1., |oven| oven.fuel_rate)
            },
            Self::Forge(forge) => forge.fuel_hours,
            Self::Bloomery(bloomery) => bloomery.hours_left,
            Self::Retort(retort) => retort.fuel_hours,
            Self::Dome(dome) => dome.fuel_hours,
            // It goes on until somebody opens it.
            Self::Pile(_) => 0.,
        }
    }

    /// Tell the kind of a fire that takes fuel and food.
    pub fn hearth(&self) -> Option<Hearth> {
        match self {
            Self::Pit(_) => Some(Hearth::Pit),
            Self::Oven { .. } => Some(Hearth::Oven),
            Self::Forge(_) => Some(Hearth::Forge),
            Self::Bloomery(_) => Some(Hearth::Bloomery),
            Self::Retort(_) => Some(Hearth::Retort),
            Self::Dome(_) => Some(Hearth::Dome),
            Self::Torch { .. } | Self::Kiln { .. } | Self::Pile(_) => None,
        }
    }

    /// The fuel, the food and the ash of a pit or an oven.
    pub fn coals(&self) -> Option<&Coals<S>> {
        match self {
            Self::Pit(coals) | Self::Oven { coals, .. } => Some(coals),
            Self::Torch { .. }
            | Self::Kiln { .. }
            | Self::Pile(_)
            | Self::Forge(_)
            | Self::Bloomery(_)
            | Self::Retort(_)
            | Self::Dome(_) => None,
        }
    }

    /// Borrow the fuel, the food and the ash of a pit or an oven.
    pub fn coals_mut(&mut self) -> Option<&mut Coals<S>> {
        match self {
            Self::Pit(coals) | Self::Oven { coals, .. } => Some(coals),
            Self::Torch { .. }
            | Self::Kiln { .. }
            | Self::Pile(_)
            | Self::Forge(_)
            | Self::Bloomery(_)
            | Self::Retort(_)
            | Self::Dome(_) => None,
        }
    }

    /// Convert the food or the logs, which may be unknown, and keep the exact timers.
    pub(crate) fn map_stack<T>(
        self,
        convert: impl FnMut(S) -> Option<T>,
    ) -> FireState<T> {
        match self {
            Self::Torch { hours_left } => FireState::Torch { hours_left },
            Self::Pit(coals) => FireState::Pit(coals.map_stack(convert)),
            Self::Oven { coals, heat } => FireState::Oven {
                coals: coals.map_stack(convert),
                heat,
            },
            Self::Kiln { hours_left, logs } => FireState::Kiln {
                hours_left,
                logs: logs.and_then(convert),
            },
            Self::Pile(pile) => FireState::Pile(pile),
            Self::Forge(forge) => FireState::Forge(forge.map_stack(convert)),
            Self::Bloomery(bloomery) => {
                FireState::Bloomery(bloomery.map_stack(convert))
            },
            Self::Retort(retort) => {
                FireState::Retort(retort.map_stack(convert))
            },
            Self::Dome(dome) => FireState::Dome(dome),
        }
    }
}

impl FireState {
    /// Fuel that was added in several parts may fall short of their sum by its rounding.
    const SLACK_HOURS: f64 = 1e-5;
    /// How long a hand turns the drill, like for everything else that it holds.
    pub const IGNITE_DURATION: Duration = Duration::from_secs(3);

    /// Build a new hearth without anything in it.
    pub fn cold(kind: Hearth) -> Self {
        match kind {
            Hearth::Pit => Self::Pit(Coals::default()),
            Hearth::Oven => Self::Oven {
                coals: Coals::default(),
                heat: 0.,
            },
            Hearth::Forge => Self::Forge(Forge::builder().build()),
            Hearth::Bloomery => Self::Bloomery(Bloomery::builder().build()),
            Hearth::Retort => Self::Retort(Retort::builder().build()),
            Hearth::Dome => Self::Dome(Dome::builder().build()),
        }
    }

    /// Tell what stands over the fire of a pit or lies in an oven.
    pub fn top(&self) -> Option<&PitTop> {
        self.coals()?.top.as_ref()
    }

    /// Count the whole portions of ash.
    #[expect(
        clippy::cast_sign_loss,
        reason = "ash is nonnegative, and rounding down is intended"
    )]
    pub fn ash(&self) -> u8 {
        self.coals()
            .map_or(0, |coals| (coals.ash + Self::SLACK_HOURS) as u8)
    }

    /// Forget the ash, for packs without an item for it.
    pub(crate) fn clear_ash(&mut self) {
        if let Some(coals) = self.coals_mut() {
            coals.ash = 0.;
        }
    }

    /// Tell how far an oven is from its full heat, from 0 to 100.
    #[expect(clippy::cast_sign_loss, reason = "heat is nonnegative")]
    pub fn heat_percent(&self, fires: &FireContent) -> Option<u8> {
        let Self::Oven { heat, .. } = self else {
            return None;
        };
        let full = fires.oven?.preheat_hours;
        // Some ovens may need no time at all.
        let share = if full > 0. { heat / full } else { 1. };
        Some((share * 100.).round().min(100.) as u8)
    }

    /// Show a pit or an oven the way that a click on it looks at it.
    pub fn view(
        &self,
        lit: bool,
        fires: &FireContent,
    ) -> Option<HearthView<'_>> {
        Some(
            HearthView::builder()
                .kind(self.hearth()?)
                .lit(lit)
                .fuel(self.hours_left(fires))
                .top(self.top())
                .ash(self.ash())
                .build(),
        )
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
            Self::Pit(Coals {
                top: Some(PitTop::Pot(pot)),
                ..
            }) => Some(pot),
            _ => None,
        }
    }

    /// Borrow all the food on a pit, on its rack or in its pot.
    pub fn food_mut(&mut self) -> impl Iterator<Item = &mut ItemStack> {
        let top = self.coals_mut().and_then(|coals| coals.top.as_mut());
        let (one, slots) = match top {
            Some(top) => match top {
                PitTop::Rack(Rack { stack, .. })
                | PitTop::Pot(Pot::Meal(stack) | Pot::Dry(stack)) => {
                    (Some(stack), None)
                },
                PitTop::Pot(Pot::Raw { slots, .. }) => (None, Some(slots)),
                PitTop::Pot(Pot::Empty | Pot::Brine { .. }) => (None, None),
            },
            None => (None, None),
        };
        one.into_iter().chain(slots.into_iter().flatten().flatten())
    }

    /// Look at a pot again after its contents have changed or rotted. A meal that is none any
    /// more leaves it empty, and only ingredients that make something have a time.
    pub fn settle_pot(&mut self, content: &Content) {
        match self.pot_mut() {
            Some(pot @ Pot::Meal(ItemStack { meal: None, .. })) => {
                *pot = Pot::Empty;
            },
            Some(Pot::Raw {
                slots,
                cooked_hours,
            }) => {
                let mixed = content.meals.mix(slots, content).ok();
                *cooked_hours = mixed.map(|_| cooked_hours.unwrap_or_default());
            },
            _ => {},
        }
    }

    /// Tell whether more heat would change the food on a pit that has fuel.
    fn cooks(&self, content: &Content) -> bool {
        let hearth = self.hearth().zip(self.top());
        let Some(((kind, top), fires)) = hearth.zip(content.fire) else {
            return false;
        };
        self.hours_left(&fires) > 0.
            && match top {
                PitTop::Rack(rack) => {
                    let def = content.items.def(rack.stack.item);
                    def.is_some_and(|def| kind.product(def).is_some())
                },
                PitTop::Pot(Pot::Brine { .. }) => true,
                PitTop::Pot(Pot::Raw { cooked_hours, .. }) => {
                    cooked_hours.is_some()
                },
                PitTop::Pot(_) => false,
            }
    }

    /// Advance a burning fire, limiting heat exposure to the fuel actually spent. A pile of
    /// firewood counts its time by [`Smoulder::pass`] instead.
    pub fn burn(&mut self, hours: f32, content: &Content) -> FireEvents {
        let fires = content.fire.as_ref();
        let kind = self.hearth();
        let def = kind.zip(fires).and_then(|(kind, fires)| fires.def(kind));
        // A torch and a kiln count plain hours.
        let rate = def.map_or(1., |def| def.fuel_rate);
        let (remaining, ash, heat, top) = match self {
            Self::Pit(Coals {
                fuel_hours,
                top,
                ash,
            }) => (fuel_hours, Some(ash), None, top.as_mut()),
            Self::Oven {
                coals:
                    Coals {
                        fuel_hours,
                        top,
                        ash,
                    },
                heat,
            } => (fuel_hours, Some(ash), Some(heat), top.as_mut()),
            Self::Torch { hours_left } | Self::Kiln { hours_left, .. } => {
                (hours_left, None, None, None)
            },
            Self::Forge(forge) => return forge.burn(hours, content),
            Self::Bloomery(bloomery) => return bloomery.burn(hours, content),
            Self::Retort(retort) => return retort.burn(hours, content),
            Self::Dome(dome) => return dome.burn(hours, content),
            Self::Pile(_) => return FireEvents::default(),
        };
        let spent = FireEvents::spend(remaining, hours.max(0.) * rate);
        if spent <= 0. {
            return FireEvents::default();
        }
        let mut events = FireEvents {
            went_out: *remaining <= 0.,
            cooked: false,
        };
        // Without an item for it, nobody could ever take the ash away.
        let rule = fires.map(|it| it.ash).filter(|it| it.item.is_some());
        if let Some((ash, rule)) = ash.zip(rule) {
            *ash = (*ash + spent / f64::from(rule.hours)).min(rule.most.into());
        }
        let mut hours = spent / f64::from(rate);
        if let Some(heat) = heat {
            // The dome takes the first heat, and loses it all with the fire.
            let full = def.map_or(0., |def| def.preheat_hours);
            let missing = f64::from(full - *heat);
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
            Some(PitTop::Rack(rack)) => {
                kind.is_some_and(|kind| rack.cook(kind, hours, content))
            },
            None => false,
        };
        events
    }
}
