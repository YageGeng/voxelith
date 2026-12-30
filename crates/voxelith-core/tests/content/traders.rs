//! Traders: what they have, what they pay, and that nobody gets rich by walking in circles.
use std::collections::{BTreeSet, HashMap, HashSet};

use glam::IVec3;
use serde_json::json;
use voxelith_core::{
    Bargain, BlockId, BlockPos, Content, Inventory, ItemId, ItemStack, Offer,
    Stall, TradeSide, TradeStop,
};

use crate::Fixtures;

/// A visit to one trader with full access to both books.
struct Visit<'a> {
    content: &'a Content,
    stall: Stall<'a>,
    bags: Inventory,
}

impl<'a> Visit<'a> {
    /// Find a place and a week in which a trader has a line about this item.
    fn about(content: &'a Content, side: TradeSide, code: &str) -> (Self, u8) {
        let item = content.items.id(code).expect(code);
        let post = Self::post(content, "camp");
        let found = (0..400).find_map(|x| {
            let foot = BlockPos(IVec3::new(x, 80, 3));
            let stall = Stall::at(foot, post, 5000., content)?;
            let offers = stall.offers(side);
            let index = offers.iter().position(|it| it.item == item)?;
            Some((stall, index as u8))
        });
        let (stall, index) = found.expect(code);
        let bags = Inventory::default();
        let visit = Self {
            content,
            stall,
            bags,
        };
        (visit, index)
    }

    /// Name the block of a trader.
    fn post(content: &Content, name: &str) -> BlockId {
        content
            .blocks
            .id(&format!("base:trader-{name}"))
            .expect(name)
    }

    /// Put things into the bags.
    fn give(&mut self, item: ItemId, count: u16) {
        let stack = ItemStack::fresh(item, count, self.content);
        let stack = stack.expect("known item");
        assert_eq!(self.bags.insert(stack, self.content), None);
    }

    /// Count an item in the bags.
    fn owns(&self, item: ItemId) -> u32 {
        let stacks = self.bags.stacks().filter(|it| it.item == item);
        stacks.map(|it| u32::from(it.count)).sum()
    }
}

/// Everything that a trader pays for fits into the bags, or nobody could ever sell it. A
/// basket on the back is no part of them.
#[test]
fn every_sale_can_be_made() {
    let content = Fixtures::shared();
    for trader in content.traders.iter() {
        for ware in &trader.buys.all {
            let offer = Offer::builder().item(ware.item).count(ware.count);
            let offer = offer.price(ware.price).lots(1).build();
            let stall = Stall::builder().trader(trader).week(0).left(1.);
            let stall = stall.purse(1000).sells(Vec::new()).buys(vec![offer]);
            let stall = stall.build();
            let mut bags = Inventory::default();
            let goods = ItemStack::fresh(ware.item, ware.count, content);
            assert_eq!(bags.insert(goods.unwrap(), content), None);
            let bargain = Bargain {
                side: TradeSide::Buys,
                index: 0,
                all: false,
            };
            let mut dealings = stall.untouched();
            let rest = stall.strike(bargain, &mut dealings, &mut bags, content);
            let code = &content.items.def(ware.item).unwrap().code;
            assert_eq!(rest, Ok(Vec::new()), "{code}");
            assert_eq!(
                bags.coins(trader.coin),
                u32::from(ware.price),
                "{code}"
            );
        }
    }
}

/// Whoever buys something anywhere at the lowest price gets less for it everywhere else.
#[test]
fn nobody_gets_rich_by_walking_in_circles() {
    let content = Fixtures::shared();
    let mut prices: HashMap<ItemId, [f64; 2]> = HashMap::new();
    for trader in content.traders.iter() {
        for ware in &trader.sells.all {
            let least = f64::from(ware.haggled(0.)) / f64::from(ware.count);
            let known = prices.entry(ware.item).or_insert([f64::MAX, 0.]);
            known[0] = known[0].min(least);
        }
        for ware in &trader.buys.all {
            let most = f64::from(ware.haggled(1.)) / f64::from(ware.count);
            let known = prices.entry(ware.item).or_insert([f64::MAX, 0.]);
            known[1] = known[1].max(most);
        }
    }
    let both = prices
        .iter()
        .filter(|(_, [sold, bought])| *sold < f64::MAX && *bought > 0.);
    assert!(both.count() > 10);
    for (item, [sold, bought]) in prices {
        let code = &content.items.def(item).unwrap().code;
        assert!(
            sold > bought,
            "{code}: sold for {sold}, bought for {bought}"
        );
    }
    // Five coins give as much copper as one nugget, which is always cheaper to buy.
    let copper = content.items.id("base:copper-nugget").unwrap();
    let sells = content.traders.iter().flat_map(|it| &it.sells.all);
    let copper = sells.filter(|ware| ware.item == copper);
    for ware in copper {
        assert!(ware.haggled(1.) < 5 * ware.count);
    }
}

/// Both ends of a session find the same goods, which stay for a week and then change.
#[test]
fn goods_stay_for_a_week() {
    let content = Fixtures::shared();
    let post = Visit::post(content, "camp");
    let foot = BlockPos(IVec3::new(-431, 97, 1208));
    let at = |hours| Stall::at(foot, post, hours, content).unwrap();
    let first = at(1000.);
    let end = 1000. + first.left;
    for hours in [1000., 1000. + first.left / 2., end - 0.01] {
        let same = at(hours);
        assert_eq!(same.week, first.week);
        assert_eq!((&same.sells, &same.buys), (&first.sells, &first.buys));
        assert_eq!(same.trader.code, first.trader.code);
        assert!((hours + same.left - end).abs() < 1e-6);
    }
    let next = at(end + 0.01);
    assert_eq!(next.week, first.week + 1);
    assert!((next.left - Stall::WEEK).abs() < 0.1);
    // Travellers take turns at a camp, and everybody in a village has one profession.
    let kinds = content.traders.iter().count();
    let weeks = (0..40).map(|week| at(f64::from(week) * Stall::WEEK));
    let who: Vec<_> = weeks.map(|it| it.trader.code.clone()).collect();
    for round in who.windows(kinds) {
        let round: BTreeSet<_> = round.iter().collect();
        assert_eq!(round.len(), kinds);
    }
    let starts = (0..40).map(|x| {
        let foot = BlockPos(IVec3::new(x * 7, 97, 1208));
        Stall::at(foot, post, 0., content)
            .unwrap()
            .trader
            .code
            .clone()
    });
    assert_eq!(starts.collect::<BTreeSet<_>>().len(), kinds);
    for name in ["ore", "farm", "cloth"] {
        let post = Visit::post(content, name);
        for week in 0..20 {
            let hours = f64::from(week) * Stall::WEEK;
            let stall = Stall::at(foot, post, hours, content).unwrap();
            assert_eq!(stall.trader.code, format!("base:{name}"));
        }
    }
}

/// Every week has as many goods as the file says, without any of them twice, and with the
/// numbers inside of their limits. Rare goods are rarer.
#[test]
fn weeks_follow_the_price_list() {
    let content = Fixtures::shared();
    let post = Visit::post(content, "ore");
    let mut seen = HashMap::<ItemId, u32>::new();
    for x in 0..2000 {
        let foot = BlockPos(IVec3::new(x, 70, -x));
        let stall = Stall::at(foot, post, 0., content).unwrap();
        let trader = stall.trader;
        for (offers, wares) in
            [(&stall.sells, &trader.sells), (&stall.buys, &trader.buys)]
        {
            assert_eq!(offers.len(), wares.shown.min(wares.all.len()));
            let items: HashSet<_> = offers.iter().map(|it| it.item).collect();
            assert_eq!(items.len(), offers.len());
            for offer in offers {
                let ware = wares.all.iter().find(|it| it.item == offer.item);
                let ware = ware.unwrap();
                let prices = ware.haggled(0.)..=ware.haggled(1.);
                assert!(prices.contains(&offer.price));
                // Rounding adds half a coin at the most.
                let usual = f64::from(ware.price);
                let off = (f64::from(offer.price) - usual).abs();
                assert!(off <= usual * 0.2 + 0.5);
                assert!((ware.lots[0]..=ware.lots[1]).contains(&offer.lots));
                assert_eq!(offer.count, ware.count);
            }
        }
        for offer in &stall.sells {
            *seen.entry(offer.item).or_default() += 1;
        }
        let purse = stall.untouched().purse;
        let [least, most] = trader.purse.map(u32::from);
        assert!((least..=most).contains(&purse));
    }
    let count = |code| seen[&content.items.id(code).unwrap()];
    assert!(count("base:copper-nugget") > 1800);
    assert!((50..500).contains(&count("base:copper-pickaxe")));
}

/// Coins and goods only change hands, and a line is over once the week has no more of it.
#[test]
fn a_purchase_moves_coins_and_goods() {
    let content = Fixtures::shared();
    let (mut visit, index) =
        Visit::about(content, TradeSide::Sells, "base:tin-nugget");
    let coin = visit.stall.trader.coin;
    let offer = visit.stall.sells[usize::from(index)];
    let mut book = visit.stall.untouched();
    let purse = book.purse;
    let one = Bargain {
        side: TradeSide::Sells,
        index,
        all: false,
    };
    let strike = |visit: &mut Visit<'_>, book: &mut _, bargain| {
        visit.stall.strike(bargain, book, &mut visit.bags, content)
    };
    visit.give(coin, offer.price - 1);
    assert_eq!(strike(&mut visit, &mut book, one), Err(TradeStop::Coins));
    assert_eq!(book, visit.stall.untouched());
    visit.give(coin, 1);
    assert_eq!(strike(&mut visit, &mut book, one), Ok(Vec::new()));
    assert_eq!(visit.owns(coin), 0);
    assert_eq!(visit.owns(offer.item), u32::from(offer.count));
    assert_eq!(book.purse, purse + u32::from(offer.price));
    assert_eq!(book.done(TradeSide::Sells, index.into()), 1);
    // Everything else at once, with coins to spare.
    visit.give(coin, 100);
    let all = Bargain { all: true, ..one };
    let left = offer.lots - 1;
    if left > 0 {
        assert_eq!(strike(&mut visit, &mut book, all), Ok(Vec::new()));
    }
    let paid = u32::from(left * offer.price);
    assert_eq!(visit.owns(coin), 100 - paid);
    assert_eq!(visit.owns(offer.item), u32::from(offer.count * offer.lots));
    assert_eq!(strike(&mut visit, &mut book, all), Err(TradeStop::Out));
    // Nobody can ask for a line that is not there.
    let wrong = Bargain { index: 99, ..one };
    assert_eq!(strike(&mut visit, &mut book, wrong), Err(TradeStop::Out));
}

/// A trader pays from a purse that has an end, and takes neither stale nor worn things.
#[test]
fn a_sale_needs_good_goods_and_a_full_purse() {
    let content = Fixtures::shared();
    let (mut visit, index) =
        Visit::about(content, TradeSide::Buys, "base:raw-meat");
    let offer = visit.stall.buys[usize::from(index)];
    let coin = visit.stall.trader.coin;
    let mut book = visit.stall.untouched();
    let bargain = Bargain {
        side: TradeSide::Buys,
        index,
        all: true,
    };
    let lots = |visit: &Visit<'_>, book: &_| {
        visit.stall.lots(bargain, book, &visit.bags, content)
    };
    assert_eq!(lots(&visit, &book), Err(TradeStop::Goods));
    visit.give(offer.item, 60);
    let food = content.items.def(offer.item).unwrap().food.unwrap();
    #[expect(clippy::cast_sign_loss, reason = "no time is negative")]
    let stale = ((food.fresh_hours + food.rot_hours * 0.6) * 60.) as u32;
    let cell = visit.bags.stacks().position(|it| it.item == offer.item);
    assert!(cell.is_some());
    for stack in visit.bags.slots_mut().flatten() {
        stack.spoil = Some(stale);
    }
    assert_eq!(lots(&visit, &book), Err(TradeStop::Poor));
    for stack in visit.bags.slots_mut().flatten() {
        stack.spoil = Some(0);
    }
    assert_eq!(lots(&visit, &book), Ok(offer.lots));
    // One deal is in the purse, but not a second one, which the week still has.
    assert!(offer.lots > 1);
    let price = u32::from(offer.price);
    book.purse = 2 * price - 1;
    let Ok(rest) =
        visit
            .stall
            .strike(bargain, &mut book, &mut visit.bags, content)
    else {
        panic!("a sale");
    };
    assert!(rest.is_empty());
    assert_eq!(visit.owns(coin), price);
    assert_eq!(visit.owns(offer.item), 60 - u32::from(offer.count));
    assert_eq!(book.purse, price - 1);
    assert_eq!(lots(&visit, &book), Err(TradeStop::Purse));
    // A pickaxe that somebody has used for long is no longer worth its price.
    let (mut visit, index) =
        Visit::about(content, TradeSide::Buys, "base:copper-prospecting-pick");
    let pick = visit.stall.buys[usize::from(index)].item;
    let bargain = Bargain { index, ..bargain };
    let mut stack = ItemStack::fresh(pick, 1, content).unwrap();
    let new = stack.durability.unwrap();
    for (left, mends, expected) in [
        (new, 0, Ok(1)),
        (new - new / 25, 0, Ok(1)),
        (new - new / 15, 0, Err(TradeStop::Poor)),
        (new, 1, Err(TradeStop::Poor)),
    ] {
        (stack.durability, stack.mends) = (Some(left), mends);
        visit.bags.hotbar[3] = Some(stack);
        let book = visit.stall.untouched();
        let lots = visit.stall.lots(bargain, &book, &visit.bags, content);
        assert_eq!(lots, expected, "{left} of {new}, mended {mends}");
    }
    // What is worn or lies on the cursor is not for sale.
    visit.bags.hotbar[3] = None;
    (stack.durability, stack.mends) = (Some(new), 0);
    visit.bags.cursor = Some(stack);
    let book = visit.stall.untouched();
    let lots = visit.stall.lots(bargain, &book, &visit.bags, content);
    assert_eq!(lots, Err(TradeStop::Goods));
}

/// Full bags lose nothing: whatever finds no room comes back in whole stacks.
#[test]
fn full_bags_return_the_rest() {
    let content = Fixtures::shared();
    let (mut visit, index) =
        Visit::about(content, TradeSide::Sells, "base:charcoal");
    let offer = visit.stall.sells[usize::from(index)];
    let stone = content.items.id("base:stone").unwrap();
    let full = ItemStack::fresh(stone, 64, content);
    visit.bags.hotbar.fill(full);
    visit.bags.backpack.fill(full);
    // The coins do not go away as a whole, so their cell stays taken.
    let coin = ItemStack::fresh(visit.stall.trader.coin, 100, content);
    visit.bags.hotbar[0] = coin;
    let bargain = Bargain {
        side: TradeSide::Sells,
        index,
        all: false,
    };
    let mut book = visit.stall.untouched();
    let rest = visit
        .stall
        .strike(bargain, &mut book, &mut visit.bags, content)
        .unwrap();
    assert_eq!(rest.len(), 1);
    assert_eq!((rest[0].item, rest[0].count), (offer.item, offer.count));
}

/// Mistakes in a price list are named with their place.
#[test]
fn impossible_price_lists_are_refused() {
    for (at, value, expected) in [
        ("coin", json!("gold"), "unknown item"),
        ("posts", json!(["door"]), "the place of a trader"),
        ("posts", json!([]), "nobody ever meets"),
        ("purse", json!([9, 3]), "least and most"),
        ("skin", json!("entity/nobody"), "missing texture"),
        ("sells.shown", json!(10), "one row"),
        ("sells.all.0.item", json!("copper-coin"), "money itself"),
        ("sells.all.0.count", json!(0), "at most a stack"),
        ("sells.all.0.price", json!(0), "1 to 1000"),
        ("sells.all.0.lots", json!([3, 2]), "growing"),
        ("sells.all.0.weight", json!(0), "positive"),
        ("sells.all.1.item", json!("copper-nugget"), "twice"),
        (
            "buys.all.0.item",
            json!("meal-soup"),
            "only comes out of a pot",
        ),
    ] {
        let error =
            Fixtures::shipped_with(&[("traders/ore", at, value.clone())])
                .unwrap_err()
                .to_string();
        assert!(error.contains(expected), "{at} {value}: {error}");
    }
}
