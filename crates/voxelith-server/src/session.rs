use std::time::Duration;

use bevy::{
    ecs::system::SystemParam, platform::collections::HashSet, prelude::*,
};
use bevy_replicon::prelude::*;
use voxelith_protocol::{
    Hello, PROTOCOL_VERSION, PlayerName, PlayerPose, Rejected, Welcome,
};

use crate::{
    ServerConfig, WorldClock, WorldSave, save::SaveQueue, streaming::Interest,
    world::Registry,
};

/// Resolve input from a transport entity to its replicated player.
#[derive(Component)]
pub(crate) struct Session {
    pub player: Entity,
    pub last_move: Option<Duration>,
}

#[derive(SystemParam)]
pub(crate) struct Handshake<'w> {
    welcomes: MessageWriter<'w, ToClients<Welcome>>,
    rejections: MessageWriter<'w, ToClients<Rejected>>,
    disconnects: MessageWriter<'w, DisconnectRequest>,
}

/// Read the validated world resources needed to admit a player.
#[derive(SystemParam)]
pub(crate) struct Admission<'w> {
    config: Res<'w, ServerConfig>,
    clock: Res<'w, WorldClock>,
    registry: Res<'w, Registry>,
    // Read the same identity as movement and interest clipping.
    save: Res<'w, WorldSave>,
}

impl Admission<'_> {
    /// Refuse broken player files instead of spawning over their saved data.
    fn pose(
        &self,
        hello: &Hello,
        pending: &SaveQueue,
    ) -> Result<PlayerPose, String> {
        if hello.protocol_version != PROTOCOL_VERSION {
            return Err(format!(
                "Unsupported protocol {}, expected {PROTOCOL_VERSION}",
                hello.protocol_version
            ));
        }
        pending
            .resume(&hello.player_name)
            .map(|saved| {
                saved.unwrap_or_else(|| PlayerPose {
                    // Returning players keep their saved pose.
                    position: self.save.spawn(),
                    yaw: 0.,
                    pitch: 0.,
                })
            })
            .map_err(|err| {
                tracing::error!("cannot load player: {err}");
                "Invalid player name or unreadable player save".into()
            })
    }
}

impl Session {
    /// Accept one greeting per authorized client, or flush a reason before closing.
    pub fn hello(
        mut commands: Commands<'_, '_>,
        clients: Query<'_, '_, (), (With<AuthorizedClient>, Without<Self>)>,
        mut greetings: MessageReader<'_, '_, FromClient<Hello>>,
        mut replies: Handshake<'_>,
        admission: Admission<'_>,
        pending: Res<'_, SaveQueue>,
    ) {
        // Session insertion is deferred until the system finishes.
        let mut handled = HashSet::new();
        for hello in greetings.read() {
            let ClientId::Client(client) = hello.client_id else {
                continue;
            };
            if !clients.contains(client) || !handled.insert(client) {
                continue;
            }
            let targets = SendTargets::Single(hello.client_id);
            // Validate the name and load the actual spawn before creating entities.
            let pose = match admission.pose(hello, &pending) {
                Ok(pose) => pose,
                Err(reason) => {
                    replies.rejections.write(ToClients {
                        targets,
                        message: Rejected { reason },
                    });
                    replies.disconnects.write(DisconnectRequest { client });
                    continue;
                },
            };
            let player = commands
                .spawn((
                    Replicated,
                    PlayerName(hello.player_name.clone()),
                    pose,
                ))
                .id();
            // Clamp once so the welcome matches the lifetime of this subscription.
            let view_radius =
                hello.view_radius.min(admission.config.view_radius).max(1);
            commands.entity(client).insert((
                Self {
                    player,
                    last_move: None,
                },
                Interest::builder().radius(view_radius).build(),
            ));
            replies.welcomes.write(ToClients {
                targets,
                // Use the reopened world's limit, even if the new-world default changed.
                message: Welcome::builder()
                    .block_codes(admission.registry.0.codes())
                    // Returning players resume their saved view and the current world time.
                    .pose(pose)
                    .calendar(admission.clock.calendar())
                    .time(admission.clock.time())
                    .climate_seed(admission.save.climate_seed())
                    // Terrain and weather share a fixed latitude scale.
                    .polar_equator_distance(admission.save.polar_equator_distance())
                    .view_radius(view_radius)
                    .border(admission.save.border())
                    .build(),
            });
            tracing::info!("client {client} connected as player {player}");
        }
    }

    /// Retire the player's replicated entity while the connection still owns it.
    pub fn disconnect(
        remove: On<'_, '_, Remove<Self>>,
        sessions: Query<'_, '_, &Self>,
        players: Query<'_, '_, (&PlayerName, &PlayerPose)>,
        clock: Res<'_, WorldClock>,
        mut pending: ResMut<'_, SaveQueue>,
        mut commands: Commands<'_, '_>,
    ) {
        if let Ok(session) = sessions.get(remove.entity) {
            // The removal observer is the last point where the pose is available.
            if let Ok((name, pose)) = players.get(session.player) {
                // Freeze the final pose before despawning, without blocking removal.
                if let Err(err) = pending.player(&name.0, pose, clock.time()) {
                    tracing::error!("cannot queue departing player: {err}");
                }
            }
            commands.entity(session.player).try_despawn();
            tracing::info!(
                "client {} disconnected from player {}",
                remove.entity,
                session.player
            );
        }
    }
}
