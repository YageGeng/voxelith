use bevy::{
    ecs::system::SystemParam, platform::collections::HashSet, prelude::*,
};
use bevy_replicon::prelude::*;
use voxelith_core::GameMode;
use voxelith_protocol::{
    Hello, PROTOCOL_VERSION, PlayerName, PlayerPose, Rejected,
    ReplicatedVitals, Welcome,
};

use crate::streaming::Tell;
use crate::{
    PlayerInventory, PlayerSave, PlayerVitals, ServerConfig, WorldClock,
    WorldRules, WorldSave,
    budget::Budget,
    deeds::Record,
    environment::Environment,
    map::{Cartographer, Marks},
    movement::Allowance,
    prospecting::Prospector,
    save::{ModeOverride, SaveQueue, SavedPlayer},
    sleep::RespawnBed,
    spoilage::{Spoilage, Storage},
    streaming::Interest,
    wildlife::Arms,
    world::Registry,
};

/// Resolve input from a transport entity to its replicated player.
#[derive(Component)]
#[require(Budget, Cartographer)]
pub(crate) struct Session {
    pub player: Entity,
    pub allowance: Allowance,
}

/// Find the player of a client, and the client of a player.
#[derive(SystemParam)]
pub(crate) struct Peers<'w, 's>(Query<'w, 's, (Entity, &'static Session)>);

impl Peers<'_, '_> {
    /// Name the player of a client, unless that has not been admitted.
    pub(crate) fn player(&self, client: ClientId) -> Option<Entity> {
        let (_, session) = self.0.get(client.entity()?).ok()?;
        Some(session.player)
    }

    /// Name the client that a player listens with.
    pub(crate) fn client(&self, player: Entity) -> Option<ClientId> {
        let own = self.0.iter().find(|(_, it)| it.player == player);
        own.map(|(client, _)| client.into())
    }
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
        self.rejections.tell(
            client,
            Rejected {
                reason: reason.into(),
            },
        );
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
        let name = &hello.player_name;
        WorldSave::file_name(name).map_err(|err| {
            tracing::warn!("refused the name {name:?}");
            err.to_string()
        })?;
        pending
            .resume(name)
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
                // Whoever wants to repair the file has to know which one it is.
                format!("Unusable player save: {}", self.save.report(&err))
            })
    }

    /// Put a player into the world with everything from the save, as of now.
    fn spawn(
        &self,
        commands: &mut Commands<'_, '_>,
        name: PlayerName,
        mode: GameMode,
        saved: PlayerSave,
    ) -> Entity {
        let content = &self.registry.0;
        let pose = saved.pose;
        // Resolve saved item codes before aging the food for the time away.
        let mut inventory = saved.inventory.resolve(content);
        let now = self.clock.time();
        let weather = self.environment.simulation.model.past_weather();
        let hour = saved.last_spoil_hour;
        if let Some(decay) = Spoilage::since(hour, now, &weather, content) {
            decay.age(
                pose.position,
                Storage::OPEN,
                inventory.slots_mut().flatten(),
            );
        }
        let load = saved
            .carried
            .and_then(|it| Arms::resume(it, content, now.total_hours));
        let mut vitals = saved.vitals;
        if mode == GameMode::Creative {
            // Nothing would ever warm this body up again.
            vitals.thaw();
        }
        let mut player = commands.spawn((
            Replicated,
            name,
            pose,
            // Defer the initial private state until all same-tick inputs have run.
            PlayerInventory::builder()
                .inventory(inventory)
                .mode(mode)
                .build(),
            // Replicate meters immediately, without publishing the fall peak.
            ReplicatedVitals::from(&vitals),
            PlayerVitals::from(vitals),
            RespawnBed(saved.bed),
            Marks(saved.waypoints),
            Prospector::from(saved.readings),
            Record::builder()
                .deeds(saved.deeds)
                .born(saved.born)
                .winter(saved.winter)
                .build(),
        ));
        if saved.game_mode.is_some() {
            player.insert(ModeOverride);
        }
        if let Some(load) = load {
            player.insert(load);
        }
        player.id()
    }

    /// Tell a client everything that it needs before the first change arrives.
    fn welcome(
        &self,
        mode: GameMode,
        pose: PlayerPose,
        view_radius: u32,
    ) -> Welcome {
        Welcome::builder()
            // Air has no inventory entry, so preserve the registry's one-based order.
            .block_codes(self.registry.0.blocks.codes())
            .item_codes(self.registry.0.items.codes())
            .fingerprint(self.registry.0.fingerprint)
            .game_mode(mode)
            .pose(pose)
            .calendar(self.rules.calendar)
            .time(self.clock.time())
            .climate_seed(self.save.climate_seed())
            .view_radius(view_radius)
            // Use the reopened world's limit, even if the new-world default changed.
            .border(self.rules.border)
            .map(self.rules.map)
            .ore(self.rules.ore)
            .nodes(self.rules.nodes)
            .wear(self.rules.wear)
            .build()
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
        // Two players on one file would double what it holds, and overwrite each other. Its
        // name knows no large letters.
        let file = |name: &str| name.to_ascii_lowercase();
        let mut files: HashSet<_> =
            players.iter().map(|name| file(&name.0)).collect();
        for hello in greetings.read() {
            let ClientId::Client(client) = hello.client_id else {
                continue;
            };
            if !clients.contains(client) || !handled.insert(client) {
                continue;
            }
            let targets = SendTargets::Single(hello.client_id);
            let file = file(&hello.player_name);
            if files.contains(&file) {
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
            files.insert(file);
            let mode = saved.game_mode.unwrap_or(admission.rules.game_mode);
            // Returning players resume their saved view and the current world time.
            let pose = saved.pose;
            let name = PlayerName(hello.player_name.clone());
            let player = admission.spawn(&mut commands, name, mode, saved);
            // The initial subscription and later view requests share the same limit.
            let view_radius = admission.config.clamp_radius(hello.view_radius);
            commands.entity(client).insert((
                Self {
                    player,
                    allowance: default(),
                },
                Interest::builder().radius(view_radius).build(),
            ));
            welcomes.write(ToClients {
                targets,
                message: admission.welcome(mode, pose, view_radius),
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
