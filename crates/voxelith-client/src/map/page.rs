//! The page with the whole map, a list of the waypoints and the way to change them.
use std::borrow::Cow;

use bevy::{
    ecs::system::SystemParam,
    input_focus::tab_navigation::TabGroup,
    math::DVec2,
    picking::{
        events::{PointerClick, PointerDrag, PointerPress, PointerScroll},
        pointer::PointerButton,
    },
    prelude::*,
    ui::RelativeCursorPosition,
    ui_widgets::{Activate, ScrollArea},
};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockPos, Reading, Waypoint, Waypoints};

use super::{
    Chart, MarkEditor,
    canvas::{Easel, Frame, Layers, MapArt, OreChoice, Plotter, Zoom},
};
use crate::{
    ClientSet, ClientState, MenuScreen, Motion,
    chunks::WorldBounds,
    i18n::{Locale, LocalizedText},
    input::{Action, Input, Key, Wheel},
    menu::{MenuContext, Navigation},
    prospecting::Prospecting,
    ui::{Embedded, ScrollTrack, Shown, Style, UiFont, palette},
};

/// What the page shows. It stays the same until the session ends, except for the place.
#[derive(Resource, TypedBuilder)]
#[builder(
    field_defaults(default, setter(skip)),
    builder_method(vis = ""),
    builder_type(vis = "")
)]
pub(crate) struct MapPage {
    center: DVec2,
    zoom: Zoom,
    #[builder(default = Layers::ALL)]
    layers: Layers,
    /// Whether the player asks for the readings of a prospecting pick.
    readings: bool,
    /// The only ore that they are about, or else the richest one of each place.
    ore: Option<String>,
    /// The picture as it was painted last, for whoever clicks on it.
    pub(super) frame: Option<Frame>,
    /// The button has moved the map since it went down, so its release is no click.
    dragged: bool,
    /// There was no room for another waypoint.
    full: bool,
    /// The last waypoint that the player has looked up in the list.
    chosen: Option<u32>,
    wheel: Wheel,
}

impl Default for MapPage {
    /// Begin with everything that there is to see.
    fn default() -> Self {
        Self::builder().build()
    }
}

/// The picture of the page.
#[derive(Component)]
pub(super) struct Sheet;

/// Tells what the pointer is on.
#[derive(Component)]
pub(super) struct Caption;

/// The bar over the map with the ores that the readings can be about.
#[derive(Component, Default)]
pub(super) struct OreBar(Option<Offer>);

/// What the bar shows: the ores of all readings and the chosen one. Without any reading there
/// are not even ores.
type Offer = (Option<Vec<String>>, Option<String>);

/// Shows only one ore on the map, or the richest one of each place.
#[derive(Component, Clone, PartialEq, Eq, Debug)]
pub(super) struct OreButton(pub(super) Option<String>);

impl OreButton {
    /// Show what the button stands for from now on.
    fn press(
        event: On<'_, '_, Activate>,
        buttons: Query<'_, '_, &Self>,
        mut page: ResMut<'_, MapPage>,
    ) {
        if let Ok(Self(ore)) = buttons.get(event.entity) {
            page.ore.clone_from(ore);
        }
    }
}

/// The rows of all waypoints, with the ones that they stand for and the place from which
/// their distances count.
#[derive(Component, Default)]
pub(super) struct Roster(Option<(Waypoints, IVec2)>);

/// How many waypoints there are.
#[derive(Component)]
pub(super) struct Tally;

/// The buttons above the map.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Tool {
    Land,
    Marks,
    Readings,
    /// Go back to the player.
    Own,
    Done,
}

impl Tool {
    /// Every button from left to right.
    const ALL: [Self; 5] = [
        Self::Land,
        Self::Marks,
        Self::Readings,
        Self::Own,
        Self::Done,
    ];

    /// Name the button in the language files.
    fn label(self) -> &'static str {
        match self {
            Self::Land => "map.land",
            Self::Marks => "map.marks",
            Self::Readings => "map.readings",
            Self::Own => "map.own",
            Self::Done => "menu.done",
        }
    }

    /// Set the layers that show apart from the hidden ones.
    fn style(self, page: &MapPage) -> Style {
        let on = match self {
            Self::Land => page.layers.land,
            Self::Marks => page.layers.marks,
            Self::Readings => page.readings,
            Self::Own | Self::Done => false,
        };
        if on { Style::Selected } else { Style::Normal }
    }

    /// Carry out a click.
    fn press(
        event: On<'_, '_, Activate>,
        tools: Query<'_, '_, &Self>,
        mut page: ResMut<'_, MapPage>,
        motion: Res<'_, Motion>,
        context: MenuContext<'_>,
        mut navigation: Navigation<'_, '_>,
    ) {
        let Ok(&tool) = tools.get(event.entity) else {
            return;
        };
        match tool {
            Self::Land => page.layers.land ^= true,
            Self::Marks => page.layers.marks ^= true,
            Self::Readings => page.readings ^= true,
            Self::Own => page.center = motion.pose.position.xz(),
            Self::Done => navigation.go_back(&context),
        }
    }

    /// Light up the layers that show, whoever has switched them on.
    fn follow(
        page: Res<'_, MapPage>,
        mut tools: Query<'_, '_, (&Self, &mut Style)>,
    ) {
        for (tool, mut style) in &mut tools {
            style.set_if_neq(tool.style(&page));
        }
    }
}

/// Everything that a click on the map needs to know.
#[derive(SystemParam)]
struct Aim<'w, 's> {
    page: ResMut<'w, MapPage>,
    chart: Res<'w, Chart>,
    sheet: Single<
        'w,
        's,
        (&'static RelativeCursorPosition, &'static ComputedNode),
        With<Sheet>,
    >,
}

impl Aim<'_, '_> {
    /// An icon answers the pointer this far from its middle.
    const REACH: f32 = 10.;

    /// Find the pointer on the picture, unless something else covers the map there.
    fn pixel(&self) -> Option<Vec2> {
        let (pointer, node) = *self.sheet;
        let place = pointer.normalized.filter(|_| pointer.cursor_over)?;
        Some((place + 0.5) * node.size() * node.inverse_scale_factor())
    }

    /// Find the waypoint under a pixel. The nearest one counts. Out of several at the same
    /// place it is the one from the list, or else the one whose icon lies on top.
    fn mark(&self, pixel: Vec2) -> Option<(u32, &Waypoint)> {
        let frame = self.page.frame?;
        self.chart
            .points
            .iter()
            .filter(|_| self.page.layers.marks)
            .filter_map(|(id, point)| {
                let away = frame.spot(point)?.pixel.distance(pixel);
                (away <= Self::REACH).then_some((away, id, point))
            })
            .min_by(|(near, a, one), (far, b, other)| {
                let rank = |id: u32, point: &Waypoint| {
                    (self.page.chosen == Some(id), point.pinned, id)
                };
                near.total_cmp(far)
                    .then_with(|| rank(*b, other).cmp(&rank(*a, one)))
            })
            .map(|(_, id, point)| (id, point))
    }

    /// Find the reading under a pixel, as far as that layer shows. The one that was painted
    /// last lies on top.
    fn reading(&self, pixel: Vec2) -> Option<&Reading> {
        let frame = self.page.frame.filter(|_| self.page.readings)?;
        self.chart.readings.iter().rev().find(|it| {
            Easel::covers(frame.pixel(it.pos.as_dvec2() + 0.5), pixel)
        })
    }
}

impl MapPage {
    /// The width of the list beside the map.
    const LIST: f32 = 236.;
    const TEXT: f32 = 14.;
    /// The pointer may shake so many pixels during a click.
    const SHAKE: f32 = 4.;

    /// Install the page next to the handbook, which works the same way.
    pub(super) fn install(app: &mut App) {
        app.add_systems(
            PreUpdate,
            Self::open
                .after(Input::update)
                .run_if(in_state(ClientState::Playing))
                .run_if(in_state(MenuScreen::None))
                .run_if(Chart::exists),
        )
        .add_systems(OnEnter(MenuScreen::Map), Self::unfold)
        .add_systems(
            Update,
            (
                (MarkEditor::keys, MarkEditor::hold_focus).chain(),
                (
                    Tool::follow,
                    Self::offer,
                    Self::show,
                    Self::list,
                    Self::tell,
                )
                    .chain(),
            )
                .chain()
                .after(ClientSet::Mirror)
                .run_if(in_state(MenuScreen::Map))
                .run_if(Chart::exists),
        );
    }

    /// Open the map where the player is.
    fn open(
        input: Res<'_, Input>,
        motion: Res<'_, Motion>,
        mut page: ResMut<'_, Self>,
        mut screen: ResMut<'_, NextState<MenuScreen>>,
    ) {
        if input.just_pressed(Action::OpenMap) {
            tracing::info!("opening the map");
            page.center = motion.pose.position.xz();
            page.full = false;
            screen.set(MenuScreen::Map);
        }
    }

    /// Lay out the frame, the buttons, the empty picture and the empty list.
    fn unfold(
        mut commands: Commands<'_, '_>,
        page: Res<'_, Self>,
        art: Res<'_, MapArt>,
        font: Res<'_, UiFont>,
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
                    page.main(panel, &art, &font);
                    Self::side(panel, &font);
                });
            });
    }

    /// Put the buttons above the map.
    fn main(
        &self,
        panel: &mut ChildSpawnerCommands<'_>,
        art: &MapArt,
        font: &UiFont,
    ) {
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
                            font.at(UiFont::DETAIL),
                            TextLayout::no_wrap(),
                            Pickable::IGNORE,
                        ));
                    })
                    .insert(tool.style(self))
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
                    Plotter::spawn(area, art)
                        .insert((Sheet, RelativeCursorPosition::default()))
                        .observe(Self::press)
                        .observe(Self::drag)
                        .observe(Self::scroll)
                        .observe(Self::click);
                    Self::notes(area, font);
                });
        });
    }

    /// Add the lines of text over the map.
    fn notes(area: &mut ChildSpawnerCommands<'_>, font: &UiFont) {
        let place = Node {
            position_type: PositionType::Absolute,
            padding: UiRect::axes(px(8), px(4)),
            ..default()
        };
        area.spawn((
            Caption,
            Text::default(),
            font.at(Self::TEXT),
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
    fn side(panel: &mut ChildSpawnerCommands<'_>, font: &UiFont) {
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
                    font.at(UiFont::BODY),
                    TextColor(palette::GOLD),
                    Node {
                        flex_shrink: 0.,
                        ..default()
                    },
                ));
                side.spawn((
                    LocalizedText::from("map.help"),
                    font.at(12.),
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

    /// Paint whatever has changed since the last frame.
    fn show(
        mut page: ResMut<'_, Self>,
        sheet: Single<'_, '_, (Entity, &ComputedNode), With<Sheet>>,
        mut plotter: Plotter<'_, '_>,
    ) {
        let (canvas, node) = *sheet;
        let size = node.size() * node.inverse_scale_factor();
        // The first layout comes after this system.
        if size.min_element() < 1. {
            return;
        }
        let frame =
            Frame::around(page.center, size.round().as_uvec2(), page.zoom);
        // Only a real change may count as one.
        page.bypass_change_detection().frame = Some(frame);
        let layers = page.layers(&plotter.chart);
        plotter.show(canvas, frame, layers);
    }

    /// Add the readings to the other layers, if they show.
    pub(super) fn layers(&self, chart: &Chart) -> Layers {
        let place = |ore: &String| chart.ores.iter().position(|it| it == ore);
        let ore = self.ore.as_ref().and_then(place);
        let choice = ore.map_or(OreChoice::Richest, OreChoice::One);
        Layers {
            readings: self.readings.then_some(choice),
            ..self.layers
        }
    }

    /// Offer one button for each ore that any reading knows, and explain the colors.
    fn offer(
        mut commands: Commands<'_, '_>,
        (mut page, chart): (ResMut<'_, Self>, Res<'_, Chart>),
        font: Res<'_, UiFont>,
        bar: Single<'_, '_, (Entity, &mut OreBar, &mut Visibility)>,
    ) {
        let (bar, mut shown, mut visibility) = bar.into_inner();
        visibility.set_if_neq(Visibility::shown(page.readings));
        if !page.readings {
            return;
        }
        // A new reading can take the last sign of an ore away.
        if page
            .ore
            .as_ref()
            .is_some_and(|ore| !chart.ores.contains(ore))
        {
            page.ore = None;
        }
        let ores = (!chart.readings.is_empty()).then_some(&chart.ores);
        // This runs in every frame, so the names are only copied after a change.
        let old = shown.0.as_ref();
        if old
            .is_some_and(|(all, one)| all.as_ref() == ores && *one == page.ore)
        {
            return;
        }
        shown.0 = Some((ores.cloned(), page.ore.clone()));
        commands
            .entity(bar)
            .despawn_children()
            .with_children(|bar| {
                let Some(ores) = ores else {
                    Self::remark(bar, &font, "map.no_readings", palette::TEXT);
                    return;
                };
                let all =
                    std::iter::once(None).chain(ores.iter().cloned().map(Some));
                for ore in all {
                    Self::choice(bar, &font, OreButton(ore), &page.ore);
                }
                for (key, color) in
                    Prospecting::LEVELS.into_iter().zip(OreChoice::RAMP)
                {
                    let [red, green, blue] = color;
                    Self::remark(
                        bar,
                        &font,
                        key,
                        Color::srgb_u8(red, green, blue),
                    );
                }
            });
    }

    /// Add a short text with a color of its own.
    fn remark(
        bar: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        key: &'static str,
        color: Color,
    ) {
        // Dark colors need an edge to show at all.
        bar.spawn((
            Pickable::IGNORE,
            BackgroundColor(palette::HUD.with_alpha(0.8)),
            Node {
                align_items: AlignItems::Center,
                column_gap: px(5),
                padding: UiRect::axes(px(6), px(4)),
                ..default()
            },
        ))
        .with_children(|remark| {
            if color != palette::TEXT {
                remark.spawn((
                    BackgroundColor(color),
                    BorderColor::all(palette::EDGE),
                    Node {
                        width: px(11),
                        height: px(11),
                        border: UiRect::all(px(1)),
                        ..default()
                    },
                ));
            }
            remark.spawn((LocalizedText::from(key), font.at(Self::TEXT)));
        });
    }

    /// Add the button for one ore, or the one for the richest of each place.
    fn choice(
        bar: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        ore: OreButton,
        chosen: &Option<String>,
    ) {
        let node = Node {
            height: px(26),
            padding: UiRect::horizontal(px(8)),
            align_items: AlignItems::Center,
            border: UiRect::all(px(1)),
            ..default()
        };
        let label = match &ore.0 {
            None => LocalizedText::from("map.richest"),
            Some(ore) => LocalizedText::from(Cow::Owned(format!("ore.{ore}"))),
        };
        let style = if ore.0 == *chosen {
            Style::Selected
        } else {
            Style::Normal
        };
        Style::button(bar, ore, true, node, |button| {
            button.spawn((
                label,
                font.at(Self::TEXT),
                TextLayout::no_wrap(),
                Pickable::IGNORE,
            ));
        })
        .insert(style)
        .observe(OreButton::press);
    }

    /// Keep one row for every waypoint.
    fn list(
        mut commands: Commands<'_, '_>,
        (mut page, chart): (ResMut<'_, Self>, Res<'_, Chart>),
        motion: Res<'_, Motion>,
        (art, font, locale): (Res<'_, MapArt>, Res<'_, UiFont>, Locale<'_>),
        roster: Single<'_, '_, (Entity, &mut Roster)>,
        mut tally: Single<'_, '_, &mut LocalizedText, With<Tally>>,
    ) {
        let (list, mut roster) = roster.into_inner();
        let here = BlockPos::from(motion.pose.position).0.xz();
        let shown = roster.0.as_ref();
        if shown.is_some_and(|(points, from)| {
            *points == chart.points && *from == here
        }) {
            return;
        }
        roster.0 = Some((chart.points.clone(), here));
        // A new waypoint can get the number of one that is gone.
        if let Some(id) = page.chosen
            && chart.points.iter().all(|(other, _)| other != id)
        {
            page.chosen = None;
        }
        **tally = LocalizedText::from("map.count")
            .with("count", chart.points.iter().count().to_string())
            .with("most", Waypoints::MAX.to_string());
        let mut list = commands.entity(list);
        list.despawn_children().with_children(|list| {
            for (id, point) in chart.points.iter() {
                let distance = Plotter::distance(&locale, here, point);
                Self::row(list, (id, point), distance, (&art, &font));
            }
        });
    }

    /// Add one waypoint, which a click brings into the middle of the map.
    fn row(
        list: &mut ChildSpawnerCommands<'_>,
        (id, point): (u32, &Waypoint),
        distance: String,
        (art, font): (&MapArt, &UiFont),
    ) {
        let node = Node {
            height: px(28),
            flex_shrink: 0.,
            align_items: AlignItems::Center,
            column_gap: px(6),
            padding: UiRect::horizontal(px(6)),
            border: UiRect::all(px(1)),
            ..default()
        };
        let place = point.pos.as_dvec2() + 0.5;
        Style::button(list, (), true, node, |row| {
            row.spawn((
                art.icon(point.icon),
                Pickable::IGNORE,
                Embedded::beside_text(),
            ));
            // A long name ends at the distance.
            let name = Node {
                flex_grow: 1.,
                flex_basis: px(0),
                min_width: px(0),
                overflow: Overflow::clip_x(),
                ..default()
            };
            row.spawn((name, Pickable::IGNORE)).with_children(|name| {
                let look = (
                    font.at(Self::TEXT),
                    TextLayout::no_wrap(),
                    Pickable::IGNORE,
                );
                if point.name.as_str().is_empty() {
                    let label = MapArt::label(point.icon);
                    name.spawn((LocalizedText::from(label), look));
                } else {
                    name.spawn((Text::new(point.name.as_str()), look));
                }
            });
            row.spawn((
                Text(distance),
                font.at(12.),
                TextColor(palette::MUTED),
                TextLayout::no_wrap(),
                Pickable::IGNORE,
                Node {
                    flex_shrink: 0.,
                    ..default()
                },
            ));
        })
        .observe(
            move |_: On<'_, '_, Activate>, mut page: ResMut<'_, Self>| {
                page.center = place;
                page.chosen = Some(id);
            },
        );
    }

    /// Say what the pointer is on, or where the player is.
    fn tell(
        aim: Aim<'_, '_>,
        motion: Res<'_, Motion>,
        locale: Locale<'_>,
        caption: Single<'_, '_, (&mut Text, &mut Visibility), With<Caption>>,
    ) {
        let pixel = aim.pixel();
        let mark = pixel.and_then(|pixel| aim.mark(pixel));
        let here = motion.pose.position.xz();
        let words = if aim.page.full {
            locale.text("map.full").to_owned()
        } else if let Some((_, point)) = mark {
            let name = match point.name.as_str() {
                "" => locale.text(MapArt::label(point.icon)),
                name => name,
            };
            let here = here.floor().as_ivec2();
            let distance = Plotter::distance(&locale, here, point);
            format!("{name}  {distance}")
        } else if let Some(reading) = pixel.and_then(|it| aim.reading(it)) {
            let signs = reading.signs.iter();
            let signs: Vec<_> =
                signs.map(|it| Prospecting::sign(&locale, it)).collect();
            if signs.is_empty() {
                locale.text("prospect.none").to_owned()
            } else {
                signs.join("\n")
            }
        } else if aim.chart.tells_places() {
            let place = pixel.zip(aim.page.frame);
            let place = place.map_or(here, |(pixel, frame)| frame.place(pixel));
            let [x, z] = place.floor().as_ivec2().to_array();
            let place = [("x", x.to_string()), ("z", z.to_string())];
            locale.format("map.place", &place)
        } else {
            String::new()
        };
        let (mut text, mut visibility) = caption.into_inner();
        visibility.set_if_neq(Visibility::shown(!words.is_empty()));
        text.set_if_neq(Text(words));
    }

    /// Begin a new click.
    fn press(_: On<'_, '_, PointerPress>, mut page: ResMut<'_, Self>) {
        page.dragged = false;
        page.full = false;
    }

    /// Move the land along with the pointer.
    fn drag(
        event: On<'_, '_, PointerDrag>,
        mut page: ResMut<'_, Self>,
        scale: Res<'_, UiScale>,
        bounds: Res<'_, WorldBounds>,
    ) {
        if event.button != PointerButton::Primary {
            return;
        }
        // The events count the pixels of the window.
        page.dragged |= event.distance.length() / scale.0 > Self::SHAKE;
        let Some(frame) = page.frame else {
            return;
        };
        let moved =
            frame.place(Vec2::ZERO) - frame.place(event.delta / scale.0);
        page.center = Self::confine(page.center + moved, &bounds);
    }

    /// Step closer to the place under the pointer, or away from it.
    fn scroll(
        event: On<'_, '_, PointerScroll>,
        mut aim: Aim<'_, '_>,
        bounds: Res<'_, WorldBounds>,
    ) {
        let pixel = aim.pixel();
        let page = &mut *aim.page;
        let (Some(frame), Some(pixel), Some((key, notches))) =
            (page.frame, pixel, page.wheel.turn(event.unit, event.y))
        else {
            return;
        };
        let steps = i32::from(notches);
        let closer = key == Key::WheelUp;
        page.zoom = page.zoom.step(if closer { steps } else { -steps });
        // Find out where the pointer would lead now, and take that back.
        let place = frame.place(pixel);
        let next = frame.zoomed(page.center, page.zoom);
        page.center =
            Self::confine(page.center + place - next.place(pixel), &bounds);
        page.frame = Some(frame.zoomed(page.center, page.zoom));
    }

    /// Stay within the world, beyond which there is nothing to see.
    fn confine(center: DVec2, bounds: &WorldBounds) -> DVec2 {
        let wall = DVec2::splat(f64::from(bounds.border.0));
        center.clamp(-wall, wall)
    }

    /// Edit the waypoint under the pointer, or make a new one with the other button.
    fn click(
        event: On<'_, '_, PointerClick>,
        mut commands: Commands<'_, '_>,
        mut aim: Aim<'_, '_>,
        bounds: Res<'_, WorldBounds>,
        (art, font): (Res<'_, MapArt>, Res<'_, UiFont>),
    ) {
        let (Some(pixel), Some(frame)) = (aim.pixel(), aim.page.frame) else {
            return;
        };
        if aim.page.dragged || event.button == PointerButton::Middle {
            return;
        }
        if let Some((id, point)) = aim.mark(pixel) {
            MarkEditor::open(
                &mut commands,
                (&art, &font),
                Some(id),
                point.clone(),
            );
            return;
        }
        let pos = frame.place(pixel).floor().as_ivec2();
        let inside = BlockPos(IVec3::new(pos.x, 0, pos.y));
        if event.button != PointerButton::Secondary
            || !bounds.border.contains_block(inside)
        {
            return;
        }
        if aim.chart.points.iter().count() >= Waypoints::MAX {
            aim.page.full = true;
            return;
        }
        // Whoever sets a waypoint wants to see it.
        aim.page.layers.marks = true;
        let point = Waypoint::builder().pos(pos).build();
        MarkEditor::open(&mut commands, (&art, &font), None, point);
    }
}
