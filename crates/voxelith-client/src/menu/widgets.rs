//! Shared presentation for Bevy's headless menu widgets.
use super::{MenuAction, MenuScreen, Settings, UiFont};
use crate::ui::Slot;
use bevy::ecs::system::SystemParam;
use bevy::{
    input_focus::{
        AutoFocus, InputFocus,
        tab_navigation::{TabGroup, TabIndex},
    },
    picking::hover::Hovered,
    prelude::*,
    text::{EditableText, TextCursorStyle},
    ui::{Checked, InteractionDisabled, Pressed},
    ui_widgets::{
        Button, Checkbox, ScrollArea, Slider, SliderPrecision, SliderRange,
        SliderThumb, SliderValue, TextInput, TrackClick, ValueChange,
    },
};
use typed_builder::TypedBuilder;
use voxelith_climate::CalendarConfig;
use voxelith_core::GameMode;
use voxelith_server::{DeathPenalty, WorldCreation};

/// Read initial values and typography once per page, independently of widget layout.
#[derive(SystemParam)]
pub(super) struct Controls<'w> {
    pub(super) font: Res<'w, UiFont>,
    settings: Res<'w, Settings>,
}

#[derive(Component, Default, Clone, Copy, PartialEq)]
#[require(Hovered, BackgroundColor, BorderColor)]
pub(super) enum Style {
    #[default]
    Normal,
    Selected,
    Disabled,
}

#[derive(Component, Clone, Copy, PartialEq)]
pub(super) enum Field {
    Name,
    Seed,
}
#[derive(Component, Clone, Copy, PartialEq)]
pub(super) enum Toggle {
    Creative,
    Keep,
    Fullscreen,
    Vsync,
    Invert,
}
#[derive(Component, Clone, Copy, PartialEq)]
pub(super) enum SliderKind {
    Day,
    Month,
    View,
    Fov,
    Brightness,
    Scale,
    Sensitivity,
}

/// Keep direct references to the two outputs of a slider, independent of layout nesting.
#[derive(Component)]
pub(super) struct Readout {
    thumb: Entity,
    label: Entity,
}

type Repaint = Or<(Changed<Style>, Changed<Hovered>)>;

impl Style {
    /// Give text buttons and multi-line world rows the same hit target and disabled state.
    pub(super) fn button(
        parent: &mut ChildSpawnerCommands<'_>,
        action: MenuAction,
        enabled: bool,
        node: Node,
        content: impl FnOnce(&mut ChildSpawnerCommands<'_>),
    ) {
        let mut button = parent.spawn((
            Button,
            action,
            node,
            if enabled {
                Self::Normal
            } else {
                Self::Disabled
            },
        ));
        if !enabled {
            button.insert(InteractionDisabled);
        }
        button.with_children(content);
    }

    /// Repaint only controls whose interaction state changed.
    pub(super) fn paint(
        mut controls: Query<
            '_,
            '_,
            (&Self, &Hovered, &mut BackgroundColor, &mut BorderColor),
            Repaint,
        >,
    ) {
        for (style, hover, mut fill, mut edge) in &mut controls {
            let (background, border) = match style {
                Self::Disabled => (Slot::PANEL, Slot::EDGE),
                Self::Selected => (Slot::SELECTED, Slot::GOLD),
                Self::Normal if hover.0 => (Slot::HOVER, Slot::GOLD),
                Self::Normal => (Slot::DARK, Slot::GOLD),
            };
            fill.set_if_neq(BackgroundColor(background));
            edge.set_if_neq(BorderColor::all(border));
        }
    }
}

impl MenuScreen {
    // Preserve the original panel footprints across pages with similar content.
    pub(super) const TITLE_WIDTH: f32 = 400.;
    pub(super) const PAUSE_WIDTH: f32 = 390.;
    pub(super) const DIALOG_WIDTH: f32 = 520.;
    pub(super) const CREATE_WIDTH: f32 = 590.;
    pub(super) const SETTINGS_WIDTH: f32 = 600.;
    pub(super) const LIST_WIDTH: f32 = 720.;
    pub(super) const FAILURE_WIDTH: f32 = 640.;
    pub(super) const SAVING_WIDTH: f32 = 360.;

    /// Use the world camera for overlays and a scoped UI camera for stand-alone pages.
    pub(super) fn page(
        self,
        commands: &mut Commands<'_, '_>,
        overlay: bool,
        width: f32,
        content: impl FnOnce(&mut ChildSpawnerCommands<'_>),
    ) {
        if !overlay {
            // A failed session can still own its old 3D camera until dismissal.
            commands.spawn((
                Camera2d,
                Camera {
                    order: 1,
                    ..default()
                },
                DespawnOnExit(self),
            ));
        }
        let mut root = commands.spawn((
            DespawnOnExit(self),
            GlobalZIndex(10),
            TabGroup::default(),
            Node {
                width: percent(100),
                height: percent(100),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(if overlay { Slot::OVERLAY } else { Slot::DARK }),
        ));
        if !overlay {
            root.insert(BackgroundGradient(vec![
                LinearGradient::new(
                    0.35,
                    vec![
                        Slot::GRADIENT_START.into(),
                        Slot::GRADIENT_END.into(),
                    ],
                )
                .into(),
            ]));
        }
        root.with_children(|root| {
            // Scrolling keeps every action reachable at 2x UI scale on small windows.
            root.spawn((
                ScrollArea,
                Node {
                    width: px(width),
                    max_width: percent(94),
                    max_height: percent(92),
                    overflow: Overflow::scroll_y(),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(px(20)),
                    border: UiRect::all(px(2)),
                    row_gap: px(10),
                    ..default()
                },
                BorderColor::all(Slot::GOLD),
                BackgroundColor(Slot::PANEL),
            ))
            .with_children(content);
        });
    }
}

impl UiFont {
    /// Give page titles the same accent as inventory selection.
    pub(super) fn heading(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        label: &str,
    ) {
        parent.spawn((
            Text::new(label),
            self.at(Self::HEADING),
            TextColor(Slot::GOLD),
            Node {
                align_self: AlignSelf::Center,
                flex_shrink: 0.,
                ..default()
            },
        ));
    }

    /// Keep all preference group headers visually distinct from control labels.
    pub(super) fn section(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        label: &str,
    ) {
        parent.spawn((Text::new(label), self.at(18.), TextColor(Slot::GOLD)));
    }

    /// Render single-line actions with page-supplied availability.
    pub(super) fn button(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        label: &str,
        action: MenuAction,
        enabled: bool,
    ) {
        Style::button(
            parent,
            action,
            enabled,
            Node {
                height: px(44),
                flex_grow: 1.,
                flex_shrink: 0.,
                min_width: px(76),
                padding: UiRect::horizontal(px(10)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border: UiRect::all(px(1)),
                ..default()
            },
            |button| {
                button.spawn((
                    Text::new(label),
                    self.at(Self::ACTION),
                    Pickable::IGNORE,
                ));
            },
        );
    }

    /// Wrap footer buttons into a second line before squeezing their labels.
    pub(super) fn actions(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        actions: &[(&str, MenuAction, bool)],
    ) {
        parent
            .spawn(Node {
                flex_wrap: FlexWrap::Wrap,
                flex_shrink: 0.,
                column_gap: px(8),
                row_gap: px(8),
                margin: UiRect::top(px(6)),
                ..default()
            })
            .with_children(|row| {
                for &(label, action, enabled) in actions {
                    self.button(row, label, action, enabled);
                }
            });
    }

    /// Reserve a common label column so sliders, toggles and fields line up.
    fn row(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        label: &str,
        content: impl FnOnce(&mut ChildSpawnerCommands<'_>),
    ) {
        parent
            .spawn(Node {
                align_items: AlignItems::Center,
                column_gap: px(8),
                flex_shrink: 0.,
                ..default()
            })
            .with_children(|row| {
                row.spawn((
                    Text::new(label),
                    self.at(Self::BODY),
                    Node {
                        width: px(145),
                        max_width: percent(42),
                        ..default()
                    },
                ));
                content(row);
            });
    }

    /// Use Bevy's text widget for native composition, caret positioning and Tab focus.
    pub(super) fn field(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        label: &str,
        field: Field,
        value: &str,
    ) {
        self.row(parent, label, |row| {
            let mut editor = row.spawn((
                field,
                TextInput,
                EditableText::new(value),
                TextCursorStyle {
                    color: Slot::GOLD,
                    ..default()
                },
                self.at(18.),
                TextLayout::no_wrap(),
                TabIndex(i32::from(field == Field::Seed)),
                Node {
                    height: px(40),
                    flex_grow: 1.,
                    min_width: px(0),
                    overflow: Overflow::clip_x(),
                    padding: UiRect::all(px(6)),
                    border: UiRect::all(px(1)),
                    ..default()
                },
                BorderColor::all(Slot::EDGE),
                BackgroundColor(Slot::DARK),
            ));
            if field == Field::Name {
                editor.insert(AutoFocus);
            }
        });
    }
}

impl Controls<'_> {
    /// Represent binary choices with a checkbox and an explicit current-value label.
    pub(super) fn toggle(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        kind: Toggle,
    ) {
        let on = kind.get(&self.settings);
        let (label, value) = kind.spec(on);
        self.font.row(parent, label, |row| {
            let mut toggle = row.spawn((
                Checkbox,
                kind,
                Style::Normal,
                Node {
                    height: px(34),
                    flex_grow: 1.,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    border: UiRect::all(px(1)),
                    ..default()
                },
                children![(
                    Text::new(value),
                    self.font.at(UiFont::BODY),
                    Pickable::IGNORE
                )],
            ));
            if on {
                toggle.insert(Checked);
            }
        });
    }

    /// Use integer ticks, including quarter units for interface scaling.
    pub(super) fn slider(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        kind: SliderKind,
    ) {
        let spec = kind.spec();
        let range = spec.range;
        let value = kind.get(&self.settings) * spec.ticks_per_unit;
        self.font.row(parent, spec.label, |row| {
            let mut track = row.spawn((
                kind,
                Slider {
                    track_click: TrackClick::Snap,
                    ..default()
                },
                SliderPrecision(0),
                range,
                SliderValue(value),
                Style::Normal,
                Node {
                    flex_grow: 1.,
                    height: px(26),
                    border: UiRect::all(px(1)),
                    ..default()
                },
            ));
            // Shorten the positioning track by the thumb width, as required by Slider.
            let mut thumb = Entity::PLACEHOLDER;
            track.with_children(|track| {
                track
                    .spawn((
                        Pickable::IGNORE,
                        Node {
                            position_type: PositionType::Absolute,
                            left: px(0),
                            right: px(14),
                            top: px(0),
                            bottom: px(0),
                            ..default()
                        },
                    ))
                    .with_children(|rail| {
                        thumb = rail
                            .spawn((
                                SliderThumb,
                                Node {
                                    width: px(14),
                                    height: percent(100),
                                    left: percent(
                                        range.thumb_position(value) * 100.,
                                    ),
                                    ..default()
                                },
                                BackgroundColor(Slot::GOLD),
                            ))
                            .id();
                    });
            });
            let slider = track.id();
            let label = row
                .spawn((
                    Text::new(spec.format(value)),
                    self.font.at(16.),
                    TextLayout::justify(Justify::Right),
                    Node {
                        width: px(76),
                        ..default()
                    },
                ))
                .id();
            row.commands()
                .entity(slider)
                .insert(Readout { thumb, label });
        });
    }
}

impl Toggle {
    /// Pair each caption with its current value without relying on a checkmark glyph.
    fn spec(self, on: bool) -> (&'static str, &'static str) {
        let switch = if on { "开" } else { "关" };
        match self {
            Self::Creative => ("模式", if on { "创造" } else { "生存" }),
            Self::Keep => ("死亡惩罚", if on { "保留" } else { "掉落" }),
            Self::Fullscreen => ("全屏", switch),
            Self::Vsync => ("垂直同步", switch),
            Self::Invert => ("反转 Y 轴", switch),
        }
    }

    /// Use server defaults for new worlds and current preferences everywhere else.
    fn get(self, settings: &Settings) -> bool {
        match self {
            Self::Creative => GameMode::default() == GameMode::Creative,
            Self::Keep => DeathPenalty::default() == DeathPenalty::Keep,
            Self::Fullscreen => settings.fullscreen,
            Self::Vsync => settings.vsync,
            Self::Invert => settings.invert_y,
        }
    }

    /// Creation choices live only in the form until the player submits it.
    fn set(self, settings: &mut ResMut<'_, Settings>, on: bool) {
        match self {
            Self::Fullscreen => settings.fullscreen = on,
            Self::Vsync => settings.vsync = on,
            Self::Invert => settings.invert_y = on,
            Self::Creative | Self::Keep => {},
        }
    }

    /// Keep the visual label and the headless checkbox in sync.
    fn display(
        self,
        commands: &mut Commands<'_, '_>,
        entity: Entity,
        children: &Children,
        on: bool,
    ) {
        if on {
            commands.entity(entity).insert(Checked);
        } else {
            commands.entity(entity).remove::<Checked>();
        }
        if let Some(&label) = children.first() {
            commands.entity(label).insert(Text::new(self.spec(on).1));
        }
    }

    /// Apply live preferences immediately while leaving creation options in the form.
    pub(super) fn change(
        event: On<'_, '_, ValueChange<bool>>,
        mut commands: Commands<'_, '_>,
        toggles: Query<'_, '_, (&Self, &Children)>,
        focus: Option<ResMut<'_, InputFocus>>,
        mut settings: ResMut<'_, Settings>,
    ) {
        let Ok((&kind, children)) = toggles.get(event.source) else {
            return;
        };
        // A clicked checkbox would otherwise consume Enter before the form submits.
        if let Some(mut focus) = focus
            && focus.get() == Some(event.source)
        {
            focus.clear();
        }
        kind.display(&mut commands, event.source, children, event.value);
        kind.set(&mut settings, event.value);
    }

    /// F11 may change fullscreen while the page is visible.
    pub(super) fn sync_fullscreen(
        mut commands: Commands<'_, '_>,
        settings: Res<'_, Settings>,
        toggles: Query<'_, '_, (Entity, &Self, &Children, Has<Checked>)>,
    ) {
        for (entity, kind, children, on) in &toggles {
            if *kind == Self::Fullscreen && on != settings.fullscreen {
                kind.display(
                    &mut commands,
                    entity,
                    children,
                    settings.fullscreen,
                );
            }
        }
    }
}

/// Define the presentation and commit policy in integer widget ticks.
#[derive(TypedBuilder)]
struct SliderSpec {
    label: &'static str,
    range: SliderRange,
    unit: &'static str,
    #[builder(default = 1.)]
    ticks_per_unit: f32,
    #[builder(default)]
    on_release: bool,
}

impl SliderSpec {
    const PERCENT: f32 = 100.;

    /// Derive both endpoints and display percentages from the same step.
    fn percentage(
        label: &'static str,
        min: f32,
        max: f32,
        ticks: f32,
        on_release: bool,
    ) -> Self {
        Self::builder()
            .label(label)
            .range(SliderRange::new(min * ticks, max * ticks))
            .unit("%")
            .ticks_per_unit(ticks)
            .on_release(on_release)
            .build()
    }

    /// Convert the preview into player-facing units without changing stored settings.
    fn format(&self, ticks: f32) -> String {
        let value = if self.unit == "%" {
            ticks / self.ticks_per_unit * Self::PERCENT
        } else {
            ticks
        };
        format!("{value:.0}{}", self.unit)
    }
}

impl SliderKind {
    /// Keep widget bounds aligned with validation and defer changes that disrupt dragging.
    fn spec(self) -> SliderSpec {
        match self {
            Self::Day => SliderSpec::builder()
                .label("一天时长")
                .range(SliderRange::new(
                    *WorldCreation::MINUTES_PER_DAY.start() as f32,
                    *WorldCreation::MINUTES_PER_DAY.end() as f32,
                ))
                .unit(" 分钟")
                .build(),
            Self::Month => SliderSpec::builder()
                .label("每月天数")
                .range(SliderRange::new(
                    *WorldCreation::DAYS_PER_MONTH.start() as f32,
                    *WorldCreation::DAYS_PER_MONTH.end() as f32,
                ))
                .unit(" 天")
                .build(),
            Self::View => SliderSpec::builder()
                .label("视距")
                .range(SliderRange::new(
                    Settings::MIN_VIEW_DISTANCE as f32,
                    Settings::MAX_VIEW_DISTANCE as f32,
                ))
                .unit(" 列")
                .on_release(true)
                .build(),
            Self::Fov => SliderSpec::builder()
                .label("视野角")
                .range(SliderRange::new(Settings::MIN_FOV, Settings::MAX_FOV))
                .unit("°")
                .build(),
            Self::Brightness => SliderSpec::percentage(
                "亮度",
                Settings::MIN_BRIGHTNESS,
                Settings::MAX_BRIGHTNESS,
                SliderSpec::PERCENT,
                false,
            ),
            Self::Scale => SliderSpec::percentage(
                "界面缩放",
                Settings::MIN_UI_SCALE,
                Settings::MAX_UI_SCALE,
                Settings::UI_SCALE_STEP.recip(),
                true,
            ),
            Self::Sensitivity => SliderSpec::percentage(
                "鼠标灵敏度",
                Settings::MIN_SENSITIVITY,
                Settings::MAX_SENSITIVITY,
                SliderSpec::PERCENT,
                false,
            ),
        }
    }

    /// Read the native unit before converting to widget ticks.
    fn get(self, settings: &Settings) -> f32 {
        match self {
            Self::Day => CalendarConfig::default().minutes_per_day as f32,
            Self::Month => CalendarConfig::default().days_per_month as f32,
            Self::View => settings.view_distance as f32,
            Self::Fov => settings.fov,
            Self::Brightness => settings.brightness,
            Self::Scale => settings.ui_scale,
            Self::Sensitivity => settings.sensitivity,
        }
    }

    /// Avoid notifying subscribers twice when a final drag also removes Pressed.
    #[expect(
        clippy::cast_sign_loss,
        reason = "View distance is clamped to positive column counts"
    )]
    fn set(self, settings: &mut ResMut<'_, Settings>, value: f32) {
        if self.get(settings).to_bits() == value.to_bits() {
            return;
        }
        match self {
            Self::View => settings.view_distance = value as u32,
            Self::Fov => settings.fov = value,
            Self::Brightness => settings.brightness = value,
            Self::Scale => settings.ui_scale = value,
            Self::Sensitivity => settings.sensitivity = value,
            Self::Day | Self::Month => {},
        }
    }

    /// Always move the preview, but keep layout and chunk subscriptions stable during drag.
    pub(super) fn change(
        event: On<'_, '_, ValueChange<f32>>,
        mut commands: Commands<'_, '_>,
        sliders: Query<'_, '_, (&Self, &SliderRange, &SliderValue, &Readout)>,
        mut nodes: Query<'_, '_, &mut Node>,
        mut settings: ResMut<'_, Settings>,
    ) {
        let Ok((&kind, range, old, readout)) = sliders.get(event.source) else {
            return;
        };
        let spec = kind.spec();
        let value = range.clamp(event.value.round());
        if old.0.to_bits() != value.to_bits() {
            commands.entity(event.source).insert(SliderValue(value));
            commands
                .entity(readout.label)
                .insert(Text::new(spec.format(value)));
            if let Ok(mut thumb) = nodes.get_mut(readout.thumb) {
                thumb.left = percent(range.thumb_position(value) * 100.);
            }
        } else if !event.is_final {
            return;
        }
        if event.is_final || !spec.on_release {
            kind.set(&mut settings, value / spec.ticks_per_unit);
        }
    }

    /// Track clicks without a drag emit no final ValueChange in Bevy 0.20.
    pub(super) fn release(
        mut released: RemovedComponents<'_, '_, Pressed>,
        sliders: Query<'_, '_, (&Self, &SliderValue)>,
        mut settings: ResMut<'_, Settings>,
    ) {
        for entity in released.read() {
            if let Ok((kind, value)) = sliders.get(entity) {
                let spec = kind.spec();
                if spec.on_release {
                    kind.set(&mut settings, value.0 / spec.ticks_per_unit);
                }
            }
        }
    }
}
