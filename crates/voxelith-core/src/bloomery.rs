//! Smelt iron ore between the coals of a furnace, which leaves spongy blooms full of slag.
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    BlockId, Content, FireContent, FireEvents, Hot, ItemStack, Lighter,
    content::Quotable,
};

/// The furnace in both of its forms, the chimney on it, and what its fire can do.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub struct BloomeryDef {
    pub cold: BlockId,
    pub lit: BlockId,
    /// Without it on top no fire draws.
    pub chimney: BlockId,
    /// The most blooms of one fire, each of which takes one piece of coal.
    pub batch: u16,
    pub hours: f32,
    /// Coal has to burn at least so hot in there, in degrees Celsius.
    pub needs: u16,
    /// How hot the blooms are when the fire goes out.
    pub degrees: u16,
}

/// Everything in one furnace.
///
/// Ore and coal stay what they are until the very end, so a fire that goes out too early takes
/// nothing with it.
#[derive(
    Clone, Copy, Debug, PartialEq, Serialize, Deserialize, TypedBuilder,
)]
pub struct Bloomery<S = ItemStack> {
    /// One kind of ore, or bits of the metal. There can be more of them than in any slot.
    #[builder(default)]
    pub ore: Option<S>,
    /// One kind of coal.
    #[builder(default)]
    pub coal: Option<S>,
    /// How long it still has to burn. Zero before the first fire and after the last one.
    #[builder(default)]
    pub hours_left: f32,
    /// What the last fire has left.
    #[builder(default)]
    pub blooms: Option<S>,
    /// The hour up to which it has burnt, from which on the blooms cool down.
    #[builder(default)]
    pub at: f64,
}

/// What a click on a furnace depends on, for the server and for the clients.
#[derive(Clone, Copy, Debug, TypedBuilder)]
pub struct BloomeryView<'a> {
    pub lit: bool,
    /// Whether the chimney stands on it.
    pub chimney: bool,
    pub inside: &'a Bloomery,
    /// How hot the blooms are, see [`Bloomery::degrees`].
    pub degrees: u16,
}

/// What one click does at a furnace.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BloomeryAction {
    Light(Lighter),
    /// Pour in so many pieces of ore out of the hand.
    AddOre(u16),
    /// Put so many pieces of coal on.
    AddCoal(u16),
    /// Take all blooms out.
    Take,
    /// Take ore and coal back, which gives up on a fire that has gone out.
    Unload,
}

/// Why a click that means the furnace does nothing there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BloomeryStop {
    Chimney,
    /// This fuel never gets hot enough.
    Cool,
    /// Another kind of ore or coal is in there.
    Mixed,
    /// No more of the same fits.
    Full,
    /// There is not enough for a single bloom.
    Short,
    /// The fire has begun with what is in there.
    Begun,
    /// The last blooms are still in there.
    Waiting,
    /// It is too hot to touch without tongs.
    Tongs,
}

impl BloomeryStop {
    /// Name the text that explains it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Chimney => "bloomery.chimney",
            Self::Cool => "bloomery.cool",
            Self::Mixed => "bloomery.mixed",
            Self::Full => "bloomery.full",
            Self::Short => "bloomery.short",
            Self::Begun => "bloomery.begun",
            Self::Waiting => "bloomery.waiting",
            Self::Tongs => "forge.tongs",
        }
    }
}

impl Quotable for BloomeryDef {
    /// Tell how much one fire makes, and how long it takes.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match field {
            "batch" => self.batch.to_string(),
            "hours" => self.hours.to_string(),
            "needs" => self.needs.to_string(),
            "degrees" => self.degrees.to_string(),
            _ => return None,
        })
    }
}

impl Bloomery {
    /// Tell how many blooms come of what is in there.
    pub fn batch(&self, content: &Content) -> u16 {
        let def = content.fire.and_then(|fire| fire.bloomery);
        let Some((def, ore)) = def.zip(self.ore) else {
            return 0;
        };
        let Some((metal, _)) = content.metals.blooming(ore.item) else {
            return 0;
        };
        // A changed pack can leave a fuel in there that is not hot enough any more.
        let fuel = self.coal.filter(|coal| {
            let coal = content.items.def(coal.item).and_then(|def| def.coal);
            coal.is_some_and(|coal| coal.embers.burns >= def.needs)
        });
        let coal = fuel.map_or(0, |coal| coal.count);
        (ore.count / metal.charge()).min(coal).min(def.batch)
    }

    /// Tell the heat of the blooms, which they lose since the end of the fire.
    fn hot(&self, def: &BloomeryDef) -> Option<Hot> {
        self.blooms.map(|_| Hot::new(def.degrees, self.at))
    }

    /// Tell how hot the blooms are at this hour, as both ends see it.
    #[expect(clippy::cast_sign_loss, reason = "temperatures are nonnegative")]
    pub fn degrees(&self, def: &BloomeryDef, hours: f64) -> u16 {
        // What burns the hand must not look any colder.
        Hot::of(self.hot(def), hours).ceil() as u16
    }

    /// Begin to burn at this hour, or go on after an interruption.
    pub fn light(&mut self, def: &BloomeryDef, hours: f64) {
        if self.hours_left <= 0. {
            self.hours_left = def.hours;
        }
        self.at = hours;
    }

    /// Burn for some hours. The very last moment turns ore and coal into blooms. Without enough
    /// of both the fire goes out at once and takes nothing with it.
    pub(crate) fn burn(&mut self, hours: f32, content: &Content) -> FireEvents {
        let count = self.batch(content);
        if count == 0 {
            self.hours_left = 0.;
        }
        let spent = FireEvents::spend(&mut self.hours_left, hours);
        self.at += spent;
        let went_out = self.hours_left <= 0.;
        if went_out && count > 0 && self.blooms.is_none() {
            let ore = self.ore.map(|ore| ore.item);
            let metal = ore.and_then(|ore| content.metals.blooming(ore));
            if let Some((metal, bloom)) = metal {
                ItemStack::take(&mut self.ore, count * metal.charge());
                ItemStack::take(&mut self.coal, count);
                self.blooms = ItemStack::fresh(bloom, count, content);
            }
        }
        FireEvents {
            went_out,
            cooked: false,
        }
    }

    /// Take the blooms out with the heat that they have.
    pub fn take(&mut self, def: &BloomeryDef) -> Option<ItemStack> {
        let hot = self.hot(def);
        let blooms = self.blooms.take()?;
        Some(ItemStack { hot, ..blooms })
    }

    /// Take everything back that has not turned into anything. There can be more of it than
    /// fits into a slot.
    pub fn unload(&mut self) -> impl Iterator<Item = ItemStack> + use<> {
        self.hours_left = 0.;
        [self.ore.take(), self.coal.take()].into_iter().flatten()
    }
}

impl Bloomery {
    /// Drop whatever no player sees, so that a replica of it changes only once in a minute.
    pub fn rounded(self) -> Self {
        Self {
            hours_left: (self.hours_left * 60.).ceil() / 60.,
            // Only the heat of the blooms depends on it.
            at: self.blooms.map_or(0., |_| self.at),
            ..self
        }
    }
}

impl<S> Bloomery<S> {
    /// Convert everything inside, of which some may be unknown.
    pub(crate) fn map_stack<T>(
        self,
        mut convert: impl FnMut(S) -> Option<T>,
    ) -> Bloomery<T> {
        let Self {
            ore,
            coal,
            hours_left,
            blooms,
            at,
        } = self;
        Bloomery::builder()
            .ore(ore.and_then(&mut convert))
            .coal(coal.and_then(&mut convert))
            .hours_left(hours_left)
            .blooms(blooms.and_then(convert))
            .at(at)
            .build()
    }

    /// Refuse times that no furnace reaches, before a save is trusted.
    pub(crate) fn is_valid(&self) -> bool {
        self.hours_left.is_finite()
            && self.hours_left >= 0.
            && crate::Chunk::HOURS.contains(&self.at)
    }

    /// List everything inside.
    pub(crate) fn stacks(&self) -> impl Iterator<Item = &S> {
        [&self.ore, &self.coal, &self.blooms].into_iter().flatten()
    }
}

impl FireContent {
    /// Decide what a click does at a furnace, by the same rule on both ends. Without an answer
    /// the hand is there for something else.
    pub fn work_bloomery(
        &self,
        bloomery: BloomeryView<'_>,
        held: Option<&ItemStack>,
        tongs: bool,
        content: &Content,
    ) -> Option<Result<BloomeryAction, BloomeryStop>> {
        let BloomeryView {
            lit,
            chimney,
            inside,
            degrees,
        } = bloomery;
        let def = self.bloomery?;
        let Some(stack) = held else {
            if inside.blooms.is_some() {
                let burns = f64::from(degrees) > Hot::TOUCH && !tongs;
                return Some(if burns {
                    Err(BloomeryStop::Tongs)
                } else {
                    Ok(BloomeryAction::Take)
                });
            }
            let loaded = inside.ore.is_some() || inside.coal.is_some();
            return (!lit && loaded).then_some(Ok(BloomeryAction::Unload));
        };
        let item = content.items.def(stack.item).filter(|_| stack.count > 0)?;
        if !lit && let Some(lighter) = self.lighter(stack, &content.items) {
            return Some(if inside.blooms.is_some() {
                Err(BloomeryStop::Waiting)
            } else if inside.batch(content) == 0 {
                Err(BloomeryStop::Short)
            } else if !chimney {
                Err(BloomeryStop::Chimney)
            } else {
                Ok(BloomeryAction::Light(lighter))
            });
        }
        let ore = content.metals.blooming(stack.item);
        let (there, most) = match (ore, item.coal) {
            (Some((metal, _)), _) => {
                (inside.ore, def.batch.saturating_mul(metal.charge()))
            },
            (_, Some(coal)) if coal.embers.burns >= def.needs => {
                (inside.coal, def.batch)
            },
            (_, Some(_)) => return Some(Err(BloomeryStop::Cool)),
            // Whoever brings wood mistakes it for a fire pit.
            _ => return item.fuel_hours.map(|_| Err(BloomeryStop::Cool)),
        };
        let free = most.saturating_sub(there.map_or(0, |it| it.count));
        let count = stack.count.min(free);
        Some(if inside.blooms.is_some() {
            Err(BloomeryStop::Waiting)
        } else if inside.hours_left > 0. {
            Err(BloomeryStop::Begun)
        } else if there.is_some_and(|it| !it.compatible(stack)) {
            // A number is all that the furnace remembers of the later ones.
            Err(BloomeryStop::Mixed)
        } else if count == 0 {
            Err(BloomeryStop::Full)
        } else if ore.is_some() {
            Ok(BloomeryAction::AddOre(count))
        } else {
            Ok(BloomeryAction::AddCoal(count))
        })
    }
}
