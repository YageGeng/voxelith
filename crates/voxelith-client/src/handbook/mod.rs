//! The handbook inside the game: a page for every item, and the guides of the packs.
//!
//! Nothing here runs while it is closed, apart from looking for the key that opens it.
mod book;
mod list;
mod page;
mod scribe;

use std::time::{Duration, Instant};

use bevy::{
    ecs::system::SystemParam,
    input_focus::{InputFocus, tab_navigation::TabGroup},
    picking::hover::Hovered,
    prelude::*,
    time::common_conditions::on_timer,
    ui::{InteractionDisabled, RelativeCursorPosition},
    ui_widgets::{Activate, ScrollArea, ScrollbarDragState},
};
use voxelith_core::{Deeds, Page};
use voxelith_protocol::Progress;

pub(crate) use book::Book;
use book::Press;
use list::{Contents, List, Rows, SearchBox};
use page::{Sheet, Unfinished};
use scribe::Scribe;

use crate::{
    ClientAssets, ClientContent, ClientSet, ClientState, InventoryScreen,
    MenuScreen, Motion,
    chunks::TerrainQuery,
    climate::ClientClimate,
    hud::Notice,
    i18n::{Lang, Locale, LocalizedText, Words},
    input::{Action, Input, Keymap},
    interaction::Pointer,
    map::Chart,
    prospecting::Prospecting,
    session::SessionResources,
    shafts::{Diagnosis, Drivetrain, Shafts},
    ui::{Displayed, Embedded, ItemIcons, ScrollTrack, Style, UiFont, palette},
};

pub(crate) struct HandbookPlugin;

impl Plugin for HandbookPlugin {
    /// Draw a page before the layout of the frame in which it was opened.
    fn build(&self, app: &mut App) {
        app.session_resource::<Reader>()
            .session_resource::<Contents>()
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
                        // Whoever opens the page reads what is wrong right now.
                        Diagnosis::update.run_if(
                            state_changed::<MenuScreen>
                                .or_else(on_timer(Reader::NEWS)),
                        ),
                        Reader::turn.run_if(
                            resource_exists_and_changed::<Reader>
                                .or_else(
                                    resource_exists_and_changed::<Achieved>,
                                )
                                .or_else(
                                    resource_exists_and_changed::<Diagnosis>,
                                ),
                        ),
                        Reader::go_on.run_if(any_with_component::<Unfinished>),
                        BackButton::follow
                            .run_if(resource_exists_and_changed::<Reader>),
                        List::fill,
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
    train: Drivetrain<'w, 's>,
    notice: Res<'w, Notice>,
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
        // Something has broken a moment ago, or the player looks at a mill that does not work
        // as it should.
        let aimed = self.train.aimed().is_some_and(|at| self.train.ails(at));
        let broken = self.notice.key().is_some_and(Shafts::is_break);
        if aimed || broken {
            let mut guides = content.handbook.guides.iter();
            let page = guides.position(|it| it.diagnosis);
            return page.map(Page::Guide);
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
    chart: Option<Res<'w, Chart>>,
    prospecting: Res<'w, Prospecting>,
    shafts: Res<'w, Shafts>,
    diagnosis: Res<'w, Diagnosis>,
}

impl Reader {
    const WIDTH: f32 = 960.;
    const HEIGHT: f32 = 580.;
    /// The panel sits above the middle, so that the hotbar stays in view below it.
    const RAISED: f32 = 20.;
    /// How often the page about the shafts looks at them again.
    const NEWS: Duration = Duration::from_millis(500);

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
        (mut reader, mut contents): (ResMut<'_, Self>, ResMut<'_, Contents>),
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
            contents.open(&book);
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
        *page = page.filter(|page| book.has(*page));
        if let Some(page) = *page {
            contents.look_up(page, book);
        } else {
            // Nobody has looked for the first page, so the list stays where it was.
            *page = book.home;
        }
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
                    library.list(panel, book, &contents);
                    Library::column(panel);
                });
            });
    }

    /// Replace the page, and mark its row in the list.
    fn turn(
        mut commands: Commands<'_, '_>,
        reader: Res<'_, Self>,
        mut contents: ResMut<'_, Contents>,
        library: Library<'_>,
        column: Single<
            '_,
            '_,
            (Entity, &mut Column, &mut ScrollPosition),
            Without<List>,
        >,
        mut rows: Rows<'_, '_>,
    ) {
        let (Some(book), Some(open)) = (&reader.book, reader.page) else {
            return;
        };
        let (entity, mut column, mut scroll) = column.into_inner();
        // News about a goal must not move the text under the eyes of the reader.
        if column.0 != Some(open) {
            // The list of a new panel already is where it belongs.
            if column.0.replace(open).is_some() {
                rows.follow(&mut contents, open, book);
            }
            scroll.y = 0.;
        } else if matches!(open, Page::Item(_))
            || !reader.is_changed()
                && !library.achieved.is_changed()
                && !library.examines(open)
        {
            // It has no goals, and a long one would start over.
            return;
        }
        let sheet = library.sheet(book, open);
        commands
            .entity(entity)
            .despawn_children()
            .with_children(|page| sheet.draw(page, open));
    }

    /// Go on with the lists of a long page, a few entries in each frame, but only as far as the
    /// reader can soon scroll. A page lays out all of its texts again whenever it grows, and
    /// that would also shift the scale under a thumb that somebody drags.
    fn go_on(
        mut commands: Commands<'_, '_>,
        reader: Res<'_, Self>,
        library: Library<'_>,
        column: Single<
            '_,
            '_,
            (&ComputedNode, &UiGlobalTransform),
            With<Column>,
        >,
        thumbs: Query<'_, '_, &ScrollbarDragState>,
        mut lists: Query<
            '_,
            '_,
            (Entity, &mut Unfinished, &ComputedNode, &UiGlobalTransform),
        >,
    ) {
        let (Some(book), Some(open)) = (&reader.book, reader.page) else {
            return;
        };
        if thumbs.iter().any(|thumb| thumb.dragging) {
            return;
        }
        let bottom = |node: &ComputedNode, at: &UiGlobalTransform| {
            at.translation.y + node.size().y / 2.
        };
        let (view, at) = *column;
        // One more view below the visible one.
        let end = bottom(view, at) + view.size().y;
        for (entity, mut list, node, at) in &mut lists {
            if bottom(node, at) > end {
                continue;
            }
            let sheet = library.sheet(book, open);
            commands
                .entity(entity)
                .with_children(|rows| sheet.go_on(rows, &mut list));
            if list.is_done(book) {
                commands.entity(entity).remove::<Unfinished>();
            }
        }
    }
}

impl Library<'_> {
    /// Tell whether a page shows what is wrong with the shafts.
    fn examines(&self, page: Page) -> bool {
        let Page::Guide(index) = page else {
            return false;
        };
        let guide = self.content.0.handbook.guides.get(index);
        guide.is_some_and(|it| it.diagnosis)
    }

    /// Collect everything that this page can show.
    fn sheet<'a>(&'a self, book: &'a Book, open: Page) -> Sheet<'a> {
        let scribe = Scribe {
            content: &self.content.0,
            words: Words {
                lang: &self.lang.0,
                code: &book.locale,
            },
            page: match open {
                Page::Item(item) => Some(item),
                Page::Guide(_) => None,
            },
        };
        Sheet::builder()
            .scribe(scribe)
            .book(book)
            .assets(&self.assets)
            .icons(&self.icons)
            .goals(&self.goals)
            .font(&self.font)
            .deeds(&self.achieved.0)
            .mapped(Chart::exists(self.chart.as_ref().map(Res::clone)))
            .nodes(self.prospecting.has_nodes())
            .wears(self.shafts.wears())
            .diagnosis(&self.diagnosis)
            .build()
    }

    /// Put the buttons and the search box above the list.
    fn list(
        &self,
        panel: &mut ChildSpawnerCommands<'_>,
        book: &Book,
        contents: &Contents,
    ) {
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
                self.search(side, contents);
                // The bar must not scroll away with the rows.
                side.spawn(Node {
                    flex_grow: 1.,
                    min_height: px(0),
                    ..default()
                })
                .with_children(|area| self.rows(area, contents));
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
                            row_gap: px(Sheet::ROWS),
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
    use bevy::{text::EditableText, ui::UiGlobalTransform};
    use std::sync::Arc;
    use voxelith_climate::GameTime;
    use voxelith_core::{
        BlockId, BlockPos, BlockRegistry, ChunkPos, ChunkStorage, Feat,
        GameMode, ItemId, MapRule, SlotRef,
    };
    use voxelith_protocol::{Pause, Welcome};
    use voxelith_server::{ServerConfig, ServerHandle, WorldRules};

    /// A session with a real layout, a mouse and a keyboard that writes.
    pub(super) struct Desk(pub(super) Harness);

    impl Desk {
        /// Stand in an empty world with every menu closed.
        pub(super) fn new() -> Self {
            Self(Harness::with_keyboard())
        }

        /// Open or close the handbook and draw its first page.
        pub(super) fn tap(&mut self, key: KeyCode) {
            self.0.tap(key);
            self.0.0.update();
        }

        /// Replace whatever the search box contains.
        pub(super) fn search(&mut self, words: &str) {
            let world = self.0.0.world_mut();
            let mut fields =
                world.query_filtered::<&mut EditableText, With<SearchBox>>();
            let mut field = fields.single_mut(world).unwrap();
            field.queue_edit(bevy::text::TextEdit::SelectAll);
            field.queue_edit(bevy::text::TextEdit::Insert(words.into()));
            // The letters arrive after the layout of the first frame.
            self.0.0.update();
            self.0.0.update();
        }

        /// Find the place of a cell on the screen.
        pub(super) fn at(&mut self, slot: Slot) -> Vec2 {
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
        pub(super) fn page(&self) -> Option<&str> {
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
        pub(super) fn forget(&mut self, family: &str) {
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
            let content = &mut content.0;
            *content = content.reordered(&blocks, &items).unwrap().into();
            world.resource_mut::<Reader>().book = None;
        }

        /// Look up an item of the shipped pack.
        pub(super) fn item(&self, code: &str) -> ItemId {
            self.0.stack(&format!("base:{code}"), 1).unwrap().item
        }

        /// Click the first thing that leads to a page.
        pub(super) fn click(&mut self, page: Page) {
            // A row in the list exists only while it is in view.
            self.leaf_to(page);
            let world = self.0.0.world_mut();
            let mut links = world.query::<(Entity, &Link)>();
            let mut links = links.iter(world);
            let (entity, _) = links.find(|(_, link)| link.0 == page).unwrap();
            world.trigger(Activate { entity });
            self.0.0.update();
        }

        /// Tell whether a part of the page is still missing.
        fn waits(&mut self) -> bool {
            let world = self.0.0.world_mut();
            let mut lists = world.query::<&Unfinished>();
            lists.iter(world).next().is_some()
        }

        /// Read to the end of a long page, and count the frames that it takes.
        fn finish(&mut self) -> usize {
            let mut frames = 0;
            while self.waits() {
                // The page only grows for somebody who reads on.
                let world = self.0.0.world_mut();
                let mut page =
                    world.query_filtered::<&mut ScrollPosition, With<Column>>();
                page.single_mut(world).unwrap().y = 1e6;
                self.0.0.update();
                frames += 1;
                assert!(frames < 100, "a page without an end");
            }
            frames
        }

        /// Read every text below the only node with this marker.
        pub(super) fn texts<T: Component>(&mut self) -> Vec<String> {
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

        /// Collect what the server was asked to do with the time.
        pub(super) fn pauses(&mut self) -> Vec<bool> {
            let world = self.0.0.world_mut();
            let mut requests = world.resource_mut::<Messages<Pause>>();
            requests.drain().map(|request| request.0).collect()
        }

        /// Set the language of the interface.
        pub(super) fn speak(&mut self, language: &str) {
            let world = self.0.0.world_mut();
            world.resource_mut::<Settings>().language = language.into();
            self.0.0.update();
        }
    }

    /// The page of a piece in work sends it back to the anvil, although a chisel takes it too.
    #[test]
    fn pieces_go_back_to_the_anvil() {
        let mut desk = Desk::new();
        desk.speak("zh_cn");
        desk.tap(KeyCode::KeyH);
        for (code, told) in [
            ("copper-billet", "放回砧上接着打"),
            ("copper-anvil", "锻打，把热锭放在砧上用锤子打"),
            ("copper-hammer", "锻打，把热锭放在砧上用锤子打"),
        ] {
            let world = desk.0.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let item = content.items.id(&format!("base:{code}")).unwrap();
            world.resource_mut::<Reader>().visit(Page::Item(item));
            desk.0.0.update();
            // Nobody waits for all pieces that a hammer makes, and unless somebody reads on,
            // they stay where they are.
            for _ in 0..20 {
                desk.0.0.update();
            }
            assert_eq!(desk.waits(), code != "copper-billet", "{code}");
            desk.finish();
            let texts = desk.texts::<Column>();
            let uses = texts.iter().position(|text| text == "能做什么");
            let uses = &texts[uses.expect("a heading")..];
            assert!(uses.iter().any(|text| text == told), "{code}: {uses:?}");
        }
    }

    /// A long page waits for the hand on its bar, so the text never runs against the mouse.
    #[test]
    fn the_bar_follows_the_mouse() {
        use bevy::ui_widgets::Scrollbar;
        let mut desk = Desk::new();
        desk.tap(KeyCode::KeyH);
        let world = desk.0.0.world_mut();
        let content = &world.resource::<ClientContent>().0;
        let item = content.items.id("base:copper-hammer").unwrap();
        world.resource_mut::<Reader>().visit(Page::Item(item));
        for _ in 0..20 {
            desk.0.0.update();
        }
        let world = desk.0.0.world_mut();
        let mut page = world.query_filtered::<Entity, With<Column>>();
        let page = page.single(world).unwrap();
        let mut bars = world.query::<(&Scrollbar, &Children)>();
        let mut bars = bars.iter(world);
        let (_, thumb) = bars.find(|(bar, _)| bar.target == page).unwrap();
        let at = world.get::<UiGlobalTransform>(thumb[0]).unwrap();
        let at = at.translation;
        // Where the text stands, and how much of it there is.
        let look = |desk: &Desk| {
            let world = desk.0.0.world();
            let node = world.get::<ComputedNode>(page).unwrap();
            (node.scroll_position.y as i32, node.content_size().y as i32)
        };
        desk.0.press(MouseButton::Left, at);
        desk.0.drag(at + Vec2::Y * 290.);
        for _ in 0..5 {
            desk.0.0.update();
        }
        let low = look(&desk);
        assert!(low.0 > 0);
        desk.0.drag(at + Vec2::Y * 280.);
        desk.0.0.update();
        let up = look(&desk);
        assert!(up.0 < low.0 && up.1 == low.1, "{low:?} {up:?}");
        desk.0.release(MouseButton::Left);
        for _ in 0..5 {
            desk.0.0.update();
        }
        let free = look(&desk);
        assert!(free.0 == up.0 && free.1 > up.1, "{up:?} {free:?}");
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
                desk.finish();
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
                // Only clothes, a blanket and padded armor promise to keep anyone warm.
                let warm = |text: &String| text.contains("保暖");
                let content = &world.resource::<ClientContent>().0;
                let def = content.items.def(id).unwrap();
                let garment = def.garment.as_ref();
                let garment = garment.is_some_and(|it| it.warmth > 0.);
                let bed = def.block.and_then(|it| content.blocks.def(it));
                let warms = garment || bed.is_some_and(|it| it.bedding() > 0.);
                assert_eq!(
                    texts.iter().any(warm),
                    warms && language == "zh_cn",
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
        // The page of an item has no goals, so its reader notices nothing.
        let parts = |desk: &mut Desk| {
            let world = desk.0.0.world_mut();
            let mut page = world.query_filtered::<&Children, With<Column>>();
            page.single(world).unwrap().to_vec()
        };
        let world = desk.0.0.world_mut();
        let content = &world.resource::<ClientContent>().0;
        let item = content.items.id("base:copper-hammer").unwrap();
        world.resource_mut::<Reader>().visit(Page::Item(item));
        desk.0.0.update();
        let before = parts(&mut desk);
        tell(&mut desk, &["stone-knife"], &[Feat::Sleep]);
        assert_eq!(parts(&mut desk), before);
    }

    /// Nobody can set a waypoint in a world without a map, so no goal asks for one there.
    #[test]
    fn goals_need_a_map_only_where_there_is_one() {
        for (rule, boxes) in [(MapRule::Full, 4), (MapRule::Off, 3)] {
            let mut desk = Desk::new();
            desk.0.0.insert_resource(Chart::from(rule));
            desk.tap(KeyCode::KeyH);
            let world = desk.0.0.world_mut();
            let guides = &world.resource::<ClientContent>().0.handbook.guides;
            let copper =
                |it: &voxelith_core::Guide| it.code == "base:finding-copper";
            let index = guides.iter().position(copper).unwrap();
            world.resource_mut::<Reader>().visit(Page::Guide(index));
            desk.0.0.update();
            let world = desk.0.0.world_mut();
            let open = world.resource::<GoalIcons>().open.id();
            let mut icons = world.query::<&ImageNode>();
            let icons = icons.iter(world).filter(|it| it.image.id() == open);
            assert_eq!(icons.count(), boxes, "{rule:?}");
        }
    }

    /// Without nodes nobody can find ore with them, so that goal is not there either.
    #[test]
    fn goals_need_nodes_only_where_there_are_any() {
        for (nodes, boxes) in [(true, 3), (false, 2)] {
            let mut desk = Desk::new();
            let picks = Prospecting::builder().nodes(nodes).build();
            desk.0.0.insert_resource(picks);
            desk.tap(KeyCode::KeyH);
            let world = desk.0.0.world_mut();
            let guides = &world.resource::<ClientContent>().0.handbook.guides;
            let index =
                guides.iter().position(|it| it.code == "base:prospecting");
            let page = Page::Guide(index.unwrap());
            world.resource_mut::<Reader>().visit(page);
            desk.0.0.update();
            let world = desk.0.0.world_mut();
            let open = world.resource::<GoalIcons>().open.id();
            let mut icons = world.query::<&ImageNode>();
            let icons = icons.iter(world).filter(|it| it.image.id() == open);
            assert_eq!(icons.count(), boxes, "{nodes}");
        }
    }

    /// Where nothing wears, nobody can look after anything.
    #[test]
    fn care_is_no_goal_where_nothing_wears() {
        for (wear, boxes) in [(true, 1), (false, 0)] {
            let mut desk = Desk::new();
            let welcome = Welcome::builder()
                .block_codes(Vec::new())
                .item_codes(Vec::new())
                .fingerprint(0)
                .game_mode(GameMode::Survival)
                .pose(desk.0.0.world().resource::<Motion>().pose)
                .view_radius(1)
                .border(100)
                .calendar(default())
                .time(GameTime { total_hours: 0. })
                .climate_seed(0);
            let shafts = Shafts::from(&welcome.wear(wear).build());
            desk.0.0.insert_resource(shafts);
            desk.tap(KeyCode::KeyH);
            let world = desk.0.0.world_mut();
            let guides = &world.resource::<ClientContent>().0.handbook.guides;
            let index = guides.iter().position(|it| it.code == "base:upkeep");
            let page = Page::Guide(index.unwrap());
            world.resource_mut::<Reader>().visit(page);
            desk.0.0.update();
            let world = desk.0.0.world_mut();
            let open = world.resource::<GoalIcons>().open.id();
            let mut icons = world.query::<&ImageNode>();
            let icons = icons.iter(world).filter(|it| it.image.id() == open);
            assert_eq!(icons.count(), boxes, "{wear}");
        }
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
                .content(Harness::pack())
                .build();
            let mut client =
                Harness::connect_in(Harness::stores(), Harness::pack());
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
        let file = dir.join("players/player.json");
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
            change(&mut Arc::make_mut(content).handbook.guides);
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
}
