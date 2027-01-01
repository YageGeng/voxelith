//! What each block is there for, and what a hand goes on doing there.
use std::collections::{BTreeMap, BTreeSet};

use glam::IVec3;
use voxelith_core::{
    BlockPos, BlockRole, FireContent, ItemStack, PartKind, StoreKind, UseAction,
};

use super::Fixtures;

/// The role of every block of the base pack that has one, by the name of its family.
///
/// A new block that players can click on needs a row here.
#[test]
fn every_block_has_its_role() {
    let content = Fixtures::bundled();
    let mut found = BTreeMap::<String, BTreeSet<&str>>::new();
    for (id, def) in content.blocks.iter() {
        let role = content.role(id);
        if role == BlockRole::Plain {
            continue;
        }
        // Leave out the insides, such as the forms of a trap.
        let name = format!("{role:?}");
        let name = name.split(['(', ' ']).next().unwrap().to_owned();
        let family = def.family().strip_prefix("base:").unwrap();
        found.entry(name).or_default().insert(family);
    }
    let expected = [
        (
            "Berries",
            "berry-bush-acerola-ripe berry-bush-blueberry-ripe \
             berry-bush-lingonberry-ripe berry-bush-strawberry-ripe",
        ),
        (
            "Harvest",
            "crop-beet-6 crop-carrot-6 crop-corn-6 crop-flax-6 crop-grain-6 \
             crop-potato-6 crop-pumpkin-6 crop-soybean-6 crop-sunflower-6 \
             wild-beet wild-carrot wild-corn wild-flax wild-grain wild-potato \
             wild-pumpkin wild-soybean wild-sunflower",
        ),
        (
            "Trader",
            "trader-ore trader-ore-upper trader-farm trader-farm-upper \
             trader-cloth trader-cloth-upper trader-smith trader-smith-upper \
             trader-sundries trader-sundries-upper trader-relic trader-relic-upper \
             trader-camp trader-camp-upper",
        ),
        ("Trap", "basket-trap-shut cage-trap-shut"),
        ("Bed", "hay-bed hay-bed-head wool-bed wool-bed-head"),
        ("Sign", "sign"),
        (
            "Door",
            "door door-open door-open-upper door-upper fence-gate fence-gate-open \
             copper-fence-gate copper-fence-gate-open sluice-gate sluice-gate-open \
             sluice-gate-open-wet clutch clutch-open \
             clutch-upright-open brake brake-set brake-upright-set \
             barrel-tap barrel-tap-open furnace-door furnace-door-open \
             furnace-door-upper furnace-door-open-upper",
        ),
        (
            "Hearth",
            "bloomery bloomery-lit fire-grate fire-grate-lit fire-pit fire-pit-lit forge forge-lit kiln-hearth kiln-hearth-lit oven \
             oven-lit",
        ),
        ("Casket", "casket"),
        (
            "Pile",
            "firewood-pile-1 firewood-pile-2 firewood-pile-3 firewood-pile-4 \
             firewood-pile-lit",
        ),
        (
            "Mould",
            "mould-anvil mould-axe mould-bell mould-hammer mould-helve-head mould-hoe mould-ingot mould-knife mould-pickaxe mould-prospecting-pick mould-shovel mould-sword",
        ),
        (
            "Station",
            "basket-trap cage-trap compost-bin compost-bin-full \
             compost-bin-ready crushing-stone nest-box nest-box-1 nest-box-2 nest-box-3 \
             loom nest-box-4 nest-box-5 oil-lamp-out oil-press quern salt-pan salt-pan-brine \
             salt-pan-salt scraping-beam skep-full spinning-wheel trough trough-hay-1 trough-hay-2 \
             trough-hay-3 trough-hay-4 trough-hay-5 trough-hay-6 trough-hay-7 \
             trough-hay-8 trough-mash-1 trough-mash-2 trough-mash-3 \
             trough-mash-4 trough-mash-5 trough-mash-6 trough-mash-7 \
             trough-mash-8 water-trough water-trough-1 water-trough-2 \
             water-trough-3 water-trough-4 copper-trough copper-trough-hay-1 \
             copper-trough-hay-2 copper-trough-hay-3 copper-trough-hay-4 \
             copper-trough-hay-5 copper-trough-hay-6 copper-trough-hay-7 \
             copper-trough-hay-8 copper-trough-mash-1 copper-trough-mash-2 \
             copper-trough-mash-3 copper-trough-mash-4 copper-trough-mash-5 \
             copper-trough-mash-6 copper-trough-mash-7 copper-trough-mash-8 \
             copper-water-trough copper-water-trough-1 copper-water-trough-2 \
             copper-water-trough-3 copper-water-trough-4 copper-water-trough-5 \
             copper-water-trough-6 copper-water-trough-7 copper-water-trough-8 \
             windmill-rotor windmill-rotor-4 windmill-rotor-8 \
             windmill-rotor-4-worn windmill-rotor-4-snowy \
             windmill-rotor-8-worn windmill-rotor-8-snowy \
             water-wheel-silted bearing-dry shaft-hanger-dry \
             iron-bearing-dry iron-hanger-dry",
        ),
        (
            "Container",
            "tin-bronze-crusher bismuth-bronze-crusher black-bronze-crusher \
             iron-crusher steel-crusher basket chest frame-saw granary glass-jar hopper leather-backpack millstone mineral-bin painted-vessel power-loom reed-chest \
             sawmill screw-press storage-vessel",
        ),
        ("Pot", "flowerpot"),
        ("Blank", "clay-lump stone-blank"),
        (
            "Anvil",
            "copper-anvil tin-bronze-anvil bismuth-bronze-anvil \
             black-bronze-anvil poor-bronze-anvil iron-anvil steel-anvil",
        ),
        ("Bellows", "hide-bellows small-bellows"),
        ("Barrel", "barrel"),
        (
            "Lever",
            "gearbox gearbox-high bronze-gearbox bronze-gearbox-high \
             bronze-gearbox-low iron-gearbox iron-gearbox-high \
             iron-gearbox-low helve-hammer helve-hammer-late",
        ),
        ("Pulley", "pulley"),
        (
            "Kiln",
            "brick-stack-raw tile-stack-raw limestone-heap glass-batch cement-meal \
             bowl-raw cooking-pot-raw crock-raw crucible-raw flowerpot-raw clay-pipes-raw \
             mould-anvil-raw mould-axe-raw mould-bell-raw mould-hammer-raw mould-helve-head-raw fire-bricks-raw refractory-stack-1-raw refractory-stack-2-raw refractory-stack-3-raw mould-hoe-raw mould-ingot-raw mould-knife-raw mould-pickaxe-raw mould-prospecting-pick-raw mould-shovel-raw mould-sword-raw kiln-grass \
             kiln-lit kiln-logs kiln-sticks storage-vessel-raw",
        ),
        (
            "Field",
            "farmland-high farmland-low farmland-medium farmland-poor",
        ),
        (
            "Ground",
            "podzol soil-high soil-high-grass soil-low soil-low-grass \
             soil-medium soil-medium-grass soil-poor soil-poor-grass soil-tundra",
        ),
        ("Hive", "skep skep-bees wild-beehive"),
        (
            "Cutting",
            "acerola-cutting blueberry-cutting lingonberry-cutting \
             strawberry-cutting",
        ),
        ("Column", "scaffold"),
        ("Rope", "rope-hanging"),
    ];
    let expected: BTreeMap<_, BTreeSet<_>> = expected
        .into_iter()
        .map(|(role, names)| {
            (role.to_owned(), names.split_whitespace().collect())
        })
        .collect();
    assert_eq!(found, expected);
}

/// No block could mean two things to a click, so the order of the roles decides nothing
/// yet. Only farmland takes both water and tools, and hands do not do the work of a machine
/// at the machine itself.
#[test]
fn no_block_has_two_roles() {
    let content = Fixtures::bundled();
    let fires = FireContent::try_from(&content).unwrap();
    for (id, def) in content.blocks.iter() {
        let store = content.stables.at(id).next();
        let claims = [
            def.berry().is_some_and(|berry| berry.ripe == id),
            content.traps.of(id).is_some_and(|trap| trap.shut == id),
            def.furniture().is_some(),
            def.toggles().is_some(),
            fires.hearth(id).is_some(),
            content.blocks.is_timed(id)
                || content.processing.at(id).next().is_some()
                    && content.power.machine(id).is_none()
                || store.is_some_and(|(kind, _)| kind != StoreKind::Dung),
            def.container.is_some(),
            content.power.shifted(id).is_some(),
            content
                .power
                .part(id)
                .is_some_and(|it| it.kind == PartKind::Pulley),
            def.stacks() && def.fires().is_none() && !def.no_item,
            def.soil().is_some(),
            def.fertility().is_some() || !def.worked().is_empty(),
            def.work().is_some(),
            def.is_kiln(),
            def.bellows().is_some(),
            def.barrel().is_some(),
        ];
        let claims = claims.into_iter().filter(|&claim| claim).count();
        let plain = content.role(id) == BlockRole::Plain;
        assert!(claims <= 1 && !(plain && claims > 0), "{}", def.code);
    }
}

/// A hand has one thing to go on with at a time, on both ends of a session.
#[test]
fn a_hand_goes_on_with_one_thing() {
    let content = Fixtures::bundled();
    let stack = |code: &str| {
        let item = content.items.id(&format!("base:{code}")).unwrap();
        ItemStack::fresh(item, 1, &content).unwrap()
    };
    let bare = |code, hungry| UseAction::bare(&stack(code), hungry, &content);
    let berry = stack("blueberry").item;
    assert_eq!(bare("blueberry", true), Some(UseAction::Eat(berry)));
    assert_eq!(bare("blueberry", false), None);
    assert_eq!(bare("granite", true), None);
    // A rod works by single clicks.
    assert_eq!(bare("fishing-rod", true), None);
    for (code, action) in [
        ("simple-bow", UseAction::Draw as fn(_) -> _),
        ("stone-spear", UseAction::Throw),
        ("stone-knife", UseAction::Butcher),
    ] {
        assert_eq!(bare(code, true), Some(action(stack(code))), "{code}");
    }
    let stretch = std::time::Duration::from_millis(3750);
    for code in ["wooden-pan", "wooden-pan-bones"] {
        let pan = stack(code);
        let wash = Some(UseAction::Pan { pan, stretch });
        assert_eq!(bare(code, true), wash);
    }
    let pos = BlockPos(IVec3::ZERO);
    let at = |block: &str, code| {
        let block = content.blocks.id(&format!("base:{block}")).unwrap();
        UseAction::at(pos, block, (&stack(code), None), &content)
    };
    let drill = stack("bow-drill");
    let ignite = Some(UseAction::Ignite { pos, drill });
    for (block, code, expected) in [
        ("fire-pit", "bow-drill", ignite),
        ("oven", "bow-drill", ignite),
        ("kiln-logs", "bow-drill", ignite),
        ("fire-pit", "torch", None),
        ("quern", "bow-drill", None),
        ("granite", "bow-drill", None),
        ("fire-pit", "grain", None),
    ] {
        assert_eq!(at(block, code), expected, "{code} at {block}");
    }
    let grain = stack("grain").item;
    let mill = at("quern", "grain").expect("grinding");
    assert!(matches!(mill, UseAction::Process { item, .. } if item == grain));
}
