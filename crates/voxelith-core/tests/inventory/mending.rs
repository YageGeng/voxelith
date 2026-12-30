//! Repair tools and armor, and take them apart.
use voxelith_core::{
    AnvilAction::Lay,
    AnvilStop, Blow, ClickButton, ContainerMenu, Force, GameMode,
    HeldSlot::{self, Hotbar},
    Hot, Inventory, InventoryAction, ItemStack, Load, Melt, MendStop, PourStop,
    Quality, SavedStack, SlotRef, UseAction,
};

use super::Pack;

impl Pack {
    /// Hold something with so much of its life left, with a hammer in the other hand and some
    /// bits in the bags.
    fn mender(
        &self,
        worn: ItemStack,
        left: u16,
        bits: (&str, u16),
    ) -> Inventory {
        let mut inventory = Inventory::default();
        inventory.hotbar[0] = Some(ItemStack {
            durability: Some(left),
            ..worn
        });
        inventory.offhand = Some(self.stack("copper-hammer", 1));
        inventory.backpack[7] = Some(self.stack(bits.0, bits.1));
        inventory
    }
}

/// Both ends of a session ask the same questions about an anvil in the same order.
#[test]
fn anvils_have_one_answer_for_everybody() {
    let pack = Pack::load();
    let content = &pack.0;
    let hot = |code: &str| ItemStack {
        hot: Some(Hot::new(1000, 1.)),
        ..pack.stack(code, 1)
    };
    let shaped = |ingot: &str, output: &str| {
        let [metal, output] = [ingot, output].map(|it| pack.stack(it, 1).item);
        let shape = content.smithing.get(metal, output).unwrap();
        ItemStack {
            item: content.metals.get(metal).unwrap().billet.unwrap(),
            load: Some(Load::Billet(shape.start())),
            ..hot(ingot)
        }
    };
    let block = |code: &str| content.blocks.id(&format!("base:{code}"));
    let view = |metal| {
        let block = block("copper-anvil").unwrap();
        content.anvil(block, metal).unwrap()
    };
    assert!(content.anvil(block("granite").unwrap(), None).is_none());
    let saw = shaped("copper-ingot", "copper-saw-blade");
    let cold = ItemStack { hot: None, ..saw };
    let hammer = pack.stack("copper-hammer", 1);
    let stick = pack.stack("stick", 1);
    let tongs = pack.stack("wooden-tongs", 1);
    let hands = |main, offhand| {
        let mut bags = Inventory::default();
        bags.hotbar[0] = main;
        bags.offhand = offhand;
        bags
    };
    let ingot = Some(hot("copper-ingot"));
    for (main, off, metal, expected) in [
        (ingot, Some(tongs), None, Some(Ok(true))),
        (ingot, None, None, Some(Err(AnvilStop::Tongs))),
        (Some(cold), None, None, Some(Ok(true))),
        (Some(stick), None, None, None),
        (None, None, None, None),
        (None, Some(tongs), ingot, Some(Ok(false))),
        (None, None, ingot, Some(Err(AnvilStop::Tongs))),
        (None, None, Some(cold), Some(Ok(false))),
        // Whatever a changed pack has made of the metal comes off as well.
        (None, None, Some(stick), Some(Ok(false))),
        (ingot, Some(tongs), ingot, Some(Err(AnvilStop::Taken))),
        (Some(stick), None, ingot, Some(Err(AnvilStop::Taken))),
    ] {
        let used = view(metal).used_by(&hands(main, off), 1.);
        let used = used.map(|it| it.map(|it| matches!(it, Lay(_))));
        assert_eq!(used, expected, "{main:?} {off:?} {metal:?}");
    }
    // Nothing about the hands matters on an anvil that is too soft anyway.
    let on_soft = |metal| {
        let mut soft = view(metal);
        soft.tier = 1;
        soft
    };
    let used = on_soft(None).used_by(&hands(ingot, None), 1.);
    assert_eq!(used.unwrap().unwrap_err(), AnvilStop::Soft);
    let weak = pack.stack("stone-hammer", 1);
    for (metal, main, now, expected) in [
        (Some(saw), Some(hammer), 1., None),
        (None, Some(hammer), 1., Some(AnvilStop::Empty)),
        (Some(stick), Some(hammer), 1., Some(AnvilStop::Useless)),
        (ingot, None, 9., Some(AnvilStop::Shape)),
        (Some(saw), Some(weak), 9., Some(AnvilStop::Hammer(2))),
        (Some(saw), None, 1., Some(AnvilStop::Hammer(2))),
        (Some(saw), Some(hammer), 9., Some(AnvilStop::Cold)),
    ] {
        let struck = view(metal).struck_by(&hands(main, None), now);
        assert_eq!(struck.err(), expected, "{metal:?} {main:?}");
    }
    // The hammer keeps its use while the metal goes back into the fire.
    let bags = hands(Some(hammer), None);
    view(Some(saw)).in_work(&bags).unwrap();
    let stop = on_soft(Some(saw)).in_work(&bags).unwrap_err();
    assert_eq!(stop, AnvilStop::Soft);
}

/// Both ends look for the reasons not to pour in the same order.
#[test]
fn moulds_have_one_answer_for_everybody() {
    let pack = Pack::load();
    let content = &pack.0;
    let mould = content.blocks.id("base:mould-axe").unwrap();
    let casting = content.castings.get(mould).unwrap();
    let metal = pack.stack("copper-ingot", 1).item;
    let units = 100;
    let crucible = |degrees| ItemStack {
        hot: Some(Hot::new(degrees, 1.)),
        load: Some(Load::Melt(Melt { metal, units }.into())),
        ..pack.stack("crucible", 1)
    };
    let tongs = pack.stack("wooden-tongs", 1);
    let ask = |main, offhand, slot| {
        let mut bags = Inventory::default();
        bags.hotbar[0] = main;
        bags.offhand = offhand;
        casting.pouring(&casting.fresh(), (&bags, slot), 1., content)
    };
    let (liquid, hard) = (Some(crucible(1200)), Some(crucible(200)));
    let flows = Some(Ok(Melt { metal, units }));
    assert_eq!(ask(liquid, Some(tongs), Hotbar(0)), flows);
    // Whoever lacks everything first hears about what takes the longest.
    assert_eq!(ask(hard, None, Hotbar(0)), Some(Err(PourStop::Cold)));
    assert_eq!(ask(liquid, None, Hotbar(0)), Some(Err(PourStop::Tongs)));
    let other = ask(None, hard, HeldSlot::Offhand);
    assert_eq!(other, Some(Err(PourStop::Hand)));
    for other in [None, Some(tongs)] {
        assert_eq!(ask(other, Some(tongs), Hotbar(0)), None);
    }
}

/// Every repair restores all that is left, for a quarter of the metal and a bit of the life.
#[test]
fn repairs_wear_a_tool_out_slowly() {
    let pack = Pack::load();
    let pick = pack.stack("tin-bronze-pickaxe", 1);
    let mut bags = pack.mender(pick, 3, ("tin-bronze-bits", 12));
    for (life, left) in [(760, 7), (720, 2)] {
        let mending = bags.mending((2, false), &pack.0).unwrap().unwrap();
        assert_eq!((mending.bits, mending.mended.durability), (5, Some(life)));
        bags.mend(&mending, true);
        assert_eq!(bags.hotbar[0], Some(mending.mended));
        assert_eq!(bags.backpack[7].unwrap().count, left);
        // Nothing gets better right after that.
        let again = bags.mending((2, false), &pack.0);
        assert_eq!(again.unwrap().unwrap_err(), MendStop::Whole);
        bags.hotbar[0].as_mut().unwrap().durability = Some(700);
    }
    let short = bags.mending((2, false), &pack.0).unwrap();
    // The third time would leave less than there is.
    assert_eq!(short.unwrap_err(), MendStop::Whole);
    bags.hotbar[0].as_mut().unwrap().durability = Some(9);
    let short = bags.mending((2, false), &pack.0).unwrap();
    assert_eq!(short.unwrap_err(), MendStop::Bits(3));
    // A save keeps the count, and with it the limit.
    let mut worn = bags.hotbar[0].unwrap();
    worn.durability = Some(720);
    let mut saved = SavedStack::from((worn, &pack.0));
    assert_eq!(saved.clone().resolve(&pack.0), Some(worn));
    saved.durability = Some(800);
    assert_eq!(saved.resolve(&pack.0), Some(worn));
}

/// Whoever has not all it takes gets to know what is missing.
#[test]
fn repairs_need_metal_a_hammer_and_an_anvil() {
    let pack = Pack::load();
    let pick = pack.stack("copper-pickaxe", 1);
    let ready = pack.mender(pick, 3, ("copper-nugget", 5));
    let stop = |bags: &Inventory, anvil| {
        let mending = bags.mending(anvil, &pack.0)?;
        Some(mending.err())
    };
    assert_eq!(stop(&ready, (2, false)), Some(None));
    assert_eq!(stop(&ready, (2, true)), Some(Some(MendStop::Taken)));
    assert_eq!(stop(&ready, (1, false)), Some(Some(MendStop::Soft)));
    let mut bags = ready.clone();
    bags.offhand = Some(pack.stack("stone-hammer", 1));
    assert_eq!(stop(&bags, (2, false)), Some(Some(MendStop::Hammer)));
    // Neither another metal nor a whole ingot patches it.
    for code in ["tin-bronze-bits", "copper-ingot", "tin-nugget"] {
        bags = pack.mender(pick, 3, (code, 16));
        let missing = Some(Some(MendStop::Bits(5)));
        assert_eq!(stop(&bags, (2, false)), missing, "{code}");
    }
    // Stone, wood, cloth and loose heads do not go on an anvil.
    for code in ["stone-pickaxe", "wooden-armor", "wool-coat"] {
        bags = pack.mender(pack.stack(code, 1), 3, ("copper-bits", 9));
        assert_eq!(stop(&bags, (2, false)), None, "{code}");
    }
    bags.hotbar[0] = Some(pack.stack("copper-pickaxe-head", 1));
    assert_eq!(stop(&bags, (2, false)), None);
    // The work is over as soon as the thing in the hand is another one.
    let worn = ready.hotbar[0].unwrap();
    let pos = voxelith_core::BlockPos(Default::default());
    let hammer = ready.offhand.unwrap().item;
    let mend = UseAction::Mend { pos, worn, hammer };
    assert!(ready.still_holds(Hotbar(0), mend));
    let mut unarmed = ready.clone();
    unarmed.offhand = Some(pack.stack("stick", 1));
    assert!(!unarmed.still_holds(Hotbar(0), mend));
    assert_eq!(mend.target(), Some(pos));
    bags.hotbar[0] = Some(pick);
    assert!(!bags.still_holds(Hotbar(0), mend));
}

/// Forged tools stay forged, armor takes more metal, and nobody pays in creative mode.
#[test]
fn repairs_know_what_they_work_on() {
    let pack = Pack::load();
    let axe = pack.stack("copper-axe", 1);
    let axe = axe.of_quality(Quality::Forged, &pack.0);
    let mut bags = pack.mender(axe, 1, ("copper-bits", 64));
    let mending = bags.mending((3, false), &pack.0).unwrap().unwrap();
    assert_eq!(mending.mended.durability, Some(570));
    assert_eq!(mending.mended.quality, Quality::Forged);
    bags.mend(&mending, false);
    assert_eq!(bags.backpack[7].unwrap().count, 64);
    for (code, bits, count, life) in [
        ("copper-scale-armor", "copper-bits", 20, 152),
        ("black-bronze-chain-armor", "black-bronze-bits", 20, 334),
        ("copper-shears", "copper-nugget", 3, 190),
    ] {
        let bags = pack.mender(pack.stack(code, 1), 1, (bits, 64));
        let mending = bags.mending((2, false), &pack.0).unwrap().unwrap();
        assert_eq!(
            (mending.bits, mending.mended.durability),
            (count, Some(life)),
            "{code}"
        );
    }
    // After many repairs there is less left than a worn tool still has.
    let mut old = pack.stack("copper-axe", 1);
    old.mends = 19;
    old.durability = Some(1);
    assert_eq!(old.mended(&pack.0), None);
}

/// A chisel is the only tool in the grid that a break uses up. The rest goes into the bits.
#[test]
fn only_the_chisel_wears_down() {
    let pack = Pack::load();
    let mut bags = Inventory::default();
    bags.craft[4] = Some(pack.stack("tin-bronze-pickaxe", 1));
    bags.craft[2] = Some(pack.stack("copper-chisel", 1));
    let mut tools = || {
        let mut menu = ContainerMenu::builder()
            .inventory(&mut bags)
            .content(&pack.0)
            .build();
        let take = InventoryAction::Click {
            slot: SlotRef::CraftOutput,
            button: ClickButton::Left,
            shift: false,
        };
        menu.apply(&take, GameMode::Survival).unwrap();
        menu.tools
    };
    assert_eq!(tools(), std::array::from_fn(|cell| cell == 2));
    // Nothing is left to take apart.
    assert_eq!(tools(), [false; 9]);
}

/// Nothing out of a damaged file lasts for no use at all, or holds a part of a bit.
#[test]
fn impossible_repairs_are_dropped() {
    let pack = Pack::load();
    let mut armor = pack.stack("copper-scale-armor", 1);
    for (mends, life) in
        [(0, Some(160)), (19, Some(8)), (20, None), (255, None)]
    {
        armor.mends = mends;
        armor.durability = life.or(Some(160));
        let read = SavedStack::from((armor, &pack.0)).resolve(&pack.0);
        let left = read.and_then(|it| it.durability);
        assert_eq!(left, life, "{mends}");
    }
    let metal = pack.stack("copper-ingot", 1).item;
    for (units, kept) in [(5, true), (3, false), (200, true), (205, false)] {
        let mut crucible = pack.stack("crucible", 1);
        crucible.load = Some(Load::Melt(Melt { metal, units }.into()));
        let read = SavedStack::from((crucible, &pack.0)).resolve(&pack.0);
        assert_eq!(read.unwrap().load.is_some(), kept, "{units}");
    }
}

/// Better teeth get through armor that is made for worse ones, and never quite nothing.
#[test]
fn armor_follows_the_level_of_a_blow() {
    let pack = Pack::load();
    for (code, damage, level, left) in [
        // Wolves and bears.
        ("copper-scale-armor", 2., 2, 0.7),
        ("copper-scale-armor", 5., 4, 3.1),
        ("tin-bronze-chain-armor", 5., 4, 2.205),
        ("black-bronze-chain-armor", 5., 4, 2.108),
        ("wooden-armor", 5., 4, 4.275),
        // Any deeper than three levels makes no difference.
        ("wooden-armor", 5., 9, 4.275),
        // A kick, and something that hardly hurts at all.
        ("tin-bronze-chain-armor", 1., 1, 0.5),
        ("tin-bronze-chain-armor", 0.3, 1, 0.3),
    ] {
        let mut bags = Inventory::default();
        bags.garments[2] = Some(pack.stack(code, 1));
        let blow = Blow {
            force: Force { damage, level },
            front: true,
            raised: false,
        };
        let (rest, _) = bags.parry(blow, &pack.0);
        assert!((rest - left).abs() < 1e-4, "{code} {damage}: {rest}");
    }
    let mut bags = Inventory::default();
    assert_eq!(bags.pace(&pack.0).to_bits(), 1_f64.to_bits());
    bags.garments[2] = Some(pack.stack("wooden-armor", 1));
    assert_eq!(bags.pace(&pack.0).to_bits(), 1_f64.to_bits());
    bags.garments[2] = Some(pack.stack("copper-scale-armor", 1));
    assert!((bags.pace(&pack.0) - 0.9).abs() < 1e-6);
}
