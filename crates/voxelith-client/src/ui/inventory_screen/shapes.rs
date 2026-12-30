//! Offer the shapes that a blank on the ground or the metal on an anvil can still take.
use bevy::{ecs::system::SystemParam, prelude::*};
use voxelith_core::{BlockId, BlockPos, ItemId, Work};

use super::{InventoryScreen, Slot};
use crate::{
    ClientContent, blanks::Blanks, i18n::LocalizedText, smithing::Anvils,
};

/// The row that lists the shapes of the open blank.
#[derive(Component)]
pub(super) struct ShapeRow;

/// The heading of the shapes, which names the craft.
#[derive(Component)]
pub(super) struct ShapeTitle;

/// Everything that players can choose from.
#[derive(SystemParam)]
pub(super) struct Offers<'w> {
    content: Res<'w, ClientContent>,
    blanks: Res<'w, Blanks>,
    anvils: Res<'w, Anvils>,
}

impl Offers<'_> {
    /// Tell whether something in the cell of this block still waits for its shape, or for
    /// another one.
    pub(super) fn is_open(&self, pos: BlockPos, block: BlockId) -> bool {
        let content = &self.content.0;
        let blank = self.blanks.get(pos);
        blank.is_some_and(|live| live.is_open(content))
            || self
                .anvils
                .get(pos)
                .and_then(|&metal| content.anvil(block, Some(metal)))
                .and_then(|anvil| anvil.piece().ok())
                .is_some_and(|piece| piece.is_open())
    }

    /// Tell whether there is anything to shape in this cell, open or not.
    pub(super) fn has_piece(&self, pos: BlockPos) -> bool {
        self.blanks.get(pos).is_some() || self.anvils.get(pos).is_some()
    }

    /// List the shapes for a cell, under the heading of their craft.
    fn shapes(&self, pos: BlockPos) -> Option<(&'static str, Vec<ItemId>)> {
        let content = &self.content.0;
        if let Some(blank) = self.blanks.get(pos) {
            let title = match content.blocks.work(blank.block)? {
                Work::Knapping => "knapping.title",
                Work::Clay => "clay.title",
            };
            let patterns = content.patterns.of(blank.block);
            return Some((title, patterns.map(|it| it.output).collect()));
        }
        let piece = content.workpiece(self.anvils.get(pos)?)?;
        let shapes = content.smithing.of(piece.metal.ingot);
        Some(("smithing.title", shapes.map(|it| it.output).collect()))
    }
}

impl InventoryScreen {
    /// List the shapes of the open piece, which depend on its kind.
    pub(super) fn show_shapes(
        mut commands: Commands<'_, '_>,
        screen: Res<'_, Self>,
        offers: Offers<'_>,
        row: Single<'_, '_, (Entity, Has<Children>), With<ShapeRow>>,
        mut title: Single<'_, '_, &mut LocalizedText, With<ShapeTitle>>,
        mut shown: Local<'_, Vec<ItemId>>,
    ) {
        let (row, filled) = *row;
        let offer = match *screen {
            Self::Shapes(pos) => offers.shapes(pos),
            _ => None,
        };
        // Another kind can take the place of a piece at once. The row is empty for one frame.
        let offer = offer.filter(|(_, items)| !filled || *shown == *items);
        let slots = offer
            .as_ref()
            .map(|(_, items)| items.iter().map(|&item| Slot::Shape(item)));
        // The title comes and goes with the shapes, so it never outlives its piece.
        if Slot::fill(commands.entity(row), filled, slots)
            && let Some((heading, items)) = offer
        {
            *shown = items;
            **title = LocalizedText::from(heading);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{
        super::{OpenScreen, Panel, Section, Tooltip},
        *,
    };
    use crate::{Motion, blanks::LiveBlank, tests::Harness, ui::Displayed};
    use bevy::{
        input::ButtonState,
        time::TimeUpdateStrategy,
        ui::RelativeCursorPosition,
        window::{CursorGrabMode, CursorOptions},
    };
    use std::time::Duration;
    use voxelith_core::{BlockId, ChunkStorage, GameMode};
    use voxelith_protocol::{
        BlankChanged, BlockChanged, Craft, CraftAction, TerrainEvent,
    };

    impl Harness {
        const BLANK: BlockPos = BlockPos(IVec3::new(-2, 169, 33));

        /// Stream a whole blank within reach of a focused player who has seen no screen yet.
        fn beside_a_blank() -> Self {
            let mut session = Self::bundled(None);
            session
                .0
                .world_mut()
                .insert_resource(crate::i18n::Lang::bundled());
            session.lay_a_blank();
            session
        }

        /// Focus the player and stream a whole blank within reach.
        fn lay_a_blank(&mut self) {
            self.focus();
            let chunk = Self::BLANK.chunk();
            self.send_layer(chunk, ChunkStorage::Uniform(BlockId::AIR));
            self.put(Self::BLANK, "base:stone-blank");
            assert_eq!(self.screen(), InventoryScreen::Closed);
        }

        /// Change one block of the streamed layer.
        fn put(&mut self, pos: BlockPos, code: &str) {
            let world = self.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let cell = content.blocks.id(code).unwrap().into();
            let change = BlockChanged { pos, cell };
            world.write_message(TerrainEvent::Edit(change));
            self.0.update();
        }

        /// Report the progress on the blank, which starts with a chosen shape.
        fn work(&mut self, touched: bool) {
            let world = self.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let block = world.resource::<Blanks>().get(Self::BLANK).unwrap();
            let dabs = [(7, 7)];
            let dabs = if touched { &dabs[..] } else { &[] };
            let blank = match content.blocks.work(block.block).unwrap() {
                Work::Knapping => LiveBlank::axe(content, touched),
                Work::Clay => LiveBlank::pot(content, 0, dabs),
            }
            .progress
            .unwrap();
            world.write_message(TerrainEvent::Blank(BlankChanged {
                pos: Self::BLANK,
                blank,
            }));
            self.0.update();
        }

        /// Ask for the shapes of a blank, as either mouse button does.
        fn ask(&mut self, pos: BlockPos) {
            self.0.world_mut().write_message(OpenScreen(pos));
            self.0.update();
        }

        /// Read the current screen.
        fn screen(&self) -> InventoryScreen {
            *self.0.world().resource::<InventoryScreen>()
        }

        /// List the offered pieces in the order of the row, each with its icon.
        fn shapes(&mut self) -> Vec<ItemId> {
            let world = self.0.world_mut();
            let row = world
                .query_filtered::<Option<&Children>, With<ShapeRow>>()
                .single(world)
                .unwrap();
            let slots: Vec<_> = row.into_iter().flatten().copied().collect();
            slots
                .into_iter()
                .map(|slot| {
                    let Some(&Slot::Shape(item)) = world.get::<Slot>(slot)
                    else {
                        panic!("foreign slot between the shapes");
                    };
                    let shown = world.get::<Displayed>(slot).unwrap().0;
                    assert_eq!(shown.unwrap().item, item);
                    assert!(world.get::<Children>(slot).is_some());
                    item
                })
                .collect()
        }

        /// Drain the steps that this client asked for.
        fn steps(&mut self) -> Vec<Craft> {
            let world = self.0.world_mut();
            world.resource_mut::<Messages<Craft>>().drain().collect()
        }
    }

    /// Each craft has its own title and shapes, even when one panel follows the other.
    #[test]
    fn the_panel_follows_the_craft() {
        let mut session = Harness::beside_a_blank();
        let clay = (
            "base:clay-lump",
            ["选择要捏的形状", "Choose a shape to mold"],
            &[
                "base:bowl-raw",
                "base:cooking-pot-raw",
                "base:crock-raw",
                "base:crucible-raw",
                "base:flowerpot-raw",
                "base:mould-anvil-raw",
                "base:mould-axe-raw",
                "base:mould-bell-raw",
                "base:mould-hammer-raw",
                "base:mould-helve-head-raw",
                "base:mould-hoe-raw",
                "base:mould-ingot-raw",
                "base:mould-knife-raw",
                "base:mould-pickaxe-raw",
                "base:mould-prospecting-pick-raw",
                "base:mould-shovel-raw",
                "base:mould-sword-raw",
                "base:storage-vessel-raw",
            ][..],
        );
        let stone = (
            "base:stone-blank",
            ["选择要打的形状", "Choose a shape"],
            &[
                "base:stone-axe-head",
                "base:stone-hammer-head",
                "base:stone-hoe-head",
                "base:stone-knife-blade",
                "base:stone-pickaxe-head",
                "base:stone-shovel-head",
                "base:stone-spear-head",
            ][..],
        );
        for (block, titles, shapes) in [clay, stone, clay] {
            session.put(Harness::BLANK, block);
            for (language, title) in ["zh_cn", "en_us"].into_iter().zip(titles)
            {
                let world = session.0.world_mut();
                world.resource_mut::<crate::Settings>().language =
                    language.into();
                // The first frame of the panel already has the right title.
                session.ask(Harness::BLANK);
                assert!(session.screen().is_open());
                let world = session.0.world_mut();
                let mut text =
                    world.query_filtered::<&Text, With<ShapeTitle>>();
                assert_eq!(text.single(world).unwrap().0, title);
                let content = Arc::clone(&world.resource::<ClientContent>().0);
                let expected: Vec<_> = shapes
                    .iter()
                    .map(|code| content.items.id(code).unwrap())
                    .collect();
                session.0.update();
                assert_eq!(session.shapes(), expected);
                session.tap(KeyCode::Escape);
                session.0.update();
                assert_eq!(session.screen(), InventoryScreen::Closed);
            }
        }
    }

    /// Somebody else can lay clay down where the stone was, all within one frame.
    #[test]
    fn a_swapped_blank_brings_its_own_shapes() {
        let mut session = Harness::beside_a_blank();
        session.ask(Harness::BLANK);
        session.0.update();
        assert_eq!(session.shapes().len(), 7);
        session.put(Harness::BLANK, "base:clay-lump");
        for _ in 0..2 {
            session.0.update();
        }
        let world = session.0.world_mut();
        let mut title = world.query_filtered::<&Text, With<ShapeTitle>>();
        assert_eq!(title.single(world).unwrap().0, "选择要捏的形状");
        let content = &world.resource::<ClientContent>().0;
        let pieces = [
            "bowl",
            "cooking-pot",
            "crock",
            "crucible",
            "flowerpot",
            "mould-anvil",
            "mould-axe",
            "mould-bell",
            "mould-hammer",
            "mould-helve-head",
            "mould-hoe",
            "mould-ingot",
            "mould-knife",
            "mould-pickaxe",
            "mould-prospecting-pick",
            "mould-shovel",
            "mould-sword",
            "storage-vessel",
        ]
        .map(|code| content.items.id(&format!("base:{code}-raw")).unwrap());
        assert_eq!(session.shapes(), pieces);
    }

    /// The panel lists every shape of the blank and nothing of the player.
    #[test]
    fn shapes_take_over_the_panel() {
        let mut session = Harness::beside_a_blank();
        session.player().mode = GameMode::Creative;
        session.ask(Harness::BLANK);
        assert_eq!(session.screen(), InventoryScreen::Shapes(Harness::BLANK));
        let content = &session.0.world().resource::<ClientContent>().0;
        let expected = [
            "base:stone-axe-head",
            "base:stone-hammer-head",
            "base:stone-hoe-head",
            "base:stone-knife-blade",
            "base:stone-pickaxe-head",
            "base:stone-shovel-head",
            "base:stone-spear-head",
        ]
        .map(|code| content.items.id(code).unwrap());
        assert_eq!(session.shapes(), expected);
        session.assert_catalog(false);
        let world = session.0.world_mut();
        for (section, node) in world.query::<(&Section, &Node)>().iter(world) {
            let shown = *section == Section::Shapes;
            assert_eq!(node.display == Display::Flex, shown);
        }
        let cursor = world.query::<&CursorOptions>().single(world).unwrap();
        assert!(cursor.visible);
        // Hovering a shape names it, like any other slot.
        let mut slots = world.query::<(&Slot, &mut RelativeCursorPosition)>();
        for (slot, mut position) in slots.iter_mut(world) {
            position.cursor_over = *slot == Slot::Shape(expected[3]);
        }
        let mut window = world.query::<&mut Window>().single_mut(world);
        window
            .as_mut()
            .unwrap()
            .set_cursor_position(Some(Vec2::splat(50.)));
        session.0.update();
        let world = session.0.world_mut();
        let mut tooltip = world.query_filtered::<&Text, With<Tooltip>>();
        assert_eq!(tooltip.single(world).unwrap().0, "石刀片");
        // The ordinary inventory is complete again afterwards.
        session.tap(KeyCode::KeyE);
        assert!(session.shapes().is_empty());
        session.0.update();
        session.tap(KeyCode::KeyE);
        assert_eq!(session.screen(), InventoryScreen::Backpack);
        session.assert_catalog(true);
        let world = session.0.world_mut();
        for (section, node) in world.query::<(&Section, &Node)>().iter(world) {
            let shown = matches!(section, Section::Craft | Section::Storage);
            assert_eq!(node.display == Display::Flex, shown);
        }
    }

    /// All seven shapes and the title lie inside the panel, and the panel inside the window.
    #[test]
    fn seven_shapes_fit_the_panel() {
        let mut session = Harness::with_ui(Harness::stores());
        session.lay_a_blank();
        session.ask(Harness::BLANK);
        session.0.update();
        assert_eq!(session.shapes().len(), 7);
        for language in ["zh_cn", "en_us"] {
            let mut settings =
                session.0.world_mut().resource_mut::<crate::Settings>();
            settings.language = language.into();
            for (width, height) in [(1280, 720), (1920, 1080)] {
                session.resize(width, height);
                session.0.update();
                let window = Vec2::new(width as f32, height as f32);
                let window = Rect::from_corners(Vec2::ZERO, window);
                let panel = session.area::<Panel>();
                let row = session.area::<ShapeRow>();
                let title = session.area::<ShapeTitle>();
                let context = format!("{language} {width}x{height}");
                for (outer, inner) in
                    [(window, panel), (panel, row), (panel, title)]
                {
                    let context = format!("{context} {outer:?} {inner:?}");
                    assert!(inner.size().min_element() > 0., "{context}");
                    assert_eq!(outer.intersect(inner), inner, "{context}");
                }
                assert!(title.max.y <= row.min.y, "{context}");
                // Nothing in the row sticks out of it or wraps.
                let world = session.0.world_mut();
                let mut slots =
                    world.query::<(&Slot, &ComputedNode, &UiGlobalTransform)>();
                let mut last = row.min.x;
                for (_, node, at) in slots
                    .iter(world)
                    .filter(|(slot, ..)| matches!(slot, Slot::Shape(_)))
                {
                    let slot =
                        Rect::from_center_size(at.translation, node.size());
                    assert!(slot.min.x >= last - 0.1, "{context}");
                    assert!(row.contains(slot.center()), "{context}");
                    assert!(slot.max.x <= row.max.x + 0.1, "{context}");
                    last = slot.max.x;
                }
            }
        }
    }

    /// Only a whole blank within reach offers a choice, and only from the world.
    #[test]
    fn shapes_open_for_a_whole_blank_only() {
        let mut session = Harness::beside_a_blank();
        let air = BlockPos(Harness::BLANK.0 + IVec3::X);
        session.ask(air);
        assert_eq!(session.screen(), InventoryScreen::Closed);
        let far = BlockPos(Harness::BLANK.0 - IVec3::X * 12);
        session.put(far, "base:stone-blank");
        session.ask(far);
        assert_eq!(session.screen(), InventoryScreen::Closed);
        // A shape alone still leaves the choice, the first strike does not.
        session.work(false);
        session.ask(Harness::BLANK);
        assert_eq!(session.screen(), InventoryScreen::Shapes(Harness::BLANK));
        session.tap(KeyCode::Escape);
        session.0.update();
        session.work(true);
        session.ask(Harness::BLANK);
        assert_eq!(session.screen(), InventoryScreen::Closed);
        // A blank that arrives late must not push another screen away.
        session.put(Harness::BLANK, "core:air");
        session.put(Harness::BLANK, "base:stone-blank");
        session.tap(KeyCode::KeyE);
        session.ask(Harness::BLANK);
        assert_eq!(session.screen(), InventoryScreen::Backpack);
        session.tap(KeyCode::KeyE);
        session.0.update();
        session.0.update();
        assert_eq!(session.screen(), InventoryScreen::Closed);
    }

    /// A request can run ahead of its blank, but not of one that the server refused.
    #[test]
    fn a_request_waits_for_its_blank() {
        let mut session = Harness::beside_a_blank();
        let frame = Duration::from_millis(90);
        session
            .0
            .insert_resource(TimeUpdateStrategy::ManualDuration(frame));
        for (frames, expected) in [
            (3, InventoryScreen::Shapes(Harness::BLANK)),
            (12, InventoryScreen::Closed),
        ] {
            session.put(Harness::BLANK, "core:air");
            session.ask(Harness::BLANK);
            for _ in 0..frames {
                session.0.update();
                assert_eq!(session.screen(), InventoryScreen::Closed);
            }
            session.put(Harness::BLANK, "base:stone-blank");
            session.0.update();
            assert_eq!(session.screen(), expected, "{frames}");
            if expected != InventoryScreen::Closed {
                // One request opens the panel once.
                session.tap(KeyCode::Escape);
                session.0.update();
                session.0.update();
                assert_eq!(session.screen(), InventoryScreen::Closed);
            }
        }
    }

    /// A complete click on one shape is the only way to choose, and it ends the screen.
    #[test]
    fn a_click_chooses_a_shape() {
        use MouseButton::{Left, Right};
        let mut session = Harness::beside_a_blank();
        // The button that opens the panel is still down when the shapes appear.
        session.button(Left, ButtonState::Pressed);
        session.ask(Harness::BLANK);
        session.0.update();
        let shapes = session.shapes();
        let [first, second] =
            [shapes[0], shapes[1]].map(|item| Harness::at(Slot::Shape(item)));
        session.layout_inventory();
        session.drag(first);
        session.release(Left);
        let open = InventoryScreen::Shapes(Harness::BLANK);
        assert_eq!(session.screen(), open);
        for (button, down, up) in [
            (Right, first, first),
            (Left, first, second),
            (Left, first, Harness::FRAME),
            (Left, Harness::OUTSIDE, first),
            (Left, Harness::OUTSIDE, Harness::OUTSIDE),
        ] {
            session.press(button, down);
            session.drag(up);
            session.release(button);
            assert_eq!(session.screen(), open, "{button:?} {down} {up}");
        }
        assert!(session.steps().is_empty());
        session.press(Left, second);
        assert_eq!(session.screen(), open);
        assert!(session.steps().is_empty());
        session.release(Left);
        assert_eq!(session.screen(), InventoryScreen::JustClosed);
        assert_eq!(
            session.steps(),
            [Craft {
                pos: Harness::BLANK,
                action: CraftAction::Choose(shapes[1]),
            }]
        );
        session.0.update();
        assert_eq!(session.screen(), InventoryScreen::Closed);
        assert!(session.shapes().is_empty());
        let world = session.0.world_mut();
        let cursor = world.query::<&CursorOptions>().single(world).unwrap();
        assert_eq!(cursor.grab_mode, CursorGrabMode::Locked);
        // The inventory took no part in any of this.
        assert!(session.actions().is_empty());
        for key in [KeyCode::KeyE, KeyCode::Escape] {
            session.ask(Harness::BLANK);
            session.0.update();
            session.tap(key);
            assert_eq!(session.screen(), InventoryScreen::JustClosed);
            session.0.update();
        }
        assert!(session.steps().is_empty() && session.actions().is_empty());
    }

    /// A notch is a whole click, so players without a left button can choose too.
    #[test]
    fn a_bound_wheel_chooses_a_shape() {
        let mut session = Harness::beside_a_blank();
        crate::input::Input::bind(
            &mut session.0,
            r#"[{"context": "inventory", "bindings": {"wheel_up": "slot_primary"}}]"#,
        );
        session.ask(Harness::BLANK);
        session.0.update();
        let shape = session.shapes()[2];
        session.layout_inventory();
        session.drag(Harness::at(Slot::Shape(shape)));
        session.scroll(1.);
        assert_eq!(session.screen(), InventoryScreen::JustClosed);
        let [Craft { action, .. }] = session.steps()[..] else {
            panic!("one choice");
        };
        assert_eq!(action, CraftAction::Choose(shape));
    }

    /// Nothing is left to choose once the blank is touched, gone, out of reach or the player dead.
    #[test]
    fn shapes_close_with_the_choice() {
        let open = InventoryScreen::Shapes(Harness::BLANK);
        for (block, event, expected) in [
            ("base:stone-blank", "chosen", open),
            ("base:stone-blank", "touched", InventoryScreen::JustClosed),
            ("base:clay-lump", "chosen", open),
            ("base:clay-lump", "touched", InventoryScreen::JustClosed),
            ("base:stone-blank", "mined", InventoryScreen::JustClosed),
            ("base:clay-lump", "mined", InventoryScreen::JustClosed),
            ("base:stone-blank", "moved", InventoryScreen::JustClosed),
            ("base:stone-blank", "dead", InventoryScreen::Closed),
        ] {
            let mut session = Harness::beside_a_blank();
            session.put(Harness::BLANK, block);
            session.ask(Harness::BLANK);
            session.0.update();
            assert_eq!(session.screen(), open);
            match event {
                "chosen" => session.work(false),
                "touched" => session.work(true),
                "mined" => session.put(Harness::BLANK, "core:air"),
                "moved" => {
                    let world = session.0.world_mut();
                    world.resource_mut::<Motion>().pose.position.x += 30.;
                    session.0.update();
                },
                _ => {
                    let mut dead = voxelith_core::Vitals::fresh();
                    dead.health = 0.;
                    dead.dead = Some(voxelith_core::DamageCause::Fall);
                    let world = session.0.world_mut();
                    world.spawn((
                        voxelith_protocol::PlayerName("Player".into()),
                        voxelith_protocol::ReplicatedVitals(dead),
                    ));
                    session.0.update();
                },
            }
            assert_eq!(session.screen(), expected, "{event}");
            session.0.update();
            let settled = match expected {
                InventoryScreen::JustClosed => InventoryScreen::Closed,
                other => other,
            };
            assert_eq!(session.screen(), settled, "{event}");
            assert_eq!(session.shapes().is_empty(), settled != open);
            assert!(session.steps().is_empty() && session.actions().is_empty());
        }
    }
}
