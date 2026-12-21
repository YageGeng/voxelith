//! Own the lifetime of a single world independently of the window and asset stores.
use std::path::PathBuf;

use bevy::{app::OnAppExitSystems, input::InputSystems, prelude::*};
use bevy_replicon::prelude::Remote;
use voxelith_protocol::{LocalClient, LocalTransport, Pause, Rejected};
use voxelith_server::{ServerConfig, ServerHandle, WorldCreation};

use crate::{
    Cli, InventoryScreen, Settings,
    boot::{AssetError, Handshake},
    interaction::Pointer,
    vitals::LocalVitals,
};

/// Keep entry and teardown symmetric even when a plugin is omitted.
#[derive(Resource, Default)]
struct SessionRegistry {
    init: Vec<fn(&mut World)>,
    remove: Vec<fn(&mut World)>,
}

pub(crate) trait SessionResources {
    /// Create fresh state on entry and discard it after replica teardown.
    fn session_resource<R: Resource + FromWorld>(&mut self) -> &mut Self;

    /// Discard state supplied later by admission, replication or presentation.
    fn session_cleanup<R: Resource>(&mut self) -> &mut Self;
}

impl SessionResources for App {
    /// Defer FromWorld until all plugins and permanent resources are installed.
    fn session_resource<R: Resource + FromWorld>(&mut self) -> &mut Self {
        self.session_cleanup::<R>()
            .world_mut()
            .resource_mut::<SessionRegistry>()
            .init
            .push(|world| {
                world.init_resource::<R>();
            });
        self
    }

    /// Allow owners to register before SessionPlugin, including sky presentation.
    fn session_cleanup<R: Resource>(&mut self) -> &mut Self {
        self.init_resource::<SessionRegistry>()
            .world_mut()
            .resource_mut::<SessionRegistry>()
            .remove
            .push(|world| {
                world.remove_resource::<R>();
            });
        self
    }
}

#[derive(States, Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum AppState {
    #[default]
    MainMenu,
    Session,
}

#[derive(SubStates, Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
#[source(AppState = AppState::Session)]
pub enum ClientState {
    #[default]
    Connecting,
    Playing,
    Failed,
}

#[derive(States, Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum MenuScreen {
    #[default]
    Title,
    Worlds,
    Create,
    Settings,
    Pause,
    Saving,
    Failed,
    ConfirmDelete,
    Rename,
    None,
}

#[derive(Resource)]
pub struct SessionRequest {
    pub dir: PathBuf,
    pub creation: Option<WorldCreation>,
}

#[derive(Resource, Default)]
pub struct Paused(pub bool);

/// The integrated host exclusively owns this directory until its final join.
#[derive(Resource)]
pub struct HostedWorld {
    pub dir: PathBuf,
    handle: ServerHandle,
}

/// A text key, or a diagnostic from the server or content loader shown verbatim.
#[derive(Resource)]
pub struct Failure(pub String);

impl Failure {
    /// Route each client failure exactly once, including failed final saves.
    fn show(
        error: Res<'_, Self>,
        mut screen: ResMut<'_, NextState<MenuScreen>>,
    ) {
        tracing::error!("client session failed: {}", error.0);
        screen.set(MenuScreen::Failed);
    }
}

pub struct SessionPlugin;

impl Plugin for SessionPlugin {
    /// Keep transport systems installed while the menu has no server or player.
    fn build(&self, app: &mut App) {
        Handshake::install(app);
        app.session_resource::<Paused>()
            .session_cleanup::<Failure>()
            .init_state::<AppState>()
            .add_sub_state::<ClientState>()
            .init_state::<MenuScreen>()
            .add_systems(OnEnter(AppState::Session), HostedWorld::enter)
            .add_systems(OnExit(AppState::Session), HostedWorld::teardown)
            .add_systems(OnEnter(ClientState::Failed), Failure::show)
            .add_systems(PreUpdate, MenuScreen::navigate.after(InputSystems))
            .add_systems(
                OnEnter(MenuScreen::Pause),
                Paused::pause.run_if(in_state(ClientState::Playing)),
            )
            .add_systems(
                OnEnter(MenuScreen::None),
                Paused::resume.run_if(in_state(ClientState::Playing)),
            )
            .add_systems(
                OnEnter(MenuScreen::Saving),
                HostedWorld::save.run_if(in_state(AppState::Session)),
            )
            .add_systems(
                Update,
                (
                    // Let an explicit handshake rejection win over generic transport loss.
                    HostedWorld::watch
                        .after(Handshake::receive)
                        .run_if(not(resource_exists::<Failure>))
                        .run_if(not(in_state(MenuScreen::Saving))),
                    // A failed join may still be showing Saving until Failure::show runs.
                    HostedWorld::poll
                        .run_if(in_state(MenuScreen::Saving))
                        .run_if(not(resource_exists::<Failure>)),
                )
                    .run_if(in_state(AppState::Session)),
            )
            .add_systems(
                Last,
                HostedWorld::shutdown
                    .in_set(OnAppExitSystems)
                    .run_if(on_message::<AppExit>),
            );
    }
}

impl HostedWorld {
    /// Install fresh simulation state before the first packet from either kind of peer.
    fn enter(world: &mut World) {
        world
            .resource_mut::<NextState<MenuScreen>>()
            .set(MenuScreen::None);
        world.resource_scope(|world, registry: Mut<'_, SessionRegistry>| {
            for init in &registry.init {
                init(world);
            }
        });
        // ClientSession may already have attached an externally owned peer.
        if world.contains_resource::<LocalClient>() {
            return;
        }
        let request = world.remove_resource::<SessionRequest>();
        let result = if let Some(error) = world.get_resource::<AssetError>() {
            Err(error.0.clone())
        } else if let Some(request) = request {
            // Consume all creation parameters in one request.
            request.connect(world)
        } else {
            Err("failed.no_world".into())
        };
        if let Err(reason) = result {
            world.insert_resource(Failure(reason));
            world
                .resource_mut::<NextState<ClientState>>()
                .set(ClientState::Failed);
        }
    }

    /// Report rejections during play, and unexpected thread and channel exits.
    fn watch(
        mut rejections: MessageReader<'_, '_, Rejected>,
        server: Option<Res<'_, Self>>,
        client: Option<Res<'_, LocalClient>>,
        mut commands: Commands<'_, '_>,
        mut next: ResMut<'_, NextState<ClientState>>,
    ) {
        // A previous host's disconnect event can still be buffered on immediate re-entry.
        // The transport drops its own endpoint only after draining any final rejection.
        let stopped = server.is_some_and(|host| host.handle.is_finished());
        let reason = if let Some(rejected) = rejections.read().last() {
            rejected.reason.as_str()
        } else if stopped {
            "failed.server_stopped"
        } else if client.is_none() {
            "failed.disconnected"
        } else {
            return;
        };
        commands.insert_resource(Failure(reason.into()));
        next.set(ClientState::Failed);
    }

    /// Stop producing input but keep the folder locked throughout the final save.
    fn save(world: &mut World) {
        world.resource_mut::<Paused>().0 = true;
        world.remove_resource::<LocalClient>();
        // Dismissal can also originate in a headless session without the menu plugin.
        world.remove_resource::<Failure>();
        if let Some(host) = world.get_resource::<Self>() {
            host.handle.request_stop();
        }
    }

    /// Wait without blocking the frame and release the world only after joining.
    fn poll(world: &mut World) {
        if world
            .get_resource::<Self>()
            .is_some_and(|host| !host.handle.is_finished())
        {
            return;
        }
        let dismissed =
            **world.resource::<State<ClientState>>() == ClientState::Failed;
        if let Some(host) = world.remove_resource::<Self>()
            && let Err(error) = host.handle.join()
        {
            world.insert_resource(Failure(error.to_string()));
            if dismissed {
                // Admission already failed, so there is no new client transition to route.
                world
                    .resource_mut::<NextState<MenuScreen>>()
                    .set(MenuScreen::Failed);
            } else {
                world
                    .resource_mut::<NextState<ClientState>>()
                    .set(ClientState::Failed);
            }
            return;
        }
        world
            .resource_mut::<NextState<AppState>>()
            .set(AppState::MainMenu);
        world
            .resource_mut::<NextState<MenuScreen>>()
            .set(if dismissed {
                MenuScreen::Title
            } else {
                MenuScreen::Worlds
            });
    }

    /// Window close has no further frames to poll and must never detach a writer.
    fn shutdown(world: &mut World) {
        if let Some(host) = world.remove_resource::<Self>() {
            host.handle.request_stop();
            if let Err(err) = host.handle.join() {
                tracing::error!("local server shutdown failed: {err}");
            }
        }
    }

    /// Drop every receiver and snapshot owner before another world can enter.
    fn teardown(world: &mut World) {
        world.remove_resource::<LocalClient>();
        // Replicon clears its maps on disconnect but leaves Remote entities to the game.
        let replicas: Vec<_> = world
            .query_filtered::<Entity, With<Remote>>()
            .iter(world)
            .collect();
        for entity in replicas {
            let _ = world.try_despawn(entity);
        }
        // Removal observers still need their session indexes while replicas despawn.
        world.resource_scope(|world, registry: Mut<'_, SessionRegistry>| {
            for remove in &registry.remove {
                remove(world);
            }
        });
    }
}

impl SessionRequest {
    /// Start a pausable host with a fixed cap and negotiate the live preference separately.
    fn connect(self, world: &mut World) -> Result<(), String> {
        let cli = world.resource::<Cli>();
        let hello = cli.hello(world.resource::<Settings>());
        let config = ServerConfig::builder()
            .world_dir(self.dir.clone())
            .view_radius(Settings::MAX_VIEW_DISTANCE)
            .pausable(true)
            .content_root(cli.content.clone())
            .creation(self.creation)
            .build();
        let (server, client) = LocalTransport::pair();
        let handle = ServerHandle::spawn(config, server)
            .map_err(|err| err.to_string())?;
        world.insert_resource(HostedWorld {
            dir: self.dir,
            handle,
        });
        world.insert_resource(Handshake(hello));
        world.insert_resource(LocalClient::from(client));
        Ok(())
    }
}

impl MenuScreen {
    /// Share the destination between Escape and every visible return button.
    pub(crate) fn back(
        self,
        client: Option<ClientState>,
        hosted: bool,
    ) -> Option<Self> {
        match self {
            Self::None if client == Some(ClientState::Playing) => {
                Some(Self::Pause)
            },
            Self::Pause => Some(Self::None),
            Self::Settings if client == Some(ClientState::Playing) => {
                Some(Self::Pause)
            },
            Self::Settings | Self::Worlds => Some(Self::Title),
            Self::Create | Self::Rename | Self::ConfirmDelete => {
                Some(Self::Worlds)
            },
            // A rejected host must finish writing before its folder becomes available.
            Self::Failed if hosted => Some(Self::Saving),
            Self::Failed if client.is_some() => Some(Self::Title),
            Self::Failed => Some(Self::Worlds),
            _ => None,
        }
    }

    /// Resolve Escape before state transitions so fixed prediction cannot run a paused frame.
    fn navigate(
        keys: Res<'_, ButtonInput<KeyCode>>,
        editors: Query<'_, '_, &bevy::text::EditableText>,
        window: Single<'_, '_, &Window>,
        inventory: Option<Res<'_, InventoryScreen>>,
        context: crate::menu::MenuContext<'_>,
        mut nav: crate::menu::Navigation<'_, '_>,
    ) {
        if **context.current == Self::None {
            // Loss of focus also pauses when the inventory owns Escape.
            if !window.focused {
                nav.go_back(&context);
                return;
            }
            if inventory.is_some_and(|i| i.open) {
                return;
            }
        }
        if keys.just_pressed(KeyCode::Escape)
            && !editors.iter().any(bevy::text::EditableText::is_composing)
        {
            nav.go_back(&context);
        }
    }
}

impl Paused {
    /// Keep standalone simulation fixtures independent of the menu plugin.
    pub(crate) fn active(paused: Option<Res<'_, Self>>) -> bool {
        !paused.is_some_and(|p| p.0)
    }

    /// Keep the host paused across a round trip through settings.
    fn pause(
        mut paused: ResMut<'_, Self>,
        mut pointer: Pointer<'_, '_>,
        mut requests: MessageWriter<'_, Pause>,
    ) {
        pointer.set_capture(false);
        if !paused.0 {
            paused.0 = true;
            requests.write(Pause(true));
        }
    }

    /// Recapture only for live gameplay, leaving inventory and death prompts clickable.
    fn resume(
        mut paused: ResMut<'_, Self>,
        mut pointer: Pointer<'_, '_>,
        inventory: Res<'_, InventoryScreen>,
        local: Res<'_, LocalVitals>,
        mut requests: MessageWriter<'_, Pause>,
    ) {
        if paused.0 {
            paused.0 = false;
            requests.write(Pause(false));
            pointer.set_capture(!inventory.open && local.dead().is_none());
        }
    }
}
