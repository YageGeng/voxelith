use bevy::{
    diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin},
    input::mouse::AccumulatedMouseScroll,
    prelude::*,
    text::FontSource,
};
use voxelith_climate::{CalendarConfig, GameTime, Season};
use voxelith_core::{BlockId, BlockPos, BlockRegistry};

use crate::{
    boot::{ClientState, Registry},
    chunks::{ClientChunks, TerrainQuery, WorldBounds},
    climate::{ClientSet, ClimateQuery, Form, LocalWeather},
    player::Motion,
};

pub struct HudPlugin;

impl Plugin for HudPlugin {
    /// Spawn the HUD once per session and display the updated chunk count.
    fn build(&self, app: &mut App) {
        app.add_plugins(FrameTimeDiagnosticsPlugin::default())
            .add_systems(OnEnter(ClientState::Playing), Hud::spawn)
            .add_systems(
                Update,
                // Read the same clock and column snapshot as the sky.
                (Hotbar::select, DebugText::update, UnderwaterTint::update)
                    .in_set(ClientSet::Present)
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

#[derive(Component)]
struct Hud;

#[derive(Component)]
struct DebugText;

#[derive(Component)]
pub struct SelectionText;

/// Keep the actual negotiated IDs so selection never reconstructs them.
#[derive(Resource, Default)]
pub struct Hotbar {
    index: usize,
    blocks: Vec<BlockId>,
}

impl From<&BlockRegistry> for Hotbar {
    /// Limit the negotiated non-air list to the available digit keys.
    fn from(registry: &BlockRegistry) -> Self {
        let blocks = registry
            .iter()
            .map(|(id, _)| id)
            .filter(|&id| id != BlockId::AIR)
            .take(Self::KEYS.len())
            .collect();
        Self { index: 0, blocks }
    }
}

impl Hotbar {
    const KEYS: [KeyCode; 9] = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
    ];

    /// Leave placement disabled for a registry containing only air.
    pub fn selected(&self) -> Option<BlockId> {
        self.blocks.get(self.index).copied()
    }

    /// Cycle within the available slots and refresh the label on selection.
    pub fn select(
        keys: Res<'_, ButtonInput<KeyCode>>,
        scroll: Res<'_, AccumulatedMouseScroll>,
        registry: Res<'_, Registry>,
        mut bar: ResMut<'_, Self>,
        mut text: Single<'_, '_, &mut Text, With<SelectionText>>,
    ) {
        let count = bar.blocks.len();
        if count == 0 {
            return;
        }
        if let Some(index) = Self::KEYS
            .iter()
            .take(count)
            .position(|&key| keys.just_pressed(key))
        {
            bar.index = index;
        } else if scroll.delta.y > 0. {
            bar.index = (bar.index + count - 1) % count;
        } else if scroll.delta.y < 0. {
            bar.index = (bar.index + 1) % count;
        }
        if bar.is_changed()
            && let Some(def) = bar.selected().and_then(|id| registry.0.def(id))
        {
            text.0 = format!("[{}]  {}", bar.index + 1, def.code);
        }
    }
}

/// Tint the scene behind the HUD only when the actual camera eye is submerged.
#[derive(Component)]
struct UnderwaterTint;

impl UnderwaterTint {
    /// Sample the world-space eye independently of body contact and origin shifts.
    fn update(
        motion: Res<'_, Motion>,
        terrain: TerrainQuery<'_>,
        mut tint: Single<'_, '_, &mut Visibility, With<Self>>,
    ) {
        let eye = BlockPos(motion.pose.eye().floor().as_ivec3());
        tint.set_if_neq(if terrain.fluid(eye) {
            Visibility::Visible
        } else {
            Visibility::Hidden
        });
    }
}

impl Hud {
    /// Center the reticle independently of the sizes of both text panels.
    fn spawn(
        mut commands: Commands<'_, '_>,
        mut fonts: ResMut<'_, Assets<Font>>,
    ) {
        // Bevy's default font lacks Chinese. Embed just the HUD glyphs as a fallback.
        let cjk = fonts.add(Font::from_bytes(
            include_bytes!("../fonts/hud-cjk.otf").to_vec(),
        ));
        commands
            .spawn((
                Self,
                Node {
                    width: percent(100),
                    height: percent(100),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                children![
                    // Place the overlay below the panels and reticle, above the 3D scene.
                    (
                        UnderwaterTint,
                        Node {
                            position_type: PositionType::Absolute,
                            width: percent(100),
                            height: percent(100),
                            ..default()
                        },
                        ZIndex(-1),
                        BackgroundColor(Color::srgba(0.12, 0.30, 0.55, 0.45)),
                        Visibility::Hidden,
                    ),
                    (
                        Node {
                            position_type: PositionType::Absolute,
                            left: px(14),
                            top: px(14),
                            padding: UiRect::axes(px(12), px(8)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.02, 0.04, 0.06, 0.68)),
                        children![(
                            DebugText,
                            Text::default(),
                            TextFont {
                                font: FontSource::list([
                                    Handle::<Font>::default(),
                                    cjk
                                ]),
                                ..TextFont::from_font_size(16.)
                            }
                        )]
                    ),
                    (
                        Node {
                            position_type: PositionType::Absolute,
                            bottom: px(24),
                            padding: UiRect::axes(px(16), px(9)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.02, 0.04, 0.06, 0.8)),
                        children![(
                            SelectionText,
                            Text::default(),
                            TextFont::from_font_size(20.)
                        )]
                    ),
                ],
            ))
            .with_children(|root| {
                // Use pixel-aligned bars instead of relying on a font's plus sign metrics.
                for (width, height, color) in [
                    (20, 4, Color::BLACK),
                    (4, 20, Color::BLACK),
                    (18, 2, Color::WHITE),
                    (2, 18, Color::WHITE),
                ] {
                    root.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            width: px(width),
                            height: px(height),
                            ..default()
                        },
                        BackgroundColor(color),
                    ));
                }
            });
    }
}

impl DebugText {
    /// Keep calendar time visible even while waiting for the player's climate grid.
    fn climate_line(
        time: GameTime,
        cfg: &CalendarConfig,
        local: Option<LocalWeather>,
    ) -> String {
        let date = time.date(cfg);
        let stamp = format!(
            "第{}年 {:02}-{:02} {:02}:{:02}",
            date.year, date.month, date.day, date.hour, date.minute
        );
        let Some(local) = local else {
            return format!("{stamp}  —  —  —");
        };
        let temp = local.temperature;
        let rain = local.precipitation;
        let season = match time.season(cfg, local.latitude.northern) {
            Season::Spring => "春",
            Season::Summer => "夏",
            Season::Autumn => "秋",
            Season::Winter => "冬",
        };
        let weather = if rain <= 0. {
            "晴".to_owned()
        } else if local.form() == Form::Snow {
            format!("雪 {rain:.2}")
        } else {
            format!("雨 {rain:.2}")
        };
        format!("{stamp}  {season}  {temp:.1}°C  {weather}")
    }

    /// Show the smoothed frame rate and the same feet position used for physics.
    pub fn update(
        motion: Res<'_, Motion>,
        chunks: Res<'_, ClientChunks>,
        bounds: Res<'_, WorldBounds>,
        climate: ClimateQuery<'_>,
        diagnostics: Res<'_, DiagnosticsStore>,
        mut text: Single<'_, '_, &mut Text, With<Self>>,
    ) {
        let fps = diagnostics
            .get(&FrameTimeDiagnosticsPlugin::FPS)
            .and_then(|d| d.smoothed())
            .unwrap_or_default();
        // Use world coordinates so a render origin shift never changes the HUD.
        let [x, y, z] = motion.pose.position.to_array();
        let chunk = motion.chunk().0;
        let loaded = chunks.0.len();
        // The nearer of the X and Z walls determines the remaining distance.
        let distance =
            bounds.border.distance(motion.pose.position).max(0.).floor();
        // Use feet coordinates for climate, matching the sky even at column seams.
        let weather = Self::climate_line(
            climate.clock.now(),
            &climate.clock.config,
            climate.at_player(),
        );
        let label = format!(
            "FPS    {fps:.0}\nXYZ    {x:.2}  {y:.2}  {z:.2}\nChunk  {}  {}  {}\nColumn {} {}   Border {distance:.0}\nLoaded {loaded}\n{weather}",
            chunk.x, chunk.y, chunk.z, chunk.x, chunk.z
        );
        if text.0 != label {
            text.0 = label;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use voxelith_core::BlockRegistry;

    /// Format dates, local seasons, precipitation phase and unavailable readings.
    #[test]
    fn hud_line_format() {
        let cfg = CalendarConfig {
            days_per_month: 30,
            ..default()
        };
        let time = GameTime {
            total_hours: (5. * 30. + 13.) * 24. + 13.4,
        };
        use voxelith_climate::Latitude;
        let local = |z, temperature, precipitation| {
            Some(LocalWeather {
                latitude: Latitude::at(z, Latitude::POLAR_EQUATOR_DISTANCE),
                temperature,
                precipitation,
            })
        };
        assert_eq!(
            DebugText::climate_line(time, &cfg, local(0, 21.3, 0.42)),
            "第1年 06-14 13:24  夏  21.3°C  雨 0.42"
        );
        assert_eq!(
            DebugText::climate_line(time, &cfg, local(40_000, -2., 0.5)),
            "第1年 06-14 13:24  冬  -2.0°C  雪 0.50"
        );
        assert_eq!(
            DebugText::climate_line(time, &cfg, local(0, 4., 0.)),
            "第1年 06-14 13:24  夏  4.0°C  晴"
        );
        assert_eq!(
            DebugText::climate_line(time, &cfg, None),
            "第1年 06-14 13:24  —  —  —"
        );
    }

    /// Wading leaves the HUD clear until the eye crosses the fluid surface.
    #[test]
    fn tint_visible_only_with_eye_in_fluid() {
        use bevy::math::DVec3;
        use voxelith_core::{ChunkStorage, WorldBorder};

        let registry =
            BlockRegistry::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
                .unwrap();
        let water = registry.id("base:water-salt").unwrap();
        let cell = BlockPos(IVec3::new(-1, 1, 0));
        let mut storage = ChunkStorage::Uniform(BlockId::AIR);
        storage.set(cell.local(), water);
        let mut chunks = ClientChunks::default();
        chunks.0.insert(cell.chunk(), storage.into());
        let mut app = App::new();
        app.insert_resource(Registry(registry))
            .insert_resource(chunks)
            .insert_resource(WorldBounds {
                border: WorldBorder(100),
            })
            .insert_resource(Motion::from(DVec3::new(-0.1, 1., 0.)))
            // The debug panel installs a bundled Chinese fallback.
            .init_resource::<Assets<Font>>()
            .add_systems(Startup, Hud::spawn)
            .add_systems(Update, UnderwaterTint::update);
        let mut tint = app
            .world_mut()
            .query_filtered::<&Visibility, With<UnderwaterTint>>();
        for (feet, expected) in [
            (1., Visibility::Hidden),
            (0., Visibility::Visible),
            (0.4, Visibility::Hidden),
        ] {
            app.world_mut().resource_mut::<Motion>().pose.position.y = feet;
            app.update();
            assert_eq!(*tint.single(app.world()).unwrap(), expected);
        }
    }

    /// Slots follow server IDs and scrolling wraps even on a short registry.
    #[test]
    fn hotbar_uses_server_order_and_wraps() {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let registry = BlockRegistry::load(root)
            .unwrap()
            .reordered(&[
                "core:air".into(),
                "base:granite".into(),
                "base:bricks".into(),
            ])
            .unwrap();
        let mut app = App::new();
        app.insert_resource(Hotbar::from(&registry))
            .insert_resource(Registry(registry))
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<AccumulatedMouseScroll>()
            // The debug panel installs a bundled Chinese fallback.
            .init_resource::<Assets<Font>>()
            .add_systems(Startup, Hud::spawn)
            .add_systems(Update, Hotbar::select);
        app.update();
        let world = app.world_mut();
        let mut label = world.query_filtered::<&Text, With<SelectionText>>();
        assert_eq!(label.single(world).unwrap().0, "[1]  base:granite");
        world.resource_mut::<AccumulatedMouseScroll>().delta.y = 1.;
        app.update();
        assert_eq!(label.single(app.world()).unwrap().0, "[2]  base:bricks");
        app.world_mut()
            .resource_mut::<AccumulatedMouseScroll>()
            .delta
            .y = -1.;
        app.update();
        assert_eq!(
            app.world().resource::<Hotbar>().selected(),
            Some(BlockId(1))
        );
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Digit2);
        app.update();
        assert_eq!(
            app.world().resource::<Hotbar>().selected(),
            Some(BlockId(2))
        );
    }
}
