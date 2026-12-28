//! The handbook inside the game: a page for every item, and the guides of the packs.
//!
//! Nothing here runs while it is closed, apart from looking for the key that opens it.
mod book;
mod page;
mod scribe;

use std::time::Instant;

use bevy::{
    ecs::system::SystemParam,
    input_focus::{
        InputFocus,
        tab_navigation::{TabGroup, TabIndex},
    },
    picking::hover::Hovered,
    prelude::*,
    text::{EditableText, TextEditChange},
    ui::{InteractionDisabled, RelativeCursorPosition},
    ui_widgets::{Activate, Button, ScrollArea},
};
use voxelith_core::{Deeds, Page};
use voxelith_protocol::Progress;

pub(crate) use book::Book;
use book::Press;
use page::Sheet;
use scribe::Scribe;

use crate::{
    ClientAssets, ClientContent, ClientSet, ClientState, InventoryScreen,
    MenuScreen, Motion,
    chunks::TerrainQuery,
    climate::ClientClimate,
    i18n::{Lang, Locale, LocalizedText, Words},
    input::{Action, Input, Keymap},
    interaction::Pointer,
    session::SessionResources,
    ui::{
        Displayed, Embedded, ItemIcons, ScrollTrack, Shown, Style, UiFont,
        palette,
    },
};

pub(crate) struct HandbookPlugin;

impl Plugin for HandbookPlugin {
    /// Draw a page before the layout of the frame in which it was opened.
    fn build(&self, app: &mut App) {
        app.session_resource::<Reader>()
            .session_resource::<Achieved>()
            .session_resource::<GoalIcons>()
            .add_systems(
                PreUpdate,
                Reader::open
                    .after(Input::update)
                    .run_if(in_state(ClientState::Playing))
                    .run_if(in_state(MenuScreen::None)),
            )
            .add_systems(OnEnter(MenuScreen::Handbook), Reader::unfold)
            .add_systems(
                Update,
                (
                    // The first record arrives before the game is playing, so no phase of the
                    // game may own this. A condition on the message would swallow it as well,
                    // since every condition runs, whatever the others say.
                    Achieved::follow
                        .before(Reader::turn)
                        .run_if(resource_exists::<Achieved>),
                    (
                        Reader::turn.run_if(
                            resource_exists_and_changed::<Reader>.or_else(
                                resource_exists_and_changed::<Achieved>,
                            ),
                        ),
                        BackButton::follow
                            .run_if(resource_exists_and_changed::<Reader>),
                        SearchBox::show,
                        Skin::paint,
                    )
                        .chain()
                        .after(ClientSet::Mirror)
                        .run_if(in_state(MenuScreen::Handbook)),
                ),
            )
            .add_observer(Link::follow);
    }
}

/// What the server has written down about the player.
#[derive(Resource, Default)]
struct Achieved(Deeds);

impl Achieved {
    /// Take over the latest record.
    fn follow(
        mut achieved: ResMut<'_, Self>,
        mut news: MessageReader<'_, '_, Progress>,
    ) {
        if let Some(Progress(deeds)) = news.read().last() {
            achieved.0 = deeds.clone();
        }
    }
}

/// The boxes in front of the goals.
#[derive(Resource)]
struct GoalIcons {
    open: Handle<Image>,
    done: Handle<Image>,
}

impl FromWorld for GoalIcons {
    /// Upload both once for each session.
    fn from_world(world: &mut World) -> Self {
        let mut images = world.resource_mut::<Assets<Image>>();
        let open = include_bytes!("../../../../assets/ui/goal_open.png");
        let done = include_bytes!("../../../../assets/ui/goal_done.png");
        Self {
            open: Embedded(open).load(&mut images),
            done: Embedded(done).load(&mut images),
        }
    }
}

/// Leads to another page.
#[derive(Component, Clone, Copy)]
struct Link(Page);

impl Link {
    /// Open the page behind a list entry, an item or the name of a guide.
    fn follow(
        event: On<'_, '_, Activate>,
        links: Query<'_, '_, &Self>,
        // Buttons outside a session arrive here as well.
        reader: Option<ResMut<'_, Reader>>,
        focus: Option<ResMut<'_, InputFocus>>,
    ) {
        let (Ok(&Self(page)), Some(mut reader)) =
            (links.get(event.entity), reader)
        else {
            return;
        };
        // The keys close the handbook again instead of writing into the search box.
        if let Some(mut focus) = focus {
            focus.clear();
        }
        reader.visit(page);
    }
}

/// How a part of the handbook answers the pointer.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
#[require(Hovered, BackgroundColor, BorderColor)]
enum Skin {
    Row {
        selected: bool,
    },
    Cell,
    /// A link inside the text.
    Word,
}

/// Only what has changed needs new colors.
type Repaint = Or<(Changed<Skin>, Changed<Hovered>)>;

impl Skin {
    /// Color everything that the pointer or the open page has changed.
    fn paint(
        mut parts: Query<
            '_,
            '_,
            (&Self, &Hovered, &mut BackgroundColor, &mut BorderColor),
            Repaint,
        >,
    ) {
        for (skin, hover, mut fill, mut edge) in &mut parts {
            let (background, border) = match (skin, hover.0) {
                (Self::Row { selected: true }, _) => {
                    (palette::SELECTED, palette::GOLD)
                },
                (Self::Row { .. }, true) => (palette::HOVER, Color::NONE),
                (Self::Row { .. }, false) => (Color::NONE, Color::NONE),
                (Self::Cell, true) => (palette::DARK, Color::WHITE),
                (Self::Cell, false) => (palette::DARK, palette::EDGE),
                (Self::Word, true) => (Color::NONE, palette::GOLD),
                (Self::Word, false) => (Color::NONE, Color::NONE),
            };
            fill.set_if_neq(BackgroundColor(background));
            edge.set_if_neq(BorderColor::all(border));
        }
    }
}

/// The frame around the list and the page.
#[derive(Component)]
struct Panel;

/// The scrolling list on the left, whose children are the entries of the book.
#[derive(Component)]
struct List {
    /// The entries that match the search, in the order in which they are shown.
    order: Vec<usize>,
    query: String,
}

/// The position of a list row among the entries of the book.
#[derive(Component, Clone, Copy)]
struct Row(usize);

impl List {
    const WIDTH: f32 = 270.;
    const PADDING: f32 = 12.;
    const ROW: f32 = 30.;
    const GAP: f32 = 2.;

    /// Show only the matches when the words in the search box change.
    ///
    /// The rows stay the same entities, so typing never rebuilds the list.
    fn search(
        _: On<'_, '_, TextEditChange>,
        mut commands: Commands<'_, '_>,
        text: Single<'_, '_, &EditableText, With<SearchBox>>,
        reader: Res<'_, Reader>,
        list: Single<'_, '_, (Entity, &mut Self, &mut ScrollPosition)>,
        mut rows: Query<'_, '_, (Entity, &Row, &mut Node)>,
    ) {
        let Some(book) = &reader.book else {
            return;
        };
        let (entity, mut list, mut scroll) = list.into_inner();
        // The caret moves through the same event.
        let query = text.value().to_string();
        if list.query == query {
            return;
        }
        list.order = book.search(&query);
        list.query = query;
        let mut found = vec![None; book.entries.len()];
        for (rank, &entry) in list.order.iter().enumerate() {
            if let Some(found) = found.get_mut(entry) {
                *found = Some(rank);
            }
        }
        let mut order = vec![Entity::PLACEHOLDER; list.order.len()];
        for (row, &Row(entry), mut node) in &mut rows {
            let rank = found.get(entry).copied().flatten();
            node.display = if let Some(rank) = rank {
                if let Some(place) = order.get_mut(rank) {
                    *place = row;
                }
                Display::Flex
            } else {
                Display::None
            };
        }
        commands.entity(entity).insert_children(0, &order);
        scroll.y = 0.;
    }

    /// Scroll just far enough to show the row of the open page.
    fn reveal(&self, entry: usize, height: f32, scroll: &mut ScrollPosition) {
        let Some(rank) = self.order.iter().position(|&e| e == entry) else {
            return;
        };
        let top = rank as f32 * (Self::ROW + Self::GAP);
        // A list without a layout is new. Its row then lies a little below the top.
        let height = if height > 0. { height } else { 6. * Self::ROW };
        let bottom = top + Self::ROW - height;
        let place = scroll.y.min(top).max(bottom);
        scroll.y = place;
    }
}

/// The text field above the list.
#[derive(Component)]
struct SearchBox;

/// Tells what the empty field is for.
#[derive(Component)]
struct Placeholder;

impl SearchBox {
    /// Mark the field while it takes the letters, and explain it while it is unused.
    fn show(
        field: Single<
            '_,
            '_,
            (Entity, &EditableText, &mut BorderColor),
            With<Self>,
        >,
        mut hint: Single<'_, '_, &mut Visibility, With<Placeholder>>,
        focus: Option<Res<'_, InputFocus>>,
    ) {
        let (entity, text, mut edge) = field.into_inner();
        let focused = focus.is_some_and(|focus| focus.get() == Some(entity));
        edge.set_if_neq(BorderColor::all(if focused {
            palette::GOLD
        } else {
            palette::EDGE
        }));
        hint.set_if_neq(Visibility::shown(!focused && text.value() == ""));
    }
}

/// Leads back to the last page, as long as there is one.
#[derive(Component)]
struct BackButton;

impl BackButton {
    /// Gray the button and its label out while there is no earlier page.
    fn follow(
        mut commands: Commands<'_, '_>,
        reader: Res<'_, Reader>,
        button: Single<'_, '_, (Entity, &Children), With<Self>>,
        mut labels: Query<'_, '_, &mut TextColor>,
    ) {
        let (button, label) = *button;
        let mut button = commands.entity(button);
        let color = if reader.history.is_empty() {
            button.insert((InteractionDisabled, Style::Disabled));
            palette::MUTED
        } else {
            button.insert(Style::Normal).remove::<InteractionDisabled>();
            Color::WHITE
        };
        let mut labels = labels.iter_many_mut(label);
        while let Some(Ok(mut label)) = labels.fetch_next() {
            label.0 = color;
        }
    }
}

/// The scrolling column on the right, with the page that it shows.
#[derive(Component, Default)]
struct Column(Option<Page>);

/// The open page and the way that led there.
#[derive(Resource, Default)]
struct Reader {
    /// Made when the handbook is first opened, and again in another language.
    book: Option<Book>,
    /// Nothing means the first page, which only the book knows.
    page: Option<Page>,
    history: Vec<Page>,
}

/// What the player looks at in the world or in a bag.
#[derive(SystemParam)]
struct Subject<'w, 's> {
    content: Res<'w, ClientContent>,
    screen: Res<'w, InventoryScreen>,
    slots: Query<'w, 's, (&'static Displayed, &'static RelativeCursorPosition)>,
    motion: Res<'w, Motion>,
    terrain: TerrainQuery<'w>,
}

impl Subject<'_, '_> {
    /// Find its page, or none if there is nothing to tell.
    fn page(&self) -> Option<Page> {
        let content = &self.content.0;
        if self.screen.is_open() {
            let mut slots = self.slots.iter();
            let (shown, _) = slots.find(|(_, pos)| pos.cursor_over())?;
            return Some(Page::Item(shown.0?.item));
        }
        let block = Pointer::aimed(&self.motion, &self.terrain)?;
        content.handbook.page(block, content)
    }
}

/// Everything that goes into the pages, which only an open handbook reads.
#[derive(SystemParam)]
struct Library<'w> {
    content: Res<'w, ClientContent>,
    assets: Res<'w, ClientAssets>,
    icons: Res<'w, ItemIcons>,
    goals: Res<'w, GoalIcons>,
    font: Res<'w, UiFont>,
    locale: Locale<'w>,
    lang: Res<'w, Lang>,
    achieved: Res<'w, Achieved>,
}

impl Reader {
    const WIDTH: f32 = 960.;
    const HEIGHT: f32 = 580.;
    /// The panel sits above the middle, so that the hotbar stays in view below it.
    const RAISED: f32 = 20.;

    /// Go to a page and remember the last one.
    fn visit(&mut self, page: Page) {
        if self.page != Some(page) {
            self.history.extend(self.page.replace(page));
        }
    }

    /// Return to the last page.
    fn back(_: On<'_, '_, Activate>, mut reader: ResMut<'_, Self>) {
        if let Some(page) = reader.history.pop() {
            reader.page = Some(page);
        }
    }

    /// Look up what the player points at when the key goes down.
    fn open(
        input: Res<'_, Input>,
        subject: Subject<'_, '_>,
        mut reader: ResMut<'_, Self>,
        mut screen: ResMut<'_, NextState<MenuScreen>>,
    ) {
        if !input.just_pressed(Action::OpenHandbook) {
            return;
        }
        let page = subject.page();
        tracing::info!("opening the handbook at {page:?}");
        reader.page = page;
        reader.history.clear();
        screen.set(MenuScreen::Handbook);
    }

    /// Lay out the frame and the list. The page follows in the same frame.
    fn unfold(
        mut commands: Commands<'_, '_>,
        mut reader: ResMut<'_, Self>,
        library: Library<'_>,
        keymap: Res<'_, Keymap>,
        climate: Res<'_, ClientClimate>,
    ) {
        let locale = library.locale.code();
        if reader
            .book
            .as_ref()
            .is_none_or(|book| book.locale != locale)
        {
            let start = Instant::now();
            let press = Press::builder()
                .content(&library.content.0)
                .lang(&library.lang.0)
                .keymap(&keymap)
                .locale(&library.locale)
                .calendar(climate.fields.calendar())
                .build();
            let book = Book::from(press);
            tracing::info!(
                "wrote {} pages of the handbook in {locale} within {:.1} ms",
                book.entries.len(),
                start.elapsed().as_secs_f64() * 1000.
            );
            reader.book = Some(book);
        }
        let Self {
            book: Some(book),
            page,
            ..
        } = &mut *reader
        else {
            return;
        };
        // The guide about a block may be one that could not be written.
        *page = page.filter(|page| book.has(*page)).or(book.home);
        commands
            .spawn((
                DespawnOnExit(MenuScreen::Handbook),
                GlobalZIndex(10),
                TabGroup::default(),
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
                    Panel,
                    Node {
                        width: percent(88),
                        max_width: px(Self::WIDTH),
                        height: percent(78),
                        max_height: px(Self::HEIGHT),
                        bottom: px(Self::RAISED),
                        border: UiRect::all(px(2)),
                        ..default()
                    },
                    BorderColor::all(palette::EDGE),
                    BackgroundColor(palette::PANEL),
                ))
                .with_children(|panel| {
                    library.list(panel, book);
                    Library::column(panel);
                });
            });
    }

    /// Replace the page, and mark its row in the list.
    fn turn(
        mut commands: Commands<'_, '_>,
        reader: Res<'_, Self>,
        library: Library<'_>,
        column: Single<'_, '_, (Entity, &mut Column, &mut ScrollPosition)>,
        list: Single<
            '_,
            '_,
            (&List, &ComputedNode, &mut ScrollPosition),
            Without<Column>,
        >,
        mut rows: Query<'_, '_, (&Row, &Link, &mut Skin)>,
    ) {
        let (Some(book), Some(open)) = (&reader.book, reader.page) else {
            return;
        };
        let (entity, mut column, mut scroll) = column.into_inner();
        // News about a goal must not move the text under the eyes of the reader.
        if column.0 != Some(open) {
            column.0 = Some(open);
            scroll.y = 0.;
            let (list, node, mut scroll) = list.into_inner();
            let height = node.size().y * node.inverse_scale_factor;
            for (row, link, mut skin) in &mut rows {
                let selected = link.0 == open;
                skin.set_if_neq(Skin::Row { selected });
                if selected {
                    list.reveal(row.0, height, &mut scroll);
                }
            }
        }
        let scribe = Scribe {
            content: &library.content.0,
            words: Words {
                lang: &library.lang.0,
                code: &book.locale,
            },
        };
        let sheet = Sheet::builder()
            .scribe(scribe)
            .book(book)
            .assets(&library.assets)
            .icons(&library.icons)
            .goals(&library.goals)
            .font(&library.font)
            .deeds(&library.achieved.0)
            .build();
        commands
            .entity(entity)
            .despawn_children()
            .with_children(|page| sheet.draw(page, open));
    }
}

impl Library<'_> {
    /// Put the buttons and the search box above one row for every entry.
    fn list(&self, panel: &mut ChildSpawnerCommands<'_>, book: &Book) {
        panel
            .spawn((
                Node {
                    width: px(List::WIDTH),
                    flex_shrink: 0.,
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(px(List::PADDING)),
                    row_gap: px(8),
                    border: UiRect::right(px(1)),
                    ..default()
                },
                BorderColor::all(palette::EDGE),
                BackgroundColor(palette::DARK),
            ))
            .with_children(|side| {
                side.spawn(Node {
                    column_gap: px(8),
                    flex_shrink: 0.,
                    ..default()
                })
                .with_children(|row| {
                    self.button(row, "handbook.back", BackButton)
                        .observe(Reader::back);
                    if let Some(home) = book.home {
                        self.button(row, "handbook.home", Link(home));
                    }
                });
                self.search(side);
                // The bar must not scroll away with the rows.
                side.spawn(Node {
                    flex_grow: 1.,
                    min_height: px(0),
                    ..default()
                })
                .with_children(|area| self.rows(area, book));
            });
    }

    /// Add one of the small buttons at the top.
    fn button<'a>(
        &self,
        parent: &'a mut ChildSpawnerCommands<'_>,
        label: &'static str,
        purpose: impl Bundle,
    ) -> EntityCommands<'a> {
        let node = Node {
            height: px(28),
            flex_grow: 1.,
            flex_basis: px(0),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            border: UiRect::all(px(1)),
            ..default()
        };
        Style::button(parent, purpose, true, node, |button| {
            button.spawn((
                LocalizedText::from(label),
                self.font.at(Sheet::DETAIL),
                Pickable::IGNORE,
            ));
        })
    }

    /// Add the field for the search with a word on what it does.
    fn search(&self, parent: &mut ChildSpawnerCommands<'_>) {
        let frame = Node {
            flex_shrink: 0.,
            ..default()
        };
        parent.spawn(frame).with_children(|frame| {
            let node = Node {
                height: px(34),
                flex_grow: 1.,
                padding: UiRect::axes(px(8), px(6)),
                ..default()
            };
            frame
                .spawn((
                    SearchBox,
                    TabIndex(0),
                    self.font.editor("", Sheet::BODY, node),
                ))
                .observe(List::search);
            frame.spawn((
                Placeholder,
                Pickable::IGNORE,
                LocalizedText::from("handbook.search"),
                self.font.at(Sheet::BODY),
                TextColor(palette::MUTED.with_alpha(0.6)),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(9),
                    top: px(7),
                    ..default()
                },
            ));
        });
    }

    /// Add all entries once. The search only hides and sorts them.
    fn rows(&self, area: &mut ChildSpawnerCommands<'_>, book: &Book) {
        let list = area
            .spawn((
                List {
                    order: (0..book.entries.len()).collect(),
                    query: String::new(),
                },
                ScrollArea,
                Node {
                    width: percent(100),
                    height: percent(100),
                    flex_direction: FlexDirection::Column,
                    row_gap: px(List::GAP),
                    overflow: Overflow::scroll_y(),
                    ..default()
                },
            ))
            .with_children(|list| {
                for (index, entry) in book.entries.iter().enumerate() {
                    self.row(list, Row(index), entry);
                }
            })
            .id();
        let bar = Node {
            top: px(0),
            bottom: px(0),
            // The bar takes the free edge beside the rows.
            right: px(-9),
            width: px(6),
            ..default()
        };
        ScrollTrack::spawn(area, list, bar);
    }

    /// Add one entry with the picture of its item.
    fn row(
        &self,
        list: &mut ChildSpawnerCommands<'_>,
        row: Row,
        entry: &book::Entry,
    ) {
        let icon = match entry.page {
            Page::Item(id) => Some(id),
            Page::Guide(index) => {
                let guide = self.content.0.handbook.guides.get(index);
                guide.and_then(|guide| self.content.0.items.id(&guide.icon))
            },
        };
        list.spawn((
            Button,
            row,
            Link(entry.page),
            Skin::Row { selected: false },
            Node {
                height: px(List::ROW),
                flex_shrink: 0.,
                align_items: AlignItems::Center,
                column_gap: px(8),
                padding: UiRect::left(px(6)).with_right(px(8)),
                border: UiRect::left(px(2)),
                overflow: Overflow::clip_x(),
                overflow_clip_margin: OverflowClipMargin::content_box(),
                ..default()
            },
        ))
        .with_children(|row| {
            if let Some(icon) = icon.and_then(|id| self.icons.get(id)) {
                row.spawn((
                    icon.clone(),
                    Pickable::IGNORE,
                    Node {
                        width: px(20),
                        height: px(20),
                        flex_shrink: 0.,
                        ..default()
                    },
                ));
            }
            row.spawn((
                Text::new(&entry.title),
                self.font.at(Sheet::BODY),
                TextLayout::no_wrap(),
                Pickable::IGNORE,
            ));
        });
    }

    /// Add the empty column for the pages with its own scrollbar.
    fn column(panel: &mut ChildSpawnerCommands<'_>) {
        panel
            .spawn(Node {
                flex_grow: 1.,
                flex_basis: px(0),
                min_width: px(420),
                ..default()
            })
            .with_children(|side| {
                let column = side
                    .spawn((
                        Column::default(),
                        ScrollArea,
                        Node {
                            width: percent(100),
                            height: percent(100),
                            flex_direction: FlexDirection::Column,
                            row_gap: px(6),
                            padding: UiRect::axes(px(24), px(20)),
                            overflow: Overflow::scroll_y(),
                            ..default()
                        },
                    ))
                    .id();
                let bar = Node {
                    top: px(8),
                    bottom: px(8),
                    right: px(7),
                    width: px(8),
                    ..default()
                };
                ScrollTrack::spawn(side, column, bar);
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Settings, chunks::ClientChunks, tests::Harness, ui::Slot};
    use bevy::ui::UiGlobalTransform;
    use voxelith_core::{
        BlockId, BlockPos, BlockRegistry, ChunkPos, ChunkStorage, Content,
        Feat, GameMode, ItemId, SlotRef,
    };
    use voxelith_protocol::Pause;
    use voxelith_server::{ServerConfig, ServerHandle, WorldRules};

    /// A session with a real layout, a mouse and a keyboard that writes.
    struct Desk(Harness);

    impl Desk {
        /// Stand in an empty world with every menu closed.
        fn new() -> Self {
            Self(Harness::with_keyboard())
        }

        /// Open or close the handbook and draw its first page.
        fn tap(&mut self, key: KeyCode) {
            self.0.tap(key);
            self.0.0.update();
        }

        /// Replace whatever the search box contains.
        fn search(&mut self, words: &str) {
            let world = self.0.0.world_mut();
            let mut fields =
                world.query_filtered::<&mut EditableText, With<SearchBox>>();
            let mut field = fields.single_mut(world).unwrap();
            field.queue_edit(bevy::text::TextEdit::SelectAll);
            field.queue_edit(bevy::text::TextEdit::Insert(words.into()));
            self.0.0.update();
        }

        /// Find the place of a cell on the screen.
        fn at(&mut self, slot: Slot) -> Vec2 {
            let world = self.0.0.world_mut();
            let mut cells = world.query_filtered::<
                (&Slot, &UiGlobalTransform),
                With<RelativeCursorPosition>,
            >();
            let mut cells = cells.iter(world);
            cells
                .find(|(other, _)| **other == slot)
                .unwrap()
                .1
                .translation
        }

        /// Name the open page by the code of its item or guide.
        fn page(&self) -> Option<&str> {
            let world = self.0.0.world();
            if **world.resource::<State<MenuScreen>>() != MenuScreen::Handbook {
                return None;
            }
            let content = &world.resource::<ClientContent>().0;
            Some(match world.resource::<Reader>().page? {
                Page::Item(id) => &content.items.def(id)?.code,
                Page::Guide(index) => &content.handbook.guides[index].code,
            })
        }

        /// Continue on a server that lacks every form of one block.
        fn forget(&mut self, family: &str) {
            let world = self.0.0.world_mut();
            let mut content = world.resource_mut::<ClientContent>();
            let blocks = content.0.blocks.iter();
            let blocks: Vec<_> = blocks
                .filter(|(_, def)| def.family() != family)
                .map(|(_, def)| def.code.clone())
                .collect();
            let items = content.0.items.iter();
            let items: Vec<_> = items
                .filter(|(_, def)| def.code != family)
                .map(|(_, def)| def.code.clone())
                .collect();
            content.0 = content.0.reordered(&blocks, &items).unwrap();
            world.resource_mut::<Reader>().book = None;
        }

        /// Look up an item of the shipped pack.
        fn item(&self, code: &str) -> ItemId {
            self.0.stack(&format!("base:{code}"), 1).unwrap().item
        }

        /// Click the first thing that leads to a page.
        fn click(&mut self, page: Page) {
            let world = self.0.0.world_mut();
            let mut links = world.query::<(Entity, &Link)>();
            let mut links = links.iter(world);
            let (entity, _) = links.find(|(_, link)| link.0 == page).unwrap();
            world.trigger(Activate { entity });
            self.0.0.update();
        }

        /// Read every text below the only node with this marker.
        fn texts<T: Component>(&mut self) -> Vec<String> {
            let world = self.0.0.world_mut();
            let mut roots = world.query_filtered::<Entity, With<T>>();
            let root = roots.single(world).unwrap();
            let mut nodes = world.query::<&Children>();
            let nodes = nodes.query(world);
            let parts = nodes.iter_descendants_depth_first(root);
            parts
                .filter_map(|part| world.get::<Text>(part))
                .map(|text| text.0.clone())
                .collect()
        }

        /// List the titles of the visible rows from top to bottom.
        fn rows(&mut self) -> Vec<String> {
            let world = self.0.0.world_mut();
            let mut lists = world.query_filtered::<&Children, With<List>>();
            let rows = lists.single(world).unwrap();
            let shown = rows.iter().filter(|&row| {
                world.get::<Node>(row).unwrap().display == Display::Flex
            });
            shown
                .map(|row| {
                    let parts = world.get::<Children>(row).unwrap().iter();
                    let mut names =
                        parts.filter_map(|part| world.get::<Text>(part));
                    names.next().unwrap().0.clone()
                })
                .collect()
        }

        /// Collect what the server was asked to do with the time.
        fn pauses(&mut self) -> Vec<bool> {
            let world = self.0.0.world_mut();
            let mut requests = world.resource_mut::<Messages<Pause>>();
            requests.drain().map(|request| request.0).collect()
        }

        /// Set the language of the interface.
        fn speak(&mut self, language: &str) {
            let world = self.0.0.world_mut();
            world.resource_mut::<Settings>().language = language.into();
            self.0.0.update();
        }
    }

    /// Every page of both languages is written out, and tells where its item comes from.
    #[test]
    fn every_page_is_complete() {
        for (language, creative) in
            [("zh_cn", "创造模式的方块栏"), ("en_us", "creative")]
        {
            let mut desk = Desk::new();
            desk.speak(language);
            desk.tap(KeyCode::KeyH);
            let world = desk.0.0.world();
            let pages: Vec<_> = {
                let book = world.resource::<Reader>().book.as_ref().unwrap();
                book.entries.iter().map(|entry| entry.page).collect()
            };
            let content = &world.resource::<ClientContent>().0;
            let count = content.items.iter().count();
            assert_eq!(pages.len(), count + content.handbook.guides.len());
            for page in pages {
                let world = desk.0.0.world_mut();
                world.resource_mut::<Reader>().visit(page);
                desk.0.0.update();
                let texts = desk.texts::<Column>();
                let name = desk.page().unwrap().to_owned();
                assert!(!texts[0].is_empty(), "{name} has no title");
                for text in &texts {
                    let raw = ["{", "}", "[]"];
                    let keys = [
                        "handbook.",
                        "guide.",
                        "item.",
                        "block.",
                        "tag.",
                        "month.",
                        "key.",
                    ];
                    assert!(
                        !raw.iter().any(|part| text.contains(part))
                            && !keys.iter().any(|key| text.starts_with(key)),
                        "{language} {name}: {text}"
                    );
                }
                let Page::Item(id) = page else {
                    continue;
                };
                let world = desk.0.0.world();
                let book = world.resource::<Reader>().book.as_ref().unwrap();
                let made = book.ways.sources(id).next().is_some();
                let noted = texts.iter().any(|text| text.contains(creative));
                assert!(made != noted, "{language} {name}: {texts:?}");
                // Only clothes promise to keep anyone warm, and armour is none.
                let warm = |text: &String| text.contains("保暖");
                let def = world.resource::<ClientContent>().0.items.def(id);
                let garment = def.unwrap().garment.as_ref();
                let garment = garment.is_some_and(|it| it.armor.is_none());
                assert_eq!(
                    texts.iter().any(warm),
                    garment && language == "zh_cn",
                    "{name}"
                );
            }
        }
    }

    /// The page about stores compares them in columns that fit even a narrow book.
    #[test]
    fn stores_are_compared_in_a_table() {
        let mut desk = Desk::new();
        desk.tap(KeyCode::KeyH);
        for (width, height) in [(1280, 720), (880, 480)] {
            desk.0.resize(width, height);
            let world = desk.0.0.world_mut();
            let handbook = &world.resource::<ClientContent>().0.handbook;
            let mut guides = handbook.guides.iter();
            let index = guides.position(|it| it.code == "base:keeping");
            let page = Page::Guide(index.unwrap());
            world.resource_mut::<Reader>().visit(page);
            for _ in 0..2 {
                desk.0.0.update();
            }
            let column = desk.0.area::<Column>();
            let world = desk.0.0.world_mut();
            let mut texts =
                world.query::<(&Text, &ComputedNode, &UiGlobalTransform)>();
            // The list on the left has a few of the names as well.
            let mut place = |words: &str| {
                texts
                    .iter(world)
                    .filter(|(text, ..)| text.0 == words)
                    .map(|(_, node, at)| Harness::rect(node, at))
                    .find(|area| area.min.x >= column.min.x)
            };
            // Every heading stands beside the one before it, inside the page.
            let mut last: Option<Rect> = None;
            for words in ["补多少", "一天几个", "一组几天", "箱子", "罐+地窖"]
            {
                let area = place(words).unwrap();
                assert!(area.width() > 0. && area.max.x <= column.max.x);
                assert!(last.is_none_or(|last| last.max.x <= area.min.x + 1.));
                last = Some(area);
            }
            let carrot = place("胡萝卜").unwrap();
            assert!(carrot.min.y > last.unwrap().max.y);
        }
    }

    /// The key looks up whatever the crosshair meets, or shows the goals of the first day.
    #[test]
    fn the_key_looks_up_the_block_ahead() {
        let mut desk = Desk::new();
        desk.tap(KeyCode::KeyH);
        assert_eq!(desk.page(), Some("base:first-day"));
        desk.tap(KeyCode::KeyH);
        assert_eq!(desk.page(), None);
        // Look straight down at something below the feet.
        let mut pose = Harness::pose();
        pose.pitch = -std::f32::consts::FRAC_PI_2;
        let pos = BlockPos(pose.position.floor().as_ivec3() - 2 * IVec3::Y);
        let layers = ChunkPos::column_layers(pos.column());
        for layer in layers {
            desk.0
                .send_layer(layer, ChunkStorage::Uniform(BlockId::AIR));
        }
        desk.0.0.update();
        desk.0.0.world_mut().resource_mut::<Motion>().pose = pose;
        for (block, page) in [
            ("granite", "base:granite"),
            ("clay-soil", "base:clay-soil"),
            ("hay-bed-head-east", "base:hay-bed"),
            ("kiln-lit", "base:kiln"),
        ] {
            let world = desk.0.0.world_mut();
            let blocks = &world.resource::<ClientContent>().0.blocks;
            let id = blocks.id(&format!("base:{block}")).expect(block);
            let mut chunks = world.resource_mut::<ClientChunks>();
            let chunk = chunks.0.get_mut(&pos.chunk()).unwrap();
            std::sync::Arc::make_mut(&mut chunk.storage).set(pos.local(), id);
            desk.tap(KeyCode::KeyH);
            assert_eq!(desk.page(), Some(page), "{block}");
            desk.tap(KeyCode::KeyH);
        }
    }

    /// Over a container the key looks up the cell under the pointer. All three keys return to
    /// the same container with the same stack on the pointer.
    #[test]
    fn closing_returns_to_the_open_container() {
        let mut desk = Desk::new();
        desk.0.player().mode = GameMode::Creative;
        let mut view = desk.0.chest_view("base:chest", 1).unwrap();
        view.slots.0[4] = desk.0.stack("base:blueberry", 5);
        desk.0.player().chest = Some(view);
        let carried = desk.0.stack("base:stone", 7);
        desk.0.player().inventory.cursor = carried;
        let axe = desk.0.stack("base:stone-axe", 1);
        desk.0.player().inventory.hotbar[2] = axe;
        desk.0.0.update();
        desk.0.0.update();
        let screen = *desk.0.0.world().resource::<InventoryScreen>();
        assert_eq!(screen, InventoryScreen::Chest);
        desk.pauses();
        desk.0.actions();
        let bricks = desk.item("bricks");
        for (slot, page, key) in [
            (
                Slot::Cell(SlotRef::Chest(4)),
                "base:blueberry",
                KeyCode::KeyH,
            ),
            (
                Slot::Cell(SlotRef::Hotbar(2)),
                "base:stone-axe",
                KeyCode::Escape,
            ),
            (Slot::Creative(bricks), "base:bricks", KeyCode::KeyE),
            // An empty cell leads to the goals.
            (
                Slot::Cell(SlotRef::Chest(5)),
                "base:first-day",
                KeyCode::KeyH,
            ),
        ] {
            let at = desk.at(slot);
            desk.0.drag(at);
            desk.0.0.update();
            // Resting the pointer on a cell opens nothing.
            assert_eq!(desk.page(), None);
            desk.tap(KeyCode::KeyH);
            assert_eq!(desk.page(), Some(page));
            assert_eq!(desk.pauses(), [true]);
            desk.tap(key);
            assert_eq!(desk.page(), None);
            assert_eq!(desk.pauses(), [false]);
            assert_eq!(desk.0.actions(), []);
            let world = desk.0.0.world();
            assert_eq!(*world.resource::<InventoryScreen>(), screen);
            let player = desk.0.player();
            assert_eq!(player.inventory.cursor, carried);
            assert_eq!(player.chest.unwrap().slots, view.slots);
        }
    }

    /// The result of a recipe has a page like any other cell.
    #[test]
    fn craft_output_has_a_page() {
        let mut desk = Desk::new();
        desk.0.tap(KeyCode::KeyE);
        for (index, code) in
            ["base:log-oak", "base:stone-axe"].iter().enumerate()
        {
            let stack = desk.0.stack(code, 1);
            desk.0.player().inventory.craft[index] = stack;
        }
        desk.0.0.update();
        let screen = *desk.0.0.world().resource::<InventoryScreen>();
        assert_eq!(screen, InventoryScreen::Backpack);
        let at = desk.at(Slot::Cell(SlotRef::CraftOutput));
        desk.0.drag(at);
        desk.0.0.update();
        desk.tap(KeyCode::KeyH);
        assert_eq!(desk.page(), Some("base:planks"));
    }

    /// Letters go into the search box while it has the focus. Otherwise they are keys.
    #[test]
    fn letters_do_not_close_the_book_while_typing() {
        let mut desk = Desk::new();
        desk.tap(KeyCode::KeyH);
        let at = desk.0.area::<SearchBox>().center();
        desk.0.press(MouseButton::Left, at);
        desk.0.release(MouseButton::Left);
        desk.0.write(KeyCode::KeyH, "h");
        desk.0.write(KeyCode::KeyE, "e");
        assert_eq!(desk.page(), Some("base:first-day"));
        let world = desk.0.0.world_mut();
        let list = world.query::<&List>().single(world).unwrap();
        assert_eq!(list.query, "he");
        // A click on a page gives the keys back.
        let page = Page::Item(desk.item("chest"));
        desk.click(page);
        desk.tap(KeyCode::KeyE);
        assert_eq!(desk.page(), None);
    }

    /// Words match titles first, in any language and any case, and rows are never rebuilt.
    #[test]
    fn search_finds_titles_and_texts() {
        let mut desk = Desk::new();
        desk.tap(KeyCode::KeyH);
        let all = desk.rows();
        let world = desk.0.0.world_mut();
        let mut rows = world.query_filtered::<Entity, With<Row>>();
        let before: Vec<_> = rows.iter(world).collect();
        for (words, first) in [
            ("野草莓", "野草莓"),
            ("STONE knife", "石刀"),
            ("石刀", "石刀"),
            // Both languages in one search.
            ("knife 石", "石刀"),
            ("坑窑", "坑窑"),
            ("Pit Kiln", "坑窑"),
        ] {
            desk.search(words);
            let found = desk.rows();
            assert!(found.len() < all.len(), "{words}");
            assert_eq!(
                found.first().map(String::as_str),
                Some(first),
                "{words}"
            );
        }
        // The word stands only in the text of this guide.
        desk.search("高草");
        assert!(desk.rows().contains(&"营地选址".to_owned()));
        desk.search("nothing at all like this");
        assert_eq!(desk.rows(), Vec::<String>::new());
        desk.search("");
        assert_eq!(desk.rows(), all);
        let world = desk.0.0.world_mut();
        assert_eq!(rows.iter(world).collect::<Vec<_>>(), before);
    }

    /// The panel ends above the hotbar, and every title fits into its row.
    #[test]
    fn everything_has_its_place() {
        for language in ["zh_cn", "en_us"] {
            let mut desk = Desk::new();
            desk.speak(language);
            for scale in [1., 1.25] {
                desk.0.0.world_mut().resource_mut::<Settings>().ui_scale =
                    scale;
                desk.0.resize(1280, 720);
                desk.tap(KeyCode::KeyH);
                desk.0.0.update();
                let world = desk.0.0.world_mut();
                let mut panels = world.query_filtered::<
                    (&ComputedNode, &UiGlobalTransform),
                    With<Panel>,
                >();
                let (node, at) = panels.single(world).unwrap();
                let bottom = at.translation.y + node.size().y / 2.;
                let mut slots =
                    world.query::<(&Slot, &ComputedNode, &UiGlobalTransform)>();
                let cell = Slot::Cell(SlotRef::Hotbar(0));
                let bar = slots
                    .iter(world)
                    .filter(|(slot, ..)| **slot == cell)
                    .map(|(_, node, at)| at.translation.y - node.size().y / 2.)
                    .fold(0., f32::max);
                assert!(bottom < bar, "{scale}: {bottom} below {bar}");
                let edge = |node: &ComputedNode, at: &UiGlobalTransform| {
                    at.translation.x + node.size().x / 2.
                };
                let mut rows = world.query_filtered::<(
                    &ComputedNode,
                    &UiGlobalTransform,
                    &Children,
                ), With<Row>>();
                let mut titles =
                    world.query::<(&Text, &ComputedNode, &UiGlobalTransform)>();
                for (node, at, parts) in rows.iter(world) {
                    let right = edge(node, at);
                    for (text, node, at) in
                        titles.iter_many(world, parts).flatten()
                    {
                        // The layout rounds to whole pixels.
                        let space = (right - edge(node, at)) / scale;
                        assert!(space >= 7., "{language} {}: {space}", text.0);
                    }
                }
                desk.tap(KeyCode::KeyH);
            }
        }
    }

    /// A guide leads to the same other guides in both languages.
    #[test]
    fn guides_name_the_same_guides_in_both_languages() {
        let [chinese, english] = ["zh_cn", "en_us"].map(|language| {
            let mut desk = Desk::new();
            desk.speak(language);
            desk.tap(KeyCode::KeyH);
            let book = desk.0.0.world().resource::<Reader>().book.as_ref();
            let book = book.unwrap();
            let texts = book.texts.iter();
            texts
                .map(|text| text.as_ref().map(|text| book.mentions(text)))
                .collect::<Vec<_>>()
        });
        assert!(chinese.iter().flatten().any(|links| !links.is_empty()));
        assert_eq!(chinese, english);
    }

    /// Links open pages, and the button returns through all of them.
    #[test]
    fn links_can_be_followed_back() {
        let mut desk = Desk::new();
        desk.tap(KeyCode::KeyH);
        // It looks as dead as it is.
        let paint = |desk: &mut Desk| {
            desk.0.0.update();
            let world = desk.0.0.world_mut();
            let mut buttons = world
                .query_filtered::<(&BorderColor, &Children), With<BackButton>>(
                );
            let (edge, label) = buttons.single(world).unwrap();
            let text = world.get::<TextColor>(label[0]).unwrap().0;
            (edge.top, text)
        };
        assert_eq!(paint(&mut desk), (palette::EDGE, palette::MUTED));
        let back = |desk: &mut Desk| {
            let world = desk.0.0.world_mut();
            let mut buttons = world.query_filtered::<
                (Entity, Has<InteractionDisabled>),
                With<BackButton>,
            >();
            buttons.single(world).unwrap()
        };
        assert!(back(&mut desk).1);
        let [axe, head] =
            ["stone-axe", "stone-axe-head"].map(|c| Page::Item(desk.item(c)));
        desk.click(axe);
        assert_eq!(desk.page(), Some("base:stone-axe"));
        assert_eq!(paint(&mut desk), (palette::GOLD, Color::WHITE));
        // The recipe on that page contains the head.
        desk.click(head);
        assert_eq!(desk.page(), Some("base:stone-axe-head"));
        assert_eq!(desk.texts::<Column>()[0], "石斧头");
        for page in ["base:stone-axe", "base:first-day"] {
            let (entity, disabled) = back(&mut desk);
            assert!(!disabled);
            desk.0.0.world_mut().trigger(Activate { entity });
            desk.0.0.update();
            assert_eq!(desk.page(), Some(page));
        }
        assert!(back(&mut desk).1);
    }

    /// The boxes follow the record of the server, whether the page is open or not.
    #[test]
    fn goals_are_ticked_off() {
        let mut desk = Desk::new();
        let tell = |desk: &mut Desk, items: &[&str], feats: &[Feat]| {
            let items = items.iter().map(|code| format!("base:{code}"));
            let deeds = Deeds {
                items: items.collect(),
                feats: feats.iter().copied().collect(),
            };
            desk.0.0.world_mut().write_message(Progress(deeds));
            desk.0.0.update();
        };
        let done = |desk: &mut Desk| {
            let world = desk.0.0.world_mut();
            let done = world.resource::<GoalIcons>().done.id();
            let mut icons = world.query::<&ImageNode>();
            icons.iter(world).filter(|i| i.image.id() == done).count()
        };
        tell(&mut desk, &["stone-knife"], &[Feat::Fire]);
        desk.tap(KeyCode::KeyH);
        // One tool out of two is not enough.
        assert_eq!(done(&mut desk), 1);
        let tools = ["stone-knife", "stone-axe", "basket"];
        tell(&mut desk, &tools, &[Feat::Fire, Feat::Roof]);
        assert_eq!(done(&mut desk), 4);
        assert_eq!(desk.page(), Some("base:first-day"));
    }

    /// The record of an earlier session arrives with the welcome, before anything is drawn.
    #[test]
    fn goals_survive_a_new_session() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("world");
        let play = |creation: Option<WorldRules>| {
            let config = ServerConfig::builder()
                .creation(creation)
                .world_dir(dir.clone())
                .content_root(BlockRegistry::BUNDLED_CONTENT.into())
                .build();
            let content = Content::load(&config.content_root).unwrap();
            let mut client = Harness::connect(content);
            let server =
                ServerHandle::spawn(config, client.1.take().unwrap()).unwrap();
            let start = Instant::now();
            // A few more frames give a late message its chance.
            let mut frames = 0;
            while frames < 20 {
                client.0.update();
                let state = client.0.world().resource::<State<ClientState>>();
                frames += u32::from(**state == ClientState::Playing);
                assert!(start.elapsed().as_secs() < 20, "{state:?}");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let deeds = client.0.world().resource::<Achieved>().0.clone();
            server.request_stop();
            server.join().unwrap();
            deeds
        };
        let rules = WorldRules::for_directory(&dir, 0);
        assert_eq!(play(Some(rules)), Deeds::default());
        // Give the player a past, exactly as the server would have saved it.
        let file = dir.join("players/Player.json");
        let mut save: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        let past = Deeds {
            items: ["base:stone-knife".to_owned()].into(),
            feats: [Feat::Fire].into(),
        };
        save["deeds"] = serde_json::to_value(&past).unwrap();
        std::fs::write(&file, save.to_string()).unwrap();
        assert_eq!(play(None), past);
    }

    /// A server without some blocks only costs the guides about them, and no other moves up.
    #[test]
    fn unwritten_guides_are_skipped() {
        let mut desk = Desk::new();
        desk.speak("en_us");
        desk.tap(KeyCode::KeyH);
        let all = desk.rows();
        desk.tap(KeyCode::KeyH);
        desk.forget("base:hay-bed");
        desk.tap(KeyCode::KeyH);
        assert_eq!(desk.page(), Some("base:first-day"));
        let left = desk.rows();
        let lost: Vec<_> =
            all.iter().filter(|title| !left.contains(title)).collect();
        assert_eq!(lost, ["Shelter and Bed", "Hay Bed"]);
        // The guide after the gap still opens its own text, and nothing leads into the gap.
        let guides = &desk
            .0
            .0
            .world()
            .resource::<ClientContent>()
            .0
            .handbook
            .guides;
        let at = |code: &str| guides.iter().position(|g| g.code == code);
        let [gap, next] = ["base:shelter", "base:cold"].map(|c| at(c).unwrap());
        assert_eq!(next, gap + 1);
        let world = desk.0.0.world_mut();
        let mut links = world.query::<&Link>();
        assert!(links.iter(world).all(|it| it.0 != Page::Guide(gap)));
        desk.click(Page::Guide(next));
        assert_eq!(desk.texts::<Column>()[0], "Cold and Clothes");
        desk.tap(KeyCode::KeyH);
        // Whatever still asks for the missing guide gets the first page.
        let world = desk.0.0.world_mut();
        world.resource_mut::<Reader>().page = Some(Page::Guide(gap));
        let mut screen = world.resource_mut::<NextState<MenuScreen>>();
        screen.set(MenuScreen::Handbook);
        desk.0.0.update();
        assert_eq!(desk.page(), Some("base:first-day"));
    }

    /// The first day comes first, then any guide, and then any item that can be had.
    #[test]
    fn the_first_page_always_exists() {
        let mut desk = Desk::new();
        // An earlier guide of another pack does not take the place of the first day.
        let guides = |desk: &mut Desk, change: &dyn Fn(&mut Vec<_>)| {
            let world = desk.0.0.world_mut();
            let content = &mut world.resource_mut::<ClientContent>().0;
            change(&mut content.handbook.guides);
            world.resource_mut::<Reader>().book = None;
        };
        guides(&mut desk, &|guides| guides.swap(0, 3));
        desk.tap(KeyCode::KeyH);
        assert_eq!(desk.page(), Some("base:first-day"));
        desk.tap(KeyCode::KeyH);
        guides(&mut desk, &|guides| guides.swap(0, 3));
        // Its text names the basket.
        desk.forget("base:basket");
        desk.tap(KeyCode::KeyH);
        assert_eq!(desk.page(), Some("base:camp"));
        desk.tap(KeyCode::KeyH);
        guides(&mut desk, &|guides| guides.clear());
        desk.tap(KeyCode::KeyH);
        let Some(Page::Item(first)) =
            desk.0.0.world().resource::<Reader>().page
        else {
            panic!("expected an item");
        };
        let items = &desk.0.0.world().resource::<ClientContent>().0.items;
        assert!(!items.is_creative(items.def(first).unwrap()));
        assert!(!desk.texts::<Column>()[0].is_empty());
    }

    /// Another language makes another book, and a closed one leaves nothing behind.
    #[test]
    fn a_closed_book_leaves_nothing_behind() {
        let mut desk = Desk::new();
        let count = |desk: &mut Desk| {
            let world = desk.0.0.world_mut();
            world.query::<&Node>().iter(world).count()
        };
        let before = count(&mut desk);
        for (language, title) in
            [("zh_cn", "第一天"), ("en_us", "The First Day")]
        {
            desk.speak(language);
            desk.tap(KeyCode::KeyH);
            assert_eq!(desk.rows()[0], title);
            assert_eq!(desk.texts::<Column>()[0], title);
            desk.tap(KeyCode::Escape);
            assert_eq!(count(&mut desk), before);
        }
    }

    /// Measure how long a player waits. Run it alone with `--ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn measure_opening_and_searching() {
        let mut desk = Desk::new();
        let time = |desk: &mut Desk, act: &dyn Fn(&mut Desk)| {
            let start = Instant::now();
            act(desk);
            start.elapsed().as_secs_f64() * 1000.
        };
        // The first frames of a session still build other things.
        (0..5).for_each(|_| desk.0.0.update());
        let idle = time(&mut desk, &|desk| desk.0.0.update());
        for name in ["first", "second"] {
            let open = time(&mut desk, &|desk| desk.0.tap(KeyCode::KeyH));
            println!("{name} opening: {open:.1} ms");
            desk.0.0.update();
            for words in ["石", "石刀", "stone", "zzz", ""] {
                let search = time(&mut desk, &|desk| desk.search(words));
                println!("search for {words:?}: {search:.1} ms");
            }
            // Clearing the search has just laid out the whole list again.
            (0..3).for_each(|_| desk.0.0.update());
            let open = time(&mut desk, &|desk| desk.0.0.update());
            println!("one open frame: {open:.1} ms, closed {idle:.1} ms");
            desk.tap(KeyCode::KeyH);
        }
    }
}
