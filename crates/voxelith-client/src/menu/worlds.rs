use super::{
    DataDir, MenuAction, MenuScreen, Navigation, SessionRequest, Style, UiFont,
};
use crate::{HostedWorld, i18n::Locale, ui::palette};
use bevy::{prelude::*, ui::InteractionDisabled, ui_widgets::ScrollArea};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use voxelith_climate::GameTime;
use voxelith_core::GameMode;
use voxelith_server::{Catalog, WorldEntry};

/// Hold one catalog snapshot across selection and its confirmation dialog.
#[derive(Resource, Default)]
pub(super) struct Worlds {
    entries: Vec<WorldEntry>,
    selection: Option<(usize, Duration)>,
}

impl Worlds {
    const DOUBLE_CLICK: Duration = Duration::from_millis(400);

    /// Number display names against the exact rows the player saw.
    pub(super) fn unique_name(&self, base: &str) -> String {
        Catalog::unique_name(&self.entries, base)
    }

    /// Check both row clicks and pending dialog actions against the live writer.
    pub(super) fn locked(
        &self,
        action: MenuAction,
        host: &HostedWorld,
    ) -> bool {
        let entry = match action {
            MenuAction::Select(index) => self.entries.get(index),
            MenuAction::Rename
            | MenuAction::Delete
            | MenuAction::ConfirmRename
            | MenuAction::ConfirmDelete => self.selected(),
            _ => None,
        };
        entry.is_some_and(|entry| entry.dir == host.dir)
    }

    /// Re-read on every visit, including after a save, rename or deletion.
    pub(super) fn show(
        mut commands: Commands<'_, '_>,
        data: Res<'_, DataDir>,
        font: Res<'_, UiFont>,
        host: Option<Res<'_, HostedWorld>>,
        mut worlds: ResMut<'_, Self>,
        locale: Locale<'_>,
    ) {
        worlds.entries = data.catalog().list();
        worlds.selection = None;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        MenuScreen::Worlds.page(
            &mut commands,
            false,
            MenuScreen::LIST_WIDTH,
            |panel| {
                font.heading(panel, "title.singleplayer");
                panel
                    .spawn((
                        ScrollArea,
                        Node {
                            height: px(350),
                            min_height: px(90),
                            overflow: Overflow::scroll_y(),
                            flex_direction: FlexDirection::Column,
                            row_gap: px(6),
                            ..default()
                        },
                    ))
                    .with_children(|list| {
                        for (index, entry) in worlds.entries.iter().enumerate()
                        {
                            let (name, detail) =
                                Self::describe(entry, now, &locale);
                            let action = MenuAction::Select(index);
                            let enabled =
                                !host.as_deref().is_some_and(|host| {
                                    worlds.locked(action, host)
                                });
                            Style::button(
                                list,
                                action,
                                enabled,
                                Node {
                                    flex_direction: FlexDirection::Column,
                                    flex_shrink: 0.,
                                    padding: UiRect::axes(px(14), px(8)),
                                    row_gap: px(4),
                                    border: UiRect::all(px(1)),
                                    ..default()
                                },
                                |row| {
                                    row.spawn((
                                        Text::new(name),
                                        font.at(20.),
                                        TextLayout::linebreak(
                                            LineBreak::AnyCharacter,
                                        ),
                                        Pickable::IGNORE,
                                    ));
                                    row.spawn((
                                        Text::new(detail),
                                        font.at(UiFont::DETAIL),
                                        TextColor(palette::MUTED),
                                        Pickable::IGNORE,
                                    ));
                                },
                            );
                        }
                    });
                font.actions(
                    panel,
                    &[
                        ("worlds.enter", MenuAction::Enter, false),
                        ("worlds.new", MenuAction::New, true),
                        ("menu.rename", MenuAction::Rename, false),
                        ("menu.delete", MenuAction::Delete, false),
                        ("menu.back", MenuAction::Back, true),
                    ],
                );
            },
        );
    }

    /// Render each world's own calendar and the elapsed time since its last save.
    fn describe<'a>(
        entry: &'a WorldEntry,
        now: u64,
        locale: &Locale<'_>,
    ) -> (&'a str, String) {
        let summary = match &entry.summary {
            Ok(summary) => summary,
            Err(reason) => {
                let reason = [("reason", reason.clone())];
                return (
                    &entry.folder,
                    locale.format("worlds.unreadable", &reason),
                );
            },
        };
        let date = GameTime {
            total_hours: summary.total_hours,
        }
        .date(&summary.calendar);
        let mode = match summary.game_mode {
            GameMode::Survival => "create.survival",
            GameMode::Creative => "create.creative",
        };
        // Relative times avoid interpreting a UTC timestamp as local wall time.
        let (key, value) = match now.saturating_sub(summary.last_played) {
            0..60 => ("worlds.age_now", 0),
            s @ 60..3600 => ("worlds.age_minutes", s / 60),
            s @ 3600..86400 => ("worlds.age_hours", s / 3600),
            s => ("worlds.age_days", s / 86400),
        };
        (
            &summary.name,
            locale.format(
                "worlds.detail",
                &[
                    ("mode", locale.text(mode).to_owned()),
                    ("year", date.year.to_string()),
                    ("month", date.month.to_string()),
                    ("day", date.day.to_string()),
                    (
                        "age",
                        locale.format(key, &[("value", value.to_string())]),
                    ),
                ],
            ),
        )
    }

    /// Keep the selected row and enabled actions consistent even for corrupt headers.
    pub(super) fn select(
        &mut self,
        index: usize,
        now: Duration,
        buttons: &mut Query<
            '_,
            '_,
            (Entity, &MenuAction, &mut Style, Has<InteractionDisabled>),
        >,
        commands: &mut Commands<'_, '_>,
    ) -> bool {
        let Some(entry) = self.entries.get(index) else {
            return false;
        };
        let readable = entry.summary.is_ok();
        let previous = self.selection.replace((index, now));
        if let Some((old, at)) = previous
            && old == index
        {
            return readable && now.saturating_sub(at) <= Self::DOUBLE_CLICK;
        }
        for (entity, action, mut style, disabled) in buttons {
            let enabled = match action {
                MenuAction::Select(row) if !disabled => {
                    style.set_if_neq(if *row == index {
                        Style::Selected
                    } else {
                        Style::Normal
                    });
                    continue;
                },
                MenuAction::Delete => true,
                MenuAction::Enter | MenuAction::Rename => readable,
                _ => continue,
            };
            if enabled == disabled {
                if enabled {
                    commands.entity(entity).remove::<InteractionDisabled>();
                    *style = Style::Normal;
                } else {
                    commands.entity(entity).insert(InteractionDisabled);
                    *style = Style::Disabled;
                }
            }
        }
        false
    }

    /// Resolve by snapshot index so a reordered filesystem cannot change the target.
    pub(super) fn selected(&self) -> Option<&WorldEntry> {
        self.entries.get(self.selection?.0)
    }

    /// Reopening uses only the saved metadata, including its seed.
    pub(super) fn enter(&self, nav: &mut Navigation<'_, '_>) {
        if let Some(entry) = self.selected()
            && entry.summary.is_ok()
        {
            nav.enter(SessionRequest {
                dir: entry.dir.clone(),
                creation: None,
            });
        }
    }
}
