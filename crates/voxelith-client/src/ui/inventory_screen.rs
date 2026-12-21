//! Inventory layout, cursor ownership and translation of pointer input into shared actions.
use crate::session::SessionResources;
use crate::{interaction::Pointer, inventory::Actions};
use bevy::{
    input::mouse::{AccumulatedMouseScroll, MouseScrollUnit},
    prelude::*,
    ui::RelativeCursorPosition,
};
use voxelith_core::{
    ClickButton, GameMode, Inventory, InventoryAction, ItemId, SlotRef,
};

use super::{Displayed, Slot, UiFont};
use crate::{
    ClientContent, ClientInventory,
    hud::Hud,
    i18n::{ItemNames, LocalizedText},
};

/// The inventory owns the pointer until E or Escape returns it to the world.
#[derive(Resource, Default)]
pub(crate) struct InventoryScreen {
    pub(crate) open: bool,
    pub(crate) just_closed: bool,
}

#[derive(Component)]
struct Overlay;

/// Share both display roots so death can dismiss the panel without predicting a close.
#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct InventoryView<'w, 's> {
    pub screen: ResMut<'w, InventoryScreen>,
    hud: Single<'w, 's, &'static mut Node, (With<Hud>, Without<Overlay>)>,
    overlay: Single<'w, 's, &'static mut Node, With<Overlay>>,
}

impl InventoryView<'_, '_> {
    /// Hide both displays while dead and restore only the active one during play.
    pub(super) fn present(&mut self, alive: bool) {
        self.hud.display = if alive && !self.screen.open {
            Display::Flex
        } else {
            Display::None
        };
        self.overlay.display = if alive && self.screen.open {
            Display::Flex
        } else {
            Display::None
        };
    }
}

#[derive(Component)]
struct Panel;
#[derive(Component)]
struct Catalog;
#[derive(Component)]
struct FloatingStack;
/// Cache only the inputs that affect the label, including displayed tenths of an hour.
#[derive(Component, Default)]
struct Tooltip(Option<(ItemId, Option<(u32, f64)>)>);

impl InventoryScreen {
    pub(crate) const KEY: KeyCode = KeyCode::KeyE;

    /// Skip pointer queries while gameplay owns the cursor.
    pub(crate) fn is_open(screen: Option<Res<'_, Self>>) -> bool {
        // Run conditions can be evaluated even while the session is absent.
        screen.is_some_and(|screen| screen.open)
    }

    /// Switch both displays together so the reticle and duplicate hotbar never overlap the panel.
    fn toggle(
        mut view: InventoryView<'_, '_>,
        keys: Res<'_, ButtonInput<KeyCode>>,
        mut pointer: Pointer<'_, '_>,
        mut actions: Actions<'_>,
    ) {
        let screen = &mut view.screen;
        // Only a real close consumes a gameplay frame, never initial overlay creation.
        if screen.just_closed {
            screen.just_closed = false;
        }
        if !keys.just_pressed(Self::KEY)
            && !(screen.open && keys.just_pressed(KeyCode::Escape))
        {
            return;
        }
        screen.open = !screen.open;
        screen.just_closed = !screen.open;
        pointer.set_capture(!screen.open);
        if !screen.open {
            actions.send(InventoryAction::Close);
        }
        view.present(true);
    }

    /// Translate a single press into a protocol request, including clicks on empty slots.
    fn interact(
        window: Single<'_, '_, &Window>,
        buttons: Res<'_, ButtonInput<MouseButton>>,
        keys: Res<'_, ButtonInput<KeyCode>>,
        panel: Single<'_, '_, &RelativeCursorPosition, With<Panel>>,
        slots: Query<'_, '_, (&Slot, &RelativeCursorPosition)>,
        mut actions: Actions<'_>,
    ) {
        // Bevy computes relative positions before Update, so ignore stale hits on open.
        if !window.focused || keys.just_pressed(Self::KEY) {
            return;
        }
        let left = buttons.just_pressed(MouseButton::Left);
        let right = buttons.just_pressed(MouseButton::Right);
        let dragging = buttons.pressed(MouseButton::Left)
            || buttons.pressed(MouseButton::Right);
        let released = buttons.just_released(MouseButton::Left)
            || buttons.just_released(MouseButton::Right);
        // Outside clicks target only the cursor, even if the server already cleared it.
        if actions.player.inventory.cursor.is_some()
            && ((!panel.cursor_over() && (left || right || released))
                || (dragging && window.cursor_position().is_none()))
        {
            actions.send(InventoryAction::DropCursor);
            return;
        }
        if !(left || right) {
            return;
        }
        let Some((&slot, _)) = slots.iter().find(|(_, pos)| pos.cursor_over())
        else {
            return;
        };
        let action = match slot {
            Slot::Cell(slot) => InventoryAction::Click {
                slot,
                button: if left {
                    ClickButton::Left
                } else {
                    ClickButton::Right
                },
                shift: keys
                    .any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]),
            },
            Slot::Creative(item) => InventoryAction::CreativePick(item),
            Slot::Cursor => return,
        };
        actions.send(action);
    }

    /// Use Bevy's resolved offset so over-scrolling at either end cannot trap the wheel.
    fn scroll_catalog(
        player: Res<'_, ClientInventory>,
        scroll: Res<'_, AccumulatedMouseScroll>,
        mut catalog: Single<
            '_,
            '_,
            (&mut Node, &mut ScrollPosition, &ComputedNode),
            With<Catalog>,
        >,
    ) {
        let creative = player.mode == GameMode::Creative;
        let display = if creative {
            Display::Flex
        } else {
            Display::None
        };
        if catalog.0.display != display {
            catalog.0.display = display;
        }
        if creative && scroll.delta.y != 0. {
            let step = match scroll.unit {
                MouseScrollUnit::Line => Slot::SIZE + Slot::GAP,
                MouseScrollUnit::Pixel => 1.,
            };
            let offset =
                catalog.2.scroll_position.y * catalog.2.inverse_scale_factor();
            catalog.1.0.y = offset - scroll.delta.y * step;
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
                // Unrelated preference edits also clear the cache, so keep the layout clean.
                text.set_if_neq(Text(label));
            }
            visibility.set_if_neq(Visibility::Inherited);
        } else {
            visibility.set_if_neq(Visibility::Hidden);
        }
    }

    /// Size wrapped rows from the cell width so UI scaling cannot shift the slot indices.
    fn grid(
        parent: &mut ChildSpawnerCommands<'_>,
        columns: u8,
        count: u8,
        region: fn(u8) -> SlotRef,
    ) {
        parent
            .spawn(Node {
                width: px(
                    f32::from(columns) * (Slot::SIZE + Slot::GAP) - Slot::GAP
                ),
                flex_wrap: FlexWrap::Wrap,
                column_gap: px(Slot::GAP),
                row_gap: px(Slot::GAP),
                ..default()
            })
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
        // Share the tooltip font with the fixed labels and controls in this panel.
        let heading = |parent: &mut ChildSpawnerCommands<'_>,
                       label: &'static str| {
            parent.spawn((
                LocalizedText::from(label),
                font.at(14.),
                TextColor(Slot::GOLD),
                Node {
                    margin: UiRect::bottom(px(6)),
                    ..default()
                },
            ));
        };
        // Match the fixed arrays in core even when the negotiated inventory is empty.
        let columns = layout.hotbar.len() as u8;
        let craft = layout.craft.len() as u8;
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
                    TextColor(Slot::GOLD),
                ));
                Slot::Cell(SlotRef::CraftOutput)
                    .spawn(row)
                    .insert(RelativeCursorPosition::default());
                row.spawn((
                    LocalizedText::from("inventory.help"),
                    font.at(13.),
                    // Match secondary text in the world list.
                    TextColor(Slot::MUTED),
                    Node {
                        margin: UiRect::left(px(12)),
                        ..default()
                    },
                ));
            });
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
    }

    /// Put the catalog beside the fixed panel and the pointer layer above both.
    fn spawn(
        mut commands: Commands<'_, '_>,
        content: Res<'_, ClientContent>,
        player: Res<'_, ClientInventory>,
        mut screen: ResMut<'_, Self>,
        font: Res<'_, UiFont>,
    ) {
        *screen = Self::default();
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
                BackgroundColor(Slot::OVERLAY.with_alpha(0.48)),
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
                    BorderColor::all(Slot::EDGE),
                    BackgroundColor(Slot::PANEL.with_alpha(0.98)),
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
                    panel
                        .spawn((
                            Catalog,
                            ScrollPosition::default(),
                            Node {
                                display: Display::None,
                                flex_direction: FlexDirection::Column,
                                row_gap: px(Slot::GAP),
                                height: px(392),
                                overflow: Overflow::scroll_y(),
                                ..default()
                            },
                        ))
                        .with_children(|list| {
                            for (id, def) in content.0.items.iter() {
                                if def.block.is_some() {
                                    Slot::Creative(id).spawn(list).insert(
                                        RelativeCursorPosition::default(),
                                    );
                                }
                            }
                        });
                });
                root.spawn((
                    FloatingStack,
                    Node {
                        position_type: PositionType::Absolute,
                        ..default()
                    },
                ))
                .with_children(|pointer| {
                    Slot::Cursor.spawn(pointer);
                    pointer.spawn((
                        Tooltip::default(),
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
            .add_systems(OnEnter(ClientState::Playing), InventoryScreen::spawn)
            .add_systems(
                Update,
                (
                    InventoryScreen::toggle
                        .in_set(ClientSet::Input)
                        .before(ClientInventory::hotkeys),
                    InventoryScreen::interact
                        .after(InventoryScreen::toggle)
                        .in_set(ClientSet::Input)
                        .run_if(InventoryScreen::is_open),
                    InventoryScreen::scroll_catalog
                        .run_if(crate::Paused::active)
                        .in_set(ClientSet::Present)
                        .run_if(InventoryScreen::is_open),
                    InventoryScreen::follow
                        .after(Slot::refresh)
                        .in_set(ClientSet::Present)
                        .run_if(InventoryScreen::is_open),
                )
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Motion, tests::Harness};
    use bevy::input::mouse::AccumulatedMouseMotion;
    use bevy::window::{CursorGrabMode, CursorOptions};
    use voxelith_core::ItemStack;
    use voxelith_protocol::InventoryRequest;

    impl Harness {
        /// Add a focused window to the headless session and open the real overlay with E.
        fn with_inventory() -> Self {
            let mut session = Self::bundled(None);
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
            world
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyE);
            world.resource_mut::<AccumulatedMouseMotion>().delta = Vec2::ONE;
            session.0.update();
            session
                .0
                .world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .reset_all();
            session
        }

        /// Drain requests between simulated clicks because the transport can retain multiple frames.
        fn actions(&mut self) -> Vec<InventoryAction> {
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
            assert!(world.resource::<InventoryScreen>().open);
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
            world.resource_mut::<ButtonInput<KeyCode>>().press(key);
            session.0.update();
            assert_eq!(session.actions(), [InventoryAction::Close]);
            let world = session.0.world();
            assert!(!world.resource::<InventoryScreen>().open);
            assert!(world.resource::<InventoryScreen>().just_closed);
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
            session
                .0
                .world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .reset_all();
            session.0.update();
            assert!(
                !session.0.world().resource::<InventoryScreen>().just_closed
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
        world
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyE);
        session.0.update();
        assert!(session.actions().is_empty());
        let world = session.0.world_mut();
        assert!(!world.resource::<InventoryScreen>().open);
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
            ("zh_cn", true, "石头"),
            ("en_us", false, "石头"),
            ("en_us", true, "Stone"),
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
        let mut session = Harness::with_inventory();
        let world = session.0.world_mut();
        let stack = Some(
            ItemStack::builder()
                .item(
                    world
                        .resource::<ClientContent>()
                        .0
                        .items
                        .id("base:stone")
                        .unwrap(),
                )
                .count(5)
                .build(),
        );
        let mut player = world.resource_mut::<ClientInventory>();
        player.inventory.hotbar[0] = stack;
        let mut authoritative = player.inventory.clone();
        player.inventory.cursor = stack;
        world
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        session.0.update();
        let actions = session.actions();
        assert_eq!(actions, [InventoryAction::DropCursor]);
        let world = session.0.world();
        let player = world.resource::<ClientInventory>();
        assert_eq!(player.inventory, authoritative);
        let ctx = player.context(&world.resource::<ClientContent>().0);
        authoritative.apply(&actions[0], &ctx).unwrap();
        assert_eq!(authoritative.hotbar[0], stack);
    }

    /// Drive actual slot components through every button/modifier pair and a creative drag.
    #[test]
    fn slot_click_maps_to_action() {
        let mut session = Harness::with_inventory();
        let world = session.0.world_mut();
        let mut slots = world.query::<(&Slot, &mut RelativeCursorPosition)>();
        world
            .query_filtered::<&mut RelativeCursorPosition, With<Panel>>()
            .single_mut(world)
            .unwrap()
            .cursor_over = true;
        for slot in [
            SlotRef::Hotbar(9),
            SlotRef::Backpack(29),
            SlotRef::Craft(8),
            SlotRef::CraftOutput,
        ] {
            for (mouse, button) in [
                (MouseButton::Left, ClickButton::Left),
                (MouseButton::Right, ClickButton::Right),
            ] {
                for shift in [false, true] {
                    let world = session.0.world_mut();
                    for (source, mut pos) in slots.iter_mut(world) {
                        pos.cursor_over = *source == Slot::Cell(slot);
                    }
                    let mut keys = world.resource_mut::<ButtonInput<KeyCode>>();
                    keys.reset_all();
                    if shift {
                        keys.press(KeyCode::ShiftRight);
                    }
                    let mut buttons =
                        world.resource_mut::<ButtonInput<MouseButton>>();
                    buttons.reset_all();
                    buttons.press(mouse);
                    session.0.update();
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

        let world = session.0.world_mut();
        let block = world
            .resource::<ClientContent>()
            .0
            .items
            .id("base:bricks")
            .unwrap();
        world.resource_mut::<ClientInventory>().mode = GameMode::Creative;
        for (source, mut pos) in slots.iter_mut(world) {
            pos.cursor_over = *source == Slot::Creative(block);
        }
        let mut buttons = world.resource_mut::<ButtonInput<MouseButton>>();
        buttons.reset_all();
        buttons.press(MouseButton::Left);
        world.resource_mut::<AccumulatedMouseScroll>().delta.y = -1.;
        session.0.update();
        assert_eq!(session.actions(), [InventoryAction::CreativePick(block)]);
        let world = session.0.world_mut();
        assert_eq!(
            world
                .resource::<ClientInventory>()
                .inventory
                .cursor
                .unwrap()
                .item,
            block
        );
        assert_eq!(
            world
                .query_filtered::<&Text, With<Tooltip>>()
                .single(world)
                .unwrap()
                .0,
            "砖块"
        );
        world
            .query::<&mut Window>()
            .single_mut(world)
            .unwrap()
            .set_cursor_position(None);
        world.resource_mut::<ButtonInput<MouseButton>>().clear();
        session.0.update();
        assert_eq!(session.actions(), [InventoryAction::DropCursor]);
        assert!(
            session
                .0
                .world()
                .resource::<ClientInventory>()
                .inventory
                .cursor
                .is_none()
        );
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
            assert_eq!(*border == BorderColor::all(Slot::GOLD), i == 0);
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
