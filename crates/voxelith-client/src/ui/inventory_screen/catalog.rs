//! Everything for the taking, beside the inventory of a creative player.
use bevy::{prelude::*, ui::RelativeCursorPosition};
use voxelith_core::GameMode;

use super::InventoryScreen;
use crate::{
    ClientContent, ClientInventory,
    ui::{ScrollTrack, Slot},
};

#[derive(Component)]
pub(super) struct Catalog;

/// The scrollbar of the catalog, unlike those of lists on other screens.
#[derive(Component)]
pub(super) struct CatalogBar;

impl Catalog {
    // Leave room for the crafting controls beside the catalog at 1280×720.
    const COLUMNS: u8 = 8;
    const HEIGHT: f32 = 392.;

    /// Keep these slots in the UI tree only while the creative catalog is visible.
    pub(super) fn show(
        mut commands: Commands<'_, '_>,
        screen: Res<'_, InventoryScreen>,
        player: Res<'_, ClientInventory>,
        content: Res<'_, ClientContent>,
        catalog: Single<'_, '_, (Entity, &mut Node, Has<Children>), With<Self>>,
    ) {
        let (entity, mut node, filled) = catalog.into_inner();
        let visible = matches!(
            *screen,
            InventoryScreen::Backpack
                | InventoryScreen::Chest
                | InventoryScreen::Pot
        ) && player.mode == GameMode::Creative;
        let slots =
            visible.then(|| content.0.items.catalog().map(Slot::Creative));
        // Keep ScrollPosition on the container. Layout clamps only the computed offset.
        if Slot::fill(commands.entity(entity), filled, slots) {
            node.display = if visible {
                Display::Grid
            } else {
                Display::None
            };
        }
    }

    /// Put the hidden list and its scrollbar at the right side of the panel.
    pub(super) fn spawn(panel: &mut ChildSpawnerCommands<'_>) {
        // The scrollbar keeps the same target across catalog rebuilds.
        let catalog = panel
            .spawn((
                Self,
                RelativeCursorPosition::default(),
                ScrollPosition::default(),
                Node {
                    display: Display::None,
                    // Keep rows at the wheel's fixed pitch even in a short catalog.
                    align_content: AlignContent::Start,
                    height: px(Self::HEIGHT),
                    overflow: Overflow::scroll_y(),
                    // A narrow window leaves fewer columns beside a basket.
                    grid_template_columns: RepeatedGridTrack::px(
                        GridTrackRepetition::AutoFill,
                        Slot::SIZE,
                    ),
                    // A hair more keeps fractional scales from losing the last column.
                    width: px(Slot::span(Self::COLUMNS) + 0.5),
                    min_width: px(0),
                    ..InventoryScreen::grid_style(Self::COLUMNS)
                },
            ))
            .id();
        // Center the track in the existing right padding to keep every slot in place.
        ScrollTrack::spawn(
            panel,
            catalog,
            Node {
                top: px(22),
                right: px(7),
                width: px(8),
                height: px(Self::HEIGHT),
                ..default()
            },
        )
        .insert(CatalogBar);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Harness;
    use bevy::ui_widgets::{Scrollbar, ScrollbarDragState, ScrollbarThumb};
    use voxelith_core::{InventoryAction, SlotRef};

    /// Opening and closing each take one frame, including the icons on first display.
    #[test]
    fn creative_slots_follow_inventory_visibility() {
        let mut session = Harness::with_ui(Harness::stores());
        session.player().mode = GameMode::Creative;
        session.0.update();
        session.assert_catalog(false);
        session.tap(KeyCode::KeyE);
        session.assert_catalog(true);
        // Meat comes from animals now, so nobody has to take it from here.
        let world = session.0.world_mut();
        let content = &world.resource::<ClientContent>().0;
        let meat = content.items.id("base:raw-meat").unwrap();
        let mut slots = world.query::<&Slot>();
        assert!(slots.iter(world).all(|it| *it != Slot::Creative(meat)));
        session.tap(KeyCode::KeyE);
        session.assert_catalog(false);
    }

    /// Switching modes while a chest is open changes only the creative catalog.
    #[test]
    fn creative_slots_follow_mode_in_an_open_chest() {
        let mut session = Harness::with_ui(Harness::stores());
        session.player().chest = session.chest_view("base:chest", 1);
        for mode in [GameMode::Survival, GameMode::Creative, GameMode::Survival]
        {
            session.player().mode = mode;
            session.0.update();
            assert_eq!(
                *session.0.world().resource::<InventoryScreen>(),
                InventoryScreen::Chest
            );
            session.assert_catalog(mode == GameMode::Creative);
        }
    }

    /// Rebuilding the slots must restore the requested and laid-out scroll offsets.
    #[test]
    fn catalog_keeps_scroll_across_reopening() {
        let (mut session, catalog, _) = Harness::with_catalog();
        let offset = |session: &Harness| {
            let world = session.0.world();
            let scroll = world.get::<ScrollPosition>(catalog).unwrap();
            let node = world.get::<ComputedNode>(catalog).unwrap();
            (scroll.y, node.scroll_position.y)
        };
        let center = session
            .0
            .world()
            .get::<UiGlobalTransform>(catalog)
            .unwrap()
            .translation;
        session.drag(center);
        session.scroll(-2.);
        let before = offset(&session);
        assert_eq!(before, (88., 88.));
        session.tap(KeyCode::KeyE);
        session.assert_catalog(false);
        session.tap(KeyCode::KeyE);
        session.assert_catalog(true);
        assert_eq!(offset(&session), before);
    }

    /// A replicated death dismisses the open catalog without a close key.
    #[test]
    fn death_removes_creative_slots() {
        use voxelith_core::{DamageCause, Vitals};
        use voxelith_protocol::{PlayerName, ReplicatedVitals};
        let (mut session, _, _) = Harness::with_catalog();
        session.assert_catalog(true);
        let mut meters = Vitals::fresh();
        meters.dead = Some(DamageCause::Starvation);
        meters.health = 0.;
        session
            .0
            .world_mut()
            .spawn((PlayerName("Player".into()), ReplicatedVitals(meters)));
        session.0.update();
        session.assert_catalog(false);
    }

    /// All rows, including the incomplete final row, keep the same pitch.
    #[test]
    fn catalog_wraps_into_eight_columns() {
        let (session, catalog, items) = Harness::with_catalog();
        let world = session.0.world();
        let slots = world.get::<Children>(catalog).unwrap();
        let center = |entity| {
            world.get::<UiGlobalTransform>(entity).unwrap().translation
        };
        assert!(slots.len() > 8);
        assert_eq!(slots.len(), items.len());
        let first = center(slots[0]);
        for (i, slot) in slots.iter().enumerate() {
            let offset = Vec2::new((i % 8) as f32, (i / 8) as f32) * 44.;
            assert_eq!(center(slot) - first, offset, "slot {i}");
        }
        assert_eq!(
            world.get::<ComputedNode>(catalog).unwrap().size(),
            Vec2::new(348., 392.)
        );
    }

    /// A list on another screen brings a scrollbar of its own, which must not keep the open
    /// inventory from hearing its input.
    #[test]
    fn another_scrollbar_changes_nothing() {
        use bevy::ui_widgets::ControlOrientation;
        let (mut session, catalog, _) = Harness::with_catalog();
        session.0.world_mut().spawn((
            Scrollbar::new(catalog, ControlOrientation::Vertical, 20.),
            Node::default(),
        ));
        let center = session
            .0
            .world()
            .get::<UiGlobalTransform>(catalog)
            .unwrap()
            .translation;
        session.drag(center);
        session.scroll(-1.);
        let scroll = session.0.world().get::<ScrollPosition>(catalog);
        assert!((scroll.unwrap().y - Slot::PITCH).abs() < 1e-3);
        session.tap(KeyCode::KeyE);
        session.assert_catalog(false);
    }

    /// Send real window events through picking so a transparent overlay cannot silently eat drags.
    #[test]
    fn scrollbar_follows_the_catalog() {
        let (mut session, catalog, _) = Harness::with_catalog();
        let world = session.0.world_mut();
        let (bar, track) =
            world.query::<(Entity, &Scrollbar)>().single(world).unwrap();
        assert_eq!(track.target, catalog);
        let thumb = world
            .query_filtered::<Entity, With<ScrollbarThumb>>()
            .single(world)
            .unwrap();
        let center = |session: &Harness, id| {
            let world = session.0.world();
            world.get::<UiGlobalTransform>(id).unwrap().translation
        };
        let offset = |session: &Harness| {
            session.0.world().get::<ScrollPosition>(catalog).unwrap().y
        };
        let visible = |session: &Harness| {
            let world = session.0.world();
            world.get::<InheritedVisibility>(thumb).unwrap().get()
                && world.get::<ComputedNode>(thumb).unwrap().size().y > 0.
        };
        assert!(visible(&session));
        let start = center(&session, thumb);
        session.drag(center(&session, catalog));
        session.scroll(-1.);
        assert!((offset(&session) - 44.).abs() < 1e-3);
        assert!(center(&session, thumb).y > start.y);
        session.press(MouseButton::Left, center(&session, thumb));
        session.drag(start + Vec2::Y * 60.);
        assert!(offset(&session) > 44., "drag did not reach the thumb");
        // Closing while the button is down must also end Bevy's drag.
        session.tap(KeyCode::KeyE);
        let world = session.0.world();
        assert!(!world.get::<ScrollbarDragState>(thumb).unwrap().dragging);
        session.release(MouseButton::Left);
        session.tap(KeyCode::KeyE);
        let before = offset(&session);
        session
            .press(MouseButton::Left, center(&session, bar) - Vec2::Y * 190.);
        session.release(MouseButton::Left);
        assert!(offset(&session) < before);
        session.player().mode = GameMode::Survival;
        session.0.update();
        assert!(!visible(&session));
        session.player().mode = GameMode::Creative;
        session.0.update();
        assert!(visible(&session));
        // Keep exactly nine rows. Despawning each cell updates the parent's child list.
        let world = session.0.world_mut();
        let overflow = world.get::<Children>(catalog).unwrap()[72..].to_vec();
        for cell in overflow {
            world.despawn(cell);
        }
        session.0.update();
        assert!(!visible(&session));
    }

    /// A press on the bar must never turn into a split, drip or outside throw.
    #[test]
    fn scrollbar_never_touches_the_inventory() {
        let (mut session, catalog, _) = Harness::with_catalog();
        let stack = session.stack("base:stone", 8);
        session.player().inventory.cursor = stack;
        let world = session.0.world_mut();
        let thumb = world
            .query_filtered::<&UiGlobalTransform, With<ScrollbarThumb>>()
            .single(world)
            .unwrap()
            .translation;
        let mut cells = world.query_filtered::<
            (&Slot, &UiGlobalTransform),
            With<RelativeCursorPosition>,
        >();
        let (_, cell) = cells
            .iter(world)
            .find(|(slot, _)| **slot == Slot::Cell(SlotRef::Hotbar(0)))
            .unwrap();
        let slot = cell.translation;
        for button in [MouseButton::Left, MouseButton::Right] {
            // After the first drag, the same starting point is over the exposed track.
            for end in [slot, Harness::OUTSIDE] {
                session.press(button, thumb);
                assert!(session.actions().is_empty());
                session.drag(end);
                session.release(button);
                assert!(session.actions().is_empty());
                assert_eq!(session.player().inventory.cursor, stack);
            }
        }
        // The carried icon must not obstruct the widget either.
        session.drag(thumb);
        session.scroll(100.);
        session.press(MouseButton::Left, thumb);
        session.drag(thumb + Vec2::Y * 40.);
        session.release(MouseButton::Left);
        let world = session.0.world();
        assert!(world.get::<ScrollPosition>(catalog).unwrap().y > 0.);
        assert!(session.actions().is_empty());
    }

    /// Wheel through the catalog and pick each block in registry order through the last slot.
    #[test]
    fn catalog_scrolls_to_its_last_item() {
        let (mut session, catalog, items) = Harness::with_catalog();
        // Two rows force real overflow even when the bundled pack fits in the full viewport.
        session
            .0
            .world_mut()
            .get_mut::<Node>(catalog)
            .unwrap()
            .height = px(84);
        session.0.update();
        let world = session.0.world();
        let first = world.get::<Children>(catalog).unwrap()[0];
        let origin = world.get::<UiGlobalTransform>(first).unwrap().translation;
        for (row, entries) in items.chunks(8).enumerate() {
            if row >= 2 {
                // Overshoot the last row to exercise clamping with a partial row.
                session.scroll(if row + 1 == items.len().div_ceil(8) {
                    -100.
                } else {
                    -1.
                });
            }
            for (column, &id) in entries.iter().enumerate() {
                let offset = Vec2::new(column as f32, row.min(1) as f32) * 44.;
                session.press(MouseButton::Left, origin + offset);
                session.release(MouseButton::Left);
                assert_eq!(
                    session.actions(),
                    [InventoryAction::CreativePick(id)]
                );
            }
        }
    }
}
