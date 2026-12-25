//! Inventory layout, cursor ownership and presentation of the open container.
mod catalog;
mod gesture;
mod input;
mod shapes;
mod tooltip;

use bevy::{
    camera::visibility::VisibilitySystems,
    ecs::system::SystemParam,
    prelude::*,
    ui::{RelativeCursorPosition, ui_layout_system},
};
use voxelith_core::{
    BlockId, BlockPos, ChestSlots, Inventory, InventoryAction, SlotRef,
};
use voxelith_protocol::{Craft, CraftAction};

pub(crate) use self::shapes::ChooseShape;
use self::{
    catalog::Catalog,
    input::{Ending, ScreenInput},
    shapes::{ShapeRow, ShapeTitle},
    tooltip::Tooltip,
};
use super::{Slot, UiFont, palette};
use crate::{
    ClientInventory,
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

/// The slots of a container, arranged for this block. A new grid has room for a chest.
#[derive(Component, Default)]
struct ChestGrid(Option<BlockId>);

/// The heading above them, which is the name of the block.
#[derive(Component)]
struct ChestTitle;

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

    /// Lay the slots of the open container out in three rows below its name.
    fn show_chest(
        player: Res<'_, ClientInventory>,
        names: ItemNames<'_>,
        grid: Single<'_, '_, (&mut ChestGrid, &mut Node, &Children)>,
        mut cells: Query<'_, '_, &mut Node, (With<Slot>, Without<ChestGrid>)>,
        mut title: Single<'_, '_, &mut Text, With<ChestTitle>>,
    ) {
        let (mut arranged, mut node, slots) = grid.into_inner();
        // The name can also change while no container is open.
        if names.locale.is_changed() {
            arranged.0 = None;
        }
        // The last arrangement stays while the panel hides it.
        let Some(block) = player.chest.map(|chest| chest.block) else {
            return;
        };
        if arranged.0 == Some(block) {
            return;
        }
        let Some(def) = names.content.0.blocks.def(block) else {
            return;
        };
        let Some(count) = def.container.map(|container| container.slots) else {
            return;
        };
        arranged.0 = Some(block);
        title.0 = names.locale.block(def).to_uppercase();
        *node = Self::grid_style(count / 3);
        // A full chest leaves just enough room for the off-hand beside it.
        if usize::from(count) < ChestSlots::LEN {
            node.align_self = AlignSelf::Center;
        }
        for (index, &slot) in (0..).zip(slots) {
            if let Ok(mut cell) = cells.get_mut(slot) {
                cell.display = if index < count {
                    Display::Flex
                } else {
                    Display::None
                };
            }
        }
    }

    /// Feed this frame's input to the open container, and drop its gesture at any other time.
    ///
    /// This also runs while the game is paused, or a held drag would go on afterwards.
    fn interact(
        mut view: InventoryView<'_, '_>,
        mut input: ScreenInput<'_, '_>,
        mut pointer: Pointer<'_, '_>,
        mut actions: Actions<'_>,
        mut crafts: MessageWriter<'_, Craft>,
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
                let action = CraftAction::Choose(output);
                crafts.write(Craft { pos, action });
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

    /// Give the inventory and creative catalog the same pitch, with no trailing gap.
    fn grid_style(columns: u8) -> Node {
        Node {
            // Fractional UI scales can round a flex row just short of its last slot.
            display: Display::Grid,
            grid_template_columns: RepeatedGridTrack::px(
                i32::from(columns),
                Slot::SIZE,
            ),
            width: px(Slot::span(columns)),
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
    ) -> Entity {
        let mut grid = parent.spawn(Self::grid_style(columns));
        grid.with_children(|grid| {
            // Only inventory cells opt into pointer hit testing.
            for index in 0..count {
                Slot::Cell(region(index))
                    .spawn(grid)
                    .insert(RelativeCursorPosition::default());
            }
        });
        grid.id()
    }

    /// Build the three regions once and retain the same slots across open/close cycles.
    fn sections(
        parent: &mut ChildSpawnerCommands<'_>,
        layout: &Inventory,
        font: &UiFont,
    ) {
        // Keep section headings consistent with the hover tooltip's typeface.
        let style = || {
            (
                // Let the off-hand title extend into the heading margin on both sides.
                TextLayout::no_wrap(),
                font.at(14.),
                TextColor(palette::GOLD),
                Node {
                    margin: UiRect::bottom(px(6)),
                    ..default()
                },
            )
        };
        let heading = |parent: &mut ChildSpawnerCommands<'_>,
                       label: &'static str| {
            parent.spawn((LocalizedText::from(label), style())).id()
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
                // No fixed text can name the blocks of all packs.
                chest.spawn((ChestTitle, Text::default(), style()));
                let cells = ChestSlots::LEN as u8;
                let grid = Self::grid(chest, cells / 3, cells, SlotRef::Chest);
                chest
                    .commands_mut()
                    .entity(grid)
                    .insert(ChestGrid::default());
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
                let title = heading(shapes, "knapping.title");
                shapes.commands_mut().entity(title).insert(ShapeTitle);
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
                    height: px(Slot::span(3)),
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
                    Catalog::spawn(panel);
                });
                Tooltip::spawn(root, &font);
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
                        InventoryScreen::interact
                            .run_if(in_state(ClientState::Playing)),
                        InventoryScreen::open.in_set(ClientSet::Input),
                    )
                        .chain()
                        .before(ClientInventory::hotkeys),
                    // Apply slot spawns before painting icons on the opening frame.
                    (
                        Catalog::show,
                        InventoryScreen::show_chest,
                        InventoryScreen::show_shapes,
                    )
                        .in_set(ClientSet::Present)
                        .before(Slot::refresh),
                    Tooltip::follow
                        .after(Slot::refresh)
                        .in_set(ClientSet::Present)
                        .run_if(InventoryScreen::opened),
                ),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ClientContent, Motion, Settings, tests::Harness, ui::Displayed,
    };
    use bevy::{
        input::{
            ButtonState,
            mouse::{AccumulatedMouseMotion, MouseButtonInput},
        },
        math::Affine2,
        mesh::skinning::SkinnedMeshInverseBindposes,
        ui::UiGlobalTransform,
        window::{CursorGrabMode, CursorMoved, CursorOptions, WindowEvent},
    };
    use voxelith_core::{GameMode, ItemId, ItemStack};
    use voxelith_protocol::{ChestView, InventoryRequest};

    impl Harness {
        /// Add a focused window to the headless session and open the real overlay with E.
        pub(crate) fn with_inventory() -> Self {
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

        pub(crate) const FRAME: Vec2 = Vec2::new(5., 5.);
        pub(crate) const OUTSIDE: Vec2 = Vec2::new(-50., -50.);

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
        pub(crate) fn with_layout() -> Self {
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
        pub(crate) fn with_ui(mut app: App) -> Self {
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
        pub(crate) fn with_catalog() -> (Self, Entity, Vec<ItemId>) {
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
        pub(crate) fn assert_catalog(&mut self, visible: bool) {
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
        pub(crate) fn resize(&mut self, width: u32, height: u32) {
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
        pub(crate) fn focus(&mut self) {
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
        pub(crate) fn window(&mut self) -> Entity {
            let world = self.0.world_mut();
            world
                .query_filtered::<Entity, With<Window>>()
                .single(world)
                .unwrap()
        }

        /// Deliver one window event in its own frame.
        pub(crate) fn event(&mut self, event: WindowEvent) {
            self.0.world_mut().write_message(event);
            self.0.update();
        }

        /// Move the pointer with or without a held button.
        pub(crate) fn drag(&mut self, position: Vec2) {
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
        pub(crate) fn button(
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
        pub(crate) fn hold(&mut self, key: KeyCode, held: bool) {
            if held {
                Self::press_key(&mut self.0, key);
            } else {
                Self::release_key(&mut self.0, key);
            }
            self.0.update();
        }

        /// Press and release a key within one frame.
        pub(crate) fn tap(&mut self, key: KeyCode) {
            Self::press_key(&mut self.0, key);
            Self::release_key(&mut self.0, key);
            self.0.update();
        }

        /// Turn the wheel by whole notches for one frame.
        pub(crate) fn scroll(&mut self, notches: f32) {
            Self::turn_wheel(&mut self.0, notches);
            self.0.update();
        }

        /// Advance the wall clock that separates double clicks.
        pub(crate) fn wait(&mut self, millis: u64) {
            let mut time = self.0.world_mut().resource_mut::<Time<Real>>();
            time.advance_by(std::time::Duration::from_millis(millis));
        }

        /// Borrow the predicted inventory.
        pub(crate) fn player(&mut self) -> Mut<'_, ClientInventory> {
            self.0.world_mut().resource_mut::<ClientInventory>()
        }

        /// Build a fresh stack of a registered item.
        pub(crate) fn stack(
            &self,
            code: &str,
            count: u16,
        ) -> Option<ItemStack> {
            let content = &self.0.world().resource::<ClientContent>().0;
            ItemStack::fresh(content.items.id(code).unwrap(), count, content)
        }

        /// Show an empty container that stands at this place on the X axis.
        pub(crate) fn chest_view(
            &self,
            code: &str,
            x: i32,
        ) -> Option<ChestView> {
            let blocks = &self.0.world().resource::<ClientContent>().0.blocks;
            Some(ChestView {
                pos: BlockPos(IVec3::X * x),
                block: blocks.id(code).unwrap(),
                slots: ChestSlots::default(),
            })
        }

        /// Drain requests between simulated clicks because the transport can retain multiple frames.
        pub(crate) fn actions(&mut self) -> Vec<InventoryAction> {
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
                            session.chest_view("base:chest", 1);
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

    /// Every container has three rows. A small one stands in the middle of the panel,
    /// and a chest that opens after it looks as if nothing had happened.
    #[test]
    fn containers_arrange_their_own_slots() {
        let (mut session, _, _) = Harness::with_catalog();
        let world = session.0.world_mut();
        let mut cells = world.query_filtered::<(&Slot, &ComputedNode, &UiGlobalTransform), With<RelativeCursorPosition>>();
        let mut titles = world.query_filtered::<&Text, With<ChestTitle>>();
        let mut rects = |session: &Harness, area: fn(u8) -> SlotRef, count| {
            (0..count)
                .map(|index| {
                    let (_, node, at) = cells
                        .iter(session.0.world())
                        .find(|(slot, ..)| **slot == Slot::Cell(area(index)))
                        .unwrap();
                    Rect::from_center_size(at.translation, node.size())
                })
                .collect::<Vec<_>>()
        };
        let mut first = None;
        // Chests also open in place of a vessel, and the other way round.
        for (code, columns, names) in [
            ("base:chest", 9, ["箱子", "CHEST"]),
            ("base:storage-vessel", 4, ["储物罐", "STORAGE VESSEL"]),
            ("base:chest", 9, ["箱子", "CHEST"]),
        ] {
            session.player().chest = session.chest_view(code, 1);
            for (language, name) in ["zh_cn", "en_us"].into_iter().zip(names) {
                session.0.world_mut().resource_mut::<Settings>().language =
                    language.into();
                session.0.update();
                let title = titles.single(session.0.world()).unwrap();
                assert_eq!(title.0, name);
            }
            let slots = rects(&session, SlotRef::Chest, 27);
            let (shown, hidden) = slots.split_at(3 * columns);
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
            let middle = (hand.center().y - shown[columns].center().y).abs();
            assert!(middle <= 1.);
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
                world
                    .run_system_cached(InventoryScreen::show_chest)
                    .unwrap();
            }
            let mut nodes = world.query::<Ref<'_, Node>>();
            assert!(nodes.iter(world).all(|node| !node.is_changed()));
            let mut texts =
                world.query_filtered::<Ref<'_, Text>, With<ChestTitle>>();
            assert!(!texts.single(world).unwrap().is_changed());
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
        assert_eq!(titles.single(session.0.world()).unwrap().0, "箱子");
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
            session.player().chest = session.chest_view("base:chest", 1);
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
}
