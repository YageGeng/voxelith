//! The list of all pages, with rows only for the entries that are in view.
use std::ops::Range;

use bevy::{
    ecs::system::SystemParam,
    input_focus::{InputFocus, tab_navigation::TabIndex},
    prelude::*,
    text::{EditableText, TextEditChange},
    ui_widgets::{Button, ScrollArea},
};
use voxelith_core::Page;

use super::{
    Library, Link, Reader, Skin,
    book::{Book, Entry},
    page::Sheet,
};
use crate::{
    i18n::LocalizedText,
    ui::{ScrollTrack, Shown, palette},
};

/// What the list shows. It outlives the rows, so the list opens again as it was left.
#[derive(Resource, Default)]
pub(super) struct Contents {
    /// The entries that match the search, in the order in which they are shown.
    order: Vec<usize>,
    query: String,
    view: View,
    /// The row that a new panel has to show as soon as it knows its height.
    wanted: Option<usize>,
}

/// The part of the list between its upper and its lower edge.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct View {
    top: f32,
    /// Nothing before the first layout.
    height: f32,
}

impl View {
    /// So many rows beyond either edge are ready before they scroll into view.
    const SPARE: usize = 4;

    /// Name the rows that a list of this many needs. No layout has to come first, because
    /// the panel is never taller than its limit.
    #[expect(
        clippy::cast_sign_loss,
        reason = "the position is clamped to the list"
    )]
    fn rows(self, count: usize) -> Range<usize> {
        // The layout holds a position past the end back as well.
        let end = List::height(count) - Reader::HEIGHT;
        let first = (self.top.min(end).max(0.) / List::PITCH) as usize;
        let shown = (Reader::HEIGHT / List::PITCH).ceil() as usize;
        let last = first + shown + Self::SPARE;
        first.saturating_sub(Self::SPARE)..last.min(count)
    }

    /// Scroll just far enough to show a row.
    fn reveal(&mut self, rank: usize) {
        let top = rank as f32 * List::PITCH;
        // A list without a layout is new. Its row then lies a little below the top.
        let height = if self.height > 0. {
            self.height
        } else {
            6. * List::ROW
        };
        self.top = self.top.min(top).max(top + List::ROW - height);
    }
}

impl Contents {
    /// Search again in a new book. Its titles have changed, but not what the player wants.
    pub(super) fn open(&mut self, book: &Book) {
        self.order = book.search(&self.query);
    }

    /// Show the row of a page that the player has looked up, even if the last search has
    /// left it out.
    pub(super) fn look_up(&mut self, page: Page, book: &Book) {
        if !self.reveal(page, book) {
            self.query.clear();
            self.open(book);
            self.reveal(page, book);
        }
        // The window may have another size than last time.
        let entry = book.entries.iter().position(|it| it.page == page);
        self.wanted = self.order.iter().position(|it| Some(*it) == entry);
    }

    /// Scroll to the row of a page, unless the search has left it out.
    fn reveal(&mut self, page: Page, book: &Book) -> bool {
        let is_open = |&entry: &usize| {
            book.entries.get(entry).is_some_and(|it| it.page == page)
        };
        let rank = self.order.iter().position(is_open);
        if let Some(rank) = rank {
            self.view.reveal(rank);
        }
        rank.is_some()
    }
}

/// The scrolling area on the left.
#[derive(Component)]
pub(super) struct List;

/// The whole length of the list, in which each row has a fixed place.
#[derive(Component)]
pub(super) struct Roll;

/// One entry of the book at its place in the list.
#[derive(Component, Clone, Copy)]
pub(super) struct Row {
    entry: usize,
    rank: usize,
}

impl Row {
    /// Measure the way from the top of the list.
    fn top(self) -> Val {
        px(self.rank as f32 * List::PITCH)
    }
}

/// Whatever can change about a row.
type RowParts<'a> = (Entity, &'a mut Row, &'a Link, &'a mut Skin, &'a mut Node);

/// The scrolling area with everything in it.
#[derive(SystemParam)]
pub(super) struct Rows<'w, 's> {
    area: Single<
        'w,
        's,
        (&'static ComputedNode, &'static mut ScrollPosition),
        With<List>,
    >,
    roll: Single<'w, 's, (Entity, &'static mut Node), With<Roll>>,
    rows: Query<'w, 's, RowParts<'static>, Without<Roll>>,
}

impl Rows<'_, '_> {
    /// Mark the row of the page that has just been opened, and bring it into view.
    pub(super) fn follow(
        &mut self,
        contents: &mut Contents,
        page: Page,
        book: &Book,
    ) {
        contents.reveal(page, book);
        self.area.1.y = contents.view.top;
        for (_, _, link, mut skin, _) in &mut self.rows {
            skin.set_if_neq(Skin::Row {
                selected: link.0 == page,
            });
        }
    }
}

impl List {
    pub(super) const WIDTH: f32 = 270.;
    pub(super) const PADDING: f32 = 12.;
    const ROW: f32 = 30.;
    const GAP: f32 = 2.;
    /// The distance from one row to the next.
    const PITCH: f32 = Self::ROW + Self::GAP;

    /// Measure a list of so many rows.
    fn height(count: usize) -> f32 {
        (count as f32 * Self::PITCH - Self::GAP).max(0.)
    }

    /// Keep rows for what is in view and a little beyond, and only move those that stay.
    pub(super) fn fill(
        mut commands: Commands<'_, '_>,
        reader: Res<'_, Reader>,
        mut contents: ResMut<'_, Contents>,
        library: Library<'_>,
        list: Rows<'_, '_>,
    ) {
        let Rows {
            area,
            roll,
            mut rows,
        } = list;
        let (node, mut scroll) = area.into_inner();
        let mut view = View {
            top: scroll.y,
            height: node.size().y * node.inverse_scale_factor,
        };
        // Look before writing, or the list would seem to change in every frame.
        if view.height > 0.
            && let Some(rank) = contents.wanted
        {
            contents.wanted = None;
            view.reveal(rank);
            scroll.y = view.top;
        }
        if contents.view != view {
            contents.view = view;
        }
        let Some(book) = &reader.book else {
            return;
        };
        // A new panel has no rows yet, whether or not anything else is new.
        if !contents.is_changed() && !rows.is_empty() {
            return;
        }
        let (roll, mut node) = roll.into_inner();
        let height = px(Self::height(contents.order.len()));
        if node.height != height {
            node.height = height;
        }
        let shown = view.rows(contents.order.len());
        let mut missing: Vec<_> = shown
            .filter_map(|rank| {
                let &entry = contents.order.get(rank)?;
                Some(Row { entry, rank })
            })
            .collect();
        for (entity, mut row, _, _, mut node) in &mut rows {
            let Some(at) = missing.iter().position(|it| it.entry == row.entry)
            else {
                commands.entity(entity).despawn();
                continue;
            };
            // A search can move an entry, which keeps its text and its picture.
            let place = missing.swap_remove(at);
            if place.rank != row.rank {
                *row = place;
                node.top = place.top();
            }
        }
        commands.entity(roll).with_children(|list| {
            for row in missing {
                if let Some(entry) = book.entries.get(row.entry) {
                    let selected = reader.page == Some(entry.page);
                    library.row(list, row, entry, selected);
                }
            }
        });
    }
}

/// The text field above the list.
#[derive(Component)]
pub(super) struct SearchBox;

/// Tells what the empty field is for.
#[derive(Component)]
pub(super) struct Placeholder;

impl SearchBox {
    /// Mark the field while it takes the letters, and explain it while it is unused.
    pub(super) fn show(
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

    /// Show only the matches when the words in the field change.
    fn search(
        _: On<'_, '_, TextEditChange>,
        text: Single<'_, '_, &EditableText, With<Self>>,
        reader: Res<'_, Reader>,
        mut contents: ResMut<'_, Contents>,
        mut scroll: Single<'_, '_, &mut ScrollPosition, With<List>>,
    ) {
        // The caret moves through the same event.
        let query = text.value().to_string();
        if contents.query == query {
            return;
        }
        if let Some(book) = &reader.book {
            contents.query = query;
            contents.open(book);
            scroll.y = 0.;
        }
    }
}

impl Library<'_> {
    /// Add the field for the search with a word on what it does.
    pub(super) fn search(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        contents: &Contents,
    ) {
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
                    self.font.editor(&contents.query, Sheet::BODY, node),
                ))
                .observe(SearchBox::search);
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

    /// Add the scrolling area without any row, where the player has left it.
    pub(super) fn rows(
        &self,
        area: &mut ChildSpawnerCommands<'_>,
        contents: &Contents,
    ) {
        let list = area
            .spawn((
                List,
                ScrollArea,
                ScrollPosition(Vec2::Y * contents.view.top),
                Node {
                    width: percent(100),
                    height: percent(100),
                    overflow: Overflow::scroll_y(),
                    ..default()
                },
                children![(
                    Roll,
                    Node {
                        width: percent(100),
                        height: px(List::height(contents.order.len())),
                        flex_shrink: 0.,
                        ..default()
                    },
                )],
            ))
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
        entry: &Entry,
        selected: bool,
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
            Skin::Row { selected },
            Node {
                position_type: PositionType::Absolute,
                top: row.top(),
                width: percent(100),
                height: px(List::ROW),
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
}

#[cfg(test)]
mod tests {
    use bevy::ui::UiGlobalTransform;
    use voxelith_core::SlotRef;

    use super::super::{Panel, tests::Desk};
    use super::*;
    use crate::{MenuScreen, Settings, ui::Slot};
    use std::time::Instant;

    impl Desk {
        /// Read what the search looks for.
        fn query(&self) -> &str {
            &self.0.0.world().resource::<Contents>().query
        }

        /// Tell how far the list is scrolled.
        fn top(&mut self) -> f32 {
            let world = self.0.0.world_mut();
            let mut lists =
                world.query_filtered::<&ScrollPosition, With<List>>();
            lists.single(world).unwrap().y
        }

        /// Scroll the list until this row is at its upper edge, or as far as it goes.
        fn leaf(&mut self, rank: usize) {
            let world = self.0.0.world_mut();
            let mut lists =
                world.query_filtered::<&mut ScrollPosition, With<List>>();
            lists.single_mut(world).unwrap().y = rank as f32 * List::PITCH;
            self.0.0.update();
        }

        /// Bring the row of a page into view, if the list has one.
        pub(in crate::handbook) fn leaf_to(&mut self, page: Page) {
            let world = self.0.0.world();
            let book = world.resource::<Reader>().book.as_ref().unwrap();
            let mut order = world.resource::<Contents>().order.iter();
            let rank = order.position(|&at| book.entries[at].page == page);
            if let Some(rank) = rank {
                self.leaf(rank);
            }
        }

        /// List all titles that the search has left from top to bottom, and check that those
        /// in view have the right rows.
        pub(in crate::handbook) fn rows(&mut self) -> Vec<String> {
            let world = self.0.0.world_mut();
            let mut rows = world.query::<(&Row, &Node, &Children)>();
            let mut shown = Vec::new();
            for (row, node, parts) in rows.iter(world) {
                assert_eq!(node.top, row.top());
                let mut names =
                    parts.iter().filter_map(|part| world.get::<Text>(part));
                shown.push((row.rank, names.next().unwrap().0.clone()));
            }
            shown.sort();
            let contents = world.resource::<Contents>();
            let book = world.resource::<Reader>().book.as_ref().unwrap();
            let order = contents.order.iter();
            let titles: Vec<_> =
                order.map(|&at| book.entries[at].title.clone()).collect();
            let expected: Vec<_> = contents
                .view
                .rows(titles.len())
                .map(|rank| (rank, titles[rank].clone()))
                .collect();
            assert_eq!(shown, expected);
            titles
        }

        /// Open the handbook at a page, as if the player had aimed at the block.
        fn look_up(&mut self, page: Page) {
            let world = self.0.0.world_mut();
            world.resource_mut::<Reader>().page = Some(page);
            let mut screen = world.resource_mut::<NextState<MenuScreen>>();
            screen.set(MenuScreen::Handbook);
            self.0.0.update();
        }

        /// Check that the titles in view end before their rows do.
        fn check_titles(&mut self, language: &str, scale: f32) {
            let edge = |node: &ComputedNode, at: &UiGlobalTransform| {
                at.translation.x + node.size().x / 2.
            };
            let world = self.0.0.world_mut();
            let mut rows = world.query_filtered::<(
                &ComputedNode,
                &UiGlobalTransform,
                &Children,
            ), With<Row>>();
            let mut titles =
                world.query::<(&Text, &ComputedNode, &UiGlobalTransform)>();
            for (node, at, parts) in rows.iter(world) {
                let right = edge(node, at);
                for (text, node, at) in titles.iter_many(world, parts).flatten()
                {
                    // The layout rounds to whole pixels.
                    let space = (right - edge(node, at)) / scale;
                    assert!(space >= 7., "{language} {}: {space}", text.0);
                }
            }
        }
    }

    /// However far the list is scrolled, rows cover all of it that shows, and few exist.
    #[test]
    fn rows_exist_only_around_the_view() {
        let mut desk = Desk::new();
        desk.tap(KeyCode::KeyH);
        let count = desk.rows().len();
        assert!(count > 200, "{count}");
        for (width, height) in [(1280, 720), (880, 480), (1920, 1080)] {
            desk.0.resize(width, height);
            // The last step goes far past the end, where the layout stops.
            for rank in [0, 1, 7, count / 2, count - 9, count - 1, count * 2] {
                desk.leaf(rank);
                desk.rows();
                let area = desk.0.area::<List>();
                let world = desk.0.0.world_mut();
                let mut rows = world.query_filtered::<
                    (&ComputedNode, &UiGlobalTransform),
                    With<Row>,
                >();
                let rows: Vec<_> = rows
                    .iter(world)
                    .map(|(node, at)| crate::tests::Harness::rect(node, at))
                    .collect();
                assert!(rows.len() <= 28, "{} rows", rows.len());
                let [top, bottom] = [
                    rows.iter().map(|row| row.min.y).fold(f32::MAX, f32::min),
                    rows.iter().map(|row| row.max.y).fold(0., f32::max),
                ];
                let case = format!("{height} at {rank}: {top} to {bottom}");
                assert!(top <= area.min.y + 1., "{case}, {area:?}");
                assert!(bottom >= area.max.y - 1., "{case}, {area:?}");
            }
        }
    }

    /// Looking at the rows is not a reason to lay them out again in the next frame.
    #[test]
    fn a_resting_list_does_not_change() {
        let mut desk = Desk::new();
        desk.tap(KeyCode::KeyH);
        let changed = |desk: &mut Desk| {
            desk.0.0.update();
            let world = desk.0.0.world();
            world.resource_ref::<Contents>().last_changed()
        };
        // The first frames still measure the new panel.
        let ticks: Vec<_> = (0..6).map(|_| changed(&mut desk)).collect();
        assert_eq!(ticks[2..], [ticks[5]; 4]);
    }

    /// A step of the wheel moves the list by the same distance as before, and only the rows at
    /// both ends come and go.
    #[test]
    fn scrolling_keeps_the_rows_in_view() {
        let mut desk = Desk::new();
        desk.tap(KeyCode::KeyH);
        desk.leaf(100);
        let rows = |desk: &mut Desk| {
            let world = desk.0.0.world_mut();
            let mut rows = world.query::<(&Row, Entity)>();
            let rows = rows.iter(world).map(|(row, id)| (row.rank, id));
            rows.collect::<std::collections::BTreeMap<_, _>>()
        };
        let before = rows(&mut desk);
        let middle = desk.0.area::<List>().center();
        desk.0.drag(middle);
        let top = desk.top();
        desk.0.scroll(-1.);
        assert!(desk.top() > top, "{top}");
        desk.rows();
        let after = rows(&mut desk);
        assert_ne!(before, after);
        for (rank, id) in after.iter().filter(|(at, _)| before.contains_key(at))
        {
            assert_eq!(before[rank], *id);
        }
        // A search moves whatever both answers have in view.
        desk.search("石");
        let before = rows(&mut desk);
        let titles = desk.rows();
        desk.search("石刀");
        let after = rows(&mut desk);
        let mut moved = 0;
        for (rank, title) in desk.rows().iter().enumerate() {
            let old = titles.iter().position(|it| it == title).unwrap();
            if let Some((old, new)) = before.get(&old).zip(after.get(&rank)) {
                assert_eq!(old, new, "{title}");
                moved += 1;
            }
        }
        assert!(moved > 0);
    }

    /// Whoever opens the handbook again finds the list as it was, with the search and in any
    /// language, unless the page of something else has to show.
    #[test]
    fn the_list_opens_as_it_was_left() {
        let mut desk = Desk::new();
        desk.tap(KeyCode::KeyH);
        let all = desk.rows();
        desk.leaf(120);
        let top = desk.top();
        let reopen = |desk: &mut Desk| {
            desk.tap(KeyCode::KeyH);
            desk.tap(KeyCode::KeyH);
        };
        reopen(&mut desk);
        assert_eq!((desk.top(), desk.rows()), (top, all.clone()));
        assert_eq!(desk.page(), Some("base:first-day"));
        desk.search("石");
        assert_eq!(desk.top(), 0.);
        let found = desk.rows();
        assert!(found.len() > 30 && found.len() < all.len());
        desk.leaf(5);
        reopen(&mut desk);
        assert_eq!(desk.query(), "石");
        assert!((desk.top() - 5. * List::PITCH).abs() < 1e-3);
        assert_eq!(desk.rows(), found);
        let world = desk.0.0.world_mut();
        let mut fields =
            world.query_filtered::<&EditableText, With<SearchBox>>();
        assert_eq!(fields.single(world).unwrap().value(), "石");
        // The book is another one, but the search still means the same.
        desk.tap(KeyCode::KeyH);
        desk.speak("en_us");
        desk.tap(KeyCode::KeyH);
        assert_eq!(desk.query(), "石");
        let english = desk.rows();
        assert_eq!(english.len(), found.len());
        assert_ne!(english, found);
        desk.tap(KeyCode::KeyH);
        desk.speak("zh_cn");
        // A match only moves into view. Anything else ends the search.
        let page = |desk: &Desk, title: &str| {
            let book = desk.0.0.world().resource::<Reader>().book.as_ref();
            let mut entries = book.unwrap().entries.iter();
            entries.find(|it| it.title == title).unwrap().page
        };
        desk.tap(KeyCode::KeyH);
        let last = page(&desk, found.last().unwrap());
        let other = all.iter().rfind(|title| !found.contains(title)).unwrap();
        let other = page(&desk, other);
        desk.tap(KeyCode::KeyH);
        for (page, query, rows) in [(last, "石", &found), (other, "", &all)] {
            desk.look_up(page);
            desk.0.0.update();
            assert_eq!(&desk.rows(), rows);
            assert_eq!(desk.query(), query);
            let area = desk.0.area::<List>();
            let world = desk.0.0.world_mut();
            let mut rows = world.query_filtered::<(
                &Link,
                &Skin,
                &ComputedNode,
                &UiGlobalTransform,
            ), With<Row>>();
            let marked: Vec<_> = rows
                .iter(world)
                .filter(|(_, skin, ..)| {
                    matches!(skin, Skin::Row { selected: true })
                })
                .collect();
            let [(link, _, node, at)] = marked[..] else {
                panic!("{} marked rows", marked.len());
            };
            assert!(link.0 == page);
            let row = crate::tests::Harness::rect(node, at);
            assert!(row.min.y >= area.min.y - 1.);
            assert!(row.max.y <= area.max.y + 1.);
            desk.tap(KeyCode::KeyH);
            // The window may be another one by the time the book opens again.
            desk.0.resize(1280, 420);
        }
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
        assert_eq!(desk.query(), "he");
        // A click on a page gives the keys back.
        let page = Page::Item(desk.item("chest"));
        desk.click(page);
        desk.tap(KeyCode::KeyE);
        assert_eq!(desk.page(), None);
    }

    /// Words match titles first, in any language and any case.
    #[test]
    fn search_finds_titles_and_texts() {
        let mut desk = Desk::new();
        desk.tap(KeyCode::KeyH);
        let all = desk.rows();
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
                let count = desk.rows().len();
                for rank in (0..count).step_by(15) {
                    desk.leaf(rank);
                    desk.check_titles(language, scale);
                }
                desk.tap(KeyCode::KeyH);
            }
        }
    }

    /// Measure how long a player waits, and how much the interface holds by then. Run it
    /// alone with `--ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn measure_opening_and_searching() {
        let mut desk = Desk::new();
        // One step of the script: what a player does, and the frames in which it settles.
        let step = |desk: &mut Desk, name: &str, act: &dyn Fn(&mut Desk)| {
            let start = Instant::now();
            act(desk);
            let took = start.elapsed().as_secs_f64() * 1000.;
            (0..3).for_each(|_| desk.0.0.update());
            let start = Instant::now();
            (0..10).for_each(|_| desk.0.0.update());
            let frame = start.elapsed().as_secs_f64() * 100.;
            let world = desk.0.0.world_mut();
            let nodes = world.query::<&Node>().iter(world).count();
            println!("{name}: {took:.1} ms, then {frame:.2} ms, {nodes} nodes");
        };
        // The first frames of a session still build other things.
        (0..5).for_each(|_| desk.0.0.update());
        step(&mut desk, "closed", &|desk| desk.0.0.update());
        for language in ["zh_cn", "en_us", "zh_cn"] {
            desk.speak(language);
            println!("in {language}");
            for name in ["first opening", "second", "third"] {
                step(&mut desk, name, &|desk| desk.0.tap(KeyCode::KeyH));
                for words in ["石", "石刀", "stone", "zzz", ""] {
                    let name = format!("  search for {words:?}");
                    step(&mut desk, &name, &|desk| desk.search(words));
                }
                desk.tap(KeyCode::KeyH);
            }
        }
    }
}
