//! A server on a thread of its own, as single-player runs it.
use std::{
    fs,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use bevy::prelude::*;
use voxelith_climate::CalendarConfig;
use voxelith_core::{
    BlockId, GameMode, HeldSlot::Hotbar, Inventory, ItemStack,
};
use voxelith_protocol::*;
use voxelith_server::{PlayerSave, ServerHandle};

use super::{Harness, Inbox, TestWorld};

impl Harness {
    /// Drive a real client while the server ticks independently of this test.
    pub fn threaded_edit(
        save: &TestWorld,
    ) -> (ServerHandle, App, std::path::PathBuf) {
        let (server, client) = LocalTransport::pair();
        // Seed the threaded player through the same file as at admission.
        let content = save.content();
        let spawn = save.files().expect("threaded world").spawn();
        let mut inventory = Inventory::default();
        // Use stack defaults so non-food fixtures carry no spoilage.
        let rock = content.items.id("base:andesite").expect("rock item");
        inventory.hotbar[0] =
            Some(ItemStack::builder().item(rock).count(1).build());
        let player = PlayerSave::builder()
            .pose(
                PlayerPose::builder()
                    .position(spawn)
                    .yaw(0.)
                    .pitch(0.)
                    .build(),
            )
            // The stack is as old as the new world.
            .born(0.)
            .last_spoil_hour(
                CalendarConfig::default()
                    .new_world_in(Default::default())
                    .whole_hours(),
            )
            .game_mode(Some(GameMode::Creative))
            .inventory((&inventory, &*content).into())
            .build();
        let player_path = save.player_path("Ada");
        fs::write(
            &player_path,
            serde_json::to_vec(&player).expect("encode player"),
        )
        .expect("seed player");
        let mut config = save.0.clone();
        config.content = Some(Arc::clone(&content));
        let handle = ServerHandle::spawn(config, server).expect("spawn");
        let mut client = Self::client(client);
        let start = Instant::now();
        let mut sent = false;
        loop {
            client.update();
            assert!(start.elapsed() < Duration::from_secs(15), "no edit reply");
            if let Some(welcome) =
                client.world().resource::<Inbox<Welcome>>().0.first()
            {
                // Use the same coordinate as the manual harness on the live server.
                let pos = Self::target(welcome.pose.position);
                if !client
                    .world()
                    .resource::<Inbox<BlockChanged>>()
                    .0
                    .is_empty()
                {
                    let path = save.chunk_path(pos.chunk());
                    // The shutdown tests use the next player write as their barrier.
                    fs::remove_file(&player_path)
                        .expect("remove initial player");
                    return (handle, client, path);
                }
                if !sent
                    && let Some(chunk) = client
                        .world()
                        .resource::<Inbox<ChunkData>>()
                        .0
                        .iter()
                        .find(|c| c.pos == pos.chunk())
                {
                    // The threaded app owns its map, so choose a valid edit from its snapshot.
                    let current = chunk.cells.get(pos.local());
                    if current == BlockId::AIR
                        || content
                            .blocks
                            .def(current)
                            .expect("registered block")
                            .fluid
                    {
                        client.world_mut().write_message(
                            PlaceBlock::builder()
                                .pos(pos)
                                .face(voxelith_core::Face::Up)
                                .slot(Hotbar(0))
                                // The threaded server reads this same stack from the seeded save.
                                .expected_item(
                                    inventory.hotbar[0].map(|s| s.item),
                                )
                                .build(),
                        );
                    } else {
                        client
                            .world_mut()
                            .write_message(MiningTarget::from(Some(pos)));
                    }
                    sent = true;
                }
            } else {
                // Authorization happens on the other thread before game sessions.
                client.world_mut().write_message(Hello {
                    protocol_version: PROTOCOL_VERSION,
                    player_name: "Ada".into(),
                    view_radius: 8,
                });
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}
