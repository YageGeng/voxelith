use std::{collections::HashMap, path::PathBuf, sync::Arc};

use crate::session::SessionResources;
use bevy::{asset::RenderAssetUsages, prelude::*};
use bevy_replicon::prelude::{ClientState as ConnectionState, RepliconPlugins};
use typed_builder::TypedBuilder;
use voxelith_core::{Content, Translations};
use voxelith_protocol::{
    Hello, LocalClient, LocalClientPlugin, LocalEndpoint, PROTOCOL_VERSION,
    ProtocolPlugin, Rejected, Welcome,
};
use voxelith_server::WorldRules;

use crate::{
    AppState, Cli, ClientContent, ClientInventory, ClientState, Failure,
    MenuScreen, SessionPlugin, SessionRequest, Settings,
    animals::AnimalModels,
    atlas::PixelArt,
    atlas::{Atlas, AtlasLayout, PackedAtlas},
    avatar::{AvatarSkin, Wardrobe},
    chunks::WorldBounds,
    climate::{ClientClimate, ClientClock},
    fires::{ClientFire, ParticleSheet},
    handbook::Book,
    i18n::Lang,
    interaction::Cracks,
    items::ItemVisuals,
    map::Chart,
    player::Motion,
    prospecting::Prospecting,
    render::{IconAtlas, MeshQueue, Terrain},
    shafts::Shafts,
    sky::Environment,
    sounds::Sounds,
};

/// Keep the original pack and atlas across negotiations with different ID orders.
/// Environment and Cracks retain their own shared GPU handles alongside this resource.
#[derive(Resource, TypedBuilder)]
pub struct ClientAssets {
    /// A server in this process plays by the same tables.
    pub(crate) local: Arc<Content>,
    // The UI resolves both sprite UVs and baked rectangles against each new ID table.
    pub(crate) atlas: AtlasLayout,
    pub(crate) icons: IconAtlas<Handle<Image>>,
    pub(crate) particles: ParticleSheet<Handle<Image>>,
    /// The pictures of the guides with their sizes, by their files.
    pub(crate) pictures: HashMap<PathBuf, (Handle<Image>, Vec2)>,
}

/// Both entry points validate the CPU images before a session can start.
#[derive(TypedBuilder)]
struct PreparedAssets {
    local: Arc<Content>,
    terrain: PackedAtlas,
    icons: IconAtlas,
    particles: ParticleSheet,
    pictures: Vec<(PathBuf, image::DynamicImage)>,
}

impl TryFrom<Arc<Content>> for PreparedAssets {
    type Error = String;

    /// Bake while terrain pixels are still on the CPU, before either upload.
    fn try_from(local: Arc<Content>) -> Result<Self, Self::Error> {
        let terrain = Atlas::from(&*local).pack()?;
        let icons = IconAtlas::bake(&local, &terrain)?;
        let particles = ParticleSheet::try_from(&local.blocks)?;
        let files = local.handbook.guides.iter();
        let pictures = files
            .filter_map(|guide| guide.image.as_ref())
            .map(|path| {
                let picture = PixelArt::open(path)?;
                Ok((path.clone(), picture))
            })
            .collect::<Result<_, String>>()?;
        Ok(Self::builder()
            .local(local)
            .terrain(terrain)
            .icons(icons)
            .particles(particles)
            .pictures(pictures)
            .build())
    }
}

impl PreparedAssets {
    /// Publish both layouts together so every handshake uses the matching images.
    fn install(self, app: &mut App) {
        let atlas = Terrain::install(app, self.terrain);
        let icons = self.icons.upload(app);
        let particles = self.particles.upload(app);
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        let pictures = self.pictures.into_iter().map(|(path, picture)| {
            let size =
                Vec2::new(picture.width() as f32, picture.height() as f32);
            let usage = RenderAssetUsages::RENDER_WORLD;
            let image = Image::from_dynamic(picture, true, usage);
            (path, (images.add(image), size))
        });
        let pictures = pictures.collect();
        let assets = ClientAssets::builder()
            .local(self.local)
            .atlas(atlas)
            .icons(icons)
            .particles(particles)
            .pictures(pictures)
            .build();
        app.insert_resource(assets);
    }
}

#[derive(Resource)]
pub(crate) struct Handshake(pub Hello);

/// Preserve asset errors for later attempts without ever opening an invalid save.
#[derive(Resource)]
pub(crate) struct AssetError(pub String);

pub struct BootPlugin(pub Cli);

impl Plugin for BootPlugin {
    /// Validate content once, then let the menu and CLI share session entry.
    fn build(&self, app: &mut App) {
        app.add_plugins(SessionPlugin)
            .insert_resource(self.0.clone());
        let failed = if let Err(reason) = self.0.load_assets(app) {
            app.insert_resource(AssetError(reason));
            true
        } else {
            false
        };
        if let Some(dir) = self.0.world.clone() {
            // Existing directories are open-only, even if their header disappears before startup.
            let creation = matches!(dir.try_exists(), Ok(false)).then(|| {
                let mut rules = WorldRules::for_directory(&dir, self.0.seed);
                rules.start_season = self.0.season;
                rules
            });
            app.insert_resource(SessionRequest { dir, creation });
        }
        if failed || self.0.world.is_some() {
            app.world_mut()
                .resource_mut::<NextState<AppState>>()
                .set(AppState::Session);
        }
    }
}

impl Cli {
    /// Keep a launch-only override out of the preferences saved by F11 and menus.
    pub(crate) fn hello(&self, settings: &Settings) -> Hello {
        Hello {
            protocol_version: PROTOCOL_VERSION,
            player_name: self.name.clone(),
            view_radius: self.view_radius.unwrap_or(settings.view_distance),
        }
    }

    /// Validate terrain, sky and traveller textures before opening any save.
    fn load_assets(&self, app: &mut App) -> Result<(), String> {
        // Load texts first so a broken block definition still fails in the pack's language.
        let lang =
            Translations::load(&self.content).map_err(|e| e.to_string())?;
        app.insert_resource(Lang(lang));
        let local = Content::load(&self.content).map_err(|e| e.to_string())?;
        Book::check(&local, &app.world().resource::<Lang>().0)?;
        // Fail on a malformed traveller before packing terrain or baking any icons.
        let wardrobe = Wardrobe::load(&self.content, &local)?;
        let animals = AnimalModels::load(&local.animals)?;
        let sounds = Sounds::load(
            &self.content,
            &local.animals,
            &mut app
                .world_mut()
                .get_resource_or_init::<Assets<AudioSource>>(),
        );
        let assets = PreparedAssets::try_from(Arc::new(local))?;
        Cracks::install(app, &self.content)?;
        let environment = Environment::load(
            &self.content,
            &mut app.world_mut().resource_mut::<Assets<Image>>(),
        )?;
        assets.install(app);
        // Install both static skin projections once alongside the terrain layers.
        AvatarSkin::install(app, wardrobe);
        app.insert_resource(environment);
        app.insert_resource(sounds);
        animals.install(app);
        Ok(())
    }
}

/// Validated content and greeting for one connection to a local endpoint.
pub struct ClientSession {
    assets: PreparedAssets,
    hello: Hello,
}

impl ClientSession {
    /// Pack textures before opening a save so invalid content cannot start a server.
    pub fn new(local: Arc<Content>, hello: Hello) -> Result<Self, String> {
        // Keep all fallible asset work here, before the caller starts the server.
        Ok(Self {
            assets: PreparedAssets::try_from(local)?,
            hello,
        })
    }

    /// Attach an endpoint after installing SessionPlugin and the material stores.
    pub fn connect(self, app: &mut App, client: LocalEndpoint) {
        self.assets.install(app);
        // External peers use the same admission and teardown as integrated servers.
        app.insert_resource(Handshake(self.hello))
            .insert_resource(LocalClient::from(client));
        app.world_mut()
            .resource_mut::<NextState<AppState>>()
            .set(AppState::Session);
    }
}

impl Handshake {
    /// Register Replicon and its message readers only once across reconnects.
    pub(crate) fn install(app: &mut App) {
        app.session_cleanup::<Self>().add_plugins((
            RepliconPlugins,
            ProtocolPlugin,
            LocalClientPlugin,
        ));
        app.add_systems(OnEnter(ConnectionState::Connected), Self::greet)
            .add_systems(
                Update,
                Self::receive
                    .run_if(in_state(ClientState::Connecting))
                    .run_if(resource_exists::<Self>),
            );
    }

    /// Queue one greeting once Replicon has an active transport.
    fn greet(session: Res<'_, Self>, mut outgoing: MessageWriter<'_, Hello>) {
        outgoing.write(session.0.clone());
    }

    /// Resolve the server's IDs before publishing either registry or worker tables.
    fn accept(
        &self,
        assets: &ClientAssets,
        welcome: &Welcome,
        commands: &mut Commands<'_, '_>,
    ) -> Result<(), String> {
        tracing::info!(
            "received Welcome with view radius {}",
            welcome.view_radius
        );
        // The same codes can still mean something else on the other side.
        let local = &assets.local;
        if welcome.fingerprint != local.fingerprint {
            tracing::error!(
                "the server plays by other content: {:016x} instead of {:016x}",
                welcome.fingerprint,
                local.fingerprint
            );
            return Err("failed.other_content".into());
        }
        // Deserialization rejects invalid calendars before admission.
        // The server of a local game has the tables of this client in their own order.
        let content = if welcome.block_codes == local.blocks.codes()
            && welcome.item_codes == local.items.codes()
        {
            Arc::clone(local)
        } else {
            let content =
                local.reordered(&welcome.block_codes, &welcome.item_codes);
            Arc::new(content.map_err(|e| e.to_string())?)
        };
        if welcome.border <= 0 {
            return Err(format!("invalid world border {}", welcome.border));
        }
        // Preserve the saved view before the first movement packet.
        let motion = Motion::from(welcome.pose);
        // Resolve required IDs before publishing any partially usable gameplay state.
        let fire =
            ClientFire::try_from(&*content).map_err(|e| e.to_string())?;
        commands.insert_resource(fire);
        // Bind both prediction and drop geometry to the same negotiated IDs.
        let tables = Arc::new(assets.atlas.tables(&content.blocks));
        commands.insert_resource(ItemVisuals::new(
            &content,
            &assets.atlas,
            &tables,
        ));
        commands.insert_resource(
            ClientInventory::builder().mode(welcome.game_mode).build(),
        );
        commands.insert_resource(MeshQueue::builder().tables(tables).build());
        // Physics and fog use the negotiated world limits.
        commands.insert_resource(WorldBounds {
            border: voxelith_core::WorldBorder(welcome.border),
            view_radius: welcome.view_radius,
        });
        // Publish both time and weather before the first gameplay update.
        commands.insert_resource(ClientClock::from(welcome));
        commands.insert_resource(ClientClimate::from(welcome));
        commands.insert_resource(Chart::from(welcome.map));
        commands.insert_resource(Prospecting::from(welcome));
        commands.insert_resource(Shafts::from(welcome));
        // Public replicas carry names, so retain the local identity past the handshake.
        commands.insert_resource(crate::vitals::LocalVitals {
            name: self.0.player_name.clone(),
            meters: None,
            warmth: default(),
        });
        commands.insert_resource(motion);
        // Terrain and inventory share one negotiated registry, including colormaps.
        commands.insert_resource(ClientContent(content));
        Ok(())
    }

    /// Prioritize explicit rejections and leave the handshake exactly once.
    pub(crate) fn receive(
        mut commands: Commands<'_, '_>,
        session: Res<'_, Self>,
        assets: Res<'_, ClientAssets>,
        mut welcomes: MessageReader<'_, '_, Welcome>,
        mut rejections: MessageReader<'_, '_, Rejected>,
        (mut next, mut screen): (
            ResMut<'_, NextState<ClientState>>,
            ResMut<'_, NextState<MenuScreen>>,
        ),
    ) {
        let result = if let Some(rejected) = rejections.read().next() {
            Err(rejected.reason.clone())
        } else if let Some(welcome) = welcomes.read().next() {
            session.accept(&assets, welcome, &mut commands)
        } else {
            return;
        };
        commands.remove_resource::<Self>();
        match result {
            Ok(()) => {
                next.set(ClientState::Playing);
                screen.set(MenuScreen::None);
            },
            Err(reason) => {
                commands.insert_resource(Failure(reason));
                next.set(ClientState::Failed);
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DataDir, tests::Harness};
    use voxelith_climate::StartSeason;

    /// Reject missing, wrongly sized and invalid-alpha skins before opening a save.
    #[test]
    fn missing_or_misshapen_skin_fails_boot() {
        use clap::Parser;
        use std::fs;
        let root = tempfile::tempdir().unwrap();
        // A malformed terrain PNG makes the validation order observable without copying a pack.
        let pack = root.path().join("base");
        let file = pack.join("textures/entity/traveler.png");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::create_dir(pack.join("blocks")).unwrap();
        fs::write(pack.join("pack.json"), r#"{"id":"base"}"#).unwrap();
        fs::write(
            pack.join("blocks/rock.json"),
            r#"{"code":"rock","solid":true,"textures":{"all":"rock"}}"#,
        )
        .unwrap();
        fs::write(pack.join("textures/rock.png"), b"invalid image").unwrap();
        fs::create_dir(pack.join("models")).unwrap();
        let bundled =
            PathBuf::from(voxelith_core::BlockRegistry::BUNDLED_CONTENT);
        let skeleton = "base/models/traveler.json";
        fs::copy(bundled.join(skeleton), root.path().join(skeleton)).unwrap();
        let mut cli = Cli::parse_from(["voxelith"]);
        cli.content = root.path().to_owned();
        let mut app = Harness::stores();
        app.add_plugins(BootPlugin(cli));
        let error = &app.world().resource::<AssetError>().0;
        assert!(error.contains("traveler.png"), "{error}");
        assert!(!app.world().contains_resource::<ClientAssets>());

        let mut partial = image::RgbaImage::from_pixel(
            256,
            256,
            image::Rgba([30, 60, 90, 255]),
        );
        // The hair overlay may be transparent, but may not be translucent.
        partial.put_pixel(80, 16, image::Rgba([30, 60, 90, 100]));
        let content = Content::load(root.path()).unwrap();
        for (image, reason) in [
            (image::RgbaImage::new(128, 128), "256x256"),
            (image::RgbaImage::new(256, 256), "invalid skin alpha"),
            (partial, "(80, 16)"),
        ] {
            image.save(&file).unwrap();
            let error = Wardrobe::load(root.path(), &content).err().unwrap();
            assert!(
                error.contains("traveler.png") && error.contains(reason),
                "{error}"
            );
        }
    }

    /// A wrong value in a guide stops the game at startup. A pack without guides does not.
    #[test]
    fn wrong_values_in_a_guide_fail_boot() {
        use clap::Parser;
        use std::fs;
        let root = tempfile::tempdir().unwrap();
        let pack = root.path().join("base");
        for folder in ["blocks", "handbook", "lang", "textures"] {
            fs::create_dir_all(pack.join(folder)).unwrap();
        }
        fs::write(pack.join("pack.json"), r#"{"id":"base"}"#).unwrap();
        fs::write(
            pack.join("blocks/rock.json"),
            r#"{"code":"rock","solid":true,"textures":{"all":"rock"}}"#,
        )
        .unwrap();
        fs::write(pack.join("textures/rock.png"), b"never decoded").unwrap();
        let boot = || {
            let mut cli = Cli::parse_from(["voxelith"]);
            cli.content = root.path().to_owned();
            let mut app = Harness::stores();
            app.init_resource::<Lang>().add_plugins(BootPlugin(cli));
            app.world().resource::<AssetError>().0.clone()
        };
        // The rock has no guide, and the start gets as far as the missing traveller.
        let error = boot();
        assert!(error.contains("traveler.json"), "{error}");
        fs::write(
            pack.join("handbook/rocks.json"),
            r#"{"code":"rocks","order":1,"icon":"rock","about":["rock"]}"#,
        )
        .unwrap();
        fs::write(
            pack.join("lang/en_us.json"),
            r#"{"guide.base.rocks.title":"Rocks",
                "guide.base.rocks.text":"It holds {rock.slots}."}"#,
        )
        .unwrap();
        let error = boot();
        assert!(error.contains("rock.slots"), "{error}");
    }

    /// A later save must retain the disk radius even after an overridden greeting.
    #[test]
    fn cli_view_radius_overrides_without_saving() {
        use clap::Parser;
        let root = tempfile::tempdir().unwrap();
        let cli = Cli::parse_from([
            "voxelith",
            "--view-radius",
            "12",
            "--data-dir",
            root.path().to_str().unwrap(),
        ]);
        let data = DataDir::from(&cli);
        assert_eq!(data.0, root.path());
        let path = data.settings();
        Settings::builder()
            .view_distance(6)
            .build()
            .save(&path)
            .unwrap();
        let mut settings = Settings::load(&path);
        assert_eq!(cli.hello(&settings).view_radius, 12);
        settings.fullscreen = true;
        settings.save(&path).unwrap();
        let normal = Cli::parse_from(["voxelith"]);
        assert_eq!(normal.hello(&Settings::load(&path)).view_radius, 6);
    }

    /// A world from the command line begins in the season that the player asks for.
    #[test]
    fn cli_season_reaches_a_new_world() {
        use clap::Parser;
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("new");
        for (args, expected) in [
            (vec![], StartSeason::LateSummer),
            (vec!["--season", "late-summer"], StartSeason::LateSummer),
            (vec!["--season", "spring"], StartSeason::Spring),
        ] {
            let world = ["voxelith", "--world", dir.to_str().unwrap()];
            let mut cli = Cli::parse_from(world.into_iter().chain(args));
            // Without a pack the session never starts, and the request stays.
            cli.content = root.path().join("missing");
            let mut app = Harness::stores();
            app.add_plugins(BootPlugin(cli));
            let request = app.world().resource::<SessionRequest>();
            let rules = request.creation.as_ref().unwrap();
            assert_eq!(rules.start_season, expected);
        }
        let wrong = ["voxelith", "--season", "winter"];
        assert!(Cli::try_parse_from(wrong).is_err());
    }

    /// A server in the same process has the same tables. The same codes with other rules
    /// behind them must keep the player out.
    #[test]
    fn admission_compares_the_rules_behind_the_codes() {
        for changed in [false, true] {
            let local = Harness::layer_content();
            let mut welcome = Harness::welcome(&local.blocks);
            welcome.item_codes = local.items.codes();
            if changed {
                welcome.fingerprint ^= 1;
            }
            let Harness(mut app, _peer) = Harness::connect(local);
            app.world_mut().write_message(welcome);
            app.update();
            app.update();
            let world = app.world();
            let state = **world.resource::<State<ClientState>>();
            let content = world.get_resource::<ClientContent>();
            if changed {
                assert_eq!(state, ClientState::Failed);
                assert_eq!(
                    world.resource::<Failure>().0,
                    "failed.other_content"
                );
                assert!(content.is_none());
            } else {
                assert_eq!(state, ClientState::Playing);
                let own = &world.resource::<ClientAssets>().local;
                assert!(Arc::ptr_eq(own, &content.unwrap().0));
            }
        }
    }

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
        assert!(world.resource::<Failure>().0.contains("x:missing"));
        assert!(!world.contains_resource::<ClientContent>());
        assert!(!world.contains_resource::<MeshQueue>());
    }
}
