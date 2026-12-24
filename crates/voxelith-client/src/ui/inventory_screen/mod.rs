//! Inventory layout, cursor ownership and presentation of the open container.
mod gesture;
mod input;
mod shapes;

use bevy::{
    camera::visibility::VisibilitySystems,
    ecs::system::SystemParam,
    prelude::*,
    ui::{RelativeCursorPosition, ui_layout_system},
    ui_widgets::{
        ControlOrientation, Scrollbar, ScrollbarDragState, ScrollbarThumb,
    },
};
use voxelith_core::{
    BlockPos, ChestSlots, GameMode, Inventory, InventoryAction, ItemId, SlotRef,
};
use voxelith_protocol::{Knap, KnapAction};

pub(crate) use self::shapes::ChooseShape;
use self::{
    input::{Ending, ScreenInput},
    shapes::ShapeRow,
};
use super::{Displayed, Slot, UiFont, palette};
use crate::{
    ClientContent, ClientInventory,
    hud::Hud,
    i18n::{ItemNames, LocalizedText},
    input::{Action, Fact, Input},
    interaction::Pointer,
    inventory::Actions,
    session::SessionResources,
};

/// The inventory owns the pointer until a key returns it to the world.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum InventoryScreen {
    #[default]
    Closed,
    /// Closed in this frame, so the key that closed it cannot also act in the world.
    JustClosed,
    /// The crafting grid above the backpack.
    Backpack,
    /// The opened chest above the backpack.
    Chest,
    /// Only the shapes that the blank in this cell can take.
    Shapes(BlockPos),
}

/// The split a held drag would make, drawn in place of the live inventory.
#[derive(Resource, Default)]
pub(super) struct SpreadPreview(pub(super) Option<ClientInventory>);

#[derive(Component)]
struct Overlay;

/// Share both display roots so death can dismiss the panel without predicting a close.
#[derive(SystemParam)]
pub(super) struct InventoryView<'w, 's> {
    pub screen: ResMut<'w, InventoryScreen>,
    hud: Single<'w, 's, &'static mut Node, (With<Hud>, Without<Overlay>)>,
    overlay: Single<'w, 's, &'static mut Node, With<Overlay>>,
    sections: SectionNodes<'w, 's>,
}

/// Kept apart from the display roots, whose nodes are borrowed at the same time.
type SectionNodes<'w, 's> = Query<
    'w,
    's,
    (&'static mut Node, &'static Section),
    (Without<Overlay>, Without<Hud>),
>;

impl InventoryView<'_, '_> {
    /// Apply the container and pointer state together before displaying either section.
    fn show(&mut self, screen: InventoryScreen, pointer: &mut Pointer<'_, '_>) {
        *self.screen = screen;
        pointer.set_capture(!screen.is_open());
        self.present(true);
    }

    /// Hide both displays while dead and restore only the active one during play.
    pub(super) fn present(&mut self, alive: bool) {
        let open = self.screen.is_open();
        self.hud.display = if alive && !open {
            Display::Flex
        } else {
            Display::None
        };
        self.overlay.display = if alive && open {
            Display::Flex
        } else {
            Display::None
        };
        for (mut node, section) in &mut self.sections {
            node.display = if section.belongs_to(*self.screen) {
                Display::Flex
            } else {
                Display::None
            };
        }
    }
}

/// The areas of the panel, which every screen combines in its own way.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum Section {
    Craft,
    Chest,
    /// The off-hand, the backpack and the hotbar below the first two.
    Storage,
    Shapes,
}

impl Section {
    /// Keep the crafting grid as the layout of a closed panel.
    fn belongs_to(self, screen: InventoryScreen) -> bool {
        match screen {
            InventoryScreen::Shapes(_) => self == Self::Shapes,
            InventoryScreen::Chest => {
                matches!(self, Self::Chest | Self::Storage)
            },
            _ => matches!(self, Self::Craft | Self::Storage),
        }
    }
}

#[derive(Component)]
struct Panel;
#[derive(Component)]
struct Catalog;

impl Catalog {
    // Leave room for the crafting controls beside the catalog at 1280×720.
    const COLUMNS: u8 = 8;
    const HEIGHT: f32 = 392.;

    /// Let the measured overflow control the bar, including when a hidden catalog collapses.
    fn sync_scrollbar(
        catalog: Single<
            '_,
            '_,
            &ComputedNode,
            (With<Self>, Changed<ComputedNode>),
        >,
        mut bar: Single<'_, '_, &mut Visibility, With<Scrollbar>>,
        mut thumb: Single<'_, '_, &mut ScrollbarDragState>,
    ) {
        let height = catalog.size().y;
        if height > 0. && catalog.content_size().y > height {
            bar.set_if_neq(Visibility::Inherited);
        } else {
            bar.set_if_neq(Visibility::Hidden);
            // Closing the overlay can capture the pointer before Bevy sees the release.
            if thumb.dragging {
                thumb.dragging = false;
            }
        }
    }
}

impl Slot {
    /// Keep the slots of a list in the UI tree only while there is something to list.
    ///
    /// Returns whether they came or went. Only slots may belong to the list, because Bevy
    /// removes `Children` with the last one.
    fn fill(
        mut list: EntityCommands<'_>,
        filled: bool,
        slots: Option<impl Iterator<Item = Self>>,
    ) -> bool {
        if slots.is_some() == filled {
            return false;
        }
        if let Some(slots) = slots {
            list.with_children(|list| {
                for slot in slots {
                    slot.spawn(list).insert(RelativeCursorPosition::default());
                }
            });
        } else {
            list.despawn_children();
        }
        true
    }
}

#[derive(Component)]
struct FloatingStack;
/// Cache only the inputs that affect the label, including displayed tenths of an hour.
#[derive(Component, Default)]
struct Tooltip(Option<(ItemId, Option<(u32, f64)>)>);

impl InventoryScreen {
    /// Every visible overlay owns the pointer.
    pub(crate) fn is_open(&self) -> bool {
        !matches!(self, Self::Closed | Self::JustClosed)
    }

    /// Skip pointer queries while gameplay owns the cursor.
    fn opened(screen: Option<Res<'_, Self>>) -> bool {
        // Run conditions can be evaluated even while the session is absent.
        screen.as_deref().is_some_and(Self::is_open)
    }

    /// Open the inventory with a key that was pressed in the world.
    fn open(
        mut view: InventoryView<'_, '_>,
        input: Res<'_, Input>,
        mut pointer: Pointer<'_, '_>,
    ) {
        if input.facts.has(Fact::World)
            && input.just_pressed(Action::ToggleInventory)
            // A chest that opened in this frame stays.
            && !view.screen.is_open()
        {
            view.show(Self::Backpack, &mut pointer);
        }
    }

    /// Follow the server: its snapshots open a chest and close a lost one.
    fn track_chest(
        mut view: InventoryView<'_, '_>,
        player: Res<'_, ClientInventory>,
        mut pointer: Pointer<'_, '_>,
    ) {
        // A chest can also replace an inventory opened while the request was under way.
        let next = match player.chest {
            Some(_) if *view.screen != Self::Chest => Self::Chest,
            None if *view.screen == Self::Chest => Self::JustClosed,
            _ => return,
        };
        view.show(next, &mut pointer);
    }

    /// Feed this frame's input to the open container, and drop its gesture at any other time.
    ///
    /// This also runs while the game is paused, or a held drag would go on afterwards.
    fn interact(
        mut view: InventoryView<'_, '_>,
        mut input: ScreenInput<'_, '_>,
        mut pointer: Pointer<'_, '_>,
        mut actions: Actions<'_>,
        mut knaps: MessageWriter<'_, Knap>,
    ) {
        if !view.screen.is_open() || !input.is_owner() {
            input.idle(&actions);
            return;
        }
        let Some(ending) = input.replay(&mut actions) else {
            return;
        };
        match (*view.screen, ending) {
            (Self::Shapes(pos), Ending::Chosen(output)) => {
                let action = KnapAction::Choose(output);
                knaps.write(Knap { pos, action });
            },
            // Nothing went into this screen, so nothing has to come back.
            (Self::Shapes(_), Ending::Closed) => {},
            _ => actions.send(InventoryAction::Close),
        }
        input.idle(&actions);
        view.show(Self::JustClosed, &mut pointer);
    }

    /// Let world input through again one frame after a close.
    fn settle(mut screen: ResMut<'_, Self>) {
        if *screen == Self::JustClosed {
            *screen = Self::Closed;
        }
    }

    /// Keep block slots in the UI tree only while the creative catalog is visible.
    fn show_catalog(
        mut commands: Commands<'_, '_>,
        screen: Res<'_, Self>,
        player: Res<'_, ClientInventory>,
        content: Res<'_, ClientContent>,
        catalog: Single<
            '_,
            '_,
            (Entity, &mut Node, Has<Children>),
            With<Catalog>,
        >,
    ) {
        let (entity, mut node, filled) = catalog.into_inner();
        let visible = matches!(*screen, Self::Backpack | Self::Chest)
            && player.mode == GameMode::Creative;
        let slots = visible.then(|| {
            let items = content.0.items.iter();
            items
                .filter(|(_, def)| def.block.is_some())
                .map(|(id, _)| Slot::Creative(id))
        });
        // Keep ScrollPosition on the container. Layout clamps only the computed offset.
        if Slot::fill(commands.entity(entity), filled, slots) {
            node.display = if visible {
                Display::Grid
            } else {
                Display::None
            };
        }
    }

    /// Position the carried stack and the hovered item name at the pointer.
    fn follow(
        (window, scale): (Single<'_, '_, &Window>, Res<'_, UiScale>),
        weather: Res<'_, crate::LocalWeather>,
        names: ItemNames<'_>,
        slots: Query<'_, '_, (&Displayed, &RelativeCursorPosition)>,
        mut floating: Single<'_, '_, &mut Node, With<FloatingStack>>,
        tooltip: Single<'_, '_, (&mut Text, &mut Visibility, &mut Tooltip)>,
    ) {
        let ItemNames { content, locale } = names;
        let (mut text, mut visibility, mut cached) = tooltip.into_inner();
        // The change is visible for one run only, which may not hover any item.
        if locale.is_changed() {
            cached.0 = None;
        }
        // Layout lengths grow with the interface scale, but the pointer does not.
        let Some(mouse) = window.cursor_position().map(|p| p / scale.0) else {
            if floating.display != Display::None {
                floating.display = Display::None;
            }
            return;
        };
        // Avoid scheduling layout while the cursor is stationary.
        let left = px(mouse.x - Slot::SIZE / 2.);
        let top = px(mouse.y - Slot::SIZE / 2.);
        if floating.display != Display::Flex
            || floating.left != left
            || floating.top != top
        {
            floating.display = Display::Flex;
            floating.left = left;
            floating.top = top;
        }
        // Reuse the rendered stack so hovering an output never matches the recipe twice.
        let hovered = slots
            .iter()
            .find(|(_, pos)| pos.cursor_over())
            .and_then(|(shown, _)| shown.0)
            .and_then(|stack| {
                Some((
                    stack.item,
                    content.0.items.def(stack.item)?,
                    stack.spoil,
                ))
            });
        if let Some((item, def, spoil)) = hovered {
            // Estimate game hours at the current temperature, without forecasting weather.
            let food = def.food.zip(spoil).map(|(food, minutes)| {
                let status = super::Freshness::from((food, minutes));
                let rate = weather.0.map_or(1., |local| {
                    voxelith_core::FoodDef::rate(local.temperature)
                });
                (status.fresh, minutes, status.remaining / rate)
            });
            // Match {:.1} rounding without allocating as the temperature drifts.
            let key = (
                item,
                food.map(|(_, minutes, hours)| {
                    (minutes, (f64::from(hours) * 10.).round_ties_even())
                }),
            );
            if cached.0 != Some(key) {
                cached.0 = Some(key);
                let mut label = locale.item(def).to_owned();
                if let Some((fresh, _, hours)) = food {
                    let line =
                        if fresh { "food.fresh" } else { "food.spoiling" };
                    label.push('\n');
                    label.push_str(
                        &locale
                            .format(line, &[("hours", format!("{hours:.1}"))]),
                    );
                }
                // Nothing else in the game tells that a stone can be laid down and shaped.
                if content.0.becomes_blank(def) {
                    label.push('\n');
                    label.push_str(locale.text("knapping.stone"));
                }
                // Unrelated preference edits also clear the cache, so keep the layout clean.
                text.set_if_neq(Text(label));
            }
            visibility.set_if_neq(Visibility::Inherited);
        } else {
            visibility.set_if_neq(Visibility::Hidden);
        }
    }

    /// Give the inventory and creative catalog the same pitch, with no trailing gap.
    fn grid_style(columns: u8) -> Node {
        Node {
            // Fractional UI scales can round a flex row just short of its last slot.
            display: Display::Grid,
            grid_template_columns: RepeatedGridTrack::px(
                i32::from(columns),
                Slot::SIZE,
            ),
            width: px(f32::from(columns) * (Slot::SIZE + Slot::GAP) - Slot::GAP),
            column_gap: px(Slot::GAP),
            row_gap: px(Slot::GAP),
            ..default()
        }
    }

    /// Keep fixed inventory regions in slot order across grid rows.
    fn grid(
        parent: &mut ChildSpawnerCommands<'_>,
        columns: u8,
        count: u8,
        region: fn(u8) -> SlotRef,
    ) {
        parent
            .spawn(Self::grid_style(columns))
            .with_children(|grid| {
                // Only inventory cells opt into pointer hit testing.
                for index in 0..count {
                    Slot::Cell(region(index))
                        .spawn(grid)
                        .insert(RelativeCursorPosition::default());
                }
            });
    }

    /// Build the three regions once and retain the same slots across open/close cycles.
    fn sections(
        parent: &mut ChildSpawnerCommands<'_>,
        layout: &Inventory,
        font: &UiFont,
    ) {
        // Keep section headings consistent with the hover tooltip's typeface.
        let heading = |parent: &mut ChildSpawnerCommands<'_>,
                       label: &'static str| {
            parent.spawn((
                LocalizedText::from(label),
                // Let the off-hand title extend into the heading margin on both sides.
                TextLayout::no_wrap(),
                font.at(14.),
                TextColor(palette::GOLD),
                Node {
                    margin: UiRect::bottom(px(6)),
                    ..default()
                },
            ));
        };
        // Match the fixed arrays in core even when the negotiated inventory is empty.
        let columns = layout.hotbar.len() as u8;
        let craft = layout.craft.len() as u8;
        parent
            .spawn((
                Section::Chest,
                Node {
                    display: Display::None,
                    flex_direction: FlexDirection::Column,
                    margin: UiRect::bottom(px(18)),
                    ..default()
                },
            ))
            .with_children(|chest| {
                heading(chest, "inventory.chest");
                let cells = ChestSlots::LEN as u8;
                Self::grid(chest, cells / 3, cells, SlotRef::Chest);
            });
        parent
            .spawn((
                Section::Craft,
                Node {
                    flex_direction: FlexDirection::Column,
                    ..default()
                },
            ))
            .with_children(|parent| {
                heading(parent, "inventory.crafting");
                parent
                    .spawn(Node {
                        align_items: AlignItems::Center,
                        column_gap: px(16),
                        margin: UiRect::bottom(px(18)),
                        ..default()
                    })
                    .with_children(|row| {
                        Self::grid(row, craft.isqrt(), craft, SlotRef::Craft);
                        row.spawn((
                            Text::new(">"),
                            font.at(26.),
                            TextColor(palette::GOLD),
                        ));
                        // The off-hand is a sibling of both sections so it survives a chest swap.
                        Slot::Cell(SlotRef::CraftOutput)
                            .spawn(row)
                            .insert(RelativeCursorPosition::default());
                    });
            });
        parent
            .spawn((
                Section::Shapes,
                Node {
                    display: Display::None,
                    flex_direction: FlexDirection::Column,
                    ..default()
                },
            ))
            .with_children(|shapes| {
                heading(shapes, "knapping.title");
                shapes.spawn((
                    ShapeRow,
                    Node {
                        column_gap: px(Slot::GAP),
                        ..default()
                    },
                ));
            });
        // A nine-column chest leaves exactly the last hotbar column free. Center the
        // title over that column without letting wider translations stretch the panel.
        parent
            .spawn((
                Section::Storage,
                Node {
                    position_type: PositionType::Absolute,
                    top: px(0),
                    right: px(0),
                    width: px(Slot::SIZE),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    ..default()
                },
            ))
            .with_children(|hand| {
                heading(hand, "inventory.offhand");
                // Match the middle row of both three-row grids without measuring the font.
                hand.spawn(Node {
                    height: px(3. * Slot::SIZE + 2. * Slot::GAP),
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|row| {
                    Slot::Cell(SlotRef::Offhand)
                        .spawn(row)
                        .insert(RelativeCursorPosition::default());
                });
            });
        parent
            .spawn((
                Section::Storage,
                Node {
                    flex_direction: FlexDirection::Column,
                    ..default()
                },
            ))
            .with_children(|parent| {
                heading(parent, "inventory.backpack");
                Self::grid(
                    parent,
                    columns,
                    layout.backpack.len() as u8,
                    SlotRef::Backpack,
                );
                parent.spawn(Node {
                    height: px(18),
                    ..default()
                });
                heading(parent, "inventory.hotbar");
                Self::grid(parent, columns, columns, SlotRef::Hotbar);
            });
    }

    /// Put the catalog beside the fixed panel and the pointer layer above both.
    fn spawn(
        mut commands: Commands<'_, '_>,
        player: Res<'_, ClientInventory>,
        mut screen: ResMut<'_, Self>,
        font: Res<'_, UiFont>,
    ) {
        // Creating the hidden overlay must leave the first frame of world input intact.
        *screen = Self::Closed;
        commands
            .spawn((
                Overlay,
                // Keep this root scoped to its world, including the saving screen.
                DespawnOnExit(crate::AppState::Session),
                Node {
                    display: Display::None,
                    width: percent(100),
                    height: percent(100),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                BackgroundColor(palette::OVERLAY.with_alpha(0.48)),
            ))
            .with_children(|root| {
                root.spawn((
                    Panel,
                    RelativeCursorPosition::default(),
                    Node {
                        padding: UiRect::all(px(22)),
                        column_gap: px(20),
                        border: UiRect::all(px(2)),
                        ..default()
                    },
                    BorderColor::all(palette::EDGE),
                    BackgroundColor(palette::PANEL.with_alpha(0.98)),
                ))
                .with_children(|panel| {
                    panel
                        .spawn(Node {
                            flex_direction: FlexDirection::Column,
                            ..default()
                        })
                        .with_children(|parent| {
                            Self::sections(parent, &player.inventory, &font)
                        });
                    // The scrollbar keeps the same target across catalog rebuilds.
                    let catalog = panel
                        .spawn((
                            Catalog,
                            RelativeCursorPosition::default(),
                            ScrollPosition::default(),
                            Node {
                                display: Display::None,
                                // Keep rows at the wheel's fixed pitch even in a short catalog.
                                align_content: AlignContent::Start,
                                height: px(Catalog::HEIGHT),
                                overflow: Overflow::scroll_y(),
                                ..Self::grid_style(Catalog::COLUMNS)
                            },
                        ))
                        .id();
                    // Center the track in the existing right padding to keep every slot in place.
                    panel.spawn((
                        Scrollbar::new(
                            catalog,
                            ControlOrientation::Vertical,
                            20.,
                        ),
                        Visibility::Hidden,
                        Node {
                            position_type: PositionType::Absolute,
                            top: px(22),
                            right: px(7),
                            width: px(8),
                            height: px(Catalog::HEIGHT),
                            ..default()
                        },
                        BackgroundColor(palette::DARK),
                        children![(
                            ScrollbarThumb::default(),
                            BackgroundColor(palette::MUTED)
                        )],
                    ));
                });
                root.spawn((
                    FloatingStack,
                    // The cursor layer must let the pointer reach the native scrollbar.
                    Pickable::IGNORE,
                    Node {
                        position_type: PositionType::Absolute,
                        ..default()
                    },
                ))
                .with_children(|pointer| {
                    Slot::Cursor.spawn(pointer).insert(Pickable::IGNORE);
                    pointer.spawn((
                        Tooltip::default(),
                        Pickable::IGNORE,
                        Visibility::Hidden,
                        Text::default(),
                        // Food status lines use the same system fallback as the HUD.
                        font.at(15.),
                        BackgroundColor(Color::srgba(0.015, 0.03, 0.04, 0.96)),
                        Node {
                            position_type: PositionType::Absolute,
                            left: px(36),
                            bottom: px(36),
                            padding: UiRect::axes(px(8), px(4)),
                            ..default()
                        },
                        TextLayout::no_wrap(),
                    ));
                });
            });
    }
}

pub(crate) struct InventoryPlugin;

impl Plugin for InventoryPlugin {
    /// Run inventory input after server corrections and before gameplay hotkeys and presentation.
    fn build(&self, app: &mut App) {
        use crate::{ClientSet, ClientState};
        // The session initializes the panel before play begins.
        app.session_resource::<InventoryScreen>()
            .session_resource::<SpreadPreview>()
            .add_message::<ChooseShape>()
            .add_systems(OnEnter(ClientState::Playing), InventoryScreen::spawn)
            .add_systems(
                PostUpdate,
                Catalog::sync_scrollbar
                    .after(ui_layout_system)
                    .before(VisibilitySystems::VisibilityPropagate),
            )
            .add_systems(
                Update,
                (
                    (
                        InventoryScreen::settle.in_set(ClientSet::Input),
                        InventoryScreen::track_chest.in_set(ClientSet::Input),
                        InventoryScreen::track_blank.in_set(ClientSet::Input),
                        InventoryScreen::interact,
                        InventoryScreen::open.in_set(ClientSet::Input),
                    )
                        .chain()
                        .before(ClientInventory::hotkeys),
                    // Apply slot spawns before painting icons on the opening frame.
                    (
                        InventoryScreen::show_catalog,
                        InventoryScreen::show_shapes,
                    )
                        .in_set(ClientSet::Present)
                        .before(Slot::refresh),
                    InventoryScreen::follow
                        .after(Slot::refresh)
                        .in_set(ClientSet::Present)
                        .run_if(InventoryScreen::opened),
                )
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Motion, Settings, tests::Harness};
    use bevy::{
        input::{
            ButtonState,
            mouse::{AccumulatedMouseMotion, MouseButtonInput},
        },
        math::Affine2,
        mesh::skinning::SkinnedMeshInverseBindposes,
        ui::UiGlobalTransform,
        window::{
            CursorGrabMode, CursorLeft, CursorMoved, CursorOptions, WindowEvent,
        },
    };
    use voxelith_core::{ClickButton, ContainerMenu, HeldSlot, ItemStack};
    use voxelith_protocol::InventoryRequest;

    impl Harness {
        /// Add a focused window to the headless session and open the real overlay with E.
        fn with_inventory() -> Self {
            let mut session = Self::bundled(None);
            // Keys count from the first whole frame of play.
            session.0.update();
            let world = session.0.world_mut();
            world.insert_resource(crate::i18n::Lang::bundled());
            let entity = world
                .query_filtered::<Entity, With<CursorOptions>>()
                .single(world)
                .unwrap();
            let mut window = Window {
                focused: true,
                ..default()
            };
            window.set_cursor_position(Some(Vec2::splat(240.)));
            world.entity_mut(entity).insert((
                window,
                CursorOptions {
                    visible: false,
                    grab_mode: CursorGrabMode::Locked,
                    ..default()
                },
            ));
            world.init_resource::<ButtonInput<MouseButton>>();
            world.resource_mut::<AccumulatedMouseMotion>().delta = Vec2::ONE;
            session.tap(KeyCode::KeyE);
            session
        }

        pub(super) const FRAME: Vec2 = Vec2::new(5., 5.);
        pub(super) const OUTSIDE: Vec2 = Vec2::new(-50., -50.);

        /// Place every slot in a synthetic layout, since no renderer computes one.
        pub(crate) fn at(slot: Slot) -> Vec2 {
            let (row, column) = match slot {
                Slot::Cell(SlotRef::Hotbar(i)) => (0, u16::from(i)),
                Slot::Cell(SlotRef::Backpack(i)) => (1, u16::from(i)),
                Slot::Cell(SlotRef::Craft(i)) => (2, u16::from(i)),
                Slot::Cell(SlotRef::Chest(i)) => (3, u16::from(i)),
                Slot::Cell(SlotRef::CraftOutput) => (4, 0),
                // Keep synthetic coordinates distinct for every protocol slot.
                Slot::Cell(SlotRef::Offhand) => (4, 1),
                Slot::Creative(item) => (5, item.0),
                Slot::Shape(item) => (6, item.0),
                Slot::Cursor => (7, 0),
            };
            Vec2::new(f32::from(column), row as f32) * 20. + 20.
        }

        /// Open the inventory over the synthetic layout.
        fn with_layout() -> Self {
            let mut session = Self::with_inventory();
            session.layout_inventory();
            session
        }

        /// Give the panel and all currently spawned slots synthetic hit boxes.
        pub(crate) fn layout_inventory(&mut self) {
            let world = self.0.world_mut();
            let mut slots = world.query::<(
                &Slot,
                &mut ComputedNode,
                &mut UiGlobalTransform,
            )>();
            for (&slot, mut node, mut transform) in slots.iter_mut(world) {
                node.size = Vec2::splat(10.);
                *transform = Affine2::from_translation(Self::at(slot)).into();
            }
            let mut panel = world.query_filtered::<(&mut ComputedNode, &mut UiGlobalTransform), With<Panel>>();
            let (mut node, mut transform) = panel.single_mut(world).unwrap();
            node.size = Vec2::splat(4000.);
            *transform = Affine2::from_translation(Vec2::splat(2000.)).into();
        }

        /// Run a session on the real UI stack, so layout and picking see every overlay.
        pub(in crate::ui) fn with_ui(mut app: App) -> Self {
            app.init_resource::<Assets<TextureAtlasLayout>>()
                .init_resource::<Assets<SkinnedMeshInverseBindposes>>()
                .add_plugins((
                    bevy::input::InputPlugin,
                    bevy::text::TextPlugin,
                    bevy::camera::visibility::VisibilityPlugin,
                    bevy::ui::UiPlugin,
                    bevy::ui_widgets::ButtonPlugin,
                    bevy::ui_widgets::ScrollbarPlugin,
                    bevy::picking::DefaultPickingPlugins,
                ));
            let mut session = Self::bundled_in(app, None);
            session.0.update();
            let window = session.window();
            let world = session.0.world_mut();
            world.insert_resource(crate::i18n::Lang::bundled());
            world.entity_mut(window).insert(bevy::window::PrimaryWindow);
            session
        }

        /// Lay out the real catalog headlessly and collect the expected registry order.
        fn with_catalog() -> (Self, Entity, Vec<ItemId>) {
            let mut session = Self::with_ui(Self::stores());
            session.player().mode = GameMode::Creative;
            let world = session.0.world_mut();
            let catalog = world
                .query_filtered::<Entity, With<Catalog>>()
                .single(world)
                .unwrap();
            let items = world
                .resource::<ClientContent>()
                .0
                .items
                .iter()
                .filter_map(|(id, def)| def.block.is_some().then_some(id))
                .collect();
            session.tap(KeyCode::KeyE);
            session.resize(1280, 720);
            (session, catalog, items)
        }

        /// Check every creative slot, including any left outside the catalog.
        pub(super) fn assert_catalog(&mut self, visible: bool) {
            let world = self.0.world_mut();
            let count = world
                .query::<&Slot>()
                .iter(world)
                .filter(|slot| matches!(slot, Slot::Creative(_)))
                .count();
            let (node, children) = world
                .query_filtered::<(&Node, Option<&Children>), With<Catalog>>()
                .single(world)
                .unwrap();
            if !visible {
                assert_eq!(count, 0);
                assert_eq!(node.display, Display::None);
                return;
            }
            assert_eq!(node.display, Display::Grid);
            let slots = children.unwrap();
            assert_eq!(count, slots.len());
            let mut blocks = world
                .resource::<ClientContent>()
                .0
                .items
                .iter()
                .filter_map(|(id, def)| def.block.is_some().then_some(id));
            for &slot in slots {
                let id = blocks.next().unwrap();
                assert!(world.get::<Slot>(slot) == Some(&Slot::Creative(id)));
                let shown = world.get::<Displayed>(slot).unwrap();
                assert_eq!(shown.0.unwrap().item, id);
                assert!(
                    world
                        .get::<Children>(slot)
                        .unwrap()
                        .iter()
                        .any(|child| world.get::<ImageNode>(child).is_some())
                );
            }
            assert_eq!(blocks.next(), None);
        }

        /// Keep the headless camera's render target in sync with the logical test window.
        pub(in crate::ui) fn resize(&mut self, width: u32, height: u32) {
            let id = self.window();
            let world = self.0.world_mut();
            let mut window = world.get_mut::<Window>(id).unwrap();
            window.resolution.set_physical_resolution(width, height);
            let physical_size = window.physical_size();
            let mut camera =
                world.query::<&mut Camera>().single_mut(world).unwrap();
            camera.computed.target_info =
                Some(bevy::camera::RenderTargetInfo {
                    physical_size,
                    ..default()
                });
            self.0.update();
        }

        /// Give the headless session a focused window, as the desktop would.
        pub(super) fn focus(&mut self) {
            let world = self.0.world_mut();
            let entity = world
                .query_filtered::<Entity, With<CursorOptions>>()
                .single(world)
                .unwrap();
            world.entity_mut(entity).insert(Window {
                focused: true,
                ..default()
            });
            world.init_resource::<ButtonInput<MouseButton>>();
        }

        /// Address events to the only window.
        fn window(&mut self) -> Entity {
            let world = self.0.world_mut();
            world
                .query_filtered::<Entity, With<Window>>()
                .single(world)
                .unwrap()
        }

        /// Deliver one window event in its own frame.
        fn event(&mut self, event: WindowEvent) {
            self.0.world_mut().write_message(event);
            self.0.update();
        }

        /// Move the pointer with or without a held button.
        pub(super) fn drag(&mut self, position: Vec2) {
            let window = self.window();
            // The platform updates the window too, so the carried icon follows the event.
            self.0
                .world_mut()
                .get_mut::<Window>(window)
                .unwrap()
                .set_cursor_position(Some(position));
            self.event(WindowEvent::CursorMoved(CursorMoved {
                window,
                position,
                delta: None,
            }));
        }

        /// Change one button at the last pointer position.
        pub(super) fn button(
            &mut self,
            button: MouseButton,
            state: ButtonState,
        ) {
            let window = self.window();
            self.event(WindowEvent::MouseButtonInput(MouseButtonInput {
                button,
                state,
                window,
            }));
        }

        /// Point and press, leaving the button held.
        pub(crate) fn press(&mut self, button: MouseButton, position: Vec2) {
            self.drag(position);
            self.button(button, ButtonState::Pressed);
        }

        /// Let go of a button wherever the pointer is.
        pub(crate) fn release(&mut self, button: MouseButton) {
            self.button(button, ButtonState::Released);
        }

        /// Set a modifier for the following events.
        fn hold(&mut self, key: KeyCode, held: bool) {
            if held {
                Self::press_key(&mut self.0, key);
            } else {
                Self::release_key(&mut self.0, key);
            }
            self.0.update();
        }

        /// Press and release a key within one frame.
        pub(super) fn tap(&mut self, key: KeyCode) {
            Self::press_key(&mut self.0, key);
            Self::release_key(&mut self.0, key);
            self.0.update();
        }

        /// Turn the wheel by whole notches for one frame.
        pub(super) fn scroll(&mut self, notches: f32) {
            Self::turn_wheel(&mut self.0, notches);
            self.0.update();
        }

        /// Advance the wall clock that separates double clicks.
        fn wait(&mut self, millis: u64) {
            let mut time = self.0.world_mut().resource_mut::<Time<Real>>();
            time.advance_by(std::time::Duration::from_millis(millis));
        }

        /// Borrow the predicted inventory.
        pub(super) fn player(&mut self) -> Mut<'_, ClientInventory> {
            self.0.world_mut().resource_mut::<ClientInventory>()
        }

        /// Build a fresh stack of a registered item.
        fn stack(&self, code: &str, count: u16) -> Option<ItemStack> {
            let content = &self.0.world().resource::<ClientContent>().0;
            ItemStack::fresh(content.items.id(code).unwrap(), count, content)
        }

        /// Drain requests between simulated clicks because the transport can retain multiple frames.
        pub(super) fn actions(&mut self) -> Vec<InventoryAction> {
            self.0
                .world_mut()
                .resource_mut::<Messages<InventoryRequest>>()
                .drain()
                .map(|request| request.action)
                .collect()
        }
    }

    /// Check both close bindings, including look suppression and predicted cursor cleanup.
    #[test]
    fn inventory_screen_toggles_cursor() {
        for key in [KeyCode::KeyE, KeyCode::Escape] {
            let mut session = Harness::with_inventory();
            let world = session.0.world_mut();
            let mut cursor = world.query::<&CursorOptions>();
            assert_eq!(
                *world.resource::<InventoryScreen>(),
                InventoryScreen::Backpack
            );
            assert!(cursor.single(world).unwrap().visible);
            assert_eq!(
                cursor.single(world).unwrap().grab_mode,
                CursorGrabMode::None
            );
            assert_eq!(world.resource::<Motion>().pose, Harness::POSE);
            let stone = world
                .resource::<ClientContent>()
                .0
                .items
                .id("base:stone")
                .unwrap();
            // Use stack defaults so non-food fixtures carry no spoilage.
            world.resource_mut::<ClientInventory>().inventory.cursor =
                Some(ItemStack::builder().item(stone).count(5).build());
            session.tap(key);
            assert_eq!(session.actions(), [InventoryAction::Close]);
            let world = session.0.world();
            assert!(!world.resource::<InventoryScreen>().is_open());
            assert_eq!(
                *world.resource::<InventoryScreen>(),
                InventoryScreen::JustClosed
            );
            assert!(!cursor.single(world).unwrap().visible);
            assert_eq!(
                cursor.single(world).unwrap().grab_mode,
                CursorGrabMode::Locked
            );
            assert!(
                world
                    .resource::<ClientInventory>()
                    .inventory
                    .cursor
                    .is_none()
            );
            session.0.update();
            assert_eq!(
                *session.0.world().resource::<InventoryScreen>(),
                InventoryScreen::Closed
            );
        }
    }

    /// A death with the panel open must not issue a close that changes kept items.
    #[test]
    fn death_dismisses_inventory_without_close() {
        use voxelith_core::{DamageCause, Vitals};
        use voxelith_protocol::{PlayerName, ReplicatedVitals};
        let mut session = Harness::with_inventory();
        let world = session.0.world_mut();
        let mut meters = Vitals::fresh();
        meters.dead = Some(DamageCause::Starvation);
        meters.health = 0.;
        world.spawn((PlayerName("Player".into()), ReplicatedVitals(meters)));
        session.tap(KeyCode::KeyE);
        assert!(session.actions().is_empty());
        let world = session.0.world_mut();
        assert_eq!(
            *world.resource::<InventoryScreen>(),
            InventoryScreen::Closed
        );
        assert_eq!(
            world
                .query_filtered::<&Node, With<Overlay>>()
                .single(world)
                .unwrap()
                .display,
            Display::None
        );
    }

    /// A hover follows the displayed stack through the fresh-to-decaying transition.
    #[test]
    fn food_tooltip_follows_spoilage() {
        let mut session = Harness::with_inventory();
        let world = session.0.world_mut();
        let item = world
            .resource::<ClientContent>()
            .0
            .items
            .id("base:blueberry")
            .unwrap();
        let mut slots = world.query::<(&Slot, &mut RelativeCursorPosition)>();
        slots
            .iter_mut(world)
            .find(|(slot, _)| **slot == Slot::Cell(SlotRef::Hotbar(0)))
            .unwrap()
            .1
            .cursor_over = true;
        let mut tooltip = world.query_filtered::<&Text, With<Tooltip>>();
        for (age, line) in [
            (0, "新鲜  剩余 120.0 游戏小时"),
            (96, "变质  剩余 24.0 游戏小时"),
        ] {
            session
                .0
                .world_mut()
                .resource_mut::<ClientInventory>()
                .inventory
                .hotbar[0] = Some(
                ItemStack::builder()
                    .item(item)
                    .count(1)
                    .spoil(Some(age * 60))
                    .build(),
            );
            session.0.update();
            assert_eq!(
                tooltip.single(session.0.world()).unwrap().0,
                format!("蓝莓\n{line}")
            );
        }

        // Weather can change between inventory snapshots. Repaint only at visible precision.
        use bevy::ecs::system::RunSystemOnce;
        let world = session.0.world_mut();
        let mut label = world.query_filtered::<Ref<'_, Text>, With<Tooltip>>();
        for (temperature, changed, hours) in
            [(20.001, false, "24.0"), (40., true, "9.6")]
        {
            world.resource_mut::<crate::LocalWeather>().0 =
                Some(crate::climate::WeatherSample {
                    latitude: voxelith_climate::Latitude::at(0, 80.),
                    temperature,
                    precipitation: 0.,
                });
            world.clear_trackers();
            world.run_system_once(InventoryScreen::follow).unwrap();
            let text = label.single(world).unwrap();
            assert_eq!(text.is_changed(), changed);
            assert!(text.0.contains(hours));
        }
    }

    /// A language change between two hovers of the same item must not reuse the old label.
    #[test]
    fn tooltip_relabels_after_unhovered_language_change() {
        let mut session = Harness::with_inventory();
        let world = session.0.world_mut();
        let items = &world.resource::<ClientContent>().0.items;
        let stone = items.id("base:stone").unwrap();
        world.resource_mut::<ClientInventory>().inventory.hotbar[0] =
            Some(ItemStack::builder().item(stone).count(1).build());
        let mut slots = world.query::<(&Slot, &mut RelativeCursorPosition)>();
        let mut tooltip = world.query_filtered::<&Text, With<Tooltip>>();
        for (language, hovered, expected) in [
            ("zh_cn", true, "石头\n对着地面按右键，打制石器"),
            ("en_us", false, "石头\n对着地面按右键，打制石器"),
            ("en_us", true, "Stone\nRight click the ground to knap it"),
        ] {
            let world = session.0.world_mut();
            let mut settings = world.resource_mut::<crate::Settings>();
            if settings.language != language {
                settings.language = language.into();
            }
            for (slot, mut position) in slots.iter_mut(world) {
                position.cursor_over =
                    hovered && *slot == Slot::Cell(SlotRef::Hotbar(0));
            }
            // The first frame only fills the slot that the next one hovers.
            session.0.update();
            session.0.update();
            assert_eq!(tooltip.single(session.0.world()).unwrap().0, expected);
        }
    }

    /// A stationary pointer must not invalidate layout, including after it leaves the window.
    #[test]
    fn stationary_cursor_keeps_layout_clean() {
        use bevy::ecs::system::RunSystemOnce;
        let mut session = Harness::with_inventory();
        let world = session.0.world_mut();
        let mut floating =
            world.query_filtered::<Ref<'_, Node>, With<FloatingStack>>();
        for position in [Some(Vec2::splat(100.)), None] {
            world
                .query::<&mut Window>()
                .single_mut(world)
                .unwrap()
                .set_cursor_position(position);
            world.run_system_once(InventoryScreen::follow).unwrap();
            world.clear_trackers();
            world.run_system_once(InventoryScreen::follow).unwrap();
            assert!(!floating.single(world).unwrap().is_changed());
        }
    }

    /// The carried stack stays under the pointer at every interface scale.
    #[test]
    fn floating_stack_follows_scaled_pointer() {
        use bevy::ecs::system::RunSystemOnce;
        let mut session = Harness::with_inventory();
        let world = session.0.world_mut();
        for scale in [0.75, 1., 2.] {
            world.insert_resource(UiScale(scale));
            world.run_system_once(InventoryScreen::follow).unwrap();
            let node = world
                .query_filtered::<&Node, With<FloatingStack>>()
                .single(world)
                .unwrap();
            for edge in [node.left, node.top] {
                let Val::Px(edge) = edge else {
                    panic!("absolute position");
                };
                // The fixture parks the pointer at 240 logical window pixels.
                let center = (edge + Slot::SIZE / 2.) * scale;
                assert!((center - 240.).abs() < 1e-3, "{center} at {scale}");
            }
        }
    }

    /// An outside click predicted against a full cursor may arrive after the cursor emptied.
    #[test]
    fn outside_click_never_drops_hotbar() {
        let mut session = Harness::with_layout();
        let stack = session.stack("base:stone", 5);
        let mut player = session.player();
        player.inventory.hotbar[0] = stack;
        let mut authoritative = player.inventory.clone();
        player.inventory.cursor = stack;
        session.press(MouseButton::Left, Harness::OUTSIDE);
        assert!(session.actions().is_empty());
        session.release(MouseButton::Left);
        let actions = session.actions();
        assert_eq!(actions, [InventoryAction::DropCursor { all: true }]);
        let world = session.0.world();
        let player = world.resource::<ClientInventory>();
        assert_eq!(player.inventory, authoritative);
        let ctx = player.context(&world.resource::<ClientContent>().0);
        // The server receives this click with an empty cursor and no open chest.
        ContainerMenu {
            inventory: &mut authoritative,
            chest: None,
            ctx: &ctx,
        }
        .apply(&actions[0])
        .unwrap();
        assert_eq!(authoritative.hotbar[0], stack);
    }

    /// The right button throws one item, and a drag that ends outside throws nothing.
    #[test]
    fn throws_need_a_whole_click_outside() {
        let mut session = Harness::with_layout();
        let stack = session.stack("base:stone", 5);
        session.player().inventory.cursor = stack;
        session.press(MouseButton::Right, Harness::OUTSIDE);
        session.release(MouseButton::Right);
        assert_eq!(
            session.actions(),
            [InventoryAction::DropCursor { all: false }]
        );
        session.press(MouseButton::Left, Harness::FRAME);
        session.drag(Harness::OUTSIDE);
        session.release(MouseButton::Left);
        // Leaving the window cancels the gesture instead of throwing.
        session.press(MouseButton::Left, Harness::OUTSIDE);
        let window = session.window();
        session.event(WindowEvent::CursorLeft(CursorLeft { window }));
        session.release(MouseButton::Left);
        assert!(session.actions().is_empty());
        assert_eq!(session.player().inventory.cursor.unwrap().count, 4);
    }

    /// Drive actual slot components through every button/modifier pair and a creative pick.
    #[test]
    fn slot_click_maps_to_action() {
        let mut session = Harness::with_layout();
        for slot in [
            SlotRef::Hotbar(9),
            SlotRef::Backpack(29),
            SlotRef::Craft(8),
            SlotRef::CraftOutput,
            // The off-hand is a normal hit target, including modified clicks.
            SlotRef::Offhand,
        ] {
            for (mouse, button) in [
                (MouseButton::Left, ClickButton::Left),
                (MouseButton::Right, ClickButton::Right),
            ] {
                for shift in [false, true] {
                    session.hold(KeyCode::ShiftRight, shift);
                    session.press(mouse, Harness::at(Slot::Cell(slot)));
                    session.release(mouse);
                    // The right button has no quick move.
                    let shift = shift && button == ClickButton::Left;
                    assert_eq!(
                        session.actions(),
                        [InventoryAction::Click {
                            slot,
                            button,
                            shift
                        }]
                    );
                }
            }
        }
        session.hold(KeyCode::ShiftRight, false);
        let block = session.stack("base:bricks", 1).unwrap().item;
        session.player().mode = GameMode::Creative;
        // The mode switch creates slots outside the initial synthetic layout.
        session.0.update();
        session.layout_inventory();
        session.press(MouseButton::Left, Harness::at(Slot::Creative(block)));
        session.release(MouseButton::Left);
        assert_eq!(session.actions(), [InventoryAction::CreativePick(block)]);
        assert_eq!(session.player().inventory.cursor.unwrap().item, block);
    }

    /// A left drag previews its split on the cells and sends it once on release.
    #[test]
    fn left_drag_previews_and_spreads() {
        let mut session = Harness::with_layout();
        let stack = session.stack("base:stone", 7);
        session.player().inventory.cursor = stack;
        let stack = session.stack("base:stick", 1);
        session.player().inventory.hotbar[1] = stack;
        let cells = [0, 1, 2, 3].map(SlotRef::Hotbar);
        session.press(MouseButton::Left, Harness::at(Slot::Cell(cells[0])));
        for cell in &cells[1..] {
            session.drag(Harness::at(Slot::Cell(*cell)));
        }
        assert!(session.actions().is_empty());
        let world = session.0.world_mut();
        let mut shown = world
            .query_filtered::<(&Slot, &Displayed), With<RelativeCursorPosition>>();
        let counts = cells.map(|cell| {
            let (_, shown) = shown
                .iter(world)
                .find(|(slot, _)| **slot == Slot::Cell(cell))
                .unwrap();
            shown.0.map(|stack| stack.count)
        });
        // The stick between them takes no share, and the live cells stay empty.
        assert_eq!(counts, [Some(2), Some(1), Some(2), Some(2)]);
        assert_eq!(session.player().inventory.hotbar[0], None);
        session.release(MouseButton::Left);
        assert_eq!(
            session.actions(),
            [InventoryAction::Spread(vec![cells[0], cells[2], cells[3]])]
        );
        let player = session.player();
        assert_eq!(player.inventory.cursor.unwrap().count, 1);
        assert_eq!(player.inventory.hotbar[3].unwrap().count, 2);
        assert!(session.0.world().resource::<SpreadPreview>().0.is_none());
    }

    /// Right drags drip one item per entry, starting with the cell they leave.
    #[test]
    fn right_drag_drips_single_items() {
        let mut session = Harness::with_layout();
        let stack = session.stack("base:stone", 9);
        session.player().inventory.cursor = stack;
        let stack = session.stack("base:stick", 1);
        session.player().inventory.hotbar[1] = stack;
        let at = |i| Harness::at(Slot::Cell(SlotRef::Hotbar(i)));
        session.press(MouseButton::Right, at(0));
        // The other button cannot interrupt a held drag.
        session.press(MouseButton::Left, at(0));
        assert!(session.actions().is_empty());
        for i in [1, 2, 0] {
            session.drag(at(i));
        }
        session.release(MouseButton::Right);
        let counts = session
            .player()
            .inventory
            .hotbar
            .map(|slot| slot.map_or(0, |stack| stack.count));
        assert_eq!(counts[..4], [2, 1, 1, 0]);
        assert_eq!(session.player().inventory.cursor.unwrap().count, 6);
        assert_eq!(session.actions().len(), 3);
    }

    /// An empty-handed left drag gathers its own kind, or quick-moves everything with Shift.
    #[test]
    fn left_sweep_gathers_or_moves() {
        let at = |i| Harness::at(Slot::Cell(SlotRef::Hotbar(i)));
        for shift in [false, true] {
            let mut session = Harness::with_layout();
            for (i, code) in ["base:stone", "base:stick", "base:stone"]
                .into_iter()
                .enumerate()
            {
                let stack = session.stack(code, 5);
                session.player().inventory.hotbar[i] = stack;
            }
            session.hold(KeyCode::ShiftLeft, shift);
            session.press(MouseButton::Left, at(0));
            session.drag(at(1));
            session.drag(at(2));
            session.release(MouseButton::Left);
            let inventory = session.player().inventory.clone();
            if shift {
                assert_eq!(inventory.hotbar, [None; 10]);
                assert_eq!(inventory.backpack[0].unwrap().count, 10);
            } else {
                assert_eq!(inventory.cursor.unwrap().count, 10);
                assert_eq!(inventory.hotbar[1].unwrap().count, 5);
            }
        }
    }

    /// Two quick presses collect or move all, while two slow ones stay single clicks.
    #[test]
    fn double_clicks_depend_on_time() {
        let at = |i| Harness::at(Slot::Cell(SlotRef::Hotbar(i)));
        for (shift, delay, expected) in [
            (false, 100, Some(InventoryAction::Collect)),
            (true, 100, None),
            (false, 300, None),
        ] {
            let mut session = Harness::with_layout();
            let stone = session.stack("base:stone", 5);
            session.player().inventory.hotbar[0] = stone;
            session.player().inventory.hotbar[7] = stone;
            session.hold(KeyCode::ShiftLeft, shift);
            session.press(MouseButton::Left, at(0));
            session.release(MouseButton::Left);
            session.wait(delay);
            session.press(MouseButton::Left, at(0));
            session.release(MouseButton::Left);
            let click = |shift| InventoryAction::Click {
                slot: SlotRef::Hotbar(0),
                button: ClickButton::Left,
                shift,
            };
            let second = match expected {
                Some(action) => action,
                None if shift => InventoryAction::QuickMoveAll {
                    slot: SlotRef::Hotbar(0),
                    item: stone.unwrap().item,
                },
                None => click(false),
            };
            assert_eq!(session.actions(), [click(shift), second]);
        }
    }

    /// With a stack in hand, a Shift sweep moves its kind away and keeps the hand as it is.
    #[test]
    fn quick_sweep_keeps_the_carried_stack() {
        let mut session = Harness::with_layout();
        let stone = session.stack("base:stone", 4);
        let stick = session.stack("base:stick", 1);
        let mut player = session.player();
        player.inventory.cursor = stone;
        player.inventory.hotbar[..3].copy_from_slice(&[stone, stick, stone]);
        let at = |i| Harness::at(Slot::Cell(SlotRef::Hotbar(i)));
        session.hold(KeyCode::ShiftLeft, true);
        session.press(MouseButton::Left, at(0));
        session.drag(at(1));
        session.drag(at(2));
        session.release(MouseButton::Left);
        let inventory = &session.player().inventory;
        assert_eq!(inventory.cursor, stone);
        assert_eq!(inventory.hotbar[..3], [None, stick, None]);
        assert_eq!(inventory.backpack[0].unwrap().count, 8);
    }

    /// Placing a stack with a double click takes it back together with its kind.
    #[test]
    fn double_click_on_an_empty_cell_collects() {
        let at = |i| Harness::at(Slot::Cell(SlotRef::Hotbar(i)));
        for (dragged, count) in [(false, 11), (true, 5)] {
            let mut session = Harness::with_layout();
            session.player().inventory.cursor = session.stack("base:stone", 5);
            session.player().inventory.hotbar[7] =
                session.stack("base:stone", 6);
            session.press(MouseButton::Left, at(0));
            if dragged {
                session.drag(Harness::FRAME);
            }
            session.release(MouseButton::Left);
            session.wait(100);
            session.press(MouseButton::Left, at(0));
            session.release(MouseButton::Left);
            let inventory = &session.player().inventory;
            assert_eq!(inventory.cursor.unwrap().count, count);
            assert_eq!(inventory.hotbar[0], None);
        }
    }

    /// One held button owns the pointer even after its click already happened.
    #[test]
    fn held_button_blocks_everything_else() {
        let mut session = Harness::with_layout();
        session.player().inventory.hotbar[0] = session.stack("base:stone", 8);
        let at = Harness::at(Slot::Cell(SlotRef::Hotbar(0)));
        session.press(MouseButton::Right, at);
        assert_eq!(session.actions().len(), 1);
        session.press(MouseButton::Left, at);
        session.release(MouseButton::Left);
        session.scroll(-1.);
        assert!(session.actions().is_empty());
        session.release(MouseButton::Right);
        session.press(MouseButton::Left, at);
        session.release(MouseButton::Left);
        assert_eq!(session.player().inventory.hotbar[0].unwrap().count, 8);
    }

    /// Bindings follow the conditions of the moment, for the close key and for the wheel too.
    #[test]
    fn container_bindings_follow_the_cell() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("keymap.json");
        std::fs::write(
            &path,
            r#"[
                {"context": "inventory && slot", "bindings": {
                    "r": "toggle_inventory", "e": null,
                    "wheel_down": "slot_primary"
                }}
            ]"#,
        )
        .unwrap();
        let mut session = Harness::with_layout();
        let world = session.0.world_mut();
        world.insert_resource(crate::input::Keymap::load(&path));
        session.player().inventory.cursor = session.stack("base:stone", 3);
        let slot = SlotRef::Hotbar(0);
        session.drag(Harness::at(Slot::Cell(slot)));
        // A notch is a whole click, so the next one starts afresh.
        session.scroll(-1.);
        session.wait(300);
        session.scroll(-1.);
        let click = InventoryAction::Click {
            slot,
            button: ClickButton::Left,
            shift: false,
        };
        assert_eq!(session.actions(), [click.clone(), click]);
        session.tap(KeyCode::KeyE);
        assert!(session.actions().is_empty());
        session.tap(KeyCode::KeyR);
        assert_eq!(session.actions(), [InventoryAction::Close]);
    }

    /// Every event of a slow frame counts once, in order, and for one screen only.
    #[test]
    fn slow_frames_keep_event_order() {
        let mut session = Harness::with_layout();
        session.player().inventory.hotbar[0] = session.stack("base:stone", 9);
        let slot = SlotRef::Hotbar(0);
        session.drag(Harness::at(Slot::Cell(slot)));
        for key in [KeyCode::KeyQ, KeyCode::ControlLeft, KeyCode::KeyE] {
            Harness::press_key(&mut session.0, key);
        }
        // This throw comes after the close, so it reaches neither screen.
        session.tap(KeyCode::KeyG);
        session.hold(KeyCode::ControlLeft, false);
        assert_eq!(
            session.actions(),
            [
                InventoryAction::Throw { slot, all: false },
                InventoryAction::Close
            ]
        );
        // The click that opens a screen must not go through to it.
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("keymap.json");
        std::fs::write(
            &path,
            r#"[{"context": "world", "bindings": {"mouse_left": "toggle_inventory"}}]"#,
        )
        .unwrap();
        let world = session.0.world_mut();
        world.insert_resource(crate::input::Keymap::load(&path));
        session.player().inventory.cursor = session.stack("base:stone", 3);
        let window = session.window();
        for state in [ButtonState::Pressed, ButtonState::Released] {
            session.0.world_mut().write_message(WindowEvent::from(
                MouseButtonInput {
                    button: MouseButton::Left,
                    state,
                    window,
                },
            ));
        }
        session.0.update();
        session.0.update();
        assert!(session.0.world().resource::<InventoryScreen>().is_open());
        assert!(session.actions().is_empty());
    }

    /// A pause ends the drag, and clicks on the pause page stay there.
    #[test]
    fn pause_cancels_the_gesture() {
        let mut session = Harness::with_layout();
        session.player().inventory.cursor = session.stack("base:stone", 8);
        let at = |i| Harness::at(Slot::Cell(SlotRef::Hotbar(i)));
        session.press(MouseButton::Left, at(0));
        session.drag(at(1));
        let split = |session: &Harness| {
            session.0.world().resource::<SpreadPreview>().0.is_some()
        };
        assert!(split(&session));
        session.0.insert_resource(crate::Paused(true));
        session.0.update();
        assert!(!split(&session));
        session.release(MouseButton::Left);
        session.button(MouseButton::Left, ButtonState::Pressed);
        // The page closes in the frame of another click.
        session.0.insert_resource(crate::Paused(false));
        session.0.update();
        session.drag(at(2));
        session.release(MouseButton::Left);
        assert!(session.actions().is_empty());
        assert_eq!(session.player().inventory.cursor.unwrap().count, 8);
    }

    /// A drag that rests on its cells must not redraw them in every frame.
    #[test]
    fn resting_drag_keeps_its_preview() {
        let mut session = Harness::with_layout();
        session.player().inventory.cursor = session.stack("base:stone", 8);
        let at = |i| Harness::at(Slot::Cell(SlotRef::Hotbar(i)));
        session.press(MouseButton::Left, at(0));
        session.drag(at(1));
        session.0.update();
        let tick = |session: &Harness| {
            let world = session.0.world();
            world.resource_ref::<SpreadPreview>().last_changed()
        };
        let before = tick(&session);
        session.0.update();
        assert_eq!(tick(&session), before);
        session.drag(at(2));
        assert_ne!(tick(&session), before);
    }

    /// Opening and closing each take one frame, including the icons on first display.
    #[test]
    fn creative_slots_follow_inventory_visibility() {
        let mut session = Harness::with_ui(Harness::stores());
        session.player().mode = GameMode::Creative;
        session.0.update();
        session.assert_catalog(false);
        session.tap(KeyCode::KeyE);
        session.assert_catalog(true);
        session.tap(KeyCode::KeyE);
        session.assert_catalog(false);
    }

    /// Switching modes while a chest is open changes only the creative catalog.
    #[test]
    fn creative_slots_follow_mode_in_an_open_chest() {
        let mut session = Harness::with_ui(Harness::stores());
        session.player().chest = Some(voxelith_protocol::ChestView {
            pos: voxelith_core::BlockPos(IVec3::ONE),
            slots: ChestSlots::default(),
        });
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

    /// Keep one labeled cell aligned with the output, outside the chest grid, at every scale.
    #[test]
    fn offhand_stays_in_place_when_the_chest_opens() {
        let (mut session, _, _) = Harness::with_catalog();
        let world = session.0.world_mut();
        let mut cells = world.query_filtered::<(&Slot, &ComputedNode, &UiGlobalTransform), With<RelativeCursorPosition>>();
        let mut headings = world.query_filtered::<(&Text, &ComputedNode, &UiGlobalTransform), With<LocalizedText>>();
        let mut panels = world.query_filtered::<&ComputedNode, With<Panel>>();
        for (language, title) in [("zh_cn", "副手"), ("en_us", "Off-hand")] {
            session.0.world_mut().resource_mut::<Settings>().language =
                language.into();
            for scale in [0.75, 1., 1.25, 1.5, 1.75, 2.] {
                session.0.world_mut().resource_mut::<Settings>().ui_scale =
                    scale;
                session.resize(1920, 1080);
                let mut center = None;
                for chest in [false, true] {
                    if chest {
                        session.player().chest =
                            Some(voxelith_protocol::ChestView {
                                pos: voxelith_core::BlockPos(IVec3::ONE),
                                slots: ChestSlots::default(),
                            });
                        session.0.update();
                    }
                    let world = session.0.world();
                    let mut rect = |slot| {
                        let (_, node, transform) = cells
                            .iter(world)
                            .find(|(source, ..)| **source == Slot::Cell(slot))
                            .unwrap();
                        Rect::from_center_size(
                            transform.translation,
                            node.size(),
                        )
                    };
                    let hand = rect(SlotRef::Offhand);
                    let neighbor = rect(if chest {
                        SlotRef::Chest(17)
                    } else {
                        SlotRef::CraftOutput
                    });
                    assert!(hand.width() > 0. && hand.min.x > neighbor.max.x);
                    assert!(
                        (hand.center().y - neighbor.center().y).abs() <= 1.
                    );
                    assert_eq!(
                        *center.get_or_insert(hand.center()),
                        hand.center()
                    );
                    let (_, label, at) = headings
                        .iter(world)
                        .find(|(text, ..)| text.0 == title)
                        .unwrap();
                    let title =
                        Rect::from_center_size(at.translation, label.size());
                    assert!(title.width() > 0. && title.max.y < hand.min.y);
                    // Both titles should center on the cell, clear of the catalog.
                    assert!((title.center().x - hand.center().x).abs() <= 1.);
                    assert!(
                        title.max.x
                            < rect(SlotRef::Hotbar(9)).max.x + 20. * scale
                    );
                    assert!(
                        panels
                            .single(world)
                            .unwrap()
                            .size()
                            .cmple(Settings::MIN_UI_SIZE * scale)
                            .all()
                    );
                }
                session.player().chest = None;
                session.0.update();
                session.tap(KeyCode::KeyE);
            }
        }
    }

    /// Include measured headings and the entire panel border in the scale budget.
    #[test]
    fn creative_panel_fits_the_minimum_area() {
        let (mut session, _, _) = Harness::with_catalog();
        let world = session.0.world_mut();
        let mut panels = world.query_filtered::<&ComputedNode, With<Panel>>();
        world.resource_mut::<Settings>().ui_scale = 2.;
        // Fractional limits must not wrap the last hotbar slot onto another row.
        // Include both the logical layout budget and the window backend's smallest size.
        for (width, height) in [
            (1280, 720),
            (1024, 576),
            (1920, 1080),
            (880, 480),
            (180, 120),
        ] {
            session.resize(width, height);
            let world = session.0.world();
            let size = panels.single(world).unwrap().size();
            let scale = world.resource::<UiScale>().0;
            let viewport = UVec2::new(width, height).as_vec2();
            let budget = (Settings::MIN_UI_SIZE * scale).min(viewport);
            assert!(
                size.min_element() > 0. && size.cmple(budget).all(),
                "{size} exceeds {budget} at {scale}"
            );
        }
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

    /// Each wheel event serves the place it happened over, and partial notches stay there.
    #[test]
    fn wheel_belongs_to_the_place_under_it() {
        let mut session = Harness::with_layout();
        session.player().mode = GameMode::Creative;
        session.player().inventory.hotbar[0] = session.stack("base:stone", 9);
        let world = session.0.world_mut();
        let mut catalog = world.query_filtered::<(
            &mut ComputedNode,
            &mut UiGlobalTransform,
        ), With<Catalog>>();
        let (mut node, mut transform) = catalog.single_mut(world).unwrap();
        node.size = Vec2::splat(100.);
        node.content_size = Vec2::new(100., 170.);
        *transform = Affine2::from_translation(Vec2::splat(3000.)).into();
        let slot = SlotRef::Hotbar(0);
        let cell = Harness::at(Slot::Cell(slot));
        session.drag(Harness::FRAME);
        session.scroll(-0.8);
        session.drag(cell);
        session.scroll(-0.3);
        assert!(session.actions().is_empty());
        // The notch and the move to the list share a frame.
        Harness::turn_wheel(&mut session.0, -1.);
        session.drag(Vec2::splat(3000.));
        assert_eq!(
            session.actions(),
            [InventoryAction::Scroll { slot, steps: 1 }]
        );
        let offset = |session: &mut Harness| {
            let world = session.0.world_mut();
            world
                .query_filtered::<&ScrollPosition, With<Catalog>>()
                .single(world)
                .unwrap()
                .0
                .y
        };
        assert!(offset(&mut session).abs() < 1e-3);
        session.scroll(-1.);
        assert!((offset(&mut session) - 44.).abs() < 1e-3);
        // Scrolling past the end leaves nothing to work off on the way back.
        session.scroll(-5.);
        session.scroll(1.);
        assert!((offset(&mut session) - 26.).abs() < 1e-3);
        assert!(session.actions().is_empty());
    }

    /// Another chest under the pointer ends the gesture that began over the first one.
    #[test]
    fn chest_switch_cancels_the_gesture() {
        let mut session = Harness::with_layout();
        let view = |x| voxelith_protocol::ChestView {
            pos: voxelith_core::BlockPos(IVec3::X * x),
            slots: ChestSlots::default(),
        };
        session.player().inventory.cursor = session.stack("base:stone", 8);
        session.player().chest = Some(view(1));
        // One frame opens the section, and the next one belongs to it.
        session.0.update();
        session.0.update();
        let at = |i| Harness::at(Slot::Cell(SlotRef::Chest(i)));
        session.press(MouseButton::Left, at(0));
        session.drag(at(1));
        session.player().chest = Some(view(2));
        session.release(MouseButton::Left);
        assert!(session.actions().is_empty());
        session.press(MouseButton::Left, at(0));
        session.release(MouseButton::Left);
        let mut requests = session
            .0
            .world_mut()
            .resource_mut::<Messages<InventoryRequest>>();
        let request = requests.drain().next().unwrap();
        assert_eq!(request.chest, Some(view(2).pos));
        // An answer that shows a third chest must not predict that click into it.
        let snapshot = voxelith_protocol::InventorySnapshot::builder()
            .ack(0)
            .inventory(
                Inventory::builder()
                    .cursor(session.stack("base:stone", 8))
                    .build(),
            )
            .mode(GameMode::Survival)
            .chest(Some(view(3)))
            .build();
        session.0.world_mut().write_message(snapshot);
        session.0.update();
        let player = session.player();
        assert_eq!(player.chest, Some(view(3)));
        assert_eq!(player.inventory.cursor.unwrap().count, 8);
    }

    /// Send X through the real event stream, including an earlier selection in the same frame.
    #[test]
    fn x_swaps_in_world_and_over_slots() {
        use SlotRef::{Backpack, Chest, Craft, CraftOutput, Hotbar};
        let mut session = Harness::with_layout();
        let stone = session.stack("base:stone", 3);
        let sticks = session.stack("base:stick", 5);
        let swap = |slot| InventoryAction::Swap {
            slot,
            with: HeldSlot::Offhand,
        };
        session.player().inventory.offhand = sticks;
        session.player().inventory.hotbar[2] = stone;
        session.tap(KeyCode::KeyE);
        assert_eq!(session.actions(), [InventoryAction::Close]);
        Harness::press_key(&mut session.0, KeyCode::Digit3);
        Harness::release_key(&mut session.0, KeyCode::Digit3);
        session.tap(KeyCode::KeyX);
        assert_eq!(
            session.actions(),
            [InventoryAction::Select(2), swap(Hotbar(2))]
        );
        let player = session.player();
        assert_eq!(
            (player.inventory.hotbar[2], player.inventory.offhand),
            (sticks, stone)
        );
        session.tap(KeyCode::KeyE);
        session.drag(Harness::FRAME);
        session.tap(KeyCode::KeyX);
        assert!(session.actions().is_empty());
        for slot in [Backpack(3), Craft(8), Hotbar(5)] {
            session.drag(Harness::at(Slot::Cell(slot)));
            session.tap(KeyCode::KeyX);
            assert_eq!(session.actions(), [swap(slot)]);
            assert_eq!(session.player().inventory.offhand, None);
            session.tap(KeyCode::KeyX);
            assert_eq!(session.actions(), [swap(slot)]);
            assert_eq!(session.player().inventory.offhand, stone);
        }
        // A matching second batch cannot merge into the equipped stack.
        session.player().inventory.offhand = None;
        session.player().inventory.craft[0] = session.stack("base:log-oak", 2);
        session.player().inventory.craft[1] =
            session.stack("base:stone-axe", 1);
        session.drag(Harness::at(Slot::Cell(CraftOutput)));
        session.tap(KeyCode::KeyX);
        assert_eq!(session.actions(), [swap(CraftOutput)]);
        let crafted = session.player().inventory.clone();
        assert_eq!(crafted.offhand, session.stack("base:planks", 4));
        assert_eq!(crafted.craft[0], session.stack("base:log-oak", 1));
        session.tap(KeyCode::KeyX);
        assert_eq!(session.player().inventory, crafted);
        session.actions();
        let mut chest = voxelith_protocol::ChestView {
            pos: voxelith_core::BlockPos(IVec3::ONE),
            slots: ChestSlots::default(),
        };
        chest.slots.0[26] = stone;
        session.player().chest = Some(chest);
        session.0.update();
        session.drag(Harness::at(Slot::Cell(Chest(26))));
        session.tap(KeyCode::KeyX);
        assert_eq!(session.actions(), [swap(Chest(26))]);
        let player = session.player();
        assert_eq!(player.inventory.selected, 2);
        assert_eq!(player.inventory.offhand, stone);
        assert_eq!(player.chest.unwrap().slots.0[26], crafted.offhand);
    }

    /// Even an unconditional player binding cannot swap a cell under a carried stack.
    #[test]
    fn x_does_nothing_while_carrying() {
        let mut session = Harness::with_layout();
        let slot = SlotRef::Backpack(2);
        let stone = session.stack("base:stone", 1);
        session.player().inventory.backpack[2] = stone;
        session.player().inventory.cursor = session.stack("base:stick", 3);
        session.drag(Harness::at(Slot::Cell(slot)));
        let before = session.player().inventory.clone();
        session.tap(KeyCode::KeyX);
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("keymap.json");
        std::fs::write(
            &path,
            r#"[{"bindings":{"x":null,"g":"swap_offhand"}}]"#,
        )
        .unwrap();
        session.0.insert_resource(crate::input::Keymap::load(&path));
        session.tap(KeyCode::KeyG);
        assert!(session.actions().is_empty());
        assert_eq!(session.player().inventory, before);
        session.player().inventory.cursor = None;
        session.tap(KeyCode::KeyX);
        assert!(session.actions().is_empty());
        session.tap(KeyCode::KeyG);
        assert_eq!(
            session.actions(),
            [InventoryAction::Swap {
                slot,
                with: HeldSlot::Offhand
            }]
        );
        assert_eq!(session.player().inventory.offhand, stone);
        session.tap(KeyCode::KeyE);
        session.actions();
        session.tap(KeyCode::KeyG);
        assert_eq!(session.player().inventory.hotbar[0], stone);
    }

    /// Exercise the same painted cells, clicks and wheel with both upper sections.
    #[test]
    fn offhand_slot_takes_all_gestures() {
        use MouseButton::{Left, Right};
        use SlotRef::{Backpack, Offhand};
        for chest in [false, true] {
            let mut session = Harness::with_layout();
            if chest {
                session.player().chest = Some(voxelith_protocol::ChestView {
                    pos: voxelith_core::BlockPos(IVec3::ONE),
                    slots: ChestSlots::default(),
                });
                session.0.update();
            }
            let stone = session.stack("base:stone", 8);
            let offhand = Harness::at(Slot::Cell(Offhand));
            let other = Harness::at(Slot::Cell(Backpack(7)));
            session.player().inventory.cursor = stone;
            session.press(Left, other);
            session.drag(offhand);
            assert_eq!(
                session
                    .0
                    .world()
                    .resource::<SpreadPreview>()
                    .0
                    .as_ref()
                    .and_then(|preview| preview.inventory.offhand)
                    .map(|stack| stack.count),
                Some(4)
            );
            session.release(Left);
            assert_eq!(
                session.actions(),
                [InventoryAction::Spread(vec![Backpack(7), Offhand])]
            );
            assert_eq!(session.player().inventory.offhand.unwrap().count, 4);
            session.press(Right, offhand);
            session.release(Right);
            assert_eq!(session.player().inventory.cursor.unwrap().count, 2);
            session.press(Right, offhand);
            session.drag(other);
            session.release(Right);
            assert_eq!(session.player().inventory.offhand.unwrap().count, 3);
            assert_eq!(session.player().inventory.cursor, None);
            // Sweep into the off-hand, then place and double click to collect.
            session.press(Left, other);
            session.drag(offhand);
            session.release(Left);
            assert_eq!(session.player().inventory.cursor, stone);
            session.press(Left, offhand);
            session.release(Left);
            session.player().inventory.backpack[7] = stone;
            session.press(Left, offhand);
            session.release(Left);
            assert_eq!(session.player().inventory.cursor.unwrap().count, 16);
            session.wait(300);
            session.press(Left, offhand);
            session.release(Left);
            session.scroll(-2.);
            assert_eq!(session.player().inventory.offhand.unwrap().count, 14);
            session.scroll(1.);
            assert_eq!(session.player().inventory.offhand.unwrap().count, 15);
            session.tap(KeyCode::Digit4);
            assert_eq!(session.player().inventory.hotbar[3].unwrap().count, 15);
            session.tap(KeyCode::Digit4);
            session.tap(KeyCode::KeyQ);
            assert_eq!(session.player().inventory.offhand.unwrap().count, 14);
            session.wait(300);
            session.hold(KeyCode::ShiftLeft, true);
            session.press(Left, offhand);
            session.release(Left);
            let player = session.player();
            assert_eq!(player.inventory.offhand, None);
            let destination = if chest {
                player.chest.unwrap().slots.0[0]
            } else {
                player.inventory.backpack[0]
            };
            assert_eq!(destination.unwrap().count, 15);
            let source = if chest {
                SlotRef::Chest(0)
            } else {
                Backpack(0)
            };
            session.press(Left, Harness::at(Slot::Cell(source)));
            session.release(Left);
            assert_eq!(session.player().inventory.offhand, None);
            assert_eq!(session.player().inventory.hotbar[0].unwrap().count, 15);
        }
    }

    /// Hover keys and the wheel address the cell under the pointer, never the selection.
    #[test]
    fn hover_shortcuts_replace_hotbar_keys() {
        let mut session = Harness::with_layout();
        let stack = session.stack("base:stone", 9);
        session.player().inventory.backpack[3] = stack;
        let slot = SlotRef::Backpack(3);
        session.drag(Harness::at(Slot::Cell(slot)));
        session.tap(KeyCode::KeyQ);
        session.scroll(-2.);
        session.scroll(1.);
        session.tap(KeyCode::Digit5);
        assert_eq!(
            session.actions(),
            [
                InventoryAction::Throw { slot, all: false },
                InventoryAction::Scroll { slot, steps: 2 },
                InventoryAction::Scroll { slot, steps: -1 },
                InventoryAction::Swap {
                    slot,
                    with: HeldSlot::Hotbar(4)
                },
            ]
        );
        assert_eq!(session.player().inventory.selected, 0);
        // Beside the cells, and with a stack in hand, the shortcuts do nothing.
        session.drag(Harness::FRAME);
        session.tap(KeyCode::KeyQ);
        let stack = session.stack("base:stone", 1);
        session.player().inventory.cursor = stack;
        session.drag(Harness::at(Slot::Cell(slot)));
        session.tap(KeyCode::Digit1);
        session.scroll(-1.);
        assert!(session.actions().is_empty());
        // Closing hands the same keys back to the hotbar.
        session.tap(KeyCode::KeyE);
        session.tap(KeyCode::Digit5);
        session.tap(KeyCode::KeyQ);
        session.scroll(-1.);
        assert_eq!(
            session.actions(),
            [
                InventoryAction::Close,
                InventoryAction::Select(4),
                InventoryAction::Drop { all: false },
                InventoryAction::Select(5),
            ]
        );
    }

    /// A snapshot opens the chest section, and the next one without a chest closes it.
    #[test]
    fn chest_screen_follows_snapshots() {
        let mut session = Harness::bundled(None);
        session
            .0
            .world_mut()
            .insert_resource(crate::i18n::Lang::bundled());
        session.focus();
        session.0.update();
        let pos = voxelith_core::BlockPos(IVec3::ONE);
        let slots = voxelith_core::ChestSlots::default();
        let display = |session: &mut Harness, section: Section| {
            let world = session.0.world_mut();
            world
                .query::<(&Node, &Section)>()
                .iter(world)
                .find(|(_, s)| **s == section)
                .unwrap()
                .0
                .display
        };
        for close in [false, true] {
            session.player().chest =
                Some(voxelith_protocol::ChestView { pos, slots });
            session.0.update();
            assert_eq!(
                *session.0.world().resource::<InventoryScreen>(),
                InventoryScreen::Chest
            );
            assert_eq!(display(&mut session, Section::Chest), Display::Flex);
            assert_eq!(display(&mut session, Section::Craft), Display::None);
            if close {
                session.tap(KeyCode::Escape);
                assert_eq!(session.actions(), [InventoryAction::Close]);
                assert!(session.player().chest.is_none());
            } else {
                session.player().chest = None;
                session.0.update();
                assert!(session.actions().is_empty());
            }
            assert_eq!(
                *session.0.world().resource::<InventoryScreen>(),
                InventoryScreen::JustClosed
            );
            session.0.update();
            assert_eq!(
                *session.0.world().resource::<InventoryScreen>(),
                InventoryScreen::Closed
            );
        }
        session.tap(KeyCode::KeyE);
        assert_eq!(display(&mut session, Section::Craft), Display::Flex);
        assert_eq!(display(&mut session, Section::Chest), Display::None);
    }

    /// Check layout and decorations on the real HUD, separately from the interactive slot.
    #[test]
    fn hud_shows_the_offhand_only_when_filled() {
        let (mut session, _, _) = Harness::with_catalog();
        session.tap(KeyCode::KeyE);
        let world = session.0.world_mut();
        let mut slots = world.query_filtered::<(
            &Slot,
            Ref<'_, Node>,
            &ComputedNode,
            &UiGlobalTransform,
            Option<&Children>,
        ), Without<RelativeCursorPosition>>();
        let food = session.stack("base:bolete", 6);
        let mut tool = session.stack("base:stone-pickaxe", 1).unwrap();
        tool.durability = Some(25);
        let mut first = None;
        let mut previous = None;
        for stack in [None, food, Some(tool), Some(tool), None, None] {
            session.player().inventory.offhand = stack;
            session.0.update();
            let world = session.0.world();
            let mut slot = |cell| {
                slots
                    .iter(world)
                    .find(|(source, ..)| **source == Slot::Cell(cell))
                    .unwrap()
            };
            let (_, _, main, hotbar, _) = slot(SlotRef::Hotbar(0));
            assert_eq!(
                *first.get_or_insert(hotbar.translation),
                hotbar.translation
            );
            let (_, node, hand, at, children) = slot(SlotRef::Offhand);
            // Even a different stack must not invalidate layout while the cell stays filled.
            if let Some((filled, tick)) = previous
                && filled == stack.is_some()
            {
                assert_eq!(node.last_changed(), tick);
            }
            previous = Some((stack.is_some(), node.last_changed()));
            if stack.is_none() {
                assert_eq!(hand.size(), Vec2::ZERO);
                assert!(children.is_none());
                continue;
            }
            assert_eq!(hand.size(), main.size());
            let delta = hotbar.translation - at.translation;
            assert!(delta.x > hand.size().x + Slot::GAP && delta.y.abs() < 1.);
            let children = children.unwrap();
            assert!(
                children
                    .iter()
                    .any(|child| world.get::<ImageNode>(child).is_some())
            );
            let label =
                children.iter().find_map(|child| world.get::<Text>(child));
            let fill = children
                .iter()
                .find_map(|child| world.get::<Children>(child))
                .unwrap()[0];
            let width = world.get::<Node>(fill).unwrap().width;
            if stack == food {
                assert_eq!(label.unwrap().0, "6");
                assert_eq!(width, percent(100));
            } else {
                assert!(label.is_none());
                assert_eq!(width, percent(25));
            }
        }
    }

    /// Inspect the real HUD children so counts, images, selection and wear all reach Bevy UI.
    #[test]
    fn hotbar_shows_count_and_durability() {
        let mut session = Harness::bundled(None);
        session.0.update();
        let world = session.0.world_mut();
        let items = &world.resource::<ClientContent>().0.items;
        let stone = items.id("base:stone").unwrap();
        let pick = items.id("base:stone-pickaxe").unwrap();
        let mut player = world.resource_mut::<ClientInventory>();
        player.inventory.hotbar[0] =
            Some(ItemStack::builder().item(stone).count(17).build());
        player.inventory.hotbar[1] = Some(
            ItemStack::builder()
                .item(pick)
                .count(1)
                .durability(Some(25))
                .build(),
        );
        session.0.update();
        let world = session.0.world_mut();
        let mut bar = world.query_filtered::<(&Slot, &Node, &BorderColor, Option<&Children>), Without<RelativeCursorPosition>>();
        let mut count = 0;
        for (source, node, border, children) in bar.iter(world) {
            let Slot::Cell(SlotRef::Hotbar(i)) = *source else {
                continue;
            };
            count += 1;
            assert_eq!((node.width, node.height), (px(40), px(40)));
            assert_eq!(*border == BorderColor::all(palette::GOLD), i == 0);
            if i >= 2 {
                assert!(children.is_none());
                continue;
            }
            let children = children.unwrap();
            assert!(
                children
                    .iter()
                    .any(|child| world.get::<ImageNode>(child).is_some())
            );
            let label =
                children.iter().find_map(|child| world.get::<Text>(child));
            if i == 0 {
                assert_eq!(label.unwrap().0, "17");
            } else {
                assert!(label.is_none());
                let fill = children
                    .iter()
                    .find_map(|child| world.get::<Children>(child))
                    .unwrap()
                    .iter()
                    .next()
                    .unwrap();
                assert_eq!(world.get::<Node>(fill).unwrap().width, percent(25));
            }
        }
        assert_eq!(count, 10);
    }
}
