//! Heat metal in a bed of coal, in a crucible or right in the embers.
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    Bellows, Blend, Content, FireContent, FireEvents, Hot, Inventory, ItemDef,
    ItemRegistry, ItemStack, Lighter, Load, Melt, Metal, Temper,
    content::Quotable,
};

/// The coals and the one thing that lies in them.
///
/// While the fire burns, `heat` is the temperature at this moment. Afterwards it is that of the
/// hour `at`, from which everything cools like in the open.
#[derive(
    Clone, Copy, Debug, PartialEq, Serialize, Deserialize, TypedBuilder,
)]
pub struct Forge<S = ItemStack> {
    #[builder(default)]
    pub fuel_hours: f32,
    /// A crucible, some ingots or a piece in work. None of them knows its own heat in here.
    #[builder(default)]
    pub work: Option<S>,
    #[builder(default = Hot::COLD.into())]
    pub heat: f64,
    #[builder(default)]
    pub at: f64,
    /// How hot the coals get, which can be a blend of several kinds.
    #[builder(default)]
    pub embers: Embers,
    /// The hour up to which bellows blow into the coals.
    #[builder(default)]
    pub blown: f64,
}

/// How hot the fire of some coal gets, in degrees Celsius.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Embers {
    /// Deep between the coals, where a crucible stands.
    pub burns: u16,
    /// On top of them, where ingots and pieces in work lie.
    pub rests: u16,
    /// The same while bellows blow.
    pub blown: u16,
}

/// One piece of a fuel that is good enough for metal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coal {
    /// How long it keeps a forge hot.
    pub hours: f32,
    pub embers: Embers,
}

/// What a click on a forge depends on, for the server and for the clients.
#[derive(Clone, Copy, Debug, TypedBuilder)]
pub struct ForgeView<'a> {
    pub lit: bool,
    /// The hours that the coal still lasts.
    pub fuel: f32,
    #[builder(default)]
    pub work: Option<&'a ItemStack>,
    /// See [`Forge::shown`].
    pub degrees: u16,
}

/// What one click does at a forge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ForgeAction {
    Light(Lighter),
    AddFuel(Coal),
    /// Lay so many pieces out of the hand into the coals.
    Put(u16),
    /// Let so many pieces fall into the crucible.
    Fill(u16),
    Take,
}

/// Why a click that means the forge does nothing there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForgeStop {
    /// It is too hot to touch without tongs.
    Tongs,
    /// Wood never gets hot enough.
    Wood,
    /// No more coal fits.
    Stoked,
    /// Something else lies there, or no more of the same fits.
    Taken,
    /// There are too many metals in the crucible.
    Mixed,
    /// No coal ever melts this metal.
    Hard,
}

impl Default for Embers {
    /// Nothing burns yet.
    fn default() -> Self {
        let cold = Hot::COLD;
        Self {
            burns: cold,
            rests: cold,
            blown: cold,
        }
    }
}

impl Embers {
    /// Mix two kinds of coal by the hours that each of them still lasts.
    fn mixed(self, hours: f32, more: Coal) -> Self {
        let share = more.hours / (hours + more.hours).max(more.hours);
        let mix = |old: u16, new: u16| {
            let [old, new] = [old, new].map(f32::from);
            // Between two temperatures there is always another one.
            #[expect(
                clippy::cast_sign_loss,
                reason = "temperatures are never negative"
            )]
            let mixed = (old + (new - old) * share).round() as u16;
            mixed
        };
        Self {
            burns: mix(self.burns, more.embers.burns),
            rests: mix(self.rests, more.embers.rests),
            blown: mix(self.blown, more.embers.blown),
        }
    }

    /// Tell how hot a piece right in the coals gets at most.
    pub fn reach(self, is_blown: bool) -> u16 {
        if is_blown {
            self.blown.max(self.rests)
        } else {
            self.rests
        }
    }
}

impl Quotable for Coal {
    /// Tell how long one piece burns in a forge, and how hot that gets.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match field {
            "coal" => self.hours.to_string(),
            "burns" => self.embers.burns.to_string(),
            "rests" => self.embers.rests.to_string(),
            "blown" => self.embers.blown.to_string(),
            _ => return None,
        })
    }
}

impl ForgeStop {
    /// Name the text that explains it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Tongs => "forge.tongs",
            Self::Wood => "forge.wood",
            Self::Stoked => "forge.stoked",
            Self::Taken => "forge.taken",
            Self::Mixed => "forge.mixed",
            Self::Hard => "forge.hard",
        }
    }
}

impl ItemRegistry {
    /// The tag of everything that holds hot metal.
    const TONGS: &str = "tongs";

    /// Tell whether players can grip hot metal with an item.
    pub fn is_tongs(&self, item: &ItemDef) -> bool {
        self.is_tagged(item, Self::TONGS)
    }
}

impl Inventory {
    /// Tell whether the off-hand holds something to grip hot metal with.
    pub fn has_tongs(&self, items: &ItemRegistry) -> bool {
        let held = self.offhand.and_then(|stack| items.def(stack.item));
        held.is_some_and(|def| items.is_tongs(def))
    }
}

impl Quotable for Forge {
    /// Tell when metal is too hot to touch, how it cools, and for how many game minutes
    /// bellows help.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "warm" => Hot::TOUCH,
            "cools" => Hot::COOLING,
            _ => return None,
        })
    }
}

impl Forge {
    /// The metal that takes as much heat as the crucible itself. All of it stays in there when
    /// somebody pours the metal out, and warms up the next handful.
    const CRUCIBLE: u16 = 20;
    /// Both ends see the heat in these steps.
    const STEP: u16 = 5;
    /// How far above its melting point metal should get before somebody takes it out, which
    /// leaves some 20 real seconds in a usual day to pour it.
    pub const TO_POUR: u16 = 100;
    /// The degrees that an hour adds to a crucible with as much metal as one ingot has.
    const HEATING: f64 = 1000.;
    /// How long metal takes to glow right in the coals.
    const SOAKING: f64 = 0.4;
    /// So far below its melting point the coals stop, or an ingot would run away.
    const MARGIN: u16 = 50;
    /// So many times as fast a crucible gets hot in the wind.
    const DRAFT: f64 = 2.;

    /// Tell how hot everything in there is at this hour.
    pub fn degrees(&self, lit: bool, hours: f64) -> f64 {
        if lit {
            return self.heat;
        }
        Hot::cooled(self.heat, (hours - self.at) * 60.)
    }

    /// Notice that a piece has gone cold in dead coals, which are as still as the air. As long
    /// as it has not, they remember how hot it was when it began to cool down.
    pub fn ease(&mut self, lit: bool, hours: f64) {
        let cold = self.degrees(lit, hours) <= f64::from(Hot::COLD);
        if !lit
            && cold
            && let Some(work) = &mut self.work
        {
            work.hot = Some(Hot::rounded(self.heat, self.at));
            work.cool(hours);
            work.hot = None;
            self.heat = Hot::COLD.into();
            self.at = hours;
        }
    }

    /// Tell whether a piece loses stress if it cools down from here on, right out of a fire,
    /// or since the coals below it went out.
    pub fn is_easing(&self) -> bool {
        let [low, high] = Temper::EASE;
        (low..=high).contains(&Hot::rounded(self.heat, 0.).degrees)
    }

    /// Tell whether water would harden the piece if somebody took it out at this hour, by the
    /// rule of the water itself.
    pub fn is_ready_to_dip(
        &self,
        lit: bool,
        hours: f64,
        content: &Content,
    ) -> bool {
        // Whatever still burns is as hot as it is, however far its own clock has come.
        let hours = if lit { self.at } else { hours };
        let taken = { *self }.take();
        let water = taken.and_then(|it| content.quench(&it, hours));
        water.is_some_and(|it| it.is_ok())
    }

    /// Let it cool down up to this hour, before something happens to it.
    pub fn settle(&mut self, lit: bool, hours: f64) {
        self.ease(lit, hours);
        self.heat = self.degrees(lit, hours);
        self.at = hours;
    }

    /// Tell the heat as everybody sees it, by which both ends decide.
    ///
    /// The steps round down, but none of them hides that something burns the hand, moves under
    /// a hammer, flows or is ready to pour.
    #[expect(
        clippy::cast_sign_loss,
        reason = "temperatures are never negative"
    )]
    pub fn shown(&self, lit: bool, hours: f64, content: &Content) -> u16 {
        let degrees = self.degrees(lit, hours) as u16;
        let marks = self.work.as_ref().and_then(|work| {
            let metals = &content.metals;
            let (forges, melts) = if let Some(blend) = work.blend() {
                let molten = metals.molten(&blend)?;
                (molten.metal.forges(), molten.melts)
            } else {
                let metal = content.heats(work.item)?;
                (metal.forges(), metal.melts)
            };
            Some([forges, melts, melts.saturating_add(Self::TO_POUR)])
        });
        let warm = Hot::TOUCH as u16 + 1;
        let marks = marks.into_iter().flatten().chain([warm]);
        let marks = marks.filter(|&mark| mark <= degrees);
        marks.fold(degrees / Self::STEP * Self::STEP, u16::max)
    }

    /// Show the forge the way that a click looks at it.
    pub fn view(
        &self,
        lit: bool,
        hours: f64,
        content: &Content,
    ) -> ForgeView<'_> {
        ForgeView::builder()
            .lit(lit)
            .fuel(self.fuel_hours)
            .work(self.work.as_ref())
            .degrees(self.shown(lit, hours, content))
            .build()
    }

    /// Count the metal that has to get hot in a crucible, which counts as well.
    fn mass(units: u16) -> f64 {
        f64::from(units) + f64::from(Self::CRUCIBLE)
    }

    /// Put another piece of coal on. The heat that is there already does not change.
    pub fn stoke(&mut self, coal: Coal) {
        self.embers = self.embers.mixed(self.fuel_hours, coal);
        self.fuel_hours += coal.hours;
    }

    /// Push some bellows down once at this hour. Small ones never shorten what larger ones
    /// have given.
    pub fn blow(&mut self, bellows: Bellows, hours: f64) {
        let [puff, lungs] =
            [bellows.puff, bellows.lungs].map(|it| f64::from(it) / 60.);
        let blown = self.blown.max(hours);
        self.blown = (blown + puff).min(hours + lungs).max(blown);
    }

    /// Tell whether bellows still blow at this hour.
    pub fn is_blown(&self, hours: f64) -> bool {
        self.blown > hours
    }

    /// Follow the heat of a piece for some hours in the fire, with bellows or without.
    ///
    /// It rises at one pace up to its end, so one long step equals many short ones.
    fn heated(&self, hours: f64, is_blown: bool, content: &Content) -> f64 {
        let Some(work) = &self.work else {
            return Hot::COLD.into();
        };
        let (end, pace) = match content.heats(work.item) {
            Some(metal) => {
                let end = self.embers.reach(is_blown);
                let end = f64::from(end.min(metal.melts - Self::MARGIN));
                (end, (end - f64::from(Hot::COLD)) / Self::SOAKING)
            },
            None => {
                let units = work.blend().map_or(0, |blend| blend.units());
                let pace = Self::HEATING * Self::mass(Metal::INGOT);
                let draft = if is_blown { Self::DRAFT } else { 1. };
                let end = f64::from(self.embers.burns);
                (end, pace * draft / Self::mass(units))
            },
        };
        // Coals never cool anything that comes hotter out of another fire.
        self.heat.max((self.heat + pace * hours).min(end))
    }

    /// Burn the coal for some hours, and heat what lies in it for as long as that lasts.
    pub(crate) fn burn(&mut self, hours: f32, content: &Content) -> FireEvents {
        let spent = FireEvents::spend(&mut self.fuel_hours, hours);
        if spent <= 0. {
            return FireEvents::default();
        }
        let blown = (self.blown - self.at).clamp(0., spent);
        self.heat = self.heated(blown, true, content);
        self.heat = self.heated(spent - blown, false, content);
        self.at += spent;
        FireEvents {
            went_out: self.fuel_hours <= 0.,
            cooked: false,
        }
    }

    /// Lay something into the coals. Pieces of one kind share their heat, and beside anything
    /// else there is no room.
    pub fn put(
        &mut self,
        mut stack: ItemStack,
        lit: bool,
        hours: f64,
    ) -> Result<(), ForgeStop> {
        self.ease(lit, hours);
        stack.cool(hours);
        // Only now both tell how good they are. Whatever finds no room changes nothing.
        if self.work.is_some_and(|work| !work.shares_coals(&stack)) {
            return Err(ForgeStop::Taken);
        }
        self.settle(lit, hours);
        let heat = stack.degrees(hours);
        let hot = stack.hot.take();
        self.heat = match &mut self.work {
            Some(work) => {
                let [old, new] = [work.count, stack.count].map(f64::from);
                work.count += stack.count;
                (self.heat * old + heat * new) / (old + new)
            },
            None => {
                self.work = Some(stack);
                // Dead coals change nothing about a piece that already cools down.
                match hot.filter(|_| !lit) {
                    Some(hot) => {
                        self.at = hot.hours();
                        hot.degrees.into()
                    },
                    None => heat,
                }
            },
        };
        Ok(())
    }

    /// Put cold pieces of a metal into the crucible, unless there is none or it already has too
    /// many others in it.
    ///
    /// Several handfuls leave it as hot as one of the same weight.
    pub fn fill(
        &mut self,
        melt: Melt<crate::ItemId>,
        lit: bool,
        hours: f64,
    ) -> Result<(), ForgeStop> {
        self.settle(lit, hours);
        let work = self.work.as_mut().ok_or(ForgeStop::Taken)?;
        let before = work.blend();
        let after = before
            .map_or_else(|| Some(Blend::from(melt)), |blend| blend.with(melt))
            .ok_or(ForgeStop::Mixed)?;
        work.load = Some(Load::Melt(after));
        let [old, new] = [before.map_or(0, |it| it.units()), after.units()];
        let [old, new] = [old, new].map(Self::mass);
        // Nothing but the metal is cold.
        let cold = f64::from(Hot::COLD) * (new - old);
        self.heat = (self.heat * old + cold) / new;
        Ok(())
    }

    /// Take the metal that went in last out of a crucible again, in bits. Fingers only reach
    /// into one that looks cold enough to touch.
    pub fn unload(
        &mut self,
        lit: bool,
        hours: f64,
        content: &Content,
    ) -> Option<Vec<ItemStack>> {
        if f64::from(self.shown(lit, hours, content)) > Hot::TOUCH {
            return None;
        }
        let work = self.work.as_mut()?;
        let (rest, last) = work.blend()?.split_last()?;
        let metal = content.metals.get(last.metal)?;
        work.load = rest.map(Load::Melt);
        Some(metal.crumbs(last.units, content))
    }

    /// Take the piece out with the heat that it has. The fire needs no clock for that, and dead
    /// coals tell since when it cools down.
    #[expect(
        clippy::cast_sign_loss,
        reason = "temperatures and hours are never negative"
    )]
    pub fn take(&mut self) -> Option<ItemStack> {
        let mut work = self.work.take()?;
        // Whatever does not flow in here does not flow in the hand either.
        let hot = Hot::new(self.heat as u16, self.at);
        work.hot = (hot.degrees > Hot::COLD).then_some(hot);
        self.heat = Hot::COLD.into();
        Some(work)
    }
}

impl ItemStack {
    /// Tell whether both can lie in the coals as one stack, whatever heat each of them has.
    fn shares_coals(&self, other: &Self) -> bool {
        let bare = |it: &Self| Self {
            hot: None,
            count: 1,
            ..*it
        };
        bare(self) == bare(other)
    }
}

impl<S> Forge<S> {
    /// Convert the piece, which may be unknown.
    pub(crate) fn map_stack<T>(
        self,
        convert: impl FnMut(S) -> Option<T>,
    ) -> Forge<T> {
        let Self {
            fuel_hours,
            work,
            heat,
            at,
            embers,
            blown,
        } = self;
        Forge::builder()
            .fuel_hours(fuel_hours)
            .work(work.and_then(convert))
            .heat(heat)
            .at(at)
            .embers(embers)
            .blown(blown)
            .build()
    }

    /// Refuse times and temperatures that no forge reaches, before a save is trusted.
    pub(crate) fn is_valid(&self) -> bool {
        self.fuel_hours.is_finite()
            && self.fuel_hours >= 0.
            && (0. ..=f64::from(u16::MAX)).contains(&self.heat)
            && crate::Chunk::HOURS.contains(&self.at)
            && crate::Chunk::HOURS.contains(&self.blown)
    }
}

impl FireContent {
    /// Decide what a click does at a forge, by the same rule on both ends. Without an answer the
    /// hand is there for something else.
    pub fn work_forge(
        &self,
        forge: ForgeView<'_>,
        held: Option<&ItemStack>,
        tongs: bool,
        content: &Content,
    ) -> Option<Result<ForgeAction, ForgeStop>> {
        let ForgeView {
            lit,
            fuel,
            work,
            degrees,
        } = forge;
        let Some(stack) = held else {
            work?;
            return Some(if f64::from(degrees) > Hot::TOUCH && !tongs {
                Err(ForgeStop::Tongs)
            } else {
                Ok(ForgeAction::Take)
            });
        };
        let Content { items, metals, .. } = content;
        let def = items.def(stack.item).filter(|_| stack.count > 0)?;
        if !lit
            && fuel > 0.
            && let Some(lighter) = self.lighter(stack, items)
        {
            return Some(Ok(ForgeAction::Light(lighter)));
        }
        if let Some(coal) = def.coal {
            let most = self.forge.map_or(0., |forge| forge.fuel_hours);
            return Some(if fuel + coal.hours > most {
                Err(ForgeStop::Stoked)
            } else {
                Ok(ForgeAction::AddFuel(coal))
            });
        }
        let batch = self.forge?.batch;
        let room = work.and_then(|work| items.def(work.item)?.crucible);
        // An ingot melts in a crucible and glows beside one that is not there.
        if let (Some(work), Some(room), Some((metal, units))) =
            (work, room, metals.smelting(stack.item))
        {
            if metal.melts > content.hottest() {
                return Some(Err(ForgeStop::Hard));
            }
            // Metal that falls into several at once would be there several times.
            if work.count != 1 {
                return Some(Err(ForgeStop::Taken));
            }
            let blend = work.blend();
            let more = Melt {
                metal: metal.ingot,
                units,
            };
            if blend.is_some_and(|blend| blend.with(more).is_none()) {
                return Some(Err(ForgeStop::Mixed));
            }
            let room =
                room.units.saturating_sub(blend.map_or(0, |it| it.units()));
            let count = stack.count.min(room / units);
            return Some(if count == 0 {
                Err(ForgeStop::Taken)
            } else {
                Ok(ForgeAction::Fill(count))
            });
        }
        let Some(most) = content.coals_hold(stack, batch) else {
            // Whoever brings wood mistakes it for a fire pit.
            return def.fuel_hours.map(|_| Err(ForgeStop::Wood));
        };
        // A piece that somebody has begun with looks like no other one.
        let known = work.is_none_or(|work| work.shares_coals(stack));
        let there = work.map_or(0, |work| work.count);
        let count = stack.count.min(most.saturating_sub(there));
        Some(if known && count > 0 {
            Ok(ForgeAction::Put(count))
        } else {
            Err(ForgeStop::Taken)
        })
    }
}

impl Content {
    /// Tell how hot a crucible gets over the best of all coals of which a piece fits into a
    /// forge.
    pub(crate) fn hottest(&self) -> u16 {
        let forge = self.fire.and_then(|fire| fire.forge);
        let room = forge.map_or(0., |forge| forge.fuel_hours);
        let coals = self.items.iter().filter_map(|(_, def)| def.coal);
        let coals = coals.filter(|coal| coal.hours <= room);
        let burns = coals.map(|coal| coal.embers.burns);
        burns.max().unwrap_or(Hot::COLD)
    }

    /// Tell how many pieces like this one lie in the coals of a forge at once: a whole batch
    /// of what nobody has begun with, but a single crucible or piece in work. What no hammer
    /// moves has no business in there.
    pub(crate) fn coals_hold(
        &self,
        stack: &ItemStack,
        batch: u16,
    ) -> Option<u16> {
        let def = self.items.def(stack.item)?;
        // A few heads lie beside each other like ingots.
        if self.hardens(def) {
            return Some(batch);
        }
        let metal = self.metals.of_piece(stack.item);
        let forged = metal.and_then(|metal| metal.billet);
        let begun = forged == Some(stack.item) || stack.load.is_some();
        if forged.is_some() && !begun {
            Some(batch)
        } else {
            (def.crucible.is_some() || forged.is_some()).then_some(1)
        }
    }
}
