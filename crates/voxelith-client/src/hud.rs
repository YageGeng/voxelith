use bevy::{
    diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin},
    ecs::system::SystemParam,
    prelude::*,
};
use voxelith_climate::{CalendarConfig, GameTime, Season};
use voxelith_core::{BlockId, ItemId, KilnStep, Work};
use voxelith_protocol::FirePit;

use crate::{
    ClientInventory, ClientSet, ClientState,
    blanks::LiveBlank,
    chunks::{ClientChunks, WorldBounds},
    climate::{ClimateView, WeatherSample},
    i18n::{ItemNames, Locale},
    input::{Action, Input},
    interaction::Aim,
    player::Motion,
    ui::{Displayed, Slot, VitalBar, palette},
    view::Perspective,
};

pub struct HudPlugin;

impl Plugin for HudPlugin {
    /// Spawn the HUD once per session and display the updated chunk count.
    fn build(&self, app: &mut App) {
        app.add_plugins(FrameTimeDiagnosticsPlugin::default())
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
                    SelectionPanel::update,
                    Crosshair::update,
                )
                    .in_set(ClientSet::Present),
            );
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
            let display = if stack.0.is_some() {
                Display::Flex
            } else {
                Display::None
            };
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

/// Marker and visibility timer for the bottom block-name label.
#[derive(Component)]
struct SelectionPanel {
    timer: Timer,
    // A slot may change item without a digit or wheel event.
    last: Option<(u8, ItemId)>,
}

impl Aim {
    /// Describe what needs some work for as long as the crosshair stays on it.
    fn label(
        &self,
        names: &ItemNames<'_>,
        player: &ClientInventory,
    ) -> Option<String> {
        let parts = match *self {
            Self::Pit { replica, .. } => Self::pit(replica, names)?,
            Self::Kiln {
                block,
                step,
                replica,
                ..
            } => Self::kiln(block, step, replica, names)?,
            Self::Blank { live, .. } => Self::blank(live, names, player)?,
            _ => return None,
        };
        Some(parts.join(" · "))
    }

    /// Show the fuel and the food on the rack. Finished food replaces both.
    fn pit(
        replica: Option<FirePit>,
        ItemNames { content, locale }: &ItemNames<'_>,
    ) -> Option<Vec<String>> {
        let mut parts = vec![locale.text("block.base.fire-pit").to_owned()];
        // The title stays bare until the replica arrives.
        let Some(FirePit {
            fuel_minutes, rack, ..
        }) = replica
        else {
            return Some(parts);
        };
        if let Some((stack, _)) = rack
            && content.0.items.def(stack.item)?.cooks_into.is_none()
        {
            parts.push(locale.text("pit.cooked").to_owned());
            return Some(parts);
        }
        if fuel_minutes > 0 {
            parts.push(locale.format("pit.fuel", &Self::hours(fuel_minutes)));
        }
        if let Some((_, percent)) = rack {
            let percent = [("percent", percent.to_string())];
            parts.push(locale.format("pit.cooking", &percent));
        }
        Some(parts)
    }

    /// Round game minutes up to a tenth of an hour, so a live fire never shows zero.
    fn hours(minutes: u16) -> [(&'static str, String); 1] {
        let hours = (f32::from(minutes) / 6.).ceil() / 10.;
        [("hours", format!("{hours:.1}"))]
    }

    /// Tell what a raw piece or a kiln needs next, or how long it still burns.
    fn kiln(
        block: BlockId,
        step: KilnStep,
        replica: Option<FirePit>,
        ItemNames { content, locale }: &ItemNames<'_>,
    ) -> Option<Vec<String>> {
        let blocks = &content.0.blocks;
        let mut parts = vec![locale.block(blocks.def(block)?).to_owned()];
        match step {
            KilnStep::Pit => parts.push(locale.text("kiln.pit").to_owned()),
            KilnStep::Cover(stage) => {
                // Only the pack knows the words to count its material with.
                let code = &blocks.def(stage.block)?.code;
                let key = format!("kiln.{}", code.replacen(':', ".", 1));
                let count = [("count", stage.count.to_string())];
                parts.push(locale.format(&key, &count));
            },
            KilnStep::Fire => parts.push(locale.text("kiln.light").to_owned()),
            KilnStep::Wait => {
                // The title stays bare until the replica arrives.
                parts.extend(replica.map(|fire| {
                    let hours = Self::hours(fire.fuel_minutes);
                    locale.format("kiln.left", &hours)
                }));
            },
        }
        Some(parts)
    }

    /// Count the voxels that are left to do, and ask for what the main hand has to hold.
    fn blank(
        LiveBlank { block, work, .. }: LiveBlank,
        ItemNames { content, locale }: &ItemNames<'_>,
        player: &ClientInventory,
    ) -> Option<Vec<String>> {
        let Some(blank) = work else {
            let name = locale.block(content.0.blocks.def(block)?);
            let choose = locale.text("knapping.choose");
            return Some(vec![name.to_owned(), choose.to_owned()]);
        };
        let pattern = content.0.patterns.get(block, blank.output)?;
        let output = content.0.items.def(blank.output)?;
        let mut parts = vec![locale.item(output).to_owned()];
        let (left, hand) = match pattern.work {
            Work::Knapping => ("knapping.left", "knapping.hammer"),
            Work::Clay => {
                let layer = (u16::from(blank.layer) + 1).to_string();
                let layers = pattern.layers.len().to_string();
                let progress = [("layer", layer), ("layers", layers)];
                parts.push(locale.format("clay.layer", &progress));
                ("clay.left", "clay.hand")
            },
        };
        let count = pattern.todo(&blank).count().to_string();
        parts.push(locale.format(left, &[("count", count)]));
        if !player.inventory.can_work(&content.0, pattern.work) {
            parts.push(locale.text(hand).to_owned());
        }
        Some(parts)
    }
}

#[derive(Component)]
struct SelectionText;

impl Crosshair {
    /// Hide only the reticle when the player faces the camera.
    fn update(
        perspective: Res<'_, Perspective>,
        mut bars: Query<'_, '_, &mut Visibility, With<Self>>,
    ) {
        if !perspective.is_changed() {
            return;
        }
        let visibility = if *perspective == Perspective::Front {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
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

    /// Let what the crosshair is on override the slot label without extending its timeout.
    fn update(
        time: Res<'_, Time>,
        player: Res<'_, ClientInventory>,
        aim: Res<'_, Aim>,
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
        let label = aim.label(&names, &player).or_else(|| {
            let (slot, item) =
                selected.filter(|_| !panel.timer.is_finished())?;
            let def = names.content.0.items.def(item)?;
            let name = names.locale.item(def);
            Some(format!("[{}]  {name}", (slot + 1) % 10))
        });
        visibility.set_if_neq(if label.is_some() {
            Visibility::Visible
        } else {
            Visibility::Hidden
        });
        if let Some(label) = label {
            text.set_if_neq(Text(label));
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
                        BackgroundColor(palette::HUD.with_alpha(0.68)),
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
                        BackgroundColor(palette::HUD.with_alpha(0.8)),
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
    use crate::{ClientContent, tests::Harness};
    use bevy::{ecs::system::RunSystemOnce, ui::RelativeCursorPosition};
    use std::{path::Path, time::Duration};
    use voxelith_climate::Latitude;
    use voxelith_core::{BlockRegistry, Content, ItemStack, SlotRef};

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
        fn selection_app() -> App {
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
            .init_resource::<crate::interaction::UseProgress>()
            .insert_resource(player)
            .insert_resource(ClientContent(content))
            .add_message::<voxelith_protocol::HoldUse>()
            .add_message::<voxelith_protocol::InventoryRequest>()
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
        use voxelith_core::BlockPos;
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
            (1, None, "火塘 · 燃料 0.1 小时"),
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

    /// A blank asks for a shape, then counts down and names a missing hammerstone.
    #[test]
    fn blank_label_text() {
        use voxelith_core::BlockPos;
        let mut app = SelectionPanel::selection_app();
        app.update();
        let content = app.world().resource::<ClientContent>().0.clone();
        let [chosen, struck] =
            [false, true].map(|struck| LiveBlank::axe(&content, struck));
        let LiveBlank { block, work, .. } = chosen;
        let new = LiveBlank::from(block);
        let blank = work.unwrap();
        let pattern = content.patterns.get(block, blank.output);
        let whole = pattern.unwrap().todo(&blank).count();
        let stone = content.items.id("base:stone").unwrap();
        let mut label = app
            .world_mut()
            .query_filtered::<&Text, With<SelectionText>>();
        for (live, hammer, expected) in [
            (new, false, "石坯 · 右键选择形状".to_owned()),
            (new, true, "石坯 · 右键选择形状".to_owned()),
            (chosen, true, format!("石斧头 · 还剩 {whole} 格")),
            (struck, true, format!("石斧头 · 还剩 {} 格", whole - 1)),
            (
                struck,
                false,
                format!("石斧头 · 还剩 {} 格 · 主手拿石头来敲", whole - 1),
            ),
        ] {
            let world = app.world_mut();
            let mut player = world.resource_mut::<ClientInventory>();
            player.inventory.hotbar[0] = hammer
                .then(|| ItemStack::fresh(stone, 1, &content))
                .flatten();
            // A hammerstone in the other hand does not help.
            player.inventory.offhand = ItemStack::fresh(stone, 1, &content);
            world.insert_resource(Aim::Blank {
                pos: BlockPos(IVec3::ZERO),
                live,
            });
            app.update();
            assert_eq!(label.single(app.world()).unwrap().0, expected);
        }
        let world = app.world_mut();
        world.resource_mut::<crate::Settings>().language = "en_us".into();
        app.update();
        let text = &label.single(app.world()).unwrap().0;
        assert!(text.starts_with("Stone Axe Head · "), "{text}");
        assert!(text.contains(&format!("{} left", whole - 1)), "{text}");
    }

    /// Clay names the layer in work and what it misses, in either language.
    #[test]
    fn clay_label_text() {
        use voxelith_core::BlockPos;
        let mut app = SelectionPanel::selection_app();
        app.update();
        let content = app.world().resource::<ClientContent>().0.clone();
        let pot = |layers, dabs| LiveBlank::pot(&content, layers, dabs);
        let block = pot(0, &[]).block;
        let mut label = app
            .world_mut()
            .query_filtered::<&Text, With<SelectionText>>();
        for (live, hand, zh, en) in [
            (
                LiveBlank::from(block),
                "base:clay",
                "黏土坯 · 右键选择形状",
                "Clay Lump · Right click to choose a shape",
            ),
            (
                pot(0, &[]),
                "base:clay",
                "生花盆 · 第 1 层，共 7 层 · 还差 32 格",
                "Raw Flowerpot · Layer 1 of 7 · 32 to add",
            ),
            (
                pot(0, &[(7, 7)]),
                "base:clay",
                "生花盆 · 第 1 层，共 7 层 · 还差 23 格",
                "Raw Flowerpot · Layer 1 of 7 · 23 to add",
            ),
            (
                pot(6, &[]),
                "base:stone",
                "生花盆 · 第 7 层，共 7 层 · 还差 36 格 · 主手拿黏土来捏",
                "Raw Flowerpot · Layer 7 of 7 · 36 to add · Mold with clay in the main hand",
            ),
        ] {
            for (language, expected) in [("zh_cn", zh), ("en_us", en)] {
                let world = app.world_mut();
                let item = content.items.id(hand).unwrap();
                let mut player = world.resource_mut::<ClientInventory>();
                player.inventory.hotbar[0] =
                    ItemStack::fresh(item, 1, &content);
                world.resource_mut::<crate::Settings>().language =
                    language.into();
                world.insert_resource(Aim::Blank {
                    pos: BlockPos(IVec3::ZERO),
                    live,
                });
                app.update();
                assert_eq!(label.single(app.world()).unwrap().0, expected);
            }
        }
    }

    /// Every step of firing asks for the next one, in either language.
    #[test]
    fn kiln_label_text() {
        use voxelith_core::BlockPos;
        let mut app = SelectionPanel::selection_app();
        app.update();
        let content = app.world().resource::<ClientContent>().0.clone();
        let stages = content.kiln.clone().unwrap().stages;
        let cover = |index: usize| KilnStep::Cover(stages[index]);
        let pos = BlockPos(IVec3::ZERO);
        let mut label = app
            .world_mut()
            .query_filtered::<&Text, With<SelectionText>>();
        for (code, step, minutes, zh, en) in [
            (
                "storage-vessel-raw",
                KilnStep::Pit,
                None,
                "生储物罐 · 放进一格深的坑里烧",
                "Raw Storage Vessel · Fire it in a pit one block deep",
            ),
            (
                "flowerpot-raw",
                cover(0),
                None,
                "生花盆 · 盖上 8 份干草",
                "Raw Flowerpot · Cover with 8 dry grass",
            ),
            (
                "kiln-grass",
                cover(1),
                None,
                "坑窑 · 盖上 8 根树枝",
                "Pit Kiln · Cover with 8 sticks",
            ),
            (
                "kiln-sticks",
                cover(2),
                None,
                "坑窑 · 盖上 4 根原木",
                "Pit Kiln · Cover with 4 logs",
            ),
            // Rain leaves a kiln that has burned for a while in this state again.
            (
                "kiln-logs",
                KilnStep::Fire,
                Some(312),
                "坑窑 · 用火把或弓钻点火",
                "Pit Kiln · Light it with a torch or a bow drill",
            ),
            ("kiln-lit", KilnStep::Wait, None, "坑窑", "Pit Kiln"),
            (
                "kiln-lit",
                KilnStep::Wait,
                Some(312),
                "坑窑 · 还要烧 5.2 小时",
                "Pit Kiln · 5.2 h left to burn",
            ),
            (
                "kiln-lit",
                KilnStep::Wait,
                Some(1),
                "坑窑 · 还要烧 0.1 小时",
                "Pit Kiln · 0.1 h left to burn",
            ),
        ] {
            for (language, expected) in [("zh_cn", zh), ("en_us", en)] {
                let world = app.world_mut();
                world.resource_mut::<crate::Settings>().language =
                    language.into();
                let code = format!("base:{code}");
                world.insert_resource(Aim::Kiln {
                    pos,
                    block: content.blocks.id(&code).unwrap(),
                    step,
                    replica: minutes.map(|fuel_minutes| FirePit {
                        pos,
                        fuel_minutes,
                        rack: None,
                    }),
                });
                app.update();
                assert_eq!(label.single(app.world()).unwrap().0, expected);
            }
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
