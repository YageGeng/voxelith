//! Soak, brew and cure things in a barrel, whose clock is that of the world.
use voxelith_core::{
    Barrel, BarrelAction, BarrelClick, BarrelStop, CellNote, Chunk, Content,
    ItemStack, LocalIndex,
};

use crate::Shipped;

/// The shipped pack with a barrel to work at.
struct Cooper(Content);

impl Cooper {
    const HOLDS: u16 = 50;

    /// Copy the pack.
    fn new() -> Self {
        Self(Shipped::content())
    }

    /// Get some of an item.
    fn stack(&self, code: &str, count: u16) -> ItemStack {
        let item = self.0.items.id(&format!("base:{code}")).expect(code);
        ItemStack::fresh(item, count, &self.0).expect(code)
    }

    /// Fill a barrel with so many liters and pieces, of which either can be none.
    fn barrel(&self, liquid: (&str, u16), goods: (&str, u16)) -> Barrel {
        let some = |(code, count): (&str, u16)| {
            (count > 0).then(|| self.stack(code, count))
        };
        let liquid = (format!("liquid-{}", liquid.0), liquid.1);
        Barrel::builder()
            .liquid(some((&liquid.0, liquid.1)))
            .goods(some(goods))
            .build()
    }

    /// Ask for the rule of one click at the hour ten.
    fn click(
        &self,
        barrel: &Barrel,
        held: Option<ItemStack>,
        careful: bool,
    ) -> Option<Result<BarrelAction, BarrelStop>> {
        let click = BarrelClick {
            held: held.as_ref(),
            careful,
            hours: 10.,
        };
        barrel.work(Self::HOLDS, click, &self.0)
    }

    /// Name what is in there, with the counts.
    fn contents(&self, barrel: &Barrel) -> [(String, u16); 2] {
        [barrel.liquid, barrel.goods].map(|stack| {
            stack.map_or_else(Default::default, |stack| {
                let def = self.0.items.def(stack.item);
                let code = &def.expect("known item").code;
                let code = code.trim_start_matches("base:");
                (code.trim_start_matches("liquid-").to_owned(), stack.count)
            })
        })
    }
}

/// Every step from the raw hide to leather takes its own time and its own liquid, by lime
/// and tannin as well as by borax alone.
#[test]
fn hides_become_leather() {
    let cooper = Cooper::new();
    let bark = ["lime-water", "weak-tannin", "strong-tannin"];
    let steps = [
        (bark[0], "raw-hide", 20., "soaked-hide"),
        (bark[1], "scraped-hide", 72., "half-tanned-hide"),
        (bark[2], "half-tanned-hide", 108., "leather"),
        ("borax-solution", "raw-hide", 20., "soaked-hide"),
        ("borax-solution", "scraped-hide", 288., "leather"),
    ];
    for (liquid, goods, hours, made) in steps {
        let mut barrel = cooper.barrel((liquid, 50), (goods, 25));
        let seal = cooper.click(&barrel, None, true);
        assert_eq!(seal, Some(Ok(BarrelAction::Seal)), "{goods}");
        barrel.seal(10.);
        let mut early = barrel;
        assert!(!early.open(10. + hours - 0.01, &cooper.0));
        let there = [(liquid.to_owned(), 50), (goods.to_owned(), 25)];
        assert_eq!(cooper.contents(&early), there);
        assert_eq!(early.sealed, None);
        assert_eq!(barrel.hours_left(10., &cooper.0), Some(hours));
        // However long nobody comes, it is the same.
        for late in [0., 1., 1e6] {
            let mut barrel = barrel;
            assert!(barrel.open(10. + hours + late, &cooper.0));
            let done = [Default::default(), (made.to_owned(), 25)];
            assert_eq!(cooper.contents(&barrel), done);
        }
    }
    // Neither of them jumps over a step.
    for (liquid, goods) in [
        ("lime-water", "scraped-hide"),
        ("strong-tannin", "scraped-hide"),
        ("weak-tannin", "raw-hide"),
        ("borax-solution", "soaked-hide"),
    ] {
        let barrel = cooper.barrel((liquid, 50), (goods, 1));
        let seal = cooper.click(&barrel, None, true);
        assert_eq!(seal, Some(Err(BarrelStop::Useless)), "{goods}");
    }
}

/// Powder mixes at once as soon as there is enough of it for all of the water. Wood and fruit
/// take their time, and all of the liquid turns.
#[test]
fn liquids_turn_as_a_whole() {
    let cooper = Cooper::new();
    for (goods, few, enough, made) in [
        ("lime", 9, 10, "lime-water"),
        ("borax", 4, 5, "borax-solution"),
        ("salt", 18, 20, "brine"),
    ] {
        let mut barrel = cooper.barrel(("water", 50), (goods, few));
        assert!(!barrel.stir(&cooper.0));
        let more = Some(Err(BarrelStop::Few(enough - few)));
        assert_eq!(cooper.click(&barrel, None, true), more, "{goods}");
        barrel.add(cooper.stack(goods, enough + 1 - few));
        assert!(barrel.stir(&cooper.0));
        let done = [(made.to_owned(), 50), (goods.to_owned(), 1)];
        assert_eq!(cooper.contents(&barrel), done);
        // What is left over does no more harm.
        assert!(!barrel.stir(&cooper.0));
    }
    // A last batch that is not full takes as much wood as any other.
    let mut barrel = cooper.barrel(("water", 11), ("log-oak", 1));
    let more = Some(Err(BarrelStop::Few(1)));
    assert_eq!(cooper.click(&barrel, None, true), more);
    barrel.add(cooper.stack("log-oak", 1));
    let weak = cooper.stack("liquid-weak-tannin", 11);
    let output = barrel.brew(&cooper.0).map(|brew| brew.output());
    assert_eq!(output, Ok((weak.item, 11)));
    barrel.seal(0.);
    assert!(barrel.open(24., &cooper.0));
    let weak = [("weak-tannin".to_owned(), 11), Default::default()];
    assert_eq!(cooper.contents(&barrel), weak);
    barrel.add(cooper.stack("log-acacia", 2));
    barrel.seal(24.);
    assert!(barrel.open(48., &cooper.0));
    let strong = [("strong-tannin".to_owned(), 11), Default::default()];
    assert_eq!(cooper.contents(&barrel), strong);
}

/// Goods take only the liquid that they need, and refuse to come out uneven.
#[test]
fn goods_leave_the_rest_of_the_liquid() {
    let cooper = Cooper::new();
    for (liquid, goods, hours, left) in [
        (
            ("brine", 20),
            ("raw-meat", 30),
            72.,
            [("brine", 5), ("salted-meat", 30)],
        ),
        (
            ("brine", 20),
            ("carrot", 4),
            120.,
            [("brine", 18), ("pickles", 4)],
        ),
        (("milk", 13), ("salt", 2), 72., [("milk", 3), ("cheese", 4)]),
        (("milk", 13), ("", 0), 12., [("milk", 1), ("butter", 4)]),
        (
            ("water", 9),
            ("dry-grass", 32),
            168.,
            [("water", 1), ("silage", 12)],
        ),
        (("water", 9), ("honey", 5), 336., [("mead", 9), ("", 0)]),
        (
            ("water", 9),
            ("blueberry", 9),
            240.,
            [("fruit-wine", 9), ("", 0)],
        ),
    ] {
        let mut barrel = cooper.barrel(liquid, goods);
        barrel.seal(0.);
        assert!(barrel.open(hours, &cooper.0), "{goods:?}");
        let left = left.map(|(code, count)| (code.to_owned(), count));
        assert_eq!(cooper.contents(&barrel), left);
    }
    for (liquid, goods, stop) in [
        (("brine", 20), ("raw-meat", 3), BarrelStop::Uneven(2)),
        (("brine", 2), ("raw-meat", 6), BarrelStop::Thin(1)),
        (("milk", 2), ("", 0), BarrelStop::Thin(1)),
        (("milk", 4), ("salt", 1), BarrelStop::Thin(1)),
        (("sour-milk", 50), ("", 0), BarrelStop::Useless),
        (("water", 50), ("", 0), BarrelStop::Useless),
        (("", 0), ("raw-meat", 6), BarrelStop::Dry),
    ] {
        let barrel = cooper.barrel(liquid, goods);
        let seal = cooper.click(&barrel, None, true);
        assert_eq!(seal, Some(Err(stop)), "{goods:?}");
    }
}

/// A click pours, draws, puts in and takes out, and names whatever is in the way.
#[test]
fn clicks_find_their_meaning() {
    use BarrelAction::{Draw, Open, Pour, Put, Seal, Take};
    use BarrelStop::{
        Brimful, Enough, Mixed, Sealed, Shallow, Taken, Useless, Waiting,
    };
    let cooper = Cooper::new();
    let held = |code: &str, count| Some(cooper.stack(code, count));
    let click = |barrel: &Barrel, held| cooper.click(barrel, held, false);
    let empty = Barrel::default();
    let water = cooper.barrel(("water", 45), ("", 0));
    let lime = cooper.barrel(("lime-water", 5), ("raw-hide", 1));
    let milk = cooper.barrel(("milk", 9), ("", 0));
    let full = |code: &str| {
        let item = cooper.stack(code, 1).item;
        cooper.0.liquids.full(item).expect(code)
    };
    for (barrel, hand, expected) in [
        (
            empty,
            held("bucket-water", 1),
            Some(Ok(Pour(full("bucket-water")))),
        ),
        (water, held("bucket-water", 1), Some(Err(Brimful))),
        (water, held("bucket-milk", 1), Some(Err(Mixed))),
        (water, held("cooking-pot-water", 1), Some(Err(Brimful))),
        (
            water,
            held("bucket", 4),
            Some(Ok(Draw(full("bucket-water")))),
        ),
        (
            water,
            held("cooking-pot", 1),
            Some(Ok(Draw(full("cooking-pot-water")))),
        ),
        // Nobody drinks lime, and an empty vessel means nothing to an empty barrel.
        (lime, held("bowl", 1), Some(Err(Useless))),
        (empty, held("bowl", 1), None),
        (milk, held("bucket", 1), Some(Err(Shallow))),
        (milk, held("bowl", 3), Some(Ok(Draw(full("milk-bowl"))))),
        (lime, held("raw-hide", 9), Some(Ok(Put(1)))),
        (lime, held("soaked-hide", 9), None),
        (lime, held("scraped-hide", 9), Some(Err(Taken))),
        (empty, held("raw-hide", 64), Some(Ok(Put(25)))),
        (empty, held("lime", 64), Some(Ok(Put(10)))),
        (water, held("raw-hide", 1), Some(Err(Useless))),
        (water, held("stone", 1), None),
        (lime, None, Some(Ok(Take))),
        (water, None, None),
        (empty, None, None),
    ] {
        assert_eq!(click(&barrel, hand), expected, "{hand:?}");
    }
    let soaking = cooper.barrel(("lime-water", 4), ("raw-hide", 2));
    assert_eq!(click(&soaking, held("raw-hide", 1)), Some(Err(Enough)));
    assert_eq!(cooper.click(&soaking, None, true), Some(Ok(Seal)));
    assert_eq!(cooper.click(&empty, None, true), None);
    let mut closed = soaking;
    closed.seal(0.);
    for hand in ["raw-hide", "bucket", "bucket-water"] {
        assert_eq!(click(&closed, held(hand, 1)), Some(Err(Sealed)));
    }
    assert_eq!(click(&closed, held("stone", 1)), None);
    assert_eq!(click(&closed, None), Some(Err(Waiting)));
    assert_eq!(cooper.click(&closed, None, true), Some(Ok(Open)));
    // The hour ten is late enough for this one.
    let mut done = cooper.barrel(("milk", 9), ("", 0));
    done.seal(0.);
    assert_eq!(click(&done, None), Some(Err(Waiting)));
    done.sealed = None;
    done.seal(-1.);
    let later = BarrelClick {
        held: None,
        careful: false,
        hours: 12.,
    };
    assert_eq!(done.work(Cooper::HOLDS, later, &cooper.0), Some(Ok(Open)));
}

/// Milk gets as old in a barrel as it was in the bowls, and older food makes no fresh cheese.
/// Nothing ages below a lid.
#[test]
fn age_goes_along_with_the_liquid() {
    let cooper = Cooper::new();
    let content = &cooper.0;
    let mut bowl = cooper.stack("milk-bowl", 1);
    bowl.spoil = Some(600);
    let vessel = content.liquids.full(bowl.item).unwrap();
    let mut barrel = Barrel::default();
    let poured = vessel.poured(&bowl, content).unwrap();
    assert_eq!((poured.count, poured.spoil), (1, Some(600)));
    assert_eq!(barrel.fill(poured, 50), 1);
    let fresh = cooper.stack("milk-bowl", 1);
    for _ in 0..4 {
        barrel.fill(vessel.poured(&fresh, content).unwrap(), 50);
    }
    let milk = barrel.liquid.unwrap();
    assert_eq!((milk.count, milk.spoil), (5, Some(120)));
    let drawn = vessel.filled(&milk, content).unwrap();
    assert_eq!((drawn.item, drawn.spoil), (bowl.item, Some(120)));
    barrel.add(cooper.stack("salt", 1));
    barrel.seal(0.);
    assert_eq!(barrel.exposed().count(), 0);
    barrel.open(72., content);
    let cheese = barrel.goods.unwrap();
    // 120 of 2160 fresh minutes are the same share of the longer time of the cheese.
    assert_eq!(cheese.spoil, Some(1296 * 60 / 18));
    let mut milk = cooper.barrel(("milk", 5), ("", 0));
    for stack in milk.exposed() {
        stack.age(60 * 60, content);
    }
    let sour = [("sour-milk".to_owned(), 5), Default::default()];
    assert_eq!(cooper.contents(&milk), sour);
}

/// A save keeps liquid, goods and lid exactly, and refuses what no barrel can hold.
#[test]
fn barrels_survive_a_save() {
    let cooper = Cooper::new();
    let content = &cooper.0;
    let block = content.blocks.id("base:barrel").unwrap();
    let index = LocalIndex(7);
    let saved = |barrel| {
        let mut chunk = Chunk::uniform(block);
        chunk.set_note(index, Some(CellNote::Barrel(barrel)));
        Chunk::from_saved_bytes(&chunk.to_saved_bytes(content), content)
    };
    let mut barrel = cooper.barrel(("lime-water", 50), ("raw-hide", 25));
    barrel.seal(1234.5);
    for barrel in [barrel, cooper.barrel(("milk", 3), ("", 0))] {
        assert_eq!(saved(barrel).unwrap().barrel(index), Some(&barrel));
    }
    // A stone is no liquid any more, and an empty barrel needs no note.
    let stone = Barrel::builder().liquid(Some(cooper.stack("stone", 3)));
    let stone = stone.build();
    assert_eq!(saved(stone).unwrap().barrel(index), None);
    let mut never = barrel;
    never.sealed = Some(u64::MAX);
    let flood = cooper.barrel(("water", 51), ("", 0));
    for broken in [never, flood] {
        saved(broken).unwrap_err();
    }
}
