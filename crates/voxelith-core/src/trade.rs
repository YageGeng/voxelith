//! What a trader has this week, and how goods and coins change hands.
use std::{borrow::Cow, collections::BTreeMap, num::NonZeroU16, sync::Arc};

use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    BlockId, BlockPos, Content, Face, Furniture, HOURS_PER_DAY, Inventory,
    ItemId, ItemStack, Lead, Quality, Trader, Ware, Wares, content::Quotable,
};

/// The two sides of a price list, named by what the trader does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TradeSide {
    Sells,
    Buys,
}

/// One line of the price list of a week.
#[derive(Debug, Clone, Copy, PartialEq, Eq, TypedBuilder)]
pub struct Offer {
    pub item: ItemId,
    /// How many pieces change hands at once, for so many coins.
    pub count: u16,
    pub price: u16,
    /// How many times in this week.
    pub lots: u16,
    /// How the piece was made, which counts for tools of iron.
    #[builder(default)]
    pub quality: Quality,
}

impl Offer {
    /// Count the pieces and the coins of so many lots.
    pub fn sum(&self, lots: u16) -> (u32, u32) {
        let lots = u32::from(lots);
        (u32::from(self.count) * lots, u32::from(self.price) * lots)
    }
}

/// Who stands where in which week. Everything on offer follows from that.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Visit {
    /// The lower half of the block of the trader.
    pub foot: BlockPos,
    /// The code of the profession.
    pub trader: String,
    pub week: i64,
}

/// Somebody who tells a way: the place, what the way leads to, and which of several.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Signpost {
    pub foot: BlockPos,
    pub lead: Lead,
    /// Counts the visits of this one. There is only one nearest village, whoever stands here.
    pub round: i64,
}

impl From<&Stall> for Signpost {
    /// Ask whoever stands there in this week.
    fn from(stall: &Stall) -> Self {
        Self {
            foot: stall.foot,
            lead: stall.trader.knows,
            round: match stall.trader.knows {
                Lead::Village => 0,
                Lead::Cellar => stall.round,
            },
        }
    }
}

/// A wish of a player: one ware of the list, which each side has only once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bargain {
    pub side: TradeSide,
    pub item: ItemId,
    /// How many lots at the most. Fewer change hands if there is not enough for all of them.
    pub most: NonZeroU16,
}

/// Why nothing changes hands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TradeStop {
    /// The week has no more of it, or never had it.
    Out,
    /// The player lacks the coins.
    Coins,
    /// The trader does.
    Purse,
    /// The player has too few of them.
    Goods,
    /// The player has enough, but too much of it is stale, worn or mended.
    Poor,
}

/// Somebody at a place in one week, with everything on offer. Both ends of a session work
/// this out by themselves from the place and the hour, and it stays the same for the week.
#[derive(Debug, Clone, TypedBuilder)]
pub struct Stall {
    pub foot: BlockPos,
    pub trader: Arc<Trader>,
    pub week: i64,
    /// How often everybody who takes turns here has come and gone.
    #[builder(default)]
    pub round: i64,
    /// The hour in which somebody else or something else is here.
    pub ends: f64,
    /// The coins of the trader at the beginning of the week.
    purse: u16,
    pub sells: Vec<Offer>,
    pub buys: Vec<Offer>,
}

/// What has changed hands with one trader in this week. Nobody remembers it any longer.
///
/// It counts by the ware and not by the line, because a pack can change the list in the
/// middle of a week.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
pub struct Dealings<I: Ord = ItemId> {
    /// The code of the profession. Nobody else goes on with this.
    pub trader: String,
    pub week: i64,
    /// How many lots of each ware the trader has sold and bought.
    #[builder(default)]
    pub sold: BTreeMap<I, u16>,
    #[builder(default)]
    pub bought: BTreeMap<I, u16>,
    /// The coins that the trader has by now.
    pub purse: u32,
}

/// The same with codes, because pack edits can reassign every runtime ID.
pub type SavedDealings = Dealings<String>;

impl Dealings {
    /// Count the lots of one ware that are gone.
    pub fn done(&self, side: TradeSide, item: ItemId) -> u16 {
        let lots = match side {
            TradeSide::Sells => &self.sold,
            TradeSide::Buys => &self.bought,
        };
        lots.get(&item).copied().unwrap_or(0)
    }

    /// Note some more of them.
    fn note(&mut self, side: TradeSide, item: ItemId, lots: u16) {
        let known = match side {
            TradeSide::Sells => &mut self.sold,
            TradeSide::Buys => &mut self.bought,
        };
        let known = known.entry(item).or_default();
        *known = known.saturating_add(lots);
    }
}

impl<I: Ord> Dealings<I> {
    /// Translate every ware, and forget those that nobody knows any more.
    fn map<T: Ord>(self, convert: impl Fn(I) -> Option<T>) -> Dealings<T> {
        let wares = |lots: BTreeMap<I, u16>| {
            let lots = lots.into_iter();
            lots.filter_map(|(item, lots)| Some((convert(item)?, lots)))
                .collect()
        };
        Dealings::builder()
            .trader(self.trader)
            .week(self.week)
            .sold(wares(self.sold))
            .bought(wares(self.bought))
            .purse(self.purse)
            .build()
    }
}

impl From<(&Dealings, &Content)> for SavedDealings {
    /// Freeze the wares against the registry that issued their IDs.
    fn from((dealings, content): (&Dealings, &Content)) -> Self {
        dealings.clone().map(|item| {
            let def = content.items.def(item)?;
            Some(def.code.clone())
        })
    }
}

impl SavedDealings {
    /// Refuse numbers that no trade can lead to.
    ///
    /// Any purse will do. A pack can change its list in the middle of a week, so nobody knows
    /// what has filled it, and however full it is, the lots limit what it can buy.
    pub fn is_valid(&self) -> bool {
        let mut lots = self.sold.values().chain(self.bought.values());
        lots.all(|&it| it <= Trader::LOTS)
    }

    /// Resolve the saved codes against the content of this session.
    pub fn resolve(self, content: &Content) -> Dealings {
        self.map(|code| content.items.id(&code))
    }
}

impl TradeStop {
    /// Name the text that explains it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Out => "trade.out",
            Self::Coins => "trade.coins",
            Self::Purse => "trade.purse",
            Self::Goods => "trade.goods",
            Self::Poor => "trade.poor",
        }
    }
}

impl Quotable for Stall {
    /// Tell the rules that hold for all traders.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "days" => Self::WEEK / HOURS_PER_DAY,
            "fresh" => f64::from(Self::FRESH) * 100.,
            "whole" => f64::from(Self::WHOLE),
            _ => return None,
        })
    }
}

impl Stall {
    /// The hours between two visits.
    pub const WEEK: f64 = 7. * HOURS_PER_DAY;
    /// A price is off the usual one by this share at the most, before it is rounded to whole
    /// coins.
    pub const HAGGLE: f64 = 0.2;
    /// Food has to be this fresh, and tools and clothes have so many percent of their life.
    const FRESH: f32 = 0.5;
    const WHOLE: u16 = 95;

    /// Count the weeks of a place. Neighbours do not all change their goods on the same day.
    fn since(foot: BlockPos, hours: f64) -> f64 {
        hours / Self::WEEK + Self::shift(foot)
    }

    /// Tell which part of a week a place is ahead of the calendar.
    fn shift(foot: BlockPos) -> f64 {
        foot.fraction(u32::MAX)
    }

    /// Number the week at some hour, which is another one for each place.
    pub fn week(foot: BlockPos, hours: f64) -> i64 {
        Self::since(foot, hours).floor() as i64
    }

    /// Tell whose turn it is at a place that so many traders visit one after the other. Each
    /// place begins with another one.
    fn turn(foot: BlockPos, week: i64, traders: usize) -> Option<usize> {
        let first = foot.fraction(u32::MAX - 1) * traders as f64;
        let turn = first as i64 + week;
        usize::try_from(turn.checked_rem_euclid(traders as i64)?).ok()
    }

    /// Find the place where the figure of a trader stands, by either half of its block.
    pub fn foot(
        pos: BlockPos,
        block: BlockId,
        content: &Content,
    ) -> Option<BlockPos> {
        let def = content.blocks.def(block)?;
        (def.furniture() == Some(Furniture::Trader)).then(|| {
            let half = def.partner().filter(|it| it.side == Face::Down);
            half.map_or(pos, |_| BlockPos(pos.0 - glam::IVec3::Y))
        })
    }

    /// Work out who is here at some hour, and what there is to buy and to sell.
    pub fn at(
        foot: BlockPos,
        block: BlockId,
        hours: f64,
        content: &Content,
    ) -> Option<Self> {
        let known: Vec<_> =
            content.traders.at(content.blocks.kind(block)).collect();
        let week = Self::week(foot, hours);
        let mut draws = Draws {
            foot,
            week,
            count: 0,
        };
        let trader = *known.get(Self::turn(foot, week, known.len())?)?;
        let purse = draws.between(trader.purse);
        let sells = draws.offers(&trader.sells);
        let buys = draws.offers(&trader.buys);
        Some(
            Self::builder()
                .foot(foot)
                .trader(Arc::clone(trader))
                .week(week)
                .round(week.div_euclid(known.len() as i64))
                .ends((week as f64 + 1. - Self::shift(foot)) * Self::WEEK)
                .purse(purse)
                .sells(sells)
                .buys(buys)
                .build(),
        )
    }

    /// Lend one side of the list.
    pub fn offers(&self, side: TradeSide) -> &[Offer] {
        match side {
            TradeSide::Sells => &self.sells,
            TradeSide::Buys => &self.buys,
        }
    }

    /// Find a ware on one side of the list.
    pub fn offer(&self, side: TradeSide, item: ItemId) -> Option<&Offer> {
        self.offers(side).iter().find(|it| it.item == item)
    }

    /// Count the hours until somebody else or something else is here.
    pub fn left(&self, hours: f64) -> f64 {
        (self.ends - hours).clamp(0., Self::WEEK)
    }

    /// Name the trader, the place and the week.
    pub fn visit(&self) -> Visit {
        Visit {
            foot: self.foot,
            trader: self.trader.code.clone(),
            week: self.week,
        }
    }

    /// Tell whether somebody means these very goods.
    pub fn is_at(&self, visit: &Visit) -> bool {
        self.foot == visit.foot
            && self.week == visit.week
            && self.trader.code == visit.trader
    }

    /// Open the book of a week in which nobody has been here yet.
    pub fn untouched(&self) -> Dealings {
        Dealings::builder()
            .trader(self.trader.code.clone())
            .week(self.week)
            .purse(self.purse.into())
            .build()
    }

    /// Go on with what is known about this place, unless it is about another week or about
    /// somebody else. Both ends forget such a book in the same way.
    pub fn book<'b>(&self, known: Option<&'b Dealings>) -> Cow<'b, Dealings> {
        let own = known
            .filter(|it| it.week == self.week && it.trader == self.trader.code);
        own.map_or_else(|| Cow::Owned(self.untouched()), Cow::Borrowed)
    }

    /// Tell whether a trader takes such a stack at all, and how good it is otherwise. What
    /// is hot, filled or mended has no price, and neither has a meal.
    fn takes(stack: &ItemStack, content: &Content) -> bool {
        let Some(def) = content.items.def(stack.item) else {
            return false;
        };
        let whole = stack.durability.zip(def.lasts(stack.quality));
        let fresh = def.food.zip(stack.spoil);
        stack.mends == 0
            && stack.hot.is_none()
            && stack.load.is_none()
            && stack.meal.is_none()
            && whole.is_none_or(|(left, new)| {
                u32::from(left) * 100 >= u32::from(new) * u32::from(Self::WHOLE)
            })
            && fresh.is_none_or(|(food, minutes)| {
                food.freshness(minutes) >= Self::FRESH
            })
    }

    /// Count how often a bargain can be struck right now, or say why it cannot.
    ///
    /// Both ends use the same answer, so a line on the screen looks as good as it is.
    pub fn lots(
        &self,
        Bargain { side, item, most }: Bargain,
        dealings: &Dealings,
        inventory: &Inventory,
        content: &Content,
    ) -> Result<u16, TradeStop> {
        let offer = self.offer(side, item).ok_or(TradeStop::Out)?;
        let left = offer.lots.saturating_sub(dealings.done(side, item));
        // Nobody can offer nothing, or give it away.
        if left == 0 || offer.count == 0 || offer.price == 0 {
            return Err(TradeStop::Out);
        }
        let price = u32::from(offer.price);
        let possible = match side {
            TradeSide::Sells => {
                let coins = inventory.coins(self.trader.coin, content) / price;
                if coins == 0 {
                    return Err(TradeStop::Coins);
                }
                coins
            },
            TradeSide::Buys => {
                let count = u32::from(offer.count);
                let good = inventory.count_wares(content, |it| {
                    it.item == item && Self::takes(it, content)
                });
                if good < count {
                    let all =
                        inventory.count_wares(content, |it| it.item == item);
                    return Err(if all >= count {
                        TradeStop::Poor
                    } else {
                        TradeStop::Goods
                    });
                }
                let coins = dealings.purse / price;
                if coins == 0 {
                    return Err(TradeStop::Purse);
                }
                coins.min(good / count)
            },
        };
        Ok(possible.min(most.get().min(left).into()) as u16)
    }

    /// Strike a bargain, and return whatever finds no room in the bags.
    pub fn strike(
        &self,
        bargain: Bargain,
        dealings: &mut Dealings,
        inventory: &mut Inventory,
        content: &Content,
    ) -> Result<Vec<ItemStack>, TradeStop> {
        let lots = self.lots(bargain, dealings, inventory, content)?;
        let Bargain { side, item, .. } = bargain;
        let offer = self.offer(side, item).ok_or(TradeStop::Out)?;
        let (goods, coins) = offer.sum(lots);
        let coin = self.trader.coin;
        let (given, count) = match side {
            TradeSide::Sells => (item, goods),
            TradeSide::Buys => (coin, coins),
        };
        // Nobody pays for something that does not exist, or gets it for too little.
        let given = ItemStack::fresh(given, 1, content);
        let mut given = given.ok_or(TradeStop::Out)?;
        if side == TradeSide::Sells {
            given = given.of_quality(offer.quality, content);
        }
        let (paid, stop) = match side {
            TradeSide::Sells => (
                inventory.spend(coins, content, |it| it.item == coin),
                TradeStop::Coins,
            ),
            TradeSide::Buys => (
                inventory.spend(goods, content, |it| {
                    it.item == item && Self::takes(it, content)
                }),
                TradeStop::Goods,
            ),
        };
        if !paid {
            return Err(stop);
        }
        dealings.purse = match side {
            TradeSide::Sells => dealings.purse.saturating_add(coins),
            TradeSide::Buys => dealings.purse.saturating_sub(coins),
        };
        dealings.note(side, item, lots);
        Ok(inventory.receive(given, count, content))
    }
}

impl Inventory {
    /// Count the coins in the bags.
    pub fn coins(&self, coin: ItemId, content: &Content) -> u32 {
        self.count_wares(content, |it| it.item == coin)
    }

    /// Put so many pieces like this new one into the bags, and return the full stacks without
    /// any room.
    fn receive(
        &mut self,
        piece: ItemStack,
        count: u32,
        content: &Content,
    ) -> Vec<ItemStack> {
        let stacks = piece.in_stacks(count, content);
        stacks.filter_map(|it| self.insert(it, content)).collect()
    }
}

/// The luck of one place in one week, which is the same for everybody who asks.
struct Draws {
    foot: BlockPos,
    week: i64,
    count: u32,
}

impl Draws {
    /// A week never takes more draws than this.
    const MOST: i64 = 256;

    /// Draw a number from zero up to, but without, one.
    #[expect(
        clippy::cast_sign_loss,
        reason = "any bits of the week make a good salt"
    )]
    fn unit(&mut self) -> f64 {
        let salt = self.week.wrapping_mul(Self::MOST) as u32;
        let draw = self.foot.fraction(salt.wrapping_add(self.count));
        self.count += 1;
        draw.min(1. - f64::EPSILON)
    }

    /// Draw the index of one of so many things.
    #[expect(clippy::cast_sign_loss, reason = "no draw is negative")]
    fn below(&mut self, count: usize) -> usize {
        (self.unit() * count as f64) as usize
    }

    /// Draw one of the numbers between these two, both of them included.
    fn between(&mut self, [least, most]: [u16; 2]) -> u16 {
        least + self.below(usize::from(most - least) + 1) as u16
    }

    /// Choose the wares of a week by their weights, and keep them in the order of the list.
    fn offers(&mut self, wares: &Wares) -> Vec<Offer> {
        let mut rest: Vec<_> = wares.all.iter().enumerate().collect();
        let mut chosen = Vec::with_capacity(wares.shown);
        while chosen.len() < wares.shown && !rest.is_empty() {
            // A great weight would swallow the small ones if it only were taken off the sum.
            let sum: f64 = rest.iter().map(|it| f64::from(it.1.weight)).sum();
            let mut wanted = self.unit() * sum;
            let index = rest.iter().position(|(_, ware)| {
                wanted -= f64::from(ware.weight);
                wanted < 0.
            });
            chosen.push(rest.remove(index.unwrap_or(rest.len() - 1)));
        }
        chosen.sort_unstable_by_key(|(index, _)| *index);
        let offers = chosen.into_iter().map(|(_, ware)| {
            let price = ware.haggled(self.unit());
            let offer = Offer::builder().item(ware.item).count(ware.count);
            let offer = offer.price(price).lots(self.between(ware.lots));
            offer.quality(ware.quality).build()
        });
        offers.collect()
    }
}

impl Ware {
    /// Tell the price at some luck from zero to one.
    #[expect(clippy::cast_sign_loss, reason = "no price is negative")]
    pub fn haggled(&self, luck: f64) -> u16 {
        let factor = 1. + Stall::HAGGLE * (2. * luck - 1.);
        let price = (f64::from(self.price) * factor).round();
        (price as u16).max(1)
    }
}
