//! Shared presentation for Bevy's headless menu widgets.
use super::{MenuAction, MenuScreen, Settings, Style, UiFont};
use crate::{
    i18n::{Lang, LocalizedText},
    ui::palette,
};
use bevy::ecs::system::SystemParam;
use bevy::{
    input_focus::{
        AutoFocus, InputFocus,
        tab_navigation::{TabGroup, TabIndex},
    },
    prelude::*,
    ui::{Checked, Pressed},
    ui_widgets::{
        Activate, Button, Checkbox, ScrollArea, Slider, SliderPrecision,
        SliderRange, SliderThumb, SliderValue, TrackClick, ValueChange,
    },
};
use typed_builder::TypedBuilder;
use voxelith_climate::{CalendarConfig, StartSeason};
use voxelith_core::{Abundance, GameMode, MapRule, Translations};
use voxelith_server::{DeathPenalty, WorldRules};

/// Read initial values and typography once per page, independently of widget layout.
#[derive(SystemParam)]
pub(super) struct Controls<'w> {
    pub(super) font: Res<'w, UiFont>,
    settings: Res<'w, Settings>,
}

#[derive(Component, Clone, Copy, PartialEq)]
pub(super) enum Field {
    Name,
    Seed,
}
/// Cycle the interface language, which the open page then follows.
#[derive(Component, PartialEq)]
pub(super) struct LanguagePick;

/// One answer to a question about a new world. The chosen one of each kind looks selected.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub(super) enum Pick {
    Season(StartSeason),
    Map(MapRule),
    Panning(Abundance),
    Ore(Abundance),
}

/// Tells what the chosen season has to offer.
#[derive(Component)]
pub(super) struct SeasonNote;

#[derive(Component, Clone, Copy, PartialEq)]
pub(super) enum Toggle {
    Creative,
    Keep,
    Pvp,
    Nodes,
    Wear,
    Fullscreen,
    Vsync,
    Invert,
    Hints,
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
    Volume,
}

/// Keep direct references to the two outputs of a slider, independent of layout nesting.
#[derive(Component)]
pub(super) struct Readout {
    thumb: Entity,
    label: Entity,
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
                // Let long settings pages scroll inside the viewport even at the capped scale.
                min_height: px(0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(if overlay {
                palette::OVERLAY
            } else {
                palette::DARK
            }),
        ));
        if !overlay {
            root.insert(BackgroundGradient(vec![
                LinearGradient::new(
                    0.35,
                    vec![
                        palette::GRADIENT_START.into(),
                        palette::GRADIENT_END.into(),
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
                    max_height: percent(97),
                    overflow: Overflow::scroll_y(),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(px(20)),
                    border: UiRect::all(px(2)),
                    row_gap: px(10),
                    ..default()
                },
                BorderColor::all(palette::GOLD),
                BackgroundColor(palette::PANEL),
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
        label: &'static str,
    ) {
        parent.spawn((
            LocalizedText::from(label),
            self.at(Self::HEADING),
            TextColor(palette::GOLD),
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
        label: &'static str,
    ) {
        parent.spawn((
            LocalizedText::from(label),
            self.at(18.),
            TextColor(palette::GOLD),
        ));
    }

    /// Render single-line actions with page-supplied availability.
    pub(super) fn button(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        label: &'static str,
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
                    LocalizedText::from(label),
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
        actions: &[(&'static str, MenuAction, bool)],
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
        label: &'static str,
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
                    LocalizedText::from(label),
                    self.at(Self::BODY),
                    Node {
                        // A percentage limit would make multi-word labels reserve a second line.
                        width: px(145),
                        ..default()
                    },
                ));
                content(row);
            });
    }

    /// Put a text field into a row of its own.
    pub(super) fn field(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        label: &'static str,
        field: Field,
        value: &str,
    ) {
        self.row(parent, label, |row| {
            let node = Node {
                height: px(40),
                flex_grow: 1.,
                padding: UiRect::all(px(6)),
                ..default()
            };
            let mut editor = row.spawn((
                field,
                TabIndex(i32::from(field == Field::Seed)),
                self.editor(value, 18., node),
            ));
            if field == Field::Name {
                editor.insert(AutoFocus);
            }
        });
    }
}

impl Controls<'_> {
    /// Lay out every clickable value alike, whether it is a switch or a list of options.
    fn choice(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        label: &'static str,
        value: LocalizedText,
        control: impl Bundle,
    ) {
        self.font.row(parent, label, |row| {
            row.spawn((
                control,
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
                    value,
                    self.font.at(UiFont::BODY),
                    Pickable::IGNORE
                )],
            ));
        });
    }

    /// Represent binary choices with a checkbox and an explicit current-value label.
    pub(super) fn toggle(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        kind: Toggle,
    ) {
        let on = kind.get(&self.settings);
        let (label, value) = kind.spec(on);
        let control = (Checkbox, kind);
        if on {
            self.choice(parent, label, value.into(), (control, Checked));
        } else {
            self.choice(parent, label, value.into(), control);
        }
    }

    /// Put the seasons side by side, with a line about the chosen one below them.
    pub(super) fn seasons(&self, parent: &mut ChildSpawnerCommands<'_>) {
        self.picks(parent, "create.season", &Pick::SEASONS);
        parent.spawn((
            SeasonNote,
            Pick::note(StartSeason::default()),
            self.font.at(UiFont::DETAIL),
            TextColor(palette::MUTED),
            Node {
                // Line up with the buttons, behind the column of the labels and close below.
                margin: UiRect::left(px(153)).with_top(px(-6)),
                flex_shrink: 0.,
                ..default()
            },
        ));
    }

    /// Put all answers to one question side by side. The first of a kind that is usual for a
    /// new world is chosen.
    pub(super) fn picks(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        label: &'static str,
        picks: &[Pick],
    ) {
        self.font.row(parent, label, |row| {
            for &pick in picks {
                let node = Node {
                    height: px(34),
                    flex_grow: 1.,
                    flex_basis: px(0),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    border: UiRect::all(px(1)),
                    ..default()
                };
                Style::button(row, pick, true, node, |button| {
                    button.spawn((
                        LocalizedText::from(pick.label()),
                        self.font.at(UiFont::BODY),
                        Pickable::IGNORE,
                    ));
                })
                .insert(pick.style(pick.usual()));
            }
        });
    }

    /// Show the current language under its own name, whichever language that is.
    pub(super) fn language(&self, parent: &mut ChildSpawnerCommands<'_>) {
        self.choice(
            parent,
            "settings.language",
            LanguagePick::label(&self.settings),
            (Button, LanguagePick),
        );
    }

    /// Offer to start over with the hints, once there is one to bring back.
    pub(super) fn reset_hints(&self, parent: &mut ChildSpawnerCommands<'_>) {
        let learned = !self.settings.learned.is_empty();
        let action = MenuAction::ResetHints;
        self.font
            .button(parent, "settings.reset_hints", action, learned);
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
                                BackgroundColor(palette::GOLD),
                            ))
                            .id();
                    });
            });
            let slider = track.id();
            let label = row
                .spawn((
                    spec.readout(value),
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

impl Pick {
    const SEASONS: [Self; 2] = [
        Self::Season(StartSeason::LateSummer),
        Self::Season(StartSeason::Spring),
    ];
    pub(super) const MAPS: [Self; 3] = [
        Self::Map(MapRule::Full),
        Self::Map(MapRule::Plain),
        Self::Map(MapRule::Off),
    ];
    pub(super) const YIELDS: [Self; 3] = [
        Self::Panning(Abundance::Scarce),
        Self::Panning(Abundance::Standard),
        Self::Panning(Abundance::Rich),
    ];
    pub(super) const ORES: [Self; 3] = [
        Self::Ore(Abundance::Scarce),
        Self::Ore(Abundance::Standard),
        Self::Ore(Abundance::Rich),
    ];

    /// Name the answer, a season with its first day.
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Season(StartSeason::LateSummer) => "create.late_summer",
            Self::Season(StartSeason::Spring) => "create.spring",
            Self::Map(MapRule::Full) => "create.map_full",
            Self::Map(MapRule::Plain) => "create.map_plain",
            Self::Map(MapRule::Off) => "create.map_off",
            Self::Panning(much) | Self::Ore(much) => match much {
                Abundance::Scarce => "create.scarce",
                Abundance::Standard => "create.standard",
                Abundance::Rich => "create.rich",
            },
        }
    }

    /// Find the answer to the same question that the server takes for granted.
    fn usual(self) -> Self {
        match self {
            Self::Season(_) => Self::Season(default()),
            Self::Map(_) => Self::Map(default()),
            Self::Panning(_) => Self::Panning(default()),
            Self::Ore(_) => Self::Ore(default()),
        }
    }

    /// Say what is ripe and how long the winter takes to come.
    fn note(season: StartSeason) -> LocalizedText {
        LocalizedText::from(match season {
            StartSeason::LateSummer => "create.late_summer_note",
            StartSeason::Spring => "create.spring_note",
        })
        .with("winter", season.months_to_winter().to_string())
    }

    /// Set the chosen answer apart from the others.
    fn style(self, chosen: Self) -> Style {
        if self == chosen {
            Style::Selected
        } else {
            Style::Normal
        }
    }

    /// Move the selection. Only the form knows about it until the player submits it.
    pub(super) fn change(
        event: On<'_, '_, Activate>,
        mut commands: Commands<'_, '_>,
        mut picks: Query<'_, '_, (&Self, &mut Style)>,
        notes: Query<'_, '_, Entity, With<SeasonNote>>,
    ) {
        let Ok((&chosen, _)) = picks.get(event.entity) else {
            return;
        };
        // The answers to other questions stay as they are.
        for (pick, mut style) in &mut picks {
            if pick.usual() == chosen.usual() {
                style.set_if_neq(pick.style(chosen));
            }
        }
        if let Self::Season(season) = chosen {
            for note in &notes {
                commands.entity(note).insert(Self::note(season));
            }
        }
    }
}

impl LanguagePick {
    /// The name key resolves in the new language, so it always names itself.
    fn label(settings: &Settings) -> LocalizedText {
        LocalizedText::from(if settings.language.is_empty() {
            "settings.language_system"
        } else {
            Translations::NAME_KEY
        })
    }

    /// Step through the system preference and every installed language in turn.
    pub(super) fn change(
        event: On<'_, '_, Activate>,
        mut commands: Commands<'_, '_>,
        buttons: Query<'_, '_, &Children, With<Self>>,
        lang: Res<'_, Lang>,
        mut settings: ResMut<'_, Settings>,
    ) {
        let Ok(children) = buttons.get(event.entity) else {
            return;
        };
        // An uninstalled language already follows the system, so it also steps to the first.
        let current = lang
            .0
            .languages()
            .position(|code| code == settings.language)
            .map_or(0, |index| index + 1);
        let next = lang.0.languages().nth(current).unwrap_or_default();
        settings.language = next.to_owned();
        tracing::info!("selected interface language {next:?}");
        if let Some(&label) = children.first() {
            commands.entity(label).insert(Self::label(&settings));
        }
    }
}

impl Toggle {
    /// Pair each caption with its current value without relying on a checkmark glyph.
    fn spec(self, on: bool) -> (&'static str, &'static str) {
        let switch = if on { "menu.on" } else { "menu.off" };
        match self {
            Self::Creative => (
                "create.mode",
                if on {
                    "create.creative"
                } else {
                    "create.survival"
                },
            ),
            Self::Keep => (
                "create.death_penalty",
                if on { "create.keep" } else { "create.drop" },
            ),
            Self::Pvp => ("create.pvp", switch),
            Self::Nodes => ("create.nodes", switch),
            Self::Wear => ("create.wear", switch),
            Self::Fullscreen => ("settings.fullscreen", switch),
            Self::Vsync => ("settings.vsync", switch),
            Self::Invert => ("settings.invert_y", switch),
            Self::Hints => ("settings.show_hints", switch),
        }
    }

    /// Use server defaults for new worlds and current preferences everywhere else.
    fn get(self, settings: &Settings) -> bool {
        match self {
            Self::Creative => GameMode::default() == GameMode::Creative,
            Self::Keep => DeathPenalty::default() == DeathPenalty::Keep,
            Self::Pvp => WorldRules::DEFAULT_PVP,
            Self::Nodes => WorldRules::DEFAULT_NODES,
            Self::Wear => WorldRules::DEFAULT_WEAR,
            Self::Fullscreen => settings.fullscreen,
            Self::Vsync => settings.vsync,
            Self::Invert => settings.invert_y,
            Self::Hints => settings.hints,
        }
    }

    /// Creation choices live only in the form until the player submits it.
    fn set(self, settings: &mut ResMut<'_, Settings>, on: bool) {
        match self {
            Self::Fullscreen => settings.fullscreen = on,
            Self::Vsync => settings.vsync = on,
            Self::Invert => settings.invert_y = on,
            Self::Hints => settings.hints = on,
            Self::Creative
            | Self::Keep
            | Self::Pvp
            | Self::Nodes
            | Self::Wear => {},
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
            commands
                .entity(label)
                .insert(LocalizedText::from(self.spec(on).1));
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
    /// Text key that places the value next to its unit.
    unit: &'static str,
    #[builder(default = 1.)]
    ticks_per_unit: f32,
    /// Displayed amount per tick, which differs from the stored unit for percentages.
    #[builder(default = 1.)]
    shown_per_tick: f32,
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
            .unit("unit.percent")
            .ticks_per_unit(ticks)
            .shown_per_tick(Self::PERCENT / ticks)
            .on_release(on_release)
            .build()
    }

    /// Convert the preview into player-facing units without changing stored settings.
    fn readout(&self, ticks: f32) -> LocalizedText {
        let value = ticks * self.shown_per_tick;
        LocalizedText::from(self.unit).with("value", format!("{value:.0}"))
    }
}

impl SliderKind {
    /// Keep widget bounds aligned with validation and defer changes that disrupt dragging.
    fn spec(self) -> SliderSpec {
        match self {
            Self::Day => SliderSpec::builder()
                .label("create.day_length")
                .range(SliderRange::new(
                    *WorldRules::MINUTES_PER_DAY.start() as f32,
                    *WorldRules::MINUTES_PER_DAY.end() as f32,
                ))
                .unit("unit.minutes")
                .build(),
            Self::Month => SliderSpec::builder()
                .label("create.month_length")
                .range(SliderRange::new(
                    *WorldRules::DAYS_PER_MONTH.start() as f32,
                    *WorldRules::DAYS_PER_MONTH.end() as f32,
                ))
                .unit("unit.days")
                .build(),
            Self::View => SliderSpec::builder()
                .label("settings.view_distance")
                .range(SliderRange::new(
                    Settings::MIN_VIEW_DISTANCE as f32,
                    Settings::MAX_VIEW_DISTANCE as f32,
                ))
                .unit("unit.columns")
                .on_release(true)
                .build(),
            Self::Fov => SliderSpec::builder()
                .label("settings.fov")
                .range(SliderRange::new(Settings::MIN_FOV, Settings::MAX_FOV))
                .unit("unit.degrees")
                .build(),
            Self::Brightness => SliderSpec::percentage(
                "settings.brightness",
                Settings::MIN_BRIGHTNESS,
                Settings::MAX_BRIGHTNESS,
                SliderSpec::PERCENT,
                false,
            ),
            Self::Scale => SliderSpec::percentage(
                "settings.ui_scale",
                Settings::MIN_UI_SCALE,
                Settings::MAX_UI_SCALE,
                Settings::UI_SCALE_STEP.recip(),
                true,
            ),
            Self::Sensitivity => SliderSpec::percentage(
                "settings.sensitivity",
                Settings::MIN_SENSITIVITY,
                Settings::MAX_SENSITIVITY,
                SliderSpec::PERCENT,
                false,
            ),
            Self::Volume => SliderSpec::percentage(
                "settings.volume",
                Settings::MIN_VOLUME,
                Settings::MAX_VOLUME,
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
            Self::Volume => settings.volume,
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
            Self::Volume => settings.volume = value,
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
            commands.entity(readout.label).insert(spec.readout(value));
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
