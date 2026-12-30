use voxelith_core::{
    BlockId, CellState, Chunk, Coals, Content, FireContent, FireState, Hearth,
    HearthView, ItemStack, Lighter, LocalIndex, PitAction, PitTop, Rack,
};

use super::Shipped;

/// Build racks from the same item definitions used in live simulation.
struct Fireside(Content);

impl Fireside {
    /// Load both registries for cooking and persistence checks.
    fn load() -> Self {
        Self(Shipped::content())
    }

    /// Start with a full rack of aged food so the conversion must reset spoilage.
    fn pit(&self, fuel_hours: f32, food: &str) -> FireState {
        let mut stack = ItemStack::fresh(
            self.0.items.id(food).expect("fixture food"),
            4,
            &self.0,
        )
        .expect("registered food");
        stack.spoil = Some(120);
        FireState::Pit(Coals {
            ash: 0.,
            fuel_hours,
            top: Some(PitTop::Rack(Rack {
                stack,
                cooked_hours: 0.,
            })),
        })
    }

    /// Resolve the blocks that burn.
    fn fires(&self) -> FireContent {
        FireContent::try_from(&self.0).expect("complete fire content")
    }

    /// Put a raw vessel into one of the kiln blocks.
    fn kiln(&self, code: &str) -> CellState {
        let block = |code: &str| self.0.blocks.id(code).expect("kiln block");
        CellState {
            block: block(code),
            inner: Some(block("base:storage-vessel-raw")),
        }
    }
}

/// Cooking receives only the fraction of a long catch-up covered by fuel.
#[test]
fn pit_burn_stops_at_fuel_and_goes_out() {
    let hearth = Fireside::load();
    let mut pit = hearth.pit(0.5, "base:bolete");
    let events = pit.burn(2., &hearth.0);
    assert!(events.went_out && events.cooked);
    assert!(matches!(
        pit,
        FireState::Pit(Coals {
            // Half an hour of fuel out of the four that make a portion.
            ash: 0.125,
            fuel_hours: 0.,
            top: Some(PitTop::Rack(Rack {
                cooked_hours: 0.,
                ..
            }))
        })
    ));
    assert_eq!(pit.burn(1., &hearth.0), Default::default());
}

/// A batch converts together on the first step crossing fifteen minutes.
#[test]
fn rack_cooks_after_quarter_hour() {
    let hearth = Fireside::load();
    let mut pit = hearth.pit(1., "base:bolete");
    assert!(!pit.burn(0.24, &hearth.0).cooked);
    let raw = hearth.0.items.id("base:bolete").unwrap();
    assert!(
        matches!(pit, FireState::Pit(Coals { top: Some(PitTop::Rack(rack)), .. })
        if rack.stack.item == raw && rack.stack.spoil == Some(120))
    );
    let events = pit.burn(0.02, &hearth.0);
    assert!(events.cooked && !events.went_out);
    let fresh = ItemStack::fresh(
        hearth.0.items.id("base:roasted-bolete").unwrap(),
        4,
        &hearth.0,
    )
    .unwrap();
    assert!(
        matches!(pit, FireState::Pit(Coals { top: Some(PitTop::Rack(rack)), .. }) if rack.stack == fresh && rack.cooked_hours == 0.)
    );
}

/// A cooked batch retains its age and progress even under a long burn.
#[test]
fn cooked_rack_never_changes() {
    let hearth = Fireside::load();
    let mut pit = hearth.pit(12., "base:roasted-bolete");
    assert_eq!(pit.burn(10., &hearth.0), Default::default());
    let mut left = hearth.pit(2., "base:roasted-bolete");
    let FireState::Pit(Coals { ash, .. }) = &mut left else {
        unreachable!("a pit");
    };
    *ash = 10. / f64::from(hearth.fires().ash.hours);
    assert_eq!(pit, left);
}

/// A torch reports exhaustion once and never accumulates negative time.
#[test]
fn torch_burns_out_after_48_hours() {
    let hearth = Fireside::load();
    let mut torch = FireState::Torch { hours_left: 48. };
    assert!(!torch.burn(47.5, &hearth.0).went_out);
    assert!(torch.burn(0.5, &hearth.0).went_out);
    assert!(!torch.burn(1., &hearth.0).went_out);
    assert_eq!(torch, FireState::Torch { hours_left: 0. });
}

/// One long catch-up fires a kiln as far as many short ticks, and only once.
#[test]
fn kiln_burns_for_its_time() {
    let hearth = Fireside::load();
    let lit = |hours_left| FireState::Kiln {
        hours_left,
        logs: None,
    };
    let (mut once, mut steps) = (lit(8.), lit(8.));
    assert_eq!(once.burn(7.75, &hearth.0), Default::default());
    for _ in 0..31 {
        assert_eq!(steps.burn(0.25, &hearth.0), Default::default());
    }
    assert_eq!((once, steps), (lit(0.25), lit(0.25)));
    let events = once.burn(100., &hearth.0);
    assert!(events.went_out && !events.cooked);
    assert_eq!(once, lit(0.));
    assert!(!once.burn(1., &hearth.0).went_out);
    assert_eq!(once.food_mut().count(), 0);
}

/// The first fire takes the logs, rain keeps the time, and only the end leaves pottery.
#[test]
fn kiln_blocks_follow_the_fire() {
    let hearth = Fireside::load();
    let content = &hearth.0;
    let fires = hearth.fires();
    let [ready, lit] =
        ["base:kiln-logs", "base:kiln-lit"].map(|code| hearth.kiln(code));
    let vessel = content.blocks.id("base:storage-vessel").unwrap();
    let index = LocalIndex(99);
    let mut chunk = Chunk::uniform(BlockId::AIR);
    // Earlier stages have no clock yet.
    fires.replace(&mut chunk, index, hearth.kiln("base:kiln-sticks"));
    assert!(chunk.fires.is_empty());
    fires.replace(&mut chunk, index, ready);
    let state = |hours_left, logs| FireState::Kiln { hours_left, logs };
    assert_eq!(chunk.fires[&index], state(8., None));
    let oak = content.items.id("base:log-oak").unwrap();
    let logs = ItemStack::fresh(oak, 4, content);
    chunk.fires.insert(index, state(8., logs));
    // The same block again, for example with another neighbor, forgets nothing.
    fires.replace(&mut chunk, index, ready);
    assert_eq!(chunk.fires[&index], state(8., logs));
    fires.replace(&mut chunk, index, lit);
    assert_eq!(chunk.fires[&index], state(8., None));
    assert_eq!(chunk.cell(index), lit);
    chunk.fires.get_mut(&index).unwrap().burn(3., content);
    // Rain leaves the raw piece and the rest of the time, and so does the next fire.
    let doused = fires.extinguished(lit).unwrap();
    assert_eq!(doused, ready);
    assert_eq!(fires.kindled(doused), Some(lit));
    for cell in [doused, lit] {
        assert!(fires.replace(&mut chunk, index, cell).is_empty());
        assert_eq!(chunk.cell(index), cell);
        assert_eq!(chunk.fires[&index], state(5., None));
    }
    let fired = fires.burnt_down(lit, &content.blocks).unwrap();
    assert_eq!(fired, vessel.into());
    fires.replace(&mut chunk, index, fired);
    assert_eq!(chunk.cell(index), vessel.into());
    assert!(chunk.fires.is_empty());
    // Whatever does not burn has nothing to lose, and most of it takes no fire either.
    for cell in [ready, hearth.kiln("base:kiln-grass"), vessel.into()] {
        assert_eq!(fires.extinguished(cell), None);
        assert_eq!(fires.burnt_down(cell, &content.blocks), None);
        assert_eq!(fires.kindled(cell).is_some(), cell == ready);
    }
    assert_eq!(fires.kindled(lit), None);
    assert_eq!(
        fires.kindled(fires.pit.cold.into()),
        Some(fires.pit.lit.into())
    );
    assert_eq!(fires.kindled(fires.torch.spent.into()), None);
    for (cell, burning) in [
        (lit, Some(true)),
        (ready, Some(false)),
        (hearth.kiln("base:kiln-sticks"), None),
        (vessel.into(), None),
    ] {
        assert_eq!(fires.kiln_lit(cell.block), burning);
        assert_eq!(fires.hearth(cell.block), None);
        assert_eq!(fires.is_lit(cell.block), burning);
    }
    for (pit, burning) in [(fires.pit.cold, false), (fires.pit.lit, true)] {
        assert_eq!(fires.kiln_lit(pit), None);
        assert_eq!(fires.is_lit(pit), Some(burning));
    }
}

/// Time away from a kiln counts like time next to it, but only while it burns.
#[test]
fn kiln_burns_on_while_the_chunk_is_away() {
    let hearth = Fireside::load();
    let content = &hearth.0;
    let fires = hearth.fires();
    let vessel = content.blocks.id("base:storage-vessel").unwrap();
    let index = LocalIndex(32_767);
    let load = |code: &str, away: f64| {
        let mut chunk = Chunk::uniform(BlockId::AIR);
        fires.replace(&mut chunk, index, hearth.kiln(code));
        chunk.saved_time = 1000.;
        let bytes = chunk.to_saved_bytes(content);
        let mut chunk = Chunk::from_saved_bytes(&bytes, content).unwrap();
        fires.on_load(&mut chunk, 1000. + away, content, |_, _, _| false);
        (
            chunk.cell(index),
            chunk.fires.get(&index).map(|fire| fire.hours_left(&fires)),
        )
    };
    let lit = hearth.kiln("base:kiln-lit");
    for (away, expected) in [
        (0., (lit, Some(8.))),
        (3.5, (lit, Some(4.5))),
        (8., (vessel.into(), None)),
        (5000., (vessel.into(), None)),
        // A clock that somebody has turned back costs nothing.
        (-10., (lit, Some(8.))),
    ] {
        assert_eq!(load("base:kiln-lit", away), expected, "{away} hours");
    }
    let ready = hearth.kiln("base:kiln-logs");
    assert_eq!(load("base:kiln-logs", 5000.), (ready, Some(8.)));
}

/// A burning torch lights a pit that has fuel, and keeps its other uses.
#[test]
fn torches_light_fueled_pits() {
    let hearth = Fireside::load();
    let content = &hearth.0;
    let fires = hearth.fires();
    let stack = |code: &str| {
        ItemStack::fresh(content.items.id(code).unwrap(), 1, content).unwrap()
    };
    let torch = stack("base:torch");
    let choose = |lit, fuel, held: ItemStack| {
        let view = HearthView::builder().kind(Hearth::Pit).lit(lit).fuel(fuel);
        fires.choose(view.build(), Some(&held), &content.items)
    };
    let lit = PitAction::Light(Lighter::Torch);
    assert_eq!(choose(false, 0.5, torch), Some(lit));
    // Without fuel, and next to a fire, the torch goes on the ground as before.
    assert_eq!(choose(false, 0., torch), None);
    assert_eq!(choose(true, 0.5, torch), None);
    let spent = stack("base:torch-out");
    assert_eq!(choose(false, 0.5, spent), None);
    assert_eq!(choose(true, 0.5, spent), Some(PitAction::LightTorch));
}

/// An oil lamp lights fires like a torch, but only a torch comes out of them. Water puts it
/// out and rain does not.
#[test]
fn lamps_burn_like_torches() {
    let hearth = Fireside::load();
    let content = &hearth.0;
    let fires = hearth.fires();
    let block = |code: &str| content.blocks.id(code).unwrap();
    let stack = |code: &str| {
        ItemStack::fresh(content.items.id(code).unwrap(), 1, content).unwrap()
    };
    let choose = |lit, held: ItemStack| {
        let view = HearthView::builder().kind(Hearth::Pit).lit(lit).fuel(1.);
        fires.choose(view.build(), Some(&held), &content.items)
    };
    let light = PitAction::Light(Lighter::Torch);
    assert_eq!(choose(false, stack("base:oil-lamp")), Some(light));
    for lit in [false, true] {
        assert_eq!(choose(lit, stack("base:oil-lamp-out")), None);
    }
    assert_eq!(fires.lamps().count(), 2);
    for (code, hours, wet) in [
        ("base:torch", 48., Some("base:torch-out")),
        ("base:oil-lamp", 192., None),
    ] {
        let out = block(&format!("{code}-out"));
        let cell = CellState::from(block(code));
        assert_eq!(fires.extinguished(cell), Some(out.into()), "{code}");
        assert_eq!(fires.burnt_down(cell, &content.blocks), Some(out.into()));
        assert_eq!(fires.doused(cell), wet.map(|code| block(code).into()));
        assert_eq!(fires.drenched(cell.block), out);
        assert_eq!(fires.drenched(out), out);
        let mut chunk = Chunk::uniform(BlockId::AIR);
        fires.replace(&mut chunk, LocalIndex(9), cell);
        let state = FireState::Torch { hours_left: hours };
        assert_eq!(chunk.fires.get(&LocalIndex(9)), Some(&state));
        fires.replace(&mut chunk, LocalIndex(9), out);
        assert!(chunk.fires.is_empty());
    }
    // Only the empty lamp can lie in water, or it would shine there.
    let water = block("base:water-fresh").into();
    let placed = |code| content.blocks.placed(water, block(code));
    assert_eq!(placed("base:oil-lamp"), None);
    assert_eq!(placed("base:torch-out"), None);
    assert!(placed("base:oil-lamp-out").is_some());
}

/// Time away from a lamp counts to the hour, however often its chunk is saved.
#[test]
fn a_lamp_burns_on_while_the_chunk_is_away() {
    let hearth = Fireside::load();
    let content = &hearth.0;
    let fires = hearth.fires();
    let index = LocalIndex(77);
    let mut chunk = Chunk::uniform(BlockId::AIR);
    fires.replace(&mut chunk, index, fires.lamp.unwrap().lit);
    chunk.saved_time = 1000.;
    for (now, left) in
        [(1047.5, Some(144.5)), (1100., Some(92.)), (1192., None)]
    {
        let bytes = chunk.to_saved_bytes(content);
        chunk = Chunk::from_saved_bytes(&bytes, content).unwrap();
        fires.on_load(&mut chunk, now, content, |_, _, _| false);
        chunk.saved_time = now;
        let fire = chunk.fires.get(&index);
        assert_eq!(fire.map(|it| it.hours_left(&fires)), left, "{now}");
    }
    assert_eq!(chunk.get(index), fires.lamp.unwrap().spent);
}

/// Persist exact time and stable item codes even when the runtime order changes.
#[test]
fn chunk_fires_roundtrip() {
    let hearth = Fireside::load();
    let content = &hearth.0;
    let mut chunk = Chunk::uniform(BlockId::AIR);
    chunk.saved_time = 123.456;
    let mut pit = hearth.pit(3., "base:bolete");
    pit.burn(0.125, content);
    for (index, code, state) in [
        (LocalIndex(23), "base:fire-pit-lit", pit),
        (
            LocalIndex(42),
            "base:torch",
            FireState::Torch { hours_left: 34.5 },
        ),
    ] {
        chunk.set_edited(index, content.blocks.id(code).unwrap());
        chunk.fires.insert(index, state);
    }
    // The chunk compatibility suite checks the format version independently.
    let bytes = chunk.to_saved_bytes(content);
    let restored = Chunk::from_saved_bytes(&bytes, content).unwrap();
    assert_eq!(restored.fires, chunk.fires);
    assert_eq!(restored.saved_time.to_bits(), chunk.saved_time.to_bits());
    let mut codes = content.items.codes();
    let prefix = content
        .items
        .iter()
        .take_while(|(_, item)| item.block.is_some())
        .count();
    codes[prefix..].reverse();
    let other = content.reordered(&content.blocks.codes(), &codes).unwrap();
    let mut restored = Chunk::from_saved_bytes(&bytes, &other).unwrap();
    let raw = other.items.id("base:bolete").unwrap();
    assert_ne!(Some(raw), content.items.id("base:bolete"));
    assert!(
        matches!(restored.fires[&LocalIndex(23)], FireState::Pit(Coals { top: Some(PitTop::Rack(rack)), .. }) if rack.stack.item == raw)
    );
    assert_eq!(
        other.items.def(raw).unwrap().heat.cooks_into,
        other.items.id("base:roasted-bolete")
    );
    restored.set_edited(LocalIndex(23), BlockId::AIR);
    assert!(!restored.fires.contains_key(&LocalIndex(23)));
}

/// A saved fire has to go with its block, or an oven would burn for ever.
#[test]
fn a_fire_belongs_to_its_block() {
    let hearth = Fireside::load();
    let content = &hearth.0;
    let oven = |fuel_hours, heat| FireState::Oven {
        coals: Coals {
            fuel_hours,
            top: None,
            ash: 0.,
        },
        heat,
    };
    for (code, state, fits) in [
        ("oven-lit", oven(1., 0.5), true),
        ("oven", oven(1., 0.), true),
        ("oven-lit", oven(0., 0.5), false),
        ("oven", oven(2., 0.5), false),
        ("oven-lit", hearth.pit(1., "base:bolete"), false),
        ("fire-pit-lit", oven(1., 0.), false),
        ("fire-pit-lit", hearth.pit(0., "base:bolete"), false),
        ("oven", oven(2., 0.001), false),
        ("torch", hearth.pit(1., "base:bolete"), false),
        ("torch", FireState::Torch { hours_left: 1. }, true),
        ("oil-lamp", FireState::Torch { hours_left: 1. }, true),
        ("oil-lamp-out", FireState::Torch { hours_left: 1. }, false),
        ("granite", FireState::Torch { hours_left: 1. }, false),
        (
            "torch",
            FireState::Kiln {
                hours_left: 1.,
                logs: None,
            },
            false,
        ),
    ] {
        let mut chunk = Chunk::uniform(BlockId::AIR);
        let block = content.blocks.id(&format!("base:{code}")).unwrap();
        chunk.set_edited(LocalIndex(5), block);
        chunk.fires.insert(LocalIndex(5), state);
        let bytes = chunk.to_saved_bytes(content);
        let loaded = Chunk::from_saved_bytes(&bytes, content);
        assert_eq!(loaded.is_ok(), fits, "{code} {state:?}");
    }
}

/// An oven gets hot before it bakes, and then needs half the fuel of a pit. Many short steps
/// end like a long one, also when the fuel runs out on the way.
#[test]
fn an_oven_bakes_once_it_is_hot() {
    let hearth = Fireside::load();
    let fires = hearth.fires();
    let item = |code: &str| hearth.0.items.id(code).unwrap();
    let dough = ItemStack::fresh(item("base:dough"), 12, &hearth.0).unwrap();
    let oven = |fuel_hours| FireState::Oven {
        coals: Coals {
            fuel_hours,
            top: Some(PitTop::Rack(Rack {
                stack: dough,
                cooked_hours: 0.,
            })),
            ash: 0.,
        },
        heat: 0.,
    };
    let rack = |fire: &FireState| match fire.top() {
        Some(PitTop::Rack(rack)) => *rack,
        top => unreachable!("no rack but {top:?}"),
    };
    let mut fire = oven(4.);
    assert!(!fire.burn(0.25, &hearth.0).cooked);
    assert_eq!(
        (fire.heat_percent(&fires), rack(&fire).cooked_hours),
        (Some(50), 0.)
    );
    assert!(!fire.burn(0.5, &hearth.0).cooked);
    assert_eq!(fire.heat_percent(&fires), Some(100));
    assert!((rack(&fire).cooked_hours - 0.25).abs() < 1e-6);
    assert!(fire.burn(0.25, &hearth.0).cooked);
    let bread = rack(&fire).stack;
    assert_eq!((bread.item, bread.count), (item("base:bread"), 12));
    // One hour of fire cost half an hour of fuel. The next batch needs no more preheating.
    let FireState::Oven {
        coals: Coals {
            fuel_hours, top, ..
        },
        ..
    } = &mut fire
    else {
        unreachable!("an oven");
    };
    assert!((*fuel_hours - 3.5).abs() < 1e-6);
    *top = oven(0.).top().copied();
    assert!(fire.burn(0.5, &hearth.0).cooked);

    for fuel in [4., 0.5, 0.4, 0.2] {
        let (mut once, mut steps) = (oven(fuel), oven(fuel));
        once.burn(1.5, &hearth.0);
        for _ in 0..900 {
            steps.burn(1. / 600., &hearth.0);
        }
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-3, "{fuel}");
        near(once.hours_left(&fires), steps.hours_left(&fires));
        assert_eq!(
            once.heat_percent(&fires),
            steps.heat_percent(&fires),
            "{fuel}"
        );
        let [a, b] = [&once, &steps].map(rack);
        assert_eq!(a.stack, b.stack, "{fuel}");
        near(a.cooked_hours as f32, b.cooked_hours as f32);
        // An oven that went out is cold again.
        let out = once.hours_left(&fires) <= 0.;
        assert_eq!(once.heat_percent(&fires), Some(if out { 0 } else { 100 }));
        assert_eq!(a.stack.item == item("base:bread"), fuel >= 0.5);
    }
    // A pit bakes no bread, whatever it burns.
    assert_eq!(
        Hearth::Pit.product(hearth.0.items.def(dough.item).unwrap()),
        None
    );
}

/// Four hours of fuel make a handful of ash, and nobody gets more than the pit holds.
#[test]
fn fires_leave_ash() {
    let hearth = Fireside::load();
    let burnt = |hours| {
        let mut pit = hearth.pit(100., "base:bolete");
        for _ in 0..hours * 60 {
            pit.burn(1. / 60., &hearth.0);
        }
        pit.ash()
    };
    assert_eq!([3, 4, 8].map(burnt), [0, 1, 2]);
    assert_eq!(burnt(90), 8);
    // Only an empty hand at a cold hearth gets it.
    let fires = hearth.fires();
    let view = |lit, ash| {
        HearthView::builder()
            .kind(Hearth::Pit)
            .lit(lit)
            .fuel(1.)
            .ash(ash)
            .build()
    };
    let act = |view| fires.choose(view, None, &hearth.0.items);
    assert_eq!(act(view(false, 1)), Some(PitAction::TakeAsh));
    assert_eq!(act(view(false, 0)), None);
    assert_eq!(act(view(true, 1)), None);
}

/// The short ticks of a server leave exactly as much ash as one long absence.
#[test]
fn ticks_and_absence_leave_the_same_ash() {
    let hearth = Fireside::load();
    let fires = hearth.fires();
    let pit = FireState::Pit(Coals {
        fuel_hours: 4.,
        top: None,
        ash: 4.,
    });
    let oven = FireState::Oven {
        coals: Coals {
            fuel_hours: 12.,
            top: None,
            ash: 0.,
        },
        heat: 0.,
    };
    for (fire, ash) in [(pit, 5), (oven, 3)] {
        let (mut once, mut steps) = (fire, fire);
        once.burn(48., &hearth.0);
        // 50 ms of a day with 48 minutes, corrected like on the server.
        let (tick, mut error) = (0.05 / 120., 0.);
        while steps.hours_left(&fires) > 0. {
            let before = steps.hours_left(&fires);
            let due = tick + error;
            steps.burn(due as f32, &hearth.0);
            error = due - f64::from(before - steps.hours_left(&fires));
        }
        assert_eq!((once.ash(), steps.ash()), (ash, ash), "{fire:?}");
    }
}
