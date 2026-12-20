use std::sync::Mutex;

use async_channel::{Receiver, Sender, TryRecvError};
use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_replicon::{bytes::Bytes, prelude::*};

type Packet = (usize, Bytes);

#[derive(Component)]
struct Connection {
    outgoing: Sender<Packet>,
    incoming: Receiver<Packet>,
}

// Bevy retains plugins after build. Move each endpoint into the world exactly
// once so removing a connection closes its channels even while the app lives.
pub struct LocalEndpoint(Mutex<Option<Connection>>);

impl LocalEndpoint {
    /// Transfer channel ownership once, even though Bevy retains the plugin.
    fn take(&self) -> Connection {
        self.0
            .lock()
            .expect("local endpoint lock")
            .take()
            .expect("local endpoint already installed")
    }
}

/// In-process transport for independent server and client apps.
pub struct LocalTransport;

impl LocalTransport {
    /// Create two exclusive endpoints that can move to different app threads.
    pub fn pair() -> (LocalEndpoint, LocalEndpoint) {
        let (to_client, from_server) = async_channel::unbounded();
        let (to_server, from_client) = async_channel::unbounded();
        (
            LocalEndpoint(Mutex::new(Some(Connection {
                outgoing: to_client,
                incoming: from_client,
            }))),
            LocalEndpoint(Mutex::new(Some(Connection {
                outgoing: to_server,
                incoming: from_server,
            }))),
        )
    }
}

/// Add one local connection per plugin to the same server.
pub struct LocalServerPlugin(pub LocalEndpoint);

#[derive(Resource, Default)]
struct LocalServer(Vec<Connection>);

impl Plugin for LocalServerPlugin {
    /// Allow separate local peers to share the server's packet pump.
    fn is_unique(&self) -> bool {
        false
    }

    /// Queue the endpoint for acceptance and install the shared systems once.
    fn build(&self, app: &mut App) {
        let connection = self.0.take();
        app.world_mut().init_resource::<LocalServer>();
        app.world_mut()
            .resource_mut::<LocalServer>()
            .0
            .push(connection);
        if app.is_plugin_added::<Self>() {
            return;
        }
        app.add_systems(
            PreUpdate,
            (
                LocalServer::accept.run_if(resource_added::<LocalServer>),
                ServerPackets::receive.run_if(resource_exists::<LocalServer>),
                LocalServer::stop.run_if(resource_removed::<LocalServer>),
            )
                .in_set(ServerSystems::ReceivePackets),
        )
        .add_systems(
            PostUpdate,
            ServerPackets::send
                .run_if(resource_exists::<LocalServer>)
                .in_set(ServerSystems::SendPackets),
        );
    }
}

impl LocalServer {
    const MAX_PACKET_SIZE: usize = 1200;
    /// Start the listener and give each live endpoint its own Replicon entity.
    fn accept(
        mut commands: Commands<'_, '_>,
        mut server: ResMut<'_, Self>,
        mut state: ResMut<'_, NextState<ServerState>>,
    ) {
        state.set(ServerState::Running);
        for connection in server.0.drain(..) {
            if !connection.incoming.is_closed() {
                commands.spawn((
                    ConnectedClient {
                        max_size: Self::MAX_PACKET_SIZE,
                    },
                    connection,
                ));
            }
        }
    }

    /// Let Replicon clean up all connections when the listener goes away.
    fn stop(mut state: ResMut<'_, NextState<ServerState>>) {
        state.set(ServerState::Stopped);
    }
}

#[derive(SystemParam)]
struct ServerPackets<'w, 's> {
    commands: Commands<'w, 's>,
    messages: ResMut<'w, ServerMessages>,
    clients: Query<'w, 's, (Entity, &'static Connection)>,
}

impl ServerPackets<'_, '_> {
    /// Associate each incoming packet with its sender and reap closed peers.
    fn receive(mut packets: ServerPackets<'_, '_>) {
        for (client, connection) in &packets.clients {
            loop {
                match connection.incoming.try_recv() {
                    Ok((channel, bytes)) => {
                        packets.messages.insert_received(client, channel, bytes)
                    },
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Closed) => {
                        packets.commands.entity(client).despawn();
                        break;
                    },
                }
            }
        }
    }

    /// Route each packet before acting on disconnect requests for this frame.
    fn send(
        mut packets: ServerPackets<'_, '_>,
        mut disconnects: MessageReader<'_, '_, DisconnectRequest>,
    ) {
        for (client, channel, bytes) in packets.messages.drain_sent() {
            if let Ok((_, connection)) = packets.clients.get(client)
                && connection.outgoing.try_send((channel, bytes)).is_err()
            {
                packets.commands.entity(client).try_despawn();
            }
        }
        for request in disconnects.read() {
            if packets.clients.contains(request.client) {
                packets.commands.entity(request.client).try_despawn();
            }
        }
    }
}

/// Install one set of pumps shared by all sessions in this client app.
pub struct LocalClientPlugin;

#[derive(Resource)]
pub struct LocalClient(Connection);

impl From<LocalEndpoint> for LocalClient {
    /// Give the active session exclusive ownership of this endpoint's channels.
    fn from(endpoint: LocalEndpoint) -> Self {
        Self(endpoint.take())
    }
}

impl Plugin for LocalClientPlugin {
    /// Sessions replace only the LocalClient resource, never the packet systems.
    fn build(&self, app: &mut App) {
        app.add_systems(
            PreUpdate,
            (
                ClientPackets::receive.run_if(resource_exists::<LocalClient>),
                LocalClient::disconnect.run_if(resource_removed::<LocalClient>),
            )
                .chain()
                .in_set(ClientSystems::ReceivePackets),
        )
        .add_systems(
            PostUpdate,
            ClientPackets::send
                .run_if(resource_exists::<LocalClient>)
                .in_set(ClientSystems::SendPackets),
        );
    }
}

#[derive(SystemParam)]
struct ClientPackets<'w> {
    client: Res<'w, LocalClient>,
    messages: ResMut<'w, ClientMessages>,
}

impl ClientPackets<'_> {
    /// Connect on insertion and drain queued bytes before reporting end of stream.
    fn receive(
        mut commands: Commands<'_, '_>,
        mut packets: ClientPackets<'_>,
        mut state: ResMut<'_, NextState<ClientState>>,
    ) {
        if packets.client.is_added() {
            state.set(ClientState::Connected);
        }
        loop {
            match packets.client.0.incoming.try_recv() {
                Ok((channel, bytes)) => {
                    packets.messages.insert_received(channel, bytes)
                },
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Closed) => {
                    commands.remove_resource::<LocalClient>();
                    break;
                },
            }
        }
    }

    /// Transfer owned packets without blocking the app on the server thread.
    fn send(mut packets: ClientPackets<'_>) {
        for packet in packets.messages.drain_sent() {
            if packets.client.0.outgoing.try_send(packet).is_err() {
                // The server may have queued a final rejection since PreUpdate.
                // Let the next receive drain it before removing the resource.
                break;
            }
        }
    }
}

impl LocalClient {
    /// Trigger Replicon's cleanup after draining a closed connection.
    fn disconnect(mut state: ResMut<'_, NextState<ClientState>>) {
        state.set(ClientState::Disconnected);
    }
}
