//! Keep liquid and whatever soaks in it, and tell by the clock alone what has become of both.
//!
//! A closed barrel only remembers when somebody has closed it. Nothing ever counts it down, so
//! it makes no difference whether anybody is near, asleep or away.
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    Chunk, Content, ItemId, ItemStack, Quench, QuenchStop, Steep, Vessel,
};

/// Everything in one barrel. One without anything in it is new or empty.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TypedBuilder,
)]
pub struct Barrel<S = ItemStack> {
    /// One piece for each liter.
    #[builder(default)]
    pub liquid: Option<S>,
    /// One kind of thing in the liquid. There can be more of it than in any slot.
    #[builder(default)]
    pub goods: Option<S>,
    /// The second of world time in which somebody has put the lid on.
    #[builder(default)]
    pub sealed: Option<u64>,
}

impl<S> Default for Barrel<S> {
    /// An open barrel with nothing in it.
    fn default() -> Self {
        Self {
            liquid: None,
            goods: None,
            sealed: None,
        }
    }
}

/// What one click does at a barrel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarrelAction {
    /// Empty the vessel in the hand into it.
    Pour(Vessel),
    /// Fill the vessel in the hand.
    Draw(Vessel),
    /// Put so many pieces out of the hand in.
    Put(u16),
    /// Take everything out that is not liquid.
    Take,
    Seal,
    /// Take the lid off, whether or not anything is done.
    Open,
    /// Dip hot steel into the water, which takes none of it away.
    Quench(Quench),
}

/// Why a click that means the barrel does nothing there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarrelStop {
    /// The lid is on.
    Sealed,
    /// It takes longer. Opening it now would waste the time.
    Waiting,
    /// There is no liquid in it.
    Dry,
    /// Another liquid is in there.
    Mixed,
    /// There is no room for a whole vessel.
    Brimful,
    /// There is less in it than the vessel holds.
    Shallow,
    /// Something else soaks in there.
    Taken,
    /// The liquid is good for no more of it.
    Enough,
    /// Nothing comes of these together.
    Useless,
    /// So many pieces are missing for all of the liquid.
    Few(u16),
    /// So many liters are missing for all pieces.
    Thin(u16),
    /// Only a multiple of so many pieces comes out even.
    Uneven(u16),
    /// Water does nothing for this piece as it is.
    Quench(QuenchStop),
}

/// A barrel right below whatever squeezes juice out of something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tub {
    pub barrel: Barrel,
    /// The liters that it has room for.
    pub holds: u16,
}

impl Tub {
    /// Let some liquid run in, unless there is a lid on it, something else in it or too little
    /// room for all of it.
    pub fn pour(&mut self, liquid: ItemStack) -> bool {
        let Barrel { liquid: known, .. } = self.barrel;
        let fits = self.barrel.sealed.is_none()
            && self.barrel.goods.is_none()
            && known.is_none_or(|it| it.item == liquid.item)
            && self.barrel.liters() + liquid.count <= self.holds;
        fits && self.barrel.fill(liquid, self.holds) == liquid.count
    }
}

impl BarrelStop {
    /// Name the text that explains it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Sealed => "barrel.sealed",
            Self::Waiting => "barrel.waiting",
            Self::Dry => "barrel.dry",
            Self::Mixed => "barrel.mixed",
            Self::Brimful => "barrel.brimful",
            Self::Shallow => "barrel.shallow",
            Self::Taken => "barrel.taken",
            Self::Enough => "barrel.enough",
            Self::Useless => "barrel.useless",
            Self::Few(_) => "barrel.few",
            Self::Thin(_) => "barrel.thin",
            Self::Uneven(_) => "barrel.uneven",
            Self::Quench(stop) => stop.key(),
        }
    }
}

/// What is going to come of the things in a barrel.
#[derive(Clone, Copy, Debug)]
pub struct Brew<'a> {
    pub steep: &'a Steep,
    pub batches: u16,
    /// The liters that are in the barrel now.
    liters: u16,
}

impl Brew<'_> {
    /// Name what comes out in the end, and how much of it. A liquid counts in liters.
    pub fn output(&self) -> (ItemId, u16) {
        let (item, count) = self.steep.output;
        // The last batch of a liquid can be smaller than the others.
        let whole = count.saturating_mul(self.batches);
        (item, if self.steep.wet { self.liters } else { whole })
    }
}

/// What a click on a barrel depends on besides what is in it.
#[derive(Clone, Copy, Debug)]
pub struct BarrelClick<'a> {
    pub held: Option<&'a ItemStack>,
    /// The player crouches, as it takes to handle the lid.
    pub careful: bool,
    pub hours: f64,
}

impl<S> Barrel<S> {
    /// Convert everything inside, of which some may be unknown.
    pub(crate) fn map_stack<T>(
        self,
        mut convert: impl FnMut(S) -> Option<T>,
    ) -> Barrel<T> {
        Barrel {
            liquid: self.liquid.and_then(&mut convert),
            goods: self.goods.and_then(convert),
            sealed: self.sealed,
        }
    }

    /// List everything inside.
    pub(crate) fn stacks(&self) -> impl Iterator<Item = &S> {
        self.liquid.iter().chain(&self.goods)
    }

    /// Tell whether the lid went on at a moment that a world can reach.
    #[expect(clippy::cast_sign_loss, reason = "no world begins before zero")]
    pub(crate) fn is_valid(&self) -> bool {
        let last = (Chunk::HOURS.end() * 3600.) as u64;
        self.sealed.is_none_or(|at| at <= last)
    }
}

impl Barrel {
    /// The most liters that any barrel holds.
    pub const MOST: u16 = 50;

    /// Tell whether nobody could tell it from a new one.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Count the liters in it.
    pub fn liters(&self) -> u16 {
        self.liquid.map_or(0, |liquid| liquid.count)
    }

    /// Lend everything that gets old, which nothing does below a lid.
    pub fn exposed(&mut self) -> impl Iterator<Item = &mut ItemStack> {
        let open = self.sealed.is_none();
        let all = self.liquid.iter_mut().chain(&mut self.goods);
        all.filter(move |_| open)
    }

    /// Find out what comes of the liquid and of what is in it, or what is missing for that.
    pub fn brew<'a>(
        &self,
        content: &'a Content,
    ) -> Result<Brew<'a>, BarrelStop> {
        let liquid = self.liquid.ok_or(BarrelStop::Dry)?;
        let steep = content
            .steeping
            .find(liquid.item, self.goods.as_ref(), content)
            .ok_or(BarrelStop::Useless)?;
        let goods = self.goods.map_or(0, |goods| goods.count);
        let batches = steep.batches(liquid.count, goods)?;
        Ok(Brew {
            steep,
            batches,
            liters: liquid.count,
        })
    }

    /// Tell how many hours a closed barrel still takes. Without an answer nothing comes of it.
    pub fn hours_left(&self, hours: f64, content: &Content) -> Option<f64> {
        let sealed = self.sealed? as f64 / 3600.;
        let brew = self.brew(content).ok()?;
        // No clock that somebody has set back makes anything take longer than it does.
        let spent = (hours - sealed).max(0.);
        Some((f64::from(brew.steep.hours) - spent).max(0.))
    }

    /// Turn liquid and goods into what comes of them.
    fn finish(&mut self, content: &Content) {
        let Ok(brew) = self.brew(content) else { return };
        let (item, count) = brew.output();
        let Brew { steep, batches, .. } = brew;
        let made = ItemStack::made_of(item, count, self.stacks(), content);
        let liters = steep.liquid.1.saturating_mul(batches);
        if steep.wet {
            let goods = steep.goods.map_or(0, |goods| goods.count);
            ItemStack::take(&mut self.goods, goods.saturating_mul(batches));
            self.liquid = made;
        } else {
            ItemStack::take(&mut self.liquid, liters);
            self.goods = made;
        }
    }

    /// Let everything happen that needs neither a lid nor any time. Tells whether that was
    /// anything.
    pub fn stir(&mut self, content: &Content) -> bool {
        let at_once = |brew: Brew<'_>| brew.steep.hours <= 0.;
        let mixes =
            self.sealed.is_none() && self.brew(content).is_ok_and(at_once);
        if mixes {
            self.finish(content);
        }
        mixes
    }

    /// Put the lid on at this hour.
    #[expect(clippy::cast_sign_loss, reason = "world time never is negative")]
    pub fn seal(&mut self, hours: f64) {
        self.sealed = Some((hours * 3600.) as u64);
    }

    /// Take the lid off, and tell whether the time was enough for anything.
    pub fn open(&mut self, hours: f64, content: &Content) -> bool {
        let left = self.hours_left(hours, content);
        self.sealed = None;
        let done = left.is_some_and(|left| left <= 0.);
        if done {
            self.finish(content);
        }
        done
    }

    /// Pour liquid in as far as there is room, and tell how much that was.
    pub fn fill(&mut self, liquid: ItemStack, holds: u16) -> u16 {
        match &mut self.liquid {
            Some(there) => there.merge_from(liquid, holds),
            None => {
                let count = liquid.count.min(holds);
                self.liquid =
                    (count > 0).then_some(ItemStack { count, ..liquid });
                count
            },
        }
    }

    /// Let so many liters run out, or as many as there are.
    pub fn drain(&mut self, liters: u16) -> Option<ItemStack> {
        ItemStack::take(&mut self.liquid, liters)
    }

    /// Put goods into the liquid, of which the caller has counted how many are of use.
    pub fn add(&mut self, goods: ItemStack) {
        match &mut self.goods {
            Some(there) => {
                there.merge_from(goods, u16::MAX);
            },
            None => self.goods = Some(goods),
        }
    }

    /// Count how many more of these the liquid is good for, or as long as there is none, a whole
    /// barrel of the best one. Without an answer no barrel is there for them.
    fn wants(
        &self,
        stack: &ItemStack,
        holds: u16,
        content: &Content,
    ) -> Option<Result<u16, BarrelStop>> {
        let mut uses = content.steeping.with(stack, content).peekable();
        uses.peek()?;
        if self.goods.is_some_and(|goods| !goods.compatible(stack)) {
            return Some(Err(BarrelStop::Taken));
        }
        let liters = self.liquid.map_or(holds, |liquid| liquid.count);
        let fits = |it: &&Steep| {
            self.liquid.is_none_or(|liquid| liquid.item == it.liquid.0)
        };
        let most = uses.filter(fits).map(|it| it.goods_for(liters)).max();
        let there = self.goods.map_or(0, |goods| goods.count);
        Some(match most {
            None => Err(BarrelStop::Useless),
            Some(most) if most <= there => Err(BarrelStop::Enough),
            Some(most) => Ok(stack.count.min(most - there)),
        })
    }

    /// Decide what a click does at a barrel that holds so many liters, by the same rule on both
    /// ends. Without an answer the hand is there for something else.
    pub fn work(
        &self,
        holds: u16,
        click: BarrelClick<'_>,
        content: &Content,
    ) -> Option<Result<BarrelAction, BarrelStop>> {
        let BarrelClick {
            held,
            careful,
            hours,
        } = click;
        let sealed = self.sealed.is_some();
        let Some(stack) = held.filter(|stack| stack.count > 0) else {
            if sealed {
                let done = self.hours_left(hours, content).unwrap_or_default();
                return Some(if careful || done <= 0. {
                    Ok(BarrelAction::Open)
                } else {
                    Err(BarrelStop::Waiting)
                });
            }
            if careful {
                let any = self.stacks().next().is_some();
                let brew = any.then(|| self.brew(content))?;
                return Some(brew.map(|_| BarrelAction::Seal));
            }
            return self.goods.map(|_| Ok(BarrelAction::Take));
        };
        let liquids = &content.liquids;
        if let Some(full) = liquids.full(stack.item) {
            let other = |it: ItemStack| it.item != full.liquid;
            return Some(if sealed {
                Err(BarrelStop::Sealed)
            } else if self.liquid.is_some_and(other) {
                Err(BarrelStop::Mixed)
            } else if self.liters() + full.liters > holds {
                Err(BarrelStop::Brimful)
            } else {
                Ok(BarrelAction::Pour(full))
            });
        }
        if liquids.is_vessel(stack.item) {
            // An empty bowl or bucket beside an empty barrel is only a bowl or a bucket.
            let liquid = self.liquid?;
            let vessel = liquids.vessel(stack.item, liquid.item);
            return Some(match vessel {
                _ if sealed => Err(BarrelStop::Sealed),
                None => Err(BarrelStop::Useless),
                Some(vessel) if vessel.liters > liquid.count => {
                    Err(BarrelStop::Shallow)
                },
                Some(vessel) => Ok(BarrelAction::Draw(vessel)),
            });
        }
        let water =
            |it: ItemStack| liquids.holding(it.item).any(|it| it.waters);
        if self.liquid.is_some_and(water)
            && let Some(dip) = content.quench(stack, hours)
        {
            return Some(if sealed {
                Err(BarrelStop::Sealed)
            } else {
                dip.map(BarrelAction::Quench).map_err(BarrelStop::Quench)
            });
        }
        let wants = self.wants(stack, holds, content)?;
        Some(if sealed {
            Err(BarrelStop::Sealed)
        } else {
            wants.map(BarrelAction::Put)
        })
    }
}

impl Vessel {
    /// Pour out what one full vessel has in it.
    pub fn poured(
        &self,
        full: &ItemStack,
        content: &Content,
    ) -> Option<ItemStack> {
        let sources = std::iter::once(full);
        ItemStack::made_of(self.liquid, self.liters, sources, content)
    }

    /// Fill one vessel with some of a liquid.
    pub fn filled(
        &self,
        liquid: &ItemStack,
        content: &Content,
    ) -> Option<ItemStack> {
        ItemStack::made_of(self.full, 1, std::iter::once(liquid), content)
    }
}
