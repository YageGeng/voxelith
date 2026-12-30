//! Buy and sell at a trader's place, and find out what is not allowed around it.
use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    Bargain, BlockId, BlockPos, Dealings, Feat, GameMode, HeldSlot::Hotbar,
    Stall, TradeSide,
};
use voxelith_protocol::{
    BedNotice, FellingTime, LandTaken, MiningTarget, StallView, TradeRequest,
    VillageHint,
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
    fn goods(&self, foot: BlockPos) -> Stall<'_> {
        let block = self.id("base:trader-camp");
        Stall::at(foot, block, self.hours(), &self.content).expect("a trader")
    }

    /// Ask for one line of the list of this week.
    fn bargain(
        &mut self,
        player: usize,
        foot: BlockPos,
        side: TradeSide,
        index: u8,
    ) {
        let week = self.goods(foot).week;
        let all = false;
        let bargain = Bargain { side, index, all };
        let request = TradeRequest {
            foot,
            week,
            bargain,
        };
        self.send(player, request);
    }

    /// Read the last news about the trader.
    fn counter(&self, client: usize) -> &StallView {
        self.received::<StallView>(client).last().expect("news")
    }

    /// Stand in the middle of the nearest village, as soon as all of it is loaded.
    fn village() -> (Self, IVec3) {
        let mut h = Self::yard(1);
        let village = {
            let mut all: Vec<_> = h.generator().villages(1600).collect();
            all.retain(|(code, _)| *code == "village");
            let from = h.spawn.floor().as_ivec3().xz();
            all.sort_by_key(|(_, at)| (*at - from).length_squared());
            all.first().expect("a village nearby").1
        };
        let y = h.generator().surface_height(village.x, village.y);
        let at = village.extend(y).xzy();
        h.face(0, at.as_dvec3() + DVec3::new(0.5, 4., 0.5), 0.);
        let column = BlockPos(at).column();
        h.pump_until(
            |h| {
                (-1..=1).all(|x| {
                    (-1..=1).all(|z| {
                        let near = (column + IVec2::new(x, z)) * 32 + 5;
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
        serde_json::from_value(stalls).expect("a list of deals")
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
    h.pump_until(|h| !h.received::<VillageHint>(0).is_empty(), 200);
    let village = h.generator().nearest_village(foot.0.xz());
    assert!(village.is_some());
    assert_eq!(
        h.received::<VillageHint>(0)[0],
        VillageHint { foot, village }
    );
    assert!(h.received::<VillageHint>(1).is_empty());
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
        h.bargain(usize::from(round % 2), foot, TradeSide::Sells, 0);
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
        assert_eq!(view.dealings.sold[0], offer.lots);
        let purse = h.goods(foot).untouched().purse;
        assert_eq!(view.dealings.purse, purse + paid);
    }
    assert!(h.deeds().feats.contains(&Feat::Trade));
    let known = h.counter(0).dealings.clone();
    let week = h.goods(foot).left;
    let mut h = h.restart();
    assert_eq!(h.stalls(), [(foot, known.clone())]);
    h.interact(0, foot, Hotbar(0));
    h.pump(3);
    assert_eq!(h.counter(0).dealings, known);
    // Whoever still looks at the old goods gets nothing of the new ones.
    let old = h.goods(foot).week;
    // Nobody eats in all that time.
    h.player(0).mode = GameMode::Creative;
    h.jump_to((h.hours() + week).ceil() + 1.);
    let new = h.goods(foot);
    assert_eq!(new.week, old + 1);
    let fresh = new.untouched();
    let before = h.owned(0, "base:copper-coin");
    let bargain = Bargain {
        side: TradeSide::Sells,
        index: 0,
        all: true,
    };
    let request = TradeRequest {
        foot,
        week: old,
        bargain,
    };
    h.send(0, request);
    h.pump(3);
    assert_eq!(h.owned(0, "base:copper-coin"), before);
    assert_eq!(h.counter(0).dealings, fresh);
    let h = h.restart();
    assert_eq!(h.stalls(), []);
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
    h.bargain(0, foot, TradeSide::Buys, 0);
    h.pump(3);
    // The goods have made room for the coins.
    assert_eq!(h.owned(0, &code), 0);
    assert_eq!(h.owned(0, "base:copper-coin"), offer.price);
    assert!(h.spilled().is_empty());
    // One piece too few is no sale.
    h.player(0).inventory.hotbar[4] = None;
    h.bargain(0, foot, TradeSide::Buys, 0);
    h.pump(3);
    assert_eq!(h.owned(0, "base:copper-coin"), 0);
    assert_eq!(h.counter(0).dealings.bought[0], 1);
    // Goods without any room lie on the ground, and nobody loses a coin for nothing.
    let sold = h.goods(foot).sells[0];
    let coins = h.stack("base:copper-coin", 100);
    h.player(0).inventory.hotbar[4] = Some(coins);
    h.bargain(0, foot, TradeSide::Sells, 0);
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
        h.bargain(0, at, TradeSide::Sells, 0);
    }
    h.bargain(0, foot, TradeSide::Sells, 200);
    h.pump(3);
    h.face(0, h.spawn - DVec3::X * 9., 0.);
    h.bargain(0, foot, TradeSide::Sells, 0);
    h.pump(3);
    h.face(0, h.spawn, 0.);
    assert_eq!(h.owned(0, "base:copper-coin"), 100);
    h.bargain(0, foot, TradeSide::Sells, 0);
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
    h.bargain(0, foot, TradeSide::Sells, 0);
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
    h.bargain(0, foot, TradeSide::Sells, 0);
    h.pump(3);
    assert!(h.owned(0, "base:copper-coin") < 100);
}

/// Work on free land stops where the land of others begins, although one click does more
/// than a single block.
#[test]
fn work_ends_at_the_land_of_others() {
    let (mut h, at) = Harness::village();
    let claimed = |h: &Harness, at| h.generator().is_claimed(at);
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
        let homes: Vec<_> = world.villages(2500).map(|(_, at)| at).collect();
        let around = homes.into_iter().flat_map(|at| {
            let column = at.div_euclid(IVec2::splat(32));
            (0..9).map(move |i| column + IVec2::new(i % 3 - 1, i / 3 - 1))
        });
        let mut roots = around.flat_map(|column| world.tree_roots(column));
        roots
            .find_map(|(root, _)| {
                let claimed = |pos| world.is_claimed(pos);
                let tree = world.tree_at(root).filter(|_| !claimed(root))?;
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
