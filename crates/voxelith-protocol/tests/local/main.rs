use std::time::Duration;

use bevy::{
    math::DVec3, prelude::*, state::app::StatesPlugin, time::TimeUpdateStrategy,
};
use bevy_replicon::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, COLUMN_CELLS, CellNote, ColumnPos, FarmStall,
};
use voxelith_protocol::*;

struct Harness<const N: usize> {
    server: App,
    clients: [App; N],
}

impl<const N: usize> Harness<N> {
    /// Advance fixed replication ticks without relying on wall-clock timing.
    fn headless() -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            StatesPlugin,
            RepliconPlugins,
            ProtocolPlugin,
        ))
        .insert_resource(TimeUpdateStrategy::ManualDuration(
            Duration::from_millis(50),
        ));
        app
    }

    /// Finish the plugins and let Replicon's protocol check authorize every peer.
    fn connected() -> Self {
        let mut server = Self::headless();
        let mut clients = std::array::from_fn(|_| {
            let (server_end, client_end) = LocalTransport::pair();
            server.add_plugins(LocalServerPlugin(server_end));
            let mut client = Self::headless();
            client
                .add_plugins(LocalClientPlugin)
                .insert_resource(LocalClient::from(client_end));
            client
        });
        for app in std::iter::once(&mut server).chain(&mut clients) {
            app.finish();
            app.cleanup();
        }
        for _ in 0..3 {
            server.update();
            for client in &mut clients {
                client.update();
            }
        }
        let world = server.world_mut();
        assert_eq!(
            world
                .query_filtered::<Entity, With<AuthorizedClient>>()
                .iter(world)
                .count(),
            N
        );
        Self { server, clients }
    }
}

impl Harness<1> {
    /// Return the connected apps and the server's address for the client.
    fn pair() -> (App, App, Entity) {
        let Self {
            mut server,
            clients: [client],
        } = Self::connected();
        let world = server.world_mut();
        let entity = world
            .query_filtered::<Entity, With<ConnectedClient>>()
            .single(world)
            .expect("one connection");
        (server, client, entity)
    }
}

/// The backend must attach the connection identity to the decoded greeting.
#[test]
fn client_message_reaches_server() {
    let (mut server, mut client, entity) = Harness::pair();
    client.world_mut().write_message(Hello {
        protocol_version: PROTOCOL_VERSION,
        player_name: "Ada".into(),
        view_radius: 5,
    });
    client.update();
    server.update();

    let mut inbox = server
        .world_mut()
        .resource_mut::<Messages<FromClient<Hello>>>();
    let hello = inbox.drain().next().expect("received greeting");
    assert_eq!(hello.client_id, ClientId::Client(entity));
    // Both endpoints must read the same messages and work out the same weather.
    assert_eq!(hello.protocol_version, 43);
    assert_eq!(hello.player_name, "Ada");
    assert_eq!(hello.view_radius, 5);
}

/// Metal takes far more bytes than the other small things in a layer.
#[test]
fn metal_counts_with_its_real_size() {
    use voxelith_core::{
        Bar, Billet, Cast, ChunkPos, ChunkStorage, Hot, ItemId, ItemStack,
        Load, LocalIndex, Melt,
    };
    let hot = Some(Hot::new(987, 1518.25));
    let billet = Billet::builder()
        .output(ItemId(300))
        .bar(Bar::WHOLE)
        .split(0)
        .struck(true)
        .build();
    let metal = ItemStack::builder()
        .item(ItemId(299))
        .count(1)
        .hot(hot)
        .load(Some(Load::Billet(billet)))
        .build();
    let melt = Melt {
        metal: ItemId(298),
        units: 1000,
    };
    let cast = Cast {
        uses: 5,
        melt: Some(melt),
        hot,
    };
    let layer = |anvils: u16, casts: u16| {
        let cells = ChunkStorage::Uniform(BlockId::AIR).into();
        let cell = |index: u16| LocalIndex(20_000 + index);
        let data = ChunkData::builder()
            .pos(ChunkPos(IVec3::ZERO))
            .cells(cells)
            .notes(
                (0..anvils)
                    .map(|it| (cell(it), CellNote::Anvil(metal)))
                    .chain(
                        (anvils..anvils + casts)
                            .map(|it| (cell(it), CellNote::Cast(cast))),
                    )
                    .collect(),
            )
            .build();
        TerrainEvent::Data(data)
    };
    let pos = BlockPos(IVec3::new(4000, 160, -4000));
    let laid = AnvilChanged {
        pos,
        stack: Some(metal),
    };
    for (event, bare) in [
        (layer(100, 0), layer(0, 0)),
        (layer(0, 100), layer(0, 0)),
        (
            TerrainEvent::Anvil(laid),
            TerrainEvent::Anvil(AnvilChanged { pos, stack: None }),
        ),
    ] {
        let bytes = |event| postcard::to_allocvec(event).unwrap().len() as f64;
        let real = bytes(&event) - bytes(&bare);
        let guess = (event.size() - bare.size()) as f64;
        let share = guess / real;
        assert!((0.8..1.6).contains(&share), "{guess} for {real} bytes");
    }
}

/// The server must be able to tell how much a client has not taken yet, or has put off.
#[test]
fn backlog_lasts_until_the_client_has_worked_it_off() {
    let (mut server, mut client, entity) = Harness::pair();
    let bytes =
        |server: &App| server.world().get::<Backlog>(entity).unwrap().bytes();
    assert_eq!(bytes(&server), 0);
    let mut storage =
        voxelith_core::ChunkStorage::Uniform(voxelith_core::BlockId::AIR);
    storage.set(voxelith_core::LocalIndex(7), voxelith_core::BlockId(1));
    let data = ChunkData::builder()
        .pos(voxelith_core::ChunkPos(IVec3::ZERO))
        .cells(storage.into())
        .build();
    let event = TerrainEvent::Data(data);
    // Zeros take less on the wire than the cells of a real landscape.
    assert!((16_384..17_000).contains(&event.size()));
    for _ in 0..3 {
        server.world_mut().write_message(ToClients {
            targets: SendTargets::Single(entity.into()),
            message: event.clone(),
        });
    }
    server.update();
    assert!(bytes(&server) > 3 * 2048);
    // Whoever has just taken the packets is still busy with them.
    client.world_mut().run_schedule(PreUpdate);
    assert!(bytes(&server) > 3 * 2048);
    client.update();
    assert_eq!(bytes(&server), 0);
    let backlog = client.world().resource::<LocalClient>().backlog().clone();
    backlog.add(500);
    assert_eq!(bytes(&server), 500);
    backlog.remove(500);
    assert_eq!(bytes(&server), 0);
}

/// Keep start and cancellation ordered and carry prediction metadata across channels.
#[test]
fn ordered_mining_and_inventory_metadata_round_trip() {
    use voxelith_core::{
        BlockId, BlockPos, ChestSlots, HeldSlot, InventoryAction, ItemId,
        ItemStack,
    };
    let (mut server, mut client, entity) = Harness::pair();
    let pos = BlockPos(IVec3::Y);
    let targets = [MiningTarget::from(Some(pos)), MiningTarget::from(None)];
    for target in targets {
        client.world_mut().write_message(target);
    }
    // Preserve item identity across independent placement and interaction channels.
    let place = PlaceBlock::builder()
        .pos(pos)
        .face(voxelith_core::Face::Up)
        .slot(HeldSlot::Hotbar(7))
        .expected_item(Some(voxelith_core::ItemId(42)))
        .build();
    client.world_mut().write_message(place);
    let clicks = [None, place.expected_item].map(|expected_item| {
        Interact::builder()
            .pos(pos)
            .slot(HeldSlot::Offhand)
            .expected_item(expected_item)
            .build()
    });
    for click in clicks {
        client.world_mut().write_message(click);
    }
    // A choice and the strokes after it must not overtake each other.
    let steps = [
        CraftAction::Choose(voxelith_core::ItemId(42)),
        CraftAction::Shape(3, 12),
        CraftAction::Shape(4, 12),
    ]
    .map(|action| Craft { pos, action });
    for step in steps {
        client.world_mut().write_message(step);
    }
    let request = InventoryRequest {
        seq: 42,
        action: InventoryAction::Select(3),
        chest: None,
    };
    client.world_mut().write_message(request.clone());
    client.update();
    server.update();

    let world = server.world_mut();
    let received: Vec<_> = world
        .resource_mut::<Messages<FromClient<MiningTarget>>>()
        .drain()
        .map(|event| event.message)
        .collect();
    assert_eq!(received, targets);
    assert_eq!(
        world
            .resource_mut::<Messages<FromClient<Interact>>>()
            .drain()
            .map(|event| event.message)
            .collect::<Vec<_>>(),
        clicks
    );
    assert_eq!(
        world
            .resource_mut::<Messages<FromClient<Craft>>>()
            .drain()
            .map(|event| event.message)
            .collect::<Vec<_>>(),
        steps
    );
    // Placement must keep its original slot even with a later selection in the same tick.
    assert_eq!(
        world
            .resource_mut::<Messages<FromClient<PlaceBlock>>>()
            .drain()
            .next()
            .unwrap()
            .message,
        place
    );
    assert_eq!(
        world
            .resource_mut::<Messages<FromClient<InventoryRequest>>>()
            .drain()
            .next()
            .unwrap()
            .message,
        request
    );
    let mut slots = ChestSlots::default();
    slots.0[4] = Some(ItemStack::builder().item(ItemId(42)).count(7).build());
    let block = BlockId(300);
    let snapshot = InventorySnapshot::builder()
        .ack(request.seq)
        .inventory(default())
        .mode(default())
        .chest(Some(
            ChestView::builder()
                .pos(pos)
                .block(block)
                .slots(slots)
                .pot(Some(4))
                .build(),
        ))
        .build();
    // The acknowledgement directly precedes the inventory on the wire. An open
    // container names its place and its kind before the contents.
    assert_eq!(
        postcard::to_allocvec(&snapshot).unwrap(),
        postcard::to_allocvec(&(
            request.seq,
            &snapshot.inventory,
            snapshot.mode,
            Some((pos, block, slots, Some(4u8))),
            snapshot.worn,
        ))
        .unwrap()
    );
    world.write_message(ToClients {
        targets: SendTargets::Single(entity.into()),
        message: snapshot.clone(),
    });
    server.update();
    client.update();
    assert_eq!(
        client
            .world_mut()
            .resource_mut::<Messages<InventorySnapshot>>()
            .drain()
            .next()
            .unwrap(),
        snapshot
    );
}

/// Preserve registry order and sub-block spawn precision over the wire.
#[test]
fn server_message_reaches_client() {
    let (mut server, mut client, entity) = Harness::pair();
    // Exercise orientation and the entire calendar payload in the same handshake.
    let pose = PlayerPose::builder()
        .position(DVec3::new(29_000_000.5, 64.0, -0.5))
        .yaw(0.5)
        .pitch(-0.25)
        .build();
    server.world_mut().write_message(ToClients {
        targets: SendTargets::Single(entity.into()),
        message: Welcome::builder()
            .block_codes(vec!["core:air".into(), "base:granite".into()])
            .item_codes(vec!["base:granite".into()])
            .fingerprint(u64::MAX)
            .game_mode(voxelith_core::GameMode::Creative)
            .pose(pose)
            .calendar(default())
            .time(
                voxelith_climate::CalendarConfig::default()
                    .new_world_in(Default::default()),
            )
            .climate_seed(u64::MAX)
            .view_radius(8)
            .border(29_000_100)
            .build(),
    });
    server.update();
    client.update();

    let mut inbox = client.world_mut().resource_mut::<Messages<Welcome>>();
    let welcome = inbox.drain().next().expect("received welcome");
    assert_eq!(welcome.block_codes, ["core:air", "base:granite"]);
    assert_eq!(welcome.item_codes, ["base:granite"]);
    assert_eq!(welcome.game_mode, voxelith_core::GameMode::Creative);
    assert_eq!(welcome.pose, pose);
    assert_eq!(welcome.climate_seed, u64::MAX);
    assert_eq!(
        welcome.time,
        voxelith_climate::CalendarConfig::default()
            .new_world_in(Default::default())
    );
    assert_eq!(welcome.view_radius, 8);
    // A non-default limit must survive the transport alongside the spawn.
    assert_eq!(welcome.border, 29_000_100);
}

/// Exercise rounding ties and saturation beyond the normal terrain range.
#[test]
fn climate_rounds_and_clamps_every_field() {
    // Build the shared grid directly so protocol tests require no generator.
    let mut grid = voxelith_climate::ClimateGrid {
        temperature: Box::new([0.; COLUMN_CELLS]),
        rainfall: Box::new([0.; COLUMN_CELLS]),
        sea: Box::new([0.; COLUMN_CELLS]),
    };
    grid.temperature[..4].copy_from_slice(&[-100., -0.25, 0.25, 100.]);
    grid.rainfall[..4].copy_from_slice(&[-1., 0., 0.5, 2.]);
    grid.sea[..4].copy_from_slice(&[2., 0.25, 0., -1.]);
    let wire = ColumnClimate::from((ColumnPos::default(), &grid));
    assert_eq!(wire.temperature[..4], [i8::MIN, -1, 1, i8::MAX]);
    assert_eq!(wire.rainfall[..4], [0, 0, 128, 255]);
    assert_eq!(wire.sea[..4], [255, 64, 0, 0]);
    // Pin decoding independently of the server's exact wire comparisons.
    assert!((wire.temperature_at(1, 0) + 0.5).abs() < f32::EPSILON);
    assert!((wire.rainfall_at(2, 0) - 128. / 255.).abs() < f32::EPSILON);
    assert!((wire.sea_at(1, 0) - 64. / 255.).abs() < f32::EPSILON);
}

/// Both player components must arrive on the same replicated entity.
#[test]
fn player_entity_replicates() {
    let (mut server, mut client, _) = Harness::pair();
    let pose = PlayerPose::builder()
        .position(DVec3::Y)
        .yaw(0.25)
        .pitch(-0.5)
        .build();
    server
        .world_mut()
        .spawn((Replicated, PlayerName("Ada".into()), pose));
    server.update();
    client.update();

    let world = client.world_mut();
    // Replicon marks the receiving entity with Remote on the client.
    let (name, received) = world
        .query_filtered::<(&PlayerName, &PlayerPose), With<Remote>>()
        .single(world)
        .expect("one replicated player");
    assert_eq!(name.0, "Ada");
    assert_eq!(*received, pose);
}

/// Dropping the client must release the server's connection entity.
#[test]
fn dropping_client_disconnects() {
    let (mut server, client, entity) = Harness::pair();
    drop(client);
    server.update();
    assert!(!server.world().entities().contains(entity));
    assert_eq!(
        *server.world().resource::<State<ServerState>>().get(),
        ServerState::Running
    );
}

/// A closed server channel must leave the connected state on the client.
#[test]
fn dropping_server_disconnects() {
    let (server, mut client, _) = Harness::pair();
    drop(server);
    client.update();
    assert_eq!(
        *client.world().resource::<State<ClientState>>().get(),
        ClientState::Disconnected
    );
}

/// Flush a final reason even if no replication tick runs before disconnect.
#[test]
fn rejection_precedes_disconnect() {
    let (mut server, mut client, entity) = Harness::pair();
    server.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
    server.world_mut().write_message(ToClients {
        targets: SendTargets::Single(entity.into()),
        message: Rejected {
            reason: "unsupported version".into(),
        },
    });
    server
        .world_mut()
        .write_message(DisconnectRequest { client: entity });
    server.update();
    assert!(!server.world().entities().contains(entity));
    client.update();
    let reason = client
        .world_mut()
        .resource_mut::<Messages<Rejected>>()
        .drain()
        .next()
        .expect("rejection before closing");
    assert_eq!(reason.reason, "unsupported version");
    client.update();
    assert_eq!(
        *client.world().resource::<State<ClientState>>().get(),
        ClientState::Disconnected
    );
}

/// A direct reply must never reach another connection on the same server.
#[test]
fn targeted_messages_stay_on_their_connection() {
    let Harness {
        mut server,
        clients: [mut alice, mut bob],
    } = Harness::connected();
    alice.world_mut().write_message(PlayerMove(
        PlayerPose::builder()
            .position(DVec3::X)
            .yaw(0.0)
            .pitch(0.0)
            .build(),
    ));
    alice.update();
    server.update();
    let movement = server
        .world_mut()
        .resource_mut::<Messages<FromClient<PlayerMove>>>()
        .drain()
        .next()
        .expect("Alice's movement");
    server.world_mut().write_message(ToClients {
        targets: SendTargets::Single(movement.client_id),
        message: Correction {
            position: DVec3::ZERO,
        },
    });
    server.update();
    alice.update();
    bob.update();
    assert_eq!(alice.world().resource::<Messages<Correction>>().len(), 1);
    assert!(bob.world().resource::<Messages<Correction>>().is_empty());
}

/// A failed client write must not discard a reply queued after its last read.
#[test]
fn rejection_survives_concurrent_client_send() {
    let (mut server, mut client, entity) = Harness::pair();
    // Interleave the server tick between the two client packet systems.
    client.world_mut().run_schedule(PreUpdate);
    client.world_mut().write_message(PlayerMove(
        PlayerPose::builder()
            .position(DVec3::ZERO)
            .yaw(0.0)
            .pitch(0.0)
            .build(),
    ));
    server.world_mut().write_message(ToClients {
        targets: SendTargets::Single(entity.into()),
        message: Rejected {
            reason: "closed".into(),
        },
    });
    server
        .world_mut()
        .write_message(DisconnectRequest { client: entity });
    server.update();
    client.world_mut().run_schedule(PostUpdate);
    client.update();
    assert_eq!(client.world().resource::<Messages<Rejected>>().len(), 1);
    assert_eq!(
        *client.world().resource::<State<ClientState>>().get(),
        ClientState::Disconnected
    );
}

/// Only movement may opt out of reliable, ordered delivery.
#[test]
fn protocol_delivery_guarantees() {
    use bevy_replicon::shared::message::registry::RemoteMessageRegistry;

    let app = Harness::<1>::headless();
    let registry = app.world().resource::<RemoteMessageRegistry>();
    let channels = app.world().resource::<RepliconChannels>();
    // A bidirectional registration would let Replicon echo replies as new requests.
    assert_eq!(registry.server_message_channel::<ViewDistance>(), None);
    assert_eq!(
        registry.client_message_channel::<ViewDistanceConfirmed>(),
        None
    );
    let movement = registry
        .client_message_channel::<PlayerMove>()
        .expect("movement channel");
    assert_eq!(channels.client_channels()[movement], Channel::Unreliable);
    for id in [
        registry.client_message_channel::<Hello>(),
        // Both controls must preserve the final setting in a burst.
        registry.client_message_channel::<ViewDistance>(),
        registry.client_message_channel::<Pause>(),
        // Interact joins the other independently ordered action streams.
        registry.client_message_channel::<InventoryRequest>(),
        registry.client_message_channel::<MiningTarget>(),
        registry.client_message_channel::<PlaceBlock>(),
        registry.client_message_channel::<Interact>(),
        // Survival actions must preserve holds, cancellations and respawn requests.
        registry.client_message_channel::<HoldUse>(),
        registry.client_message_channel::<Respawn>(),
    ] {
        assert_eq!(
            channels.client_channels()[id.expect("client channel")],
            Channel::Ordered
        );
    }
    for id in [
        registry.server_message_channel::<Welcome>(),
        // Confirmations cannot overtake an earlier radius.
        registry.server_message_channel::<ViewDistanceConfirmed>(),
        registry.server_message_channel::<InventorySnapshot>(),
        registry.server_message_channel::<Rejected>(),
        registry.server_message_channel::<TimeSync>(),
        // Snapshots, edits and unloads must keep their relative order.
        registry.server_message_channel::<TerrainEvent>(),
        registry.server_message_channel::<Correction>(),
        // Hit feedback is delivered separately from replicated meters.
        registry.server_message_channel::<Hurt>(),
    ] {
        assert_eq!(
            channels.server_channels()[id.expect("server channel")],
            Channel::Ordered
        );
    }
}

/// Both sides must measure the eye and collision box from the player's feet.
#[test]
fn player_geometry_uses_feet() {
    let pose = PlayerPose::builder()
        .position(DVec3::new(1., 2., 3.))
        .yaw(0.)
        .pitch(0.)
        .build();
    let bounds = pose.bounds();
    assert!(bounds.min.abs_diff_eq(DVec3::new(0.7, 2., 2.7), 1e-6));
    assert!(bounds.max.abs_diff_eq(DVec3::new(1.3, 3.8, 3.3), 1e-6));
    assert!(pose.eye().abs_diff_eq(DVec3::new(1., 3.62, 3.), 1e-6));
}

/// Reject bad session rates and out-of-range cells before Bevy delivers messages.
#[test]
fn invalid_wire_values_fail_deserialization() {
    use std::collections::BTreeMap;

    use voxelith_climate::CalendarConfig;
    use voxelith_core::{
        BlockId, BlockPos, CELL_COUNT, ChunkCells, ChunkPos, ChunkStorage,
        LocalIndex,
    };
    // No client can smuggle a text past the rule of the signs.
    let pos = BlockPos(IVec3::ZERO);
    for (text, valid) in [
        ("营".repeat(48), true),
        ("a".repeat(49), false),
        ("\n".repeat(4), false),
        ("a\tb".into(), false),
    ] {
        let write = postcard::to_allocvec(&(pos, &text)).unwrap();
        let sent = postcard::from_bytes::<WriteSign>(&write);
        assert_eq!(sent.is_ok(), valid, "{text:?}");
        let change = postcard::from_bytes::<SignChanged>(&write);
        assert_eq!(change.is_ok(), valid, "{text:?}");
    }
    for calendar in [
        CalendarConfig {
            days_per_month: 0,
            ..default()
        },
        CalendarConfig {
            minutes_per_day: f64::NAN,
            ..default()
        },
    ] {
        let bytes = postcard::to_allocvec(&calendar).unwrap();
        postcard::from_bytes::<CalendarConfig>(&bytes).unwrap_err();
    }
    for (raw, valid) in [
        ((CELL_COUNT - 1) as u16, true),
        (CELL_COUNT as u16, false),
        (u16::MAX, false),
    ] {
        let batch = BlockBatch {
            chunk: ChunkPos(IVec3::ZERO),
            // Keep testing the index boundary with a complete v11 cell.
            changes: vec![(LocalIndex(raw), BlockId::AIR.into())],
        };
        let bytes = postcard::to_allocvec(&batch).unwrap();
        assert_eq!(postcard::from_bytes::<BlockBatch>(&bytes).is_ok(), valid);

        // The keys of inner blocks must pass the same check as batch entries.
        let mut cells = ChunkCells::from(ChunkStorage::Uniform(BlockId(1)));
        cells.inner = BTreeMap::from([(LocalIndex(raw), BlockId(2))]).into();
        let chunk = ChunkData::builder()
            .pos(batch.chunk)
            .cells(cells)
            .tended(BTreeMap::from([(LocalIndex(7), 870)]))
            .farms(BTreeMap::from([(
                LocalIndex(9),
                FarmView::builder()
                    .moisture(75)
                    .nutrients([40, 65, 52])
                    .ash(5)
                    .feed([20, 20, 0])
                    .stall(Some(FarmStall::Cold))
                    .build(),
            )]))
            .build();
        let bytes = postcard::to_allocvec(&chunk).unwrap();
        assert_eq!(
            postcard::from_bytes::<ChunkData>(&bytes).ok(),
            valid.then_some(chunk)
        );
    }
}
