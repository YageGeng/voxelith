//! The furnace for steel and coke, what crushes stones for its walls, and what water does to
//! steel, without a server.
use std::collections::HashMap;

use glam::IVec3;
use voxelith_core::{
    AnvilStop, BlockId, BlockPos, ChestSlots, Chunk, ClickButton,
    ContainerMenu, Content, Deeds, FireContent, FireState, Forge, ForgeStop,
    GameMode, Hot, Inventory, InventoryAction, ItemStack, Lighter, LocalIndex,
    MasonryFlaw, Quality, QuenchStop, Retort, RetortAction, RetortDef,
    RetortSpot, RetortStop, RetortView, SavedInventory, SavedStack, SlotRef,
    Temper, Wall,
};

use super::Shipped;

/// The shipped pack with short ways to everything about steel.
struct Mill(Content);

impl Mill {
    /// Copy the pack.
    fn load() -> Self {
        Self(Shipped::content())
    }

    /// Make a new stack.
    fn stack(&self, code: &str, count: u16) -> ItemStack {
        let item = self.0.items.id(&format!("base:{code}")).expect(code);
        ItemStack::fresh(item, count, &self.0).expect(code)
    }

    /// Look up a block.
    fn block(&self, code: &str) -> BlockId {
        self.0.blocks.id(&format!("base:{code}")).expect(code)
    }

    /// Resolve the fires and the furnace among them.
    fn fires(&self) -> (FireContent, RetortDef) {
        let fires = self.0.fire.expect("shipped fires");
        (fires, fires.retort.expect("a furnace"))
    }

    /// Close a casket with these goods and as much carbon over a full load of coal.
    fn loaded(&self, goods: &str, count: u16, carbon: u16) -> Retort {
        let carbon = (carbon > 0).then(|| self.stack("charcoal", carbon));
        Retort::builder()
            .fuel_hours(30.)
            .goods(Some(self.stack(goods, count)))
            .carbon(carbon)
            .sealed(true)
            .whole(true)
            .build()
    }

    /// Burn a furnace for some hours in equal steps.
    fn burn(&self, inside: Retort, hours: f32, steps: u16) -> Retort {
        let mut state = FireState::Retort(inside);
        for _ in 0..steps {
            state.burn(hours / f32::from(steps), &self.0);
        }
        match state {
            FireState::Retort(inside) => inside,
            _ => unreachable!(),
        }
    }

    /// Ask for the rule of one click at the hour ten.
    fn click(
        &self,
        inside: &Retort,
        (spot, flaw, careful): (RetortSpot, Option<MasonryFlaw>, bool),
        held: Option<&ItemStack>,
        tongs: bool,
    ) -> Option<Result<RetortAction, RetortStop>> {
        let (fires, def) = self.fires();
        let view = RetortView::builder()
            .spot(spot)
            .lit(false)
            .inside(inside)
            .degrees(inside.degrees(&def, false, 10.))
            .flaw(flaw)
            .careful(careful)
            .build();
        fires.work_retort(view, held, tongs, &self.0)
    }

    /// Make a forged head of so many degrees at the hour zero.
    fn head(&self, code: &str, degrees: u16) -> ItemStack {
        let head = self.stack(code, 1).of_quality(Quality::Forged, &self.0);
        ItemStack {
            hot: Some(Hot::new(degrees, 0.)),
            ..head
        }
    }

    /// Dip a piece at the hour zero as if it never cracked.
    fn dipped(&self, piece: ItemStack) -> ItemStack {
        let dip = self.0.quench(&piece, 0.).expect("a hot head");
        let dip = dip.expect("the right heat");
        ItemStack {
            quality: dip.quality,
            hot: None,
            ..piece
        }
    }
}

/// Sixteen ingots of iron take five days and as many pieces of charcoal, in whatever steps the
/// time passes. Nothing goes on without coal, with an open casket or between broken walls.
#[test]
fn iron_bakes_into_blister_steel() {
    let mill = Mill::load();
    let (_, def) = mill.fires();
    let steel = mill.stack("blister-steel", 16);
    let start = mill.loaded("iron-ingot", 16, 16);
    assert_eq!(start.left(&def, &mill.0), Some(120.));
    for steps in [1, 7, 900] {
        let mut inside = start;
        for day in 1..=5 {
            assert!(inside.done(&def).is_none(), "day {day}");
            inside.fuel_hours = 30.;
            // Single precision forgets a moment in many short steps.
            inside = mill.burn(inside, 24.002, steps);
            assert!((inside.fuel_hours - 6.).abs() < 0.01);
        }
        assert_eq!(inside.done(&def), Some(&steel), "{steps}");
        assert_eq!((inside.carbon, inside.worn), (None, 1.));
        assert!((inside.at - 120.01).abs() < 0.01, "{}", inside.at);
    }
    // One load of coal lasts for thirty hours, and then the casket waits.
    let cold = mill.burn(start, 100., 10);
    assert!((cold.baked - 30.).abs() < 1e-3 && cold.fuel_hours == 0.);
    for lame in [
        Retort {
            whole: false,
            ..start
        },
        Retort {
            sealed: false,
            ..start
        },
        mill.loaded("iron-ingot", 16, 15),
        mill.loaded("iron-ingot", 16, 0),
        mill.loaded("coal", 6, 0),
    ] {
        let after = mill.burn(lame, 20., 3);
        assert_eq!((after.goods, after.baked), (lame.goods, 0.));
        assert!((after.fuel_hours - 10.).abs() < 1e-3);
    }
    // What is too much carbon stays there.
    let rich = mill.loaded("iron-ingot", 1, 16);
    let days = Retort {
        fuel_hours: 200.,
        ..rich
    };
    let done = mill.burn(days, 130., 1);
    assert_eq!(done.carbon, Some(mill.stack("charcoal", 15)));
}

/// Coal becomes coke within a night, two for one or four for three, and hardly hurts a wall.
#[test]
fn coal_bakes_into_coke() {
    let mill = Mill::load();
    let (_, def) = mill.fires();
    for (coal, count, coke) in
        [("lignite", 16, 8), ("coal", 16, 12), ("coal", 4, 3)]
    {
        let inside = mill.burn(mill.loaded(coal, count, 0), 11.9, 5);
        assert!(inside.done(&def).is_none(), "{coal}");
        let inside = mill.burn(inside, 0.2, 1);
        assert_eq!(inside.done(&def), Some(&mill.stack("coke", coke)));
        assert!((inside.worn - 0.1).abs() < 1e-6);
        // Coke needs no tongs.
        assert_eq!(inside.degrees(&def, false, inside.at), 20);
    }
    assert_eq!(def.charge(mill.stack("anthracite", 1).item), None);
}

/// Every hand does at the furnace what the handbook says, and the reasons name what is
/// missing.
#[test]
fn hands_follow_one_rule_at_the_furnace() {
    let mill = Mill::load();
    let (_, def) = mill.fires();
    let empty = Retort::builder().build();
    let iron = Retort {
        sealed: false,
        fuel_hours: 0.,
        ..mill.loaded("iron-ingot", 10, 0)
    };
    let ready = Retort {
        sealed: false,
        ..mill.loaded("iron-ingot", 10, 10)
    };
    let closed = mill.loaded("iron-ingot", 16, 16);
    let begun = mill.burn(closed, 9., 1);
    let coal = Retort {
        sealed: false,
        ..mill.loaded("coal", 6, 0)
    };
    let done = Retort {
        at: 10.,
        ..mill.loaded("blister-steel", 16, 0)
    };
    let hand = |code: &str, count| Some(mill.stack(code, count));
    let (grate, casket) = (RetortSpot::Grate, RetortSpot::Casket);
    let wall = MasonryFlaw::Wall(IVec3::X);
    let coal_of = |code: &str| {
        let item = mill.stack(code, 1).item;
        mill.0.items.def(item).unwrap().coal.unwrap()
    };
    let light = RetortAction::Light(Lighter::Torch);
    for (inside, held, expected) in [
        (empty, None, None),
        (empty, hand("stick", 1), None),
        (
            empty,
            hand("iron-ingot", 16),
            Some(Ok(RetortAction::AddGoods(16))),
        ),
        (
            iron,
            hand("iron-ingot", 16),
            Some(Ok(RetortAction::AddGoods(6))),
        ),
        (iron, hand("coal", 4), Some(Err(RetortStop::Mixed))),
        (
            iron,
            hand("charcoal", 20),
            Some(Ok(RetortAction::AddCarbon(16))),
        ),
        (
            iron,
            hand("fire-clay", 1),
            Some(Err(RetortStop::Carbon(10))),
        ),
        (iron, None, Some(Ok(RetortAction::Unload))),
        (ready, hand("coke", 1), Some(Err(RetortStop::Mixed))),
        (ready, hand("fire-clay", 1), Some(Ok(RetortAction::Seal))),
        (empty, hand("fire-clay", 1), Some(Err(RetortStop::Empty))),
        (coal, hand("fire-clay", 1), Some(Err(RetortStop::Uneven(4)))),
        (coal, hand("charcoal", 1), Some(Err(RetortStop::Mixed))),
        (closed, hand("iron-ingot", 1), Some(Err(RetortStop::Sealed))),
        (closed, None, Some(Ok(RetortAction::Unload))),
        (begun, None, Some(Err(RetortStop::Baking))),
        (done, None, Some(Err(RetortStop::Tongs))),
        (done, hand("iron-ingot", 1), Some(Err(RetortStop::Waiting))),
        (done, hand("fire-clay", 1), Some(Err(RetortStop::Waiting))),
    ] {
        let at = (casket, None, false);
        let answer = mill.click(&inside, at, held.as_ref(), false);
        assert_eq!(answer, expected, "{held:?} at {inside:?}");
    }
    let sneaking = mill.click(&begun, (casket, None, true), None, false);
    assert_eq!(sneaking, Some(Ok(RetortAction::Unload)));
    let gripped = mill.click(&done, (casket, None, false), None, true);
    assert_eq!(gripped, Some(Ok(RetortAction::Take)));
    let burnt = Retort {
        fuel_hours: 0.,
        ..closed
    };
    for (inside, flaw, held, expected) in [
        (empty, None, None, None),
        (
            empty,
            Some(wall),
            hand("charcoal", 64),
            Some(Ok(RetortAction::AddFuel(15, coal_of("charcoal")))),
        ),
        (
            empty,
            None,
            hand("coal", 64),
            Some(Ok(RetortAction::AddFuel(7, coal_of("coal")))),
        ),
        (
            empty,
            None,
            hand("lignite", 3),
            Some(Ok(RetortAction::AddFuel(3, coal_of("lignite")))),
        ),
        (closed, None, hand("coal", 1), Some(Err(RetortStop::Stoked))),
        (
            empty,
            None,
            hand("firewood", 1),
            Some(Err(RetortStop::Cool)),
        ),
        (closed, None, hand("torch", 1), Some(Ok(light))),
        // Somebody has to reach in with the torch.
        (
            closed,
            Some(MasonryFlaw::Ajar),
            hand("torch", 1),
            Some(Ok(light)),
        ),
        (
            closed,
            Some(wall),
            hand("torch", 1),
            Some(Err(RetortStop::Flaw(wall))),
        ),
        (
            ready,
            None,
            hand("torch", 1),
            Some(Err(RetortStop::Unsealed)),
        ),
        (burnt, None, hand("torch", 1), Some(Err(RetortStop::Fuel))),
        (empty, None, hand("torch", 1), Some(Err(RetortStop::Empty))),
        (done, None, hand("torch", 1), Some(Err(RetortStop::Waiting))),
    ] {
        let at = (grate, flaw, false);
        let answer = mill.click(&inside, at, held.as_ref(), false);
        assert_eq!(answer, expected, "{held:?} at {inside:?}");
    }
    assert_eq!(done.ready(&def, &mill.0), Err(RetortStop::Waiting));
}

/// All twenty-three blocks around the grate and the casket count, wherever the door is.
#[test]
fn a_furnace_is_a_whole_cube() {
    let mill = Mill::load();
    let (_, def) = mill.fires();
    let grate = BlockPos(IVec3::new(5, 70, -9));
    let blocks = &mill.0.blocks;
    for (side, facing) in [
        (IVec3::NEG_Z, ""),
        (IVec3::X, "-east"),
        (IVec3::Z, "-south"),
        (IVec3::NEG_X, "-west"),
    ] {
        let mut land = HashMap::new();
        for (n, at) in RetortDef::walls_around(grate).enumerate() {
            let brick = format!("refractory-bricks-{}", n % 3 + 1);
            land.insert(at, mill.block(&brick));
        }
        land.insert(grate, def.cold);
        land.insert(BlockPos(grate.0 + IVec3::Y), def.casket);
        let door =
            |half: &str| mill.block(&format!("furnace-door{half}{facing}"));
        for (y, half) in [(0, ""), (1, "-upper")] {
            land.insert(BlockPos(grate.0 + side + IVec3::Y * y), door(half));
        }
        let look = |land: &HashMap<BlockPos, BlockId>| {
            def.flaw(grate, blocks, |at| land.get(&at).copied())
        };
        assert_eq!(look(&land), Some(Ok(())), "{facing}");
        let bricks = land
            .iter()
            .filter(|it| Wall::of(&def.walls, *it.1).is_some());
        let bricks: Vec<_> = bricks.map(|(at, _)| *at).collect();
        assert_eq!(bricks.len(), 23);
        for at in bricks {
            assert!(RetortDef::grates_around(at).any(|it| it == grate));
            let mut broken = land.clone();
            // A plain brick will not do, and nobody knows what is out of sight.
            broken.insert(at, mill.block("bricks"));
            let flaw = MasonryFlaw::Wall(at.0 - grate.0);
            assert_eq!(look(&broken), Some(Err(flaw)), "{at:?}");
            broken.remove(&at);
            assert_eq!(look(&broken), None, "{at:?}");
        }
        for (y, half) in [(0, "-open"), (1, "-open-upper")] {
            land.insert(BlockPos(grate.0 + side + IVec3::Y * y), door(half));
        }
        assert_eq!(look(&land), Some(Err(MasonryFlaw::Ajar)));
        land.insert(BlockPos(grate.0 + side), BlockId::AIR);
        assert_eq!(look(&land), Some(Err(MasonryFlaw::Door)));
        land.insert(BlockPos(grate.0 + IVec3::Y), BlockId::AIR);
        assert_eq!(look(&land), Some(Err(MasonryFlaw::Casket)));
    }
}

/// A furnace in a save goes on for as long as its coal lasts, and a broken one gives everything
/// back that is in its casket.
#[test]
fn steel_outlasts_a_save() {
    let mill = Mill::load();
    let (fires, def) = mill.fires();
    let mut chunk = Chunk::uniform(BlockId::AIR);
    let index = LocalIndex(77);
    fires.replace(&mut chunk, index, def.cold);
    let inside = Retort {
        baked: 100.,
        at: 3.,
        ..mill.loaded("iron-ingot", 16, 16)
    };
    chunk.fires.insert(index, FireState::Retort(inside));
    assert!(fires.replace(&mut chunk, index, def.lit).is_empty());
    chunk.saved_time = 3.;
    let bytes = chunk.to_saved_bytes(&mill.0);
    let mut back = Chunk::from_saved_bytes(&bytes, &mill.0).unwrap();
    assert_eq!(back.fires, chunk.fires);
    fires.on_load(&mut back, 50., &mill.0, |_, _, _| false);
    assert_eq!(back.cell(index).block, def.cold);
    let left = fires.replace(&mut back, index, BlockId::AIR);
    let [steel] = left[..] else {
        panic!("{left:?}");
    };
    assert_eq!((steel.item, steel.count), {
        (mill.stack("blister-steel", 1).item, 16)
    });
    // It has cooled down since the fire went out, and not only since somebody came.
    assert!((steel.degrees(33.) - 950.).abs() < 1.);
    assert_eq!(steel.degrees(50.), f64::from(Hot::COLD));
    let left = fires.replace(&mut chunk, index, BlockId::AIR);
    let whole = [mill.stack("iron-ingot", 16), mill.stack("charcoal", 16)];
    assert_eq!(left, whole);
}

/// Blister steel takes an iron anvil, an iron hammer and more heat than still coals have.
#[test]
fn steel_takes_iron_tools() {
    let mill = Mill::load();
    let content = &mill.0;
    let hot = |degrees| ItemStack {
        hot: Some(Hot::new(degrees, 0.)),
        ..mill.stack("blister-steel", 1)
    };
    let mut bags = Inventory::default();
    let bronze = mill.block("tin-bronze-anvil");
    let soft = content.anvil(bronze, Some(hot(1000))).unwrap();
    assert_eq!(soft.piece().unwrap_err(), AnvilStop::Soft);
    let iron = mill.block("iron-anvil");
    let anvil = |degrees| content.anvil(iron, Some(hot(degrees))).unwrap();
    bags.hotbar[0] = Some(mill.stack("tin-bronze-hammer", 1));
    let answer = anvil(1000).struck_by(&bags, 0.).unwrap_err();
    assert_eq!(answer, AnvilStop::Hammer(4));
    bags.hotbar[0] = Some(mill.stack("iron-hammer", 1));
    let coke = mill.stack("coke", 1).item;
    let rests = content.items.def(coke).unwrap().coal.unwrap().embers.rests;
    assert_eq!(
        anvil(rests).struck_by(&bags, 0.).unwrap_err(),
        AnvilStop::Cold
    );
    let (_, shape, billet) = anvil(801).struck_by(&bags, 0.).unwrap();
    assert_eq!(shape.output, mill.stack("steel-ingot", 1).item);
    // The helve hammer works on it as well, and loses nothing but slag.
    let helve = content.power.machine(mill.block("helve-hammer")).unwrap();
    assert!(helve.beats(&anvil(1000)).is_some());
    let mut billet = billet;
    while let Some(next) = shape.beat(&billet) {
        billet = next;
    }
    assert_eq!(billet.bar, shape.goal);
}

/// The caps of a crusher break what a hammer of the same metal does, and it never waits for a
/// hand.
#[test]
fn caps_decide_what_a_crusher_breaks() {
    let mill = Mill::load();
    let content = &mill.0;
    let stone = mill.block("crushing-stone");
    let process = |code: &str| {
        let stack = mill.stack(code, 1);
        let found =
            content.processing.find(stone, Some(&stack), &content.items);
        found.expect(code)
    };
    for (code, tier) in [
        ("chunk-hematite-rich", 2),
        ("quartz-shard", 3),
        ("chunk-bauxite", 3),
        ("chunk-olivine", 4),
        ("chunk-ilmenite", 5),
    ] {
        let process = process(code);
        for (metal, own) in [
            ("copper", 2),
            ("tin-bronze", 3),
            ("black-bronze", 3),
            ("iron", 4),
            ("steel", 5),
        ] {
            let hammer = mill.stack(&format!("{metal}-hammer"), 1);
            let hands = process.is_wielded(Some(&hammer), &content.items);
            assert_eq!(hands, own >= tier, "{code} with {metal}");
            // Nobody forges caps of copper.
            if metal == "copper" {
                continue;
            }
            let crusher = mill.block(&format!("{metal}-crusher"));
            let machine = content.power.machine(crusher).unwrap();
            assert_eq!(machine.does(process), own >= tier, "{code} {metal}");
            assert_eq!(machine.kw.to_bits(), 3_f32.to_bits());
        }
        // No quern crushes stones, and no hands do it without a hammer.
        assert!(!process.is_wielded(None, &content.items));
        let quern = content.power.machine(mill.block("millstone")).unwrap();
        assert!(!quern.does(process));
    }
}

/// Bare dips give speed and damage, dips under clay a longer life, each a little less than the
/// one before.
#[test]
fn water_hardens_forged_steel() {
    let mill = Mill::load();
    let head = mill.head("steel-pickaxe-head", 900);
    for (degrees, expected) in [
        (60, None),
        (500, Some(QuenchStop::Cool)),
        (814, Some(QuenchStop::Cool)),
        (1060, Some(QuenchStop::Hot)),
    ] {
        let piece = mill.head("steel-pickaxe-head", degrees);
        let answer = mill.0.quench(&piece, 0.).map(Result::unwrap_err);
        assert_eq!(answer, expected, "{degrees}");
    }
    // Neither copper nor a finished tool gets any harder, and nothing that nobody has forged.
    for code in ["copper-pickaxe-head", "steel-pickaxe", "steel-ingot"] {
        assert_eq!(mill.0.quench(&mill.head(code, 900), 0.), None, "{code}");
    }
    let raw = ItemStack {
        quality: Quality::Plain,
        ..head
    };
    assert_eq!(mill.0.quench(&raw, 0.), None);
    let glow = |piece: ItemStack| ItemStack {
        hot: Some(Hot::new(900, 0.)),
        ..piece
    };
    let coat = |piece: ItemStack| {
        let mut bags = Inventory::default();
        bags.craft[0] = Some(piece);
        bags.craft[4] = Some(mill.stack("fire-clay", 1));
        bags.craft_output(&mill.0)
    };
    let (mut bare, mut under) = (head, head);
    for (risk, power, life) in [(5, 10_u8, 20), (10, 18, 37), (15, 26, 51)] {
        for piece in [bare, under] {
            let dip = mill.0.quench(&glow(piece), 0.).unwrap().unwrap();
            assert_eq!(dip.risk, risk);
        }
        bare = mill.dipped(glow(bare));
        under = coat(under).expect("room for a coat");
        assert_eq!(coat(under), None, "one coat is enough");
        under = mill.dipped(glow(under));
        let [hard, tough] = [bare, under].map(|it| it.quality);
        assert!((hard.force() - 1. - f32::from(power) / 100.).abs() < 1e-6);
        assert!((hard.speed() / 1.1 - hard.force()).abs() < 1e-6);
        assert_eq!(hard.uses(3200), 4800);
        assert_eq!(tough.uses(100), 150 * (100 + life) / 100);
        assert!((tough.force() - 1.).abs() < 1e-6);
    }
    let answer = mill.0.quench(&glow(bare), 0.);
    assert_eq!(answer, Some(Err(QuenchStop::Enough)));
    assert_eq!(coat(under), None);
    // Half of the metal is left of whatever cracks.
    let five = ItemStack { count: 5, ..head };
    let shards = mill.0.shards(&five).unwrap();
    assert_eq!(shards, mill.stack("steel-bits", 50));
}

/// Whoever lets a hardened head cool down from the right heat takes one layer of stress away.
#[test]
fn still_air_takes_stress_away() {
    let mill = Mill::load();
    let once = mill.dipped(mill.head("iron-axe-head", 850));
    let cooled = |piece: ItemStack, degrees| {
        let mut piece = ItemStack {
            hot: Some(Hot::new(degrees, 0.)),
            ..piece
        };
        assert!(!piece.cool(0.8), "it takes about an hour");
        assert!(piece.cool(2.) && piece.hot.is_none());
        piece.quality.temper().unwrap()
    };
    for (degrees, stress) in [(549, 1), (550, 0), (700, 0), (701, 1), (900, 1)]
    {
        assert_eq!(cooled(once, degrees).stress, stress, "{degrees}");
    }
    let eased = cooled(once, 600);
    assert_eq!((eased.hard, eased.power(), eased.risk()), (1, 8, 5));
    // There is no more stress than somebody has put in.
    let again = ItemStack {
        quality: Quality::Fine(eased),
        ..once
    };
    assert_eq!(cooled(again, 600), eased);
    // Whoever does it after every dip loses four percent, but never takes a higher risk.
    let mut piece = mill.head("iron-axe-head", 850);
    for _ in 0..Temper::MOST {
        let hot = ItemStack {
            hot: Some(Hot::new(850, 0.)),
            ..piece
        };
        assert_eq!(mill.0.quench(&hot, 0.).unwrap().unwrap().risk, 5);
        piece = mill.dipped(hot);
        if piece.quality.temper().unwrap().dips() < Temper::MOST {
            piece.quality = Quality::Fine(cooled(piece, 600));
        }
    }
    assert_eq!(piece.quality.temper().unwrap().power(), 22);
    // Water leaves nothing to ease in a head that has never been in there.
    let mut forged = mill.head("iron-axe-head", 600);
    assert!(forged.cool(2.));
    assert_eq!(forged.quality, Quality::Forged);
}

/// A tool keeps what its head has gained, on the disk and after repairs, but not the clay.
#[test]
fn hardened_heads_make_hardened_tools() {
    let mill = Mill::load();
    let content = &mill.0;
    let twice = Temper::builder().tough(2).hard(1).stress(2).coated(false);
    let quality = Quality::Fine(twice.build());
    let make = |quality| {
        let mut bags = Inventory::default();
        let head = mill.stack("steel-pickaxe-head", 1);
        bags.craft[1] = Some(ItemStack { quality, ..head });
        bags.craft[4] = Some(mill.stack("stick", 1));
        bags.craft_output(content).expect("a pickaxe")
    };
    let tool = make(quality);
    assert_eq!((tool.quality, tool.durability), (quality, Some(6576)));
    let saved = SavedStack::from((tool, content));
    assert_eq!(saved.resolve(content), Some(tool));
    let worn = ItemStack {
        durability: Some(9),
        ..tool
    };
    let mended = worn.mended(content).unwrap();
    assert_eq!((mended.quality, mended.durability), (quality, Some(6247)));
    // No save makes a copper tool or shears as fine as that, or leaves clay on a finished one.
    let quality = Quality::Fine(Temper::builder().tough(2).stress(2).build());
    let coated = Quality::Fine(Temper {
        coated: true,
        ..quality.temper().unwrap()
    });
    for (code, quality, left) in [
        ("copper-pickaxe", quality, Quality::Forged),
        ("iron-shears", quality, Quality::Forged),
        ("steel-shears", quality, Quality::Forged),
        ("steel-pickaxe", coated, quality),
        ("steel-pickaxe-head", coated, coated),
    ] {
        let stack = ItemStack {
            quality,
            ..mill.stack(code, 1)
        };
        let mut bags = Inventory::default();
        bags.hotbar[0] = Some(stack);
        let saved = SavedInventory::from((&bags, content));
        assert!(saved.is_valid());
        let back = saved.resolve(content).hotbar[0].unwrap();
        assert_eq!(back.quality, left, "{code}");
    }
    // After the third dip no clay is of any use.
    let thrice = Temper::builder().tough(3).stress(3).coated(true).build();
    let mut bags = Inventory::default();
    bags.hotbar[0] = Some(ItemStack {
        quality: Quality::Fine(thrice),
        ..mill.stack("steel-pickaxe-head", 1)
    });
    assert!(!SavedInventory::from((&bags, content)).is_valid());
    // A coat that never saw any water is gone with the handle.
    let coated = Temper::builder().coated(true).build();
    assert_eq!(make(Quality::Fine(coated)).quality, Quality::Forged);
}

/// A steel pickaxe opens in seconds what bronze never does, and is much faster in deep rock.
#[test]
fn steel_digs_faster_than_bronze() {
    let mill = Mill::load();
    let content = &mill.0;
    let seconds = |metal: &str, code: &str| {
        let mut bags = Inventory::default();
        let pick = mill.stack(&format!("{metal}-pickaxe"), 1);
        bags.hotbar[0] = Some(pick.of_quality(Quality::Forged, content));
        let block = content.blocks.def(mill.block(code)).expect(code);
        let tool = bags.mining_tool();
        tool.seconds(block, GameMode::Survival, &content.items)
    };
    for code in ["ore-coal-poor-sandstone", "ore-ilmenite"] {
        assert_eq!(seconds("tin-bronze", code), None, "{code}");
        let [iron, steel] =
            ["iron", "steel"].map(|metal| seconds(metal, code).expect(code));
        assert!(steel < iron, "{code}");
    }
    for code in ["granite", "ore-magnetite-poor-slate", "ore-olivine"] {
        let [bronze, iron, steel] = ["tin-bronze", "iron", "steel"]
            .map(|metal| seconds(metal, code).expect(code));
        println!(
            "{code}: bronze {bronze:.2} s, iron {iron:.2}, steel {steel:.2}"
        );
        assert!((bronze / steel - 10. / 6.8).abs() < 0.01, "{code}");
        assert!(steel < iron, "{code}");
    }
}

/// Water works between two real temperatures, not between those that a text shows.
#[test]
fn water_knows_the_real_heat() {
    let mill = Mill::load();
    for (degrees, expected) in [
        (814, Some(QuenchStop::Cool)),
        (815, None),
        (1050, None),
        (1051, Some(QuenchStop::Hot)),
    ] {
        let head = mill.head("steel-pickaxe-head", degrees);
        let water = mill.0.quench(&head, 0.).unwrap();
        assert_eq!(water.err(), expected, "{degrees}");
    }
}

/// A casket with something in it that this pack bakes no more opens, and nothing is lost.
#[test]
fn strange_goods_never_bake() {
    let mill = Mill::load();
    let (fires, def) = mill.fires();
    let index = LocalIndex(77);
    let iron = Retort {
        baked: 119.,
        ..mill.loaded("iron-ingot", 16, 16)
    };
    let sticks = Some(mill.stack("stick", 16));
    for (inside, stop) in [
        (
            Retort {
                carbon: sticks,
                ..iron
            },
            RetortStop::Mixed,
        ),
        (
            Retort {
                goods: sticks,
                ..iron
            },
            RetortStop::Waiting,
        ),
        (
            Retort {
                goods: Some(mill.stack("iron-ingot", 64)),
                carbon: Some(mill.stack("charcoal", 64)),
                ..iron
            },
            RetortStop::Full,
        ),
    ] {
        let mut chunk = Chunk::uniform(BlockId::AIR);
        fires.replace(&mut chunk, index, def.lit);
        chunk.fires.insert(index, FireState::Retort(inside));
        let bytes = chunk.to_saved_bytes(&mill.0);
        let mut back = Chunk::from_saved_bytes(&bytes, &mill.0).unwrap();
        fires.on_load(&mut back, 2., &mill.0, |_, _, _| false);
        let Some(FireState::Retort(open)) = back.fires.get(&index) else {
            panic!("no furnace");
        };
        assert!(!open.sealed && open.baked == 0.);
        // Nobody closes it again before the wrong thing is out.
        let clay = mill.stack("fire-clay", 1);
        let casket = (RetortSpot::Casket, None, false);
        let seal = mill.click(open, casket, Some(&clay), false);
        assert_eq!(seal, Some(Err(stop)));
        let left = fires.replace(&mut back, index, BlockId::AIR);
        let expected: Vec<_> = [inside.goods, inside.carbon]
            .into_iter()
            .flatten()
            .collect();
        assert_eq!(left, expected);
    }
}

/// A head that cools down in dead coals loses its stress like one that does so in the air,
/// whether somebody takes it out or breaks the forge.
#[test]
fn dead_coals_count_as_still_air() {
    let mill = Mill::load();
    let twice = Temper::builder().hard(2).stress(2).build();
    let work = ItemStack {
        quality: Quality::Fine(twice),
        ..mill.stack("steel-pickaxe-head", 1)
    };
    let stress = |stack: ItemStack| stack.quality.temper().unwrap().stress;
    for (degrees, left) in [(600., 1), (900., 2)] {
        let forge = Forge::builder().work(Some(work)).heat(degrees).at(0.);
        let forge = forge.build();
        for hours in [0.5, 1.5] {
            let mut taken = { forge }.take().unwrap();
            assert_eq!(taken.degrees(hours), forge.degrees(false, hours));
            taken.cool(2.);
            assert_eq!(stress(taken), left, "{degrees}");
        }
        // Whoever lights the coals again finds a piece that has gone cold by then.
        let mut again = forge;
        again.settle(false, 2.);
        assert_eq!(again.heat, f64::from(Hot::COLD));
        assert_eq!(stress(again.take().unwrap()), left, "{degrees}");
        // On the way through dead coals it does not begin anew.
        let mut late = Forge::builder().build();
        let mut moved = work;
        moved.hot = Some(Hot::rounded(degrees, 1.));
        late.put(moved, false, 1.5).unwrap();
        assert_eq!(late.degrees(false, 1.5), degrees - 300.);
        let mut taken = late.take().unwrap();
        taken.cool(4.);
        assert_eq!(stress(taken), left, "{degrees}");
    }
    // Only heads that are equally good by now lie together.
    let ingot = mill.stack("iron-ingot", 1);
    let mut forge = Forge::builder().work(Some(work)).heat(900.).at(0.).build();
    assert_eq!(forge.put(ingot, false, 0.5), Err(ForgeStop::Taken));
    assert_eq!((forge.heat, forge.at), (900., 0.));
    let mut forge = Forge::builder().work(Some(work)).heat(600.).at(0.).build();
    assert_eq!(forge.put(work, false, 2.), Err(ForgeStop::Taken));
    let mut eased = work;
    eased.hot = Some(Hot::new(600, 0.));
    forge.put(eased, false, 2.).unwrap();
    let all = forge.take().unwrap();
    assert_eq!((all.count, stress(all)), (2, 1));
}

/// The coals tell of a head just what comes of it when somebody takes it out.
#[test]
fn coals_tell_the_truth_about_heads() {
    let mill = Mill::load();
    let once = Temper::builder().hard(1).stress(1).build();
    let work = ItemStack {
        quality: Quality::Fine(once),
        ..mill.stack("steel-pickaxe-head", 1)
    };
    let ways = [
        549., 550., 700.9, 701., 704., 814., 815., 900.9, 1050.9, 1051., 1054.,
        1100.,
    ];
    for heat in ways {
        for (lit, hours) in
            [(true, 0.), (false, 0.2), (false, 0.0825), (false, 0.1425)]
        {
            let forge = Forge::builder().work(Some(work)).heat(heat).at(0.);
            let forge = forge.build();
            let mut taken = { forge }.take().unwrap();
            let ready = forge.is_ready_to_dip(lit, hours, &mill.0);
            let hot = if lit { 0. } else { hours };
            let water = mill.0.quench(&taken, hot).unwrap();
            assert_eq!(water.is_ok(), ready, "{heat} after {hours}");
            taken.cool(4.);
            let eased = taken.quality.temper().unwrap().stress == 0;
            assert_eq!(eased, forge.is_easing(), "{heat}");
        }
    }
}

/// While a part of the furnace is out of sight, the others still tell what is wrong there.
#[test]
fn a_known_gap_needs_no_whole_view() {
    let mill = Mill::load();
    let (_, def) = mill.fires();
    let grate = BlockPos(IVec3::new(2, 64, 3));
    let upper = |door| {
        let partner = mill.0.blocks.def(door).unwrap().partner();
        partner.expect("another half").block
    };
    let look = |door: BlockId, gap: Option<IVec3>, hidden: &[IVec3]| {
        def.flaw(grate, &mill.0.blocks, |at| {
            let step = at.0 - grate.0;
            if hidden.contains(&step) {
                return None;
            }
            Some(match step {
                _ if Some(step) == gap => BlockId::AIR,
                IVec3::Y => def.casket,
                IVec3::NEG_Z => door,
                _ if step == IVec3::NEG_Z + IVec3::Y => upper(door),
                _ => mill.block("refractory-bricks-1"),
            })
        })
    };
    let far = [IVec3::new(-1, 0, -1), IVec3::new(-1, 1, -1)];
    let gap = IVec3::new(1, 2, 1);
    assert_eq!(look(def.door, None, &[]), Some(Ok(())));
    assert_eq!(look(def.door, None, &far), None);
    // It lets the heat out, whatever is wrong behind it.
    assert_eq!(look(def.ajar, None, &[]), Some(Err(MasonryFlaw::Ajar)));
    let open = look(def.ajar, None, &far);
    assert_eq!(open, Some(Err(MasonryFlaw::Unknown)));
    let wall = |gap| Some(Err(MasonryFlaw::Wall(gap)));
    assert_eq!(look(def.door, Some(gap), &far), wall(gap));
    // Nobody misses a door on a side that is out of sight, but the others have to be walls.
    let door = [IVec3::NEG_Z, IVec3::new(0, 1, -1)];
    assert_eq!(look(def.door, None, &door), None);
    for gap in [gap, IVec3::X, IVec3::new(-1, 1, 0)] {
        assert_eq!(look(def.door, Some(gap), &door), wall(gap));
    }
    // Half a door is none.
    let above = IVec3::new(0, 1, -1);
    let half = look(def.door, Some(above), &[]);
    assert_eq!(half, Some(Err(MasonryFlaw::Door)));
    // Neither is air above a cell that nobody sees, but the upper half could stand on one.
    let half = look(def.door, Some(above), &[IVec3::NEG_Z]);
    assert_eq!(half, Some(Err(MasonryFlaw::Door)));
    assert_eq!(look(def.door, None, &[IVec3::NEG_Z]), None);
    // An open upper half tells about the lower one as well, and nobody has two doors.
    let open = look(def.ajar, None, &[IVec3::NEG_Z]);
    assert_eq!(open, Some(Err(MasonryFlaw::Unknown)));
    let two = def.flaw(grate, &mill.0.blocks, |at| match at.0 - grate.0 {
        IVec3::NEG_Z | IVec3::X => None,
        IVec3::Y => Some(def.casket),
        step if step.y == 1
            && [IVec3::NEG_Z, IVec3::X].contains(&step.with_y(0)) =>
        {
            Some(upper(def.door))
        },
        _ => Some(mill.block("refractory-bricks-1")),
    });
    assert_eq!(two, Some(Err(MasonryFlaw::Door)));
    let casket = look(def.door, Some(IVec3::Y), &far);
    assert_eq!(casket, Some(Err(MasonryFlaw::Casket)));
}

/// Whoever has crushed any one stone has reached the goal.
#[test]
fn one_powder_is_enough() {
    let mill = Mill::load();
    let mut guides = mill.0.handbook.guides.iter();
    let guide = guides.find(|it| it.code == "base:crushing").unwrap();
    let goal = guide.goals.iter().find(|it| it.code == "powder").unwrap();
    for code in ["quartz", "bauxite", "olivine", "ilmenite"] {
        let mut deeds = Deeds::default();
        assert!(!goal.is_met(&deeds));
        deeds.items.insert(format!("base:{code}-powder"));
        assert!(goal.is_met(&deeds), "{code}");
    }
}

/// Quick clicks never put stones where the powder of a crusher comes out.
#[test]
fn stones_stay_above_the_powder() {
    let mill = Mill::load();
    let content = &mill.0;
    let block = content.blocks.def(mill.block("steel-crusher")).unwrap();
    let container = block.container;
    let mut bags = Inventory::default();
    let stones = mill.stack("chunk-bauxite", 64);
    bags.hotbar[..6].fill(Some(stones));
    let mut slots = ChestSlots::default();
    for slot in 0..6 {
        let mut menu = ContainerMenu::builder()
            .inventory(&mut bags)
            .chest(Some(slots.offered(container)))
            .container(container)
            .content(content)
            .build();
        let click = InventoryAction::Click {
            slot: SlotRef::Hotbar(slot),
            button: ClickButton::Left,
            shift: true,
        };
        menu.apply(&click, GameMode::Survival).unwrap();
    }
    assert_eq!(slots.0[..4], [Some(stones); 4]);
    assert!(slots.0[4..].iter().all(Option::is_none));
    assert_eq!(bags.hotbar[4..6], [Some(stones); 2]);
}
