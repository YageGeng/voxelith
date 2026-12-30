//! The panel for F3 with the frame rate, the place, the weather and the room.
use bevy::{
    diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin},
    ecs::system::SystemParam,
    prelude::*,
};
use voxelith_climate::{CalendarConfig, GameTime, Season};

use crate::{
    chunks::{ClientChunks, WorldBounds},
    climate::{ClimateView, WeatherSample},
    i18n::Locale,
    input::{Action, Input},
    map::Chart,
    player::Motion,
    rooms::RoomView,
    ui::{UiFont, palette},
};

/// Marker for the debug text panel toggled by F3.
#[derive(Component)]
pub(super) struct DebugPanel;

#[derive(Component)]
pub(super) struct DebugText;

impl DebugPanel {
    /// Lay out the panel, which starts hidden.
    pub(super) fn bundle(font: &UiFont) -> impl Bundle + use<> {
        // Camera fog now handles immersion without tinting UI elements.
        (
            Self,
            Node {
                position_type: PositionType::Absolute,
                left: px(14),
                top: px(14),
                padding: UiRect::axes(px(12), px(8)),
                ..default()
            },
            BackgroundColor(palette::HUD.with_alpha(0.68)),
            Visibility::Hidden,
            children![(
                DebugText,
                Text::default(),
                // Share one Chinese fallback across all overlays.
                font.at(16.)
            )],
        )
    }

    /// Skip diagnostic and climate formatting while the debug panel is hidden.
    pub(super) fn visible(
        panel: Single<'_, '_, &Visibility, With<Self>>,
    ) -> bool {
        **panel == Visibility::Visible
    }

    /// Toggle the debug text block.
    pub(super) fn toggle(
        input: Res<'_, Input>,
        mut panel: Single<'_, '_, &mut Visibility, With<Self>>,
    ) {
        if input.just_pressed(Action::ToggleDebug) {
            let next = if **panel == Visibility::Visible {
                Visibility::Hidden
            } else {
                Visibility::Visible
            };
            panel.set_if_neq(next);
        }
    }
}

/// Player location within the loaded and bounded part of the world.
#[derive(SystemParam)]
pub(super) struct DebugPosition<'w> {
    motion: Res<'w, Motion>,
    chunks: Res<'w, ClientChunks>,
    bounds: Res<'w, WorldBounds>,
    chart: Res<'w, Chart>,
}

impl DebugText {
    /// Keep calendar time visible even while waiting for the player's climate grid.
    fn climate_line(
        time: GameTime,
        cfg: &CalendarConfig,
        local: Option<WeatherSample>,
        locale: &Locale<'_>,
    ) -> String {
        let date = time.date(cfg);
        let stamp = locale.format(
            "debug.date",
            &[
                ("year", date.year.to_string()),
                ("month", format!("{:02}", date.month)),
                ("day", format!("{:02}", date.day)),
                ("time", format!("{:02}:{:02}", date.hour, date.minute)),
            ],
        );
        let Some(local) = local else {
            return format!("{stamp}  —  —  —");
        };
        let temp = local.temperature;
        let rain = local.precipitation;
        let season =
            locale.text(match time.season(cfg, local.latitude.hemisphere) {
                Season::Spring => "season.spring",
                Season::Summer => "season.summer",
                Season::Autumn => "season.autumn",
                Season::Winter => "season.winter",
            });
        // Use the same snow threshold as the server's rain check.
        let weather = locale.format(
            if rain <= 0. {
                "weather.clear"
            } else if local.is_snow() {
                "weather.snow"
            } else {
                "weather.rain"
            },
            &[("value", format!("{rain:.2}"))],
        );
        format!("{stamp}  {season}  {temp:.1}°C  {weather}")
    }

    /// Show the smoothed frame rate and the same feet position used for physics.
    pub(super) fn update(
        position: DebugPosition<'_>,
        view: ClimateView<'_>,
        diagnostics: Res<'_, DiagnosticsStore>,
        locale: Locale<'_>,
        mut rooms: RoomView<'_>,
        mut text: Single<'_, '_, &mut Text, With<Self>>,
    ) {
        let DebugPosition {
            motion,
            chunks,
            bounds,
            chart,
        } = position;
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
            &locale,
        );
        let mut label = locale.format(
            if chart.tells_places() {
                "debug.status"
            } else {
                "debug.status_plain"
            },
            &[
                ("fps", format!("{fps:.0}")),
                ("x", format!("{x:.2}")),
                ("y", format!("{y:.2}")),
                ("z", format!("{z:.2}")),
                ("chunk_x", chunk.x.to_string()),
                ("chunk_y", chunk.y.to_string()),
                ("chunk_z", chunk.z.to_string()),
                ("border", format!("{distance:.0}")),
                ("loaded", loaded.to_string()),
            ],
        );
        label.push('\n');
        label.push_str(&weather);
        label.push('\n');
        label.push_str(&rooms.line(&locale, chart.tells_places()));
        if text.0 != label {
            text.0 = label;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Hud;
    use super::*;
    use crate::{ClientInventory, tests::Harness};
    use bevy::ecs::system::RunSystemOnce;
    use voxelith_climate::Latitude;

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
        let local = |z, temperature, precipitation| {
            Some(WeatherSample {
                latitude: Latitude::at(z),
                temperature,
                precipitation,
            })
        };
        let mut app = Harness::base().0;
        for (local, expected) in [
            (
                local(0, 21.3, 0.42),
                "第1年 06-14 13:24  夏  21.3°C  雨 0.42",
            ),
            (
                local(40_000, -2., 0.5),
                "第1年 06-14 13:24  冬  -2.0°C  雪 0.50",
            ),
            (local(0, 4., 0.), "第1年 06-14 13:24  夏  4.0°C  晴"),
            (None, "第1年 06-14 13:24  —  —  —"),
        ] {
            let line = app
                .world_mut()
                .run_system_once(move |locale: Locale<'_>| {
                    DebugText::climate_line(time, &cfg, local, &locale)
                })
                .unwrap();
            assert_eq!(line, expected);
        }
    }

    /// The debug panel starts hidden and F3 toggles its visibility.
    #[test]
    fn hud_hidden_until_f3() {
        let mut app = App::new();
        // Use the same system stack as the selection panel.
        app.init_resource::<crate::ui::UiFont>()
            // The HUD now sizes its row from the actual player inventory.
            .insert_resource(ClientInventory::builder().mode(default()).build())
            .add_plugins(crate::input::InputPlugin)
            .init_resource::<Assets<Image>>()
            .add_systems(Startup, Hud::spawn)
            .add_systems(Update, DebugPanel::toggle);
        app.update();
        let mut panel = app
            .world_mut()
            .query_filtered::<&Visibility, With<DebugPanel>>();
        assert_eq!(*panel.single(app.world()).unwrap(), Visibility::Hidden);
        Harness::press_key(&mut app, KeyCode::F3);
        app.update();
        assert_eq!(*panel.single(app.world()).unwrap(), Visibility::Visible);
        Harness::press_key(&mut app, KeyCode::F3);
        app.update();
        assert_eq!(*panel.single(app.world()).unwrap(), Visibility::Hidden);
    }
}
