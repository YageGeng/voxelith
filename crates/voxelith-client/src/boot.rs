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
        let registry = self
            .local
            .reordered(&welcome.block_codes)
            .map_err(|e| e.to_string())?;
        if welcome.border < 0 {
            return Err(format!("invalid world border {}", welcome.border));
        }
        // Match the server's clipped interest square so edge spawns finish loading.
        let motion = Motion::from(welcome.spawn);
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
    use bevy::{math::DVec3, state::app::StatesPlugin};
    use std::path::Path;

    /// Show the missing codes and prevent any mesh work with mismatched IDs.
    #[test]
    fn missing_server_blocks_fail_before_playing() {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let local = BlockRegistry::load(root).unwrap();
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin))
            .init_state::<ClientState>()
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
            .add_systems(
                Update,
                Handshake::receive.run_if(in_state(ClientState::Connecting)),
            )
            .add_systems(OnEnter(ClientState::Failed), Failure::show);
        app.world_mut().write_message(
            Welcome::builder()
                .block_codes(vec!["core:air".into(), "x:missing".into()])
                .spawn(DVec3::ZERO)
                .view_radius(1)
                .border(100)
                .build(),
        );
        app.update();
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
