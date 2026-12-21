use std::path::Path;

use voxelith_core::{
    BlockId, BlockRegistry, Chunk, Content, FireState, ItemStack, LocalIndex,
    Rack,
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
            rack: Some(Rack {
                stack,
                cooked_hours: 0.,
            }),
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
            rack: Some(Rack {
                cooked_hours: 0.,
                ..
            })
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
    assert!(matches!(pit, FireState::Pit { rack: Some(rack), .. }
        if rack.stack.item == raw && rack.stack.spoil == Some(120)));
    let events = pit.burn(0.02, &hearth.0);
    assert!(events.cooked && !events.went_out);
    let fresh = ItemStack::fresh(
        hearth.0.items.id("base:roasted-bolete").unwrap(),
        4,
        &hearth.0,
    )
    .unwrap();
    assert!(
        matches!(pit, FireState::Pit { rack: Some(rack), .. } if rack.stack == fresh && rack.cooked_hours == 0.)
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
    // The shared version includes the world catalog header.
    assert_eq!(Chunk::SAVE_FORMAT, 9);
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
        matches!(restored.fires[&LocalIndex(23)], FireState::Pit { rack: Some(rack), .. } if rack.stack.item == raw)
    );
    assert_eq!(
        other.items.def(raw).unwrap().cooks_into,
        other.items.id("base:roasted-bolete")
    );
    restored.set_edited(LocalIndex(23), BlockId::AIR);
    assert!(!restored.fires.contains_key(&LocalIndex(23)));
}
