//! Wear several layers of armor, which work and wear down together.
use voxelith_core::{
    Armor, Blow, Force, GarmentSlot, Inventory, InventoryAction, ItemStack,
    SavedInventory, SlotRef,
};

use super::{InventoryExt, Pack};

impl Pack {
    /// Put all of these onto the body, each one where it belongs.
    pub(super) fn dressed(&self, codes: &[&str]) -> Inventory {
        let mut inventory = Inventory::default();
        for code in codes {
            let part = self.garment(code).slot;
            let cell = inventory.garments.get_mut(part.index());
            *cell.expect("a slot") = Some(self.stack(code, 1));
        }
        inventory
    }

    /// Settle what these do together.
    fn suit(&self, codes: &[&str]) -> Armor {
        self.dressed(codes).armor(&self.0).expect("some armor")
    }

    /// Hit somebody from behind with so much damage of this level.
    pub(super) fn hit(
        &self,
        inventory: &mut Inventory,
        damage: f32,
        level: u8,
    ) -> f32 {
        let blow = Blow {
            force: Force { damage, level },
            front: false,
            raised: false,
        };
        inventory.parry(blow, &self.0).0
    }

    /// Count the blows that each layer has taken so far. A broken one has taken them all.
    fn blows(&self, codes: &[&str], inventory: &Inventory) -> Vec<u16> {
        let used = codes.iter().map(|code| {
            let garment = self.garment(code);
            let worn = inventory.garments.get(garment.slot.index());
            garment.life - worn.and_then(|it| (*it)?.durability).unwrap_or(0)
        });
        used.collect()
    }
}

/// The best layer stops the blow, less for each one that is missing beneath it, and the weight
/// of all of them adds up.
#[test]
fn layers_work_as_one() {
    let pack = Pack::load();
    let [leather, quilt] = ["leather-armor", "gambeson"];
    let [scales, chains] = ["copper-scale-armor", "tin-bronze-chain-armor"];
    let [wood, iron, steel] =
        ["wooden-armor", "iron-plate-armor", "steel-plate-armor"];
    for (codes, level, [flat, share], [slows, hunger, sways]) in [
        (&[leather][..], 2, [0.5, 0.25], [0.05, 0.05, 0.]),
        (&[quilt], 2, [1., 0.15], [0.03, 0., 0.]),
        (&[wood], 1, [0.5, 0.2], [0.; 3]),
        // Each missing layer costs a quarter of the share, and nothing else.
        (&[scales], 3, [1., 0.225], [0.05, 0.05, 0.]),
        (&[chains], 4, [1.5, 0.2775], [0.05, 0., 0.]),
        (&[iron], 5, [2., 0.225], [0.05, 0.15, 2.]),
        (&[steel], 6, [2.5, 0.25], [0.04, 0.13, 2.]),
        (&[leather, iron], 5, [2., 0.3375], [0.1, 0.2, 2.]),
        (&[chains, iron], 5, [2., 0.3375], [0.1, 0.15, 2.]),
        (&[quilt, chains], 4, [1.5, 0.37], [0.08, 0., 0.]),
        // A complete suit is what its plates say.
        (&[leather, chains, iron], 5, [2., 0.45], [0.15, 0.2, 2.]),
        (&[quilt, scales, steel], 6, [2.5, 0.5], [0.12, 0.18, 2.]),
        // Wood over good chains stops nothing itself, and pads nothing either.
        (&[chains, wood], 4, [1.5, 0.2775], [0.05, 0., 0.]),
        (&[leather, chains, wood], 4, [1.5, 0.37], [0.1, 0.05, 0.]),
        (&[quilt, wood], 2, [1., 0.15], [0.03, 0., 0.]),
    ] {
        let suit = pack.suit(codes);
        assert_eq!(suit.level, level, "{codes:?}");
        for (actual, expected) in [
            (suit.flat, flat),
            (suit.share, share),
            (suit.slows, slows),
            (suit.hunger, hunger),
            (suit.sways, sways),
        ] {
            assert!((actual - expected).abs() < 1e-6, "{codes:?}: {suit:?}");
        }
        let pace = pack.dressed(codes).pace(&pack.0);
        assert!((pace - f64::from(1. - slows)).abs() < 1e-6, "{codes:?}");
    }
    assert_eq!(pack.dressed(&["wool-coat"]).armor(&pack.0), None);
    let bare = Inventory::default().pace(&pack.0);
    assert_eq!(bare.to_bits(), 1_f64.to_bits());
}

/// A blow meets the outermost layer. Whatever gets through one wears the next one down, up to
/// the first that is good enough.
#[test]
fn blows_wear_the_layers_from_the_outside() {
    let pack = Pack::load();
    let iron = [
        "leather-armor",
        "tin-bronze-chain-armor",
        "iron-plate-armor",
    ];
    let wood = ["leather-armor", "tin-bronze-chain-armor", "wooden-armor"];
    for (codes, level, used) in [
        (&iron[..], 1, &[0, 0, 1][..]),
        (&iron, 5, &[0, 0, 1]),
        (&iron, 6, &[1, 1, 1]),
        (&wood, 1, &[0, 0, 1]),
        (&wood, 2, &[0, 1, 1]),
        (&wood, 4, &[0, 1, 1]),
        (&wood, 5, &[1, 1, 1]),
        (&wood[..2], 4, &[0, 1]),
        (&wood[..2], 5, &[1, 1]),
        (&wood[..1], 9, &[1]),
    ] {
        let mut own = pack.dressed(codes);
        pack.hit(&mut own, 5., level);
        assert_eq!(pack.blows(codes, &own), used, "{codes:?} {level}");
    }
    // Nothing wears down by a blow that a shield stops altogether.
    let mut own = pack.dressed(&iron);
    own.offhand = Some(pack.stack("wooden-shield", 1));
    let force = Force {
        damage: 2.,
        level: 9,
    };
    let blow = Blow {
        force,
        front: true,
        raised: true,
    };
    assert_eq!(own.parry(blow, &pack.0), (0., true));
    assert_eq!(pack.blows(&iron, &own), [0; 3]);
}

/// The blow that breaks one layer still meets all of them, and the next one what is left.
#[test]
fn broken_layers_leave_the_others_alone() {
    let pack = Pack::load();
    let codes = [
        "leather-armor",
        "tin-bronze-chain-armor",
        "iron-plate-armor",
    ];
    for (broken, left) in [
        // Without plates only the chains count, and without a layer the plates count less.
        (GarmentSlot::Plate, (8. - 1.5) * (1. - 0.37)),
        (GarmentSlot::Mail, (8. - 2.) * (1. - 0.3375)),
        (GarmentSlot::Lining, (8. - 2.) * (1. - 0.3375)),
    ] {
        let mut own = pack.dressed(&codes);
        let cell = own.garments[broken.index()].as_mut().unwrap();
        cell.durability = Some(1);
        // Only a blow of the sixth level gets to every layer.
        let rest = pack.hit(&mut own, 8., 6);
        let whole = (8. - 2.) * (1. - 0.45 * 0.75);
        assert!((rest - whole).abs() < 1e-5, "{broken:?}: {rest}");
        for (part, code) in GarmentSlot::ARMOR.into_iter().zip(codes) {
            let life = pack.garment(code).life - 1;
            let worn = own.garments[part.index()];
            let worn = worn.and_then(|it| it.durability);
            assert_eq!(worn, (part != broken).then_some(life), "{broken:?}");
        }
        let rest = pack.hit(&mut own, 8., 4);
        assert!((rest - left).abs() < 1e-5, "{broken:?}: {rest}");
    }
}

/// Each kind of armor goes to its own place with one click, and never to another one.
#[test]
fn layers_have_slots_of_their_own() {
    let pack = Pack::load();
    let shift = |slot| InventoryAction::Click {
        slot,
        button: voxelith_core::ClickButton::Left,
        shift: true,
    };
    for (codes, index) in [
        (["leather-armor", "gambeson"], 2),
        (["copper-scale-armor", "tin-bronze-chain-armor"], 3),
        (["wooden-armor", "iron-plate-armor"], 4),
    ] {
        let [old, new] = codes.map(|code| pack.stack(code, 1));
        let mut own = Inventory::default();
        own.hotbar[0] = Some(old);
        own.hotbar[1] = Some(new);
        own.apply(&shift(SlotRef::Hotbar(0)), &pack.0).unwrap();
        assert_eq!(own.garments[index], Some(old));
        assert_eq!(own.stacks().count(), 2);
        // Number keys and the pointer exchange what is there already.
        let place = SlotRef::Garment(index as u8);
        let swap = InventoryAction::Swap {
            slot: place,
            with: voxelith_core::HeldSlot::Hotbar(1),
        };
        own.apply(&swap, &pack.0).unwrap();
        assert_eq!(
            (own.garments[index], own.hotbar[1]),
            (Some(new), Some(old))
        );
        own.cursor = own.hotbar[1].take();
        let click = InventoryAction::Click {
            slot: place,
            button: voxelith_core::ClickButton::Left,
            shift: false,
        };
        own.apply(&click, &pack.0).unwrap();
        assert_eq!((own.garments[index], own.cursor), (Some(old), Some(new)));
        for other in (0..5).filter(|it| usize::from(*it) != index) {
            let click = InventoryAction::Click {
                slot: SlotRef::Garment(other),
                button: voxelith_core::ClickButton::Left,
                shift: false,
            };
            own.idle(&click, &pack.0);
        }
        own.cursor = None;
        own.apply(&shift(place), &pack.0).unwrap();
        assert_eq!(own.garments, [None; 5]);
        assert_eq!(own.stacks().collect::<Vec<_>>(), [&old]);
    }
}

/// Every layer comes back from the disk as worn and as colorful as it was.
#[test]
fn layers_survive_a_save() {
    let pack = Pack::load();
    let codes = [
        "wool-coat",
        "flax-trousers",
        "gambeson",
        "black-bronze-chain-armor",
        "steel-plate-armor",
    ];
    let mut own = pack.dressed(&codes);
    for (cell, left) in own.garments.iter_mut().zip([9, 8, 7, 6, 5]) {
        cell.as_mut().unwrap().durability = Some(left);
    }
    own.garments[2].as_mut().unwrap().tint = Some(voxelith_core::Dye::Sky);
    let saved = SavedInventory::from((&own, &pack.0));
    let text = serde_json::to_string(&saved).unwrap();
    let read: SavedInventory = serde_json::from_str(&text).unwrap();
    assert!(read.is_valid());
    assert_eq!(read.resolve(&pack.0), own);
}

/// Everything of metal is repaired on an anvil with its own bits, plates too, and each layer
/// counts its repairs alone. The rest takes what it is made of.
#[test]
fn every_layer_is_repaired_by_itself() {
    let pack = Pack::load();
    for (code, bits, anvil, life) in [
        ("copper-scale-armor", "copper-bits", 2, 152),
        ("tin-bronze-chain-armor", "tin-bronze-bits", 2, 304),
        ("iron-plate-armor", "iron-bits", 3, 456),
        ("steel-plate-armor", "steel-bits", 4, 608),
    ] {
        let mut own = Inventory::default();
        let worn = ItemStack {
            durability: Some(3),
            ..pack.stack(code, 1)
        };
        own.hotbar[0] = Some(worn);
        own.offhand = Some(pack.stack("steel-hammer", 1));
        own.backpack[0] = Some(pack.stack(bits, 21));
        let mending = own.mending((anvil, false), &pack.0);
        let mending = mending.expect(code).expect(code);
        assert_eq!((mending.bits, mending.mended.mends), (20, 1), "{code}");
        own.mend(&mending, true);
        let mended = own.hotbar[0].unwrap();
        assert_eq!(mended.durability, Some(life), "{code}");
        assert_eq!(own.backpack[0].unwrap().count, 1, "{code}");
    }
    for (code, patch, life) in [
        ("leather-armor", "leather", 33),
        ("gambeson", "linen-cloth", 28),
    ] {
        let worn = ItemStack {
            durability: Some(3),
            ..pack.stack(code, 1)
        };
        let mut own = Inventory::default();
        own.craft[0] = Some(worn);
        own.craft[1] = Some(pack.stack(patch, 1));
        let mended = own.craft_output(&pack.0).expect(code);
        assert_eq!(mended.durability, Some(life), "{code}");
    }
}
