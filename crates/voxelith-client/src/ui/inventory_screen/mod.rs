//! Inventory layout, cursor ownership and presentation of the open container.
mod catalog;
mod container;
mod garments;
mod gesture;
mod input;
mod nutrition;
mod pot;
mod shapes;
mod sign;
mod tooltip;
mod trade;

use bevy::{ecs::system::SystemParam, prelude::*, ui::RelativeCursorPosition};
use voxelith_core::{
    BlockPos, ChestSlots, Furniture, Inventory, InventoryAction, SlotRef,
};
use voxelith_protocol::{Craft, CraftAction};

use self::{
    catalog::Catalog,
    container::{Bag, ContainerGrid, ContainerRate, Source},
    garments::GarmentPanel,
    input::{Ending, ScreenInput},
    nutrition::{GroupIcons, NutritionPanel},
    pot::PotPart,
    shapes::{Offers, ShapeRow, ShapeTitle},
    sign::SignEditor,
    tooltip::Tooltip,
    trade::{Counter, TradePart},
};
use super::{Embedded, Slot, UiFont, palette};
use crate::{
    ClientContent, ClientInventory, Motion, Paused,
    chunks::TerrainQuery,
    hud::Hud,
    i18n::LocalizedText,
    input::{Action, Fact, Input},
    interaction::Pointer,
    inventory::Actions,
    session::SessionResources,
    ui::Shown,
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
    /// The pot of a fire pit above the backpack.
    Pot,
    /// Only the shapes that the blank or the metal in this cell can take.
    Shapes(BlockPos),
    /// The editor for the text of the sign in this cell, apart from the panel.
    Sign(BlockPos),
    /// The goods of the trader whose feet are in this cell, above the backpack.
    Trade(BlockPos),
}

/// Ask for the screen of a blank, an anvil or a sign, which can still be on its way to the ground.
#[derive(Message, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OpenScreen(pub(crate) BlockPos);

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
        self.hud.display = Display::shown(alive && !open);
        let panel = open && !matches!(*self.screen, InventoryScreen::Sign(_));
        self.overlay.display = Display::shown(alive && panel);
        for (mut node, section) in &mut self.sections {
            node.display = Display::shown(section.belongs_to(*self.screen));
        }
    }
}

/// The areas of the panel, which every screen combines in its own way.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum Section {
    Craft,
    Chest,
    Pot,
    /// The off-hand, the backpack and the hotbar below one of the first three.
    Storage,
    Shapes,
    Trade,
}

impl Section {
    /// Keep the crafting grid as the layout of a closed panel.
    fn belongs_to(self, screen: InventoryScreen) -> bool {
        match screen {
            InventoryScreen::Shapes(_) => self == Self::Shapes,
            InventoryScreen::Chest => {
                matches!(self, Self::Chest | Self::Storage)
            },
            InventoryScreen::Pot => {
                matches!(self, Self::Pot | Self::Storage)
            },
            InventoryScreen::Trade(_) => {
                matches!(self, Self::Trade | Self::Storage)
            },
            _ => matches!(self, Self::Craft | Self::Storage),
        }
    }

    /// Build the area as a column, in the state of a closed panel.
    fn column(self, margin: UiRect) -> impl Bundle {
        let shown = self.belongs_to(InventoryScreen::Closed);
        (
            self,
            Node {
                display: Display::shown(shown),
                flex_direction: FlexDirection::Column,
                margin,
                ..default()
            },
        )
    }
}

#[derive(Component)]
struct Panel;

/// A surface that keeps clicks between its slots from throwing the carried stack.
#[derive(Component)]
struct Frame;

impl Frame {
    /// Frame a smaller panel beside the main one, whose parts stand in a column.
    fn side(node: Node) -> impl Bundle {
        (
            Self,
            Node {
                flex_direction: FlexDirection::Column,
                border: UiRect::all(px(2)),
                ..node
            },
            BorderColor::all(palette::EDGE),
            BackgroundColor(palette::PANEL.with_alpha(0.95)),
        )
    }

    /// Draw a thin line between two parts of a panel.
    fn rule() -> impl Bundle {
        (
            Node {
                height: px(1),
                ..default()
            },
            BackgroundColor(palette::EDGE.with_alpha(0.6)),
        )
    }
}

/// The outline in this slot, which tells what belongs there while it is empty.
#[derive(Component)]
struct SlotOutline(SlotRef);

impl SlotOutline {
    /// Outline every empty slot that waits for something to wear.
    fn show(
        player: Res<'_, ClientInventory>,
        content: Res<'_, ClientContent>,
        mut outlines: Query<'_, '_, (&Self, &mut Visibility)>,
    ) {
        for (outline, mut visibility) in &mut outlines {
            let filled = player.stack(outline.0, &content.0).is_some();
            visibility.set_if_neq(Visibility::shown(!filled));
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

impl InventoryScreen {
    /// Seconds to wait for a new block, longer than any answer of a playable server.
    pub(crate) const PATIENCE: f32 = 1.;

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
            Some(chest) if chest.pot.is_some() => Self::Pot,
            Some(_) => Self::Chest,
            None if matches!(*view.screen, Self::Chest | Self::Pot) => {
                Self::JustClosed
            },
            None => return,
        };
        if *view.screen == next {
            return;
        }
        view.show(next, &mut pointer);
    }

    /// Open the screen of a blank, an anvil or a sign on request, and close it once there is nothing
    /// left to choose or to write on.
    fn track_block(
        mut view: InventoryView<'_, '_>,
        mut requests: MessageReader<'_, '_, OpenScreen>,
        terrain: TerrainQuery<'_>,
        (offers, content, motion, time): (
            Offers<'_>,
            Res<'_, ClientContent>,
            Res<'_, Motion>,
            Res<'_, Time>,
        ),
        mut pointer: Pointer<'_, '_>,
        mut wanted: Local<'_, Option<(BlockPos, f32)>>,
    ) {
        if let Some(&OpenScreen(pos)) = requests.read().last() {
            *wanted = Some((pos, Self::PATIENCE));
        }
        // Somebody may have shaped, mined or finished it, and the player may have been moved.
        let offered = |pos| {
            if !motion.pose.can_reach(pos) {
                return None;
            }
            if offers.has_piece(pos) {
                return offers.is_open(pos).then_some(Self::Shapes(pos));
            }
            let def = content.0.blocks.def(terrain.target(pos)?)?;
            (def.furniture() == Some(Furniture::Sign))
                .then_some(Self::Sign(pos))
        };
        let next = match (*view.screen, wanted.take()) {
            (open @ (Self::Shapes(pos) | Self::Sign(pos)), _)
                if offered(pos) != Some(open) =>
            {
                Self::JustClosed
            },
            (Self::Closed, Some((pos, patience))) => {
                if let Some(screen) = offered(pos) {
                    screen
                } else {
                    // It has not arrived yet, or the server refused it.
                    if patience > 0. && !offers.has_piece(pos) {
                        *wanted = Some((pos, patience - time.delta_secs()));
                    }
                    return;
                }
            },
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

    /// Keep section headings consistent with the hover tooltip's typeface.
    fn heading_style(font: &UiFont) -> impl Bundle {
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
    }

    /// Build a slot for something to wear, whose outline tells what belongs there.
    fn outlined_slot(
        parent: &mut ChildSpawnerCommands<'_>,
        slot: SlotRef,
        outline: Handle<Image>,
    ) {
        const SIZE: f32 = 24.;
        parent.spawn(Node::default()).with_children(|place| {
            Slot::Cell(slot)
                .spawn(place)
                .insert(RelativeCursorPosition::default());
            // The slot rebuilds its own children with every stack.
            place.spawn((
                SlotOutline(slot),
                ImageNode::new(outline)
                    .with_color(palette::MUTED.with_alpha(0.26)),
                Node {
                    position_type: PositionType::Absolute,
                    left: px((Slot::SIZE - SIZE) / 2.),
                    top: px((Slot::SIZE - SIZE) / 2.),
                    width: px(SIZE),
                    height: px(SIZE),
                    ..default()
                },
            ));
        });
    }

    /// Write a heading that follows the language.
    fn heading(
        parent: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        label: &'static str,
    ) -> Entity {
        let style = Self::heading_style(font);
        parent.spawn((LocalizedText::from(label), style)).id()
    }

    /// Build the grid for crafting by hand, and what comes out of it.
    fn crafting(
        parent: &mut ChildSpawnerCommands<'_>,
        layout: &Inventory,
        font: &UiFont,
    ) {
        Self::heading(parent, font, "inventory.crafting");
        parent
            .spawn(Node {
                align_items: AlignItems::Center,
                column_gap: px(16),
                margin: UiRect::bottom(px(18)),
                ..default()
            })
            .with_children(|row| {
                let count = layout.craft.len() as u8;
                Self::grid(row, count.isqrt(), count, SlotRef::Craft);
                row.spawn((
                    Text::new(">"),
                    font.at(26.),
                    TextColor(palette::GOLD),
                ));
                Slot::Cell(SlotRef::CraftOutput)
                    .spawn(row)
                    .insert(RelativeCursorPosition::default());
            });
    }

    /// Build the row for the shapes of a blank.
    fn shapes(parent: &mut ChildSpawnerCommands<'_>, font: &UiFont) {
        let title = Self::heading(parent, font, "knapping.title");
        parent.commands_mut().entity(title).insert(ShapeTitle);
        parent.spawn((
            ShapeRow,
            Node {
                column_gap: px(Slot::GAP),
                row_gap: px(Slot::GAP),
                // Clay has more shapes than fit beside each other.
                flex_wrap: FlexWrap::Wrap,
                max_width: px(Slot::span(9)),
                ..default()
            },
        ));
    }

    /// Build the off-hand with the basket below it.
    fn hand(
        parent: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        outline: Handle<Image>,
    ) {
        Self::heading(parent, font, "inventory.offhand");
        // Match the middle row of both three-row grids without measuring the font.
        parent
            .spawn(Node {
                flex_direction: FlexDirection::Column,
                padding: UiRect::top(px(Slot::PITCH)),
                row_gap: px(10),
                ..default()
            })
            .with_children(|column| {
                Slot::Cell(SlotRef::Offhand)
                    .spawn(column)
                    .insert(RelativeCursorPosition::default());
                Self::outlined_slot(column, SlotRef::Basket, outline);
            });
    }

    /// Build the backpack above the hotbar.
    fn storage(
        parent: &mut ChildSpawnerCommands<'_>,
        layout: &Inventory,
        font: &UiFont,
    ) {
        let columns = layout.hotbar.len() as u8;
        let backpack = layout.backpack.len() as u8;
        Self::heading(parent, font, "inventory.backpack");
        Self::grid(parent, columns, backpack, SlotRef::Backpack);
        parent.spawn(Node {
            height: px(18),
            ..default()
        });
        Self::heading(parent, font, "inventory.hotbar");
        Self::grid(parent, columns, columns, SlotRef::Hotbar);
    }

    /// Build all areas once and retain the same slots across open/close cycles. Their grids
    /// match the fixed arrays in core even when the negotiated inventory is empty.
    fn sections(
        parent: &mut ChildSpawnerCommands<'_>,
        layout: &Inventory,
        font: &UiFont,
        outline: Handle<Image>,
        icons: &GroupIcons,
    ) {
        let margin = UiRect::bottom(px(18));
        parent
            .spawn(Section::Chest.column(margin))
            .with_children(|chest| {
                ContainerGrid::spawn(
                    chest,
                    font,
                    Source::Chest,
                    ChestSlots::LEN as u8,
                    SlotRef::Chest,
                );
            });
        parent
            .spawn(Section::Pot.column(margin))
            .with_children(|pot| PotPart::spawn(pot, font, icons));
        parent
            .spawn(Section::Trade.column(margin))
            .with_children(|trade| TradePart::spawn(trade, font));
        parent
            .spawn(Section::Craft.column(UiRect::ZERO))
            .with_children(|craft| Self::crafting(craft, layout, font));
        parent
            .spawn(Section::Shapes.column(UiRect::ZERO))
            .with_children(|shapes| Self::shapes(shapes, font));
        // A nine-column chest leaves exactly the last hotbar column free. Center the
        // title over that column without letting wider translations stretch the panel. The
        // off-hand is a sibling of the areas above, so it survives a chest swap.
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
            .with_children(|hand| Self::hand(hand, font, outline));
        parent
            .spawn(Section::Storage.column(UiRect::ZERO))
            .with_children(|storage| Self::storage(storage, layout, font));
    }

    /// Put the catalog beside the fixed panel and the pointer layer above both.
    fn spawn(
        mut commands: Commands<'_, '_>,
        player: Res<'_, ClientInventory>,
        mut screen: ResMut<'_, Self>,
        font: Res<'_, UiFont>,
        mut images: ResMut<'_, Assets<Image>>,
    ) {
        // Creating the hidden overlay must leave the first frame of world input intact.
        *screen = Self::Closed;
        let outline =
            include_bytes!("../../../../../assets/ui/basket_slot.png");
        let outline = Embedded(outline).load(&mut images);
        let icons = GroupIcons::load(&mut images);
        let columns = vec![
            // Both sides take what is left, so the panel stays in the middle while there
            // is room. A basket on the left side always gets its full width.
            GridTrack::fr(1.),
            GridTrack::minmax(
                MinTrackSizingFunction::Px(0.),
                MaxTrackSizingFunction::Auto,
            ),
            GridTrack::fr(1.),
        ];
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
                root.spawn(Node {
                    display: Display::Grid,
                    grid_template_columns: columns,
                    width: percent(100),
                    padding: UiRect::horizontal(px(12)),
                    align_items: AlignItems::End,
                    ..default()
                })
                .with_children(|row| {
                    row.spawn(Node {
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::End,
                        row_gap: px(12),
                        ..default()
                    })
                    .with_children(|left| {
                        GarmentPanel::spawn(left, &font, &mut images);
                        Bag::spawn(left, &font);
                    });
                    row.spawn((
                        Panel,
                        Frame,
                        RelativeCursorPosition::default(),
                        Node {
                            // The catalog gives way to a basket in a narrow window.
                            min_width: px(0),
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
                                flex_shrink: 0.,
                                ..default()
                            })
                            .with_children(|parent| {
                                Self::sections(
                                    parent,
                                    &player.inventory,
                                    &font,
                                    outline,
                                    &icons,
                                )
                            });
                        Catalog::spawn(panel);
                    });
                    row.spawn(Node::default()).with_children(|right| {
                        NutritionPanel::spawn(right, &font, &icons);
                    });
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
            .session_resource::<Counter>()
            .session_resource::<trade::OnOffer>()
            .add_message::<OpenScreen>()
            .add_systems(OnEnter(ClientState::Playing), InventoryScreen::spawn)
            .add_systems(
                Update,
                (
                    (
                        InventoryScreen::settle.in_set(ClientSet::Input),
                        InventoryScreen::track_chest.in_set(ClientSet::Input),
                        InventoryScreen::track_block.in_set(ClientSet::Input),
                        TradePart::track.in_set(ClientSet::Input),
                        SignEditor::keys.in_set(ClientSet::Input),
                        InventoryScreen::interact
                            .run_if(in_state(ClientState::Playing)),
                        InventoryScreen::open.in_set(ClientSet::Input),
                    )
                        .chain()
                        .before(ClientInventory::hotkeys),
                    // Apply slot spawns before painting icons on the opening frame.
                    (
                        Catalog::show,
                        ContainerGrid::show,
                        ContainerRate::show.run_if(InventoryScreen::opened),
                        (Bag::show, SlotOutline::show),
                        GarmentPanel::show,
                        InventoryScreen::show_shapes,
                        (TradePart::fill, TradePart::write).chain(),
                        PotPart::show,
                        NutritionPanel::show,
                        SignEditor::show,
                    )
                        .in_set(ClientSet::Present)
                        .before(Slot::refresh),
                    Tooltip::follow
                        .after(Slot::refresh)
                        .in_set(ClientSet::Present)
                        .run_if(InventoryScreen::opened)
                        // The handbook can lie above the container.
                        .run_if(not(Paused::is_paused)),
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
        math::Affine2,
        ui::UiGlobalTransform,
        window::{CursorGrabMode, CursorOptions},
    };
    use voxelith_core::{GameMode, ItemId, ItemStack};

    impl Harness {
        /// Build the overlay anew, as the next session in the same process does.
        pub(super) fn rebuild_inventory(&mut self) {
            let world = self.0.world_mut();
            let mut roots = world.query_filtered::<Entity, With<Overlay>>();
            let roots: Vec<_> = roots.iter(world).collect();
            for root in roots {
                world.entity_mut(root).despawn();
            }
            world.run_system_cached(InventoryScreen::spawn).unwrap();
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
                Slot::Cell(SlotRef::Basket) => (4, 2),
                Slot::Cell(SlotRef::BasketCell(i)) => (8, u16::from(i)),
                Slot::Cell(SlotRef::Garment(i)) => (9, u16::from(i)),
                Slot::Creative(item) => (5, item.0),
                Slot::Shape(item) => (6, item.0),
                Slot::Offer { side, index, .. } => {
                    (10 + side as u8, u16::from(index))
                },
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
                .catalog()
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
            let mut items = world.resource::<ClientContent>().0.items.catalog();
            for &slot in slots {
                let id = items.next().unwrap();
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
            assert_eq!(items.next(), None);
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
            assert_eq!(world.resource::<Motion>().pose, Harness::pose());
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
