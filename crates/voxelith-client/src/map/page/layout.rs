//! Lay out the empty page, which the other parts fill.
use bevy::{
    input_focus::tab_navigation::TabGroup, prelude::*,
    ui::RelativeCursorPosition, ui_widgets::ScrollArea,
};

use super::{
    MapPage,
    ores::OreBar,
    pointer::Caption,
    roster::{Roster, Tally},
    tools::Tool,
};
use crate::{
    MenuScreen,
    i18n::LocalizedText,
    map::{art::Kit, canvas::Plotter},
    ui::{ScrollTrack, Style, UiFont, palette},
};

/// The picture of the page.
#[derive(Component)]
pub(super) struct Sheet;

impl MapPage {
    /// Lay out the frame, the buttons, the empty picture and the empty list.
    pub(super) fn unfold(
        mut commands: Commands<'_, '_>,
        page: Res<'_, Self>,
        kit: Kit<'_>,
    ) {
        commands
            .spawn((
                DespawnOnExit(MenuScreen::Map),
                GlobalZIndex(10),
                TabGroup::default(),
                Node {
                    width: percent(100),
                    height: percent(100),
                    // A long list must not make the page higher than the window.
                    min_height: px(0),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                BackgroundColor(palette::OVERLAY),
            ))
            .with_children(|root| {
                root.spawn((
                    Node {
                        width: percent(94),
                        height: percent(92),
                        border: UiRect::all(px(2)),
                        ..default()
                    },
                    BorderColor::all(palette::EDGE),
                    BackgroundColor(palette::PANEL),
                ))
                .with_children(|panel| {
                    kit.main(panel, &page);
                    kit.side(panel);
                });
            });
    }
}

impl Kit<'_> {
    /// The width of the list beside the map.
    const LIST: f32 = 236.;

    /// Put the buttons above the map.
    fn main(&self, panel: &mut ChildSpawnerCommands<'_>, page: &MapPage) {
        let column = Node {
            flex_grow: 1.,
            flex_basis: px(0),
            min_width: px(0),
            flex_direction: FlexDirection::Column,
            row_gap: px(8),
            padding: UiRect::all(px(10)),
            ..default()
        };
        panel.spawn(column).with_children(|column| {
            let bar = Node {
                flex_shrink: 0.,
                column_gap: px(8),
                ..default()
            };
            column.spawn(bar).with_children(|bar| {
                for tool in Tool::ALL {
                    let node = Node {
                        height: px(32),
                        padding: UiRect::horizontal(px(14)),
                        // The layers stand on the left, and the ways to go on the right.
                        margin: if tool == Tool::Own {
                            UiRect::left(auto())
                        } else {
                            default()
                        },
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        border: UiRect::all(px(1)),
                        ..default()
                    };
                    Style::button(bar, tool, true, node, |button| {
                        button.spawn((
                            LocalizedText::from(tool.label()),
                            self.font.at(UiFont::DETAIL),
                            TextLayout::no_wrap(),
                            Pickable::IGNORE,
                        ));
                    })
                    .insert(tool.style(page))
                    .observe(Tool::press);
                }
            });
            let area = Node {
                flex_grow: 1.,
                min_height: px(0),
                border: UiRect::all(px(1)),
                ..default()
            };
            column
                .spawn((area, BorderColor::all(palette::EDGE)))
                .with_children(|area| {
                    Plotter::spawn(area, &self.art)
                        .insert((Sheet, RelativeCursorPosition::default()))
                        .observe(MapPage::press)
                        .observe(MapPage::drag)
                        .observe(MapPage::scroll)
                        .observe(MapPage::click);
                    self.notes(area);
                });
        });
    }

    /// Add the lines of text over the map.
    fn notes(&self, area: &mut ChildSpawnerCommands<'_>) {
        let place = Node {
            position_type: PositionType::Absolute,
            padding: UiRect::axes(px(8), px(4)),
            ..default()
        };
        area.spawn((
            Caption,
            Text::default(),
            self.font.at(MapPage::TEXT),
            Visibility::Hidden,
            Pickable::IGNORE,
            BackgroundColor(palette::HUD.with_alpha(0.8)),
            Node {
                left: px(8),
                bottom: px(8),
                ..place.clone()
            },
        ));
        area.spawn((
            OreBar::default(),
            Visibility::Hidden,
            Pickable::IGNORE,
            Node {
                left: px(8),
                right: px(8),
                top: px(8),
                padding: default(),
                flex_wrap: FlexWrap::Wrap,
                align_items: AlignItems::Center,
                column_gap: px(6),
                row_gap: px(6),
                ..place
            },
        ));
    }

    /// Add the empty list with its scrollbar.
    fn side(&self, panel: &mut ChildSpawnerCommands<'_>) {
        let side = Node {
            width: px(Self::LIST),
            flex_shrink: 0.,
            flex_direction: FlexDirection::Column,
            row_gap: px(8),
            padding: UiRect::all(px(10)),
            border: UiRect::left(px(1)),
            ..default()
        };
        panel
            .spawn((
                side,
                BorderColor::all(palette::EDGE),
                BackgroundColor(palette::DARK),
            ))
            .with_children(|side| {
                side.spawn((
                    Tally,
                    LocalizedText::from("map.count"),
                    self.font.at(UiFont::BODY),
                    TextColor(palette::GOLD),
                    Node {
                        flex_shrink: 0.,
                        ..default()
                    },
                ));
                side.spawn((
                    LocalizedText::from("map.help"),
                    self.font.at(12.),
                    TextColor(palette::MUTED),
                    Node {
                        flex_shrink: 0.,
                        ..default()
                    },
                ));
                // The bar must not scroll away with the rows.
                side.spawn(Node {
                    flex_grow: 1.,
                    min_height: px(0),
                    ..default()
                })
                .with_children(|area| {
                    let list = area
                        .spawn((
                            Roster::default(),
                            ScrollArea,
                            Node {
                                width: percent(100),
                                height: percent(100),
                                flex_direction: FlexDirection::Column,
                                row_gap: px(4),
                                overflow: Overflow::scroll_y(),
                                ..default()
                            },
                        ))
                        .id();
                    let bar = Node {
                        top: px(0),
                        bottom: px(0),
                        right: px(-8),
                        width: px(6),
                        ..default()
                    };
                    ScrollTrack::spawn(area, list, bar);
                });
            });
    }
}
