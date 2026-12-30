//! Windowed client and session plugins for a local Voxelith world.

// Species come with models of rigid parts and keyframes.
mod animals;
mod atlas;
// Keep the body separate from local motion and input.
mod avatar;
mod barrels;
mod bees;
// Blanks change between two chunk meshes, one voxel at a time.
mod blanks;
mod boot;
// Metal rises and cools in its mould without another mesh of the chunk.
mod casts;
mod chunks;
mod climate;
mod cord;
// A felled tree leaves pieces of its leaves in the air.
mod felling;
mod fires;
mod fishing;
// Pages about every item and the guides of the packs.
mod handbook;
// Each hint keeps its text, occasion and lesson in one table.
mod hints;
mod hud;
// Menus and gameplay labels share one language preference.
mod i18n;
// Named actions separate every system from the physical keys.
mod input;
mod interaction;
mod inventory;
mod items;
mod light;
// The player draws the land around and marks places on it.
mod map;
// Keep the window menus separate from in-game HUD lifetimes.
mod menu;
// Blanks, anvils and moulds keep their models by the same steps.
mod models;
mod player;
mod prospecting;
mod render;
// Tell rooms from drafty places on the mirrored terrain.
mod rooms;
mod session;
mod settings;
// Gears keep their teeth in step between two reports of the server.
mod shafts;
mod signs;
mod skeleton;
mod skin_box;
mod sky;
mod smithing;
// A sleeper sees nothing but the dark until the server reports the morning.
mod sleep;
// Animals and weapons are heard from where they are.
mod sounds;
// Share slot rendering between the persistent HUD and the inventory screen.
mod ui;
// Keep perspective and camera collision out of movement prediction.
mod view;
mod vitals;
mod weather;
// Everything that the wind moves reads the same gusts.
mod wind;

use std::path::PathBuf;

use bevy::{
    ecs::schedule::SingleThreadedExecutor,
    log::{DEFAULT_FILTER, LogPlugin},
    prelude::*,
    render::{ExtractSchedule, Render, RenderApp},
};
use bevy_hanabi::HanabiPlugin;
use clap::Parser;
use voxelith_climate::StartSeason;
use voxelith_core::BlockRegistry;

/// All presentation reads the final chunk mirror, clock, sky and render origin.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ClientSet {
    Mirror,
    Climate,
    Input,
    Present,
}

/// Own frame ordering independently of the plugins that participate in each phase.
pub struct ClientSchedule;

impl Plugin for ClientSchedule {
    /// Use the same phase boundaries in the game and in headless sessions.
    fn build(&self, app: &mut App) {
        app.configure_sets(
            Update,
            (
                ClientSet::Mirror,
                ClientSet::Climate,
                // Suspend gameplay input during a pause or while waiting for a respawn.
                ClientSet::Input
                    .run_if(vitals::LocalVitals::alive)
                    .run_if(not(Paused::is_paused)),
                ClientSet::Present,
            )
                .chain()
                // Every phase works on the resources of a running session.
                .run_if(in_state(ClientState::Playing)),
        );
    }
}

/// Clap parses launch preferences once for all worlds opened in this app.
#[derive(Parser, Clone, Resource)]
#[command(version, about = "Explore a local Voxelith world")]
pub struct Cli {
    /// Save directory to create or reopen.
    #[arg(long)]
    world: Option<PathBuf>,
    /// Root directory for saves and settings.
    #[arg(long)]
    data_dir: Option<PathBuf>,
    /// Seed used only for a new world.
    #[arg(long, default_value_t = 0, allow_negative_numbers = true)]
    seed: i64,
    /// Season used only for a new world, late-summer or spring.
    #[arg(long, default_value = "late-summer")]
    season: StartSeason,
    /// Player name used for the saved pose.
    #[arg(long, default_value = "Player")]
    name: String,
    /// Requested horizontal view distance in chunk columns.
    #[arg(long)]
    view_radius: Option<u32>,
    /// Directory containing the installed content packs.
    #[arg(long, default_value = BlockRegistry::BUNDLED_CONTENT)]
    content: PathBuf,
}

// Keep the module tree private so consumers depend only on session boundaries.
pub use boot::{BootPlugin, ClientAssets, ClientSession};
pub use chunks::ClientChunks;
pub use climate::{ClientClock, LocalWeather};
pub use inventory::{ClientContent, ClientInventory};
pub use light::ClientLight;
pub use menu::{MenuAction, MenuPlugin};
pub use player::Motion;
pub use session::{
    AppState, ClientState, Failure, HostedWorld, MenuScreen, Paused,
    SessionPlugin, SessionRequest,
};
// Glass and water share this material type but bind distinct blend states.
pub use render::TerrainMaterial;
pub use settings::{DataDir, Settings, SettingsPlugin};
pub use sky::{SkyCyclePlugin, SkyState, SkyViewPlugin};
use ui::InventoryScreen;
// Expose the ordered family list for clients validating their font installation.
pub use ui::UiFont;
// Consumers can distinguish the world view from other 3D cameras.
pub use view::WorldCamera;

/// Install the world mirror and its consumers after session admission is configured.
pub struct GameplayPlugin;

impl Plugin for GameplayPlugin {
    /// Preserve the ordering of simulation, presentation, input and HUD plugins.
    fn build(&self, app: &mut App) {
        app.add_plugins((
            interaction::InteractionState,
            // Reconcile in headless sessions and share slot visuals with both displays.
            inventory::ClientInventoryPlugin,
            ui::UiPlugin,
            // Physics and weather share the mirror even without mesh publication.
            chunks::ChunkPlugin,
            render::RenderPlugin,
            items::ItemPlugin,
            fires::FirePlugin,
            (
                blanks::BlankPlugin,
                casts::CastPlugin,
                barrels::BarrelPlugin,
                signs::SignPlugin,
                smithing::SmithingPlugin,
                prospecting::ProspectingPlugin,
                felling::FellingPlugin,
                shafts::ShaftPlugin,
            ),
            // Install climate and precipitation independently of mesh publication.
            climate::ClimatePlugin,
            (weather::WeatherPlugin, wind::WindPlugin),
            vitals::VitalsPlugin,
            player::PlayerPlugin,
            // Publish local motion as independent avatar inputs.
            (
                avatar::AvatarPlugin,
                animals::AnimalPlugin,
                fishing::FishingPlugin,
            ),
            (
                hud::HudPlugin,
                hints::HintPlugin,
                sleep::SleepPlugin,
                (sounds::SoundPlugin, bees::BeesPlugin, avatar::KeeperPlugin),
                rooms::RoomPlugin,
            ),
            // Install inventory input in the same schedule as the HUD.
            (
                ui::InventoryPlugin,
                handbook::HandbookPlugin,
                map::MapPlugin,
            ),
        ));
    }
}

impl Cli {
    /// Build the windowed client, leaving the event loop to the executable.
    pub fn into_app(self) -> App {
        let mut app = App::new();
        // Install logging first so recovery warnings are visible before window creation.
        app.add_plugins(LogPlugin {
            // The audio thread reports a lost ALSA device again and again without a pause, which
            // writes gigabytes in minutes.
            // shortcut: sound stays off until a restart, until cpal reports a lost device once.
            filter: format!("{DEFAULT_FILTER},rodio::stream=off"),
            ..default()
        });
        let data = DataDir::from(&self);
        let settings = Settings::load(&data.settings());
        let window = settings.window();
        app.insert_resource(input::Keymap::load(&data.keymap()))
            .insert_resource(data)
            // Use the same viewport limit before the first settings update.
            .insert_resource(UiScale(
                settings.effective_ui_scale(window.size()),
            ))
            .insert_resource(settings)
            .add_plugins(DefaultPlugins.build().disable::<LogPlugin>().set(
                WindowPlugin {
                    primary_window: Some(window),
                    ..default()
                },
            ))
            .add_plugins((
                ClientSchedule,
                // Apply preferences before sky and terrain allocate their shared tables.
                SettingsPlugin,
                // Allocate shader stores before boot uploads the atlas.
                render::TerrainPlugin,
                // Install sky assets separately from the terrain bindings.
                sky::SkyPlugin,
                boot::BootPlugin(self),
                GameplayPlugin,
                // Flames are simulated on the GPU, so only the window shows them.
                HanabiPlugin,
                fires::FlamePlugin,
                // The window owns menus even when no world is loaded.
                MenuPlugin,
                interaction::InteractionPlugin,
            ));
        // These schedules hold hundreds of tiny systems, and waking workers for each costs more
        // than it saves. Parallel queries and mesh jobs still use the task pools.
        let alone = |schedule: &mut Schedule| {
            schedule.set_executor(SingleThreadedExecutor::new());
        };
        app.edit_schedule(Update, alone)
            .edit_schedule(PostUpdate, alone);
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.edit_schedule(ExtractSchedule, |schedule| {
                alone(schedule);
                // Leave the commands to the render thread, as Bevy sets it for its own executor.
                schedule.set_apply_final_deferred(false);
            });
            // Only the parallel executor creates surfaces on the main thread, as macOS demands.
            #[cfg(not(any(target_os = "macos", target_os = "ios")))]
            render.edit_schedule(Render, alone);
        }
        app
    }
}

#[cfg(test)]
mod tests {
    // Share the integration fixture with assertions that need private ECS state.
    use crate as voxelith_client;
    include!("../tests/client/harness.rs");

    // The interface tests of all modules drive one window with these.
    use bevy::{
        input::mouse::MouseButtonInput,
        input_focus::{
            InputDispatchPlugin, InputFocusPlugin,
            pointer_focus::PointerFocusPlugin,
        },
        mesh::skinning::SkinnedMeshInverseBindposes,
        ui::UiGlobalTransform,
        ui_widgets::{ScrollAreaPlugin, TextInputPlugin},
        window::{CursorGrabMode, CursorMoved, Ime},
    };
    use voxelith_core::{ChestSlots, InventoryAction, ItemStack};
    use voxelith_protocol::{ChestView, InventoryRequest};

    use crate::{
        ClientContent, ClientInventory,
        avatar::{AvatarSkin, Wardrobe},
        i18n::Lang,
    };

    /// One shader module that the CPU runs, to compare its numbers with those of the game.
    pub(crate) struct ShaderCode(wesl::CompileResult);

    impl ShaderCode {
        /// Compile a module as the engine does, with what it imports from there.
        pub(crate) fn new(source: &str) -> Self {
            let mut modules = wesl::resolver::VirtualResolver::new();
            for (path, source) in [
                ("package::main", source),
                ("constants", "const MATERIAL_BIND_GROUP = 3;"),
                ("bevy_render::maths", "const PI_2: f32 = 6.283185307179586;"),
            ] {
                modules.add_module(path.parse().unwrap(), source.into());
            }
            let options = wesl::CompileOptions {
                visibility: false,
                strip: false,
                ..default()
            };
            let main = "package::main".parse().unwrap();
            Self(wesl::compile(&main, &options, &modules).unwrap())
        }

        /// Call a function and list the numbers of its result.
        ///
        /// `bound` names the binding of a storage buffer, its type and its content.
        pub(crate) fn call(
            &self,
            call: &str,
            bound: Option<(u32, &str, &[u8])>,
        ) -> Vec<f32> {
            use wesl::{eval, syntax};
            let code = &self.0.syntax;
            let mut context = eval::Context::new(code);
            let bound = bound.map(|(binding, kind, bytes)| {
                let kind = syntax::Ident::new(kind.into());
                let kind = syntax::TypeExpression::new(kind);
                let kind = eval::ty_eval_ty(&kind, &mut context).unwrap();
                let content = eval::Instance::from_buffer(bytes, &kind);
                let buffer = eval::RefInstance::new(
                    content.unwrap(),
                    syntax::AddressSpace::Storage,
                    syntax::AccessMode::Read,
                );
                ((3, binding), buffer)
            });
            let call: syntax::Expression = call.parse().unwrap();
            let bound = bound.into_iter().collect();
            let (result, _) = wesl::exec(&call, code, bound, default());
            let bytes = result.unwrap().unwrap().to_buffer().unwrap();
            let words = bytes.as_chunks().0.iter();
            words.map(|&word| f32::from_le_bytes(word)).collect()
        }
    }

    impl Harness {
        /// Load the traveller of the bundled pack with all clothes.
        pub(crate) fn wardrobe() -> Wardrobe {
            let root = std::path::Path::new(BlockRegistry::BUNDLED_CONTENT);
            Wardrobe::load(root, &Self::pack()).unwrap()
        }

        /// Show the bundled traveller without uploading its materials.
        pub(crate) fn skin() -> AvatarSkin {
            AvatarSkin::builder().wardrobe(Self::wardrobe()).build()
        }

        /// Run a session on the real UI stack, so layout and picking see every overlay.
        pub(crate) fn with_ui(mut app: App) -> Self {
            app.init_resource::<Assets<TextureAtlasLayout>>()
                .init_resource::<Assets<SkinnedMeshInverseBindposes>>()
                .add_plugins((
                    bevy::input::InputPlugin,
                    bevy::text::TextPlugin,
                    bevy::camera::visibility::VisibilityPlugin,
                    bevy::ui::UiPlugin,
                    bevy::ui_widgets::ButtonPlugin,
                    bevy::ui_widgets::ScrollbarPlugin,
                    bevy::picking::DefaultPickingPlugins,
                ));
            let mut session = Self::bundled_in(app, None);
            session.0.update();
            let window = session.window();
            let world = session.0.world_mut();
            world.insert_resource(Lang::bundled());
            world.entity_mut(window).insert(bevy::window::PrimaryWindow);
            session
        }

        /// Run a session whose fields and scroll areas follow a real keyboard and mouse.
        pub(crate) fn with_keyboard() -> Self {
            let mut app = Self::stores();
            // The window plugin adds this message in the game.
            app.add_message::<Ime>().add_plugins((
                InputFocusPlugin,
                InputDispatchPlugin,
                PointerFocusPlugin,
                TextInputPlugin,
                ScrollAreaPlugin,
            ));
            let mut session = Self::with_ui(app);
            let window = session.window();
            let world = session.0.world_mut();
            world.get_mut::<Window>(window).unwrap().focused = true;
            session.resize(1280, 720);
            session
        }

        /// Add a focused window to the headless session and open the real overlay with E.
        pub(crate) fn with_inventory() -> Self {
            let mut session = Self::bundled(None);
            // Keys count from the first whole frame of play.
            session.0.update();
            let world = session.0.world_mut();
            world.insert_resource(Lang::bundled());
            let entity = world
                .query_filtered::<Entity, With<CursorOptions>>()
                .single(world)
                .unwrap();
            let mut window = Window {
                focused: true,
                ..default()
            };
            window.set_cursor_position(Some(Vec2::splat(240.)));
            world.entity_mut(entity).insert((
                window,
                CursorOptions {
                    visible: false,
                    grab_mode: CursorGrabMode::Locked,
                    ..default()
                },
            ));
            world.init_resource::<ButtonInput<MouseButton>>();
            world.resource_mut::<AccumulatedMouseMotion>().delta = Vec2::ONE;
            session.tap(KeyCode::KeyE);
            session
        }

        /// Keep the headless camera's render target in sync with the logical test window.
        pub(crate) fn resize(&mut self, width: u32, height: u32) {
            let id = self.window();
            let world = self.0.world_mut();
            let mut window = world.get_mut::<Window>(id).unwrap();
            window.resolution.set_physical_resolution(width, height);
            let physical_size = window.physical_size();
            let mut camera =
                world.query::<&mut Camera>().single_mut(world).unwrap();
            camera.computed.target_info =
                Some(bevy::camera::RenderTargetInfo {
                    physical_size,
                    ..default()
                });
            self.0.update();
        }

        /// Give the headless session a focused window, as the desktop would.
        pub(crate) fn focus(&mut self) {
            let world = self.0.world_mut();
            let entity = world
                .query_filtered::<Entity, With<CursorOptions>>()
                .single(world)
                .unwrap();
            world.entity_mut(entity).insert(Window {
                focused: true,
                ..default()
            });
            world.init_resource::<ButtonInput<MouseButton>>();
        }

        /// Address events to the only window.
        pub(crate) fn window(&mut self) -> Entity {
            let world = self.0.world_mut();
            world
                .query_filtered::<Entity, With<Window>>()
                .single(world)
                .unwrap()
        }

        /// Deliver one window event in its own frame.
        pub(crate) fn event(&mut self, event: WindowEvent) {
            self.0.world_mut().write_message(event);
            self.0.update();
        }

        /// Move the pointer with or without a held button.
        pub(crate) fn drag(&mut self, position: Vec2) {
            let window = self.window();
            // The platform updates the window too, so the carried icon follows the event.
            self.0
                .world_mut()
                .get_mut::<Window>(window)
                .unwrap()
                .set_cursor_position(Some(position));
            self.event(WindowEvent::CursorMoved(CursorMoved {
                window,
                position,
                delta: None,
            }));
        }

        /// Change one button at the last pointer position.
        pub(crate) fn button(
            &mut self,
            button: MouseButton,
            state: ButtonState,
        ) {
            let window = self.window();
            self.event(WindowEvent::MouseButtonInput(MouseButtonInput {
                button,
                state,
                window,
            }));
        }

        /// Point and press, leaving the button held.
        pub(crate) fn press(&mut self, button: MouseButton, position: Vec2) {
            self.drag(position);
            self.button(button, ButtonState::Pressed);
        }

        /// Let go of a button wherever the pointer is.
        pub(crate) fn release(&mut self, button: MouseButton) {
            self.button(button, ButtonState::Released);
        }

        /// Set a modifier for the following events.
        pub(crate) fn hold(&mut self, key: KeyCode, held: bool) {
            if held {
                Self::press_key(&mut self.0, key);
            } else {
                Self::release_key(&mut self.0, key);
            }
            self.0.update();
        }

        /// Press and release a key within one frame.
        pub(crate) fn tap(&mut self, key: KeyCode) {
            Self::press_key(&mut self.0, key);
            Self::release_key(&mut self.0, key);
            self.0.update();
        }

        /// Report a key with its letters, as the window does while someone writes.
        pub(crate) fn write(&mut self, key_code: KeyCode, text: &str) {
            let window = self.window();
            let input = KeyboardInput {
                key_code,
                logical_key: Key::Character(text.into()),
                state: ButtonState::Pressed,
                text: Some(text.into()),
                repeat: false,
                window,
            };
            let world = self.0.world_mut();
            world.write_message(input.clone());
            self.event(WindowEvent::from(input));
            self.0.update();
        }

        /// Turn the wheel by whole notches for one frame.
        pub(crate) fn scroll(&mut self, notches: f32) {
            Self::turn_wheel(&mut self.0, notches);
            self.0.update();
        }

        /// Advance the wall clock that separates double clicks.
        pub(crate) fn wait(&mut self, millis: u64) {
            let mut time = self.0.world_mut().resource_mut::<Time<Real>>();
            time.advance_by(std::time::Duration::from_millis(millis));
        }

        /// Borrow the predicted inventory.
        pub(crate) fn player(&mut self) -> Mut<'_, ClientInventory> {
            self.0.world_mut().resource_mut::<ClientInventory>()
        }

        /// Build a fresh stack of a registered item.
        pub(crate) fn stack(
            &self,
            code: &str,
            count: u16,
        ) -> Option<ItemStack> {
            let content = &self.0.world().resource::<ClientContent>().0;
            ItemStack::fresh(content.items.id(code).unwrap(), count, content)
        }

        /// Show an empty container that stands at this place on the X axis.
        pub(crate) fn chest_view(
            &self,
            code: &str,
            x: i32,
        ) -> Option<ChestView> {
            let blocks = &self.0.world().resource::<ClientContent>().0.blocks;
            Some(
                ChestView::builder()
                    .pos(BlockPos(IVec3::X * x))
                    .block(blocks.id(code).unwrap())
                    .slots(ChestSlots::default())
                    .build(),
            )
        }

        /// Drain requests between simulated clicks because the transport can retain multiple frames.
        pub(crate) fn actions(&mut self) -> Vec<InventoryAction> {
            self.0
                .world_mut()
                .resource_mut::<Messages<InventoryRequest>>()
                .drain()
                .map(|request| request.action)
                .collect()
        }

        /// Measure one shown node in physical pixels.
        pub(crate) fn rect(
            node: &ComputedNode,
            at: &UiGlobalTransform,
        ) -> Rect {
            Rect::from_center_size(at.translation, node.size())
        }

        /// Measure the only node with this marker.
        pub(crate) fn area<T: Component>(&mut self) -> Rect {
            let world = self.0.world_mut();
            let mut nodes = world
                .query_filtered::<(&ComputedNode, &UiGlobalTransform), With<T>>(
                );
            let (node, at) = nodes.single(world).unwrap();
            Self::rect(node, at)
        }
    }
}
