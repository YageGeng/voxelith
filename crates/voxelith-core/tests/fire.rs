use std::path::Path;

use voxelith_core::{
    BlockId, BlockRegistry, CellState, Chunk, Content, FireContent, FireState,
    ItemStack, Lighter, LocalIndex, PitAction, PitTop, Rack,
};

/// Build racks from the same item definitions used in live simulation.
struct Hearth(Content);

impl Hearth {
    /// Load both registries for cooking and persistence checks.
    fn load() -> Self {
        Self(
            Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
                .expect("base content"),
        )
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
        FireState::Pit {
            fuel_hours,
            top: Some(PitTop::Rack(Rack {
                stack,
                cooked_hours: 0.,
            })),
        }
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
    let hearth = Hearth::load();
    let mut pit = hearth.pit(0.5, "base:bolete");
    let events = pit.burn(2., &hearth.0);
    assert!(events.went_out && events.cooked);
    assert!(matches!(
        pit,
        FireState::Pit {
            fuel_hours: 0.,
            top: Some(PitTop::Rack(Rack {
                cooked_hours: 0.,
                ..
            }))
        }
    ));
    assert_eq!(pit.burn(1., &hearth.0), Default::default());
}

/// A batch converts together on the first step crossing fifteen minutes.
#[test]
fn rack_cooks_after_quarter_hour() {
    let hearth = Hearth::load();
    let mut pit = hearth.pit(1., "base:bolete");
    assert!(!pit.burn(0.24, &hearth.0).cooked);
    let raw = hearth.0.items.id("base:bolete").unwrap();
    assert!(
        matches!(pit, FireState::Pit { top: Some(PitTop::Rack(rack)), .. }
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
        matches!(pit, FireState::Pit { top: Some(PitTop::Rack(rack)), .. } if rack.stack == fresh && rack.cooked_hours == 0.)
    );
}

/// A cooked batch retains its age and progress even under a long burn.
#[test]
fn cooked_rack_never_changes() {
    let hearth = Hearth::load();
    let mut pit = hearth.pit(12., "base:roasted-bolete");
    assert_eq!(pit.burn(10., &hearth.0), Default::default());
    assert_eq!(pit, hearth.pit(2., "base:roasted-bolete"));
}

/// A torch reports exhaustion once and never accumulates negative time.
#[test]
fn torch_burns_out_after_48_hours() {
    let hearth = Hearth::load();
    let mut torch = FireState::Torch {
        hours_left: FireState::TORCH_HOURS,
    };
    assert!(!torch.burn(47.5, &hearth.0).went_out);
    assert!(torch.burn(0.5, &hearth.0).went_out);
    assert!(!torch.burn(1., &hearth.0).went_out);
    assert_eq!(torch, FireState::Torch { hours_left: 0. });
}

/// One long catch-up fires a kiln as far as many short ticks, and only once.
#[test]
fn kiln_burns_for_its_time() {
    let hearth = Hearth::load();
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
    let hearth = Hearth::load();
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
    assert_eq!(fires.kindled(fires.pit.into()), Some(fires.lit.into()));
    assert_eq!(fires.kindled(fires.spent.into()), None);
    for (cell, burning) in [
        (lit, Some(true)),
        (ready, Some(false)),
        (hearth.kiln("base:kiln-sticks"), None),
        (vessel.into(), None),
    ] {
        assert_eq!(fires.kiln_lit(cell.block), burning);
        assert_eq!(fires.pit_lit(cell.block), None);
        assert_eq!(fires.is_lit(cell.block), burning);
    }
    for (pit, burning) in [(fires.pit, false), (fires.lit, true)] {
        assert_eq!(fires.kiln_lit(pit), None);
        assert_eq!(fires.is_lit(pit), Some(burning));
    }
}

/// Time away from a kiln counts like time next to it, but only while it burns.
#[test]
fn kiln_burns_on_while_the_chunk_is_away() {
    let hearth = Hearth::load();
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
            chunk.fires.get(&index).map(FireState::hours_left),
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
    let hearth = Hearth::load();
    let content = &hearth.0;
    let fires = hearth.fires();
    let stack = |code: &str| {
        ItemStack::fresh(content.items.id(code).unwrap(), 1, content).unwrap()
    };
    let torch = stack("base:torch");
    let choose = |lit, fuel, held: ItemStack| {
        fires.choose(lit, fuel, None, Some(&held), &content.items)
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

/// Persist exact time and stable item codes even when the runtime order changes.
#[test]
fn chunk_fires_roundtrip() {
    let hearth = Hearth::load();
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
        matches!(restored.fires[&LocalIndex(23)], FireState::Pit { top: Some(PitTop::Rack(rack)), .. } if rack.stack.item == raw)
    );
    assert_eq!(
        other.items.def(raw).unwrap().cooks_into,
        other.items.id("base:roasted-bolete")
    );
    restored.set_edited(LocalIndex(23), BlockId::AIR);
    assert!(!restored.fires.contains_key(&LocalIndex(23)));
}
