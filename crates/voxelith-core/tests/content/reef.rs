//! Rock, corals, shells and starfish of the reefs in the bundled pack.
use voxelith_core::{
    BlockModel, BlockSupport, Content, DropEntry, ShapeBox, ToolKind, WaterUse,
};

use super::Fixtures;

impl Fixtures {
    /// The rock of a reef, which carries everything that grows there.
    pub(super) const REEF_ROCKS: [&'static str; 3] =
        ["reef-rock-gray", "reef-rock-rose", "reef-rock-olive"];

    /// Every coral, sponge and anemone, and whether it follows the current.
    const CORALS: [(&'static str, bool); 15] = [
        ("coral-staghorn-tan", false),
        ("coral-staghorn-blue", false),
        ("coral-table", false),
        ("coral-brain-olive", false),
        ("coral-brain-rust", false),
        ("coral-lettuce", false),
        ("coral-leather", false),
        ("sponge-tube-yellow", false),
        ("sponge-tube-purple", false),
        ("sponge-barrel", false),
        ("coral-fan-violet", true),
        ("coral-fan-gold", true),
        ("coral-fan-red", true),
        ("sea-whip", true),
        ("anemone", true),
    ];

    /// Require exactly one guaranteed drop of an item.
    pub(super) fn assert_drops(content: &Content, code: &str, item: &str) {
        let Content { blocks, items, .. } = content;
        let block = blocks.id(&format!("base:{code}")).expect(code);
        let item = items.id(&format!("base:{item}")).expect(item);
        let drops = &blocks.def(block).expect("registered").mining.drops;
        assert_eq!(*drops, [DropEntry::one(item)], "{code}");
    }
}

/// Corals come off by hand, stand on the rock of a reef in water, and only soft ones move.
#[test]
fn corals_can_be_collected() {
    let content = Fixtures::bundled();
    let blocks = &content.blocks;
    let id = |code: &str| blocks.id(&format!("base:{code}")).expect(code);
    let mut ground: Vec<_> = Fixtures::REEF_ROCKS.map(id).into();
    ground.push(id("reef-pedestal"));
    for (code, sways) in Fixtures::CORALS {
        let coral = blocks.def(id(code)).unwrap();
        assert_eq!(
            (coral.water, coral.plant.as_ref().is_some_and(|it| it.sways)),
            (WaterUse::Needs, sways)
        );
        assert!(!coral.solid && !coral.replaceable, "{code}");
        assert_eq!(
            (coral.mining.hardness, coral.mining.tool),
            (0.3, None),
            "{code}"
        );
        let support = BlockSupport::BelowAny(ground.clone().into());
        assert_eq!(coral.support, Some(support), "{code}");
        assert_eq!(coral.art.models.len(), 3, "{code}");
        // Each card is stored again for every coral in view.
        let cards = |BlockModel(cards): &BlockModel| cards.len();
        assert!(
            coral.art.models.iter().map(cards).all(|n| n <= 30),
            "{code}"
        );
        Fixtures::assert_drops(&content, code, code);
    }
}

/// The rock is a building material, and its pedestals fall back into it.
#[test]
fn reef_rock_can_be_mined() {
    let content = Fixtures::bundled();
    let blocks = &content.blocks;
    let id = |code: &str| blocks.id(&format!("base:{code}")).expect(code);
    for code in Fixtures::REEF_ROCKS {
        let rock = blocks.def(id(code)).unwrap();
        assert!(rock.solid && rock.shape.is_full(), "{code}");
        assert_eq!(
            (rock.mining.tool, rock.mining.tier),
            (Some(ToolKind::Pickaxe), 1)
        );
        Fixtures::assert_drops(&content, code, code);
    }
    Fixtures::assert_drops(&content, "sand-coral", "sand-coral");
    let pedestal = blocks.def(id("reef-pedestal")).unwrap();
    assert!(pedestal.solid && pedestal.no_item && pedestal.plant.is_none());
    assert_eq!(pedestal.water, WaterUse::Needs);
    let ground = Fixtures::REEF_ROCKS.map(id);
    let support = BlockSupport::BelowAny(Box::new(ground));
    assert_eq!(pedestal.support, Some(support));
    // Its top reaches the next cell, where a coral stands.
    let top = |part: &ShapeBox| part.max[1];
    assert_eq!(pedestal.shape.boxes().iter().map(top).max(), Some(16));
    Fixtures::assert_drops(&content, "reef-pedestal", "reef-rock-gray");
}

/// Shells lie on dry and on wet sand, and starfish never leave the water.
#[test]
fn shells_can_be_collected() {
    let content = Fixtures::bundled();
    let blocks = &content.blocks;
    for (code, water) in [
        ("seashell-scallop", WaterUse::Holds),
        ("seashell-conch", WaterUse::Holds),
        ("seashell-cockle", WaterUse::Holds),
        ("starfish", WaterUse::Needs),
    ] {
        let id = blocks.id(&format!("base:{code}")).expect(code);
        let shell = blocks.def(id).unwrap();
        assert_eq!(
            (shell.water, shell.plant.as_ref().is_some_and(|it| it.sways)),
            (water, false),
            "{code}"
        );
        assert!(!shell.solid && shell.replaceable, "{code}");
        assert_eq!(shell.mining.hardness, 0., "{code}");
        // Winter covers a beach with everything on it.
        assert!(shell.buriable(), "{code}");
        Fixtures::assert_drops(&content, code, code);
    }
}
