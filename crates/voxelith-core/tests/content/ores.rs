//! What the ores of the shipped pack hold, and what it takes to get it out.
use voxelith_core::{BlockDef, GameMode};

use crate::Fixtures;

/// Every grade holds a fixed count, crystals drop two chunks, and tin, silver and gold are
/// scarcer than the rest. The tier of the pickaxe is the same in every rock.
#[test]
fn ores_hold_fixed_counts() {
    const COMMON: [u16; 4] = [3, 4, 6, 9];
    const SCARCE: [u16; 4] = [2, 2, 3, 5];
    let content = Fixtures::bundled();
    let mut seen = 0;
    for (ore, item, tier, counts, rocks) in [
        (
            "native-copper",
            "copper-nugget",
            2,
            COMMON,
            &["granite", "basalt", "andesite"][..],
        ),
        (
            "malachite",
            "copper-nugget",
            2,
            COMMON,
            &["limestone", "sandstone"],
        ),
        (
            "cassiterite",
            "tin-nugget",
            2,
            SCARCE,
            &["granite", "quartz-vein"],
        ),
        (
            "sphalerite",
            "zinc-nugget",
            2,
            COMMON,
            &["sandstone", "limestone", "slate"],
        ),
        (
            "bismuthinite",
            "bismuth-nugget",
            2,
            COMMON,
            &["slate", "basalt", "andesite"],
        ),
        ("silver", "silver-nugget", 2, SCARCE, &["quartz-vein"]),
        ("gold", "gold-nugget", 2, SCARCE, &["quartz-vein"]),
        (
            "hematite",
            "iron-nugget",
            3,
            COMMON,
            &["sandstone", "limestone"],
        ),
        ("magnetite", "iron-nugget", 3, COMMON, &["slate", "granite"]),
        ("lignite", "lignite", 3, COMMON, &["sandstone", "limestone"]),
        ("coal", "coal", 4, COMMON, &["sandstone", "limestone"]),
        (
            "anthracite",
            "anthracite",
            4,
            COMMON,
            &["sandstone", "limestone", "slate"],
        ),
    ] {
        let grades = ["poor", "medium", "rich", "bountiful"];
        for (grade, whole) in grades.into_iter().zip(counts) {
            for rock in rocks {
                for (look, count) in [("", whole), ("crystal-", 2 * whole)] {
                    let code = format!("base:ore-{ore}-{grade}-{look}{rock}");
                    let def = Fixtures::block(&content.blocks, &code);
                    let [drop] = &def.mining.drops[..] else {
                        panic!("{code} has one drop");
                    };
                    let id = |code: &str| {
                        content.items.id(&format!("base:{code}")).expect(code)
                    };
                    // Nobody has to crush coal.
                    let chunk = (ore != item)
                        .then(|| id(&format!("chunk-{ore}-{grade}")));
                    let pieces = chunk.map_or(count, |_| count / whole);
                    assert_eq!(
                        (drop.item, &drop.count),
                        (chunk.unwrap_or(id(item)), &(pieces..=pieces))
                    );
                    if let Some(chunk) = chunk {
                        let def = content.items.def(chunk).unwrap();
                        assert_eq!(def.crushes, Some((id(item), whole)));
                    }
                    assert_eq!(drop.chance, 1., "{code}");
                    assert_eq!(def.mining.tier, tier, "{code}");
                    assert!(def.no_item && def.solid && def.cellar_wall);
                    seen += 1;
                }
            }
        }
    }
    // The minerals for bricks have no grades, and break into powder only at a stone.
    for (ore, tier) in [("bauxite", 2), ("olivine", 3), ("ilmenite", 4)] {
        let code = format!("base:ore-{ore}");
        let def = Fixtures::block(&content.blocks, &code);
        let chunk = content.items.id(&format!("base:chunk-{ore}")).unwrap();
        let [drop] = &def.mining.drops[..] else {
            panic!("{code} has one drop");
        };
        assert_eq!((drop.item, &drop.count), (chunk, &(2..=2)));
        assert_eq!((def.mining.tier, drop.chance), (tier, 1.));
        assert_eq!(content.items.def(chunk).unwrap().crushes, None);
        seen += 1;
    }
    let is_ore = |def: &BlockDef| {
        def.code.starts_with("base:ore-")
            && !def.code.starts_with("base:ore-stones-")
    };
    let all = content.blocks.iter().filter(|(_, def)| is_ore(def)).count();
    assert_eq!(seen, all);
}

/// A stone pickaxe breaks nothing but quartz. Everything else in the rock has to wait.
#[test]
fn stone_only_breaks_the_softest_ores() {
    let content = Fixtures::bundled();
    let pickaxe = Fixtures::item(&content.items, "base:stone-pickaxe");
    for (code, breaks) in [
        ("ore-lignite-poor-sandstone", false),
        ("quartz-vein-crystal", true),
        ("ore-native-copper-poor-granite", false),
        ("ore-magnetite-poor-slate", false),
    ] {
        let def = Fixtures::block(&content.blocks, &format!("base:{code}"));
        let time = def.mining_seconds(Some(pickaxe), GameMode::Survival);
        assert_eq!(time.is_some(), breaks, "{code}");
        assert!(def.mining_seconds(None, GameMode::Survival).is_none());
    }
    // Loose stones need no tool, and hold one to three nuggets.
    for (id, def) in content.blocks.iter() {
        if def.code.starts_with("base:ore-stones-") {
            let time = def.mining_seconds(None, GameMode::Survival);
            assert_eq!(time, Some(0.), "{}", def.code);
            assert_eq!(def.mining.drops[0].count, 1..=3, "{}", def.code);
            let item = Fixtures::item(&content.items, &def.code);
            let tag = content.items.tag("ore-stones").unwrap();
            assert!(item.tags.contains(&tag) && item.block == Some(id));
        }
    }
}
