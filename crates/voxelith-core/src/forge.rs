//! Heat metal in a bed of coal, in a crucible or right in the embers.
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    Blend, Content, FireContent, FireEvents, Hot, Inventory, ItemDef,
    ItemRegistry, ItemStack, Lighter, Load, Melt, Metal, content::Quotable,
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
    AddFuel(f32),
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
        }
    }
}

impl ItemRegistry {
    /// The tag of everything that holds hot metal.
    const TONGS: &str = "tongs";

    /// Tell whether players can grip hot metal with an item.
    pub fn is_tongs(&self, item: &ItemDef) -> bool {
        self.tag(Self::TONGS)
            .is_some_and(|tag| item.tags.contains(&tag))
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
    /// Tell when metal is too hot to touch, and how it cools.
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

    /// Tell how hot everything in there is at this hour.
    pub fn degrees(&self, lit: bool, hours: f64) -> f64 {
        if lit {
            return self.heat;
        }
        Hot::cooled(self.heat, (hours - self.at) * 60.)
    }

    /// Let it cool down up to this hour, before something happens to it.
    pub fn settle(&mut self, lit: bool, hours: f64) {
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
                let metal = metals.of_piece(work.item)?;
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

    /// Follow the heat of a piece for some hours in a fire of so many degrees.
    ///
    /// It rises at one pace up to its end, so one long step equals many short ones.
    fn heated(&self, hours: f64, degrees: u16, content: &Content) -> f64 {
        let Some(work) = &self.work else {
            return Hot::COLD.into();
        };
        let metals = &content.metals;
        let (end, pace) = match metals.of_piece(work.item) {
            Some(metal) => {
                let end = degrees.min(metal.melts - Self::MARGIN);
                let end = f64::from(end);
                (end, (end - f64::from(Hot::COLD)) / Self::SOAKING)
            },
            None => {
                let units = work.blend().map_or(0, |blend| blend.units());
                let pace = Self::HEATING * Self::mass(Metal::INGOT);
                (degrees.into(), pace / Self::mass(units))
            },
        };
        // Coals never cool anything that comes hotter out of another fire.
        self.heat.max((self.heat + pace * hours).min(end))
    }

    /// Burn the coal for some hours, and heat what lies in it for as long as that lasts.
    pub(crate) fn burn(&mut self, hours: f32, content: &Content) -> FireEvents {
        let spent = hours.max(0.).min(self.fuel_hours);
        if spent <= 0. {
            return FireEvents::default();
        }
        let before = f64::from(self.fuel_hours);
        self.fuel_hours -= spent;
        let spent = before - f64::from(self.fuel_hours);
        let def = content.fire.as_ref().and_then(|fire| fire.forge);
        let degrees = def.map_or(Hot::COLD, |def| def.degrees);
        self.heat = self.heated(spent, degrees, content);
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
        if self.work.is_some_and(|work| work.item != stack.item) {
            return Err(ForgeStop::Taken);
        }
        self.settle(lit, hours);
        let heat = stack.degrees(hours);
        stack.hot = None;
        self.heat = match &mut self.work {
            Some(work) => {
                let [old, new] = [work.count, stack.count].map(f64::from);
                work.count += stack.count;
                (self.heat * old + heat * new) / (old + new)
            },
            None => {
                self.work = Some(stack);
                heat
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

    /// Take the piece out with the heat that it has. The fire needs no clock for that.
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
        } = self;
        Forge::builder()
            .fuel_hours(fuel_hours)
            .work(work.and_then(convert))
            .heat(heat)
            .at(at)
            .build()
    }

    /// Refuse times and temperatures that no forge reaches, before a save is trusted.
    pub(crate) fn is_valid(&self) -> bool {
        self.fuel_hours.is_finite()
            && self.fuel_hours >= 0.
            && (0. ..=f64::from(u16::MAX)).contains(&self.heat)
            && crate::Chunk::HOURS.contains(&self.at)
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
        if let Some(hours) = def.forge_hours {
            let most = self.forge.map_or(0., |forge| forge.fuel_hours);
            return Some(if fuel + hours > most {
                Err(ForgeStop::Stoked)
            } else {
                Ok(ForgeAction::AddFuel(hours))
            });
        }
        let batch = self.forge?.batch;
        let room = work.and_then(|work| items.def(work.item)?.crucible);
        // An ingot melts in a crucible and glows beside one that is not there.
        if let (Some(work), Some(room), Some((metal, units))) =
            (work, room, metals.smelting(stack.item))
        {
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
        // What no hammer moves has no business in there without a crucible.
        let piece = metals.of_piece(stack.item);
        let forged = piece.and_then(|metal| metal.billet);
        let most = if forged.is_some() && forged != Some(stack.item) {
            batch
        } else if def.crucible.is_some() || forged.is_some() {
            1
        } else {
            // Whoever brings wood mistakes it for a fire pit.
            return def.fuel_hours.map(|_| Err(ForgeStop::Wood));
        };
        let known = work.is_none_or(|work| work.item == stack.item);
        let there = work.map_or(0, |work| work.count);
        let count = stack.count.min(most.saturating_sub(there));
        Some(if known && count > 0 {
            Ok(ForgeAction::Put(count))
        } else {
            Err(ForgeStop::Taken)
        })
    }
}
