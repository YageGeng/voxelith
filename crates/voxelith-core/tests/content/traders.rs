//! Traders: what they have, what they pay, and that nobody gets rich by walking in circles.
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs,
    num::NonZeroU16,
    path::Path,
    sync::Arc,
};

use glam::IVec3;
use serde_json::{Value, json};
use voxelith_core::{
    Bargain, BlockId, BlockPos, BlockRegistry, Content, Dealings, Ingredient,
    Inventory, ItemId, ItemStack, Lead, Offer, Quality, Recipe, SavedDealings,
    Signpost, Stall, TradeSide, TradeStop, Trader,
};

use crate::Fixtures;

/// A visit to one trader with full access to both books.
struct Visit<'a> {
    content: &'a Content,
    stall: Stall,
    bags: Inventory,
}

impl<'a> Visit<'a> {
    /// Find a place and a week in which a trader has a line about this item.
    fn about(
        content: &'a Content,
        side: TradeSide,
        code: &str,
    ) -> (Self, Offer) {
        let item = content.items.id(code).expect(code);
        let post = Self::post(content, "camp");
        let found = (0..400).find_map(|x| {
            let foot = BlockPos(IVec3::new(x, 80, 3));
            let stall = Stall::at(foot, post, 5000., content)?;
            let offer = *stall.offer(side, item)?;
            Some((stall, offer))
        });
        let (stall, offer) = found.expect(code);
        let bags = Inventory::default();
        let visit = Self {
            content,
            stall,
            bags,
        };
        (visit, offer)
    }

    /// Wish for one lot of a ware.
    fn one(side: TradeSide, item: ItemId) -> Bargain {
        let most = NonZeroU16::MIN;
        Bargain { side, item, most }
    }

    /// Wish for as many lots of a ware as there are.
    fn all(side: TradeSide, item: ItemId) -> Bargain {
        let most = NonZeroU16::MAX;
        Bargain { side, item, most }
    }

    /// Name the block of a trader.
    fn post(content: &Content, name: &str) -> BlockId {
        content
            .blocks
            .id(&format!("base:trader-{name}"))
            .expect(name)
    }

    /// Set a trader up with any lists, even those that no file can have.
    fn stall(trader: &Arc<Trader>, [sells, buys]: [Vec<Offer>; 2]) -> Stall {
        Stall::builder()
            .foot(BlockPos(IVec3::ZERO))
            .trader(Arc::clone(trader))
            .week(0)
            .ends(1.)
            .purse(1000)
            .sells(sells)
            .buys(buys)
            .build()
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
            let stall = Visit::stall(trader, [Vec::new(), vec![offer]]);
            let mut bags = Inventory::default();
            let goods = ItemStack::fresh(ware.item, ware.count, content);
            assert_eq!(bags.insert(goods.unwrap(), content), None);
            let bargain = Visit::one(TradeSide::Buys, ware.item);
            let mut dealings = stall.untouched();
            let rest = stall.strike(bargain, &mut dealings, &mut bags, content);
            let code = &content.items.def(ware.item).unwrap().code;
            assert_eq!(rest, Ok(Vec::new()), "{code}");
            assert_eq!(
                bags.coins(trader.coin, content),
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

/// The prices of single pieces in the luckiest week of all.
struct Prices<'a>(&'a Content);

impl Prices<'_> {
    /// Find the least that anybody asks for one piece.
    fn asked(&self, item: ItemId) -> Option<f64> {
        let wares = self.0.traders.iter().flat_map(|it| &it.sells.all);
        let wares = wares.filter(|ware| ware.item == item);
        let each =
            wares.map(|it| f64::from(it.haggled(0.)) / f64::from(it.count));
        each.reduce(f64::min)
    }

    /// Find the most that anybody pays for one piece.
    fn paid(&self, item: ItemId) -> Option<f64> {
        let wares = self.0.traders.iter().flat_map(|it| &it.buys.all);
        let wares = wares.filter(|ware| ware.item == item);
        let each =
            wares.map(|it| f64::from(it.haggled(1.)) / f64::from(it.count));
        each.reduce(f64::max)
    }

    /// Add up what the parts of a recipe cost, if all of them are for sale. Tools stay.
    fn parts(&self, recipe: &Recipe) -> Option<f64> {
        let inputs = recipe.shape.inputs();
        let parts =
            inputs.filter(|it| !matches!(it.item, Ingredient::Tool(..)));
        parts
            .map(|part| {
                let all = self.0.items.iter();
                let all = all.filter(|(id, def)| part.item.matches(*id, def));
                let least = all.filter_map(|(id, _)| self.asked(id));
                Some(least.reduce(f64::min)? * f64::from(part.count))
            })
            .sum()
    }

    /// Name the item with this code.
    fn item(&self, code: &str) -> ItemId {
        self.0.items.id(&format!("base:{code}")).expect(code)
    }
}

/// Nobody gets rich at a workbench beside a trader either: whatever is made of bought parts
/// brings no more than these parts have cost.
#[test]
fn nobody_gets_rich_at_a_workbench() {
    let prices = Prices(Fixtures::shared());
    let mut known = 0;
    for recipe in prices.0.recipes.all() {
        // These return the same thing in another state, for which nobody pays more.
        if recipe.dyes || recipe.coats.is_some() {
            continue;
        }
        let (item, count) = recipe.output;
        let Some((paid, cost)) = prices.paid(item).zip(prices.parts(recipe))
        else {
            continue;
        };
        known += 1;
        let paid = paid * f64::from(count);
        let code = &prices.0.items.def(item).unwrap().code;
        assert!(paid <= cost, "{code}: costs {cost}, brings {paid}");
    }
    assert!(known > 1, "{known}");
}

/// Whoever smelts their own iron pays less than somebody who buys it in the luckiest week, even
/// with all of the ore and charcoal from traders in the worst one. Steel and tools cost more
/// again, and the best things are not for sale.
#[test]
fn iron_is_cheaper_to_make_than_to_buy() {
    let prices = Prices(Fixtures::shared());
    let traders = || prices.0.traders.iter();
    let sold = |code| {
        let item = prices.item(code);
        let wares = traders().flat_map(|it| &it.sells.all);
        wares.filter(move |ware| ware.item == item)
    };
    // Whole lots only, because nobody sells a part of one.
    let dearest = |code, count: u16| {
        let lots = sold(code).map(|it| {
            u32::from(it.haggled(1.)) * u32::from(count.div_ceil(it.count))
        });
        f64::from(lots.max().expect(code))
    };
    let asked = |code| prices.asked(prices.item(code)).expect(code);
    // A bloom takes twenty nuggets and one piece of fuel, and the forge another one.
    let own = dearest("iron-nugget", 20) + dearest("charcoal", 2);
    assert!(own < asked("iron-ingot"), "{own}");
    assert!(asked("steel-ingot") > 1.5 * dearest("iron-ingot", 1));
    for tool in ["iron-pickaxe", "iron-axe", "iron-hammer"] {
        assert!(asked(tool) > 2.5 * own, "{tool}");
    }
    for code in [
        "steel-pickaxe",
        "steel-plate",
        "iron-plate",
        "iron-plate-armor",
        "steel-plate-armor",
        "iron-anvil",
        "leather-armor",
    ] {
        assert_eq!(prices.asked(prices.item(code)), None, "{code}");
    }
    // The iron and the ore of a whole village in a week are less than half of an anvil.
    let weekly = |code| -> u32 {
        sold(code).map(|it| u32::from(it.count * it.lots[1])).sum()
    };
    assert!(20 * weekly("iron-ingot") + weekly("iron-nugget") < 100);
}

/// Iron cannot be cast, so whatever a smith sells is as good as from an anvil.
#[test]
fn a_smith_sells_forged_tools() {
    let content = Fixtures::shared();
    let (mut visit, offer) =
        Visit::about(content, TradeSide::Sells, "base:iron-pickaxe");
    visit.give(visit.stall.trader.coin, 100);
    visit.give(visit.stall.trader.coin, 100);
    visit.give(visit.stall.trader.coin, 100);
    visit.give(visit.stall.trader.coin, 100);
    let mut book = visit.stall.untouched();
    let one = Visit::one(TradeSide::Sells, offer.item);
    let deal = visit.stall.strike(one, &mut book, &mut visit.bags, content);
    assert_eq!(deal, Ok(Vec::new()));
    let pick = visit.bags.stacks().find(|it| it.item == offer.item);
    let def = content.items.def(offer.item).unwrap();
    let pick = pick.unwrap();
    assert_eq!(pick.quality, Quality::Forged);
    assert_eq!(pick.durability, def.lasts(Quality::Forged));
}

/// Somebody who shares a place talks about every cellar in turn, not only about those that
/// the calendar happens to bring up.
#[test]
fn a_shared_place_counts_its_rounds() {
    let content = Fixtures::shared();
    let post = Visit::post(content, "camp");
    let foot = BlockPos(IVec3::new(612, 164, 61));
    let posts = (0..60).map(|week| {
        let hours = f64::from(week) * Stall::WEEK;
        Signpost::from(&Stall::at(foot, post, hours, content).unwrap())
    });
    let (cellars, villages): (Vec<_>, Vec<_>) =
        posts.partition(|it| it.lead == Lead::Cellar);
    assert!(villages.iter().all(|it| it.round == 0));
    let rounds: Vec<_> = cellars.iter().map(|it| it.round).collect();
    assert!(rounds.len() >= 9);
    assert!(rounds.windows(2).all(|it| it[1] == it[0] + 1), "{rounds:?}");
}

/// Both ends of a session find the same goods, which stay for a week and then change.
#[test]
fn goods_stay_for_a_week() {
    let content = Fixtures::shared();
    let post = Visit::post(content, "camp");
    let foot = BlockPos(IVec3::new(-431, 97, 1208));
    let at = |hours| Stall::at(foot, post, hours, content).unwrap();
    let first = at(1000.);
    let left = first.left(1000.);
    let end = 1000. + left;
    for hours in [1000., 1000. + left / 2., end - 0.01] {
        let same = at(hours);
        assert_eq!(same.week, first.week);
        assert_eq!((&same.sells, &same.buys), (&first.sells, &first.buys));
        assert_eq!(same.trader.code, first.trader.code);
        assert!((hours + same.left(hours) - end).abs() < 1e-6);
    }
    let next = at(end + 0.01);
    assert_eq!(next.week, first.week + 1);
    assert!((next.left(end + 0.01) - Stall::WEEK).abs() < 0.1);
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
    for name in ["ore", "farm", "cloth", "smith", "sundries", "relic"] {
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
        let trader = &stall.trader;
        for (offers, wares) in
            [(&stall.sells, &trader.sells), (&stall.buys, &trader.buys)]
        {
            assert_eq!(offers.len(), wares.shown);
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
    let (mut visit, offer) =
        Visit::about(content, TradeSide::Sells, "base:tin-nugget");
    let coin = visit.stall.trader.coin;
    let mut book = visit.stall.untouched();
    let purse = book.purse;
    let one = Visit::one(TradeSide::Sells, offer.item);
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
    assert_eq!(book.done(TradeSide::Sells, offer.item), 1);
    // Everything else at once, with coins to spare.
    visit.give(coin, 100);
    let all = Visit::all(TradeSide::Sells, offer.item);
    let left = offer.lots - 1;
    if left > 0 {
        assert_eq!(strike(&mut visit, &mut book, all), Ok(Vec::new()));
    }
    let paid = u32::from(left * offer.price);
    assert_eq!(visit.owns(coin), 100 - paid);
    assert_eq!(visit.owns(offer.item), u32::from(offer.count * offer.lots));
    assert_eq!(strike(&mut visit, &mut book, all), Err(TradeStop::Out));
    // Nobody can ask for a line that is not there.
    let wrong = Bargain { item: coin, ..one };
    assert_eq!(strike(&mut visit, &mut book, wrong), Err(TradeStop::Out));
}

/// A trader pays from a purse that has an end, and takes neither stale nor worn things.
#[test]
fn a_sale_needs_good_goods_and_a_full_purse() {
    let content = Fixtures::shared();
    let (mut visit, offer) =
        Visit::about(content, TradeSide::Buys, "base:raw-meat");
    let coin = visit.stall.trader.coin;
    let mut book = visit.stall.untouched();
    let bargain = Visit::all(TradeSide::Buys, offer.item);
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
    let (mut visit, offer) =
        Visit::about(content, TradeSide::Buys, "base:copper-prospecting-pick");
    let pick = offer.item;
    let bargain = Bargain {
        item: pick,
        ..bargain
    };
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

/// Whoever buys something several times at once gets no more than that.
#[test]
fn several_lots_change_hands_at_once() {
    let content = Fixtures::shared();
    let trader = content.traders.iter().next().unwrap();
    let item = content.items.id("base:tin-nugget").unwrap();
    let offer = Offer::builder().item(item).count(2).price(3).lots(9);
    let stall = Visit::stall(trader, [vec![offer.build()], Vec::new()]);
    let mut book = stall.untouched();
    let mut bags = Inventory::default();
    bags.hotbar[0] = ItemStack::fresh(trader.coin, 20, content);
    let mut most = |count| {
        let most = NonZeroU16::new(count).unwrap();
        let bargain = Bargain {
            most,
            ..Visit::one(TradeSide::Sells, item)
        };
        stall
            .strike(bargain, &mut book, &mut bags, content)
            .unwrap();
        bags.coins(trader.coin, content)
    };
    assert_eq!(most(4), 8);
    // There are coins for two more lots only.
    assert_eq!(most(4), 2);
}

/// A book counts by the ware. A pack that sorts its list anew, or leaves some of it out, in
/// the middle of a week neither fills up what is gone nor sells out anything else.
#[test]
fn a_new_list_keeps_the_deals() {
    let old = Fixtures::shared();
    let foot = BlockPos(IVec3::new(0, 168, 33));
    let at = |content: &Content| {
        let post = Visit::post(content, "ore");
        Stall::at(foot, post, 60., content).unwrap()
    };
    let stall = at(old);
    let mut book = stall.untouched();
    let mut bags = Inventory::default();
    for cell in bags.hotbar.iter_mut().take(5) {
        *cell = ItemStack::fresh(stall.trader.coin, 100, old);
    }
    let gone = stall.sells[0];
    let all = Visit::all(TradeSide::Sells, gone.item);
    stall.strike(all, &mut book, &mut bags, old).unwrap();
    assert_eq!(book.done(TradeSide::Sells, gone.item), gone.lots);
    let text =
        serde_json::to_string(&SavedDealings::from((&book, old))).unwrap();
    let code = &old.items.def(gone.item).unwrap().code;
    assert!(text.contains(code.as_str()), "{text}");
    let path = Path::new(BlockRegistry::BUNDLED_CONTENT);
    let list = fs::read(path.join("base/traders/ore.json")).unwrap();
    let list: Value = serde_json::from_slice(&list).unwrap();
    let mut wares = list["sells"]["all"].as_array().unwrap().clone();
    wares.reverse();
    let sorted = json!(wares);
    wares
        .retain(|it| *code != format!("base:{}", it["item"].as_str().unwrap()));
    for (list, stays) in [(sorted, true), (json!(wares), false)] {
        let change = [("traders/ore", "sells.all", list)];
        let new = Fixtures::shipped_with(&change).unwrap();
        let known: SavedDealings = serde_json::from_str(&text).unwrap();
        let known = known.resolve(&new);
        let stall = at(&new);
        let book = stall.book(Some(&known));
        assert_eq!(*book, known);
        let item = new.items.id(code).unwrap();
        assert_eq!(book.done(TradeSide::Sells, item), gone.lots);
        let others = stall.sells.iter().filter(|it| it.item != item);
        assert!(others.clone().count() >= 6);
        for offer in others {
            assert_eq!(book.done(TradeSide::Sells, offer.item), 0);
        }
        // It comes up nearly every week.
        let offer = stall.offer(TradeSide::Sells, item);
        assert_eq!(offer.is_some(), stays);
        let bargain = Visit::one(TradeSide::Sells, item);
        let lots = stall.lots(bargain, &book, &bags, &new);
        assert_eq!(lots, Err(TradeStop::Out));
    }
}

/// Nothing of a list is forgotten for being light, however heavy the ware that goes first is.
#[test]
fn light_wares_keep_their_share() {
    let ware = |item: &str, weight: f64| json!({"item": item, "count": 1, "price": 1, "lots": [1, 1], "weight": weight});
    let all = json!([
        ware("tin-nugget", 1e25),
        ware("charcoal", 1.),
        ware("quartz-shard", 100.)
    ]);
    let change = [
        ("traders/ore", "sells.all", all),
        ("traders/ore", "sells.shown", json!(2)),
    ];
    let content = Fixtures::shipped_with(&change).unwrap();
    let post = Visit::post(&content, "ore");
    let light = content.items.id("base:charcoal").unwrap();
    let rare = (0..512).filter(|&x| {
        let foot = BlockPos(IVec3::new(x, 70, -x));
        let stall = Stall::at(foot, post, 0., &content).unwrap();
        stall.offer(TradeSide::Sells, light).is_some()
    });
    assert!(rare.count() < 30);
}

/// Several lists can come up in one week if a pack changes, so a purse can hold more than any
/// of them brings in. The book is good for another session in any case.
#[test]
fn a_full_purse_is_no_mistake() {
    let content = Fixtures::shared();
    let post = Visit::post(content, "ore");
    let stall = Stall::at(BlockPos(IVec3::ZERO), post, 0., content).unwrap();
    let mut book = stall.untouched();
    book.purse = u32::MAX;
    let saved = SavedDealings::from((&book, content));
    assert!(saved.is_valid());
    assert_eq!(saved.resolve(content), book);
}

/// Another week and another trader begin with a new book, at both ends of a session.
#[test]
fn a_book_belongs_to_one_trader_and_week() {
    let content = Fixtures::shared();
    let foot = BlockPos(IVec3::new(5, 80, 5));
    let post = Visit::post(content, "ore");
    let stall = Stall::at(foot, post, 500., content).unwrap();
    let known = Dealings {
        purse: 7,
        ..stall.untouched()
    };
    assert_eq!(*stall.book(Some(&known)), known);
    assert_eq!(*stall.book(None), stall.untouched());
    let trader = "base:farm".to_owned();
    let week = known.week - 1;
    for other in [
        Dealings {
            trader,
            ..known.clone()
        },
        Dealings { week, ..known },
    ] {
        assert_eq!(*stall.book(Some(&other)), stall.untouched());
    }
}

/// Lists that no file can have neither crash nor take anything for nothing.
#[test]
fn impossible_offers_change_nothing() {
    let content = Fixtures::shared();
    let trader = content.traders.iter().next().unwrap();
    let nugget = content.items.id("base:tin-nugget").unwrap();
    for (item, count, price) in
        [(nugget, 0, 1), (nugget, 1, 0), (ItemId(u16::MAX), 1, 1)]
    {
        let offer = Offer::builder().item(item).count(count).price(price);
        let offer = vec![offer.lots(3).build()];
        let stall = Visit::stall(trader, [offer.clone(), offer]);
        let mut bags = Inventory::default();
        bags.hotbar[0] = ItemStack::fresh(trader.coin, 10, content);
        bags.hotbar[1] = Some(ItemStack::builder().item(item).count(9).build());
        let mut book = stall.untouched();
        let before = (book.clone(), bags.clone());
        // Nobody buys the unknown piece from this player either.
        for side in [TradeSide::Sells, TradeSide::Buys] {
            let bargain = Visit::one(side, item);
            let result = stall.strike(bargain, &mut book, &mut bags, content);
            assert!(result.is_err(), "{side:?} {item:?} {count} {price}");
        }
        assert_eq!((book, bags), before);
    }
}

/// The cells of a basket count only as long as it is on the back, and only as many as it has.
#[test]
fn a_bag_needs_its_basket() {
    let content = Fixtures::shared();
    let coin = content.traders.iter().next().unwrap().coin;
    let basket = content.items.id("base:basket").unwrap();
    let mut bags = Inventory::default();
    bags.bag.fill(ItemStack::fresh(coin, 1, content));
    assert_eq!(bags.coins(coin, content), 0);
    bags.basket = ItemStack::fresh(basket, 1, content);
    let cells = bags.bag_layout(content).unwrap().slots;
    assert_eq!(bags.coins(coin, content), u32::from(cells));
}

/// Full bags lose nothing: whatever finds no room comes back in whole stacks.
#[test]
fn full_bags_return_the_rest() {
    let content = Fixtures::shared();
    let (mut visit, offer) =
        Visit::about(content, TradeSide::Sells, "base:charcoal");
    let stone = content.items.id("base:stone").unwrap();
    let full = ItemStack::fresh(stone, 64, content);
    visit.bags.hotbar.fill(full);
    visit.bags.backpack.fill(full);
    // The coins do not go away as a whole, so their cell stays taken.
    let coin = ItemStack::fresh(visit.stall.trader.coin, 100, content);
    visit.bags.hotbar[0] = coin;
    let bargain = Visit::one(TradeSide::Sells, offer.item);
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
    let ware = json!({
        "item": "tin-nugget", "count": 1, "price": 1, "lots": [1, 1], "weight": 1
    });
    let many = vec![ware; 65];
    for (at, value, expected) in [
        ("coin", json!("gold"), "unknown item"),
        ("coin", json!("raw-meat"), "neither spoils nor wears"),
        ("coin", json!("copper-axe"), "neither spoils nor wears"),
        ("coin", json!("basket"), "neither spoils nor wears"),
        ("posts", json!(["door"]), "the place of a trader"),
        ("posts", json!([]), "nobody ever meets"),
        ("purse", json!([9, 3]), "least and most"),
        ("skin", json!("entity/nobody"), "missing texture"),
        ("sells.shown", json!(10), "one row"),
        ("sells.shown", json!(0), "one row"),
        ("buys.all", json!([]), "at least as many"),
        ("buys.all", json!([many[0]]), "at least as many"),
        ("buys.all", json!(many), "64 at the most"),
        ("sells.all.0.item", json!("copper-coin"), "money itself"),
        ("sells.all.0.count", json!(0), "at most a stack"),
        ("sells.all.0.price", json!(0), "1 to 1000"),
        ("sells.all.0.lots", json!([3, 2]), "growing"),
        ("sells.all.0.weight", json!(0), "positive"),
        ("sells.all.0.quality", json!("forged"), "on sale that wears"),
        ("buys.all.13.quality", json!("forged"), "on sale that wears"),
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
