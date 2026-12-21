use bevy::{
    diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin},
    ecs::system::SystemParam,
    prelude::*,
};
use voxelith_climate::{CalendarConfig, GameTime, Season};

use crate::{
    ClientContent, ClientInventory, ClientSet, ClientState,
    chunks::{ClientChunks, WorldBounds},
    climate::{ClimateView, WeatherSample},
    i18n::{ItemNames, Locale},
    interaction::Aim,
    player::Motion,
    ui::{Slot, VitalBar},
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
                    // Menu keystrokes cannot change the gameplay overlay.
                    DebugPanel::toggle.run_if(crate::Paused::active),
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
pub(crate) struct Hud;

/// Marker for the debug text panel toggled by F3.
#[derive(Component)]
struct DebugPanel;

#[derive(Component)]
struct DebugText;

/// Marker and visibility timer for the bottom block-name label.
#[derive(Component)]
struct SelectionPanel {
    timer: Timer,
    // A slot may change item without a digit or wheel event.
    last: Option<(u8, voxelith_core::ItemId)>,
    // Count, spoilage and position do not affect the text.
    pit: Option<PitLabel>,
}

/// Cache only the inputs that affect the persistent pit label.
#[derive(Clone, Copy, PartialEq)]
enum PitLabel {
    Cooking { minutes: u16, percent: Option<u8> },
    Cooked,
}

impl PitLabel {
    /// Keep a bare title until the replica arrives and ignore further fuel changes once cooked.
    fn targeted(aim: &Aim, content: &ClientContent) -> Option<Self> {
        let Aim::Pit { replica, .. } = aim else {
            return None;
        };
        let percent =
            if let Some((stack, percent)) = replica.and_then(|pit| pit.rack) {
                if content.0.items.def(stack.item)?.cooks_into.is_none() {
                    return Some(Self::Cooked);
                }
                Some(percent)
            } else {
                None
            };
        Some(Self::Cooking {
            minutes: replica.map_or(0, |pit| pit.fuel_minutes),
            percent,
        })
    }

    /// Omit empty sections and replace the details with a single completion notice.
    fn text(self, locale: &Locale<'_>) -> String {
        let mut parts = vec![locale.text("block.base.fire-pit").to_owned()];
        match self {
            Self::Cooked => parts.push(locale.text("pit.cooked").to_owned()),
            Self::Cooking { minutes, percent } => {
                if minutes > 0 {
                    let hours = format!("{:.1}", f32::from(minutes) / 60.);
                    parts.push(locale.format("pit.fuel", &[("hours", hours)]));
                }
                if let Some(p) = percent {
                    parts.push(
                        locale.format(
                            "pit.cooking",
                            &[("percent", p.to_string())],
                        ),
                    );
                }
            },
        }
        parts.join(" · ")
    }
}

#[derive(Component)]
struct SelectionText;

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

    /// Let a targeted pit override the slot label without extending its timeout.
    fn update(
        time: Res<'_, Time>,
        player: Res<'_, ClientInventory>,
        // Headless sessions can present slot labels without pointer interaction.
        aim: Option<Res<'_, Aim>>,
        names: ItemNames<'_>,
        mut text: Single<'_, '_, &mut Text, With<SelectionText>>,
        mut panel: Single<'_, '_, (&mut Self, &mut Visibility)>,
    ) {
        let ItemNames { content, locale } = names;
        let bar = &player.inventory;
        let selected =
            bar.selected_stack().map(|stack| (bar.selected, stack.item));
        let changed = panel.0.last != selected;
        if changed {
            panel.0.last = selected;
            panel.0.timer.reset();
        } else if !panel.0.timer.is_finished() {
            panel.0.timer.tick(time.delta());
        }
        let pit = aim
            .as_deref()
            .and_then(|aim| PitLabel::targeted(aim, &content));
        let visible = pit.is_some()
            || (selected.is_some() && !panel.0.timer.is_finished());
        if pit != panel.0.pit
            || locale.is_changed()
            || (pit.is_none() && changed)
        {
            panel.0.pit = pit;
            if let Some(label) = pit {
                text.set_if_neq(Text(label.text(&locale)));
            } else if visible
                && let Some((slot, item)) = selected
                && let Some(def) = content.0.items.def(item)
            {
                text.set_if_neq(Text(format!(
                    "[{}]  {}",
                    (slot + 1) % 10,
                    locale.item(def)
                )));
            }
        }
        panel.1.set_if_neq(if visible {
            Visibility::Visible
        } else {
            Visibility::Hidden
        });
    }
}

impl Hud {
    // Share the hotbar anchor with the survival tracks above it.
    pub(crate) const HOTBAR_BOTTOM: f32 = 16.;

    /// Center the reticle independently of the sizes of both text panels.
    fn spawn(
        mut commands: Commands<'_, '_>,
        font: Res<'_, crate::ui::UiFont>,
        player: Res<'_, ClientInventory>,
    ) {
        commands
            .spawn((
                Self,
                // Keep this root scoped to its world, including the saving screen.
                DespawnOnExit(crate::AppState::Session),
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
                            // Share one Chinese fallback across all overlays.
                            font.at(16.)
                        )]
                    ),
                    (
                        SelectionPanel {
                            last: None,
                            pit: None,
                            timer: Timer::from_seconds(
                                SelectionPanel::VISIBLE_SECONDS,
                                TimerMode::Once,
                            ),
                        },
                        Node {
                            position_type: PositionType::Absolute,
                            // Keep the transient name above the oxygen track.
                            bottom: px(VitalBar::BOTTOM
                                + VitalBar::HEIGHT
                                + 6.),
                            padding: UiRect::axes(px(16), px(9)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.02, 0.04, 0.06, 0.8)),
                        Visibility::Visible,
                        children![(
                            SelectionText,
                            Text::default(),
                            // The same label now displays Chinese pit details.
                            font.at(20.)
                        )]
                    ),
                ],
            ))
            .with_children(|root| {
                // Bind each frame to its negotiated inventory index, including digit zero.
                let count = player.inventory.hotbar.len() as u8;
                VitalBar::spawn(root, count);
                root.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        bottom: px(Self::HOTBAR_BOTTOM),
                        column_gap: px(Slot::GAP),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.02, 0.04, 0.06, 0.65)),
                ))
                .with_children(|bar| {
                    // HUD slots share the inventory layout but never opt into hit testing.
                    for index in 0..count {
                        Slot::Cell(voxelith_core::SlotRef::Hotbar(index))
                            .spawn(bar);
                    }
                    // Keep the progress ring independent of slot icon rebuilds.
                    crate::interaction::UseProgress::spawn(bar);
                });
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

/// Player location within the loaded and bounded part of the world.
#[derive(SystemParam)]
struct DebugPosition<'w> {
    motion: Res<'w, Motion>,
    chunks: Res<'w, ClientChunks>,
    bounds: Res<'w, WorldBounds>,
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
            locale.text(match time.season(cfg, local.latitude.northern) {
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
    fn update(
        position: DebugPosition<'_>,
        view: ClimateView<'_>,
        diagnostics: Res<'_, DiagnosticsStore>,
        locale: Locale<'_>,
        mut text: Single<'_, '_, &mut Text, With<Self>>,
    ) {
        let DebugPosition {
            motion,
            chunks,
            bounds,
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
            "debug.status",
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
        if text.0 != label {
            text.0 = label;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::{
        ecs::system::RunSystemOnce, input::mouse::AccumulatedMouseScroll,
    };
    use std::{path::Path, time::Duration};
    use voxelith_core::{BlockRegistry, Content};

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
        let mut app = crate::tests::Harness::base().0;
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

    impl SelectionPanel {
        /// Populate the first and last slots to exercise ten-slot wraparound.
        fn selection_app() -> App {
            let content =
                Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
                    .unwrap();
            let mut player = ClientInventory::builder().mode(default()).build();
            for (slot, code) in [(0, "base:granite"), (9, "base:bricks")] {
                // Use stack defaults so non-food fixtures carry no spoilage.
                player.inventory.hotbar[slot] = Some(
                    voxelith_core::ItemStack::builder()
                        .item(content.items.id(code).unwrap())
                        .count(1)
                        .build(),
                );
            }
            let mut app = App::new();
            // Install the texts without a time plugin, since tests advance the clock.
            app.insert_resource(
                crate::Settings::builder().language("zh_cn").build(),
            )
            .add_plugins(crate::SettingsPlugin)
            .insert_resource(crate::i18n::Lang::bundled())
            .init_resource::<Time>()
            .init_resource::<Aim>()
                .insert_resource(player)
                .insert_resource(ClientContent(content))
                .add_message::<voxelith_protocol::InventoryRequest>()
                .init_resource::<ButtonInput<KeyCode>>()
                .init_resource::<AccumulatedMouseScroll>()
                // System family selection needs no asset store.
                .init_resource::<crate::ui::UiFont>()
                .add_systems(Startup, Hud::spawn)
                .add_systems(
                    Update,
                    (ClientInventory::hotkeys, SelectionPanel::update).chain(),
                );
            app
        }
    }

    /// Check real selection text, including the slot timeout and unchanged-frame writes.
    #[test]
    fn pit_label_text() {
        use voxelith_core::{BlockPos, ItemStack};
        use voxelith_protocol::FirePit;
        let mut app = SelectionPanel::selection_app();
        app.update();
        let world = app.world_mut();
        let mut label =
            world.query_filtered::<Ref<'_, Text>, With<SelectionText>>();
        let mut visibility =
            world.query_filtered::<&Visibility, With<SelectionPanel>>();
        let content = &world.resource::<ClientContent>().0;
        let raw = ItemStack::fresh(
            content.items.id("base:bolete").unwrap(),
            1,
            content,
        )
        .unwrap();
        let cooked = ItemStack::fresh(
            content.items.id("base:roasted-bolete").unwrap(),
            1,
            content,
        )
        .unwrap();
        let pos = BlockPos(IVec3::ZERO);
        for (fuel_minutes, rack, expected) in [
            (150, Some((raw, 60)), "火塘 · 燃料 2.5 小时 · 烤制 60%"),
            (150, Some((cooked, 100)), "火塘 · 已烤熟"),
            (0, Some((cooked, 100)), "火塘 · 已烤熟"),
            (60, None, "火塘 · 燃料 1.0 小时"),
            (0, None, "火塘"),
        ] {
            app.insert_resource(Aim::Pit {
                pos,
                lit: true,
                replica: Some(FirePit {
                    pos,
                    fuel_minutes,
                    rack,
                }),
            });
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_secs(3));
            app.update();
            assert_eq!(label.single(app.world()).unwrap().0, expected);
            assert_eq!(
                *visibility.single(app.world()).unwrap(),
                Visibility::Visible
            );
            app.world_mut().clear_trackers();
            app.update();
            assert!(!label.single(app.world()).unwrap().is_changed());
        }
        app.insert_resource(Aim::Other);
        app.update();
        assert_eq!(
            *visibility.single(app.world()).unwrap(),
            Visibility::Hidden
        );
    }

    /// The label follows real inventory slots, including digit zero.
    #[test]
    fn hotbar_uses_server_order_and_wraps() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let world = app.world_mut();
        let mut label = world.query_filtered::<&Text, With<SelectionText>>();
        assert_eq!(label.single(world).unwrap().0, "[1]  花岗岩");
        world.resource_mut::<AccumulatedMouseScroll>().delta.y = 1.;
        app.update();
        assert_eq!(label.single(app.world()).unwrap().0, "[0]  砖块");
        app.world_mut()
            .resource_mut::<AccumulatedMouseScroll>()
            .delta
            .y = -1.;
        app.update();
        assert_eq!(
            app.world().resource::<ClientInventory>().inventory.selected,
            0
        );
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Digit0);
        app.update();
        assert_eq!(
            app.world().resource::<ClientInventory>().inventory.selected,
            9
        );
    }

    /// The debug panel starts hidden and F3 toggles its visibility.
    #[test]
    fn hud_hidden_until_f3() {
        let mut app = App::new();
        // Use the same system stack as the selection panel.
        app.init_resource::<crate::ui::UiFont>()
            // The HUD now sizes its row from the actual player inventory.
            .insert_resource(ClientInventory::builder().mode(default()).build())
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
        // Use the same predicted selection path as the wraparound test.
        let mut app = SelectionPanel::selection_app();
        app.update();
        let mut panel = app
            .world_mut()
            .query_filtered::<&Visibility, With<SelectionPanel>>();
        assert_eq!(*panel.single(app.world()).unwrap(), Visibility::Visible);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Digit0);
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
