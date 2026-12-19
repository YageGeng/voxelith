use bevy::{
    diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin},
    input::mouse::AccumulatedMouseScroll,
    prelude::*,
    text::FontSource,
};
use voxelith_climate::{CalendarConfig, GameTime, Season};
use voxelith_core::{BlockId, BlockRegistry};

use crate::{
    ClientSet,
    boot::{ClientState, Registry},
    chunks::{ClientChunks, WorldBounds},
    climate::{ClimateView, Form, WeatherSample},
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
                (
                    Hotbar::select,
                    DebugPanel::toggle,
                    // Format only after F3 has made the panel visible this frame.
                    DebugText::update
                        .after(DebugPanel::toggle)
                        .run_if(DebugPanel::visible),
                    SelectionPanel::update,
                )
                    .in_set(ClientSet::Present)
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

#[derive(Component)]
struct Hud;

/// Marker for the debug text panel toggled by F3.
#[derive(Component)]
struct DebugPanel;

#[derive(Component)]
struct DebugText;

/// Marker and visibility timer for the bottom block-name label.
#[derive(Component)]
struct SelectionPanel {
    timer: Timer,
}

#[derive(Component)]
struct SelectionText;

/// Keep the actual negotiated IDs so selection never reconstructs them.
#[derive(Resource)]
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
    fn select(
        keys: Res<'_, ButtonInput<KeyCode>>,
        scroll: Res<'_, AccumulatedMouseScroll>,
        registry: Res<'_, Registry>,
        mut bar: ResMut<'_, Self>,
        mut text: Single<'_, '_, &mut Text, With<SelectionText>>,
        mut panel: Single<'_, '_, (&mut SelectionPanel, &mut Visibility)>,
    ) {
        let count = bar.blocks.len();
        if count == 0 {
            return;
        }
        let previous = bar.index;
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
        // Restart the fade timer only when the selected slot actually changes.
        if bar.index != previous {
            panel.0.timer.reset();
            panel.1.set_if_neq(Visibility::Visible);
        }
    }
}

impl DebugPanel {
    /// Skip diagnostic and climate formatting while the debug panel is hidden.
    fn visible(panel: Single<'_, '_, &Visibility, With<Self>>) -> bool {
        **panel == Visibility::Visible
    }

    /// Toggle the debug text block with F3.
    fn toggle(
        keys: Res<'_, ButtonInput<KeyCode>>,
        mut panel: Single<'_, '_, &mut Visibility, With<Self>>,
    ) {
        if keys.just_pressed(KeyCode::F3) {
            let next = if **panel == Visibility::Visible {
                Visibility::Hidden
            } else {
                Visibility::Visible
            };
            panel.set_if_neq(next);
        }
    }
}

impl SelectionPanel {
    /// Duration in seconds that the block-name label stays visible.
    const VISIBLE_SECONDS: f32 = 2.0;

    /// Hide the block-name label once its visibility window expires.
    fn update(
        time: Res<'_, Time>,
        mut panel: Single<'_, '_, (&mut Self, &mut Visibility)>,
    ) {
        panel.0.timer.tick(time.delta());
        let finished = panel.0.timer.is_finished();
        panel.1.set_if_neq(if finished {
            Visibility::Hidden
        } else {
            Visibility::Visible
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
                // Remove the reticle and panels before displaying a session error.
                DespawnOnExit(ClientState::Playing),
                Node {
                    width: percent(100),
                    height: percent(100),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                children![
                    // Camera fog now handles immersion without tinting UI elements.
                    (
                        DebugPanel,
                        Node {
                            position_type: PositionType::Absolute,
                            left: px(14),
                            top: px(14),
                            padding: UiRect::axes(px(12), px(8)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.02, 0.04, 0.06, 0.68)),
                        Visibility::Hidden,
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
                        SelectionPanel {
                            timer: Timer::from_seconds(
                                SelectionPanel::VISIBLE_SECONDS,
                                TimerMode::Once,
                            ),
                        },
                        Node {
                            position_type: PositionType::Absolute,
                            bottom: px(24),
                            padding: UiRect::axes(px(16), px(9)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.02, 0.04, 0.06, 0.8)),
                        Visibility::Visible,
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
        local: Option<WeatherSample>,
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
    fn update(
        motion: Res<'_, Motion>,
        chunks: Res<'_, ClientChunks>,
        bounds: Res<'_, WorldBounds>,
        view: ClimateView<'_>,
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
            view.clock.now(),
            view.climate.fields.calendar(),
            view.local.0,
        );
        let label = format!(
            "FPS    {fps:.0}\nXYZ    {x:.2}  {y:.2}  {z:.2}\nChunk  {}  {}  {}\nBorder {distance:.0}\nLoaded {loaded}\n{weather}",
            chunk.x, chunk.y, chunk.z
        );
        if text.0 != label {
            text.0 = label;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{path::Path, time::Duration};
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
            Some(WeatherSample {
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

    /// The debug panel starts hidden and F3 toggles its visibility.
    #[test]
    fn hud_hidden_until_f3() {
        let mut app = App::new();
        app.init_resource::<Assets<Font>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_systems(Startup, Hud::spawn)
            .add_systems(Update, DebugPanel::toggle);
        app.update();
        let mut panel = app
            .world_mut()
            .query_filtered::<&Visibility, With<DebugPanel>>();
        assert_eq!(*panel.single(app.world()).unwrap(), Visibility::Hidden);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::F3);
        app.update();
        assert_eq!(*panel.single(app.world()).unwrap(), Visibility::Visible);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::F3);
        app.update();
        assert_eq!(*panel.single(app.world()).unwrap(), Visibility::Hidden);
    }

    /// The block-name label stays visible for two seconds after selection.
    #[test]
    fn block_name_hides_after_two_seconds() {
        let registry =
            BlockRegistry::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
                .unwrap();
        let mut app = App::new();
        app.insert_resource(Hotbar::from(&registry))
            .insert_resource(Registry(registry))
            .init_resource::<Time>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<AccumulatedMouseScroll>()
            .init_resource::<Assets<Font>>()
            .add_systems(Startup, Hud::spawn)
            .add_systems(
                Update,
                (Hotbar::select, SelectionPanel::update).chain(),
            );
        app.update();
        let mut panel = app
            .world_mut()
            .query_filtered::<&Visibility, With<SelectionPanel>>();
        assert_eq!(*panel.single(app.world()).unwrap(), Visibility::Visible);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Digit2);
        app.update();
        assert_eq!(*panel.single(app.world()).unwrap(), Visibility::Visible);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(1900));
        app.update();
        assert_eq!(*panel.single(app.world()).unwrap(), Visibility::Visible);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(200));
        app.update();
        assert_eq!(*panel.single(app.world()).unwrap(), Visibility::Hidden);
    }
}
