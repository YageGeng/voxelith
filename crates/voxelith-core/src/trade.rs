//! What a trader has this week, and how goods and coins change hands.
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    BlockId, BlockPos, Content, Face, Furniture, Inventory, ItemId, ItemStack,
    Trader, Ware, Wares, content::Quotable,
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
}

impl Offer {
    /// Count the pieces and the coins of so many lots.
    pub fn sum(&self, lots: u16) -> (u32, u32) {
        let lots = u32::from(lots);
        (u32::from(self.count) * lots, u32::from(self.price) * lots)
    }
}

/// A wish of a player: one line of the list, once or as often as it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bargain {
    pub side: TradeSide,
    pub index: u8,
    pub all: bool,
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
/// this out by themselves from the place and the hour.
#[derive(Debug, Clone, TypedBuilder)]
pub struct Stall<'a> {
    pub trader: &'a Trader,
    pub week: i64,
    /// The hours until somebody else or something else is here.
    pub left: f64,
    /// The coins of the trader at the beginning of the week.
    purse: u16,
    pub sells: Vec<Offer>,
    pub buys: Vec<Offer>,
}

/// What has changed hands with one trader in this week. Nobody remembers it any longer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
pub struct Dealings {
    pub week: i64,
    /// How often each line of the list has been used.
    pub sold: Vec<u16>,
    pub bought: Vec<u16>,
    /// The coins that the trader has by now.
    pub purse: u32,
}

impl Dealings {
    /// Count the deals about one line.
    pub fn done(&self, side: TradeSide, index: usize) -> u16 {
        let lines = match side {
            TradeSide::Sells => &self.sold,
            TradeSide::Buys => &self.bought,
        };
        lines.get(index).copied().unwrap_or(0)
    }

    /// Note some more of them.
    fn note(&mut self, side: TradeSide, index: usize, lots: u16) {
        let lines = match side {
            TradeSide::Sells => &mut self.sold,
            TradeSide::Buys => &mut self.bought,
        };
        // A pack can have got a longer list since the last save.
        if lines.len() <= index {
            lines.resize(index + 1, 0);
        }
        if let Some(line) = lines.get_mut(index) {
            *line = line.saturating_add(lots);
        }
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

impl Quotable for Stall<'_> {
    /// Tell the rules that hold for all traders.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "days" => Self::WEEK / 24.,
            "fresh" => f64::from(Self::FRESH) * 100.,
            "whole" => f64::from(Self::WHOLE),
            _ => return None,
        })
    }
}

impl<'a> Stall<'a> {
    /// The hours between two visits.
    pub const WEEK: f64 = 7. * 24.;
    /// A price is off the usual one by this share at the most, before it is rounded to whole
    /// coins.
    pub const HAGGLE: f64 = 0.2;
    /// Food has to be this fresh, and tools and clothes have so many percent of their life.
    const FRESH: f32 = 0.5;
    const WHOLE: u16 = 95;

    /// Count the weeks of a place. Neighbours do not all change their goods on the same day.
    fn since(foot: BlockPos, hours: f64) -> f64 {
        hours / Self::WEEK + foot.fraction(u32::MAX)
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
        content: &'a Content,
    ) -> Option<Self> {
        let known: Vec<_> =
            content.traders.at(content.blocks.kind(block)).collect();
        let since = Self::since(foot, hours);
        let week = since.floor() as i64;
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
                .trader(trader)
                .week(week)
                .left((1. - since.rem_euclid(1.)) * Self::WEEK)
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

    /// Open the book of a week in which nobody has been here yet.
    pub fn untouched(&self) -> Dealings {
        Dealings::builder()
            .week(self.week)
            .sold(vec![0; self.sells.len()])
            .bought(vec![0; self.buys.len()])
            .purse(self.purse.into())
            .build()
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
        Bargain { side, index, all }: Bargain,
        dealings: &Dealings,
        inventory: &Inventory,
        content: &Content,
    ) -> Result<u16, TradeStop> {
        let index = usize::from(index);
        let offer = self.offers(side).get(index).ok_or(TradeStop::Out)?;
        let left = offer.lots.saturating_sub(dealings.done(side, index));
        if left == 0 {
            return Err(TradeStop::Out);
        }
        let owns = |item: ItemId, good: &dyn Fn(&ItemStack) -> bool| {
            let stacks = inventory.carried().filter(|it| it.item == item);
            let good = stacks.filter(|it| good(it));
            good.map(|it| u32::from(it.count)).sum::<u32>()
        };
        let price = u32::from(offer.price);
        let most = match side {
            TradeSide::Sells => {
                let coins = inventory.coins(self.trader.coin) / price;
                if coins == 0 {
                    return Err(TradeStop::Coins);
                }
                coins
            },
            TradeSide::Buys => {
                let count = u32::from(offer.count);
                let good = owns(offer.item, &|it| Self::takes(it, content));
                if good < count {
                    let enough = owns(offer.item, &|_| true) >= count;
                    return Err(if enough {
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
        let wanted = if all { u32::from(left) } else { 1 };
        Ok(most.min(wanted) as u16)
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
        let Bargain { side, index, .. } = bargain;
        let index = usize::from(index);
        let offer = self.offers(side).get(index).ok_or(TradeStop::Out)?;
        let (goods, coins) = offer.sum(lots);
        let coin = self.trader.coin;
        let (item, count) = match side {
            TradeSide::Sells => {
                inventory.pay(coins, |it| it.item == coin);
                dealings.purse = dealings.purse.saturating_add(coins);
                (offer.item, goods)
            },
            TradeSide::Buys => {
                inventory.pay(goods, |it| {
                    it.item == offer.item && Self::takes(it, content)
                });
                dealings.purse = dealings.purse.saturating_sub(coins);
                (coin, coins)
            },
        };
        dealings.note(side, index, lots);
        Ok(inventory.receive(item, count, content))
    }
}

impl Inventory {
    /// Count the coins in the bags.
    pub fn coins(&self, coin: ItemId) -> u32 {
        let coins = self.carried().filter(|it| it.item == coin);
        coins.map(|it| u32::from(it.count)).sum()
    }

    /// Look at everything in the bags that can be sold. What the player wears or has put
    /// down on a screen is not for sale.
    fn carried(&self) -> impl Iterator<Item = &ItemStack> {
        let bags = self.hotbar.iter().chain(&self.backpack).chain(&self.bag);
        bags.flatten()
    }

    /// Take so many of the matching things out of the bags. The caller has counted them.
    fn pay(&mut self, mut count: u32, wanted: impl Fn(&ItemStack) -> bool) {
        let bags = self.hotbar.iter_mut().chain(&mut self.backpack);
        for cell in bags.chain(&mut self.bag) {
            let Some(stack) = cell.filter(&wanted) else {
                continue;
            };
            let taken = count.min(stack.count.into());
            count -= taken;
            let left = stack.count - taken as u16;
            *cell = (left > 0).then_some(ItemStack {
                count: left,
                ..stack
            });
        }
    }

    /// Put so many new things into the bags, and return the full stacks without any room.
    fn receive(
        &mut self,
        item: ItemId,
        mut count: u32,
        content: &Content,
    ) -> Vec<ItemStack> {
        let most = content.items.def(item).map_or(1, |def| def.max_stack);
        let mut rest = Vec::new();
        while count > 0 {
            let part = count.min(most.max(1).into());
            count -= part;
            let stack = ItemStack::fresh(item, part as u16, content);
            rest.extend(stack.and_then(|it| self.insert(it, content)));
        }
        rest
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
        let mut chosen = Vec::new();
        while chosen.len() < wares.shown && !rest.is_empty() {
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
            offer.price(price).lots(self.between(ware.lots)).build()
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
