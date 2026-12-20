use std::{path::Path, sync::Arc, time::Duration};

use bevy::{
    app::OnAppExitSystems, asset::RenderAssetUsages, image::ImageSampler,
    prelude::*, text::LineBreak,
};
use bevy_replicon::prelude::{ClientState as ConnectionState, RepliconPlugins};
use voxelith_core::{CHUNK_LAYERS, Content};
use voxelith_mesh::clouds::CloudDensity;
use voxelith_protocol::{
    Hello, LocalClientPlugin, LocalEndpoint, LocalTransport, PROTOCOL_VERSION,
    ProtocolPlugin, Rejected, Welcome,
};
use voxelith_server::{ServerConfig, ServerHandle};

use crate::{
    Cli, ClientContent, ClientInventory,
    atlas::{Atlas, AtlasLayout, PackedAtlas},
    chunks::WorldBounds,
    climate::{ClientClimate, ClientClock},
    interaction::Cracks,
    items::ItemVisuals,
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

/// The base pack supplies both the sky sprites and the cloud mesher's density field.
#[derive(Resource)]
pub struct Environment {
    pub sun: Handle<Image>,
    pub phases: [Handle<Image>; 4],
    pub clouds: Arc<CloudDensity>,
}

impl Environment {
    /// Decode environment assets at boot so invalid files use the normal failure screen.
    pub fn load(
        root: &Path,
        images: &mut Assets<Image>,
    ) -> Result<Self, String> {
        let directory = root.join("base/textures/environment");
        let open = |name: &str| {
            let path = directory.join(name);
            image::open(&path)
                .map_err(|err| format!("{}: {err}", path.display()))
        };
        let mut sprite = |name| {
            let mut image = Image::from_dynamic(
                open(name)?,
                true,
                RenderAssetUsages::RENDER_WORLD,
            );
            image.sampler = ImageSampler::nearest();
            Ok::<_, String>(images.add(image))
        };
        // The mesher indexes one cell per texel on the generated 256-square map.
        let map = open("clouds.png")?.into_luma8();
        if map.dimensions() != (256, 256) {
            return Err(format!(
                "{}: expected a 256x256 cloud map",
                directory.join("clouds.png").display()
            ));
        }
        let density = map
            .into_raw()
            .into_boxed_slice()
            .try_into()
            .expect("validated cloud dimensions");
        Ok(Self {
            sun: sprite("sun.png")?,
            phases: [
                sprite("moon_new.png")?,
                sprite("moon_first_quarter.png")?,
                sprite("moon_full.png")?,
                sprite("moon_third_quarter.png")?,
            ],
            clouds: Arc::new(CloudDensity(density)),
        })
    }
}

#[derive(Resource, Default)]
pub struct ServerThread(Option<ServerHandle>);

impl ServerThread {
    /// Detect a dead worker even if its transport never finishes connecting.
    fn watch(
        server: Res<'_, Self>,
        mut transitions: MessageReader<
            '_,
            '_,
            StateTransitionEvent<ConnectionState>,
        >,
        mut commands: Commands<'_, '_>,
        mut next: ResMut<'_, NextState<ClientState>>,
    ) {
        // Replicon starts disconnected. Only a later transition ends the session.
        let disconnected = transitions.read().any(|event| {
            event.exited.is_some()
                && event.entered == Some(ConnectionState::Disconnected)
        });
        let reason = if server.0.as_ref().is_some_and(ServerHandle::is_finished)
        {
            "Local server stopped"
        } else if disconnected {
            "Server stopped or disconnected"
        } else {
            return;
        };
        commands.insert_resource(Failure(reason.into()));
        next.set(ClientState::Failed);
    }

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
    local: Content,
    atlas: AtlasLayout,
    hello: Hello,
}

/// Manage session state and shutdown independently of who owns the server.
pub struct SessionPlugin;

impl Plugin for SessionPlugin {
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
    }
}

pub struct BootPlugin(pub Cli);

impl Plugin for BootPlugin {
    /// Route local startup errors through the same lifecycle as connection failures.
    fn build(&self, app: &mut App) {
        app.add_plugins(SessionPlugin);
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
        // Preserve recipes and items for negotiation and prediction.
        let local = Content::load(&self.content).map_err(|e| e.to_string())?;
        Cracks::install(app, &self.content)?;
        // Validate the same content root for terrain and sky before opening a save.
        let session = ClientSession::new(
            local,
            Hello {
                protocol_version: PROTOCOL_VERSION,
                player_name: self.name.clone(),
                view_radius: self.view_radius,
            },
        )?;
        let environment = Environment::load(
            &self.content,
            &mut app.world_mut().resource_mut::<Assets<Image>>(),
        )?;
        app.insert_resource(environment);
        let config = ServerConfig::builder()
            .world_dir(self.world.clone())
            .content_root(self.content.clone())
            .seed(self.seed)
            .build();
        let (server, client) = LocalTransport::pair();
        let handle =
            ServerHandle::spawn(config, server).map_err(|e| e.to_string())?;
        app.insert_resource(ServerThread(Some(handle)));
        session.connect(app, client);
        Ok(())
    }
}

/// Validated content and greeting for one connection to a local endpoint.
pub struct ClientSession {
    local: Content,
    image: PackedAtlas,
    hello: Hello,
}

impl ClientSession {
    /// Pack textures before opening a save so invalid content cannot start a server.
    pub fn new(local: Content, hello: Hello) -> Result<Self, String> {
        // Share the terrain atlas and R1 material with standalone item sprites.
        let image = Atlas::from(&local).pack()?;
        Ok(Self {
            local,
            image,
            hello,
        })
    }

    /// Attach an endpoint after installing SessionPlugin and the material stores.
    pub fn connect(self, app: &mut App, client: LocalEndpoint) {
        let atlas = Terrain::install(app, self.image);
        app.add_plugins((
            RepliconPlugins,
            ProtocolPlugin,
            LocalClientPlugin(client),
        ))
        .insert_resource(Handshake {
            local: self.local,
            atlas,
            hello: self.hello,
        })
        .add_systems(OnEnter(ConnectionState::Connected), Handshake::greet)
        .add_systems(
            Update,
            // Keep an explicit handshake rejection ahead of generic transport loss.
            (
                Handshake::receive.run_if(in_state(ClientState::Connecting)),
                ServerThread::watch.run_if(not(resource_exists::<Failure>)),
            )
                .chain(),
        );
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
        // Deserialization rejects invalid calendars before admission.
        let content = self
            .local
            .reordered(&welcome.block_codes, &welcome.item_codes)
            .map_err(|e| e.to_string())?;
        if welcome.border < 0 {
            return Err(format!("invalid world border {}", welcome.border));
        }
        // Preserve the saved view before the first movement packet.
        let motion = Motion::from(welcome.pose);
        // Match the server's clipped interest square so edge spawns finish loading.
        let center = motion.chunk().0;
        let border = voxelith_core::WorldBorder(welcome.border);
        let width =
            |axis| border.interest_extent(axis, welcome.view_radius).count();
        let count = width(center.x)
            .checked_mul(width(center.z))
            .and_then(|area| area.checked_mul(CHUNK_LAYERS as usize))
            .ok_or_else(|| {
                format!("invalid view radius {}", welcome.view_radius)
            })?;
        // Resolve required IDs before publishing any partially usable gameplay state.
        let fire = voxelith_core::FireContent::try_from(&content)
            .map_err(|e| e.to_string())?;
        commands.insert_resource(crate::interaction::ClientFire(fire));
        // Bind both prediction and drop geometry to the same negotiated IDs.
        let tables = Arc::new(self.atlas.tables(&content.blocks));
        commands.insert_resource(ItemVisuals::new(
            &content,
            fire.pit,
            &self.atlas,
            &tables,
        ));
        commands.insert_resource(
            ClientInventory::builder().mode(welcome.game_mode).build(),
        );
        commands.insert_resource(
            MeshQueue::builder()
                .tables(tables)
                .initial_count(count)
                .build(),
        );
        // Physics and fog use the negotiated world limits.
        commands.insert_resource(WorldBounds {
            border,
            view_radius: welcome.view_radius,
        });
        // Publish both time and weather before the first gameplay update.
        commands.insert_resource(ClientClock::from(welcome));
        commands.insert_resource(ClientClimate::from(welcome));
        // Public replicas carry names, so retain the local identity past the handshake.
        commands.insert_resource(crate::vitals::LocalVitals {
            name: self.hello.player_name.clone(),
            meters: None,
        });
        commands.insert_resource(motion);
        // Terrain and inventory share one negotiated registry, including colormaps.
        // Cache the harvest ID only after negotiation has fixed the registry order.
        commands.insert_resource(crate::interaction::RipeBush::from(&content));
        commands.insert_resource(ClientContent(content));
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
    fn show(
        mut commands: Commands<'_, '_>,
        error: Res<'_, Self>,
        previous: Option<Res<'_, PreviousState<ClientState>>>,
    ) {
        // Retain the startup diagnosis when the world was never entered.
        let heading = if previous
            .is_some_and(|state| *state.get() == ClientState::Playing)
        {
            "World session failed"
        } else {
            "Failed to enter world"
        };
        tracing::error!("client session failed: {}", error.0);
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
                    "{heading}\n\n{}\n\nPress Esc to exit",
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
    fn exit(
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
    use crate::tests::Harness;

    /// Show the missing codes and prevent any mesh work with mismatched IDs.
    #[test]
    fn missing_server_blocks_fail_before_playing() {
        // Share the real admission path with the successful handshake tests.
        let Harness(mut app, _peer) =
            Harness::bundled(Some(vec!["core:air".into(), "x:missing".into()]));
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
        assert!(!world.contains_resource::<ClientContent>());
        assert!(!world.contains_resource::<MeshQueue>());
    }
}
