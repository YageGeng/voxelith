//! Bellows, coal of every kind, the furnace and the anvil for iron, without a server.
use voxelith_core::{
    AnvilAction, AnvilStop, Bar, Bellows, Billet, BlockDef, BlockId, Bloomery,
    BloomeryAction, BloomeryDef, BloomeryStop, BloomeryView, Chunk, Coal,
    Content, FireContent, FireState, Forge, ForgeAction, ForgeStop, HeldSlot,
    Hot, Inventory, ItemStack, Lighter, Load, LocalIndex, SavedInventory,
};

use super::Shipped;

/// The shipped pack with short ways to everything about iron.
struct Works(Content);

impl Works {
    /// Copy the pack.
    fn load() -> Self {
        Self(Shipped::content())
    }

    /// Make a new stack.
    fn stack(&self, code: &str, count: u16) -> ItemStack {
        let item = self.0.items.id(&format!("base:{code}")).expect(code);
        ItemStack::fresh(item, count, &self.0).expect(code)
    }

    /// Make a new stack of so many degrees at the hour zero.
    fn hot(&self, code: &str, degrees: u16) -> ItemStack {
        ItemStack {
            hot: Some(Hot::new(degrees, 0.)),
            ..self.stack(code, 1)
        }
    }

    /// Look up what a kind of coal does.
    fn coal(&self, code: &str) -> Coal {
        let item = self.stack(code, 1).item;
        let def = self.0.items.def(item);
        def.and_then(|def| def.coal).expect(code)
    }

    /// Look up some bellows.
    fn bellows(&self, kind: &str) -> Bellows {
        let block = self.0.blocks.id(&format!("base:{kind}-bellows"));
        let def = block.and_then(|block| self.0.blocks.def(block));
        def.and_then(BlockDef::bellows).expect(kind)
    }

    /// Resolve the fires and the furnace among them.
    fn fires(&self) -> (FireContent, BloomeryDef) {
        let fires = self.0.fire.expect("shipped fires");
        (fires, fires.bloomery.expect("a furnace"))
    }

    /// Ask for the rule of one click on a furnace at the hour ten.
    fn click(
        &self,
        inside: &Bloomery,
        (lit, chimney): (bool, bool),
        held: Option<&ItemStack>,
        tongs: bool,
    ) -> Option<Result<BloomeryAction, BloomeryStop>> {
        let (fires, def) = self.fires();
        let view = BloomeryView::builder()
            .lit(lit)
            .chimney(chimney)
            .inside(inside)
            .degrees(inside.degrees(&def, 10.))
            .build();
        fires.work_bloomery(view, held, tongs, &self.0)
    }

    /// Fill a furnace with ore and charcoal.
    fn loaded(&self, ore: u16, coal: u16) -> Bloomery {
        Bloomery::builder()
            .ore(Some(self.stack("iron-nugget", ore)))
            .coal(Some(self.stack("charcoal", coal)))
            .build()
    }

    /// Burn a furnace for some hours in equal steps.
    fn burn(&self, inside: Bloomery, hours: f32, steps: u16) -> Bloomery {
        let mut state = FireState::Bloomery(inside);
        for _ in 0..steps {
            state.burn(hours / f32::from(steps), &self.0);
        }
        let FireState::Bloomery(inside) = state else {
            unreachable!()
        };
        inside
    }
}

/// Iron only just moves over charcoal that lies still, and glows as soon as bellows blow. No
/// coal melts it.
#[test]
fn bellows_make_iron_glow() {
    let works = Works::load();
    let iron = works.stack("iron-ingot", 1);
    let metal = works.0.metals.get(iron.item).unwrap();
    assert_eq!((metal.melts, metal.forges()), (1482, 741));
    let heat = |code: &str, puffs: u16, hours: f32, steps: u16| {
        let mut forge = Forge::builder().at(5.).build();
        for _ in 0..4 {
            forge.stoke(works.coal(code));
        }
        forge.put(iron, true, 5.).unwrap();
        for _ in 0..puffs {
            forge.blow(works.bellows("hide"), 5.);
        }
        let mut state = FireState::Forge(forge);
        for _ in 0..steps {
            state.burn(hours / f32::from(steps), &works.0);
        }
        let FireState::Forge(forge) = state else {
            unreachable!()
        };
        forge.heat.round()
    };
    for (code, rests) in [
        ("lignite", 600.),
        ("coal", 700.),
        ("anthracite", 720.),
        ("charcoal", 750.),
    ] {
        assert_eq!(heat(code, 0, 1., 1).to_bits(), f64::to_bits(rests));
    }
    // One push lasts for three real seconds, and nobody can store more than eighteen.
    for steps in [1, 9, 300] {
        let blown = heat("charcoal", 100, 0.5, steps);
        // 0.15 hours of wind, and then the rest over still coals.
        assert!((blown - 750.).abs() < 1., "{blown}");
        assert!(heat("charcoal", 1, 0.025, steps) > 90.);
    }
    // Small bellows of leather give twice as much, and older wind never gets lost.
    let mut forge = Forge::builder().at(0.).build();
    let [hide, small] = ["hide", "small"].map(|kind| works.bellows(kind));
    for (bellows, pushes, minutes) in [
        (hide, 1, 1.5),
        (small, 1, 4.5),
        (small, 9, 18.),
        (hide, 1, 18.),
    ] {
        for _ in 0..pushes {
            forge.blow(bellows, 0.);
        }
        assert!(
            (forge.blown * 60. - minutes).abs() < 1e-4,
            "{}",
            forge.blown
        );
    }
    let mut forge = Forge::builder().at(0.).build();
    forge.stoke(works.coal("charcoal"));
    forge.put(iron, true, 0.).unwrap();
    let mut state = FireState::Forge(forge);
    let mut pushes = 0;
    while !matches!(&state, FireState::Forge(it) if it.heat >= 1232.) {
        let FireState::Forge(forge) = &mut state else {
            unreachable!()
        };
        let now = forge.at;
        forge.blow(works.bellows("hide"), now);
        state.burn(0.025, &works.0);
        pushes += 1;
    }
    assert!((15..=18).contains(&pushes), "{pushes} pushes");
    // What glows stays so in the coals.
    state.burn(0.05, &works.0);
    let FireState::Forge(mut forge) = state else {
        unreachable!()
    };
    assert_eq!(forge.heat.to_bits(), 1232_f64.to_bits());
    assert!(metal.is_soft(&forge.take().unwrap(), forge.at + 0.8));
}

/// Coal of several kinds burns as hot as its parts, by the hours that each of them lasts.
#[test]
fn coals_blend() {
    let works = Works::load();
    let mut forge = Forge::builder().build();
    forge.stoke(works.coal("charcoal"));
    assert_eq!(forge.embers, works.coal("charcoal").embers);
    forge.stoke(works.coal("charcoal"));
    assert_eq!(forge.embers, works.coal("charcoal").embers);
    forge.stoke(works.coal("coal"));
    assert_eq!((forge.embers.burns, forge.embers.rests), (1250, 725));
    // Ashes have no say in it.
    forge.fuel_hours = 0.;
    forge.stoke(works.coal("lignite"));
    assert_eq!(forge.embers, works.coal("lignite").embers);
}

/// A forge takes no iron into its crucible, and keeps a bloom in work apart from fresh ones.
#[test]
fn forges_know_iron() {
    let works = Works::load();
    let (fires, _) = works.fires();
    let click = |work: ItemStack, held: &ItemStack| {
        let forge = Forge::builder().fuel_hours(1.).work(Some(work)).build();
        let view = forge.view(true, 0., &works.0);
        fires.work_forge(view, Some(held), true, &works.0).unwrap()
    };
    let crucible = works.stack("crucible", 1);
    for code in ["iron-bits", "iron-ingot"] {
        let answer = click(crucible, &works.stack(code, 1));
        assert_eq!(answer, Err(ForgeStop::Hard), "{code}");
    }
    let blooms = |count| works.stack("iron-bloom", count);
    assert_eq!(click(blooms(1), &blooms(6)), Ok(ForgeAction::Put(3)));
    let iron = works.stack("iron-ingot", 1).item;
    let shape = works.0.smithing.refining(iron).unwrap();
    let begun = shape.beat(&shape.start()).unwrap();
    let begun = ItemStack {
        load: Some(Load::Billet(begun)),
        ..blooms(1)
    };
    assert_eq!(click(blooms(1), &begun), Err(ForgeStop::Taken));
    assert_eq!(click(begun, &blooms(1)), Err(ForgeStop::Taken));
    // A furnace counts its ore, so what differs from the first piece stays out.
    let worn = |left| ItemStack {
        durability: Some(left),
        ..works.stack("iron-nugget", 1)
    };
    let [five, one] = [5, 1].map(worn);
    let inside = Bloomery::builder().ore(Some(five)).build();
    let answer = |held| works.click(&inside, (false, true), held, false);
    let same = answer(Some(&five));
    assert_eq!(same, Some(Ok(BloomeryAction::AddOre(1))));
    let other = answer(Some(&one));
    assert_eq!(other, Some(Err(BloomeryStop::Mixed)));
    let mut forge = Forge::builder().work(Some(begun)).build();
    assert_eq!(forge.put(blooms(1), true, 0.), Err(ForgeStop::Taken));
}

/// Blooms on which hammers have come equally far lie in one stack, and a save forgets nothing
/// of that work.
#[test]
fn blooms_in_work_outlast_a_save() {
    let works = Works::load();
    let iron = works.stack("iron-ingot", 1).item;
    let shape = works.0.smithing.refining(iron).unwrap();
    let begun = shape.beat(&shape.start()).unwrap();
    let bloom = ItemStack {
        load: Some(Load::Billet(begun)),
        ..works.stack("iron-bloom", 1)
    };
    let mut bags = Inventory::default();
    for _ in 0..2 {
        assert_eq!(bags.insert(bloom, &works.0), None);
    }
    let saved = SavedInventory::from((&bags, &works.0));
    let back = saved.resolve(&works.0);
    let kept: Vec<_> = back.stacks().copied().collect();
    assert_eq!(kept, [ItemStack { count: 2, ..bloom }]);
    // A shape that no pack has any more still tells how many ingots have joined.
    let nugget = works.stack("iron-nugget", 1).item;
    let billet = Billet {
        output: nugget,
        bar: Bar::WHOLE,
        split: 42,
        struck: true,
    };
    let joined = ItemStack {
        load: Some(Load::Billet(billet)),
        ..works.stack("iron-billet", 1)
    };
    let saved = voxelith_core::SavedStack::from((joined, &works.0));
    assert_eq!(saved.resolve(&works.0), Some(joined));
    assert!(works.0.workpiece(&joined).unwrap().is_open());
}

/// A chisel breaks up one ingot at a time. A piece of several ones would lose the others.
#[test]
fn joined_ingots_are_not_broken_up() {
    let works = Works::load();
    let iron = works.stack("iron-ingot", 1).item;
    let base = works.stack("iron-anvil-base", 1).item;
    let shape = works.0.smithing.get(iron, base).unwrap();
    let mut billet = shape.start();
    for ingots in 1..=5 {
        let mut bags = Inventory::default();
        bags.craft[0] = Some(ItemStack {
            load: Some(Load::Billet(billet)),
            ..works.stack("iron-billet", 1)
        });
        bags.craft[1] = Some(works.stack("tin-bronze-chisel", 1));
        let made = bags.craft_output(&works.0).map(|it| it.count);
        assert_eq!(made, (ingots == 1).then_some(20), "{ingots}");
        billet = shape.weld(&billet).unwrap_or(billet);
    }
}

/// Every hand gets an answer from the furnace, with the reason for each refusal.
#[test]
fn a_furnace_answers_every_hand() {
    let works = Works::load();
    let empty = Bloomery::builder().build();
    let with = |code, count| works.stack(code, count);
    let cold = (false, true);
    let torch = with("torch", 1);
    let half = Bloomery {
        hours_left: 4.,
        ..works.loaded(40, 2)
    };
    let done = works.burn(
        Bloomery {
            at: 9.,
            hours_left: 1.,
            ..works.loaded(20, 1)
        },
        1.,
        1,
    );
    for (inside, held, expected) in [
        (
            empty,
            with("iron-nugget", 64),
            Ok(BloomeryAction::AddOre(64)),
        ),
        (empty, with("iron-bits", 9), Ok(BloomeryAction::AddOre(9))),
        (
            works.loaded(100, 1),
            with("iron-nugget", 64),
            Ok(BloomeryAction::AddOre(20)),
        ),
        (
            works.loaded(120, 1),
            with("iron-nugget", 64),
            Err(BloomeryStop::Full),
        ),
        (
            works.loaded(20, 1),
            with("iron-bits", 9),
            Err(BloomeryStop::Mixed),
        ),
        (empty, with("charcoal", 9), Ok(BloomeryAction::AddCoal(6))),
        (empty, with("anthracite", 2), Ok(BloomeryAction::AddCoal(2))),
        (
            works.loaded(20, 5),
            with("charcoal", 9),
            Ok(BloomeryAction::AddCoal(1)),
        ),
        (
            works.loaded(20, 5),
            with("coal", 9),
            Err(BloomeryStop::Mixed),
        ),
        // Neither of them ever gets hot enough.
        (empty, with("lignite", 1), Err(BloomeryStop::Cool)),
        (empty, with("firewood", 1), Err(BloomeryStop::Cool)),
        (empty, torch, Err(BloomeryStop::Short)),
        (works.loaded(19, 6), torch, Err(BloomeryStop::Short)),
        (
            works.loaded(20, 1),
            torch,
            Ok(BloomeryAction::Light(Lighter::Torch)),
        ),
        (half, with("iron-nugget", 1), Err(BloomeryStop::Begun)),
        (half, torch, Ok(BloomeryAction::Light(Lighter::Torch))),
        (done, torch, Err(BloomeryStop::Waiting)),
        (done, with("charcoal", 1), Err(BloomeryStop::Waiting)),
    ] {
        let answer = works.click(&inside, cold, Some(&held), false);
        assert_eq!(answer, Some(expected), "{held:?} into {inside:?}");
    }
    let bare =
        works.click(&works.loaded(20, 1), (false, false), Some(&torch), false);
    assert_eq!(bare, Some(Err(BloomeryStop::Chimney)));
    let copper = with("copper-nugget", 5);
    assert_eq!(works.click(&empty, cold, Some(&copper), false), None);
    assert_eq!(works.click(&empty, cold, None, false), None);
    assert_eq!(works.click(&half, (true, true), None, false), None);
    assert_eq!(
        works.click(&half, cold, None, false),
        Some(Ok(BloomeryAction::Unload))
    );
    // Whoever has no tongs waits until the blooms are cold.
    for (at, tongs, expected) in [
        (10., false, Err(BloomeryStop::Tongs)),
        (10., true, Ok(BloomeryAction::Take)),
        (8., false, Ok(BloomeryAction::Take)),
    ] {
        let inside = Bloomery { at, ..done };
        let answer = works.click(&inside, cold, None, tongs);
        assert_eq!(answer, Some(expected), "{at}");
    }
}

/// Twenty pieces of ore and one of coal make a bloom, whether the time passes at once or in
/// steps. Whatever is left over stays, and an early end takes nothing.
#[test]
fn furnaces_waste_nothing() {
    let works = Works::load();
    let (_, def) = works.fires();
    for (ore, coal, blooms, left) in [
        (120, 6, 6, [0, 0]),
        (119, 6, 5, [19, 1]),
        (120, 2, 2, [80, 0]),
        (20, 6, 1, [0, 5]),
    ] {
        for steps in [1, 13, 700] {
            let mut inside = works.loaded(ore, coal);
            inside.light(&def, 40.);
            assert_eq!(inside.hours_left.to_bits(), 10_f32.to_bits());
            let early = works.burn(inside, 9.9, steps);
            assert_eq!((early.ore, early.blooms), (inside.ore, None));
            let mut done = works.burn(early, 0.2, 1);
            assert!((done.at - 50.).abs() < 1e-3, "{}", done.at);
            let rest = [done.ore, done.coal];
            assert_eq!(rest.map(|it| it.map_or(0, |it| it.count)), left);
            assert_eq!(done.degrees(&def, 50.), 900);
            let taken = done.take(&def).unwrap();
            assert_eq!(taken.count, blooms);
            // Sixteen minutes later no hammer moves them any more.
            let metal = works.0.metals.of_piece(taken.item).unwrap();
            assert!(metal.is_soft(&taken, 50. + 15. / 60.));
            assert!(!metal.is_soft(&taken, 50. + 17. / 60.));
        }
    }
    // A fire that has gone out goes on where it was.
    let mut inside = works.loaded(20, 1);
    inside.light(&def, 0.);
    let mut half = works.burn(inside, 6., 1);
    half.light(&def, 100.);
    assert!((half.hours_left - 4.).abs() < 1e-4 && half.at >= 100.);
    let back: Vec<_> = half.unload().map(|it| it.count).collect();
    assert_eq!((back, half.hours_left.to_bits()), (vec![20, 1], 0));
}

/// A furnace in a save burns on while nobody is there, and a broken one gives everything back.
#[test]
fn furnaces_outlast_a_save() {
    let works = Works::load();
    let (fires, def) = works.fires();
    let mut chunk = Chunk::uniform(BlockId::AIR);
    let index = LocalIndex(77);
    fires.replace(&mut chunk, index, def.cold);
    let mut inside = works.loaded(120, 6);
    inside.light(&def, 3.);
    chunk.fires.insert(index, FireState::Bloomery(inside));
    assert!(fires.replace(&mut chunk, index, def.lit).is_empty());
    chunk.saved_time = 3.;
    let bytes = chunk.to_saved_bytes(&works.0);
    let mut back = Chunk::from_saved_bytes(&bytes, &works.0).unwrap();
    assert_eq!(back.fires, chunk.fires);
    fires.on_load(&mut back, 20., &works.0, |_, _, _| false);
    assert_eq!(back.cell(index).block, def.cold);
    let left = fires.replace(&mut back, index, BlockId::AIR);
    assert_eq!(left.len(), 1);
    assert_eq!((left[0].item, left[0].count), {
        (works.stack("iron-bloom", 1).item, 6)
    });
    // They have cooled down since the fire went out, and not only since somebody came.
    assert!((left[0].degrees(13.) - 900.).abs() < 1.);
    // Fuel that another pack does not know, or that is too cold there, puts the fire out. It
    // never turns the ore into blooms of nothing.
    for coal in [None, Some(works.stack("lignite", 6))] {
        let cold = Bloomery { coal, ..inside };
        chunk.fires.insert(index, FireState::Bloomery(cold));
        let mut chunk = chunk.clone();
        fires.on_load(&mut chunk, 20., &works.0, |_, _, _| false);
        assert_eq!(chunk.cell(index).block, def.cold);
        let FireState::Bloomery(left) = chunk.fires[&index] else {
            unreachable!()
        };
        assert_eq!((left.ore, left.coal), (inside.ore, coal));
        assert_eq!((left.blooms, left.hours_left.to_bits()), (None, 0));
    }
    chunk.fires.insert(index, FireState::Bloomery(inside));
    // Without the last hours nothing has become of the ore.
    let left = fires.replace(&mut chunk, index, BlockId::AIR);
    assert_eq!(
        left,
        [works.stack("iron-nugget", 120), works.stack("charcoal", 6)]
    );
}

/// A copper anvil is too soft for a bloom. On one of bronze it needs no shape, and gets there
/// with nothing but the three strokes of a hammer.
#[test]
fn blooms_take_a_bronze_anvil() {
    let works = Works::load();
    let content = &works.0;
    let block =
        |code: &str| content.blocks.id(&format!("base:{code}")).unwrap();
    let bloom = works.hot("iron-bloom", 900);
    let mut bags = Inventory::default();
    let soft = content.anvil(block("copper-anvil"), Some(bloom)).unwrap();
    assert_eq!(soft.piece().unwrap_err(), AnvilStop::Soft);
    let anvil = content
        .anvil(block("tin-bronze-anvil"), Some(bloom))
        .unwrap();
    let piece = anvil.piece().unwrap();
    assert!(!piece.is_open() && piece.bar() == Bar::BLOOM);
    // Copper would only bend itself.
    bags.hotbar[0] = Some(works.stack("copper-hammer", 1));
    let answer = anvil.struck_by(&bags, 0.);
    assert_eq!(answer.unwrap_err(), AnvilStop::Hammer(3));
    bags.hotbar[0] = Some(works.stack("tin-bronze-hammer", 1));
    let (_, shape, billet) = anvil.struck_by(&bags, 0.).unwrap();
    assert_eq!(shape.output, works.stack("iron-ingot", 1).item);
    assert_eq!(billet.bar, Bar::BLOOM);
    assert_eq!(anvil.struck_by(&bags, 0.5).unwrap_err(), AnvilStop::Cold);
    // Nobody makes an ingot out of an ingot.
    let iron = shape.output;
    assert!(content.smithing.of(iron).all(|it| it.output != iron));
    assert!(content.smithing.get(iron, iron).is_none());
}

/// Half an iron anvil takes five ingots, of which each has to glow like the metal that it
/// joins.
#[test]
fn ingots_join_on_the_anvil() {
    let works = Works::load();
    let content = &works.0;
    let block = content.blocks.id("base:tin-bronze-anvil").unwrap();
    let ingot = works.stack("iron-ingot", 1);
    let base = works.stack("iron-anvil-base", 1).item;
    let shape = content.smithing.get(ingot.item, base).unwrap();
    let mut metal = ItemStack {
        load: Some(Load::Billet(shape.start())),
        ..works.hot("iron-billet", 1200)
    };
    let mut bags = Inventory {
        offhand: Some(works.stack("wooden-tongs", 1)),
        ..Inventory::default()
    };
    let slot = bags.main_hand();
    assert_eq!(slot, HeldSlot::Hotbar(0));
    for (degrees, expected) in [(20, false), (740, false), (742, true)] {
        bags.hotbar[0] = Some(works.hot("iron-ingot", degrees));
        let anvil = content.anvil(block, Some(metal)).unwrap();
        let answer = anvil.used_by(&bags, 0.).unwrap();
        assert_eq!(answer.is_ok(), expected, "{degrees}: {answer:?}");
        // The crosshair has no numbers for that.
        assert!(expected || answer.unwrap_err() == AnvilStop::Apart);
    }
    for wanted in (0..4).rev() {
        let anvil = content.anvil(block, Some(metal)).unwrap();
        let Some(Ok(AnvilAction::Weld(billet))) = anvil.used_by(&bags, 0.)
        else {
            panic!("no room for another ingot");
        };
        assert_eq!(shape.wants(&billet), wanted);
        assert!(shape.fits(&billet));
        metal.load = Some(Load::Billet(billet));
        let piece = content.workpiece(&metal).unwrap();
        assert!(!piece.is_open());
        assert_eq!(piece.bar().count(), (5 - u32::from(wanted)) * Bar::INGOT);
        // A save keeps it as it is.
        let saved = voxelith_core::SavedStack::from((metal, content));
        assert_eq!(saved.resolve(content), Some(metal));
    }
    let anvil = content.anvil(block, Some(metal)).unwrap();
    let answer = anvil.used_by(&bags, 0.).unwrap();
    assert_eq!(answer.unwrap_err(), AnvilStop::Taken);
    // A tool of one ingot takes no second one.
    let head = works.stack("iron-pickaxe-head", 1).item;
    let shape = content.smithing.get(ingot.item, head).unwrap();
    assert_eq!(shape.weld(&shape.start()), None);
}
