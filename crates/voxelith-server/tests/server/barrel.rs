//! Fill barrels by hand and by gutters, and let time do the rest.
use bevy::prelude::*;
use voxelith_core::{
    Barrel, BlockId, BlockPos, CellNote, Face, Facing, Feat, GameMode,
};
use voxelith_protocol::{BarrelChanged, Noise, Posture, Runnel};

use super::harness::Harness;

impl Harness {
    /// Stand beside an empty barrel.
    fn cooperage() -> (Self, BlockPos) {
        let mut h = Self::yard(1);
        let barrel = h.near(-2, 0, 0);
        // A real edit, because only that reaches the save.
        h.set(barrel, h.id("base:barrel").into());
        (h, barrel)
    }

    /// Look into a barrel.
    pub(crate) fn cask(&self, pos: BlockPos) -> Barrel {
        let known = self.layer(pos).barrel(pos.local());
        known.copied().unwrap_or_default()
    }

    /// Name what is in a barrel, with the counts.
    fn brew_in(&self, pos: BlockPos) -> [(String, u16); 2] {
        let Barrel { liquid, goods, .. } = self.cask(pos);
        [liquid, goods].map(|stack| {
            stack.map_or_else(Default::default, |stack| {
                let code =
                    &self.content.items.def(stack.item).expect("known").code;
                let code = code.trim_start_matches("base:");
                (code.trim_start_matches("liquid-").to_owned(), stack.count)
            })
        })
    }

    /// Put liquid and goods into a barrel without any hands.
    fn fill_cask(
        &mut self,
        pos: BlockPos,
        liquid: (&str, u16),
        goods: (&str, u16),
    ) {
        let some = |h: &Self, (code, count): (&str, u16)| {
            (count > 0).then(|| h.stack(&format!("base:{code}"), count))
        };
        let code = format!("liquid-{}", liquid.0);
        let barrel = Barrel::builder()
            .liquid(some(self, (&code, liquid.1)))
            .goods(some(self, goods))
            .build();
        self.put_cask(pos, barrel);
    }

    /// Replace everything in a barrel.
    pub(crate) fn put_cask(&mut self, pos: BlockPos, barrel: Barrel) {
        let layer = self.layer_mut(pos);
        layer.set_note(pos.local(), Some(CellNote::Barrel(barrel)));
        layer.dirty = true;
    }

    /// Crouch and click with an empty hand, which puts the lid on or takes it off.
    fn lid(&mut self, pos: BlockPos) {
        self.player(0).inventory.hotbar[0] = None;
        self.pose(0).posture = Posture::Sneaking;
        self.interact(0, pos, Self::MAIN);
        self.pump(2);
        self.pose(0).posture = Posture::Standing;
    }

    /// Name some liquid and goods the way [`Self::brew_in`] does.
    fn both(liquid: (&str, u16), goods: (&str, u16)) -> [(String, u16); 2] {
        [liquid, goods].map(|(code, count)| (code.to_owned(), count))
    }

    /// See what runs as a client.
    fn runnels(&mut self) -> Vec<Runnel> {
        let world = self.clients.first_mut().expect("a client").world_mut();
        let mut runnels = world.query::<&Runnel>();
        runnels.iter(world).cloned().collect()
    }
}

/// The hide of a deer becomes leather with nothing but clicks in between: soaked in lime,
/// scraped with a knife and tanned twice. Only the tannin is there from the start.
#[test]
fn a_hide_becomes_leather_by_hand() {
    let (mut h, barrel) = Harness::cooperage();
    assert_eq!(h.click_with(barrel, "base:lime", 64), 54);
    let buckets = h.item("base:bucket");
    h.in_hand(0, "base:bucket-water", 1);
    h.interact(0, barrel, Harness::MAIN);
    h.pump(2);
    let hand = h.player(0).inventory.hotbar[0].take();
    assert_eq!(hand.map(|it| (it.item, it.count)), Some((buckets, 1)));
    assert_eq!(h.heard(Noise::Pour), 1);
    // Ten portions of lime are enough for so little water, and eight stay behind.
    assert_eq!(
        h.brew_in(barrel),
        Harness::both(("lime-water", 10), ("lime", 8))
    );
    assert_eq!(h.grab(barrel), Some(h.stack("base:lime", 8)));
    assert_eq!(h.click_with(barrel, "base:raw-hide", 9), 4);
    // Without crouching an empty hand takes them out again.
    assert_eq!(h.grab(barrel), Some(h.stack("base:raw-hide", 5)));
    assert_eq!(h.click_with(barrel, "base:raw-hide", 5), 0);
    h.lid(barrel);
    assert!(h.cask(barrel).sealed.is_some());
    assert_eq!(h.heard(Noise::Lid), 1);
    // The clients see the same barrel.
    let seen = h.received::<BarrelChanged>(0).last().unwrap();
    assert_eq!((seen.pos, seen.barrel), (barrel, h.cask(barrel)));
    assert_eq!(h.grab(barrel), None);
    assert!(h.cask(barrel).sealed.is_some());
    h.pass(20.5);
    assert!(!h.deeds().feats.contains(&Feat::Seal));
    // Now it takes no care.
    assert_eq!(h.grab(barrel), None);
    assert!(h.deeds().feats.contains(&Feat::Seal));
    assert_eq!(
        h.brew_in(barrel),
        Harness::both(("", 0), ("soaked-hide", 5))
    );
    let soaked = h.grab(barrel);
    assert_eq!(soaked, Some(h.stack("base:soaked-hide", 5)));
    assert!(h.cask(barrel).is_empty());
    let beam = h.near(-2, 0, 1);
    h.set(beam, h.id("base:scraping-beam").into());
    h.player(0).inventory.hotbar[0] = soaked;
    let knife = h.stack("base:stone-knife", 1);
    h.player(0).inventory.offhand = Some(knife);
    h.drill(beam);
    h.pump(20 * 3 * 5 + 20);
    assert_eq!(h.owned(0, "base:soaked-hide"), 0);
    assert_eq!(h.owned(0, "base:scraped-hide"), 5);
    let worn = h.player(0).inventory.offhand.take().expect("the knife");
    assert_ne!(worn, knife);
    assert_eq!(h.heard(Noise::Scrape), 5);
    let bags = std::mem::take(&mut h.player(0).inventory);
    let made = h.item("base:scraped-hide");
    let mut scraped = bags.hotbar.iter().chain(&bags.backpack).flatten();
    let scraped = scraped.find(|it| it.item == made);
    let mut goods = *scraped.expect("what the knife has made");
    for (liquid, hours, made) in [
        ("weak-tannin", 72.5, "half-tanned-hide"),
        ("strong-tannin", 108.5, "leather"),
    ] {
        h.fill_cask(barrel, (liquid, 50), ("", 0));
        h.player(0).inventory.hotbar[0] = Some(goods);
        h.interact(0, barrel, Harness::MAIN);
        h.pump(2);
        assert_eq!(h.player(0).inventory.hotbar[0], None);
        h.lid(barrel);
        h.pass(hours);
        h.grab(barrel);
        assert_eq!(h.brew_in(barrel), Harness::both((liquid, 40), (made, 5)));
        goods = h.grab(barrel).expect(made);
    }
}

/// Whatever hours the world has gone on without the barrel count as soon as it is back.
#[test]
fn time_passes_below_the_lid() {
    for (hours, done) in [(19.5, false), (20.5, true), (5000., true)] {
        let (mut h, barrel) = Harness::cooperage();
        h.fill_cask(barrel, ("lime-water", 50), ("raw-hide", 25));
        h.lid(barrel);
        let start = h.hours();
        let before = h.cask(barrel);
        let mut h = h.restart().reopen_at(start + hours);
        assert_eq!(h.cask(barrel), before, "{hours}");
        h.player(0).mode = GameMode::Survival;
        h.grab(barrel);
        assert_eq!(h.cask(barrel).sealed.is_none(), done, "{hours}");
        if done {
            let hides = Harness::both(("", 0), ("soaked-hide", 25));
            assert_eq!(h.brew_in(barrel), hides);
        }
    }
}

/// A night that everybody sleeps through counts in full.
#[test]
fn a_night_counts_for_a_barrel() {
    let mut h = Harness::evening(1, Harness::START + 15.);
    let barrel = h.near(-2, 0, 0);
    h.set(barrel, h.id("base:barrel").into());
    // Milk that nobody closes in goes off in the same time.
    let open = h.near(-2, 0, 1);
    h.set(open, h.id("base:barrel").into());
    h.fill_cask(barrel, ("milk", 9), ("", 0));
    h.fill_cask(open, ("milk", 9), ("", 0));
    // Mead runs through a tap at the same time.
    let [upper, tap, lower] =
        [[-3, 1, 0], [-3, 1, 1], [-3, 0, 1]].map(|[x, y, z]| h.near(x, y, z));
    for pos in [upper, lower] {
        h.set(pos, h.id("base:barrel").into());
    }
    h.fill_cask(upper, ("mead", 50), ("", 0));
    h.set(tap, h.id("base:barrel-tap-open").into());
    h.lid(barrel);
    let start = h.hours();
    let bed = h.make_bed();
    h.lie_down(0, bed);
    h.sleep_in(0);
    let slept = h.hours() - start;
    assert!((8. ..12.).contains(&slept), "{slept}");
    assert_eq!(h.brew_in(lower)[0], ("mead".to_owned(), 50));
    // The clients hear only what has become of it after each tick.
    let news = h.received::<BarrelChanged>(0).iter();
    let news: Vec<_> = news.filter(|it| it.pos == lower).collect();
    assert!(
        (1..25).contains(&news.len()),
        "{} for 50 liters",
        news.len()
    );
    assert_eq!(news.last().map(|it| it.barrel), Some(h.cask(lower)));
    let left = h.cask(barrel).hours_left(h.hours(), &h.content).unwrap();
    assert!((left - (12. - slept)).abs() < 0.01, "{left} after {slept}");
    h.modes(GameMode::Creative);
    let hour = h.hours();
    h.jump_to(hour + 100.);
    h.modes(GameMode::Survival);
    h.pump(2);
    assert_eq!(h.brew_in(open), Harness::both(("sour-milk", 9), ("", 0)));
    let mut news = h.received::<BarrelChanged>(0).iter().rev();
    let news = news.find(|it| it.pos == open);
    assert_eq!(news.map(|it| it.barrel), Some(h.cask(open)));
    h.grab(barrel);
    assert_eq!(h.brew_in(barrel), Harness::both(("", 0), ("butter", 3)));
}

/// Milk runs through a barrel and goes off on its way, all in the same night. Whatever has
/// happened in a tick, the clients end up with what is left of it.
#[test]
fn clients_know_how_a_night_ends() {
    let mut h = Harness::evening(1, Harness::START + 15.);
    let row = [
        ([-3, 2, 0], "barrel"),
        ([-3, 2, 1], "barrel-tap-open"),
        ([-3, 1, 1], "barrel"),
        ([-3, 1, 2], "barrel-tap-open"),
        ([-3, 0, 2], "barrel"),
    ];
    let cells = row.map(|([x, y, z], block)| {
        let pos = h.near(x, y, z);
        h.set(pos, h.id(&format!("base:{block}")).into());
        pos
    });
    let [first, _, second, _, last] = cells;
    h.modes(GameMode::Creative);
    // Lying down takes a quarter of an hour.
    let hour = h.hours().ceil();
    h.jump_to(hour - 0.30);
    h.modes(GameMode::Survival);
    let bed = h.make_bed();
    h.lie_down(0, bed);
    let mut milk = h.stack("base:liquid-milk", 50);
    // It goes off at the next full hour, when some of it is on its way.
    let food = h.content.items.def(milk.item).and_then(|it| it.food);
    let food = food.expect("milk");
    let keeps = (food.fresh_hours + food.rot_hours) * 60.;
    #[expect(clippy::cast_sign_loss, reason = "food keeps for a while")]
    let keeps = keeps as u32;
    milk.spoil = Some(keeps - 1);
    h.put_cask(first, Barrel::builder().liquid(Some(milk)).build());
    h.sleep_in(0);
    h.pump(5);
    assert_eq!(h.brew_in(last)[0], ("sour-milk".to_owned(), 50));
    let news = h.received::<BarrelChanged>(0).to_vec();
    for pos in [first, second, last] {
        let known = news.iter().rfind(|it| it.pos == pos);
        assert_eq!(known.map(|it| it.barrel), Some(h.cask(pos)), "{pos:?}");
    }
}

/// Goods fall out of a broken barrel together with the barrel itself, done or not. The liquid
/// is gone.
#[test]
fn a_broken_barrel_keeps_its_goods() {
    for (hours, code) in [(1., "base:raw-hide"), (21., "base:soaked-hide")] {
        let (mut h, barrel) = Harness::cooperage();
        h.fill_cask(barrel, ("lime-water", 50), ("raw-hide", 25));
        h.lid(barrel);
        h.pass(hours);
        h.break_down(barrel);
        let mut spilled = h.spilled();
        spilled.sort_unstable();
        assert_eq!(spilled, [("base:barrel", 1), (code, 25)], "{hours}");
        h.set(barrel, h.id("base:barrel").into());
        assert!(h.cask(barrel).is_empty());
    }
}

/// Bowls and buckets take out what they hold, and creative players pay for nothing.
#[test]
fn vessels_take_their_share() {
    let (mut h, barrel) = Harness::cooperage();
    h.fill_cask(barrel, ("mead", 12), ("", 0));
    assert_eq!(h.click_with(barrel, "base:bucket", 2), 1);
    assert_eq!(h.owned(0, "base:bucket-mead"), 1);
    assert_eq!(h.click_with(barrel, "base:bucket", 2), 2);
    assert_eq!(h.click_with(barrel, "base:bowl", 1), 1);
    assert_eq!(h.brew_in(barrel)[0], ("mead".to_owned(), 1));
    h.player(0).mode = GameMode::Creative;
    let bucket = h.in_hand(0, "base:bucket-mead", 1);
    h.interact(0, barrel, Harness::MAIN);
    h.pump(2);
    assert_eq!(h.player(0).inventory.hotbar[0].take(), Some(bucket));
    assert_eq!(h.brew_in(barrel)[0], ("mead".to_owned(), 11));
    assert_eq!(h.owned(0, "base:bucket"), 0);
    // Sea water is not for barrels, and neither is what nobody can use.
    h.player(0).mode = GameMode::Survival;
    for code in ["base:cooking-pot-brine", "base:stone", "base:bucket-milk"] {
        assert_eq!(h.click_with(barrel, code, 1), 1, "{code}");
    }
    assert_eq!(h.brew_in(barrel)[0], ("mead".to_owned(), 11));
}

/// A tap belongs to the barrel that somebody has clicked, wherever they look.
#[test]
fn taps_face_their_barrel() {
    let (mut h, barrel) = Harness::cooperage();
    for side in Facing::ALL.map(Face::from) {
        let pos = BlockPos(barrel.0 + side.normal());
        for yaw in [0., 1.6, 3.1, 4.7] {
            h.in_hand(0, "base:barrel-tap", 1);
            h.pose(0).yaw = yaw;
            h.place_on(0, pos, side, Harness::MAIN);
            h.pump(2);
            let tap = h.content.blocks.def(h.layer(pos).get(pos.local()));
            let ahead = tap.and_then(|tap| tap.facing()).expect("a tap");
            assert_eq!(Face::from(ahead), side.opposite(), "{yaw}");
            h.set(pos, BlockId::AIR.into());
        }
    }
}

/// The rest of the water turns into limewater at once when enough of it has run out, exactly
/// as if somebody had taken it with a bucket.
#[test]
fn what_stays_behind_mixes() {
    let mut h = Harness::yard(1);
    let [upper, tap, lower] =
        [[-2, 1, 0], [-2, 1, 1], [-2, 0, 1]].map(|[x, y, z]| h.near(x, y, z));
    for pos in [upper, lower] {
        h.set(pos, h.id("base:barrel").into());
    }
    h.fill_cask(upper, ("water", 7), ("lime", 1));
    h.set(tap, h.id("base:barrel-tap-open").into());
    h.pump(70);
    assert_eq!(h.brew_in(upper), Harness::both(("lime-water", 5), ("", 0)));
    assert_eq!(h.brew_in(lower), Harness::both(("water", 2), ("", 0)));
}

/// A bucket takes water out of a lake and gives it to a field, and nothing takes sea water.
#[test]
fn buckets_dip_into_fresh_water() {
    let mut h = Harness::yard(1);
    let water = h.near(-2, -1, 0);
    h.set(water, h.id("base:water-fresh").into());
    h.in_hand(0, "base:bucket", 1);
    h.interact(0, water, Harness::MAIN);
    h.pump(2);
    let held = h.player(0).inventory.hotbar[0];
    assert_eq!(held, Some(h.stack("base:bucket-water", 1)));
    let field = h.near(2, -1, 0);
    h.set(field, h.id("base:farmland-medium").into());
    let dry = h.layer(field).farms[&field.local()].moisture;
    h.interact(0, field, Harness::MAIN);
    h.pump(2);
    let held = h.player(0).inventory.hotbar[0];
    assert_eq!(held, Some(h.stack("base:bucket", 1)));
    assert!(h.layer(field).farms[&field.local()].moisture > dry);
    h.set(water, h.id("base:water-salt").into());
    h.interact(0, water, Harness::MAIN);
    h.pump(2);
    assert_eq!(h.player(0).inventory.hotbar[0], held);
}

/// Water from a lake runs through gutters and a pipe into a barrel until it is full, and a tap
/// lets that barrel run into the next one.
#[test]
fn water_runs_into_barrels() {
    let mut h = Harness::yard(1);
    let code = |h: &Harness, code: &str| h.id(&format!("base:{code}"));
    let layout = [
        ([-4, 4, 0], "water-fresh"),
        ([-3, 4, 0], "gutter"),
        ([-2, 4, 0], "gutter"),
        ([-2, 3, 0], "clay-pipe"),
        ([-2, 2, 0], "barrel"),
        ([-2, 1, 0], "granite"),
        ([-2, 0, 1], "barrel"),
    ];
    for ([x, y, z], block) in layout {
        let id = code(&h, block);
        let pos = h.near(x, y, z);
        h.set(pos, id.into());
    }
    let [upper, lower] = [h.near(-2, 2, 0), h.near(-2, 0, 1)];
    let tap = h.near(-2, 2, 1);
    let north = code(&h, "barrel-tap");
    h.set(tap, north.into());
    h.pump(22);
    let first = h.cask(upper).liters();
    assert!((1..=3).contains(&first), "{first} liters in a second");
    let ways = h.runnels();
    assert_eq!(ways.len(), 1);
    let way = [[-3, 4, 0], [-2, 4, 0], [-2, 3, 0]];
    let way = way.map(|[x, y, z]| h.near(x, y, z)).to_vec();
    assert_eq!(ways[0].way, way);
    h.pump(20 * 26);
    assert_eq!(h.brew_in(upper)[0], ("water".to_owned(), 50));
    assert!(h.runnels().is_empty());
    assert!(h.deeds().feats.contains(&Feat::Flow));
    // Nothing gets past the tap before somebody opens it. It hangs too high for the barrel
    // below, so a pipe leads down.
    let pipe = h.near(-2, 1, 1);
    let id = code(&h, "clay-pipe");
    h.set(pipe, id.into());
    h.pump(30);
    assert!(h.cask(lower).is_empty());
    h.set(tap, code(&h, "barrel-tap-open").into());
    h.pump(20 * 5);
    let below = h.cask(lower).liters();
    assert!((8..=11).contains(&below), "{below}");
    // The lake keeps the upper one full at the same pace.
    assert!(h.cask(upper).liters() >= 49);
    // A lid on either of them, something in it, or another liquid stop it.
    for (closed, liters) in [(lower, 10), (upper, 50)] {
        let [before, last] = [lower, upper].map(|pos| h.cask(pos));
        h.fill_cask(lower, ("water", 10), ("", 0));
        h.fill_cask(upper, ("water", 50), ("", 0));
        let lid = h.cask(closed);
        h.put_cask(
            closed,
            Barrel {
                sealed: Some(0),
                ..lid
            },
        );
        h.pump(60);
        assert_eq!(h.cask(closed).liters(), liters);
        assert_eq!(h.cask(lower).liters(), 10);
        h.put_cask(lower, before);
        h.put_cask(upper, last);
    }
    // Ducts through which nothing runs look for water less often.
    h.fill_cask(lower, ("milk", 10), ("", 0));
    h.pump(60);
    assert_eq!(h.brew_in(lower)[0], ("milk".to_owned(), 10));
    h.fill_cask(lower, ("water", 10), ("raw-hide", 1));
    h.pump(60);
    assert_eq!(h.cask(lower).liters(), 10);
    h.fill_cask(lower, ("water", 10), ("", 0));
    h.pump(60);
    assert!(h.cask(lower).liters() > 10);
    h.set(pipe, BlockId::AIR.into());
    let left = h.cask(lower).liters();
    h.pump(30);
    assert_eq!(h.cask(lower).liters(), left);
}

/// Two ends share a gutter below a barrel that gets no more than a liter at a time. The end
/// that comes too late for it gets water out of the lake at the other end of the gutter.
#[test]
fn a_dry_source_leaves_the_others() {
    let mut h = Harness::yard(1);
    let row = [
        ([-4, 4, 0], "water-fresh"),
        ([-3, 4, 0], "gutter"),
        ([-3, 3, 0], "barrel"),
        ([-3, 3, 1], "barrel-tap-open"),
        ([-3, 2, 1], "gutter"),
        ([-3, 2, 2], "gutter"),
        ([-3, 1, 1], "barrel"),
        ([-3, 1, 2], "barrel"),
        ([-3, 2, 3], "gutter"),
        ([-3, 2, 4], "gutter"),
        ([-3, 2, 5], "gutter"),
        ([-3, 2, 6], "water-fresh"),
    ];
    for ([x, y, z], block) in row {
        let id = h.id(&format!("base:{block}"));
        let pos = h.near(x, y, z);
        h.set(pos, id.into());
    }
    h.pump(20 * 10);
    for z in [1, 2] {
        let pos = h.near(-3, 1, z);
        let got = h.cask(pos).liters();
        assert!((18..=21).contains(&got), "{got} liters at {z}");
    }
}

/// A barrel that gets its first liter in this round runs itself in the next one, whatever
/// becomes of others far away.
#[test]
fn far_barrels_change_nothing() {
    let run = |liters: u16| {
        let mut h = Harness::yard(1);
        let row = [
            ([-6, 3, 0], "barrel"),
            ([-6, 3, 1], "barrel-tap-open"),
            ([-6, 2, 1], "barrel"),
            ([-6, 2, 2], "barrel-tap-open"),
            ([-6, 1, 2], "gutter"),
            ([-5, 1, 2], "gutter"),
            ([-4, 1, 2], "gutter"),
            ([-3, 1, 2], "gutter"),
            ([-2, 1, 2], "gutter"),
            ([-1, 1, 2], "water-fresh"),
            ([-5, 0, 2], "barrel"),
            // These two have nothing to do with the others, and their end comes between.
            ([-6, 3, 4], "barrel"),
            ([-6, 3, 5], "barrel-tap-open"),
            ([-6, 2, 5], "barrel"),
        ];
        for ([x, y, z], block) in row {
            let id = h.id(&format!("base:{block}"));
            let pos = h.near(x, y, z);
            h.set(pos, id.into());
        }
        let [milk, other, end] = [[-6, 3, 0], [-6, 3, 4], [-5, 0, 2]]
            .map(|[x, y, z]| h.near(x, y, z));
        // Something has run already while all of that was built.
        for z in [1, 5] {
            let pos = h.near(-6, 2, z);
            h.put_cask(pos, Barrel::default());
        }
        h.put_cask(end, Barrel::default());
        h.fill_cask(milk, ("milk", 10), ("", 0));
        h.fill_cask(other, ("water", liters), ("", 0));
        h.pump(50);
        h.brew_in(end)
    };
    let alone = run(2);
    assert_eq!(alone[0].0, "water");
    assert_eq!(run(1), alone);
}

/// Print what it costs when 256 barrels in long rows run dry with every liter that they get.
#[test]
#[ignore = "a measurement for release builds"]
fn measure_barrels_in_a_row() {
    let mut h = Harness::yard(1);
    let mut rows = Vec::new();
    for x in -8..8 {
        for step in 0..17 {
            let (y, z) = (20 - step, step - 8);
            let barrel = h.near(x, y, z);
            h.set(barrel, h.id("base:barrel").into());
            rows.push(barrel);
            if step < 16 {
                let tap = h.near(x, y, z + 1);
                h.set(tap, h.id("base:barrel-tap-open").into());
            }
        }
        for (y, z, block) in [(21, -8, "gutter"), (21, -9, "water-fresh")] {
            let id = h.id(&format!("base:{block}"));
            let pos = h.near(x, y, z);
            h.set(pos, id.into());
        }
    }
    let last = rows[16];
    for liters in [2, 1] {
        for &barrel in &rows {
            h.fill_cask(barrel, ("water", liters), ("", 0));
        }
        let mut longest = std::time::Duration::ZERO;
        for _ in 0..100 {
            let start = std::time::Instant::now();
            h.pump(1);
            longest = longest.max(start.elapsed());
        }
        let ran = h.cask(last).liters() - liters;
        println!("{liters} liters: {ran} have run, {longest:?} at most");
    }
}

/// What leaves one barrel is what arrives in the other, even with the last liter.
#[test]
fn taps_lose_nothing() {
    let mut h = Harness::yard(1);
    let [upper, tap, lower] =
        [[-2, 1, 0], [-2, 1, 1], [-2, 0, 1]].map(|[x, y, z]| h.near(x, y, z));
    for pos in [upper, lower] {
        h.set(pos, h.id("base:barrel").into());
    }
    h.fill_cask(upper, ("fruit-wine", 7), ("", 0));
    h.set(tap, h.id("base:barrel-tap-open").into());
    for _ in 0..12 {
        h.pump(7);
        let sum = h.cask(upper).liters() + h.cask(lower).liters();
        assert_eq!(sum, 7);
    }
    assert!(h.cask(upper).is_empty());
    assert_eq!(h.brew_in(lower)[0], ("fruit-wine".to_owned(), 7));
}

/// A barrel comes back out of a save as it was.
#[test]
fn barrels_come_back_after_a_restart() {
    let (mut h, barrel) = Harness::cooperage();
    h.fill_cask(barrel, ("milk", 13), ("salt", 2));
    h.lid(barrel);
    let before = h.cask(barrel);
    let h = h.restart();
    assert_eq!(h.cask(barrel), before);
}
