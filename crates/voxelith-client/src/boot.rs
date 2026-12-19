use std::{sync::Arc, time::Duration};

use bevy::{app::OnAppExitSystems, prelude::*, text::LineBreak};
use bevy_replicon::prelude::{ClientState as ConnectionState, RepliconPlugins};
use voxelith_core::{BlockRegistry, CHUNK_LAYERS};
use voxelith_protocol::{
    Hello, LocalClientPlugin, LocalTransport, PROTOCOL_VERSION, ProtocolPlugin,
    Rejected, Welcome,
};
use voxelith_server::{ServerConfig, ServerHandle};

use crate::{
    Cli,
    atlas::Atlas,
    chunks::WorldBounds,
    climate::{ClientClimate, ClientClock},
    hud::Hotbar,
    player::Motion,
    render::{MeshQueue, Terrain},
};

#[derive(States, Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum ClientState {
    #[default]
    Connecting,
    Playing,
    Failed,
}

#[derive(Resource)]
pub struct Registry(pub BlockRegistry);

#[derive(Resource, Default)]
pub struct ServerThread(Option<ServerHandle>);

impl ServerThread {
    /// Take the handle once after window and application exit messages are sent.
    pub fn shutdown(mut server: ResMut<'_, Self>) {
        if let Some(handle) = server.0.take()
            && let Err(err) = handle.shutdown(Duration::from_secs(10))
        {
            tracing::error!("local server shutdown failed: {err}");
        }
    }
}

#[derive(Resource)]
struct Handshake {
    local: BlockRegistry,
    atlas: Atlas,
    hello: Hello,
}

pub struct BootPlugin(pub Cli);

impl Plugin for BootPlugin {
    /// Keep initialization failures and normal exits on the same shutdown path.
    fn build(&self, app: &mut App) {
        app.init_state::<ClientState>()
            .init_resource::<ServerThread>()
            .add_systems(OnEnter(ClientState::Failed), Failure::show)
            .add_systems(
                Update,
                Failure::exit.run_if(in_state(ClientState::Failed)),
            )
            .add_systems(
                Last,
                ServerThread::shutdown
                    .in_set(OnAppExitSystems)
                    .run_if(on_message::<AppExit>),
            );
        if let Err(reason) = self.0.connect(app) {
            app.insert_resource(Failure(reason));
            app.world_mut()
                .resource_mut::<NextState<ClientState>>()
                .set(ClientState::Failed);
        }
    }
}

impl Cli {
    /// Validate local assets before opening the save and connecting the apps.
    fn connect(&self, app: &mut App) -> Result<(), String> {
        let local =
            BlockRegistry::load(&self.content).map_err(|e| e.to_string())?;
        let atlas = Atlas::from(&local);
        let image = atlas.pack()?;
        let config = ServerConfig::builder()
            .world_dir(self.world.clone())
            .content_root(self.content.clone())
            .seed(self.seed)
            .build();
        let (server, client) = LocalTransport::pair();
        let handle =
            ServerHandle::spawn(config, server).map_err(|e| e.to_string())?;
        app.insert_resource(ServerThread(Some(handle)));
        Terrain::install(app, image);
        app.add_plugins((
            RepliconPlugins,
            ProtocolPlugin,
            LocalClientPlugin(client),
        ))
        .insert_resource(Handshake {
            local,
            atlas,
            hello: Hello {
                protocol_version: PROTOCOL_VERSION,
                player_name: self.name.clone(),
                view_radius: self.view_radius,
            },
        })
        .add_systems(OnEnter(ConnectionState::Connected), Handshake::greet)
        .add_systems(
            Update,
            Handshake::receive.run_if(in_state(ClientState::Connecting)),
        );
        Ok(())
    }
}

impl Handshake {
    /// Queue one greeting once Replicon has an active transport.
    fn greet(session: Res<'_, Self>, mut outgoing: MessageWriter<'_, Hello>) {
        outgoing.write(session.hello.clone());
    }

    /// Resolve the server's IDs before publishing either registry or worker tables.
    fn accept(
        &self,
        welcome: &Welcome,
        commands: &mut Commands<'_, '_>,
    ) -> Result<(), String> {
        tracing::info!(
            "received Welcome with view radius {}",
            welcome.view_radius
        );
        // Fail admission before an invalid time scale reaches any client clock.
        welcome
            .calendar
            .validate()
            .map_err(|error| format!("invalid Welcome calendar: {error}"))?;
        let registry = self
            .local
            .reordered(&welcome.block_codes)
            .map_err(|e| e.to_string())?;
        if welcome.border < 0 {
            return Err(format!("invalid world border {}", welcome.border));
        }
        // Match the server's clipped interest square so edge spawns finish loading.
        // Preserve the saved view before the first movement packet.
        let motion = Motion::from(welcome.pose);
        let center = motion.chunk().0;
        let border = voxelith_core::WorldBorder(welcome.border);
        let (first, last) = border.chunk_range().into_inner();
        let width = |axis: i32| {
            let low =
                axis.saturating_sub_unsigned(welcome.view_radius).max(first);
            let high =
                axis.saturating_add_unsigned(welcome.view_radius).min(last);
            (low..=high).count()
        };
        let count = width(center.x)
            .checked_mul(width(center.z))
            .and_then(|area| area.checked_mul(CHUNK_LAYERS as usize))
            .ok_or_else(|| {
                format!("invalid view radius {}", welcome.view_radius)
            })?;
        // Bind selection to the server's IDs before the HUD is spawned.
        commands.insert_resource(Hotbar::from(&registry));
        commands.insert_resource(
            MeshQueue::builder()
                .tables(Arc::new(self.atlas.tables(&registry)))
                .initial_count(count)
                .build(),
        );
        // Use the server's restored position before entering gameplay.
        commands.insert_resource(WorldBounds { border });
        // Publish both time and weather before the first gameplay update.
        commands.insert_resource(ClientClock::from(welcome));
        commands.insert_resource(ClientClimate::from(welcome));
        commands.insert_resource(motion);
        commands.insert_resource(Registry(registry));
        Ok(())
    }

    /// Prioritize explicit rejections and leave the handshake exactly once.
    fn receive(
        mut commands: Commands<'_, '_>,
        session: Res<'_, Self>,
        mut welcomes: MessageReader<'_, '_, Welcome>,
        mut rejections: MessageReader<'_, '_, Rejected>,
        mut next: ResMut<'_, NextState<ClientState>>,
    ) {
        let result = if let Some(rejected) = rejections.read().next() {
            Err(rejected.reason.clone())
        } else if let Some(welcome) = welcomes.read().next() {
            session.accept(welcome, &mut commands)
        } else {
            return;
        };
        commands.remove_resource::<Self>();
        match result {
            Ok(()) => next.set(ClientState::Playing),
            Err(reason) => {
                commands.insert_resource(Failure(reason));
                next.set(ClientState::Failed);
            },
        }
    }
}

#[derive(Resource)]
pub struct Failure(pub String);

impl Failure {
    /// Render errors independently of terrain assets and the gameplay camera.
    pub fn show(mut commands: Commands<'_, '_>, error: Res<'_, Self>) {
        tracing::error!("client startup failed: {}", error.0);
        commands.spawn(Camera2d);
        commands.spawn((
            Node {
                width: percent(100),
                height: percent(100),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                padding: UiRect::all(px(32)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.06, 0.08, 0.12)),
            children![(
                Text::new(format!(
                    "Failed to enter world\n\n{}\n\nPress Esc to exit",
                    error.0
                )),
                TextLayout::new(Justify::Center, LineBreak::WordOrCharacter),
                Node {
                    max_width: percent(100),
                    ..default()
                },
            )],
        ));
    }

    /// Use the same exit path for failure dismissal and window close.
    pub fn exit(
        keys: Res<'_, ButtonInput<KeyCode>>,
        mut exit: MessageWriter<'_, AppExit>,
    ) {
        if keys.just_pressed(KeyCode::Escape) {
            exit.write(AppExit::Success);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        climate::{ClientSet, ClimatePlugin},
        hud::HudPlugin,
        render::RenderPlugin,
        weather::WeatherPlugin,
    };
    use bevy::{math::DVec3, state::app::StatesPlugin};
    use std::{path::Path, time::Duration};
    use voxelith_climate::{CalendarConfig, GameTime};
    use voxelith_protocol::{
        BlockChanged, ChunkData, ChunkUnload, ColumnClimate, PlayerPose,
        TimeSync,
    };

    /// Exercise the first gameplay frame with the real handshake and render schedule.
    struct Session(App);

    impl Session {
        const POSE: PlayerPose = PlayerPose {
            position: DVec3::new(-0.5, 170., 34.5),
            yaw: 1.25,
            pitch: -0.45,
        };

        /// Pass the requested registry and calendar through the real admission path.
        fn connect(block_codes: Vec<String>, calendar: CalendarConfig) -> Self {
            let local =
                BlockRegistry::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
                    .unwrap();
            let mut app = App::new();
            app.add_plugins((MinimalPlugins, StatesPlugin))
                .init_state::<ClientState>()
                .insert_resource(
                    bevy::time::TimeUpdateStrategy::ManualDuration(
                        Duration::ZERO,
                    ),
                )
                .init_resource::<Assets<Image>>()
                .init_resource::<Assets<Mesh>>()
                .init_resource::<Assets<StandardMaterial>>()
                .insert_resource(Handshake {
                    atlas: Atlas::from(&local),
                    local,
                    hello: Hello {
                        protocol_version: PROTOCOL_VERSION,
                        player_name: "Player".into(),
                        view_radius: 1,
                    },
                })
                .add_message::<Welcome>()
                .add_message::<Rejected>()
                .add_message::<TimeSync>()
                .add_message::<ColumnClimate>()
                .add_message::<ChunkData>()
                .add_message::<ChunkUnload>()
                .add_message::<BlockChanged>()
                .init_resource::<Assets<Font>>()
                .init_resource::<ButtonInput<KeyCode>>()
                .init_resource::<bevy::input::mouse::AccumulatedMouseScroll>()
                .add_plugins((
                    RenderPlugin,
                    ClimatePlugin,
                    WeatherPlugin,
                    HudPlugin,
                ))
                .add_systems(OnEnter(ClientState::Failed), Failure::show)
                .add_systems(
                    Update,
                    Handshake::receive
                        .run_if(in_state(ClientState::Connecting)),
                )
                .add_systems(OnEnter(ClientState::Playing), Motion::spawn)
                .add_systems(
                    Update,
                    Motion::follow
                        .in_set(ClientSet::Present)
                        .run_if(in_state(ClientState::Playing)),
                );
            Terrain::install(&mut app, Image::default());
            app.world_mut().write_message(
                Welcome::builder()
                    .block_codes(block_codes)
                    .pose(Self::POSE)
                    .calendar(calendar)
                    .time(GameTime { total_hours: 12. })
                    .climate_seed(17)
                    .polar_equator_distance(80.)
                    .view_radius(1)
                    .border(100)
                    .build(),
            );
            app.update();
            Self(app)
        }
    }

    /// The very first rendered transform must already use both saved angles.
    #[test]
    fn orientation_restored_from_welcome() {
        let Session(mut app) =
            Session::connect(vec!["core:air".into()], default());
        app.update();
        let world = app.world_mut();
        assert_eq!(world.resource::<Motion>().pose, Session::POSE);
        let camera = world
            .query_filtered::<&Transform, With<Camera3d>>()
            .single(world)
            .unwrap();
        let expected = Quat::from_rotation_y(Session::POSE.yaw)
            * Quat::from_rotation_x(Session::POSE.pitch);
        assert!(camera.rotation.abs_diff_eq(expected, 1e-6));
    }

    /// Invalid server calendars must fail before gameplay resources are installed.
    #[test]
    fn invalid_calendar_fails_before_playing() {
        for (calendar, field) in [
            (
                CalendarConfig {
                    days_per_month: 0,
                    ..default()
                },
                "days_per_month",
            ),
            (
                CalendarConfig {
                    minutes_per_day: f64::NAN,
                    ..default()
                },
                "minutes_per_day",
            ),
        ] {
            let Session(mut app) =
                Session::connect(vec!["core:air".into()], calendar);
            app.update();
            let world = app.world();
            assert_eq!(
                world.resource::<State<ClientState>>().get(),
                &ClientState::Failed
            );
            let reason = &world.resource::<Failure>().0;
            assert!(
                reason.contains("invalid Welcome calendar")
                    && reason.contains(field)
            );
            assert!(!world.contains_resource::<ClientClock>());
            assert!(!world.contains_resource::<ClientClimate>());
            assert!(!world.contains_resource::<MeshQueue>());
        }
    }

    /// Show the missing codes and prevent any mesh work with mismatched IDs.
    #[test]
    fn missing_server_blocks_fail_before_playing() {
        // Share the real admission path with the successful handshake tests.
        let Session(mut app) = Session::connect(
            vec!["core:air".into(), "x:missing".into()],
            default(),
        );
        app.update();
        let world = app.world_mut();
        assert_eq!(
            world.resource::<State<ClientState>>().get(),
            &ClientState::Failed
        );
        assert!(
            world
                .query::<&Text>()
                .single(world)
                .unwrap()
                .0
                .contains("x:missing")
        );
        assert!(!world.contains_resource::<Registry>());
        assert!(!world.contains_resource::<MeshQueue>());
    }
}
