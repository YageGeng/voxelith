//! Anvils, the shapes for them, and the metal on them in saved chunks.
use std::collections::HashMap;

use serde_json::{Value, json};
use voxelith_core::{
    Bar, Billet, BlockId, BlockRole, CellNote, Chunk, CodecError, Content,
    Facing, FireState, Forge, HammerBlow, HammerMode, Hot, Ingredient,
    Inventory, ItemId, ItemStack, Load, LocalIndex, Quality, Step, Way, Ways,
};

use super::Fixtures;

impl Fixtures {
    /// Where the only anvil of a saved chunk stands.
    const ANVIL: LocalIndex = LocalIndex(4242);

    /// Add an anvil, a metal and one shape for it to the pack of stone.
    fn smithy() -> tempfile::TempDir {
        let dir = Self::crafting();
        Self::write_block(&dir, "anvil", Self::anvil());
        for code in ["ingot", "bits", "nugget", "blade"] {
            let item = json!({"code": code, "texture": "rock"});
            Self::write(&dir, &format!("items/{code}"), item);
        }
        let billet =
            json!({"code": "billet", "texture": "rock", "max_stack": 1});
        Self::write(&dir, "items/billet", billet);
        Self::write(
            &dir,
            "metals/metal",
            json!({"ingot": "ingot", "bits": "bits", "billet": "billet",
                   "melts": 1000, "anvil": 2,
                   "smelts": {"nugget": 5, "bits": 5, "ingot": 100}}),
        );
        Self::write(&dir, "smithing/blade", Self::blade());
        dir
    }

    /// The fields of a valid anvil.
    fn anvil() -> Value {
        json!({"solid": true, "craft": {"anvil": 2},
               "shape": {"boxes": [[4, 0, 6, 12, 8, 10], [0, 8, 4, 16, 12, 12]]},
               "textures": {"all": "rock"}})
    }

    /// A shape with two layers, the upper one on a part of the lower one.
    fn blade() -> Value {
        let layer = |row: &str| {
            let mut rows = vec!["................".to_owned(); Bar::ROWS];
            *rows.get_mut(3).expect("a row") = row.into();
            rows
        };
        json!({"outputs": {"ingot": "blade"}, "count": 2,
               "layers": [layer(".########......."), layer("...####.........")]})
    }

    /// Save a chunk with nothing but this on its anvil, and load it again.
    fn reload(
        content: &Content,
        block: BlockId,
        stack: ItemStack,
    ) -> Result<Option<ItemStack>, CodecError> {
        let mut chunk = Chunk::uniform(BlockId::AIR);
        chunk.set_edited(Self::ANVIL, block);
        chunk.notes.insert(Self::ANVIL, CellNote::Anvil(stack));
        let bytes = chunk.to_saved_bytes(content);
        let chunk = Chunk::from_saved_bytes(&bytes, content)?;
        Ok(chunk.anvil(Self::ANVIL).copied())
    }
}

/// Shapes and anvils follow the server's order and its smaller tables.
#[test]
fn shapes_follow_negotiated_ids() {
    let dir = Fixtures::smithy();
    let local = Content::load(dir.path()).unwrap();
    let mut items = local.items.codes();
    // The items of blocks always come first.
    items[2..].reverse();
    let turned = local.reordered(&local.blocks.codes(), &items).unwrap();
    for content in [&local, &turned] {
        let id = |code: &str| content.items.id(code).unwrap();
        let [ingot, blade, bits] =
            ["test:ingot", "test:blade", "test:bits"].map(id);
        let shape = content.smithing.get(ingot, blade).unwrap();
        assert_eq!((shape.count, shape.goal.count()), (2, 12));
        assert_eq!(shape.goal.height((4, 3)), 2);
        assert_eq!(shape.goal.height((1, 3)), 1);
        assert_eq!(shape.goal.height((0, 3)), 0);
        assert_eq!(content.smithing.of(ingot).count(), 1);
        assert_eq!(content.smithing.of(bits).count(), 0);
        // An ingot is worth twenty bits, and only whole ones come back.
        let metal = content.metals.get(ingot).unwrap();
        for (voxels, bits) in [(0, 0), (2, 0), (3, 1), (8, 3), (42, 20)] {
            assert_eq!(metal.scrap(voxels), bits, "{voxels}");
        }
        let anvil = content.blocks.id("test:anvil").unwrap();
        let anvil = content.blocks.def(anvil).unwrap();
        assert_eq!((anvil.anvil(), anvil.working_face()), (Some(2), 12));
    }
    items.retain(|code| code != "test:blade");
    let less = local.reordered(&local.blocks.codes(), &items).unwrap();
    assert!(less.smithing.all().is_empty());
}

/// Each mistake in a shape names its field.
#[test]
fn shape_files_are_checked() {
    let dir = Fixtures::smithy();
    let empty = "................";
    let rows = |filled: &[(usize, &str)]| {
        let mut rows = vec![empty.to_owned(); Bar::ROWS];
        for &(at, row) in filled {
            rows[at] = row.to_owned();
        }
        rows
    };
    let full = vec!["################"; Bar::ROWS];
    let low = rows(&[(3, ".########.......")]);
    let whole = rows(&[3, 4, 5].map(|at| (at, ".....#######....")));
    for (field, value, expected) in [
        ("outputs", json!({}), "outputs"),
        ("outputs", json!({"nothing": "blade"}), "outputs.nothing"),
        // The item exists, but it is no ingot.
        ("outputs", json!({"bits": "blade"}), "outputs.bits"),
        ("outputs", json!({"ingot": "nothing"}), "outputs.ingot"),
        ("count", json!(0), "count"),
        ("count", json!(65), "count"),
        ("layers", json!([]), "layers"),
        ("layers", json!([low, low, low, low]), "layers"),
        ("layers", json!([rows(&[])]), "layers"),
        ("layers", json!([full]), "layers"),
        ("layers", json!([low[..7]]), "layers[0]"),
        ("layers", json!([rows(&[(2, "#")])]), "layers[0]"),
        (
            "layers",
            json!([low, rows(&[(2, "....x...........")])]),
            "layers[1]",
        ),
        // Two parts that touch each other at a corner only.
        (
            "layers",
            json!([rows(&[(2, "#..............."), (3, ".#..............")])]),
            "layers",
        ),
        // The upper layer sticks out into the air.
        (
            "layers",
            json!([low, rows(&[(3, "#...............")])]),
            "layers",
        ),
        // Nobody could begin with the shape of a new ingot, so nobody could end with it.
        ("layers", json!([whole, whole]), "layers"),
        ("height", json!(2), "height"),
    ] {
        Fixtures::write(&dir, "smithing/blade", Fixtures::blade());
        Fixtures::change(&dir, "smithing/blade", field, value);
        Fixtures::rejected(&dir, "smithing/blade", expected, &[]);
    }
    // The finished piece names the shape, so an ingot becomes it in one way only.
    Fixtures::write(&dir, "smithing/blade", Fixtures::blade());
    Fixtures::write(&dir, "smithing/other", Fixtures::blade());
    Fixtures::rejected(&dir, "smithing/other", "outputs.ingot", &[]);
}

/// No way through the crucible makes metal out of nothing or loses a part of it.
#[test]
fn metals_add_up() {
    let dir = Fixtures::smithy();
    let smelts = |nugget: u16, bits: u16, ingot: u16| json!({"nugget": nugget, "bits": bits, "ingot": ingot});
    for (field, value, expected) in [
        ("billet", json!("bits"), "ingot"),
        ("bits", json!("ingot"), "ingot"),
        ("smelts", json!({"nugget": 5, "ingot": 100}), "smelts"),
        ("smelts", json!({"nugget": 5, "bits": 5}), "smelts"),
        ("smelts", smelts(5, 5, 90), "smelts"),
        ("smelts", smelts(7, 5, 100), "smelts"),
        ("smelts", smelts(5, 30, 100), "smelts"),
    ] {
        let dir = Fixtures::smithy();
        let single = json!({"code": "bits", "texture": "rock", "max_stack": 1});
        Fixtures::write(&dir, "items/bits", single);
        Fixtures::change(&dir, "metals/metal", field, value);
        Fixtures::rejected(&dir, "metals/metal", expected, &[]);
    }
    Content::load(dir.path()).unwrap();
}

/// A mould takes whole bits, and nobody gets more metal out of it than went in.
#[test]
fn moulds_make_no_metal() {
    let content = Fixtures::bundled();
    let copper = content.items.id("base:copper-ingot").unwrap();
    let copper = content.metals.get(copper).unwrap();
    assert_eq!((copper.bits_in(99), copper.bits_in(1000)), (19, 200));
    let billet = json!({"copper-ingot": "copper-billet"});
    let own = "outputs.copper-ingot";
    // Every piece is as wrong as this one, but it comes first.
    let first = "outputs.bismuth-bronze-ingot";
    for (field, value, place, word) in [
        ("units", json!(50), first, "100 units"),
        ("units", json!(105), first, "100 units"),
        ("units", json!(102), "units", "whole bits"),
        ("units", json!(0), "units", "1 to 10000"),
        ("units", json!(10005), "units", "1 to 10000"),
        ("uses", json!(0), "uses", "at least one"),
        ("mould", json!("cobblestone"), "mould", "no clay"),
        ("outputs", billet, own, "only a hammer"),
        (
            "outputs",
            json!({"stick": "copper-ingot"}),
            "outputs.stick",
            "ingot of a metal",
        ),
        ("outputs", json!({"copper-ingot": "copper-nugget"}), "", ""),
    ] {
        let change = [("casting/ingot", field, value.clone())];
        let loaded = Fixtures::shipped_with(&change);
        if word.is_empty() {
            loaded.unwrap();
        } else {
            let error = loaded.unwrap_err().to_string();
            assert!(error.contains(word), "{value}: {error}");
            let place = format!("casting/ingot.json at {place}: ");
            assert!(error.contains(&place), "{value}: {error}");
        }
    }
    // One bit cannot turn into something that gives back twenty of them.
    let change = [
        ("casting/ingot", "units", json!(5)),
        (
            "casting/ingot",
            "outputs",
            json!({"copper-ingot": "copper-nugget"}),
        ),
        ("metals/copper", "smelts.copper-nugget", json!(10)),
    ];
    let error = Fixtures::shipped_with(&change).unwrap_err().to_string();
    assert!(error.contains("more metal"), "{error}");
    // Nor does copper come out of a mould as something else.
    let tin = json!({"copper-ingot": "tin-ingot"});
    let change = [("casting/ingot", "outputs", tin)];
    let error = Fixtures::shipped_with(&change).unwrap_err().to_string();
    assert!(error.contains("one metal into another"), "{error}");
}

/// Alloys that nobody could make are refused, and so are tools that would turn into anything
/// but metal.
#[test]
fn alloys_and_tools_are_checked() {
    let least = |least: u8| json!([least, 99]);
    let bronze = "metals/tin-bronze";
    let crowd = json!({
        "copper-ingot": least(90), "zinc-ingot": least(90),
        "silver-ingot": least(90), "tin-ingot": least(90)
    });
    let twin = json!({
        "copper-ingot": [50, 70], "zinc-ingot": [20, 30],
        "bismuth-ingot": [10, 20]
    });
    for (file, field, value, word) in [
        (bronze, "alloy", crowd, "add up to a whole"),
        (
            bronze,
            "alloy",
            json!({"copper-ingot": [60, 70], "tin-ingot": [8, 12]}),
            "add up to a whole",
        ),
        (bronze, "alloy", twin, "the place of another one"),
        (
            bronze,
            "alloy",
            json!({"copper-ingot": [88, 92], "poor-bronze-ingot": [8, 12]}),
            "no pure metal",
        ),
        (
            bronze,
            "alloy",
            json!({"copper-ingot": [92, 88], "tin-ingot": [8, 12]}),
            "from 1 to 99",
        ),
        (
            bronze,
            "alloy",
            json!({"copper-ingot": [88, 92]}),
            "two to four metals",
        ),
        (
            bronze,
            "spoils",
            json!("copper-ingot"),
            "no alloy of its own",
        ),
        (
            "metals/copper",
            "spoils",
            json!("tin-ingot"),
            "bismuth-bronze.json at alloy: base:copper-ingot is no pure metal",
        ),
        ("metals/tin", "anvil", json!(2), "an anvil for a billet"),
        // The alloy is fine, but nobody has an anvil for it.
        (bronze, "anvil", json!(5), "some anvil"),
        (bronze, "anvil", json!(0), "some anvil"),
        (bronze, "alloy", json!({}), "two to four metals"),
        (
            "metals/tin",
            "smelts",
            json!({"tin-nugget": 1, "tin-ingot": 100}),
            "bits of another size",
        ),
        (
            "items/copper-pickaxe",
            "contains.item",
            json!("stick"),
            "the bits of a metal",
        ),
        (
            "items/copper-pickaxe",
            "contains.item",
            json!("copper-ingot"),
            "the bits of a metal",
        ),
        (
            "items/copper-pickaxe",
            "contains.count",
            json!(0),
            "some bits",
        ),
    ] {
        let change = [(file, field, value.clone())];
        let error = Fixtures::shipped_with(&change).unwrap_err().to_string();
        assert!(error.contains(word), "{file} {field} {value}: {error}");
        // Whatever comes first and does not go with a change is to blame for it.
        if word != "bits of another size" && file != "metals/copper" {
            let place = format!("{file}.json at {field}");
            assert!(error.contains(&place), "{field} {value}: {error}");
        }
    }
}

/// However players cast, forge, craft and chop up what the base pack has, no metal comes from
/// nowhere. Other packs answer for their own numbers.
#[test]
fn metal_goes_round_without_growing() {
    let content = Fixtures::bundled();
    let items = &content.items;
    // What anybody can melt again of one item at most, in tenths of a unit.
    let mut worth: HashMap<ItemId, (ItemId, u32)> = HashMap::new();
    for metal in content.metals.all() {
        for &(item, units) in &metal.smelts {
            worth.insert(item, (metal.ingot, u32::from(units) * 10));
        }
        let billet = metal.billet.map(|it| (it, (metal.ingot, 1000)));
        worth.extend(billet);
        if let Some(bloom) = &metal.bloom {
            let each = 1000 / u32::from(metal.charge());
            let ores = bloom.ores.iter().map(|&it| (it, (metal.ingot, each)));
            worth.extend(ores);
            worth.insert(bloom.item, (metal.ingot, 1000));
        }
    }
    for (id, def) in items.iter() {
        // A chisel gets seven tenths of something, and a hammer everything out of an ore.
        let contains = def.contains.map(|it| (it, 7));
        let crushes = def.crushes.map(|it| (it, 10));
        if let Some(((given, count), tenths)) = contains.or(crushes)
            && let Some(&(metal, units)) = worth.get(&given)
        {
            worth.insert(id, (metal, units * u32::from(count) * tenths / 10));
        }
    }
    // Five coins make as much as one bit.
    let coin = items.id("base:copper-coin").unwrap();
    let copper = items.id("base:copper-ingot").unwrap();
    worth.insert(coin, (copper, 10));
    for casting in content.castings.all() {
        for &(metal, output) in &casting.outputs {
            let units = u32::from(casting.units) * 10;
            let made = *worth.entry(output).or_insert((metal, units));
            assert!(made.0 == metal && made.1 <= units, "{output:?}");
        }
    }
    for shape in content.smithing.all() {
        let metal = content.metals.get(shape.metal).unwrap();
        let ingots = u32::from(shape.ingots);
        let split = ingots * Bar::INGOT - shape.goal.count();
        let scrap = metal.scrap(split as u8) * metal.bit();
        // Half an anvil is worth the metal that is still in it.
        let left = (1000 * shape.goal.count()).div_ceil(Bar::INGOT);
        let whole = (shape.metal, if ingots > 1 { left } else { 1000 });
        let (of, units) = *worth.entry(shape.output).or_insert(whole);
        let all = units * u32::from(shape.count) + u32::from(scrap) * 10;
        let name = &items.def(shape.output).unwrap().code;
        // The voxel that a part of a bit takes along rounds up by less than one unit.
        let kept = all <= 1000 * ingots + u32::from(ingots > 1);
        assert!(of == shape.metal && kept, "{name}: {all}");
    }
    // An anvil of iron comes of two halves.
    let [anvil, iron, base, top] =
        ["anvil", "ingot", "anvil-base", "anvil-top"]
            .map(|it| items.id(&format!("base:iron-{it}")).unwrap());
    let halves = [base, top].map(|it| worth[&it].1);
    worth.insert(anvil, (iron, halves.iter().sum()));
    let mut checked = 0;
    for recipe in content.recipes.all() {
        let sum = |parts: &mut dyn Iterator<Item = (ItemId, u16)>| {
            let mut sums = HashMap::<ItemId, u32>::new();
            for (item, count) in parts {
                if let Some(&(metal, units)) = worth.get(&item) {
                    *sums.entry(metal).or_default() += units * u32::from(count);
                }
            }
            sums
        };
        let taken = sum(&mut recipe.shape.inputs().filter_map(|input| {
            let Ingredient::Item(item) = input.item else {
                return None;
            };
            Some((item, input.count))
        }));
        let made = [Some(recipe.output), recipe.byproduct];
        for (metal, units) in sum(&mut made.into_iter().flatten()) {
            let most = taken.get(&metal).copied().unwrap_or_default();
            assert!(units <= most, "{:?}: {units} of {most}", recipe.output);
            checked += 1;
        }
    }
    assert!(checked > 200, "{checked}");
}

/// A pack with several metals has to say what comes of a blend that fails.
#[test]
fn blends_always_become_something() {
    let dir = Fixtures::smithy();
    for code in ["tin", "tin-nugget"] {
        let item = json!({"code": code, "texture": "rock"});
        Fixtures::write(&dir, &format!("items/{code}"), item);
    }
    let mut tin = json!({
        "ingot": "tin", "bits": "tin-nugget", "melts": 232,
        "smelts": {"tin": 100, "tin-nugget": 5}
    });
    Fixtures::write(&dir, "metals/tin", tin.clone());
    let error = Content::load(dir.path()).unwrap_err().to_string();
    assert!(error.contains("for blends that fail"), "{error}");
    tin["spoils"] = json!("ingot");
    Fixtures::write(&dir, "metals/tin", tin);
    Content::load(dir.path()).unwrap();
}

/// The coals hold as many ingots as the forge says, also when fewer of them make a stack.
#[test]
fn ingots_stay_in_the_coals() {
    let change = [
        ("items/copper-ingot", "max_stack", json!(2)),
        ("recipes/metal-anvil-salvage", "output.count", json!(2)),
        ("items/iron-bloom", "max_stack", json!(1)),
    ];
    let content = Fixtures::shipped_with(&change).unwrap();
    let id = |code: &str| content.items.id(&format!("base:{code}")).unwrap();
    let shape = content.smithing.refining(id("iron-ingot")).unwrap();
    let begun = shape.beat(&shape.start()).map(Load::Billet);
    let index = LocalIndex(3);
    let fires = content.fire.unwrap();
    // Of what somebody has begun with there is never more than one.
    for (code, load, kept) in [
        ("copper-ingot", None, 4),
        ("iron-bloom", None, 4),
        ("iron-bloom", begun, 1),
        ("crucible", None, 1),
    ] {
        let work = ItemStack::fresh(id(code), 4, &content).unwrap();
        let work = ItemStack { load, ..work };
        let mut chunk = Chunk::uniform(BlockId::AIR);
        fires.replace(&mut chunk, index, fires.forge.unwrap().cold);
        let forge = Forge::builder().work(Some(work)).build();
        chunk.fires.insert(index, FireState::Forge(forge));
        let bytes = chunk.to_saved_bytes(&content);
        let chunk = Chunk::from_saved_bytes(&bytes, &content).unwrap();
        let FireState::Forge(forge) = &chunk.fires[&index] else {
            unreachable!("a forge")
        };
        let expected = ItemStack {
            count: kept,
            ..work
        };
        assert_eq!(forge.work, Some(expected), "{code}");
    }
}

/// Metal needs a flat place in the middle of the block, with room for all of its layers.
#[test]
fn anvils_need_a_working_face() {
    let dir = Fixtures::smithy();
    for (field, value) in [
        ("craft.anvil", json!(0)),
        ("shape", json!("cube")),
        ("shape", json!({"boxes": [[0, 0, 4, 16, 14, 12]]})),
        ("shape", json!({"boxes": [[1, 0, 4, 16, 12, 12]]})),
        ("shape", json!({"boxes": [[0, 0, 4, 16, 12, 11]]})),
        // A handle stands higher than the face.
        (
            "shape",
            json!({"boxes": [[0, 0, 4, 16, 11, 12], [7, 11, 7, 9, 12, 9]]}),
        ),
        ("solid", json!(false)),
        ("container", json!({"slots": 3})),
        ("state.facing", json!(true)),
    ] {
        Fixtures::write_block(&dir, "anvil", Fixtures::anvil());
        Fixtures::change(&dir, "blocks/anvil", field, value);
        Fixtures::rejected(&dir, "blocks/anvil", "craft.anvil", &[]);
    }
    // Two boxes side by side make one face.
    Fixtures::write_block(&dir, "anvil", Fixtures::anvil());
    let halves =
        json!({"boxes": [[0, 0, 4, 8, 13, 12], [8, 0, 4, 16, 13, 12]]});
    Fixtures::change(&dir, "blocks/anvil", "shape", halves);
    Content::load(dir.path()).unwrap();
}

/// Metal keeps its shape and its heat on the disk, and nothing that nobody can have made
/// comes back.
#[test]
fn metal_on_anvils_is_saved() {
    let content = Fixtures::bundled();
    let id = |code: &str| content.items.id(&format!("base:{code}")).unwrap();
    let anvil = content.blocks.id("base:copper-anvil").unwrap();
    let saw = id("copper-saw-blade");
    let shape = content.smithing.get(id("copper-ingot"), saw).unwrap();
    let blow = HammerBlow {
        at: (8, 4),
        mode: HammerMode::Flatten,
        way: Facing::North,
    };
    let bar = shape.strike(Bar::WHOLE, blow).unwrap();
    let ingot = ItemStack {
        hot: Some(Hot::new(987, 1518.25)),
        ..ItemStack::fresh(id("copper-ingot"), 1, &content).unwrap()
    };
    let billet = |billet| ItemStack {
        item: id("copper-billet"),
        load: Some(Load::Billet(billet)),
        ..ingot
    };
    let begun = billet(Billet {
        bar,
        struck: true,
        ..shape.start()
    });
    // Two pushes can bring every voxel back, which is still a beginning.
    let back = billet(Billet {
        struck: true,
        ..shape.start()
    });
    for stack in [ingot, billet(shape.start()), begun, back] {
        let kept = Fixtures::reload(&content, anvil, stack).unwrap();
        assert_eq!(kept, Some(stack));
        // Nothing gets lost when the block is no anvil any more.
        let stone = content.blocks.id("base:granite").unwrap();
        let kept = Fixtures::reload(&content, stone, stack).unwrap();
        assert_eq!(kept, Some(stack));
    }
    let two = ItemStack { count: 2, ..ingot };
    let error = Fixtures::reload(&content, anvil, two).unwrap_err();
    assert!(matches!(error, CodecError::Corrupt(_)), "{error}");
    // A piece that nobody can have made starts anew.
    for wrong in [
        ItemStack {
            load: begun.load,
            ..ingot
        },
        billet(Billet {
            split: 1,
            struck: true,
            ..shape.start()
        }),
        // A hammer has been there, but nobody has struck.
        billet(Billet {
            bar,
            ..shape.start()
        }),
    ] {
        let kept = Fixtures::reload(&content, anvil, wrong).unwrap();
        let anew = ItemStack {
            load: None,
            ..wrong
        };
        assert_eq!(kept, Some(anew));
    }
}

/// A piece whose shape has changed in the pack starts anew instead of never ending.
#[test]
fn impossible_pieces_are_open_again() {
    let content = Fixtures::bundled();
    let id = |code: &str| content.items.id(&format!("base:{code}")).unwrap();
    let copper = content.smithing.of(id("copper-ingot")).next().unwrap();
    let start = |output| Billet {
        output,
        ..copper.start()
    };
    let struck = Billet {
        struck: true,
        ..start(id("copper-saw-blade"))
    };
    let empty = [0; Bar::ROWS];
    let row = 0x0fe0;
    let flat = [[0, 0, 0, row, row, row, 0, 0], empty, empty];
    let small = Billet {
        bar: Bar::stacked(flat).unwrap(),
        split: 21,
        ..struck
    };
    let saw = id("copper-saw-blade");
    let shape = content.smithing.get(id("copper-ingot"), saw).unwrap();
    let done = Billet {
        bar: shape.goal,
        split: (Bar::INGOT - shape.goal.count()) as u8,
        ..struck
    };
    for (load, open) in [
        (None, true),
        // Another pack can turn a piece in work into a finished one, which nobody could take.
        (Some(done), true),
        (Some(start(id("copper-saw-blade"))), true),
        (Some(start(id("stick"))), true),
        (Some(small), true),
        (Some(struck), false),
    ] {
        let stack = ItemStack {
            load: load.map(Load::Billet),
            ..ItemStack::fresh(id("copper-billet"), 1, &content).unwrap()
        };
        let piece = content.workpiece(&stack).unwrap();
        assert_eq!(piece.is_open(), open, "{load:?}");
        assert_eq!(piece.bar(), Bar::WHOLE);
        let known = [start(id("copper-saw-blade")), struck];
        let known = load.is_some_and(|load| known.contains(&load));
        assert_eq!(piece.shape.is_some(), known);
    }
    let nugget = ItemStack::fresh(id("copper-nugget"), 1, &content).unwrap();
    assert!(content.workpiece(&nugget).is_none());
}

/// Whatever tool helps to make another one does not pass its quality on. Its parts do.
#[test]
fn helping_tools_pass_no_quality_on() {
    let dir = Fixtures::smithy();
    let pick = json!({"code": "pick", "texture": "rock", "max_stack": 1,
                      "tool": {"kind": "pickaxe", "tier": 1, "speed": 2,
                               "durability": 10}});
    Fixtures::write(&dir, "items/pick", pick);
    let recipe = json!({"ingredients": ["blade", {"tool": "axe"}],
                        "output": {"item": "pick", "count": 1}});
    Fixtures::write(&dir, "recipes/pick", recipe);
    let content = Content::load(dir.path()).unwrap();
    let stack = |code: &str, quality| {
        let item = content.items.id(code).unwrap();
        let stack = ItemStack::fresh(item, 1, &content).unwrap();
        Some(stack.of_quality(quality, &content))
    };
    let (plain, forged) = (Quality::Plain, Quality::Forged);
    for (blade, axe, quality, uses) in
        [(plain, forged, plain, 10), (forged, plain, forged, 15)]
    {
        let mut inventory = Inventory::default();
        inventory.craft[0] = stack("test:blade", blade);
        inventory.craft[4] = stack("test:axe", axe);
        let made = inventory.craft_output(&content).unwrap();
        assert_eq!((made.quality, made.durability), (quality, Some(uses)));
    }
}

/// A block that is a station first is no anvil. Nobody asks for a free sight at a station, so
/// it would let hammers through walls.
#[test]
fn stations_are_no_anvils() {
    let dir = Fixtures::smithy();
    let anvil = |dir| {
        let content = Content::load(dir).unwrap();
        let block = content.blocks.id("test:anvil").unwrap();
        let works = content.anvil(block, None).is_some();
        (works, content.role(block))
    };
    assert_eq!(anvil(dir.path()), (true, BlockRole::Anvil));
    let station = json!({
        "station": "anvil", "input": {"item": "bits", "count": 1},
        "outputs": [{"item": "ingot", "count": 1}], "seconds": 1
    });
    Fixtures::write(&dir, "processing/press", station);
    assert_eq!(anvil(dir.path()), (false, BlockRole::Station));
    // The handbook does not send anybody there either.
    let content = Content::load(dir.path()).unwrap();
    let ways = Ways::from(&content);
    let forged = |way: &Way| matches!(way.step, Step::Forge | Step::Reforge);
    assert!(!ways.all().iter().any(forged));
}

/// The shapes, blooms, coals and bellows of iron keep out of the way of each other, and every
/// mistake names its field.
#[test]
fn iron_files_are_checked() {
    let empty = "................";
    let whole = ".....#######....";
    // One voxel less than an ingot, which a single one of the five would do for.
    let short = "......######....";
    let layer = |last: &str| {
        json!([empty, empty, empty, whole, whole, last, empty, empty])
    };
    let small = json!([layer(whole), layer(short)]);
    let half = "smithing/anvil-base";
    let content = Fixtures::bundled();
    let iron = content.items.id("base:iron-ingot").unwrap();
    let base = content.items.id("base:iron-anvil-base").unwrap();
    let shape = content.smithing.get(iron, base).unwrap();
    let mut joined = shape.start();
    while let Some(more) = shape.weld(&joined) {
        joined = more;
    }
    let row = |z, y| -> String {
        let full = |x| joined.bar.height((x, z)) > y;
        (0..16).map(|x| if full(x) { '#' } else { '.' }).collect()
    };
    let rows = |y| (0..8).map(|z| row(z, y)).collect::<Vec<_>>();
    let heap: Vec<_> = (0..3).map(rows).collect();
    let heap = json!(
        heap.iter()
            .filter(|it| it.concat().contains('#'))
            .collect::<Vec<_>>()
    );
    let coal = "items/coal";
    for (file, field, value, place, word) in [
        (half, "layers", small, "ingots", "fewer"),
        // Without a blow nothing would finish it.
        (half, "layers", heap, "layers", "already"),
        // Only ore and bits go into a furnace, and only blooms come out of it.
        (
            "metals/iron",
            "bloom.item",
            json!("iron-billet"),
            "bloom.item",
            "nobody melts",
        ),
        (
            "metals/iron",
            "bloom.item",
            json!("crock-meal"),
            "bloom.item",
            "pot",
        ),
        (
            "metals/iron",
            "bloom.ores",
            json!(["iron-ingot"]),
            "bloom.ores[0]",
            "ore or bits",
        ),
        (
            "metals/iron",
            "bloom.ores",
            json!(["iron-billet"]),
            "bloom.ores[0]",
            "ore or bits",
        ),
        (
            "metals/iron",
            "bloom.ores",
            json!(["crucible"]),
            "bloom.ores[0]",
            "ore or bits",
        ),
        (
            "metals/iron",
            "bloom.ores",
            json!(["iron-nugget", "charcoal"]),
            "bloom.ores[1]",
            "ore or bits",
        ),
        // Nobody casts what a hammer and a furnace are there for.
        (
            "casting/ingot",
            "outputs.copper-ingot",
            json!("iron-bloom"),
            "outputs.copper-ingot",
            "only a hammer",
        ),
        (
            "casting/ingot",
            "outputs.copper-ingot",
            json!("iron-nugget"),
            "outputs.copper-ingot",
            "into another",
        ),
        (
            "smithing/shears",
            "outputs.iron-ingot",
            json!("iron-bloom"),
            "outputs.iron-ingot",
            "only a furnace",
        ),
        // It has to stand on the furnace while that burns as well.
        (
            "blocks/bloomery-chimney",
            "support",
            json!({"below": ["base:bloomery"]}),
            "bloomery.chimney",
            "both forms",
        ),
        (
            "blocks/bloomery-chimney",
            "support",
            json!("below"),
            "bloomery.chimney",
            "both forms",
        ),
        (
            "items/crucible",
            "coal",
            json!({"hours": 3, "burns": 1300, "rests": 750, "blown": 1232}),
            "coal",
            "holds metal",
        ),
        (coal, "coal.rests", json!(50), "coal.rests", "100"),
        (coal, "coal.burns", json!(500), "coal.rests", "crucible"),
        (coal, "coal.burns", json!(50), "coal.burns", "100"),
        (coal, "coal.blown", json!(1301), "coal.blown", "between"),
    ] {
        let error = Fixtures::shipped_with(&[(file, field, value)]);
        let message = error.expect_err(field).to_string();
        // The furnace names what is wrong about its chimney.
        let file = if file == "blocks/bloomery-chimney" {
            "hearths/fire"
        } else {
            file
        };
        let place = format!("{file}.json at {place}: ");
        assert!(
            message.contains(&place) && message.contains(word),
            "expected {place}{word}, got {message}"
        );
    }
    // Coal that no forge has room for heats nothing there.
    let hot = json!({"hours": 9, "burns": 1500, "rests": 750, "blown": 1232});
    let content = Fixtures::shipped_with(&[("items/charcoal", "coal", hot)]);
    let content = content.unwrap();
    let iron = content.items.id("base:iron-ingot").unwrap();
    let ways = Ways::from(&content);
    let melts = |way: &Way| matches!(way.step, Step::Melt { .. });
    assert!(!ways.uses(iron).any(melts));
    for bellows in ["sawmill", "sawmill-south", "helve-hammer"] {
        let change = [("hearths/fire", "forge.bellows", json!(bellows))];
        let error = Fixtures::shipped_with(&change).expect_err(bellows);
        let message = error.to_string();
        let place = "hearths/fire.json at forge.bellows: ";
        assert!(
            message.contains(place) && message.contains("another use"),
            "{message}"
        );
    }
}
