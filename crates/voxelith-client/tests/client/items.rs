//! Check prediction and visual attachment through the real session schedule.
use super::harness::Harness;
use bevy::ecs::system::RunSystemOnce;
use bevy::{math::DVec3, prelude::*};
use voxelith_client::{ClientContent, ClientInventory, TerrainMaterial};
use voxelith_core::{
    GameMode, HeldSlot::Hotbar, Inventory, InventoryAction, ItemId, ItemStack,
};
use voxelith_protocol::{
    DroppedItem, InventoryRequest, InventorySnapshot, ItemPosition,
};

/// A rejected edit keeps the same revision and must restore exactly the original stack.
#[test]
fn prediction_reconciles_to_snapshot() {
    let Harness(mut app, _peer) = Harness::new();
    let mut inventory = Inventory::default();
    // Use stack defaults so non-food fixtures carry no spoilage.
    inventory.hotbar[0] =
        Some(ItemStack::builder().item(ItemId(1)).count(5).build());
    let snapshot = InventorySnapshot::builder()
        .ack(0)
        .revision(7)
        .inventory(inventory)
        .mode(GameMode::Survival)
        .build();
    app.world_mut().write_message(snapshot.clone());
    app.update();
    app.world_mut()
        .run_system_once(
            |mut player: ResMut<'_, ClientInventory>,
             content: Res<'_, ClientContent>| {
                // Keep this rejection on the main hand so Q uses the restored stack.
                assert!(player.predict_place(Hotbar(0), &content.0));
                assert_eq!(player.inventory.held(Hotbar(0)).unwrap().count, 4);
            },
        )
        .unwrap();
    // A duplicate rejection and an older snapshot must never add another copy.
    app.world_mut().write_message(snapshot.clone());
    app.world_mut().write_message(snapshot.clone());
    app.world_mut().write_message(
        InventorySnapshot::builder()
            .ack(0)
            .revision(6)
            .inventory(Inventory::default())
            .mode(GameMode::Creative)
            .build(),
    );
    app.update();
    let player = app.world().resource::<ClientInventory>();
    assert_eq!(player.inventory, snapshot.inventory);
    assert_eq!(player.mode, GameMode::Survival);

    // Q must consume the restored count, and Ctrl+Q must clear the remainder.
    for all in [false, true] {
        if all {
            Harness::press_key(&mut app, KeyCode::ControlRight);
        }
        Harness::press_key(&mut app, KeyCode::KeyQ);
        app.update();
        let stack = app
            .world()
            .resource::<ClientInventory>()
            .inventory
            .held(Hotbar(0));
        assert_eq!(stack.map(|s| s.count), (!all).then_some(4));
    }
    // A rejection may acknowledge both requests without incrementing the revision.
    let mut rejected = snapshot;
    rejected.ack = 2;
    app.world_mut().write_message(rejected.clone());
    app.update();
    assert_eq!(
        app.world().resource::<ClientInventory>().inventory,
        rejected.inventory
    );
}

/// Replay only the unconfirmed suffix against a pickup and then a partial acknowledgement.
#[test]
fn stale_snapshot_replays_unacked_actions() {
    let Harness(mut app, _peer) = Harness::new();
    // Keys count from the first whole frame of play.
    app.update();
    let mut inventory = Inventory::default();
    inventory.hotbar[1] =
        Some(ItemStack::builder().item(ItemId(1)).count(4).build());
    let mut snapshot = InventorySnapshot::builder()
        .ack(0)
        .revision(1)
        .inventory(inventory)
        .mode(GameMode::Survival)
        .build();
    app.world_mut().write_message(snapshot.clone());
    Harness::press_key(&mut app, KeyCode::Digit2);
    Harness::press_key(&mut app, KeyCode::KeyQ);
    app.update();
    let requests: Vec<_> = app
        .world_mut()
        .resource_mut::<Messages<InventoryRequest>>()
        .drain()
        .collect();
    assert_eq!(
        requests,
        [
            InventoryRequest {
                seq: 1,
                action: InventoryAction::Select(1),
                chest: None,
            },
            InventoryRequest {
                seq: 2,
                action: InventoryAction::Drop { all: false },
                chest: None,
            },
        ]
    );
    // A pickup precedes both requests. Then only Select has been applied.
    snapshot.inventory.hotbar[1].as_mut().unwrap().count = 7;
    for ack in [0, 1, 1, 2] {
        snapshot.ack = ack;
        snapshot.revision += 1;
        snapshot.inventory.selected = u8::from(ack != 0);
        if ack == 2 {
            snapshot.inventory.hotbar[1].as_mut().unwrap().count = 6;
        }
        app.world_mut().write_message(snapshot.clone());
        app.update();
        let player = app.world().resource::<ClientInventory>();
        assert_eq!(player.inventory.selected, 1);
        assert_eq!(player.inventory.held(Hotbar(1)).unwrap().count, 6);
        assert!(
            app.world()
                .resource::<Messages<InventoryRequest>>()
                .is_empty()
        );
    }
}

/// Attach geometry to the actual replica and refresh its light when the column arrives.
#[test]
fn dropped_item_entity_gets_mesh() {
    // A torch changes only the block nibble relative to the open-sky fallback.
    let mut session = Harness::bundled(None);
    let entity = session
        .0
        .world_mut()
        .spawn((
            DroppedItem {
                stack: ItemStack::builder().item(ItemId(1)).count(1).build(),
            },
            ItemPosition(DVec3::new(3.5, 5.125, 5.5)),
        ))
        .id();
    session.0.update();
    let world = session.0.world();
    // Only the replica moves; its single terrain layer owns the mesh and material.
    let [layer] = world.get::<Children>(entity).unwrap()[..] else {
        panic!("expected one pickup layer");
    };
    let mesh = world.get::<Mesh3d>(layer).unwrap().clone();
    assert!(
        world
            .get::<MeshMaterial3d<TerrainMaterial>>(layer)
            .is_some()
    );
    let position = world.get::<Transform>(entity).unwrap().translation;
    assert_eq!(position.xz(), Vec2::new(3.5, 5.5));
    let torch = world
        .resource::<ClientContent>()
        .0
        .blocks
        .id("base:torch")
        .unwrap();
    let pos = voxelith_core::ChunkPos(IVec3::ZERO);
    session.block(pos, torch);
    session.light(IVec2::ZERO);
    let world = session.0.world();
    let lit = world.get::<Mesh3d>(layer).unwrap();
    assert_ne!(lit.0, mesh.0);
    let assets = world.resource::<Assets<Mesh>>();
    let data = assets.get(lit).unwrap();
    let levels = data
        .attributes()
        .find_map(|(_, values)| match values {
            bevy::mesh::VertexAttributeValues::Uint8x4(values) => Some(values),
            _ => None,
        })
        .unwrap();
    assert_eq!(levels[0], [60, 52, 100, 0]);
    // Removing the torch should reuse the original sky-only mesh.
    session.block(pos, voxelith_core::BlockId::AIR);
    session.0.update();
    assert_eq!(session.0.world().get::<Mesh3d>(layer).unwrap().0, mesh.0);
}
