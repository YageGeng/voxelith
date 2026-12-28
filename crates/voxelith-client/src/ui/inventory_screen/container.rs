//! The slots of the open container and of the basket on the back, below their names.
use bevy::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockId, ChestSlots, Container, Content, SlotRef};

use super::{Frame, InventoryScreen, Section};
use crate::{
    ClientInventory,
    i18n::ItemNames,
    rooms::{Larder, Rate},
    ui::{Shown, Slot, UiFont, palette},
};

/// The panel beside the main one with the cells of the basket on the back.
#[derive(Component)]
pub(super) struct Bag;

impl Bag {
    /// Build the panel, which stands on the floor of the main one.
    pub(super) fn spawn(parent: &mut ChildSpawnerCommands<'_>, font: &UiFont) {
        parent
            .spawn((
                Self,
                Frame,
                Node {
                    display: Display::None,
                    flex_direction: FlexDirection::Column,
                    margin: UiRect::right(px(12)),
                    padding: UiRect::all(px(16)),
                    border: UiRect::all(px(2)),
                    ..default()
                },
                BorderColor::all(palette::EDGE),
                BackgroundColor(palette::PANEL.with_alpha(0.95)),
            ))
            .with_children(|bag| {
                ContainerGrid::spawn(
                    bag,
                    font,
                    Source::Basket,
                    Container::CARRIED_SLOTS as u8,
                    SlotRef::BasketCell,
                );
            });
    }

    /// Open the panel while a basket is on the back.
    pub(super) fn show(
        player: Res<'_, ClientInventory>,
        screen: Res<'_, InventoryScreen>,
        mut bag: Single<'_, '_, &mut Node, With<Self>>,
    ) {
        let worn = player.inventory.basket.is_some();
        let display =
            Display::shown(worn && Section::Storage.belongs_to(*screen));
        if bag.display != display {
            bag.display = display;
        }
    }
}

/// Which container a grid shows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    Chest,
    Basket,
}

impl Source {
    /// Look up the block that lays the slots out, while there is one.
    fn block(
        self,
        player: &ClientInventory,
        content: &Content,
    ) -> Option<BlockId> {
        match self {
            Self::Chest => player.chest.map(|chest| chest.block),
            Self::Basket => {
                let basket = player.inventory.basket?;
                content.items.def(basket.item)?.block
            },
        }
    }
}

/// The slots of a container below its name. A new grid has room for all of them.
#[derive(Component, TypedBuilder)]
pub(super) struct ContainerGrid {
    source: Source,
    title: Entity,
    /// Names what the upper and the lower half of the slots are for, if they differ.
    labels: [Entity; 2],
    /// The block that the slots are arranged for.
    #[builder(default)]
    arranged: Option<BlockId>,
}

impl ContainerGrid {
    /// Lay the slots of the open chest and of the basket out in rows below their names.
    pub(super) fn show(
        player: Res<'_, ClientInventory>,
        names: ItemNames<'_>,
        grids: Query<'_, '_, (&mut Self, &mut Node, &Children)>,
        mut cells: Query<'_, '_, &mut Node, Without<Self>>,
        mut titles: Query<'_, '_, &mut Text>,
    ) {
        for (mut grid, mut node, slots) in grids {
            // The name can also change while no container is open.
            if names.locale.is_changed() {
                grid.arranged = None;
            }
            // The last arrangement stays while the panel hides it.
            let block = grid.source.block(&player, &names.content.0);
            if block.is_none() || grid.arranged == block {
                continue;
            }
            let def = block.and_then(|block| names.content.0.blocks.def(block));
            let Some((def, container)) = def.zip(def.and_then(|d| d.container))
            else {
                continue;
            };
            let count = container.slots;
            grid.arranged = block;
            if let Ok(mut title) = titles.get_mut(grid.title) {
                title.0 = names.locale.block(def).to_uppercase();
            }
            for (half, label) in grid.labels.into_iter().enumerate() {
                let tag =
                    container.sections.and_then(|it| it.get(half).copied());
                let tag =
                    tag.and_then(|tag| names.content.0.items.tag_name(tag));
                if let Ok(mut text) = titles.get_mut(label) {
                    text.0 = tag.map_or_else(String::new, |tag| {
                        names.locale.text(&format!("tag.{tag}")).to_owned()
                    });
                }
                if let Ok(mut node) = cells.get_mut(label) {
                    node.display = Display::shown(tag.is_some());
                }
            }
            *node = Node {
                // Two rows leave the hands beside them as much room as three.
                min_height: px(Slot::span(3)),
                align_content: AlignContent::Center,
                ..InventoryScreen::grid_style(container.columns())
            };
            // A full chest leaves just enough room for the off-hand beside it.
            if usize::from(count) < ChestSlots::LEN {
                node.align_self = AlignSelf::Center;
            }
            // The labels come after all slots.
            let slots = slots.iter().filter(|it| !grid.labels.contains(it));
            for (index, slot) in (0..).zip(slots) {
                if let Ok(mut cell) = cells.get_mut(slot) {
                    cell.display = Display::shown(index < count);
                }
            }
        }
    }

    /// Put a grid that follows a container below the name of its block.
    pub(super) fn spawn(
        parent: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        source: Source,
        count: u8,
        region: fn(u8) -> SlotRef,
    ) {
        // No fixed text can name the blocks of all packs.
        let mut title = Entity::PLACEHOLDER;
        parent
            .spawn(Node {
                align_self: AlignSelf::Start,
                ..default()
            })
            .with_children(|line| {
                let name =
                    (Text::default(), InventoryScreen::heading_style(font));
                title = line.spawn(name).id();
                if source == Source::Chest {
                    line.spawn((
                        ContainerRate::default(),
                        Text::default(),
                        TextLayout::no_wrap(),
                        font.at(12.),
                        TextColor(palette::MUTED),
                        // The title alone sets the height, like the one of the off-hand.
                        Node {
                            position_type: PositionType::Absolute,
                            left: percent(100),
                            top: px(2),
                            margin: UiRect::left(px(12)),
                            ..default()
                        },
                    ));
                }
            });
        let grid = InventoryScreen::grid(parent, count / 3, count, region);
        // The slots flow around the rows that the labels take.
        let mut commands = parent.commands_mut().entity(grid);
        let mut labels = [Entity::PLACEHOLDER; 2];
        commands.with_children(|grid| {
            for (label, row) in labels.iter_mut().zip([1, 3]) {
                *label = grid
                    .spawn((
                        Text::default(),
                        TextLayout::no_wrap(),
                        font.at(12.),
                        TextColor(palette::TEXT),
                        Node {
                            display: Display::None,
                            grid_row: GridPlacement::start(row),
                            grid_column: GridPlacement::start_end(1, -1),
                            ..default()
                        },
                    ))
                    .id();
            }
        });
        commands.insert(
            Self::builder()
                .source(source)
                .title(title)
                .labels(labels)
                .build(),
        );
    }
}

/// How fast food spoils in the open container, as the text tells it.
#[derive(Component, Default)]
pub(super) struct ContainerRate(Option<Rate>);

impl ContainerRate {
    /// Tell how fast food spoils in the open container, right beside its name.
    pub(super) fn show(
        player: Res<'_, ClientInventory>,
        names: ItemNames<'_>,
        mut larder: Larder<'_>,
        label: Single<'_, '_, (&mut Text, &mut Self)>,
    ) {
        let (mut text, mut shown) = label.into_inner();
        let rate = player
            .larder(&names.content.0)
            .and_then(|(pos, factor)| larder.rate(pos, factor))
            .map(Rate::from);
        if shown.0 == rate && !names.locale.is_changed() {
            return;
        }
        shown.0 = rate;
        text.0 =
            rate.map_or_else(String::new, |rate| rate.words(&names.locale));
    }
}

#[cfg(test)]
mod tests {
    use bevy::ui::{RelativeCursorPosition, UiGlobalTransform};
    use voxelith_core::{BlockPos, GameMode};

    use super::super::{Catalog, GarmentPanel, Panel, SlotOutline};
    use super::*;
    use crate::{Settings, tests::Harness};

    /// Slots stand in three rows, or in two around the same middle. A small container stands in
    /// the middle of the panel, and a chest that opens after it looks as if nothing had happened.
    #[test]
    fn containers_arrange_their_own_slots() {
        let (mut session, _, _) = Harness::with_catalog();
        let world = session.0.world_mut();
        let mut cells = world.query_filtered::<(&Slot, &ComputedNode, &UiGlobalTransform), With<RelativeCursorPosition>>();
        let title = world
            .query::<&ContainerGrid>()
            .iter(world)
            .find(|grid| grid.source == Source::Chest)
            .unwrap()
            .title;
        let mut rects = |session: &Harness, area: fn(u8) -> SlotRef, count| {
            (0..count)
                .map(|index| {
                    // The hidden pot has cells for the first slots as well.
                    let (_, node, at) = cells
                        .iter(session.0.world())
                        .filter(|(slot, ..)| **slot == Slot::Cell(area(index)))
                        .max_by(|(_, a, _), (_, b, _)| {
                            a.size().x.total_cmp(&b.size().x)
                        })
                        .unwrap();
                    Rect::from_center_size(at.translation, node.size())
                })
                .collect::<Vec<_>>()
        };
        let mut first = None;
        // Chests also open in place of a vessel, and the other way round.
        for (code, rows, columns, names) in [
            ("base:chest", 3, 9, ["箱子", "CHEST"]),
            ("base:storage-vessel", 3, 4, ["储物罐", "STORAGE VESSEL"]),
            ("base:reed-chest", 2, 4, ["芦苇箱", "REED CHEST"]),
            ("base:chest", 3, 9, ["箱子", "CHEST"]),
        ] {
            session.player().chest = session.chest_view(code, 1);
            for (language, name) in ["zh_cn", "en_us"].into_iter().zip(names) {
                session.0.world_mut().resource_mut::<Settings>().language =
                    language.into();
                session.0.update();
                let shown = session.0.world().get::<Text>(title).unwrap();
                assert_eq!(shown.0, name);
            }
            let slots = rects(&session, SlotRef::Chest, 27);
            let (shown, hidden) = slots.split_at(rows * columns);
            assert!(hidden.iter().all(|slot| slot.size() == Vec2::ZERO));
            for (index, slot) in shown.iter().enumerate() {
                assert_eq!(slot.size(), Vec2::splat(Slot::SIZE), "{index}");
                let place = Vec2::new(
                    (index % columns) as f32,
                    (index / columns) as f32,
                );
                let step = slot.min - shown[0].min;
                assert!(step.abs_diff_eq(place * Slot::PITCH, 0.1), "{index}");
            }
            let hotbar = rects(&session, SlotRef::Hotbar, 10);
            let hand = rects(&session, |_| SlotRef::Offhand, 1)[0];
            let last = shown[shown.len() - 1];
            let middle = (shown[0].min.y + last.max.y) * 0.5;
            assert!((hand.center().y - middle).abs() <= 1.);
            if columns == 9 {
                assert!((shown[0].min.x - hotbar[0].min.x).abs() < 0.1);
                assert_eq!(*first.get_or_insert(slots.clone()), slots);
            } else {
                let center = |row: &[Rect]| {
                    (row[0].min.x + row[row.len() - 1].max.x) * 0.5
                };
                let shift = center(&shown[..columns]) - center(&hotbar);
                assert!(shift.abs() < 0.1, "{shift}");
            }
            // An open screen must not name or lay itself out again without a reason.
            let world = session.0.world_mut();
            // The first run of its own takes every resource for a new one.
            for _ in 0..2 {
                world.clear_trackers();
                world.run_system_cached(ContainerGrid::show).unwrap();
            }
            let mut nodes = world.query::<Ref<'_, Node>>();
            assert!(nodes.iter(world).all(|node| !node.is_changed()));
            let shown = world.entity(title).get_ref::<Text>().unwrap();
            assert!(!shown.is_changed());
        }
        // Another language counts for the same container, even if chosen while it was shut.
        let chest = session.player().chest.take();
        session.0.update();
        session.0.world_mut().resource_mut::<Settings>().language =
            "zh_cn".into();
        session.0.update();
        session.0.update();
        session.player().chest = chest;
        session.0.update();
        let shown = session.0.world().get::<Text>(title).unwrap();
        assert_eq!(shown.0, "箱子");
    }

    impl Harness {
        /// Measure every cell that the open screen shows.
        fn cells(&mut self) -> Vec<(SlotRef, Rect)> {
            let world = self.0.world_mut();
            world
                .query_filtered::<(&Slot, &ComputedNode, &UiGlobalTransform), With<RelativeCursorPosition>>()
                .iter(world)
                .filter_map(|(slot, node, at)| match slot {
                    Slot::Cell(slot) if node.size().min_element() > 0. => {
                        Some((*slot, Self::rect(node, at)))
                    },
                    _ => None,
                })
                .collect()
        }
    }

    /// The basket stands beside every kind of panel without covering or moving anything.
    #[test]
    fn baskets_fit_beside_every_panel() {
        let (mut session, _, _) = Harness::with_catalog();
        let basket = session.stack("base:basket", 1);
        // Two hundredths of a pixel are rounding, not an overlap.
        let apart = |a: Rect, b: Rect| a.intersect(b).inflate(-0.02).is_empty();
        for (width, height, ui_scale) in [
            (1280, 720, 1.),
            (1280, 720, 2.),
            (1920, 1080, 0.75),
            (1920, 1080, 1.),
            (1920, 1080, 2.),
            (880, 480, 1.),
            (1024, 576, 1.75),
        ] {
            session.0.world_mut().resource_mut::<Settings>().ui_scale =
                ui_scale;
            session.resize(width, height);
            let scale = session.0.world().resource::<UiScale>().0;
            let window = UVec2::new(width, height).as_vec2();
            let window = Rect::from_corners(Vec2::ZERO, window);
            for (mode, chest) in [
                (GameMode::Survival, None),
                (GameMode::Creative, None),
                (GameMode::Survival, Some("base:chest")),
                (GameMode::Creative, Some("base:chest")),
                (GameMode::Survival, Some("base:reed-chest")),
            ] {
                let context = format!("{width}x{height} {scale} {mode:?}");
                let context = format!("{context} {chest:?}");
                let view = chest.and_then(|code| session.chest_view(code, 1));
                let mut player = session.player();
                player.mode = mode;
                player.chest = view;
                player.inventory.basket = None;
                session.0.update();
                session.0.update();
                if !session.0.world().resource::<InventoryScreen>().is_open() {
                    session.0.update();
                    session.tap(KeyCode::KeyE);
                }
                let bare = session.area::<Panel>();
                assert_eq!(session.area::<Bag>().size(), Vec2::ZERO);
                let middle = bare.center() - window.center();
                // Only a wide catalog has to give way to the clothes in a narrow window.
                let worn = session.area::<GarmentPanel>().width();
                let room = (window.width() - bare.width()) * 0.5;
                if room >= worn + 24. * scale {
                    assert!(middle.abs().max_element() <= 1., "{context}");
                }

                session.player().inventory.basket = basket;
                session.0.update();
                session.0.update();
                let [panel, bag] =
                    [session.area::<Panel>(), session.area::<Bag>()];
                for area in [panel, bag] {
                    let shown = window.intersect(area).size();
                    assert!(
                        shown.abs_diff_eq(area.size(), 0.1),
                        "{context}: {area:?}"
                    );
                }
                assert!((panel.min.x - bag.max.x - 12. * scale).abs() <= 1.);
                assert!((panel.max.y - bag.max.y).abs() <= 1., "{context}");
                // It moves aside only as far as it has to.
                if mode == GameMode::Survival && scale <= 1. && width >= 1024 {
                    assert!((panel.min - bare.min).abs().max_element() <= 1.);
                }
                let cells = session.cells();
                let inside = |area: Rect, cell: Rect| {
                    area.contains(cell.min) && area.contains(cell.max)
                };
                // The clothes have a panel of their own above the basket.
                let worn = session.area::<GarmentPanel>();
                assert!(apart(worn, bag) && apart(worn, panel), "{context}");
                assert!(worn.width() > 0., "{context}");
                let shown = window.intersect(worn).size();
                assert!(shown.abs_diff_eq(worn.size(), 0.1), "{context}");
                let mut packed = 0;
                for (index, &(slot, cell)) in cells.iter().enumerate() {
                    let own = matches!(slot, SlotRef::BasketCell(_));
                    packed += u32::from(own);
                    let area = match slot {
                        SlotRef::BasketCell(_) => bag,
                        SlotRef::Garment(_) => worn,
                        _ => panel,
                    };
                    assert!(inside(area, cell), "{context}: {slot:?}");
                    for &(other, rect) in &cells[..index] {
                        assert!(apart(cell, rect), "{slot:?} {other:?}");
                    }
                }
                assert_eq!(packed, 12);
                let at = |slot| {
                    cells.iter().find(|(other, _)| *other == slot).unwrap().1
                };
                let [hand, back] = [SlotRef::Offhand, SlotRef::Basket].map(at);
                assert!((hand.center().x - back.center().x).abs() <= 1.);
                assert!((back.min.y - hand.max.y - 10. * scale).abs() <= 1.);
                // Three rows of four, with the last cell in the far corner.
                let step = at(SlotRef::BasketCell(11)).min
                    - at(SlotRef::BasketCell(0)).min;
                let far = Vec2::new(3., 2.) * Slot::PITCH * scale;
                assert!(step.abs_diff_eq(far, 1.), "{context}: {step}");
                let catalog = session.area::<Catalog>();
                assert_eq!(
                    catalog.width() > Slot::span(3) * scale - 1.,
                    mode == GameMode::Creative,
                    "{context}: {catalog:?}"
                );
                for &(slot, cell) in &cells {
                    assert!(apart(catalog, cell), "{context}: {slot:?}");
                }
                let world = session.0.world_mut();
                let mut labels =
                    world.query::<(&Text, &ComputedNode, &UiGlobalTransform)>();
                let titles: Vec<_> = labels
                    .iter(world)
                    .filter(|(text, node, _)| {
                        !text.0.is_empty() && node.size().min_element() > 0.
                    })
                    .map(|(text, node, at)| {
                        (text.0.clone(), Harness::rect(node, at))
                    })
                    .collect();
                assert!(titles.iter().any(|(text, _)| text == "手提篮"));
                for (text, title) in &titles {
                    for &(slot, cell) in &cells {
                        assert!(
                            apart(*title, cell),
                            "{context}: {text} {slot:?}"
                        );
                    }
                }
            }
        }
    }

    /// The outline waits in the empty slot, and the panel between its cells takes no throws.
    #[test]
    fn the_basket_slot_shows_what_belongs_there() {
        let (mut session, _, _) = Harness::with_catalog();
        let basket = session.stack("base:basket", 1);
        let world = session.0.world_mut();
        let mut outline = world.query::<(&SlotOutline, &Visibility)>();
        for worn in [None, basket] {
            session.player().inventory.basket = worn;
            session.0.update();
            session.0.update();
            for (outline, shown) in outline.iter(session.0.world()) {
                let filled = outline.0 == SlotRef::Basket && worn.is_some();
                assert_eq!(*shown == Visibility::Hidden, filled);
            }
        }
        let bag = session.area::<Bag>();
        let world = session.0.world_mut();
        let slot = world
            .query::<(&SlotOutline, &ComputedNode, &UiGlobalTransform)>()
            .iter(world)
            .find(|(outline, ..)| outline.0 == SlotRef::Basket)
            .map(|(_, node, at)| Harness::rect(node, at))
            .unwrap();
        assert_eq!(slot.size(), Vec2::splat(24.));
        session.player().inventory.cursor = session.stack("base:stone", 2);
        session.press(MouseButton::Left, bag.min + 5.);
        session.release(MouseButton::Left);
        assert!(session.actions().is_empty());
        // Knapping has no use for any of it.
        session
            .0
            .world_mut()
            .insert_resource(InventoryScreen::Shapes(BlockPos(IVec3::ZERO)));
        session.0.world_mut().run_system_cached(Bag::show).unwrap();
        let world = session.0.world_mut();
        let mut bags = world.query_filtered::<&Node, With<Bag>>();
        assert_eq!(bags.single(world).unwrap().display, Display::None);
    }
}
