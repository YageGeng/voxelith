//! Cracked vessels: a touch breaks them, and only then their loot exists.
use bevy::prelude::*;
use voxelith_core::{BlockId, BlockPos, GameMode, ItemId};
use voxelith_protocol::MiningTarget;

use super::harness::Harness;

/// Bare hands break a vessel at once, and digging away its ground does as well. Whoever
/// plays in creative mode finds nothing in it.
#[test]
fn vessels_break_and_pay_once() {
    let mut h = Harness::playing(1);
    let pos = BlockPos(Harness::target(h.spawn).0 + IVec3::X * 2);
    let floor = BlockPos(pos.0 - IVec3::Y);
    for (code, target, mode, pays) in [
        ("base:cracked-vessel-ore", pos, GameMode::Survival, true),
        ("base:cracked-vessel-tools", pos, GameMode::Survival, true),
        ("base:cracked-vessel-arctic", pos, GameMode::Creative, false),
        // Only the floor is the work of the creative player.
        (
            "base:cracked-vessel-arctic",
            floor,
            GameMode::Creative,
            true,
        ),
    ] {
        h.player(0).mode = mode;
        h.stamp(floor, h.id("base:planks"));
        h.stamp(pos, h.id(code));
        h.pump(2);
        let before = h.drops().len();
        h.send(0, MiningTarget::from(Some(target)));
        h.pump(3);
        assert_eq!(h.block(pos), BlockId::AIR, "{code}");
        h.send(0, MiningTarget::from(None));
        h.pump(2);
        let found: Vec<_> =
            h.drops()[before..].iter().map(|it| it.stack).collect();
        let def = h.content.blocks.def(h.id(code)).unwrap();
        let loot = def.mining.loot.as_ref().unwrap();
        let draws = usize::from(*loot.draws.end());
        assert_eq!(!found.is_empty(), pays, "{code}");
        assert!(found.len() <= draws, "{code}: {found:?}");
        for stack in found {
            let known = |item: ItemId| {
                loot.entries.iter().any(|entry| entry.item == item)
            };
            assert!(known(stack.item), "{code}: {stack:?}");
            let item = h.content.items.def(stack.item).unwrap();
            assert_eq!(stack.spoil.is_some(), item.food.is_some());
            assert!(stack.durability <= item.durability());
        }
    }
}
