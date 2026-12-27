use std::time::Duration;

use bevy::{
    ecs::system::SystemParam, platform::collections::HashSet, prelude::*,
};
use bevy_replicon::prelude::*;
use voxelith_core::GameMode;
use voxelith_protocol::{
    Hello, PROTOCOL_VERSION, PlayerName, PlayerPose, Rejected,
    ReplicatedVitals, Welcome,
};

use crate::{
    PlayerInventory, PlayerSave, PlayerVitals, ServerConfig, WorldClock,
    WorldRules, WorldSave,
    deeds::Record,
    environment::Environment,
    movement::Allowance,
    save::{ModeOverride, SaveQueue, SavedPlayer},
    sleep::RespawnBed,
    spoilage::Spoilage,
    streaming::Interest,
    wildlife::Arms,
    world::Registry,
};

/// Resolve input from a transport entity to its replicated player.
#[derive(Component)]
pub(crate) struct Session {
    pub player: Entity,
    pub allowance: Allowance,
    // Track accepted samples separately because a burst can span multiple server ticks.
    pub horizontal_motion: Option<(f64, Duration, u32)>,
}

/// Send a reason ahead of every disconnect that the server starts.
#[derive(SystemParam)]
pub(crate) struct Refusals<'w> {
    rejections: MessageWriter<'w, ToClients<Rejected>>,
    disconnects: MessageWriter<'w, DisconnectRequest>,
}

impl Refusals<'_> {
    /// Close one connection after its reason has been flushed.
    pub(crate) fn refuse(&mut self, client: Entity, reason: impl Into<String>) {
        self.rejections.write(ToClients {
            targets: SendTargets::Single(client.into()),
            message: Rejected {
                reason: reason.into(),
            },
        });
        self.disconnects.write(DisconnectRequest { client });
    }
}

/// Read the validated world resources needed to admit a player.
#[derive(SystemParam)]
pub(crate) struct Admission<'w> {
    config: Res<'w, ServerConfig>,
    clock: Res<'w, WorldClock>,
    registry: Res<'w, Registry>,
    // Admission can precede the first published climate grid.
    environment: Res<'w, Environment>,
    // The player inherits the saved world defaults unless a player file overrides them.
    rules: Res<'w, WorldRules>,
    // Spawn and weather seed are derived by the terrain generator.
    save: Res<'w, WorldSave>,
}

impl Admission<'_> {
    /// Refuse broken player files instead of spawning over their saved data.
    fn player(
        &self,
        hello: &Hello,
        pending: &SaveQueue,
    ) -> Result<PlayerSave, String> {
        if hello.protocol_version != PROTOCOL_VERSION {
            return Err(format!(
                "Unsupported protocol {}, expected {PROTOCOL_VERSION}",
                hello.protocol_version
            ));
        }
        pending
            .resume(&hello.player_name)
            .map(|saved| {
                // Only first-time players receive fresh vitals at the world spawn.
                saved.unwrap_or_else(|| {
                    PlayerSave::builder()
                        .inventory(default())
                        .last_spoil_hour(self.clock.time().whole_hours())
                        .born(self.clock.time().total_hours)
                        .pose(
                            PlayerPose::builder()
                                .position(self.save.spawn())
                                .yaw(0.)
                                .pitch(0.)
                                .build(),
                        )
                        .build()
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
        players: Query<'_, '_, &PlayerName>,
        mut greetings: MessageReader<'_, '_, FromClient<Hello>>,
        (mut welcomes, mut refusals): (
            MessageWriter<'_, ToClients<Welcome>>,
            Refusals<'_>,
        ),
        (admission, pending): (Admission<'_>, Res<'_, SaveQueue>),
    ) {
        if greetings.is_empty() {
            return;
        }
        // Session insertion is deferred until the system finishes.
        let mut handled = HashSet::new();
        // Two players on one file would double what it holds, and overwrite each other.
        let mut files: HashSet<_> = players
            .iter()
            .filter_map(|name| WorldSave::file_name(&name.0).ok())
            .collect();
        for hello in greetings.read() {
            let ClientId::Client(client) = hello.client_id else {
                continue;
            };
            if !clients.contains(client) || !handled.insert(client) {
                continue;
            }
            let targets = SendTargets::Single(hello.client_id);
            let file = WorldSave::file_name(&hello.player_name).ok();
            if file.as_ref().is_some_and(|file| files.contains(file)) {
                let name = &hello.player_name;
                tracing::warn!("refused {client}: {name:?} is already here");
                refusals
                    .refuse(client, "A player of this name is already here");
                continue;
            }
            // Validate the name and load the actual spawn before creating entities.
            let saved = match admission.player(hello, &pending) {
                Ok(player) => player,
                Err(reason) => {
                    refusals.refuse(client, reason);
                    continue;
                },
            };
            files.extend(file);
            // Send the initial inventory privately, keeping the replicated pose public.
            let mode = saved.game_mode.unwrap_or(admission.rules.game_mode);
            let pose = saved.pose;
            // Resolve saved item codes before aging the food for the time away.
            let mut inventory = saved.inventory.resolve(&admission.registry.0);
            if let Some(decay) = Spoilage::since(
                saved.last_spoil_hour,
                admission.clock.time(),
                &admission.environment,
                &admission.registry.0,
            ) {
                decay.age(
                    pose.position,
                    Spoilage::OPEN,
                    inventory.slots_mut().flatten(),
                );
            }
            let hour = admission.clock.time().total_hours;
            let load = saved
                .carried
                .and_then(|it| Arms::resume(it, &admission.registry.0, hour));
            let mut vitals = saved.vitals;
            if mode == GameMode::Creative {
                // Nothing would ever warm this body up again.
                vitals.thaw();
            }
            let player = commands
                .spawn((
                    Replicated,
                    PlayerName(hello.player_name.clone()),
                    pose,
                    // Defer the initial private state until all same-tick inputs have run.
                    PlayerInventory::builder()
                        .inventory(inventory)
                        .mode(mode)
                        .build(),
                    // Replicate meters immediately, without publishing the fall peak.
                    PlayerVitals::from(vitals),
                    ReplicatedVitals::from(vitals),
                    RespawnBed(saved.bed),
                    Record::builder()
                        .deeds(saved.deeds)
                        .born(saved.born)
                        .winter(saved.winter)
                        .build(),
                ))
                .id();
            if saved.game_mode.is_some() {
                commands.entity(player).insert(ModeOverride);
            }
            if let Some(load) = load {
                commands.entity(player).insert(load);
            }
            // The initial subscription and later view requests share the same limit.
            let view_radius = admission.config.clamp_radius(hello.view_radius);
            commands.entity(client).insert((
                Self {
                    player,
                    allowance: default(),
                    horizontal_motion: None,
                },
                Interest::builder().radius(view_radius).build(),
            ));
            // Air has no inventory entry, so preserve the registry's one-based order.
            welcomes.write(ToClients {
                targets,
                // Use the reopened world's limit, even if the new-world default changed.
                message: Welcome::builder()
                    .block_codes(admission.registry.0.blocks.codes())
                    .item_codes(admission.registry.0.items.codes())
                    .game_mode(mode)
                    // Returning players resume their saved view and the current world time.
                    .pose(pose)
                    .calendar(admission.rules.calendar)
                    .time(admission.clock.time())
                    .climate_seed(admission.save.climate_seed())
                    .view_radius(view_radius)
                    .border(admission.rules.border)
                    .build(),
            });
            tracing::info!("client {client} connected as player {player}");
        }
    }

    /// Retire the player's replicated entity while the connection still owns it.
    pub fn disconnect(
        remove: On<'_, '_, Remove<Self>>,
        sessions: Query<'_, '_, &Self>,
        players: Query<'_, '_, SavedPlayer<'_>>,
        clock: Res<'_, WorldClock>,
        mut pending: ResMut<'_, SaveQueue>,
        mut commands: Commands<'_, '_>,
    ) {
        if let Ok(session) = sessions.get(remove.entity) {
            // The removal observer is the last point where the pose is available.
            if let Ok(player) = players.get(session.player) {
                // Freeze the final inventory with the pose before despawning, without blocking removal.
                if let Err(err) = pending.depart(player, clock.time()) {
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
