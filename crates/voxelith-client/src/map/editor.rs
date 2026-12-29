//! Name a waypoint, choose its icon, pin it or take it off the map.
use bevy::{
    ecs::system::SystemParam,
    input_focus::{
        FocusCause, InputFocus,
        tab_navigation::{TabGroup, TabIndex},
    },
    prelude::*,
    text::{EditableText, TextEditChange},
    ui_widgets::Activate,
};
use voxelith_core::{Waypoint, WaypointIcon, WaypointName};
use voxelith_protocol::WaypointRequest;

use super::canvas::MapArt;
use crate::{
    MenuScreen,
    i18n::LocalizedText,
    input::{Action, Input},
    ui::{Shown, Style, UiFont, palette},
};

/// The window over the map, with the waypoint as it would be sent without its new name.
#[derive(Component)]
pub(crate) struct MarkEditor {
    /// A new waypoint has no number yet.
    id: Option<u32>,
    point: Waypoint,
}

/// The field with the last name that a waypoint can have, including the caret.
#[derive(Component)]
pub(super) struct NameField(EditableText);

/// Shows in an empty field what the map calls the waypoint without a name.
#[derive(Component)]
struct Placeholder;

/// Chooses an icon.
#[derive(Component, Clone, Copy, PartialEq)]
pub(super) struct IconPick(pub(super) WaypointIcon);

/// Pins the waypoint or lets it go.
#[derive(Component, PartialEq)]
pub(super) struct PinToggle;

/// What a button of the editor makes of the waypoint.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(super) enum Outcome {
    Keep,
    Delete,
    Forget,
}

/// Everything that leaving the editor touches.
#[derive(SystemParam)]
pub(super) struct Leaving<'w, 's> {
    commands: Commands<'w, 's>,
    editor: Option<Single<'w, 's, (Entity, &'static MarkEditor)>>,
    field: Option<Single<'w, 's, (Entity, &'static NameField)>>,
    focus: Option<ResMut<'w, InputFocus>>,
    requests: MessageWriter<'w, WaypointRequest>,
}

impl Outcome {
    /// Leave with one of the buttons.
    fn press(
        event: On<'_, '_, Activate>,
        outcomes: Query<'_, '_, &Self>,
        mut leaving: Leaving<'_, '_>,
    ) {
        if let Ok(&outcome) = outcomes.get(event.entity) {
            leaving.close(outcome);
        }
    }
}

impl Leaving<'_, '_> {
    /// Tell whether the player is writing the name, and not on one of the buttons.
    fn is_writing(&self) -> bool {
        let focused = self.focus.as_ref().and_then(|focus| focus.get());
        let field = self.field.as_ref().map(|field| field.0);
        focused.is_some() && focused == field
    }

    /// Close the editor, and tell the server what the player wants.
    fn close(&mut self, outcome: Outcome) {
        let (Some(editor), Some(field)) = (&self.editor, &self.field) else {
            return;
        };
        let (window, MarkEditor { id, point }) = **editor;
        match (outcome, *id) {
            (Outcome::Keep, id) => {
                let text = field.1.0.value().to_string();
                // The field takes back whatever is no name.
                let name = WaypointName::try_from(text.trim().to_owned());
                let mut point = point.clone();
                point.name = name.unwrap_or_default();
                self.requests.write(match id {
                    Some(id) => WaypointRequest::Change(id, point),
                    None => WaypointRequest::Add(point),
                });
            },
            (Outcome::Delete, Some(id)) => {
                self.requests.write(WaypointRequest::Remove(id));
            },
            (Outcome::Delete, None) | (Outcome::Forget, _) => {},
        }
        self.commands.entity(window).despawn();
        if let Some(focus) = &mut self.focus {
            // The letters belong to the map again.
            focus.clear();
        }
    }
}

impl MarkEditor {
    const WIDTH: f32 = 400.;
    const PICK: f32 = 38.;

    /// Leave with a key, as with one of the buttons. The key that confirms belongs to the
    /// button that the player is on.
    pub(super) fn keys(input: Res<'_, Input>, mut leaving: Leaving<'_, '_>) {
        if input.just_pressed(Action::Back) {
            leaving.close(Outcome::Forget);
        } else if input.just_pressed(Action::Confirm) && leaving.is_writing() {
            leaving.close(Outcome::Keep);
        }
    }

    /// Let the letters go into the field unless the player is on one of the buttons.
    pub(super) fn hold_focus(
        editor: Option<Single<'_, '_, Entity, With<Self>>>,
        field: Option<Single<'_, '_, Entity, With<NameField>>>,
        parents: Query<'_, '_, &ChildOf>,
        focus: Option<ResMut<'_, InputFocus>>,
    ) {
        let (Some(editor), Some(field), Some(mut focus)) =
            (editor, field, focus)
        else {
            return;
        };
        // The window itself has the focus at first, and again after a click beside the field.
        let inside = focus.get().is_some_and(|focused| {
            parents
                .iter_ancestors(focused)
                .any(|above| above == *editor)
        });
        if !inside {
            focus.set(*field, FocusCause::Navigated);
        }
    }

    /// Take back whatever would not fit into a name.
    ///
    /// This covers typing, pasting and input methods with the rule of the server.
    fn check(
        change: On<'_, '_, TextEditChange>,
        mut fields: Query<'_, '_, (&mut EditableText, &mut NameField)>,
        mut hint: Single<'_, '_, &mut Visibility, With<Placeholder>>,
    ) {
        let Ok((mut text, mut field)) = fields.get_mut(change.event_target())
        else {
            return;
        };
        if WaypointName::try_from(text.value().to_string()).is_ok() {
            field.0 = text.clone();
        } else {
            *text = field.0.clone();
        }
        // The letters of an input method take the place of the hint before they count.
        let empty = text.value().to_string().is_empty();
        hint.set_if_neq(Visibility::shown(empty && !text.is_composing()));
    }

    /// Choose another icon, which also names a waypoint without a name.
    fn pick(
        event: On<'_, '_, Activate>,
        mut commands: Commands<'_, '_>,
        mut editor: Single<'_, '_, &mut Self>,
        mut picks: Query<'_, '_, (&IconPick, &mut Style)>,
        hint: Single<'_, '_, Entity, With<Placeholder>>,
        mut focus: ResMut<'_, InputFocus>,
    ) {
        let Ok((&IconPick(icon), _)) = picks.get(event.entity) else {
            return;
        };
        // Back to the name, where the next Enter keeps the waypoint.
        focus.clear();
        editor.point.icon = icon;
        for (pick, mut style) in &mut picks {
            style.set_if_neq(pick.style(icon));
        }
        let label = LocalizedText::from(MapArt::label(icon));
        commands.entity(*hint).insert(label);
    }

    /// Pin the waypoint, or let it go.
    fn pin(
        event: On<'_, '_, Activate>,
        mut commands: Commands<'_, '_>,
        mut editor: Single<'_, '_, &mut Self>,
        mut button: Query<'_, '_, (&mut Style, &Children), With<PinToggle>>,
        mut focus: ResMut<'_, InputFocus>,
    ) {
        focus.clear();
        let pinned = !editor.point.pinned;
        editor.point.pinned = pinned;
        if let Ok((mut style, children)) = button.get_mut(event.entity) {
            *style = PinToggle::style(pinned);
            for &label in children {
                commands.entity(label).insert(PinToggle::label(pinned));
            }
        }
    }

    /// Lay the editor out over the map.
    pub(super) fn open(
        commands: &mut Commands<'_, '_>,
        (art, font): (&MapArt, &UiFont),
        id: Option<u32>,
        point: Waypoint,
    ) {
        let name = point.name.as_str().to_owned();
        let (icon, pinned) = (point.icon, point.pinned);
        commands
            .spawn((
                Self { id, point },
                DespawnOnExit(MenuScreen::Map),
                GlobalZIndex(11),
                TabGroup::modal(),
                Node {
                    width: percent(100),
                    height: percent(100),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                BackgroundColor(palette::OVERLAY),
            ))
            .with_children(|root| {
                root.spawn((
                    Node {
                        width: px(Self::WIDTH),
                        flex_direction: FlexDirection::Column,
                        row_gap: px(12),
                        padding: UiRect::all(px(18)),
                        border: UiRect::all(px(2)),
                        ..default()
                    },
                    BorderColor::all(palette::GOLD),
                    BackgroundColor(palette::PANEL),
                ))
                .with_children(|panel| {
                    let title = match id {
                        Some(_) => "waypoint.edit",
                        None => "waypoint.new",
                    };
                    panel.spawn((
                        LocalizedText::from(title),
                        font.at(22.),
                        TextColor(palette::GOLD),
                    ));
                    Self::field(panel, font, &name, icon);
                    Self::icons(panel, art, icon);
                    PinToggle::spawn(panel, font, pinned);
                    Self::buttons(panel, font, id.is_some());
                });
            });
    }

    /// Add the field for the name.
    fn field(
        panel: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        name: &str,
        icon: WaypointIcon,
    ) {
        panel.spawn(Node::default()).with_children(|frame| {
            let node = Node {
                width: percent(100),
                height: px(36),
                padding: UiRect::axes(px(8), px(6)),
                ..default()
            };
            frame
                .spawn((
                    NameField(EditableText::new(name)),
                    TabIndex(0),
                    font.editor(name, UiFont::BODY, node),
                ))
                .observe(Self::check);
            frame.spawn((
                Placeholder,
                Pickable::IGNORE,
                LocalizedText::from(MapArt::label(icon)),
                font.at(UiFont::BODY),
                TextColor(palette::MUTED.with_alpha(0.6)),
                Visibility::shown(name.is_empty()),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(9),
                    top: px(7),
                    ..default()
                },
            ));
        });
    }

    /// Put all icons side by side.
    fn icons(
        panel: &mut ChildSpawnerCommands<'_>,
        art: &MapArt,
        chosen: WaypointIcon,
    ) {
        let row = Node {
            justify_content: JustifyContent::SpaceBetween,
            ..default()
        };
        panel.spawn(row).with_children(|row| {
            for icon in WaypointIcon::ALL {
                let node = Node {
                    width: px(Self::PICK),
                    height: px(Self::PICK),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    border: UiRect::all(px(1)),
                    ..default()
                };
                let pick = IconPick(icon);
                let bundle = (pick, TabIndex(0));
                Style::button(row, bundle, true, node, |button| {
                    button.spawn((
                        art.icon(icon),
                        Pickable::IGNORE,
                        Node {
                            width: px(24),
                            height: px(24),
                            ..default()
                        },
                    ));
                })
                .insert(pick.style(chosen))
                .observe(Self::pick);
            }
        });
    }

    /// Add the ways out. Only a waypoint that exists can go.
    fn buttons(
        panel: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        exists: bool,
    ) {
        let row = Node {
            column_gap: px(8),
            ..default()
        };
        panel.spawn(row).with_children(|row| {
            for (label, outcome) in [
                ("menu.done", Outcome::Keep),
                ("menu.delete", Outcome::Delete),
                ("menu.cancel", Outcome::Forget),
            ] {
                if outcome == Outcome::Delete && !exists {
                    continue;
                }
                let node = Node {
                    height: px(38),
                    flex_grow: 1.,
                    flex_basis: px(0),
                    border: UiRect::all(px(1)),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                };
                let bundle = (outcome, TabIndex(0));
                Style::button(row, bundle, true, node, |button| {
                    button.spawn((
                        LocalizedText::from(label),
                        font.at(UiFont::BODY),
                        Pickable::IGNORE,
                    ));
                })
                .observe(Outcome::press);
            }
        });
    }
}

impl IconPick {
    /// Set the chosen icon apart from the others.
    fn style(self, chosen: WaypointIcon) -> Style {
        if self.0 == chosen {
            Style::Selected
        } else {
            Style::Normal
        }
    }
}

impl PinToggle {
    /// Light up while the waypoint is pinned.
    fn style(pinned: bool) -> Style {
        if pinned {
            Style::Selected
        } else {
            Style::Normal
        }
    }

    /// Say whether the waypoint is pinned.
    fn label(pinned: bool) -> LocalizedText {
        LocalizedText::from(if pinned {
            "waypoint.pinned"
        } else {
            "waypoint.unpinned"
        })
    }

    /// Add the button with its present state.
    fn spawn(
        panel: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        pinned: bool,
    ) {
        let node = Node {
            height: px(34),
            border: UiRect::all(px(1)),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        };
        Style::button(panel, (Self, TabIndex(0)), true, node, |button| {
            button.spawn((
                Self::label(pinned),
                font.at(UiFont::DETAIL),
                Pickable::IGNORE,
            ));
        })
        .insert(Self::style(pinned))
        .observe(MarkEditor::pin);
    }
}
