//! Char firewood, heat metal and cast it by the numbers of the shipped pack.
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use glam::{IVec3, ivec3};
use voxelith_core::{
    BlockId, BlockPos, Cast, CastStop, Casting, CellNote, CharStage, Charring,
    Chunk, ChunkCells, ChunkPos, ChunkStorage, Coal, ColumnPos, Content, Cover,
    CoverFlaw, Face, FireContent, FireState, Firmness, Forge, ForgeAction,
    ForgeStop, Hot, Inventory, ItemStack, Load, LocalIndex, Melt, PourStop,
    Rooms, SavedStack, Smoulder,
};

use super::Shipped;

/// The shipped pack with short names for its things.
struct Smithy(Content);

impl Smithy {
    /// Load the pack once more.
    fn load() -> Self {
        Self(Shipped::content())
    }

    /// Resolve a block by its short code.
    fn block(&self, code: &str) -> BlockId {
        if code == "air" {
            return BlockId::AIR;
        }
        self.0.blocks.id(&format!("base:{code}")).expect(code)
    }

    /// Make a new stack.
    fn stack(&self, code: &str, count: u16) -> ItemStack {
        let item = self.0.items.id(&format!("base:{code}")).expect(code);
        ItemStack::fresh(item, count, &self.0).expect(code)
    }

    /// Make a crucible with so much copper of so many degrees at an hour.
    fn crucible(&self, units: u16, degrees: u16, hour: f64) -> ItemStack {
        let metal = self.stack("copper-ingot", 1).item;
        ItemStack {
            hot: Some(Hot::new(degrees, hour)),
            load: (units > 0)
                .then_some(Load::Melt(Melt { metal, units }.into())),
            ..self.stack("crucible", 1)
        }
    }

    /// Look up what a mould makes.
    fn casting(&self, shape: &str) -> &Casting {
        let mould = self.block(&format!("mould-{shape}"));
        self.0.castings.get(mould).expect(shape)
    }

    /// Look up what a kind of coal does.
    fn coal(&self, code: &str) -> Coal {
        let item = self.stack(code, 1).item;
        let def = self.0.items.def(item);
        def.and_then(|def| def.coal).expect(code)
    }

    /// Fill a forge with charcoal for so many hours.
    fn forge(&self, fuel_hours: f32) -> Forge {
        let embers = self.coal("charcoal").embers;
        let forge = Forge::builder().fuel_hours(fuel_hours);
        forge.embers(embers).build()
    }

    /// Resolve the fires.
    fn fires(&self) -> FireContent {
        self.0.fire.expect("shipped fires")
    }

    /// Ask for the rule of one click on a forge.
    fn click(
        &self,
        (forge, lit): (&Forge, bool),
        held: Option<&ItemStack>,
        tongs: bool,
    ) -> Option<Result<ForgeAction, ForgeStop>> {
        let view = forge.view(lit, forge.at, &self.0);
        self.fires().work_forge(view, held, tongs, &self.0)
    }
}

/// Every number of the design, for a full pile and for smaller ones.
#[test]
fn piles_yield_by_their_history() {
    let pile = |logs: u8, hours: f64, aired: f64| {
        Smoulder::builder()
            .logs(logs)
            .charred((hours * 36_000.).round().to_string().parse().unwrap())
            .aired((aired * 3600.).round().to_string().parse().unwrap())
            .open(false)
    };
    for (hours, aired, [plain, crowded, hollow]) in [
        // Closed in time and opened at the best moment.
        (18., 0., [6, 7, 5]),
        (18., 0.5, [6, 7, 5]),
        // At least four fifths within this time.
        (13.5, 0., [5, 6, 4]),
        (22.5, 0., [5, 6, 4]),
        (16.5, 0., [6, 7, 5]),
        (19.5, 0., [6, 7, 5]),
        // The first moment with any charcoal, and far too late.
        (12., 0., [4, 5, 4]),
        (48., 0., [4, 4, 4]),
        // Every hour in the open takes a tenth, but never the last four pieces.
        (18., 2.5, [5, 6, 4]),
        (18., 9., [4, 4, 4]),
    ] {
        let full = || pile(32, hours, aired);
        let case = format!("{hours} hours, {aired} in the open");
        assert_eq!(full().build().yields(), [plain, 0], "{case}");
        assert_eq!(full().piles(4).build().yields(), [crowded, 0], "{case}");
        let hollow_pile = full().piles(9).hollow(true).build();
        assert_eq!(hollow_pile.yields(), [hollow, 0], "{case}");
        // Nobody gains anything by splitting a pile up.
        for (logs, parts) in [(8, 4), (16, 2)] {
            let [part, _] = pile(logs, hours, aired).build().yields();
            assert!(part * parts <= plain, "{case} with {logs}");
        }
    }
    // Before that there is only wood, less and less of it.
    for (hours, aired, wood) in [
        (0., 0., 32),
        (0., 0.5, 32),
        (6., 0., 24),
        (11.99, 0., 16),
        (6., 5.5, 12),
        (0., 20., 0),
    ] {
        let raw = pile(32, hours, aired).build();
        assert_eq!(raw.yields(), [0, wood], "{hours} and {aired}");
    }
    for (hours, open, stage) in [
        (20., true, CharStage::Open),
        (11., false, CharStage::Raw),
        (12., false, CharStage::Ripe),
        (22.5, false, CharStage::Ripe),
        (23., false, CharStage::Late),
    ] {
        let look = pile(32, hours, 0.).build();
        let look = Smoulder { open, ..look };
        assert_eq!(look.stage(), stage, "{hours}");
    }
}

/// A closed kiln has something new to tell only ten times per hour, and so does an open one.
/// Whoever reads that never hears of more time than has passed.
#[test]
fn a_replica_changes_every_tenth_of_an_hour() {
    for open in [false, true] {
        let mut pile = Smoulder::builder().logs(32).at(7200).open(open).build();
        let (mut news, mut shown) = (0, pile.rounded());
        for minute in 1..=24 * 60 {
            let now = 7200 + minute * 60;
            pile.pass(now, if open { 60 } else { 0 }, |_| false);
            let next = pile.rounded();
            assert!(next.charred <= pile.charred && next.aired <= pile.aired);
            assert!((pile.hours() - next.hours()) < 0.1);
            // Charcoal is there from the same minute on.
            assert_eq!(
                pile.hours() < Smoulder::RIPE,
                next.hours() < Smoulder::RIPE
            );
            news += u32::from(std::mem::replace(&mut shown, next) != next);
        }
        assert!((24 * 10..24 * 14).contains(&news), "{open} {news}");
        assert_eq!((shown.at, shown.logs), (0, 32));
    }
}

/// Whatever the label says about the charcoal is what comes out in the same minute, in small
/// and large kilns, beside empty space and after some time in the open.
#[test]
fn a_replica_promises_what_comes_out() {
    for (logs, piles, hollow, aired) in
        [(32, 1, false, 0), (32, 9, false, 0), (8, 1, true, 0)]
            .into_iter()
            .chain((1..9).map(|i| (32, 9, false, i * 1700 + 13)))
    {
        let pile = Smoulder::builder().logs(logs).at(7200).open(false);
        let mut pile = pile.piles(piles).hollow(hollow).aired(aired).build();
        for minute in 1..=48 * 60 {
            pile.pass(7200 + minute * 60, 0, |_| false);
            let shown = pile.rounded();
            assert_eq!(shown.stage(), pile.stage(), "{logs} {aired} {minute}");
            assert_eq!(shown.yields(), pile.yields(), "{aired} {minute}");
        }
    }
}

/// One long absence adds up to the same as every minute of somebody who stays, whatever the
/// weather, and no clock can run back.
#[test]
fn absence_chars_like_presence() {
    let rain = |hour: u64| hour % 5 < 2;
    // The second world is so old that its seconds do not fit into 32 bits any more.
    for (age, open, wet) in [
        (1000, false, false),
        (1000, false, true),
        (1000, true, true),
        (1_200_000, false, false),
        (1_193_040, false, true),
    ] {
        let start = Smoulder::builder()
            .logs(32)
            .at(age * 3600 + 917)
            .open(open)
            .wet(wet)
            .build();
        for hours in [1, 7, 18, 90] {
            let end = start.at + hours * 3600 + 11;
            let mut away = start;
            away.pass(end, if open { end - start.at } else { 0 }, rain);
            for step in [60, 61, 3600, 4001] {
                let mut there = start;
                let mut at = start.at;
                while at < end {
                    let to = (at + step).min(end);
                    there.pass(to, if open { to - at } else { 0 }, rain);
                    at = to;
                }
                assert_eq!(there, away, "{hours} hours by {step}");
            }
            let before = away;
            away.pass(end - 500, 500, rain);
            assert_eq!(away, before);
        }
    }
    let mut dry = Smoulder::builder().logs(8).at(7200).wet(true).build();
    let mut soaked = dry;
    dry.pass(7200 + 36_000, 0, |_| false);
    soaked.pass(7200 + 36_000, 0, |_| true);
    assert_eq!((dry.hours(), soaked.hours()), (10., 7.));
    // The last second of all time is no reason to panic.
    dry.pass(u64::MAX, 0, |_| true);
    assert_eq!(dry.hours(), 48.);
}

/// A pile out of sight takes over what happened to the rest of its kiln meanwhile.
#[test]
fn a_hidden_half_follows_the_other() {
    let start = Smoulder::builder().logs(32).at(3600).open(false).build();
    let (mut seen, mut hidden) = (start, start);
    seen.pass(3600 * 6, 0, |_| false);
    seen.open = true;
    seen.pass(3600 * 9, 3600 * 3, |_| false);
    seen.open = false;
    seen.pass(3600 * 11, 0, |_| false);
    hidden.follow(&seen, |_| false);
    assert_eq!(hidden, seen);
    assert_eq!((hidden.hours(), hidden.aired), (7., 3 * 3600));
    // Nothing happens to the one that is ahead.
    let late = seen;
    seen.follow(&start, |_| false);
    assert_eq!(seen, late);
}

/// Some land with a kiln in it.
struct Yard {
    smithy: Smithy,
    layers: HashMap<ChunkPos, ChunkCells>,
}

impl Yard {
    /// Lie across the seam of four chunks.
    const AT: IVec3 = ivec3(31, 80, 31);

    /// Bury two full piles in earth.
    fn new(pile: &str) -> Self {
        let layers = (0..2).flat_map(|x| (0..2).map(move |z| (x, z)));
        let layers = layers
            .flat_map(|(x, z)| ChunkPos::column_layers(ColumnPos::new(x, z)))
            .map(|pos| (pos, ChunkStorage::Uniform(BlockId::AIR).into()));
        let mut yard = Self {
            smithy: Smithy::load(),
            layers: layers.collect(),
        };
        for x in -1..=2 {
            for y in -1..=1 {
                for z in -1..=1 {
                    yard.put(ivec3(x, y, z), "rammed-earth");
                }
            }
        }
        yard.put(IVec3::ZERO, pile);
        yard.put(IVec3::X, pile);
        yard
    }

    /// Put a block beside the first pile.
    fn put(&mut self, at: IVec3, code: &str) {
        let pos = BlockPos(Self::AT + at);
        let block = self.smithy.block(code);
        let layer = self.layers.get_mut(&pos.chunk()).expect("loaded");
        layer.set(pos.local(), block.into());
    }

    /// Look at everything around the kiln.
    fn cover(&self) -> Cover {
        let charring = self.smithy.fires().charring.expect("charcoal");
        let cell = |pos: BlockPos| {
            Some(self.layers.get(&pos.chunk())?.cell(pos.local()))
        };
        let pile =
            |pos| cell(pos).is_some_and(|cell| charring.is_pile(cell.block));
        let start = BlockPos(Self::AT);
        let piles = Charring::joined(start, Charring::MOST, pile);
        let mut rooms = Rooms::default();
        let blocks = &self.smithy.0.blocks;
        charring.cover(&piles, blocks, cell, |pos| {
            rooms.survey(pos, blocks, |at| self.layers.get(&at))
        })
    }
}

/// Earth and closed gaps keep the air out, while wood, holes and cold piles do not.
#[test]
fn kilns_want_a_whole_cover() {
    let side = |at: IVec3, face| (BlockPos(Yard::AT + at), face);
    for pile in ["firewood-pile-4", "firewood-pile-lit"] {
        let whole = Yard::new(pile).cover();
        assert_eq!(whole, Cover::default(), "{pile}");
        for (at, block, face, flaw) in [
            (IVec3::Y, "air", Face::Up, CoverFlaw::Air),
            (IVec3::Y, "planks", Face::Up, CoverFlaw::Unfit),
            (IVec3::NEG_Z, "log-oak", Face::North, CoverFlaw::Unfit),
            (IVec3::NEG_Z, "water-fresh", Face::North, CoverFlaw::Unfit),
        ] {
            let mut yard = Yard::new(pile);
            yard.put(at, block);
            let expected = Some((side(IVec3::ZERO, face), flaw));
            assert_eq!(yard.cover().flaw, expected, "{pile} and {block}");
        }
        // Any stone will do, and a closed gap only costs some charcoal beside it.
        let mut yard = Yard::new(pile);
        yard.put(IVec3::Y, "cobblestone");
        assert_eq!(yard.cover(), Cover::default());
        yard.put(IVec3::Y, "air");
        yard.put(IVec3::Y * 2, "bricks");
        for beside in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
            yard.put(IVec3::Y + beside, "bricks");
        }
        let cover = yard.cover();
        assert_eq!((cover.flaw, cover.unknown), (None, false));
        assert!(cover.hollow.contains(&BlockPos(Yard::AT)));
        assert_eq!(cover.hollow.len(), 1);
    }
    // A pile that somebody adds later has to burn as well.
    let mut yard = Yard::new("firewood-pile-lit");
    yard.put(IVec3::NEG_X, "firewood-pile-4");
    let cold = Some((side(IVec3::ZERO, Face::West), CoverFlaw::Unlit));
    assert_eq!(yard.cover().flaw, cold);
    // Whatever nobody can see is no reason to blame the kiln, unless it leaks elsewhere.
    let mut yard = Yard::new("firewood-pile-lit");
    yard.layers.retain(|pos, _| pos.0.x == 0);
    let cover = yard.cover();
    assert_eq!((cover.flaw, cover.unknown), (None, true));
    yard.put(IVec3::Y, "air");
    assert!(yard.cover().flaw.is_some());
}

/// The rain falls on the first firm block over a pile, however many piles lie between.
#[test]
fn the_roof_lies_on_top_of_the_piles() {
    let mut yard = Yard::new("firewood-pile-lit");
    let roof = |yard: &Yard| {
        let blocks = &yard.smithy.0.blocks;
        Charring::roof(BlockPos(Yard::AT), blocks, |pos| {
            Some(yard.layers.get(&pos.chunk())?.cell(pos.local()))
        })
    };
    let above = |y| Some(BlockPos(Yard::AT + IVec3::Y * y));
    assert_eq!(roof(&yard), above(1));
    yard.put(IVec3::Y, "air");
    assert_eq!(roof(&yard), None);
    yard.put(IVec3::Y * 5, "slab-cobblestone");
    assert_eq!(roof(&yard), above(5));
}

/// A flame reaches 32 piles and no more, the nearest first.
#[test]
fn a_flame_takes_the_nearest_piles() {
    let start = BlockPos(IVec3::ZERO);
    let row = |pos: BlockPos| pos.0.y == 0 && pos.0.z == 0 && pos.0.x >= 0;
    let found = Charring::joined(start, Charring::MOST, row);
    let expected = (0..32).map(|x| BlockPos(IVec3::X * x));
    assert_eq!(found, expected.collect::<Vec<_>>());
    assert_eq!(Charring::joined(start, 32, |_| false), [start]);
}

/// Metal gets hot by its weight, whether the time passes at once or in small steps.
#[test]
fn heat_follows_the_weight() {
    let smithy = Smithy::load();
    let burn = |work: ItemStack, hours: f64, steps: u32| {
        let mut forge = smithy.forge(8.);
        forge.put(work, true, 0.).unwrap();
        let mut state = FireState::Forge(forge);
        for _ in 0..steps {
            state.burn((hours / f64::from(steps)) as f32, &smithy.0);
        }
        let FireState::Forge(forge) = state else {
            unreachable!()
        };
        forge.heat
    };
    let copper = |units| ItemStack {
        hot: None,
        ..smithy.crucible(units, 20, 0.)
    };
    for (work, hours, expected) in [
        // A hundred units take an hour for a thousand degrees.
        (copper(100), 0.5, 520.),
        (copper(100), 1., 1020.),
        // The crucible takes as much heat as twenty units, whatever is in there.
        (copper(200), 1., 565.45),
        (copper(40), 0.25, 520.),
        (copper(5), 0.1, 500.),
        (copper(0), 0.1, 620.),
        (copper(100), 5., 1300.),
        // Ingots lie on top, where it is less hot. They get there within 24 minutes.
        (smithy.stack("copper-ingot", 4), 0.2, 385.),
        (smithy.stack("copper-ingot", 1), 0.4, 750.),
        (smithy.stack("copper-ingot", 1), 6., 750.),
    ] {
        for steps in [1, 7, 480] {
            let heat = burn(work, hours, steps);
            assert!((heat - expected).abs() < 0.2, "{work:?}: {heat}");
        }
    }
    // The fuel ends the heat, and then the clock cools it.
    let mut forge = FireState::Forge(smithy.forge(0.5));
    if let FireState::Forge(forge) = &mut forge {
        forge.put(copper(100), true, 10.).unwrap();
    }
    assert!(forge.burn(3., &smithy.0).went_out);
    let FireState::Forge(mut forge) = forge else {
        unreachable!()
    };
    assert_eq!((forge.heat.round(), forge.at), (520., 10.5));
    assert!((forge.degrees(false, 11.) - 220.).abs() < 1e-6);
    // Another fire goes on from there.
    forge.settle(false, 11.);
    let taken = forge.take().unwrap();
    assert_eq!(taken.degrees(11.), 220.);
    assert_eq!(forge.work, None);
}

/// Whatever finds no room in the coals stays with whoever has brought it.
#[test]
fn forges_refuse_what_has_no_room() {
    let smithy = Smithy::load();
    let ingot = smithy.stack("copper-ingot", 1);
    let melt = |code: &str| Melt {
        metal: smithy.stack(&format!("{code}-ingot"), 1).item,
        units: 5,
    };
    let mut forge = Forge::builder().build();
    let empty = forge;
    assert_eq!(forge.fill(melt("tin"), true, 0.), Err(ForgeStop::Taken));
    assert_eq!(forge, empty);
    forge.put(smithy.crucible(0, 20, 0.), true, 0.).unwrap();
    for metal in ["copper", "tin", "bismuth", "silver"] {
        forge.fill(melt(metal), true, 0.).unwrap();
    }
    let full = forge;
    assert_eq!(forge.fill(melt("gold"), true, 0.), Err(ForgeStop::Mixed));
    assert_eq!(forge.put(ingot, true, 0.), Err(ForgeStop::Taken));
    assert_eq!(forge, full);
}

/// Cold pieces cool the melt by their weight, however many handfuls they come in.
#[test]
fn nuggets_share_the_heat() {
    let smithy = Smithy::load();
    let metal = smithy.stack("copper-ingot", 1).item;
    let fill = |steps: &[u16], start: ItemStack| {
        let mut forge = Forge::builder().build();
        forge.put(start, true, 0.).unwrap();
        for &units in steps {
            forge.fill(Melt { metal, units }, true, 0.).unwrap();
        }
        (forge.work.unwrap().blend().unwrap().units(), forge.heat)
    };
    let (units, heat) = fill(&[100], smithy.crucible(100, 1020, 0.));
    assert_eq!(units, 200);
    assert!(
        (heat - (1020. * 120. + 2000.) / 220.).abs() < 1e-9,
        "{heat}"
    );
    for steps in [&[5; 40][..], &[100, 100], &[45, 5, 150]] {
        let (units, heat) = fill(steps, smithy.crucible(0, 1300, 0.));
        assert_eq!(units, 200);
        let mean = (1300. * 20. + 20. * 200.) / 220.;
        assert!((heat - mean).abs() < 1e-9, "{steps:?}: {heat}");
    }
}

/// Nobody saves coal by melting little at a time in a crucible that is still hot.
#[test]
fn small_batches_save_no_coal() {
    let smithy = Smithy::load();
    let content = &smithy.0;
    let metal = smithy.stack("copper-ingot", 1).item;
    let hours = |batch: u16| {
        let mut forge = smithy.forge(8.);
        forge.put(smithy.crucible(0, 20, 0.), true, 0.).unwrap();
        let mut state = FireState::Forge(forge);
        let (mut left, mut spent) = (300, 0);
        while left > 0 {
            let units = batch.min(left);
            left -= units;
            let FireState::Forge(forge) = &mut state else {
                unreachable!()
            };
            forge.fuel_hours = 8.;
            forge.fill(Melt { metal, units }, true, 0.).unwrap();
            // It has to stay liquid on its way to the mould.
            while !matches!(&state, FireState::Forge(it) if it.heat >= 1184.) {
                state.burn(0.001, content);
                spent += 1;
            }
            let FireState::Forge(forge) = &mut state else {
                unreachable!()
            };
            // The mould takes all of it, and the crucible comes back at once.
            forge.work.as_mut().unwrap().load = None;
        }
        f64::from(spent) / 1000.
    };
    let whole = hours(200);
    // A piece of charcoal burns for half an hour.
    assert!((3. ..=4.5).contains(&whole), "{whole} hours");
    for batch in [5, 10, 40, 100] {
        let small = hours(batch);
        assert!(small > whole - 0.2, "{batch}: {small} of {whole} hours");
    }
}

/// Both ends decide by the same steps, which never hide what the metal is up to.
#[test]
fn both_ends_see_the_same_heat() {
    let smithy = Smithy::load();
    let content = &smithy.0;
    let copper = content
        .metals
        .get(smithy.stack("copper-ingot", 1).item)
        .unwrap();
    let work = [
        smithy.stack("copper-ingot", 1),
        smithy.crucible(100, 20, 0.),
        smithy.crucible(0, 20, 0.),
    ];
    for work in work {
        for tenths in 200..13_000 {
            let heat = f64::from(tenths) / 10.;
            let forge = Forge::builder().work(Some(work)).heat(heat).build();
            let shown = f64::from(forge.shown(true, 0., content));
            assert!(shown <= heat && heat - shown < 5., "{heat}: {shown}");
            assert_eq!(shown > Hot::TOUCH, heat >= Hot::TOUCH + 1.);
            let mut taken = forge;
            let taken = taken.take().unwrap().degrees(0.);
            assert_eq!(taken > Hot::TOUCH, shown > Hot::TOUCH, "{heat}");
            if work.item == copper.ingot || work.blend().is_some() {
                let firm = [shown, heat, taken].map(|it| copper.firmness(it));
                assert_eq!(firm, [firm[0]; 3], "{heat}");
                let pours = f64::from(copper.melts + Forge::TO_POUR);
                assert_eq!(shown >= pours, heat >= pours, "{heat}");
            }
        }
    }
}

/// The rules of a click at the forge, with the reason for each refusal.
#[test]
fn a_forge_answers_every_hand() {
    let smithy = Smithy::load();
    let with = |code, count| smithy.stack(code, count);
    let filled = |work: Option<ItemStack>, fuel_hours, heat| {
        let forge = Forge::builder().fuel_hours(fuel_hours);
        forge.work(work).heat(heat).build()
    };
    let empty = filled(None, 1., 20.);
    let crucible = |units| {
        let hot = None;
        ItemStack {
            hot,
            ..smithy.crucible(units, 20, 0.)
        }
    };
    let light = |lit, held: &ItemStack| {
        smithy
            .click((&empty, lit), Some(held), false)
            .is_some_and(|it| matches!(it, Ok(ForgeAction::Light(_))))
    };
    assert!(light(false, &with("torch", 1)) && !light(true, &with("torch", 1)));
    let unlit = Forge::builder().build();
    let torch = with("torch", 1);
    assert_eq!(smithy.click((&unlit, false), Some(&torch), false), None);
    let two = |count| Some(with("copper-ingot", count));
    for (forge, held, expected) in [
        (
            empty,
            with("charcoal", 3),
            Ok(ForgeAction::AddFuel(smithy.coal("charcoal"))),
        ),
        (
            empty,
            with("coal", 3),
            Ok(ForgeAction::AddFuel(smithy.coal("coal"))),
        ),
        (
            filled(None, 7.6, 20.),
            with("charcoal", 3),
            Err(ForgeStop::Stoked),
        ),
        (empty, with("firewood", 8), Err(ForgeStop::Wood)),
        (empty, with("copper-ingot", 9), Ok(ForgeAction::Put(4))),
        (empty, crucible(0), Ok(ForgeAction::Put(1))),
        (empty, with("copper-billet", 1), Ok(ForgeAction::Put(1))),
        (
            filled(two(3), 1., 20.),
            with("copper-ingot", 9),
            Ok(ForgeAction::Put(1)),
        ),
        (
            filled(two(4), 1., 20.),
            with("copper-ingot", 9),
            Err(ForgeStop::Taken),
        ),
        (filled(two(1), 1., 20.), crucible(0), Err(ForgeStop::Taken)),
        (
            filled(Some(crucible(0)), 1., 20.),
            with("copper-nugget", 64),
            Ok(ForgeAction::Fill(40)),
        ),
        (
            filled(Some(crucible(195)), 1., 20.),
            with("copper-bits", 9),
            Ok(ForgeAction::Fill(1)),
        ),
        (
            filled(Some(crucible(195)), 1., 20.),
            with("copper-ingot", 1),
            Err(ForgeStop::Taken),
        ),
        // Two of them could share the same metal, so they take none.
        (
            filled(Some(with("crucible", 2)), 1., 20.),
            with("copper-nugget", 20),
            Err(ForgeStop::Taken),
        ),
    ] {
        let answer = smithy.click((&forge, true), Some(&held), false);
        assert_eq!(answer, Some(expected), "{held:?}");
    }
    assert_eq!(smithy.click((&empty, true), None, true), None);
    let stone = with("stone", 1);
    assert_eq!(smithy.click((&empty, true), Some(&stone), true), None);
    for (heat, tongs, expected) in [
        (60., false, Ok(ForgeAction::Take)),
        (61., false, Err(ForgeStop::Tongs)),
        (1300., true, Ok(ForgeAction::Take)),
    ] {
        let hot = filled(two(1), 1., heat);
        let answer = smithy.click((&hot, true), None, tongs);
        assert_eq!(answer, Some(expected), "{heat}");
    }
    let mut hands = Inventory::default();
    assert!(!hands.has_tongs(&smithy.0.items));
    hands.offhand = Some(with("wooden-tongs", 1));
    assert!(hands.has_tongs(&smithy.0.items));
    // Heat that has gone lets ingots stack again.
    let warm = |at| ItemStack {
        hot: Some(Hot::new(600, at)),
        ..with("copper-ingot", 1)
    };
    hands.hotbar[3] = Some(warm(1.));
    hands.backpack[7] = Some(warm(5.));
    assert!(hands.cool(3.) && !hands.cool(3.));
    assert_eq!(hands.hotbar[3], Some(with("copper-ingot", 1)));
    assert!(hands.backpack[7].unwrap().hot.is_some());
}

/// No unit gets lost or comes from nowhere, and only liquid metal flows.
#[test]
fn metal_moves_without_a_loss() {
    let smithy = Smithy::load();
    let content = &smithy.0;
    let pickaxe = smithy.casting("pickaxe");
    let units = |cast: &Cast| cast.melt.map_or(0, |it| it.units);
    let held =
        |crucible: &ItemStack| crucible.blend().map_or(0, |it| it.units());
    let mut cast = pickaxe.fresh();
    for (amount, degrees, expected) in [
        (0, 1300, Err(PourStop::Empty)),
        (200, 1083, Err(PourStop::Cold)),
        (35, 1084, Ok(35)),
        (200, 1200, Ok(65)),
        (200, 1200, Err(PourStop::Full)),
    ] {
        let mut crucible = smithy.crucible(amount, degrees, 2.);
        let before = units(&cast) + held(&crucible);
        let poured = pickaxe.pour(&mut cast, &mut crucible, 2., content);
        assert_eq!(poured, expected, "{amount} at {degrees}");
        assert_eq!(units(&cast) + held(&crucible), before);
        assert!(crucible.hot.is_some());
    }
    // The mixture has the mean heat of its parts, and hardens at half the melting point.
    assert!((cast.degrees(2.) - 1159.).abs() < 1.);
    let metal = content.metals.get(cast.melt.unwrap().metal).unwrap();
    for (degrees, firmness) in [
        (1084., Firmness::Liquid),
        (1083., Firmness::Soft),
        (542., Firmness::Soft),
        (541., Firmness::Hard),
    ] {
        assert_eq!(metal.firmness(degrees), firmness, "{degrees}");
    }
    assert_eq!(pickaxe.finished(&cast, 2., content), Err(CastStop::Hot));
    let head = smithy.stack("copper-pickaxe-head", 1);
    assert_eq!(pickaxe.finished(&cast, 4., content), Ok(head.item));
    assert_eq!(pickaxe.emptied(&cast).unwrap().uses, 4);
    // Whoever knocks it off gets the finished piece, or the metal of any other in bits.
    let mould = |uses| ItemStack {
        durability: Some(uses),
        ..smithy.stack("mould-pickaxe", 1)
    };
    let left = pickaxe.remains(&cast, 4., content);
    assert_eq!(left, [head, mould(4)]);
    let left = pickaxe.remains(&cast, 2., content);
    assert_eq!(left, [smithy.stack("copper-bits", 20), mould(4)]);
    let fresh = pickaxe.remains(&pickaxe.fresh(), 2., content);
    assert_eq!(fresh, [mould(5)]);
    let last = Cast { uses: 1, ..cast };
    assert_eq!(pickaxe.emptied(&last), None);
    assert_eq!(pickaxe.remains(&last, 4., content), [head]);
    // Only a crucible holds any metal, whatever a stack claims.
    let false_one = ItemStack {
        item: smithy.stack("bowl", 1).item,
        ..smithy.crucible(100, 1300, 2.)
    };
    let poured = pickaxe.takes(&pickaxe.fresh(), &false_one, 2., content);
    assert_eq!(poured, Err(PourStop::Empty));
    // An anvil takes five crucibles, even if the first ones have gone hard.
    let anvil = smithy.casting("anvil");
    let mut cast = anvil.fresh();
    for round in 0..5 {
        let hours = f64::from(round) * 3.;
        anvil.finished(&cast, hours, content).unwrap_err();
        let mut full = smithy.crucible(200, 1300, hours);
        let poured = anvil.pour(&mut cast, &mut full, hours, content);
        assert_eq!((poured, full.blend()), (Ok(200), None));
    }
    // Its bits do not fit into one stack.
    let bits = Cast {
        melt: cast.melt.map(|melt| Melt { units: 995, ..melt }),
        ..cast
    };
    let bits = anvil.remains(&bits, 30., content);
    let counts: Vec<_> = bits.iter().map(|it| it.count).collect();
    assert_eq!(counts, [64, 64, 64, 7]);
    let made = anvil.finished(&cast, 30., content);
    assert_eq!(made, Ok(smithy.stack("copper-anvil", 1).item));
    assert_eq!(anvil.emptied(&cast), None);
}

/// The hollow is what the clay leaves open from above, and nothing outside of the mould.
#[test]
fn hollows_follow_the_clay() {
    let smithy = Smithy::load();
    let castings = smithy.0.castings.all();
    assert_eq!(castings.len(), 12);
    for casting in castings {
        let hollow: &Arc<[_]> = &casting.hollow;
        assert!(hollow[0].is_empty(), "the metal would run out below");
        assert!(
            !hollow.last().unwrap().is_empty(),
            "nobody can pour into it"
        );
        for layer in hollow.iter() {
            assert!(!layer.has(0, 0) && layer.count() < 200);
        }
    }
}

/// Every state of the new blocks survives its file, and nothing impossible does.
#[test]
fn metalwork_survives_a_save() {
    let smithy = Smithy::load();
    let content = &smithy.0;
    let fires = smithy.fires();
    let mut chunk = Chunk::uniform(BlockId::AIR);
    let [pile, forge, full, worn, plain] = [0, 1, 2, 3, 4].map(LocalIndex);
    fires.replace(&mut chunk, pile, smithy.block("firewood-pile-2"));
    fires.replace(&mut chunk, pile, smithy.block("firewood-pile-lit"));
    assert!(matches!(chunk.fires[&pile], FireState::Pile(it) if it.logs == 16));
    let smoulder = Smoulder::builder()
        .logs(16)
        .at(99_999)
        .charred(12_345)
        .aired(77)
        .open(false)
        .hollow(true)
        .wet(true)
        .piles(5)
        .build();
    chunk.fires.insert(pile, FireState::Pile(smoulder));
    fires.replace(&mut chunk, forge, smithy.block("forge"));
    let coals = Forge::builder()
        .fuel_hours(2.5)
        .work(Some(ItemStack {
            hot: None,
            ..smithy.crucible(150, 20, 0.)
        }))
        .heat(777.25)
        .at(31.5)
        .build();
    chunk.fires.insert(forge, FireState::Forge(coals));
    let sword = smithy.casting("sword");
    let metal = sword.outputs[0].0;
    for at in [full, worn, plain] {
        chunk.set_edited(at, sword.mould);
    }
    let melt = Some(Melt { metal, units: 55 });
    let hot = Some(Hot::new(900, 31.));
    chunk
        .notes
        .insert(full, CellNote::Cast(Cast { uses: 5, melt, hot }));
    let used = Cast {
        uses: 2,
        ..sword.fresh()
    };
    chunk.notes.insert(worn, CellNote::Cast(used));
    let bytes = chunk.to_saved_bytes(content);
    let back = Chunk::from_saved_bytes(&bytes, content).unwrap();
    assert_eq!((&back.fires, &back.notes), (&chunk.fires, &chunk.notes));
    // A block that goes takes its state along, and pays out what was in it.
    let left = fires.replace(&mut chunk, pile, BlockId::AIR);
    assert_eq!(left, [smithy.stack("firewood", 15)]);
    let left = fires.replace(&mut chunk, forge, BlockId::AIR);
    assert_eq!(left.len(), 1);
    assert_eq!((left[0].degrees(31.5), left[0].load), {
        (777., coals.work.unwrap().load)
    });
    chunk.set_edited(full, BlockId::AIR);
    assert!(!chunk.cast(full).is_some());
    // Damaged states make the whole file corrupt instead of a strange world.
    for (state, block) in [
        (
            FireState::Pile(Smoulder {
                logs: 9,
                ..smoulder
            }),
            "firewood-pile-lit",
        ),
        (
            FireState::Pile(Smoulder {
                charred: u32::MAX,
                ..smoulder
            }),
            "firewood-pile-lit",
        ),
        (
            FireState::Forge(Forge {
                heat: f64::NAN,
                ..coals
            }),
            "forge",
        ),
        (
            FireState::Forge(Forge {
                at: f64::INFINITY,
                ..coals
            }),
            "forge",
        ),
        (
            FireState::Forge(Forge {
                fuel_hours: -1.,
                ..coals
            }),
            "forge",
        ),
        // A burning forge has fuel, and a pile is no forge.
        (
            FireState::Forge(Forge {
                fuel_hours: 0.,
                ..coals
            }),
            "forge-lit",
        ),
        (FireState::Pile(smoulder), "forge"),
    ] {
        let mut chunk = Chunk::uniform(BlockId::AIR);
        chunk.set_edited(pile, smithy.block(block));
        chunk.fires.insert(pile, state);
        let bytes = chunk.to_saved_bytes(content);
        let read = Chunk::from_saved_bytes(&bytes, content);
        assert!(read.is_err(), "{state:?} in {block}");
    }
    let mut chunk = Chunk::uniform(BlockId::AIR);
    chunk.set_edited(full, sword.mould);
    chunk
        .notes
        .insert(full, CellNote::Cast(Cast { uses: 0, melt, hot }));
    let bytes = chunk.to_saved_bytes(content);
    Chunk::from_saved_bytes(&bytes, content).unwrap_err();
}

/// Counts the warnings of one thread.
#[derive(Clone, Default)]
struct Warnings(Arc<AtomicUsize>);

impl tracing::Subscriber for Warnings {
    /// Listen to warnings alone.
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        *metadata.level() == tracing::Level::WARN
    }

    /// Nobody asks for spans here.
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    /// Spans hold nothing.
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

    /// Spans follow nothing.
    fn record_follows_from(
        &self,
        _: &tracing::span::Id,
        _: &tracing::span::Id,
    ) {
    }

    /// Take note of one warning.
    fn event(&self, _: &tracing::Event<'_>) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }

    /// Nothing depends on the present span.
    fn enter(&self, _: &tracing::span::Id) {}

    /// Nothing depends on the present span.
    fn exit(&self, _: &tracing::span::Id) {}
}

/// Metal that cannot be where a file puts it is gone, and everything else stays.
#[test]
fn impossible_metal_leaves_the_rest() {
    let smithy = Smithy::load();
    let content = &smithy.0;
    let saved = |stack| SavedStack::from((stack, content)).resolve(content);
    let full = smithy.crucible(200, 900, 3.);
    assert_eq!(saved(full), Some(full));
    let melt = |code, units| {
        let metal = smithy.stack(code, 1).item;
        Some(Load::Melt(Melt { metal, units }.into()))
    };
    let ingots = smithy.stack("copper-ingot", 4);
    for (stack, load) in [
        (ingots, melt("copper-ingot", 100)),
        (full, melt("copper-ingot", 201)),
        (full, melt("copper-ingot", 0)),
        (full, melt("stone", 100)),
        (ItemStack { count: 2, ..full }, full.load),
        (smithy.stack("copper-billet", 1), full.load),
    ] {
        let empty = ItemStack {
            load: None,
            ..stack
        };
        let warnings = Warnings::default();
        let read = tracing::subscriber::with_default(warnings.clone(), || {
            saved(ItemStack { load, ..stack })
        });
        assert_eq!(read, Some(empty));
        // Whoever reads the log learns of every loss, and only once.
        assert_eq!(warnings.0.load(Ordering::Relaxed), 1, "{load:?}");
    }
    // Two crucibles in the coals are one too many.
    let fires = smithy.fires();
    let mut chunk = Chunk::uniform(BlockId::AIR);
    fires.replace(&mut chunk, LocalIndex(3), smithy.block("forge"));
    let two = Forge::builder().work(Some(smithy.stack("crucible", 2)));
    let two = FireState::Forge(two.build());
    chunk.fires.insert(LocalIndex(3), two);
    let bytes = chunk.to_saved_bytes(content);
    let chunk = Chunk::from_saved_bytes(&bytes, content).unwrap();
    let FireState::Forge(forge) = &chunk.fires[&LocalIndex(3)] else {
        unreachable!()
    };
    assert_eq!(forge.work, Some(smithy.stack("crucible", 1)));
    // The metal in a mould is there without a temperature, but not more than fits.
    let sword = smithy.casting("sword");
    let metal = sword.outputs[0].0;
    let at = LocalIndex(7);
    let load = |cast| {
        let mut chunk = Chunk::uniform(BlockId::AIR);
        chunk.set_edited(at, sword.mould);
        chunk.notes.insert(at, CellNote::Cast(cast));
        let bytes = chunk.to_saved_bytes(content);
        Chunk::from_saved_bytes(&bytes, content).unwrap()
    };
    let cast = Cast {
        uses: 5,
        melt: Some(Melt { metal, units: 999 }),
        hot: None,
    };
    let kept = load(cast).cast(at).expect("a note");
    assert_eq!(kept.melt, Some(Melt { metal, units: 100 }));
    assert_eq!(kept.hot, Some(Hot::new(Hot::COLD, 0.)));
    let stone = smithy.stack("stone", 1).item;
    let melt = Some(Melt {
        metal: stone,
        units: 50,
    });
    assert!(load(Cast { melt, ..cast }).notes.is_empty());
}
