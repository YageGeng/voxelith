//! Buy and sell at a trader's place, and find out what is not allowed around it.
use std::num::NonZeroU16;

use bevy::{math::DVec3, prelude::*};
use serde_json::json;
use voxelith_core::{
    Bargain, BlockId, BlockPos, ColumnPos, Dealings, Feat, GameMode,
    HeldSlot::Hotbar, ItemId, Lead, SavedDealings, Signpost, Stall, TradeSide,
    Visit, WorldBorder,
};
use voxelith_protocol::{
    BedNotice, FellingTime, LandTaken, MiningTarget, StallView, TradeRequest,
    WayHint,
};

use super::harness::Harness;

impl Harness {
    /// Put a trader up within reach of everybody. Travellers come to such a place.
    fn market(players: usize) -> (Self, BlockPos) {
        let mut h = Self::yard(players);
        let foot = BlockPos(h.spawn.floor().as_ivec3() + 2 * IVec3::X);
        h.put_up(foot, "base:trader-camp");
        h.put_up(BlockPos(foot.0 + IVec3::Y), "base:trader-camp-upper");
        (h, foot)
    }

    /// Work out what the trader has at this hour, as the client does.
    fn goods(&self, foot: BlockPos) -> Stall {
        let block = self.id("base:trader-camp");
        Stall::at(foot, block, self.hours(), &self.content).expect("a trader")
    }

    /// Ask for one lot of the first ware of this week.
    fn bargain(&mut self, player: usize, foot: BlockPos, side: TradeSide) {
        let stall = self.goods(foot);
        let item = stall.offers(side).first().expect("a ware").item;
        self.wish(player, foot, side, item);
    }

    /// Ask for one lot of any item.
    fn wish(
        &mut self,
        player: usize,
        foot: BlockPos,
        side: TradeSide,
        item: ItemId,
    ) {
        let visit = self.goods(foot).visit();
        let most = NonZeroU16::MIN;
        let bargain = Bargain { side, item, most };
        self.send(player, TradeRequest { visit, bargain });
    }

    /// Look the way up that the trader of this week tells.
    fn way(&self, foot: BlockPos) -> WayHint {
        let post = Signpost::from(&self.goods(foot));
        let (land, from) = (self.generator(), foot.0.xz());
        let place = match post.lead {
            Lead::Village => land.nearest_village(from),
            Lead::Cellar => land.old_cellar(from, post.round),
        };
        WayHint { post, place }
    }

    /// Read the last news about the trader.
    fn counter(&self, client: usize) -> &StallView {
        self.received::<StallView>(client).last().expect("news")
    }

    /// Stand in the middle of the nearest village, as soon as all of it is loaded.
    pub(crate) fn village() -> (Self, IVec3) {
        let mut h = Self::yard(1);
        let from = h.spawn.floor().as_ivec3().xz();
        let village = h.generator().nearest_village(from);
        let village = village.expect("a village nearby");
        let y = h.generator().surface_height(village.x, village.y);
        let at = village.extend(y).xzy();
        h.face(0, at.as_dvec3() + DVec3::new(0.5, 4., 0.5), 0.);
        let column = BlockPos(at).column();
        h.pump_until(
            |h| {
                (-1..=1).all(|x| {
                    (-1..=1).all(|z| {
                        let near = (column + IVec2::new(x, z)).origin() + 5;
                        h.is_loaded(BlockPos(near.extend(at.y).xzy()))
                    })
                })
            },
            400,
        );
        (h, at)
    }

    /// Read what the world file knows about traders.
    fn stalls(&self) -> Vec<(BlockPos, Dealings)> {
        let world = self.save.metadata();
        let stalls = world.get("stalls").expect("stalls").clone();
        let stalls: Vec<(BlockPos, SavedDealings)> =
            serde_json::from_value(stalls).expect("a list of deals");
        let stalls = stalls.into_iter();
        stalls
            .map(|(foot, it)| (foot, it.resolve(&self.content)))
            .collect()
    }
}

/// A click on either half shows the goods to whoever clicks, and tells the way to a village.
#[test]
fn a_click_opens_the_goods() {
    let (mut h, foot) = Harness::market(2);
    let expected = h.goods(foot).untouched();
    for (clicks, at) in [(1, foot), (2, BlockPos(foot.0 + IVec3::Y))] {
        h.interact(0, at, Hotbar(0));
        h.pump(3);
        assert_eq!(h.received::<StallView>(0).len(), clicks);
        let view = h.counter(0);
        assert!(view.opens);
        assert_eq!((view.foot, &view.dealings), (foot, &expected));
    }
    // The way to a village comes as soon as somebody has found it, and the game goes on.
    h.pump_until(|h| !h.received::<WayHint>(0).is_empty(), 200);
    assert_eq!(h.received::<WayHint>(0)[0], h.way(foot));
    assert!(h.received::<WayHint>(1).is_empty());
    assert!(h.received::<StallView>(1).is_empty());
    // Nobody can click from far away.
    let away = h.spawn + DVec3::X * 12.;
    h.face(1, away, 0.);
    h.interact(1, foot, Hotbar(0));
    h.pump(3);
    assert!(h.received::<StallView>(1).is_empty());
}

/// Coins and goods change hands on the server, everybody hears of it, and the last piece goes
/// to only one of two players. It stays gone after a restart, and is back in another week.
#[test]
fn goods_run_out_for_everybody() {
    let (mut h, foot) = Harness::market(2);
    let offer = h.goods(foot).sells[0];
    for player in 0..2 {
        let coins = h.stack("base:copper-coin", 100);
        h.player(player).inventory.hotbar[1] = Some(coins);
    }
    let code = h.content.items.def(offer.item).unwrap().code.clone();
    // Alternate, so that the last request comes from the second player in the same tick.
    for round in 0..=offer.lots {
        h.bargain(usize::from(round % 2), foot, TradeSide::Sells);
    }
    h.pump(3);
    let heard = [0, 1].map(|client| h.received::<StallView>(client).len());
    let pieces = [0, 1].map(|player| h.owned(player, &code));
    let sold = u32::from(offer.lots * offer.count);
    assert_eq!(pieces.iter().map(|it| u32::from(*it)).sum::<u32>(), sold);
    let coins = [0, 1].map(|player| h.owned(player, "base:copper-coin"));
    let paid = 200 - coins.iter().map(|it| u32::from(*it)).sum::<u32>();
    assert_eq!(paid, u32::from(offer.lots * offer.price));
    // The last request was in vain, which is no news for anybody else.
    let deals = usize::from(offer.lots);
    assert_eq!(heard.iter().sum::<usize>(), 2 * deals + 1, "{heard:?}");
    for client in 0..2 {
        let view = h.counter(client);
        assert!(!view.opens);
        let sold = view.dealings.done(TradeSide::Sells, offer.item);
        assert_eq!(sold, offer.lots);
        let purse = h.goods(foot).untouched().purse;
        assert_eq!(view.dealings.purse, purse + paid);
    }
    assert!(h.deeds().feats.contains(&Feat::Trade));
    let known = h.counter(0).dealings.clone();
    let week = h.goods(foot).left(h.hours());
    let mut h = h.restart();
    assert_eq!(h.stalls(), [(foot, known.clone())]);
    h.interact(0, foot, Hotbar(0));
    h.pump(3);
    assert_eq!(h.counter(0).dealings, known);
    // Whoever still looks at the old goods gets nothing of the new ones.
    let old = h.goods(foot);
    // Nobody eats in all that time.
    h.player(0).mode = GameMode::Creative;
    h.jump_to((h.hours() + week).ceil() + 1.);
    let new = h.goods(foot);
    assert_eq!(new.week, old.week + 1);
    let fresh = new.untouched();
    let before = h.owned(0, "base:copper-coin");
    // Neither somebody else nor another week can take the place of what is on the screen,
    // even if this one has the very same ware.
    let bargain = Bargain {
        side: TradeSide::Sells,
        item: new.sells[0].item,
        most: NonZeroU16::MAX,
    };
    let mut other = new.visit();
    other.trader = "base:nobody".to_owned();
    let mut last = new.visit();
    last.week = old.week;
    for visit in [other, last] {
        h.send(0, TradeRequest { visit, bargain });
    }
    h.pump(3);
    assert_eq!(h.owned(0, "base:copper-coin"), before);
    assert_eq!(h.counter(0).dealings, fresh);
    let h = h.restart();
    assert_eq!(h.stalls(), []);
}

/// Two traders beside each other both tell the way, to everybody who has asked in the
/// meantime, and know it by heart afterwards.
#[test]
fn nobody_waits_twice_for_the_way() {
    let (mut h, foot) = Harness::market(2);
    let second = BlockPos(foot.0 + IVec3::Z);
    h.put_up(second, "base:trader-camp");
    h.put_up(BlockPos(second.0 + IVec3::Y), "base:trader-camp-upper");
    let heard = |h: &Harness, client, foot| {
        let all = h.received::<WayHint>(client).iter();
        all.filter(|it| it.post.foot == foot).count()
    };
    for (player, at) in [(0, foot), (0, second), (1, foot), (0, foot)] {
        h.interact(player, at, Hotbar(0));
    }
    let all = |h: &Harness| {
        [(0, foot), (0, second), (1, foot)].map(|(c, at)| heard(h, c, at))
    };
    h.pump_until(|h| all(h).iter().all(|it| *it > 0), 400);
    assert_eq!(all(&h), [1; 3]);
    assert_eq!(heard(&h, 1, second), 0);
    for (player, at) in [(0, foot), (1, second)] {
        h.interact(player, at, Hotbar(0));
    }
    h.pump(3);
    assert_eq!((heard(&h, 0, foot), heard(&h, 1, second)), (2, 1));
    for hint in h.received::<WayHint>(1) {
        assert_eq!(*hint, h.way(hint.post.foot));
    }
}

/// Somebody who looks for old things tells the way to a cellar, which is another one in the
/// next week. Everybody else knows the nearest village.
#[test]
fn every_week_has_another_cellar() {
    let (mut h, foot) = Harness::market(1);
    // Nobody eats in all that time.
    h.player(0).mode = GameMode::Creative;
    let mut told = Vec::new();
    for _ in 0..h.content.traders.iter().count() {
        let known = h.received::<WayHint>(0).len();
        h.interact(0, foot, Hotbar(0));
        h.pump_until(|h| h.received::<WayHint>(0).len() > known, 400);
        let hint = *h.received::<WayHint>(0).last().unwrap();
        assert_eq!(hint, h.way(foot));
        assert!(hint.place.is_some(), "{hint:?}");
        told.push(hint.post.lead);
        let left = h.goods(foot).left(h.hours());
        h.jump_to((h.hours() + left).ceil() + 1.);
    }
    let cellars = told.iter().filter(|it| **it == Lead::Cellar);
    assert_eq!(cellars.count(), 1);
    let from = foot.0.xz();
    let week = |week| h.generator().old_cellar(from, week).unwrap();
    assert_ne!(week(0), week(1));
    assert_eq!(week(0), week(-4));
}

/// A damaged list of trades keeps nobody out of a world, and nothing impossible of it gets
/// into the memory or back into the file.
#[test]
fn impossible_trades_are_forgotten() {
    let (h, foot) = Harness::market(1);
    let hours = h.hours();
    let week = h.goods(foot).week;
    let trader = h.goods(foot).trader.code.clone();
    let offer = h.goods(foot).sells[0];
    let code = h.content.items.def(offer.item).unwrap().code.clone();
    let entry = |foot: BlockPos, week: i64, lots: u32, purse: u32| {
        let sold = json!({ &code: lots, "base:gone": 1 });
        json!([foot, {
            "trader": trader, "week": week, "sold": sold, "bought": {}, "purse": purse
        }])
    };
    let here = |x| BlockPos(foot.0 + IVec3::X * x);
    let at =
        |foot, lots, purse| entry(foot, Stall::week(foot, hours), lots, purse);
    let edge = BlockPos(foot.0.with_x(WorldBorder::DEFAULT_RADIUS + 9));
    let high = BlockPos(foot.0.with_y(i32::MAX));
    let list = json!([
        entry(foot, week, 1, 33),
        entry(foot, week, 2, 44),
        entry(here(3), week - 5, 1, 1),
        at(here(4), 65, 1),
        at(edge, 1, 1),
        at(high, 1, 1),
    ]);
    drop(h.server);
    h.save.wait_for_writer();
    h.save.set_metadata("/stalls", list);
    let stalls = Harness::enter(h.save, 1).restart().stalls();
    let [(at, known)] = &stalls[..] else {
        panic!("one trader, not {stalls:?}");
    };
    assert_eq!(*at, foot);
    assert_eq!(
        (known.done(TradeSide::Sells, offer.item), known.purse),
        (1, 33)
    );
    assert_eq!(known.sold.len(), 1);
}

/// A sale brings coins, and whatever has no room falls to the feet.
#[test]
fn a_sale_fills_the_purse() {
    let (mut h, foot) = Harness::market(1);
    let offer = h.goods(foot).buys[0];
    let code = h.content.items.def(offer.item).unwrap().code.clone();
    let goods = h.stack(&code, offer.count);
    let full = h.stack("base:stone", 64);
    let bags = &mut h.player(0).inventory;
    bags.hotbar.fill(Some(full));
    bags.backpack.fill(Some(full));
    bags.hotbar[4] = Some(goods);
    h.bargain(0, foot, TradeSide::Buys);
    h.pump(3);
    // The goods have made room for the coins.
    assert_eq!(h.owned(0, &code), 0);
    assert_eq!(h.owned(0, "base:copper-coin"), offer.price);
    assert!(h.spilled().is_empty());
    // One piece too few is no sale.
    h.player(0).inventory.hotbar[4] = None;
    h.bargain(0, foot, TradeSide::Buys);
    h.pump(3);
    assert_eq!(h.owned(0, "base:copper-coin"), 0);
    assert_eq!(h.counter(0).dealings.done(TradeSide::Buys, offer.item), 1);
    // Goods without any room lie on the ground, and nobody loses a coin for nothing.
    let sold = h.goods(foot).sells[0];
    let coins = h.stack("base:copper-coin", 100);
    h.player(0).inventory.hotbar[4] = Some(coins);
    h.bargain(0, foot, TradeSide::Sells);
    h.pump(3);
    assert_eq!(h.owned(0, "base:copper-coin"), 100 - sold.price);
    let sold_code = h.content.items.def(sold.item).unwrap().code.clone();
    assert_eq!(h.spilled(), [(sold_code.as_str(), sold.count)]);
}

/// Requests about places without a trader, or from the dead and the distant, change nothing.
#[test]
fn impossible_bargains_change_nothing() {
    let (mut h, foot) = Harness::market(1);
    let coins = h.stack("base:copper-coin", 100);
    h.player(0).inventory.hotbar[1] = Some(coins);
    let upper = BlockPos(foot.0 + IVec3::Y);
    let nobody = BlockPos(foot.0 - IVec3::Y);
    let nowhere = [i32::MAX, i32::MIN].map(|y| BlockPos(foot.0.with_y(y)));
    let away = BlockPos(foot.0 + 4000);
    for at in [upper, nobody, away].into_iter().chain(nowhere) {
        let visit = h.goods(foot).visit();
        let item = h.goods(foot).sells[0].item;
        let most = NonZeroU16::MIN;
        let side = TradeSide::Sells;
        let bargain = Bargain { side, item, most };
        let visit = Visit { foot: at, ..visit };
        h.send(0, TradeRequest { visit, bargain });
    }
    let coin = h.goods(foot).trader.coin;
    h.wish(0, foot, TradeSide::Sells, coin);
    h.wish(0, foot, TradeSide::Sells, ItemId(u16::MAX));
    h.pump(3);
    h.face(0, h.spawn - DVec3::X * 9., 0.);
    h.bargain(0, foot, TradeSide::Sells);
    h.pump(3);
    h.face(0, h.spawn, 0.);
    assert_eq!(h.owned(0, "base:copper-coin"), 100);
    h.bargain(0, foot, TradeSide::Sells);
    h.pump(3);
    assert!(h.owned(0, "base:copper-coin") < 100);
    // A trader does not go away, whatever somebody hits him with.
    h.in_hand(0, "base:tin-bronze-pickaxe", 1);
    h.send(0, MiningTarget::from(Some(foot)));
    h.pump(200);
    assert_ne!(h.block(foot), BlockId::AIR);
}

/// Nobody can change anything around the houses of a village, but everybody may go in and
/// sleep there. A little farther away the land is free.
#[test]
fn a_village_keeps_its_land() {
    let (mut h, at) = Harness::village();
    // Every kind of block of this village that somebody could want.
    let reach = 26;
    let mut found = std::collections::HashMap::new();
    for x in -reach..=reach {
        for z in -reach..=reach {
            for y in -6..=8 {
                let pos = BlockPos(at + IVec3::new(x, y, z));
                if h.is_loaded(pos) {
                    let block = h.cell(pos).occupant();
                    let def = h.content.blocks.def(block).unwrap();
                    let code = def.family().trim_start_matches("base:");
                    let code = code.to_owned();
                    found.entry(code).or_insert(pos);
                }
            }
        }
    }
    let door = found["door"];
    let above = |pos: BlockPos| pos.0.as_dvec3() + DVec3::new(0.5, 1.2, 0.5);
    h.in_hand(0, "base:copper-axe", 1);
    for (tried, code) in ["crate", "thatch", "stall-counter"].iter().enumerate()
    {
        let pos = found[*code];
        h.face(0, above(pos), 0.);
        h.send(0, MiningTarget::from(Some(pos)));
        h.pump(60);
        assert!(h.code(pos).starts_with(code));
        assert_eq!(h.received::<LandTaken>(0).len(), tried + 1, "{code}");
        // The cracks on the screen go away.
        let time = h.received::<FellingTime>(0).last().unwrap();
        assert_eq!((time.pos, time.seconds), (pos, 0.));
    }
    h.send(0, MiningTarget::from(None));
    // Nothing can be put down either.
    let roof = BlockPos(found["thatch"].0 + 6 * IVec3::Y);
    h.stamp(roof, BlockId::AIR);
    h.face(0, above(roof), 0.);
    h.in_hand(0, "base:cobblestone", 5);
    h.place(0, BlockPos(roof.0 - IVec3::Y), Hotbar(0));
    h.pump(3);
    assert_eq!(h.owned(0, "base:cobblestone"), 5);
    // The door opens for everybody.
    h.face(0, above(door), 0.);
    h.player(0).inventory.hotbar[0] = None;
    h.interact(0, door, Hotbar(0));
    h.pump(3);
    assert!(h.code(door).starts_with("door-open"));
    if let Some(&bed) = found.get("hay-bed") {
        h.face(0, above(bed), 0.);
        h.interact(0, bed, Hotbar(0));
        h.pump(3);
        assert!(!h.received::<BedNotice>(0).is_empty());
    }
    // Trade is what the village is there for.
    let trader = found["trader-ore"];
    h.face(0, above(trader), 0.);
    h.interact(0, trader, Hotbar(0));
    h.pump(3);
    assert_eq!(h.counter(0).foot, trader);
    let taken = h.received::<LandTaken>(0).len();
    assert_eq!(taken, 4);
}

/// A wall ends every trade. Whoever reaches only the head of a trader trades as well.
#[test]
fn nobody_trades_through_a_wall() {
    let (mut h, foot) = Harness::market(1);
    let coins = h.stack("base:copper-coin", 100);
    h.player(0).inventory.hotbar[1] = Some(coins);
    let wall: Vec<_> = (-1..=1)
        .flat_map(|z| (0..=2).map(move |y| IVec3::new(-1, y, z)))
        .map(|step| BlockPos(foot.0 + step))
        .collect();
    for &at in &wall {
        h.put_up(at, "base:granite");
    }
    h.interact(0, foot, Hotbar(0));
    h.bargain(0, foot, TradeSide::Sells);
    h.pump(3);
    assert!(h.received::<StallView>(0).is_empty());
    assert_eq!(h.owned(0, "base:copper-coin"), 100);
    for &at in &wall {
        h.put_up(at, "core:air");
    }
    // The eye is a little higher than the head of the trader.
    let head = BlockPos(foot.0 + IVec3::Y);
    let reaches = |h: &mut Harness, at| h.pose(0).can_reach(at);
    let mut away = 0.;
    while reaches(&mut h, foot) {
        away += 0.01;
        h.face(0, h.spawn - DVec3::X * away, 0.);
    }
    assert!(reaches(&mut h, head));
    h.interact(0, head, Hotbar(0));
    h.pump(3);
    assert!(h.received::<StallView>(0)[0].opens);
    h.bargain(0, foot, TradeSide::Sells);
    h.pump(3);
    assert!(h.owned(0, "base:copper-coin") < 100);
}

/// Work on free land stops where the land of others begins, although one click does more
/// than a single block.
#[test]
fn work_ends_at_the_land_of_others() {
    let (mut h, at) = Harness::village();
    let claimed = |h: &Harness, at: BlockPos| {
        h.generator().estate(at.column()).contains(at)
    };
    // High above the roofs, where nothing else is in the way.
    let mut free = BlockPos(at + 24 * IVec3::Y);
    while claimed(&h, free) {
        free.0.x += 1;
    }
    let theirs = BlockPos(free.0 - IVec3::X);
    assert!(claimed(&h, theirs));
    h.face(0, free.0.as_dvec3() + DVec3::new(1.5, 1., 0.5), 0.);
    for pos in [theirs, free] {
        h.put_up(BlockPos(pos.0 - IVec3::Y), "base:granite");
        h.put_up(pos, "base:farmland-low");
    }
    h.in_hand(0, "base:cooking-pot-water", 1);
    h.interact(0, free, Hotbar(0));
    h.pump(3);
    let wet = [theirs, free].map(|pos| h.farm(pos).moisture > 0.9);
    assert_eq!(wet, [false, true]);
    for pos in [theirs, free] {
        h.put_up(pos, "base:firewood-pile-4");
    }
    let warned = |h: &Harness| h.received::<LandTaken>(0).len();
    let before = warned(&h);
    h.in_hand(0, "base:torch", 1);
    h.interact(0, free, Hotbar(0));
    h.pump(3);
    assert_eq!(h.code(free), "firewood-pile-4");
    assert_eq!(warned(&h), before + 1);
    // To rub a drill in vain does not wear it down.
    let drill = h.in_hand(0, "base:bow-drill", 1);
    h.drill(free);
    h.pump(120);
    assert_eq!(h.code(free), "firewood-pile-4");
    assert_eq!(warned(&h), before + 2);
    let held = h.player(0).inventory.hotbar[0].unwrap();
    assert_eq!(held.durability, drill.durability);
    let before = before + 1;
    // A gate for water is no door.
    h.put_up(theirs, "base:sluice-gate");
    h.interact(0, theirs, Hotbar(0));
    h.pump(3);
    assert!(h.code(theirs).starts_with("sluice-gate"));
    assert!(!h.code(theirs).contains("open"));
    assert_eq!(warned(&h), before + 2);
    // Nobody lights anything there with a drill either, and hears why.
    h.put_up(theirs, "base:firewood-pile-4");
    h.in_hand(0, "base:bow-drill", 1);
    h.drill(theirs);
    h.pump(3);
    assert_eq!(warned(&h), before + 3);
}

/// A tree beside a house stays as a whole as soon as a branch reaches over the land of the
/// people there, although nobody owns its trunk.
#[test]
fn trees_at_the_edge_stay() {
    let mut h = Harness::yard(1);
    let (tree, notch) = {
        let world = h.generator();
        // Look for the land of people in villages and camps, the nearest columns first.
        let mut columns: Vec<_> = (-80..=80)
            .flat_map(|x| (-80..=80).map(move |z| IVec2::new(x, z)))
            .collect();
        columns.sort_unstable_by_key(|it| (it.length_squared(), it.to_array()));
        let homes = columns.into_iter().filter(|&column| {
            let estate = world.estate(ColumnPos(column));
            // Every house with its land is much wider than this.
            let mut cells = (0..64).map(|i| IVec2::new(i % 8, i / 8) * 4);
            cells.any(|at| {
                let at = column * 32 + at;
                estate.contains(BlockPos(at.extend(300).xzy()))
            })
        });
        let around = homes.flat_map(|column| {
            (0..9).map(move |i| column + IVec2::new(i % 3 - 1, i / 3 - 1))
        });
        let mut roots =
            around.flat_map(|column| world.tree_roots(ColumnPos(column)));
        roots
            .find_map(|(root, _)| {
                let claimed =
                    |pos: BlockPos| world.estate(pos.column()).contains(pos);
                let known = |column| Some(world.native(column));
                let tree = world.tree_at(root, known);
                let tree = tree.filter(|_| !claimed(root))?;
                let across = tree.cells.iter().any(|it| claimed(it.0));
                across.then_some((tree, root))
            })
            .expect("a tree at the edge")
    };
    let feet = notch.0.as_dvec3() + DVec3::new(-1., 0., 0.5);
    h.face(0, feet, 0.);
    h.pump_until(|h| tree.cells.iter().all(|it| h.is_loaded(it.0)), 400);
    h.in_hand(0, "base:copper-axe", 1);
    for mode in [GameMode::Survival, GameMode::Creative] {
        h.player(0).mode = mode;
        let before = h.received::<LandTaken>(0).len();
        h.face(0, feet, 0.);
        h.send(0, MiningTarget::from(Some(notch)));
        h.pump(400);
        assert_ne!(h.block(notch), BlockId::AIR, "{mode:?}");
        assert!(h.received::<LandTaken>(0).len() > before, "{mode:?}");
        h.send(0, MiningTarget::from(None));
        h.pump(3);
    }
    let gone = tree.cells.iter().filter(|it| h.block(it.0) != it.1);
    assert_eq!(gone.count(), 0);
}
