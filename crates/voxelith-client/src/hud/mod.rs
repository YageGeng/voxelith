//! Show what a player holds, aims at and needs to know during the game.
mod farm;
mod label;
mod notice;
mod traits;
mod warmth;
mod wear;

use bevy::{
    diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin},
    ecs::system::SystemParam,
    prelude::*,
};
use voxelith_climate::{CalendarConfig, GameTime, Season};
use voxelith_core::ItemId;

use crate::{
    ClientInventory, ClientSet, ClientState,
    animals::Arms,
    chunks::{ClientChunks, WorldBounds},
    climate::{ClimateView, WeatherSample},
    fishing::OwnLine,
    i18n::{ItemNames, Locale},
    input::{Action, Input},
    interaction::Aim,
    player::Motion,
    rooms::RoomView,
    session::SessionResources,
    ui::{Displayed, Shown, Slot, UiFont, VitalBar, palette},
    view::Perspective,
};
use farm::FarmPanel;
use label::{Insight, Label};
pub(crate) use notice::Notice;
use traits::TraitPanel;
use warmth::Frost;
pub(crate) use warmth::WarmthPanel;
use wear::WearNotice;

pub struct HudPlugin;

impl Plugin for HudPlugin {
    /// Spawn the HUD once per session and display the updated chunk count.
    fn build(&self, app: &mut App) {
        app.session_resource::<Notice>()
            .session_resource::<Insight>()
            .add_plugins(FrameTimeDiagnosticsPlugin::default())
            .add_systems(OnEnter(ClientState::Playing), Hud::spawn)
            // Read the final drag preview after slot refresh and before this frame's layout.
            .add_systems(
                PostUpdate,
                HudOffhand::update.before(bevy::ui::UiSystems::Prepare),
            )
            .add_systems(
                Update,
                // Read the same clock and column snapshot as the sky.
                (
                    // Menu keystrokes cannot change the gameplay overlay.
                    DebugPanel::toggle.run_if(not(crate::Paused::is_paused)),
                    // Format only after F3 has made the panel visible this frame.
                    DebugText::update
                        .after(DebugPanel::toggle)
                        .run_if(DebugPanel::visible),
                    Insight::update,
                    SelectionPanel::update.after(Insight::update),
                    FarmPanel::update.after(Insight::update),
                    TraitPanel::update,
                    WearNotice::update,
                    (WarmthPanel::update, WarmthPanel::place, Frost::update),
                    Crosshair::update,
                )
                    .in_set(ClientSet::Present),
            )
            .add_systems(Update, Notice::fade.in_set(ClientSet::Mirror));
    }
}

#[derive(Component)]
pub(crate) struct Hud;

/// Only the HUD copy collapses. The inventory always keeps its empty drop target.
#[derive(Component)]
struct HudOffhand;

type OffhandChanged = (With<HudOffhand>, Changed<Displayed>);

impl HudOffhand {
    /// Keep layout clean when only stack count, wear or freshness changes.
    fn update(
        mut cells: Query<'_, '_, (&Displayed, &mut Node), OffhandChanged>,
    ) {
        for (stack, mut node) in &mut cells {
            let display = Display::shown(stack.0.is_some());
            if node.display != display {
                node.display = display;
            }
        }
    }
}

/// The four bars must hide together in the front view.
#[derive(Component)]
struct Crosshair;

/// Marker for the debug text panel toggled by F3.
#[derive(Component)]
struct DebugPanel;

#[derive(Component)]
struct DebugText;

/// Everything that the bottom label tells about besides the chosen slot.
type News<'w> = (
    Res<'w, Aim>,
    Res<'w, Insight>,
    Res<'w, Arms>,
    Res<'w, Notice>,
    Res<'w, OwnLine>,
);

/// Marker and visibility timer for the bottom block-name label.
#[derive(Component)]
pub(crate) struct SelectionPanel {
    timer: Timer,
    // A slot may change item without a digit or wheel event.
    last: Option<(u8, ItemId)>,
    // The notice and the slot behind the text, once there is one.
    shown: Option<(Option<&'static str>, Option<u8>)>,
}

#[derive(Component)]
pub(crate) struct SelectionText;

impl Crosshair {
    /// Hide only the reticle when the player faces the camera.
    fn update(
        perspective: Res<'_, Perspective>,
        mut bars: Query<'_, '_, &mut Visibility, With<Self>>,
    ) {
        if !perspective.is_changed() {
            return;
        }
        let visibility = Visibility::shown(*perspective != Perspective::Front);
        for mut bar in &mut bars {
            bar.set_if_neq(visibility);
        }
    }
}

impl DebugPanel {
    /// Skip diagnostic and climate formatting while the debug panel is hidden.
    fn visible(panel: Single<'_, '_, &Visibility, With<Self>>) -> bool {
        **panel == Visibility::Visible
    }

    /// Toggle the debug text block.
    fn toggle(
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

impl SelectionPanel {
    /// Duration in seconds that the block-name label stays visible.
    const VISIBLE_SECONDS: f32 = 2.0;
    const FONT: f32 = 20.;
    const PADDING: f32 = 16.;
    /// What stands between the parts of a label.
    const SEPARATOR: &str = " · ";

    /// Limit the width for a row of this many slots, so that long instructions break before
    /// they reach a hint in the corner.
    fn width(count: u8) -> f32 {
        Slot::span(count) + 24.
    }

    /// Break a label that is too long for a line, but only between its parts.
    ///
    /// A part that is too long on its own still breaks wherever the text allows it.
    fn fold(parts: &[String], width: f32) -> String {
        // Chinese letters fill a square. The others stay below these shares on average.
        let measure = |text: &str| {
            let widths = text.chars().map(|c| match c {
                ' ' => 0.25,
                c if c.is_ascii() => 0.58,
                _ => 1.,
            });
            widths.sum::<f32>() * Self::FONT
        };
        let mut folded = String::new();
        let mut used = 0.;
        for part in parts {
            let size = measure(part);
            let joined = used + measure(Self::SEPARATOR) + size;
            if folded.is_empty() {
                used = size;
            } else if joined > width {
                folded.push('\n');
                used = size;
            } else {
                folded.push_str(Self::SEPARATOR);
                used = joined;
            }
            folded.push_str(part);
        }
        folded
    }

    /// Lay out the label, which starts without any text.
    fn bundle(font: &UiFont, count: u8) -> impl Bundle + use<> {
        (
            Self {
                last: None,
                shown: None,
                timer: Timer::from_seconds(
                    Self::VISIBLE_SECONDS,
                    TimerMode::Once,
                ),
            },
            Node {
                padding: UiRect::axes(px(Self::PADDING), px(9)),
                max_width: px(Self::width(count)),
                ..default()
            },
            BackgroundColor(palette::HUD.with_alpha(0.8)),
            Visibility::Visible,
            children![(
                SelectionText,
                Text::default(),
                // The same label now displays Chinese pit details.
                font.at(Self::FONT),
                TextLayout::justify(Justify::Center)
            )],
        )
    }

    /// Let what the crosshair is on override the slot label without extending its timeout.
    fn update(
        time: Res<'_, Time>,
        player: Res<'_, ClientInventory>,
        (aim, insight, arms, notice, line): News<'_>,
        names: ItemNames<'_>,
        mut text: Single<'_, '_, &mut Text, With<SelectionText>>,
        panel: Single<'_, '_, (&mut Self, &mut Visibility)>,
    ) {
        let (mut panel, mut visibility) = panel.into_inner();
        let bar = &player.inventory;
        // The transient selection label still follows the active hotbar slot.
        let selected = bar
            .held(bar.main_hand())
            .map(|stack| (bar.selected, stack.item));
        if panel.last != selected {
            panel.last = selected;
            panel.timer.reset();
        } else if !panel.timer.is_finished() {
            panel.timer.tick(time.delta());
        }
        let slot = selected.filter(|_| !panel.timer.is_finished());
        let source = (notice.key(), slot.map(|(slot, _)| slot));
        // The words for a pot take a look at its whole recipe.
        if panel.shown == Some(source)
            && !aim.is_changed()
            && !insight.is_changed()
            && !arms.is_changed()
            && !line.is_changed()
            && !player.is_changed()
            && !names.locale.is_changed()
        {
            return;
        }
        panel.shown = Some(source);
        let (notice, slot) = source;
        // Nothing under the crosshair is as urgent as the reason for a lost bed.
        let locale = &names.locale;
        let words = Label::builder()
            .content(&names.content.0)
            .locale(locale)
            .player(&player)
            .insight(*insight)
            .build();
        let label = notice
            .map(|key| vec![locale.text(key).to_owned()])
            .or_else(|| words.arms(&arms))
            .or_else(|| line.words(locale, &names.content.0))
            .or_else(|| words.target(&aim))
            .or_else(|| {
                let held = bar.held(bar.main_hand())?;
                let name = locale.stack(held, &names.content.0)?;
                Some(vec![format!("[{}]  {name}", (slot? + 1) % 10)])
            });
        visibility.set_if_neq(if label.is_some() {
            Visibility::Visible
        } else {
            Visibility::Hidden
        });
        if let Some(label) = label {
            let width =
                Self::width(bar.hotbar.len() as u8) - 2. * Self::PADDING;
            text.set_if_neq(Text(Self::fold(&label, width)));
        }
    }
}

impl Hud {
    // Share the hotbar anchor with the survival tracks above it.
    pub(crate) const HOTBAR_BOTTOM: f32 = 16.;
    // Leave one full cell between the off-hand and the centered hotbar, including the use ring.
    pub(crate) const OFFHAND_LEFT: f32 = -2. * Slot::PITCH;

    /// Center the reticle independently of the sizes of both text panels.
    fn spawn(
        mut commands: Commands<'_, '_>,
        font: Res<'_, UiFont>,
        player: Res<'_, ClientInventory>,
        mut images: ResMut<'_, Assets<Image>>,
    ) {
        // Bind each frame to its negotiated inventory index, including digit zero.
        let count = player.inventory.hotbar.len() as u8;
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
                        BackgroundColor(palette::HUD.with_alpha(0.68)),
                        Visibility::Hidden,
                        children![(
                            DebugText,
                            Text::default(),
                            // Share one Chinese fallback across all overlays.
                            font.at(16.)
                        )]
                    ),
                ],
            ))
            .with_children(|root| {
                root.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        // Keep the transient lines above the oxygen track.
                        bottom: px(VitalBar::BOTTOM + VitalBar::HEIGHT + 6.),
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        row_gap: px(4),
                        ..default()
                    },
                    children![
                        WearNotice::bundle(&font),
                        SelectionPanel::bundle(&font, count),
                    ],
                ))
                .with_children(|column| {
                    FarmPanel::spawn(column, &font, &mut images);
                    TraitPanel::spawn(column, &font, &mut images);
                });
                VitalBar::spawn(root, &font, count);
                WarmthPanel::spawn(root, &font, &mut images, count);
                root.spawn(Frost::bundle(&mut images));
                root.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        bottom: px(Self::HOTBAR_BOTTOM),
                        column_gap: px(Slot::GAP),
                        ..default()
                    },
                    BackgroundColor(palette::HUD.with_alpha(0.65)),
                ))
                .with_children(|bar| {
                    // HUD slots share the inventory layout but never opt into hit testing.
                    for index in 0..count {
                        Slot::Cell(voxelith_core::SlotRef::Hotbar(index))
                            .spawn(bar);
                    }
                    // Absolute placement leaves the ten hotbar cells and survival tracks centered.
                    Slot::Cell(voxelith_core::SlotRef::Offhand)
                        .spawn(bar)
                        .insert(HudOffhand)
                        .entry::<Node>()
                        .and_modify(|mut node| {
                            node.position_type = PositionType::Absolute;
                            node.left = px(Self::OFFHAND_LEFT);
                            node.display = Display::None;
                        });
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
                        // Hide the complete reticle without affecting any other HUD elements.
                        Crosshair,
                        Visibility::Inherited,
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
        mut rooms: RoomView<'_>,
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
        label.push('\n');
        label.push_str(&rooms.line(&locale));
        if text.0 != label {
            text.0 = label;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientContent, tests::Harness};
    use bevy::{ecs::system::RunSystemOnce, ui::RelativeCursorPosition};
    use std::{path::Path, time::Duration};
    use voxelith_climate::Latitude;
    use voxelith_core::{BlockRegistry, Content, ItemStack, SlotRef};

    /// A long label breaks between its parts, and leaves each of them in one piece.
    #[test]
    fn long_labels_break_between_parts() {
        let width = SelectionPanel::width(10) - 2. * SelectionPanel::PADDING;
        for (label, folded) in [
            (
                "火塘 · 燃料 2.9 小时 · 胡萝卜谷物粥 · 炖煮 3%",
                "火塘 · 燃料 2.9 小时 · 胡萝卜谷物粥\n炖煮 3%",
            ),
            (
                "Fire Pit · Fuel 2.9 h · Carrot and Grain Porridge · Cooking 3%",
                "Fire Pit · Fuel 2.9 h\nCarrot and Grain Porridge · Cooking 3%",
            ),
            (
                "Fire Pit · Fuel 1.0 h · Cooking 60%",
                "Fire Pit · Fuel 1.0 h · Cooking 60%",
            ),
            // One long part gets lines of its own.
            (
                "Scaffold · Right click to build higher, break the lowest to \
                 reclaim all · 10",
                "Scaffold\nRight click to build higher, break the lowest to \
                 reclaim all\n10",
            ),
            ("[1]  花岗岩", "[1]  花岗岩"),
        ] {
            let parts = label.split(SelectionPanel::SEPARATOR);
            let parts: Vec<_> = parts.map(str::to_owned).collect();
            assert_eq!(SelectionPanel::fold(&parts, width), folded);
        }
    }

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

    impl SelectionPanel {
        /// Populate the first and last slots to exercise ten-slot wraparound.
        pub(super) fn selection_app() -> App {
            let content =
                Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
                    .unwrap();
            let mut player = ClientInventory::builder().mode(default()).build();
            for (slot, code) in [(0, "base:granite"), (9, "base:bricks")] {
                // Use stack defaults so non-food fixtures carry no spoilage.
                player.inventory.hotbar[slot] = Some(
                    ItemStack::builder()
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
            .add_plugins((
                bevy::state::app::StatesPlugin,
                crate::SettingsPlugin,
            ))
            // Hotbar keys belong to a world that is being played.
            .insert_state(ClientState::Playing)
            .insert_resource(crate::i18n::Lang::bundled())
            .init_resource::<Time>()
            .init_resource::<Aim>()
            .init_resource::<Arms>()
            .init_resource::<OwnLine>()
            .init_resource::<Insight>()
            .init_resource::<Notice>()
            .init_resource::<crate::interaction::UseProgress>()
            .insert_resource(player)
            .insert_resource(ClientContent(content))
            .add_message::<voxelith_protocol::HoldUse>()
            .add_message::<voxelith_protocol::InventoryRequest>()
            // System family selection needs no asset store.
            .init_resource::<crate::ui::UiFont>()
            .init_resource::<Assets<Image>>()
            .add_systems(Startup, Hud::spawn)
            .add_systems(
                Update,
                (ClientInventory::hotkeys, SelectionPanel::update).chain(),
            );
            app
        }
    }

    /// The label follows real inventory slots, including digit zero.
    #[test]
    fn hotbar_uses_server_order_and_wraps() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let world = app.world_mut();
        let mut label = world.query_filtered::<&Text, With<SelectionText>>();
        assert_eq!(label.single(world).unwrap().0, "[1]  花岗岩");
        Harness::turn_wheel(&mut app, 1.);
        app.update();
        assert_eq!(label.single(app.world()).unwrap().0, "[0]  砖块");
        // Several notches in one frame all count, across the wrap.
        Harness::turn_wheel(&mut app, -2.);
        Harness::turn_wheel(&mut app, 1.);
        app.update();
        assert_eq!(
            app.world().resource::<ClientInventory>().inventory.selected,
            0
        );
        Harness::press_key(&mut app, KeyCode::Digit0);
        app.update();
        assert_eq!(
            app.world().resource::<ClientInventory>().inventory.selected,
            9
        );
    }

    /// The four bars disappear only when the camera faces the player.
    #[test]
    fn front_view_hides_the_crosshair() {
        let Harness(mut app, _peer) = Harness::new();
        for view in [Perspective::Back, Perspective::Front, Perspective::First]
        {
            app.insert_resource(view);
            app.update();
            let world = app.world_mut();
            let mut bars =
                world.query_filtered::<&Visibility, With<Crosshair>>();
            assert_eq!(bars.iter(world).count(), 4);
            assert!(
                bars.iter(world).all(|v| (*v == Visibility::Hidden)
                    == (view == Perspective::Front))
            );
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
        Harness::press_key(&mut app, KeyCode::Digit0);
        app.update();
        assert_eq!(*panel.single(app.world()).unwrap(), Visibility::Visible);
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

    /// Check layout and decorations on the real HUD, separately from the interactive slot.
    #[test]
    fn hud_shows_the_offhand_only_when_filled() {
        let (mut session, _, _) = Harness::with_catalog();
        session.tap(KeyCode::KeyE);
        let world = session.0.world_mut();
        let mut slots = world.query_filtered::<(
            &Slot,
            Ref<'_, Node>,
            &ComputedNode,
            &UiGlobalTransform,
            Option<&Children>,
        ), Without<RelativeCursorPosition>>();
        let food = session.stack("base:bolete", 6);
        let mut tool = session.stack("base:stone-pickaxe", 1).unwrap();
        tool.durability = Some(25);
        let mut first = None;
        let mut previous = None;
        for stack in [None, food, Some(tool), Some(tool), None, None] {
            session.player().inventory.offhand = stack;
            session.0.update();
            let world = session.0.world();
            let mut slot = |cell| {
                slots
                    .iter(world)
                    .find(|(source, ..)| **source == Slot::Cell(cell))
                    .unwrap()
            };
            let (_, _, main, hotbar, _) = slot(SlotRef::Hotbar(0));
            assert_eq!(
                *first.get_or_insert(hotbar.translation),
                hotbar.translation
            );
            let (_, node, hand, at, children) = slot(SlotRef::Offhand);
            // Even a different stack must not invalidate layout while the cell stays filled.
            if let Some((filled, tick)) = previous
                && filled == stack.is_some()
            {
                assert_eq!(node.last_changed(), tick);
            }
            previous = Some((stack.is_some(), node.last_changed()));
            if stack.is_none() {
                assert_eq!(hand.size(), Vec2::ZERO);
                assert!(children.is_none());
                continue;
            }
            assert_eq!(hand.size(), main.size());
            let delta = hotbar.translation - at.translation;
            assert!(delta.x > hand.size().x + Slot::GAP && delta.y.abs() < 1.);
            let children = children.unwrap();
            assert!(
                children
                    .iter()
                    .any(|child| world.get::<ImageNode>(child).is_some())
            );
            let label =
                children.iter().find_map(|child| world.get::<Text>(child));
            let fill = children
                .iter()
                .find_map(|child| world.get::<Children>(child))
                .unwrap()[0];
            let width = world.get::<Node>(fill).unwrap().width;
            if stack == food {
                assert_eq!(label.unwrap().0, "6");
                assert_eq!(width, percent(100));
            } else {
                assert!(label.is_none());
                assert_eq!(width, percent(25));
            }
        }
    }

    /// Inspect the real HUD children so counts, images, selection and wear all reach Bevy UI.
    #[test]
    fn hotbar_shows_count_and_durability() {
        let mut session = Harness::bundled(None);
        session.0.update();
        let world = session.0.world_mut();
        let items = &world.resource::<ClientContent>().0.items;
        let stone = items.id("base:stone").unwrap();
        let pick = items.id("base:stone-pickaxe").unwrap();
        let mut player = world.resource_mut::<ClientInventory>();
        player.inventory.hotbar[0] =
            Some(ItemStack::builder().item(stone).count(17).build());
        player.inventory.hotbar[1] = Some(
            ItemStack::builder()
                .item(pick)
                .count(1)
                .durability(Some(25))
                .build(),
        );
        session.0.update();
        let world = session.0.world_mut();
        let mut bar = world.query_filtered::<(&Slot, &Node, &BorderColor, Option<&Children>), Without<RelativeCursorPosition>>();
        let mut count = 0;
        for (source, node, border, children) in bar.iter(world) {
            let Slot::Cell(SlotRef::Hotbar(i)) = *source else {
                continue;
            };
            count += 1;
            assert_eq!((node.width, node.height), (px(40), px(40)));
            assert_eq!(*border == BorderColor::all(palette::GOLD), i == 0);
            if i >= 2 {
                assert!(children.is_none());
                continue;
            }
            let children = children.unwrap();
            assert!(
                children
                    .iter()
                    .any(|child| world.get::<ImageNode>(child).is_some())
            );
            let label =
                children.iter().find_map(|child| world.get::<Text>(child));
            if i == 0 {
                assert_eq!(label.unwrap().0, "17");
            } else {
                assert!(label.is_none());
                let fill = children
                    .iter()
                    .find_map(|child| world.get::<Children>(child))
                    .unwrap()
                    .iter()
                    .next()
                    .unwrap();
                assert_eq!(world.get::<Node>(fill).unwrap().width, percent(25));
            }
        }
        assert_eq!(count, 10);
    }
}
