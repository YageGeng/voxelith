//! Draw one page into the right column.
use bevy::{prelude::*, text::LineHeight, ui_widgets::Button};
use typed_builder::TypedBuilder;
use voxelith_core::{Deeds, Feat, GuideText, ItemId, Page, Way};

use super::{GoalIcons, Link, Skin, book::Book, scribe::Scribe};
use crate::{
    ClientAssets,
    i18n::LocalizedText,
    shafts::Diagnosis,
    ui::{ItemIcons, Slot, UiFont, palette},
};

/// Everything that a page shows something of.
#[derive(TypedBuilder)]
pub(super) struct Sheet<'a> {
    scribe: Scribe<'a>,
    book: &'a Book,
    assets: &'a ClientAssets,
    icons: &'a ItemIcons,
    goals: &'a GoalIcons,
    font: &'a UiFont,
    deeds: &'a Deeds,
    /// Whether this world has a map to set waypoints on.
    mapped: bool,
    /// Whether prospecting picks can count the ore nearby.
    nodes: bool,
    /// Whether mills need any care.
    wears: bool,
    /// What is wrong with the shafts nearby.
    diagnosis: &'a Diagnosis,
}

/// The uses of an item, whose list still grows so that no long page stops the game.
#[derive(Component)]
pub(super) struct Unfinished {
    item: ItemId,
    /// How many of them the page has so far.
    shown: usize,
}

impl Unfinished {
    /// More than one screen holds.
    const STEP: usize = 10;

    /// List what is still missing.
    fn rest<'a>(&self, book: &'a Book) -> impl Iterator<Item = &'a Way> {
        book.ways.uses(self.item).skip(self.shown)
    }

    /// Tell whether nothing is missing any more.
    pub(super) fn is_done(&self, book: &Book) -> bool {
        self.rest(book).next().is_none()
    }
}

impl Sheet<'_> {
    const TITLE: f32 = 24.;
    const HEADING: f32 = 17.;
    pub(super) const BODY: f32 = 16.;
    pub(super) const DETAIL: f32 = 14.;
    const SMALL: f32 = 12.;
    /// Tables stay this narrow, so that the eye keeps to one row.
    const TABLE: f32 = 588.;
    const TEXT: Color = Color::srgb_u8(0xE8, 0xEC, 0xEE);
    const LINK: Color = Color::srgb_u8(0xE2, 0xB9, 0x6E);
    /// The space between two parts of a page.
    pub(super) const ROWS: f32 = 6.;
    /// The space between two ways to get an item.
    const GAP: f32 = 10.;
    /// Captions narrower than this move below their cells.
    const CAPTION: f32 = 170.;

    /// Fill the empty column.
    pub(super) fn draw(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        page: Page,
    ) {
        match page {
            Page::Item(id) => self.item(parent, id),
            Page::Guide(index) => self.guide(parent, index),
        }
    }

    /// Write one block of text that wraps in the column.
    fn line(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        text: impl Bundle,
        (size, color): (f32, Color),
    ) {
        parent.spawn((
            text,
            self.font.at(size),
            LineHeight::RelativeToFont(1.45),
            TextColor(color),
        ));
    }

    /// Set a heading apart from the text above it.
    fn heading(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        text: impl Bundle,
    ) {
        let node = Node {
            margin: UiRect::top(px(Self::GAP)),
            flex_shrink: 0.,
            ..default()
        };
        parent.spawn(node).with_children(|line| {
            self.line(line, text, (Self::HEADING, palette::GOLD));
        });
    }

    /// Show a guide with its goals and its picture between the introduction and the steps.
    fn guide(&self, parent: &mut ChildSpawnerCommands<'_>, index: usize) {
        let Some((guide, text)) = self
            .scribe
            .content
            .handbook
            .guides
            .get(index)
            .zip(self.book.texts.get(index).and_then(Option::as_ref))
        else {
            return;
        };
        let style = (Self::TITLE, palette::GOLD);
        self.line(parent, Text::new(&text.title), style);
        let start = text.body.iter().position(|line| line.heading);
        let (intro, rest) =
            text.body.split_at(start.unwrap_or(text.body.len()));
        let body = (Self::BODY, Self::TEXT);
        for paragraph in intro {
            self.line(parent, Text::new(&paragraph.text), body);
        }
        if guide.diagnosis {
            self.heading(parent, LocalizedText::from("diagnosis.title"));
            let Scribe { content, words, .. } = self.scribe;
            for (line, text) in
                self.diagnosis.lines(content, words).into_iter().enumerate()
            {
                // The numbers of the network come before what is wrong with it.
                let color = if line == 0 {
                    palette::MUTED
                } else {
                    Self::LINK
                };
                self.line(parent, Text::new(text), (Self::BODY, color));
            }
        }
        if !guide.goals.is_empty() {
            parent
                .spawn(Node {
                    flex_direction: FlexDirection::Column,
                    flex_shrink: 0.,
                    margin: UiRect::vertical(px(8)),
                    ..default()
                })
                .with_children(|list| {
                    for (goal, text) in guide.goals.iter().zip(&text.goals) {
                        // Nobody could ever reach this one.
                        let vain = match goal.feat {
                            Some(Feat::Mark) => !self.mapped,
                            Some(Feat::Probe) => !self.nodes,
                            Some(Feat::Tend) => !self.wears,
                            _ => false,
                        };
                        if vain {
                            continue;
                        }
                        self.goal(list, goal.is_met(self.deeds), text);
                    }
                });
        }
        let picture = guide.image.as_ref();
        if let Some((image, size)) =
            picture.and_then(|path| self.assets.pictures.get(path))
        {
            parent.spawn((
                ImageNode::new(image.clone()),
                Node {
                    width: px(size.x),
                    // A narrow window shrinks both sides alike.
                    max_width: percent(100),
                    aspect_ratio: Some(size.x / size.y),
                    flex_shrink: 0.,
                    margin: UiRect::vertical(px(6)),
                    ..default()
                },
            ));
        }
        for paragraph in rest {
            if paragraph.heading {
                self.heading(parent, Text::new(&paragraph.text));
            } else {
                self.line(parent, Text::new(&paragraph.text), body);
            }
        }
        self.table(parent, &text.table);
        let items = &self.scribe.content.items;
        // The long list of creative blocks would bury everything else.
        let about: Vec<_> = guide
            .about
            .iter()
            .filter_map(|code| items.id(code))
            .filter(|&id| {
                items.def(id).is_some_and(|def| !items.is_creative(def))
            })
            .collect();
        if !about.is_empty() {
            self.heading(parent, LocalizedText::from("handbook.about"));
            parent.spawn(Self::wrap(Slot::GAP)).with_children(|row| {
                for id in about {
                    self.cell(row, Some(id), "");
                }
            });
        }
        self.links(parent, &self.book.mentions(text));
    }

    /// Compare numbers in rows with stripes, below a row of headings.
    fn table(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        rows: &[Vec<String>],
    ) {
        if rows.is_empty() {
            return;
        }
        let table = Node {
            flex_direction: FlexDirection::Column,
            max_width: px(Self::TABLE),
            flex_shrink: 0.,
            margin: UiRect::vertical(px(6)),
            ..default()
        };
        parent.spawn(table).with_children(|table| {
            for (index, cells) in rows.iter().enumerate() {
                let head = index == 0;
                let shade = if head {
                    0.05
                } else {
                    0.035 * (index % 2) as f32
                };
                let node = Node {
                    min_height: px(24),
                    border: UiRect::bottom(px(1)),
                    ..default()
                };
                let edge = if head { 1. } else { 0.22 };
                table
                    .spawn((
                        node,
                        BackgroundColor(Color::WHITE.with_alpha(shade)),
                        BorderColor::all(palette::EDGE.with_alpha(edge)),
                    ))
                    .with_children(|row| self.cells(row, cells, head));
            }
        });
    }

    /// Fill one row of a table. A narrow window makes all columns narrower alike.
    fn cells(
        &self,
        row: &mut ChildSpawnerCommands<'_>,
        cells: &[String],
        head: bool,
    ) {
        for (column, text) in cells.iter().enumerate() {
            // Names need twice the space of numbers.
            let grow = if column == 0 { 2. } else { 1. };
            // A line parts how far a food goes from how long it keeps.
            let line = f32::from(u8::from(column == GuideText::STORES));
            let node = Node {
                flex_grow: grow,
                flex_basis: px(0),
                min_width: px(0),
                align_items: AlignItems::Center,
                justify_content: if column == 0 {
                    JustifyContent::Start
                } else {
                    JustifyContent::End
                },
                padding: UiRect::axes(px(5), px(2)),
                border: UiRect::left(px(line)),
                ..default()
            };
            let color = if head {
                palette::GOLD
            } else if text == GuideText::NOTHING {
                palette::MUTED
            } else {
                Self::TEXT
            };
            row.spawn((node, BorderColor::all(palette::EDGE.with_alpha(0.55))))
                .with_child((
                    Text::new(text),
                    self.font.at(Self::SMALL),
                    TextColor(color),
                ));
        }
    }

    /// Tick off one goal, or leave its box empty.
    fn goal(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        met: bool,
        text: &str,
    ) {
        parent
            .spawn(Node {
                min_height: px(28),
                align_items: AlignItems::Center,
                column_gap: px(8),
                ..default()
            })
            .with_children(|row| {
                let icon = if met {
                    &self.goals.done
                } else {
                    &self.goals.open
                };
                row.spawn((
                    ImageNode::new(icon.clone()),
                    Node {
                        width: px(16),
                        height: px(16),
                        flex_shrink: 0.,
                        ..default()
                    },
                ));
                let color = if met { palette::MUTED } else { Self::TEXT };
                self.line(row, Text::new(text), (Self::BODY, color));
            });
    }

    /// Show what an item is, where it comes from and what it is for.
    fn item(&self, parent: &mut ChildSpawnerCommands<'_>, id: ItemId) {
        let Scribe { content, .. } = self.scribe;
        let Some(def) = content.items.def(id) else {
            return;
        };
        let head = Node {
            align_items: AlignItems::Center,
            column_gap: px(12),
            flex_shrink: 0.,
            ..default()
        };
        parent.spawn(head).with_children(|row| {
            self.cell(row, Some(id), "");
            let title = Text::new(self.scribe.item(id));
            self.line(row, title, (Self::TITLE, palette::GOLD));
        });
        let body = (Self::BODY, Self::TEXT);
        for fact in self.scribe.facts(id) {
            self.line(parent, Text::new(fact), body);
        }
        self.heading(parent, LocalizedText::from("handbook.sources"));
        if content.items.is_creative(def) {
            let only = LocalizedText::from("handbook.creative");
            self.line(parent, only, body);
        }
        // These are few, and later ones would push away what the reader looks at below them.
        for way in self.book.ways.sources(id) {
            self.way(parent, way);
        }
        self.heading(parent, LocalizedText::from("handbook.uses"));
        if self.book.ways.uses(id).next().is_none() {
            let idle = Text::new(self.scribe.idle(id));
            self.line(parent, idle, body);
        } else {
            self.uses(parent, id);
        }
        let about = [def.code.clone()].into();
        let related: Vec<_> = content.handbook.related(&about).collect();
        self.links(parent, &related);
    }

    /// Begin the list of ways that start from an item. What is beyond the first screen follows
    /// in later frames.
    fn uses(&self, parent: &mut ChildSpawnerCommands<'_>, item: ItemId) {
        let mut list = Unfinished { item, shown: 0 };
        let node = Node {
            flex_direction: FlexDirection::Column,
            row_gap: px(Self::ROWS),
            flex_shrink: 0.,
            ..default()
        };
        let mut rows = parent.spawn(node);
        rows.with_children(|rows| self.go_on(rows, &mut list));
        if !list.is_done(self.book) {
            rows.insert(list);
        }
    }

    /// Add the next few ways to a list.
    pub(super) fn go_on(
        &self,
        rows: &mut ChildSpawnerCommands<'_>,
        list: &mut Unfinished,
    ) {
        for way in list.rest(self.book).take(Unfinished::STEP) {
            self.way(rows, way);
        }
        list.shown += Unfinished::STEP;
    }

    /// Lead to other guides.
    fn links(&self, parent: &mut ChildSpawnerCommands<'_>, guides: &[usize]) {
        let texts = guides.iter().filter_map(|&index| {
            Some((index, self.book.texts.get(index)?.as_ref()?))
        });
        let mut texts = texts.peekable();
        if texts.peek().is_none() {
            return;
        }
        self.heading(parent, LocalizedText::from("handbook.guides"));
        parent.spawn(Self::wrap(18.)).with_children(|row| {
            for (index, text) in texts {
                row.spawn((
                    Button,
                    Link(Page::Guide(index)),
                    Skin::Word,
                    Node {
                        border: UiRect::bottom(px(1)),
                        ..default()
                    },
                ))
                .with_children(|link| {
                    link.spawn((
                        Text::new(&text.title),
                        self.font.at(Self::BODY),
                        TextColor(Self::LINK),
                        Pickable::IGNORE,
                    ));
                });
            }
        });
    }

    /// Line things up, and go on below when the column is full.
    fn wrap(gap: f32) -> Node {
        Node {
            flex_wrap: FlexWrap::Wrap,
            align_items: AlignItems::Center,
            column_gap: px(gap),
            row_gap: px(Slot::GAP),
            flex_shrink: 0.,
            ..default()
        }
    }

    /// Draw one way with a cell for everything that goes in and comes out.
    fn way(&self, parent: &mut ChildSpawnerCommands<'_>, way: &Way) {
        let caption = self.scribe.way(way);
        let node = Node {
            margin: UiRect::bottom(px(Self::GAP - Slot::GAP)),
            ..Self::wrap(Self::GAP)
        };
        parent.spawn(node).with_children(|row| {
            if !way.inputs.is_empty() {
                let width = way.width.min(way.inputs.len());
                row.spawn(Node {
                    display: Display::Grid,
                    grid_template_columns: RepeatedGridTrack::px(
                        i32::try_from(width).unwrap_or(1),
                        Slot::SIZE,
                    ),
                    column_gap: px(Slot::GAP),
                    row_gap: px(Slot::GAP),
                    flex_shrink: 0.,
                    ..default()
                })
                .with_children(|grid| {
                    for input in &way.inputs {
                        let item = input
                            .and_then(|input| self.scribe.example(input.item));
                        let count = input
                            .map(|input| Scribe::amount(way, input.count))
                            .filter(|count| count != "1");
                        self.cell(grid, item, &count.unwrap_or_default());
                    }
                });
            }
            if let Some((item, count)) = &way.output {
                if !way.inputs.is_empty() {
                    let arrow = Text::new("→");
                    self.line(row, arrow, (20., palette::MUTED));
                }
                let count = Scribe::range(count);
                let count = if count == "1" { "" } else { &count };
                self.cell(row, Some(*item), count);
            }
            row.spawn(Node {
                flex_direction: FlexDirection::Column,
                flex_grow: 1.,
                flex_basis: px(Self::CAPTION),
                min_width: px(0),
                ..default()
            })
            .with_children(|text| {
                let action = Text::new(caption.action);
                self.line(text, action, (Self::BODY, Self::TEXT));
                for detail in caption.details {
                    let style = (Self::DETAIL, palette::MUTED);
                    self.line(text, Text::new(detail), style);
                }
            });
        });
    }

    /// Draw one cell. A click on its item leads to the page about it.
    fn cell(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        item: Option<ItemId>,
        count: &str,
    ) {
        let mut cell = parent.spawn((
            Skin::Cell,
            Node {
                width: px(Slot::SIZE),
                height: px(Slot::SIZE),
                flex_shrink: 0.,
                border: UiRect::all(px(1)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
        ));
        let Some(item) = item else {
            return;
        };
        cell.insert((Button, Link(Page::Item(item))));
        cell.with_children(|cell| {
            if let Some(icon) = self.icons.get(item) {
                cell.spawn((
                    icon.clone(),
                    Pickable::IGNORE,
                    Node {
                        width: px(32),
                        height: px(32),
                        ..default()
                    },
                ));
            }
            if !count.is_empty() {
                cell.spawn((
                    Text::new(count),
                    self.font.at(Self::DETAIL),
                    TextShadow::default(),
                    Pickable::IGNORE,
                    BackgroundColor(Color::srgba(0., 0., 0., 0.65)),
                    Node {
                        position_type: PositionType::Absolute,
                        bottom: px(0),
                        right: px(0),
                        padding: UiRect::horizontal(px(2)),
                        ..default()
                    },
                ));
            }
        });
    }
}
